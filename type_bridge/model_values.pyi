from collections.abc import Sequence
from dataclasses import dataclass
from datetime import date, datetime, timedelta
from decimal import Decimal as DecimalValue
from typing import ClassVar, Generic, Self, overload

from pydantic import BaseModel
from pydantic.fields import FieldInfo
from type_bridge_core import Iid, _ModelRegistry  # pyright: ignore[reportPrivateUsage]
from typing_extensions import TypeVar

from ._step_values import _Scalar  # pyright: ignore[reportPrivateUsage]
from .steps import (  # pyright: ignore[reportPrivateUsage]
    Condition,
    ReadPlan,
    _Bound,  # pyright: ignore[reportPrivateUsage]
    _IidDescriptor,  # pyright: ignore[reportPrivateUsage]
)

class One: ...
class Many: ...

_C = TypeVar("_C", bound=One | Many, covariant=True, default=One)

class Attribute[V](_Scalar):
    _attribute_value: object
    __tb_registry__: ClassVar[_ModelRegistry]
    @property
    def value(self) -> V: ...
    @property
    def canonical(self) -> str | None: ...
    def __init__(self, value: V, /) -> None: ...
    def runtime_attribute_value(self) -> object: ...
    def encode_attribute(self) -> bytes: ...
    @classmethod
    def decode_attribute(cls, data: bytes) -> Self: ...

class String(Attribute[str], Generic[_C]):  # noqa: UP046 - default on Python 3.12
    def __eq__(self, other: String[One | Many] | str) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: String[One | Many] | str) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def contains(self, other: String[One | Many] | str) -> Condition: ...
    def starts_with(self, other: String[One | Many] | str) -> Condition: ...
    def ends_with(self, other: String[One | Many] | str) -> Condition: ...
    def like(self, other: String[One | Many] | str) -> Condition: ...
    def length(self) -> Integer[_C]: ...

