from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass
from datetime import date, datetime, timedelta
from decimal import Decimal
from typing import Any, Generic, Literal, Never, NotRequired, Protocol, Self, TypedDict, overload

from type_bridge_core import (
    Count as Count,
)
from type_bridge_core import (
    Documents as Documents,
)
from type_bridge_core import (
    Exists as Exists,
)
from type_bridge_core import (
    Iid,
    JsonValue,
    PlanAuthority,
    QueryLimits,
    _Plan,
)
from type_bridge_core import (
    Matched as Matched,
)
from type_bridge_core import (
    Pending as Pending,
)
from type_bridge_core import (
    PlanAnswer as PlanAnswer,
)
from type_bridge_core import (
    PlanError as _PlanError,
)
from type_bridge_core import (
    Rows as Rows,
)
from type_bridge_core import (
    StagedPlan as StagedPlan,
)
from type_bridge_core import (
    Transaction as Transaction,
)
from typing_extensions import TypeVar

PlanError = _PlanError

type PlanValueType = Literal[
    "iid",
    "string",
    "integer",
    "double",
    "boolean",
    "date",
    "datetime",
    "datetime_tz",
    "decimal",
    "duration",
]
type _Scalar = bool | int | float | str | Iid | Decimal | date | timedelta | PlanLiteral[object]
type _Operand = PlanValue | _InputColumn | PlanThing[object] | _Scalar
type _ExprLike = PlanExpr | _Operand
type _Answer = Rows | Documents | Count | Exists | Matched

class _FieldToken(Protocol):
    @property
    def owner(self) -> type[object]: ...
    @property
    def fact(self) -> Mapping[str, object]: ...

class _RoleToken(Protocol):
    @property
    def owner(self) -> type[object]: ...
    @property
    def fact(self) -> Mapping[str, object]: ...

class PlanLiteral[T]:
    value_type: PlanValueType
    value: object
    def __init__(self, value_type: PlanValueType, value: object) -> None: ...

@overload
def literal(value_type: Literal["string"], value: object) -> PlanLiteral[str]: ...
@overload
def literal(value_type: Literal["integer"], value: object) -> PlanLiteral[int]: ...
@overload
def literal(value_type: Literal["double"], value: object) -> PlanLiteral[float]: ...
@overload
def literal(value_type: Literal["boolean"], value: object) -> PlanLiteral[bool]: ...
@overload
def literal(value_type: Literal["date"], value: object) -> PlanLiteral[date]: ...
@overload
def literal(value_type: Literal["datetime"], value: object) -> PlanLiteral[datetime]: ...
@overload
def literal(value_type: Literal["datetime_tz"], value: object) -> PlanLiteral[datetime]: ...
@overload
def literal(value_type: Literal["decimal"], value: object) -> PlanLiteral[Decimal]: ...
@overload
def literal(value_type: Literal["duration"], value: object) -> PlanLiteral[timedelta]: ...
@overload
def literal(value_type: Literal["iid"], value: object) -> PlanLiteral[Iid]: ...

class _Comparable:
    def eq(self, other: _Operand) -> PlanCondition: ...
    def ne(self, other: _Operand) -> PlanCondition: ...
    def lt(self, other: _Operand) -> PlanCondition: ...
    def le(self, other: _Operand) -> PlanCondition: ...
    def gt(self, other: _Operand) -> PlanCondition: ...
    def ge(self, other: _Operand) -> PlanCondition: ...
    def __add__(self, other: _ExprLike) -> PlanExpr: ...
    def __sub__(self, other: _ExprLike) -> PlanExpr: ...
    def __mul__(self, other: _ExprLike) -> PlanExpr: ...
    def __truediv__(self, other: _ExprLike) -> PlanExpr: ...
    def __mod__(self, other: _ExprLike) -> PlanExpr: ...

class PlanThing[M]:
    @property
    def model(self) -> type[M]: ...

class PlanValue(_Comparable): ...
class _InputColumn(_Comparable): ...

class PlanInput[T](_InputColumn):
    value_type: PlanValueType
    def value(self, value: T) -> PlanInputCell[T]: ...
    def absent(self) -> PlanInputCell[T]: ...

class _InputCell: ...

class PlanInputCell[T](_InputCell):
    input: PlanInput[T]
    value: T | None
    def __init__(self, input: PlanInput[T], value: T | None) -> None: ...

