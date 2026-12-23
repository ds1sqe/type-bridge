from collections.abc import Sequence
from dataclasses import dataclass
from datetime import date, datetime, timedelta
from decimal import Decimal as DecimalValue
from typing import ClassVar, Never, Self, overload

from pydantic import BaseModel
from pydantic.fields import FieldInfo
from type_bridge_core import Iid as Iid
from type_bridge_core import _ModelRegistry  # pyright: ignore[reportPrivateUsage]

from ._step_values import _Scalar  # pyright: ignore[reportPrivateUsage]
from .steps import (  # pyright: ignore[reportPrivateUsage]
    Condition,
    ReadPlan,
    Record,
    SortKey,
    _Bound,  # pyright: ignore[reportPrivateUsage]
    _IidDescriptor,  # pyright: ignore[reportPrivateUsage]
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
    def _selected_type(self) -> type[Self]: ...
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
    def __eq__(self, other: String | str | Expression[String, None]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: String | str | Expression[String, None]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __gt__(self, other: String | str | Expression[String, None]) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__
    def contains(self, other: String | str | Expression[String, None]) -> Condition: ...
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
        | Expression[Integer | Decimal | Double, None],
    ) -> Condition: ...
    def __ne__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Expression[Integer | Decimal | Double, None],
    ) -> Condition: ...
    def __gt__(
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Expression[Integer | Decimal | Double, None],
    ) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__
    @overload
    def __add__(self, other: Integer | int) -> Integer: ...
    @overload
    def __add__[Extra](self, other: Expression[Integer, Extra]) -> Scalar[Integer, Extra]: ...
    @overload
    def __add__(self, other: Decimal | DecimalValue) -> Decimal: ...
    @overload
    def __add__[Extra](self, other: Expression[Decimal, Extra]) -> Scalar[Decimal, Extra]: ...
    @overload
    def __add__(self, other: Double | float) -> Double: ...
    @overload
    def __add__[Extra](self, other: Expression[Double, Extra]) -> Scalar[Double, Extra]: ...
    __sub__ = __add__
    __mul__ = __add__
    __radd__ = __add__
    __rsub__ = __add__
    __rmul__ = __add__
    @overload
    def __mod__(self, other: Integer | int) -> Integer: ...
    @overload
    def __mod__[Extra](self, other: Expression[Integer, Extra]) -> Scalar[Integer, Extra]: ...
    @overload
    def __mod__(self, other: Decimal | Double | DecimalValue | float) -> Double: ...
    @overload
    def __mod__[Extra](
        self, other: Expression[Decimal | Double, Extra]
    ) -> Scalar[Double, Extra]: ...
    __rmod__ = __mod__
    @overload
    def __truediv__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double: ...
    @overload
    def __truediv__[Extra](
        self, other: Expression[Integer | Decimal | Double, Extra]
    ) -> Scalar[Double, Extra]: ...
    __pow__ = __truediv__
    __rpow__ = __truediv__
    __rtruediv__ = __truediv__
    @overload
    def min(self, other: Integer | int) -> Integer: ...
    @overload
    def min[Extra](self, other: Expression[Integer, Extra]) -> Scalar[Integer, Extra]: ...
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
        | Expression[Integer | Decimal | Double, None],
    ) -> Condition: ...
    def __ne__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Expression[Integer | Decimal | Double, None],
    ) -> Condition: ...
    def __gt__(
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Expression[Integer | Decimal | Double, None],
    ) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__
    @overload
    def __add__(self, other: Integer | Decimal | int | DecimalValue) -> Decimal: ...
    @overload
    def __add__[Extra](
        self, other: Expression[Integer | Decimal, Extra]
    ) -> Scalar[Decimal, Extra]: ...
    @overload
    def __add__(self, other: Double | float) -> Double: ...
    @overload
    def __add__[Extra](self, other: Expression[Double, Extra]) -> Scalar[Double, Extra]: ...
    __sub__ = __add__
    __mul__ = __add__
    __radd__ = __add__
    __rsub__ = __add__
    __rmul__ = __add__
    @overload
    def __mod__(self, other: Integer | Decimal | Double | int | DecimalValue | float) -> Double: ...
    @overload
    def __mod__[Extra](
        self, other: Expression[Integer | Decimal | Double, Extra]
    ) -> Scalar[Double, Extra]: ...
    __rmod__ = __mod__
    @overload
    def __truediv__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double: ...
    @overload
    def __truediv__[Extra](
        self, other: Expression[Integer | Decimal | Double, Extra]
    ) -> Scalar[Double, Extra]: ...
    __pow__ = __truediv__
    __rpow__ = __truediv__
    __rtruediv__ = __truediv__
    @overload
    def min(self, other: Decimal | DecimalValue) -> Decimal: ...
    @overload
    def min[Extra](self, other: Expression[Decimal, Extra]) -> Scalar[Decimal, Extra]: ...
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
        | Expression[Integer | Decimal | Double, None],
    ) -> Condition: ...
    def __ne__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Expression[Integer | Decimal | Double, None],
    ) -> Condition: ...
    def __gt__(
        self,
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Expression[Integer | Decimal | Double, None],
    ) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__
    @overload
    def __add__(self, other: Integer | Decimal | Double | int | DecimalValue | float) -> Double: ...
    @overload
    def __add__[Extra](
        self, other: Expression[Integer | Decimal | Double, Extra]
    ) -> Scalar[Double, Extra]: ...
    __sub__ = __add__
    __mul__ = __add__
    __radd__ = __add__
    __rsub__ = __add__
    __rmul__ = __add__
    @overload
    def __mod__(self, other: Integer | Decimal | Double | int | DecimalValue | float) -> Double: ...
    @overload
    def __mod__[Extra](
        self, other: Expression[Integer | Decimal | Double, Extra]
    ) -> Scalar[Double, Extra]: ...
    __rmod__ = __mod__
    @overload
    def __truediv__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double: ...
    @overload
    def __truediv__[Extra](
        self, other: Expression[Integer | Decimal | Double, Extra]
    ) -> Scalar[Double, Extra]: ...
    __pow__ = __truediv__
    __rpow__ = __truediv__
    __rtruediv__ = __truediv__
    @overload
    def min(self, other: Double | float) -> Double: ...
    @overload
    def min[Extra](self, other: Expression[Double, Extra]) -> Scalar[Double, Extra]: ...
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
    def __eq__(self, other: Boolean | bool | Expression[Boolean, None]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: Boolean | bool | Expression[Boolean, None]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]