class Integer(Attribute[int], Generic[_C]):  # noqa: UP046 - default on Python 3.12
    def __eq__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __ne__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __gt__(
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __ge__(
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __lt__(
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __le__(
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    @overload
    def __add__(self, other: Integer | int) -> Integer[_C]: ...  # pyright: ignore[reportOverlappingOverload]
    @overload
    def __add__(self, other: Integer[Many]) -> Integer[Many]: ...
    @overload
    def __add__(self, other: Decimal | DecimalValue) -> Decimal[_C]: ...
    @overload
    def __add__(self, other: Decimal[Many]) -> Decimal[Many]: ...
    @overload
    def __add__(self, other: Double | float) -> Double[_C]: ...
    @overload
    def __add__(self, other: Double[Many]) -> Double[Many]: ...
    @overload
    def __sub__(self, other: Integer | int) -> Integer[_C]: ...  # pyright: ignore[reportOverlappingOverload]
    @overload
    def __sub__(self, other: Integer[Many]) -> Integer[Many]: ...
    @overload
    def __sub__(self, other: Decimal | DecimalValue) -> Decimal[_C]: ...
    @overload
    def __sub__(self, other: Decimal[Many]) -> Decimal[Many]: ...
    @overload
    def __sub__(self, other: Double | float) -> Double[_C]: ...
    @overload
    def __sub__(self, other: Double[Many]) -> Double[Many]: ...
    @overload
    def __mul__(self, other: Integer | int) -> Integer[_C]: ...  # pyright: ignore[reportOverlappingOverload]
    @overload
    def __mul__(self, other: Integer[Many]) -> Integer[Many]: ...
    @overload
    def __mul__(self, other: Decimal | DecimalValue) -> Decimal[_C]: ...
    @overload
    def __mul__(self, other: Decimal[Many]) -> Decimal[Many]: ...
    @overload
    def __mul__(self, other: Double | float) -> Double[_C]: ...
    @overload
    def __mul__(self, other: Double[Many]) -> Double[Many]: ...
    @overload
    def __mod__(self, other: Integer | int) -> Integer[_C]: ...  # pyright: ignore[reportOverlappingOverload]
    @overload
    def __mod__(self, other: Integer[Many]) -> Integer[Many]: ...
    @overload
    def __mod__(self, other: Decimal | Double | DecimalValue | float) -> Double[_C]: ...
    @overload
    def __mod__(self, other: Decimal[Many] | Double[Many]) -> Double[Many]: ...
    @overload
    def __pow__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double[_C]: ...
    @overload
    def __pow__(self, other: Integer[Many] | Decimal[Many] | Double[Many]) -> Double[Many]: ...
    @overload
    def __truediv__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double[_C]: ...
    @overload
    def __truediv__(self, other: Integer[Many] | Decimal[Many] | Double[Many]) -> Double[Many]: ...
    @overload
    def min(self, other: Integer | int) -> Integer[_C]: ...
    @overload
    def min(self, other: Integer[Many]) -> Integer[Many]: ...
    @overload
    def max(self, other: Integer | int) -> Integer[_C]: ...
    @overload
    def max(self, other: Integer[Many]) -> Integer[Many]: ...
    __radd__ = __add__
    __rsub__ = __sub__
    __rmul__ = __mul__
    __rmod__ = __mod__
    __rpow__ = __pow__
    __rtruediv__ = __truediv__
    def abs(self) -> Integer[_C]: ...
    __abs__ = abs

class Double(Attribute[float], Generic[_C]):  # noqa: UP046 - default on Python 3.12
    def __eq__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __ne__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __gt__(
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __ge__(
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __lt__(
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __le__(
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    @overload
    def __add__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double[_C]: ...
    @overload
    def __add__(self, other: Integer[Many] | Decimal[Many] | Double[Many]) -> Double[Many]: ...
    @overload
    def __sub__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double[_C]: ...
    @overload
    def __sub__(self, other: Integer[Many] | Decimal[Many] | Double[Many]) -> Double[Many]: ...
    @overload
    def __mul__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double[_C]: ...
    @overload
    def __mul__(self, other: Integer[Many] | Decimal[Many] | Double[Many]) -> Double[Many]: ...
    @overload
    def __mod__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double[_C]: ...
    @overload
    def __mod__(self, other: Integer[Many] | Decimal[Many] | Double[Many]) -> Double[Many]: ...
    @overload
    def __pow__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double[_C]: ...
    @overload
    def __pow__(self, other: Integer[Many] | Decimal[Many] | Double[Many]) -> Double[Many]: ...
    @overload
    def __truediv__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double[_C]: ...
    @overload
    def __truediv__(self, other: Integer[Many] | Decimal[Many] | Double[Many]) -> Double[Many]: ...
    @overload
    def min(self, other: Double | float) -> Double[_C]: ...
    @overload
    def min(self, other: Double[Many]) -> Double[Many]: ...
    @overload
    def max(self, other: Double | float) -> Double[_C]: ...
    @overload
    def max(self, other: Double[Many]) -> Double[Many]: ...
    __radd__ = __add__
    __rsub__ = __sub__
    __rmul__ = __mul__
    __rmod__ = __mod__
    __rpow__ = __pow__
    __rtruediv__ = __truediv__
    def abs(self) -> Double[_C]: ...
    __abs__ = abs
    def ceil(self) -> Integer[_C]: ...
    def floor(self) -> Integer[_C]: ...
    def round(self) -> Integer[_C]: ...

class Decimal(Attribute[DecimalValue], Generic[_C]):  # noqa: UP046 - default on Python 3.12
    def __eq__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __ne__(  # pyright: ignore[reportIncompatibleMethodOverride]
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __gt__(
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __ge__(
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __lt__(
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    def __le__(
        self,
        other: Integer[One | Many]
        | Decimal[One | Many]
        | Double[One | Many]
        | int
        | DecimalValue
        | float,
    ) -> Condition: ...
    @overload
    def __add__(self, other: Integer | Decimal | int | DecimalValue) -> Decimal[_C]: ...  # pyright: ignore[reportOverlappingOverload]
    @overload
    def __add__(self, other: Integer[Many] | Decimal[Many]) -> Decimal[Many]: ...
    @overload
    def __add__(self, other: Double | float) -> Double[_C]: ...
    @overload
    def __add__(self, other: Double[Many]) -> Double[Many]: ...
    @overload
    def __sub__(self, other: Integer | Decimal | int | DecimalValue) -> Decimal[_C]: ...  # pyright: ignore[reportOverlappingOverload]
    @overload
    def __sub__(self, other: Integer[Many] | Decimal[Many]) -> Decimal[Many]: ...
    @overload
    def __sub__(self, other: Double | float) -> Double[_C]: ...
    @overload
    def __sub__(self, other: Double[Many]) -> Double[Many]: ...
    @overload
    def __mul__(self, other: Integer | Decimal | int | DecimalValue) -> Decimal[_C]: ...  # pyright: ignore[reportOverlappingOverload]
    @overload
    def __mul__(self, other: Integer[Many] | Decimal[Many]) -> Decimal[Many]: ...
    @overload
    def __mul__(self, other: Double | float) -> Double[_C]: ...
    @overload
    def __mul__(self, other: Double[Many]) -> Double[Many]: ...
    @overload
    def __mod__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double[_C]: ...
    @overload
    def __mod__(self, other: Integer[Many] | Decimal[Many] | Double[Many]) -> Double[Many]: ...
    @overload
    def __pow__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double[_C]: ...
    @overload
    def __pow__(self, other: Integer[Many] | Decimal[Many] | Double[Many]) -> Double[Many]: ...
    @overload
    def __truediv__(
        self, other: Integer | Decimal | Double | int | DecimalValue | float
    ) -> Double[_C]: ...
    @overload
    def __truediv__(self, other: Integer[Many] | Decimal[Many] | Double[Many]) -> Double[Many]: ...
    @overload
    def min(self, other: Decimal | DecimalValue) -> Decimal[_C]: ...
    @overload
    def min(self, other: Decimal[Many]) -> Decimal[Many]: ...
    @overload
    def max(self, other: Decimal | DecimalValue) -> Decimal[_C]: ...
    @overload
    def max(self, other: Decimal[Many]) -> Decimal[Many]: ...
    __radd__ = __add__
    __rsub__ = __sub__
    __rmul__ = __mul__
    __rmod__ = __mod__
    __rpow__ = __pow__
    __rtruediv__ = __truediv__
    def abs(self) -> Decimal[_C]: ...
    __abs__ = abs
    def ceil(self) -> Integer[_C]: ...
    def floor(self) -> Integer[_C]: ...
    def round(self) -> Integer[_C]: ...

class Boolean(Attribute[bool], Generic[_C]):  # noqa: UP046 - default on Python 3.12
    def __eq__(self, other: Boolean[One | Many] | bool) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: Boolean[One | Many] | bool) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]

class Date(Attribute[date], Generic[_C]):  # noqa: UP046 - default on Python 3.12
    def __eq__(self, other: Date[One | Many] | date | str) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: Date[One | Many] | date | str) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __gt__(self, other: Date[One | Many] | date | str) -> Condition: ...
    def __ge__(self, other: Date[One | Many] | date | str) -> Condition: ...
    def __lt__(self, other: Date[One | Many] | date | str) -> Condition: ...
    def __le__(self, other: Date[One | Many] | date | str) -> Condition: ...

class DateTime(Attribute[datetime], Generic[_C]):  # noqa: UP046 - default on Python 3.12
    def __eq__(self, other: DateTime[One | Many] | datetime | str) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: DateTime[One | Many] | datetime | str) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __gt__(self, other: DateTime[One | Many] | datetime | str) -> Condition: ...
    def __ge__(self, other: DateTime[One | Many] | datetime | str) -> Condition: ...
    def __lt__(self, other: DateTime[One | Many] | datetime | str) -> Condition: ...
    def __le__(self, other: DateTime[One | Many] | datetime | str) -> Condition: ...

class DateTimeTZ(Attribute[datetime], Generic[_C]):  # noqa: UP046 - default on Python 3.12
    def __eq__(self, other: DateTimeTZ[One | Many] | datetime | str) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: DateTimeTZ[One | Many] | datetime | str) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __gt__(self, other: DateTimeTZ[One | Many] | datetime | str) -> Condition: ...
    def __ge__(self, other: DateTimeTZ[One | Many] | datetime | str) -> Condition: ...
    def __lt__(self, other: DateTimeTZ[One | Many] | datetime | str) -> Condition: ...
    def __le__(self, other: DateTimeTZ[One | Many] | datetime | str) -> Condition: ...

class Duration(Attribute[timedelta], Generic[_C]):  # noqa: UP046 - default on Python 3.12
    def __eq__(self, other: Duration[One | Many] | timedelta | str) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: Duration[One | Many] | timedelta | str) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]

class _Iid(Attribute[Iid]): ...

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

@dataclass(frozen=True)
class FieldToken[V]:
    owner: type[object]
    name: str

class _StepDescriptor[R, W, V, VM]:
    def __init__(self, name: str, token: V) -> None: ...
    @overload
    def __get__(self, obj: ReadPlan[Sequence[object]], owner: type[object]) -> VM: ...
    @overload
    def __get__(self, obj: None | ReadPlan[object], owner: type[object]) -> V: ...
    @overload
    def __get__(self, obj: object, owner: type[object]) -> R: ...
    def __set__(self, obj: object, value: W) -> None: ...

class FieldDescriptor[R, W, V](_StepDescriptor[R, W, FieldToken[V], FieldToken[V]]):
    def __init__(self, owner: type[object], name: str, projected: str) -> None: ...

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

class _Thing(Model):
    iid: ClassVar[_IidDescriptor] = ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def encode_create(self) -> bytes: ...
    def encode_snapshot(self) -> bytes: ...
    @classmethod
    def decode_snapshot(cls, data: bytes) -> Self: ...

class Entity(_Thing):
    """Generated entity model."""

    @classmethod
    def decode_create(cls, data: bytes) -> Self: ...

class Relation(_Thing): ...

class DecodedCreate(Model):
    def encode_create(self) -> bytes: ...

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
    decoded_creates: dict[type[Model], type[DecodedCreate]] | None = ...,
) -> _ModelRegistry: ...