@dataclass(frozen=True)
class StagedResultRef:
    input: PlanInput[Iid]
    source_plan: int
    source_column: int
    expected_types: Sequence[type[object]]

class PlanCondition:
    comparator: str
    left: object
    right: object
    def __init__(self, left: object, comparator: str, right: object) -> None: ...
    def __bool__(self) -> Never: ...

class PlanExpr:
    def __add__(self, other: _ExprLike) -> PlanExpr: ...
    def __sub__(self, other: _ExprLike) -> PlanExpr: ...
    def __mul__(self, other: _ExprLike) -> PlanExpr: ...
    def __truediv__(self, other: _ExprLike) -> PlanExpr: ...
    def __mod__(self, other: _ExprLike) -> PlanExpr: ...
    @staticmethod
    def pow(base: _ExprLike, exponent: _ExprLike) -> PlanExpr: ...
    @staticmethod
    def abs(value: _ExprLike) -> PlanExpr: ...
    @staticmethod
    def ceil(value: _ExprLike) -> PlanExpr: ...
    @staticmethod
    def floor(value: _ExprLike) -> PlanExpr: ...
    @staticmethod
    def round(value: _ExprLike) -> PlanExpr: ...
    @staticmethod
    def min(left: _ExprLike, right: _ExprLike) -> PlanExpr: ...
    @staticmethod
    def max(left: _ExprLike, right: _ExprLike) -> PlanExpr: ...
    @staticmethod
    def length(value: _ExprLike) -> PlanExpr: ...

class PlanNewThing[M]:
    def field(self, token: _FieldToken, value: _Operand) -> Self: ...
    def player(self, token: _RoleToken, player: PlanThing[object]) -> Self: ...
    def thing(self) -> PlanThing[M]: ...

class _Inputs:
    @overload
    def input(self, name: str, value_type: Literal["iid"]) -> PlanInput[Iid]: ...
    @overload
    def input(self, name: str, value_type: Literal["string"]) -> PlanInput[str]: ...
    @overload
    def input(self, name: str, value_type: Literal["integer"]) -> PlanInput[int]: ...
    @overload
    def input(self, name: str, value_type: Literal["double"]) -> PlanInput[float]: ...
    @overload
    def input(self, name: str, value_type: Literal["boolean"]) -> PlanInput[bool]: ...
    @overload
    def input(self, name: str, value_type: Literal["date"]) -> PlanInput[date]: ...
    @overload
    def input(self, name: str, value_type: Literal["datetime"]) -> PlanInput[datetime]: ...
    @overload
    def input(self, name: str, value_type: Literal["datetime_tz"]) -> PlanInput[datetime]: ...
    @overload
    def input(self, name: str, value_type: Literal["decimal"]) -> PlanInput[Decimal]: ...
    @overload
    def input(self, name: str, value_type: Literal["duration"]) -> PlanInput[timedelta]: ...
    @overload
    def optional_input(self, name: str, value_type: Literal["iid"]) -> PlanInput[Iid]: ...
    @overload
    def optional_input(self, name: str, value_type: Literal["string"]) -> PlanInput[str]: ...
    @overload
    def optional_input(self, name: str, value_type: Literal["integer"]) -> PlanInput[int]: ...
    @overload
    def optional_input(self, name: str, value_type: Literal["double"]) -> PlanInput[float]: ...
    @overload
    def optional_input(self, name: str, value_type: Literal["boolean"]) -> PlanInput[bool]: ...
    @overload
    def optional_input(self, name: str, value_type: Literal["date"]) -> PlanInput[date]: ...
    @overload
    def optional_input(self, name: str, value_type: Literal["datetime"]) -> PlanInput[datetime]: ...
    @overload
    def optional_input(
        self, name: str, value_type: Literal["datetime_tz"]
    ) -> PlanInput[datetime]: ...
    @overload
    def optional_input(self, name: str, value_type: Literal["decimal"]) -> PlanInput[Decimal]: ...
    @overload
    def optional_input(
        self, name: str, value_type: Literal["duration"]
    ) -> PlanInput[timedelta]: ...
    def row(self, cells: Iterable[_InputCell]) -> Self: ...