class Date(Attribute):
    __hash__ = Attribute.__hash__
    def desc(self) -> SortKey: ...
    @property
    def value(self) -> date: ...
    def __init__(self, value: date | str, /) -> None: ...
    def __eq__(self, other: Date | date | str | Expression[Date, None]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: Date | date | str | Expression[Date, None]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __gt__(self, other: Date | date | str | Expression[Date, None]) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__

type _DateTimeOperand = DateTime | datetime | str | Expression[DateTime, None]

class DateTime(Attribute):
    __hash__ = Attribute.__hash__
    def desc(self) -> SortKey: ...
    @property
    def value(self) -> datetime: ...
    def __init__(self, value: datetime | str, /) -> None: ...
    def __eq__(self, other: _DateTimeOperand) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: _DateTimeOperand) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __gt__(self, other: _DateTimeOperand) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__

type _DateTimeTZOperand = DateTimeTZ | datetime | str | Expression[DateTimeTZ, None]

class DateTimeTZ(Attribute):
    __hash__ = Attribute.__hash__
    def desc(self) -> SortKey: ...
    @property
    def value(self) -> datetime: ...
    def __init__(self, value: datetime | str, /) -> None: ...
    def __eq__(self, other: _DateTimeTZOperand) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: _DateTimeTZOperand) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __gt__(self, other: _DateTimeTZOperand) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__

class Duration(Attribute):
    __hash__ = Attribute.__hash__
    @property
    def value(self) -> timedelta: ...
    def __init__(self, value: timedelta, /) -> None: ...
    def __eq__(self, other: Duration | timedelta | Expression[Duration, None]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: Duration | timedelta | Expression[Duration, None]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]

class Vector(Attribute):
    """TypeDB's `vector(N, "float32")`: compared by equality only, as TypeDB does."""

    __hash__ = Attribute.__hash__
    @property
    def value(self) -> tuple[float, ...]: ...
    def __init__(self, value: Sequence[float], /) -> None: ...
    def __eq__(self, other: Vector | Sequence[float]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    __ne__ = __eq__  # pyright: ignore[reportAssignmentType]

class Expression[A: Attribute, Missing](_Scalar):
    def desc(
        self: Expression[
            String | Boolean | Integer | Double | Decimal | Date | DateTime | DateTimeTZ, None
        ],
    ) -> SortKey: ...
    @property
    def _attribute_type(self) -> type[A]: ...
    @property
    def _selected_type(self) -> type[A | Missing]: ...
    @property
    def _nullable_attribute_type(self) -> type[A | None]: ...
    @overload
    def __eq__(
        self: Expression[Integer | Decimal | Double, None],
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Expression[Integer | Decimal | Double, None],
    ) -> Condition: ...
    @overload
    def __eq__(
        self: Expression[String, None], other: String | str | Expression[String, None]
    ) -> Condition: ...
    @overload
    def __eq__(
        self: Expression[Boolean, None], other: Boolean | bool | Expression[Boolean, None]
    ) -> Condition: ...
    @overload
    def __eq__(
        self: Expression[Date, None], other: Date | date | str | Expression[Date, None]
    ) -> Condition: ...
    @overload
    def __eq__(
        self: Expression[DateTime, None],
        other: _DateTimeOperand,
    ) -> Condition: ...
    @overload
    def __eq__(
        self: Expression[DateTimeTZ, None],
        other: _DateTimeTZOperand,
    ) -> Condition: ...
    @overload
    def __eq__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self: Expression[Duration, None], other: Duration | timedelta | Expression[Duration, None]
    ) -> Condition: ...
    @overload
    def __ne__(
        self: Expression[Integer | Decimal | Double, None],
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Expression[Integer | Decimal | Double, None],
    ) -> Condition: ...
    @overload
    def __ne__(
        self: Expression[String, None], other: String | str | Expression[String, None]
    ) -> Condition: ...
    @overload
    def __ne__(
        self: Expression[Boolean, None], other: Boolean | bool | Expression[Boolean, None]
    ) -> Condition: ...
    @overload
    def __ne__(
        self: Expression[Date, None], other: Date | date | str | Expression[Date, None]
    ) -> Condition: ...
    @overload
    def __ne__(
        self: Expression[DateTime, None],
        other: _DateTimeOperand,
    ) -> Condition: ...
    @overload
    def __ne__(
        self: Expression[DateTimeTZ, None],
        other: _DateTimeTZOperand,
    ) -> Condition: ...
    @overload
    def __ne__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self: Expression[Duration, None], other: Duration | timedelta | Expression[Duration, None]
    ) -> Condition: ...
    @overload
    def __gt__(
        self: Expression[Integer | Decimal | Double, None],
        other: Integer
        | Decimal
        | Double
        | int
        | DecimalValue
        | float
        | Expression[Integer | Decimal | Double, None],
    ) -> Condition: ...
    @overload
    def __gt__(
        self: Expression[String, None], other: String | str | Expression[String, None]
    ) -> Condition: ...
    @overload
    def __gt__(
        self: Expression[Date, None], other: Date | date | str | Expression[Date, None]
    ) -> Condition: ...
    @overload
    def __gt__(
        self: Expression[DateTime, None],
        other: _DateTimeOperand,
    ) -> Condition: ...
    @overload
    def __gt__(
        self: Expression[DateTimeTZ, None],
        other: _DateTimeTZOperand,
    ) -> Condition: ...
    __ge__ = __gt__
    __lt__ = __gt__
    __le__ = __gt__
    def contains(
        self: Expression[String, None], other: String | str | Expression[String, None]
    ) -> Condition: ...
    starts_with = contains
    ends_with = contains
    like = contains
    def length[Left](self: Expression[String, Left]) -> Scalar[Integer, Left]: ...
    @overload
    def __add__[Left](
        self: Expression[Integer, Left], other: Integer | int
    ) -> Scalar[Integer, Left]: ...
    @overload
    def __add__[Left, Extra](
        self: Expression[Integer, Left], other: Expression[Integer, Extra]
    ) -> Scalar[Integer, Left | Extra]: ...
    @overload
    def __add__[Left](
        self: Expression[Integer, Left], other: Decimal | DecimalValue
    ) -> Scalar[Decimal, Left]: ...
    @overload
    def __add__[Left, Extra](
        self: Expression[Integer, Left], other: Expression[Decimal, Extra]
    ) -> Scalar[Decimal, Left | Extra]: ...
    @overload
    def __add__[Left](
        self: Expression[Integer, Left], other: Double | float
    ) -> Scalar[Double, Left]: ...
    @overload
    def __add__[Left, Extra](
        self: Expression[Integer, Left], other: Expression[Double, Extra]
    ) -> Scalar[Double, Left | Extra]: ...
    @overload
    def __add__[Left](
        self: Expression[Decimal, Left], other: Integer | Decimal | int | DecimalValue
    ) -> Scalar[Decimal, Left]: ...
    @overload
    def __add__[Left, Extra](
        self: Expression[Decimal, Left], other: Expression[Integer | Decimal, Extra]
    ) -> Scalar[Decimal, Left | Extra]: ...
    @overload
    def __add__[Left](
        self: Expression[Decimal, Left], other: Double | float
    ) -> Scalar[Double, Left]: ...
    @overload
    def __add__[Left, Extra](
        self: Expression[Decimal, Left], other: Expression[Double, Extra]
    ) -> Scalar[Double, Left | Extra]: ...
    @overload
    def __add__[Left](
        self: Expression[Double, Left],
        other: Integer | Decimal | Double | int | DecimalValue | float,
    ) -> Scalar[Double, Left]: ...
    @overload
    def __add__[Left, Extra](
        self: Expression[Double, Left], other: Expression[Integer | Decimal | Double, Extra]
    ) -> Scalar[Double, Left | Extra]: ...
    __sub__ = __add__
    __mul__ = __add__
    __radd__ = __add__
    __rsub__ = __add__
    __rmul__ = __add__
    @overload
    def __mod__[Left](
        self: Expression[Integer, Left], other: Integer | int
    ) -> Scalar[Integer, Left]: ...
    @overload
    def __mod__[Left, Extra](
        self: Expression[Integer, Left], other: Expression[Integer, Extra]
    ) -> Scalar[Integer, Left | Extra]: ...
    @overload
    def __mod__[Left](
        self: Expression[Integer, Left], other: Decimal | Double | DecimalValue | float
    ) -> Scalar[Double, Left]: ...
    @overload
    def __mod__[Left, Extra](
        self: Expression[Integer, Left], other: Expression[Decimal | Double, Extra]
    ) -> Scalar[Double, Left | Extra]: ...
    @overload
    def __mod__[Left](
        self: Expression[Decimal, Left],
        other: Integer | Decimal | Double | int | DecimalValue | float,
    ) -> Scalar[Double, Left]: ...
    @overload
    def __mod__[Left, Extra](
        self: Expression[Decimal, Left], other: Expression[Integer | Decimal | Double, Extra]
    ) -> Scalar[Double, Left | Extra]: ...
    @overload
    def __mod__[Left](
        self: Expression[Double, Left],
        other: Integer | Decimal | Double | int | DecimalValue | float,
    ) -> Scalar[Double, Left]: ...
    @overload
    def __mod__[Left, Extra](
        self: Expression[Double, Left], other: Expression[Integer | Decimal | Double, Extra]
    ) -> Scalar[Double, Left | Extra]: ...
    __rmod__ = __mod__
    @overload
    def __truediv__[Left](
        self: Expression[Integer, Left],
        other: Integer | Decimal | Double | int | DecimalValue | float,
    ) -> Scalar[Double, Left]: ...
    @overload
    def __truediv__[Left, Extra](
        self: Expression[Integer, Left], other: Expression[Integer | Decimal | Double, Extra]
    ) -> Scalar[Double, Left | Extra]: ...
    @overload
    def __truediv__[Left](
        self: Expression[Decimal, Left],
        other: Integer | Decimal | Double | int | DecimalValue | float,
    ) -> Scalar[Double, Left]: ...
    @overload
    def __truediv__[Left, Extra](
        self: Expression[Decimal, Left], other: Expression[Integer | Decimal | Double, Extra]
    ) -> Scalar[Double, Left | Extra]: ...
    @overload
    def __truediv__[Left](
        self: Expression[Double, Left],
        other: Integer | Decimal | Double | int | DecimalValue | float,
    ) -> Scalar[Double, Left]: ...
    @overload
    def __truediv__[Left, Extra](
        self: Expression[Double, Left], other: Expression[Integer | Decimal | Double, Extra]
    ) -> Scalar[Double, Left | Extra]: ...
    __pow__ = __truediv__
    __rpow__ = __truediv__
    __rtruediv__ = __truediv__
    @overload
    def min[Left](
        self: Expression[Integer, Left], other: Integer | int
    ) -> Scalar[Integer, Left]: ...
    @overload
    def min[Left, Extra](
        self: Expression[Integer, Left], other: Expression[Integer, Extra]
    ) -> Scalar[Integer, Left | Extra]: ...
    @overload
    def min[Left](
        self: Expression[Decimal, Left], other: Decimal | DecimalValue
    ) -> Scalar[Decimal, Left]: ...
    @overload
    def min[Left, Extra](
        self: Expression[Decimal, Left], other: Expression[Decimal, Extra]
    ) -> Scalar[Decimal, Left | Extra]: ...
    @overload
    def min[Left](
        self: Expression[Double, Left], other: Double | float
    ) -> Scalar[Double, Left]: ...
    @overload
    def min[Left, Extra](
        self: Expression[Double, Left], other: Expression[Double, Extra]
    ) -> Scalar[Double, Left | Extra]: ...
    max = min
    @overload
    def abs[Left](self: Expression[Integer, Left]) -> Scalar[Integer, Left]: ...
    @overload
    def abs[Left](self: Expression[Decimal, Left]) -> Scalar[Decimal, Left]: ...
    @overload
    def abs[Left](self: Expression[Double, Left]) -> Scalar[Double, Left]: ...
    __abs__ = abs
    def ceil[Left](self: Expression[Decimal | Double, Left]) -> Scalar[Integer, Left]: ...
    floor = ceil
    round = ceil

class Scalar[A: Attribute, Missing](Expression[A, Missing]): ...
class Many[A: Attribute](Expression[A, None]): ...
class RequiredMany[A: Attribute](Expression[A, Never]): ...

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

class _StepDescriptor[R, W, V]:
    def __init__(self, name: str, token: V) -> None: ...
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

class Relation(_Thing):
    @classmethod
    def from_json(cls, text: str) -> Record[Self]: ...
    def to_json(self) -> str: ...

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