class PlanBuilder(_Inputs):
    def __init__(self, *, query_limits: QueryLimits | None = None) -> None: ...
    def exact[M](self, model: type[M]) -> PlanThing[M]: ...
    def subtypes[M](self, model: type[M]) -> PlanThing[M]: ...
    def by_iid_input(self, thing: PlanThing[object], column: PlanInput[Iid]) -> Self: ...
    def field(self, thing: PlanThing[object], token: _FieldToken) -> PlanValue: ...
    def where(self, condition: PlanCondition) -> Self: ...
    def links(
        self, relation: PlanThing[object], role: _RoleToken, player: PlanThing[object]
    ) -> Self: ...
    def let(self, name: str, expr: _ExprLike) -> PlanValue: ...
    def update(self, owner: PlanThing[object], field: _FieldToken, value: _Operand) -> Self: ...
    def update_player(
        self, relation: PlanThing[object], role: _RoleToken, player: PlanThing[object]
    ) -> Self: ...
    def insert[M](self, model: type[M]) -> PlanNewThing[M]: ...
    def put[M](self, model: type[M]) -> PlanNewThing[M]: ...
    def delete(self, thing: PlanThing[object]) -> Self: ...
    def delete_field(self, owner: PlanThing[object], field: _FieldToken) -> Self: ...
    def delete_player(
        self, relation: PlanThing[object], role: _RoleToken, player: PlanThing[object]
    ) -> Self: ...
    def returning(self, columns: Iterable[PlanThing[object] | PlanValue]) -> Self: ...
    def fetch(
        self, thing: PlanThing[object], roles: Iterable[_RoleToken | tuple[_RoleToken, bool]] = ()
    ) -> Self: ...
    def count(self) -> Self: ...
    def exists(self) -> Self: ...
    def build(self, authority: PlanAuthority) -> Plan[_Answer]: ...
    def build_staged(
        self,
        authority: PlanAuthority,
        rows: Iterable[Iterable[_InputCell]],
        result_refs: Iterable[StagedResultRef] = (),
    ) -> StagedPlan: ...

type Condition = PlanCondition
_T = TypeVar("_T")
_D = TypeVar("_D", default=None)
type _ComparisonOperand[T, D] = T | Value[T, D] | Expr[T] | PlanInput[T] | PlanLiteral[T]

type _ValueLike[T] = T | Value[T] | Expr[T] | PlanInput[T] | PlanLiteral[T]

type _OrderedComparison = (
    _Comparisons[int]
    | _Comparisons[float]
    | _Comparisons[date]
    | _Comparisons[datetime]
    | _Comparisons[datetime, Literal["datetime_tz"]]
    | _Comparisons[Decimal]
)

class _Comparisons(Generic[_T, _D]):
    def contains(self: _Comparisons[str], other: _ValueLike[str]) -> Condition: ...
    def starts_with(self: _Comparisons[str], other: _ValueLike[str]) -> Condition: ...
    def ends_with(self: _Comparisons[str], other: _ValueLike[str]) -> Condition: ...
    def like(self: _Comparisons[str], other: _ValueLike[str]) -> Condition: ...
    def eq(self, other: _ComparisonOperand[_T, _D]) -> Condition: ...
    def ne(self, other: _ComparisonOperand[_T, _D]) -> Condition: ...
    def lt(self: _OrderedComparison, other: _ComparisonOperand[_T, _D]) -> Condition: ...
    def le(self: _OrderedComparison, other: _ComparisonOperand[_T, _D]) -> Condition: ...
    def gt(self: _OrderedComparison, other: _ComparisonOperand[_T, _D]) -> Condition: ...
    def ge(self: _OrderedComparison, other: _ComparisonOperand[_T, _D]) -> Condition: ...
    def __eq__(self, other: _ComparisonOperand[_T, _D]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: _ComparisonOperand[_T, _D]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __lt__(self: _OrderedComparison, other: _ComparisonOperand[_T, _D]) -> Condition: ...
    def __le__(self: _OrderedComparison, other: _ComparisonOperand[_T, _D]) -> Condition: ...
    def __gt__(self: _OrderedComparison, other: _ComparisonOperand[_T, _D]) -> Condition: ...
    def __ge__(self: _OrderedComparison, other: _ComparisonOperand[_T, _D]) -> Condition: ...

class _Arithmetic(_Comparisons[_T, _D], Generic[_T, _D]):
    @overload
    def __add__(self: _Arithmetic[int], other: _ValueLike[int]) -> Expr[int]: ...
    @overload
    def __add__(self: _Arithmetic[float], other: _ValueLike[float]) -> Expr[float]: ...
    @overload
    def __add__(self: _Arithmetic[Decimal], other: _ValueLike[Decimal]) -> Expr[Decimal]: ...
    @overload
    def __sub__(self: _Arithmetic[int], other: _ValueLike[int]) -> Expr[int]: ...
    @overload
    def __sub__(self: _Arithmetic[float], other: _ValueLike[float]) -> Expr[float]: ...
    @overload
    def __sub__(self: _Arithmetic[Decimal], other: _ValueLike[Decimal]) -> Expr[Decimal]: ...
    @overload
    def __mul__(self: _Arithmetic[int], other: _ValueLike[int]) -> Expr[int]: ...
    @overload
    def __mul__(self: _Arithmetic[float], other: _ValueLike[float]) -> Expr[float]: ...
    @overload
    def __mul__(self: _Arithmetic[Decimal], other: _ValueLike[Decimal]) -> Expr[Decimal]: ...
    @overload
    def __mod__(self: _Arithmetic[int], other: _ValueLike[int]) -> Expr[int]: ...
    @overload
    def __mod__(self: _Arithmetic[float], other: _ValueLike[float]) -> Expr[float]: ...
    @overload
    def __mod__(self: _Arithmetic[Decimal], other: _ValueLike[Decimal]) -> Expr[float]: ...
    @overload
    def __truediv__(self: _Arithmetic[int], other: _ValueLike[int]) -> Expr[float]: ...
    @overload
    def __truediv__(self: _Arithmetic[float], other: _ValueLike[float]) -> Expr[float]: ...
    @overload
    def __truediv__(self: _Arithmetic[Decimal], other: _ValueLike[Decimal]) -> Expr[float]: ...

class _ReturningColumn: ...

type _OrderedValue = (
    Value[int]
    | Value[float]
    | Value[date]
    | Value[datetime]
    | Value[datetime, Literal["datetime_tz"]]
    | Value[Decimal]
)

class Value(_Arithmetic[_T, _D], _ReturningColumn, Generic[_T, _D]):
    def __new__(cls) -> Never: ...
    # A class token on the right stands for the binding receiving where().
    def eq(self, other: _ComparisonOperand[_T, _D] | FieldToken[_T, _D]) -> Condition: ...
    def ne(self, other: _ComparisonOperand[_T, _D] | FieldToken[_T, _D]) -> Condition: ...
    def lt(
        self: _OrderedValue, other: _ComparisonOperand[_T, _D] | FieldToken[_T, _D]
    ) -> Condition: ...
    def le(
        self: _OrderedValue, other: _ComparisonOperand[_T, _D] | FieldToken[_T, _D]
    ) -> Condition: ...
    def gt(
        self: _OrderedValue, other: _ComparisonOperand[_T, _D] | FieldToken[_T, _D]
    ) -> Condition: ...
    def ge(
        self: _OrderedValue, other: _ComparisonOperand[_T, _D] | FieldToken[_T, _D]
    ) -> Condition: ...
    def __eq__(self, other: _ComparisonOperand[_T, _D] | FieldToken[_T, _D]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __ne__(self, other: _ComparisonOperand[_T, _D] | FieldToken[_T, _D]) -> Condition: ...  # pyright: ignore[reportIncompatibleMethodOverride]
    def __lt__(
        self: _OrderedValue, other: _ComparisonOperand[_T, _D] | FieldToken[_T, _D]
    ) -> Condition: ...
    def __le__(
        self: _OrderedValue, other: _ComparisonOperand[_T, _D] | FieldToken[_T, _D]
    ) -> Condition: ...
    def __gt__(
        self: _OrderedValue, other: _ComparisonOperand[_T, _D] | FieldToken[_T, _D]
    ) -> Condition: ...
    def __ge__(
        self: _OrderedValue, other: _ComparisonOperand[_T, _D] | FieldToken[_T, _D]
    ) -> Condition: ...

class Expr[T](_Arithmetic[T]):
    def __new__(cls) -> Never: ...

class FieldToken(_Comparisons[_T, _D], Generic[_T, _D]): ...

class Handle[M](_ReturningColumn):
    def __new__(cls) -> Never: ...
    def where(self, *conditions: Condition) -> Self: ...
    def unset[T, D](self, field: FieldToken[T, D]) -> Plan[list[M]]: ...
    def delete(self) -> Plan[Matched]: ...
    def delete_returning(self) -> Plan[list[M]]: ...
    def _value[T, D](self, field: FieldToken[T, D]) -> Value[T, D]: ...
    def _set(self, fields: Mapping[str, Any]) -> Plan[list[M]]: ...
    def _link(self, players: Mapping[str, Any], *, remove: bool) -> Plan[list[M]]: ...

class ExplainedType(TypedDict):
    """One possible schema type."""

    kind: Literal["entity", "relation", "attribute"]
    label: str

class ExplainedBinding(TypedDict):
    """Binding identity, provider variable, and possible schema types."""

    id: int
    variable: str
    possible_types: list[ExplainedType]

class ExplainedInput(TypedDict):
    """Input declaration without its transported values."""

    public_name: str
    value_type: Literal[
        "string",
        "long",
        "double",
        "boolean",
        "date",
        "datetime",
        "datetime_tz",
        "decimal",
        "duration",
    ]
    optional: bool

class ExplainedFingerprint(TypedDict):
    """Canonical plan-shape fingerprint, excluding transported caller values."""

    algorithm: str
    canonicalization: str
    digest: str
    domain: str

class ExplainedOperation(TypedDict):
    """Terminal kind and optional write result kind."""

    kind: Literal["rows", "count", "exists", "write"]
    returns: NotRequired[Literal["rows", "matched"]]

class ExplainedGiven(TypedDict):
    """Transport size without the input values."""

    row_count: int
    canonical_bytes: int

@dataclass(frozen=True)
class PlanExplanation:
    """Exact provider program. Given values are omitted; plan constants remain."""

    fingerprint: ExplainedFingerprint
    format: str
    required_capabilities: list[str]
    operation: ExplainedOperation
    bindings: list[ExplainedBinding]
    inputs: list[ExplainedInput]
    given: ExplainedGiven
    statements: list[str]
    read_statements: int
    write_statements: int

class ExplainedPlan(TypedDict):
    """One plan's explanation inside a program step; `PlanExplanation`'s JSON."""

    fingerprint: ExplainedFingerprint
    format: str
    required_capabilities: list[str]
    operation: ExplainedOperation
    bindings: list[ExplainedBinding]
    inputs: list[ExplainedInput]
    given: ExplainedGiven
    statements: list[str]
    read_statements: int
    write_statements: int

class ExplainedStatementCount(TypedDict):
    """Statement bounds over the possible branches; `max` is None when unbounded."""

    min: int
    max: int | None

class ExplainedTemplateGiven(TypedDict):
    """Authored template rows; runtime sizes stay unknown until answers bind."""

    template_rows: int
    row_count: int | None
    canonical_bytes: int | None

class ExplainedProvisional(TypedDict):
    """Query limits assumed before a proxy policy was negotiated."""

    assumed_query_limits: dict[str, int]

class ExplainedBoundStep(TypedDict):
    """An exact rendered provider program."""

    kind: Literal["bound"]
    plan: ExplainedPlan
    statement_kinds: list[Literal["read", "write"]]
    inlined_inputs: list[str]

class ExplainedProviderStatementStep(TypedDict):
    """One physical dispatch of a plan whose snapshot and mutation are separated."""

    kind: Literal["provider_statement"]
    statement_kind: Literal["read", "write"]
    inlined_inputs: list[str]
    plan: ExplainedPlan

class ExplainedResultTemplateStep(TypedDict):
    """A plan template bound to preceding answers at execution."""

    kind: Literal["result_template"]
    plan: JsonValue
    fingerprint: ExplainedFingerprint
    result_refs: list[JsonValue]
    given: ExplainedTemplateGiven
    dependency: JsonValue
    read_statements: int
    write_statements: int

class ExplainedGuardStep(TypedDict):
    """A dispatched guard whose evidence must hold before the next step."""

    kind: Literal["guard"]
    condition: JsonValue
    known: bool | None
    step: ExplainedStep

class ExplainedScopeStep(TypedDict):
    """A nested program with local result-slot identities."""

    kind: Literal["scope"]
    steps: list[ExplainedStep]

class ExplainedConditionalStep(TypedDict):
    """Provider evidence chooses one branch at execution."""

    kind: Literal["conditional"]
    condition: JsonValue
    known: bool | None
    when_true: list[ExplainedStep]
    when_false: list[ExplainedStep]

class ExplainedDeferredProgramStep(TypedDict):
    """A native builder that constructs its plans from lookup evidence."""

    kind: Literal["deferred_program"]
    template: JsonValue
    read_statements: ExplainedStatementCount
    write_statements: ExplainedStatementCount

type ExplainedStep = (
    ExplainedBoundStep
    | ExplainedProviderStatementStep
    | ExplainedResultTemplateStep
    | ExplainedGuardStep
    | ExplainedScopeStep
    | ExplainedConditionalStep
    | ExplainedDeferredProgramStep
)

@dataclass(frozen=True)
class ExecutionProgramExplanation:
    """The ordered program one call sends (`typebridge.execution-program-explanation/v1`).

    Given values are omitted; embedded plan constants remain. Returned by
    every explain view and by `Plan.explain_program`, with the same JSON in
    every SDK.
    """

    format: str
    fingerprint: ExplainedFingerprint
    steps: list[ExplainedStep]
    read_statements: ExplainedStatementCount
    write_statements: ExplainedStatementCount
    provisional: ExplainedProvisional | None = None
    possible_statement_limit_refusal: int | None = None

    @classmethod
    def from_json(cls, text: str) -> ExecutionProgramExplanation:
        """Decode the canonical JSON a native explain call returns."""
        ...

class Plan[R](_Plan[R]):
    def explain(self) -> PlanExplanation: ...
    def explain_program(self) -> ExecutionProgramExplanation:
        """Inspect every plan this plan stages, in order, without provider I/O."""
        ...
    def __new__(
        cls, plan: _Plan[R] | None = None, *, query_limits: QueryLimits | None = None
    ) -> Self: ...
    def __init__(
        self, plan: _Plan[R] | None = None, *, query_limits: QueryLimits | None = None
    ) -> None: ...
    def __enter__(self) -> Plan[Matched]: ...
    def __exit__(self, *exc: object) -> None: ...
    def require(self, *conditions: Condition) -> None: ...
    def count(self) -> Plan[int]: ...
    @overload
    def returning[A, DA](self, a: Value[A, DA] | Handle[A], /) -> Plan[list[tuple[A]]]: ...
    @overload
    def returning[A, B, DA, DB](
        self, a: Value[A, DA] | Handle[A], b: Value[B, DB] | Handle[B], /
    ) -> Plan[list[tuple[A, B]]]: ...
    @overload
    def returning[A, B, C, DA, DB, DC](
        self,
        a: Value[A, DA] | Handle[A],
        b: Value[B, DB] | Handle[B],
        c: Value[C, DC] | Handle[C],
        /,
    ) -> Plan[list[tuple[A, B, C]]]: ...
    @overload
    def returning(self) -> Plan[list[tuple[()]]]: ...
    @overload
    def returning(
        self,
        a: _ReturningColumn,
        b: _ReturningColumn,
        c: _ReturningColumn,
        d: _ReturningColumn,
        /,
        *rest: _ReturningColumn,
    ) -> Plan[list[tuple[object, ...]]]: ...
    def exists(self) -> Plan[bool]: ...
    def bind(self, rows: Iterable[Iterable[_InputCell]]) -> Plan[R]: ...
    @staticmethod
    def builder() -> PlanBuilder: ...
    @staticmethod
    def template(*, query_limits: QueryLimits | None = None) -> PlanTemplate: ...

class PlanTemplate(Plan[Matched], _Inputs):
    def __init__(self, *, query_limits: QueryLimits | None = None) -> None: ...
    def __enter__(self) -> Self: ...

_MISSING: Any

def _match[H: Handle[Any]](
    model: type[object],
    handle: type[H],
    authority: PlanAuthority,
    key_field: str | None,
    key: object,
    fields: Mapping[str, object],
    *,
    subtypes: bool = False,
    iid: Iid | None = None,
) -> H: ...
def _insert[M](
    model: type[M],
    authority: PlanAuthority,
    fields: Mapping[str, object],
    players: Mapping[str, object],
    *,
    put: bool = False,
) -> Plan[list[M]]: ...
def _bulk_insert[M](
    model: type[M],
    authority: PlanAuthority,
    rows: Iterable[Mapping[str, object]],
    *,
    put: bool = False,
) -> Plan[list[M]]: ...
