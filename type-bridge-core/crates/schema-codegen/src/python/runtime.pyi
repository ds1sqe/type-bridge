from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass
from enum import Enum, StrEnum
from typing import ClassVar, Literal, Never, TypedDict, Unpack, overload

from type_bridge_core import (
    Iid,
    PlanAuthority,
    ProxyConnection,
    PyRuntimeProjection,
    QueryCancellation,
    QueryExecutionResourceLimits,
    QueryLimits,
)
from type_bridge_core import Transaction as StagedTransaction

from type_bridge._runtime_projection import GeneratedEntityProjection, GeneratedRelationProjection
from type_bridge.migration import MigrationTransaction
from type_bridge.plan import ExecutionProgramExplanation
from type_bridge.plan import FieldToken as _AuthoringFieldToken
from type_bridge.session import Database, TransactionContext
from type_bridge.write_result import BatchWriteResult as BatchWriteResult
from type_bridge.write_result import WriteResult as WriteResult

from ._query import DirectQueryConnection, QuerySession

type _OwnerLookup = Literal[
    "eq",
    "exact",
    "ne",
    "gt",
    "gte",
    "lt",
    "lte",
    "contains",
    "startswith",
    "endswith",
    "regex",
    "in",
    "present",
]

class _CanonicalCodecOptions(TypedDict, total=False):
    cancellation: QueryCancellation | None
    timeout_milliseconds: int | None
    max_input_bytes: int | None
    max_output_bytes: int | None
    max_depth: int | None
    max_members: int | None

class CreateAbsent(Enum):
    ABSENT = 0

CREATE_ABSENT = CreateAbsent.ABSENT

class FieldToken[OwnerT: ModelBase, AttributeT: AttributeBase]:
    owner: type[OwnerT]
    fact: Mapping[str, object]
    def _field_value_invariant(self, value: AttributeT) -> AttributeT: ...

class _PlanFieldToken[OwnerT: ModelBase, AttributeT: AttributeBase, T, Domain](
    FieldToken[OwnerT, AttributeT], _AuthoringFieldToken[T, Domain]
): ...

def plan_authority() -> PlanAuthority: ...

class RoleToken[OwnerT: ModelBase, PlayerT_co: ModelBase, CompatibleBindingT_contra]:
    owner: type[OwnerT]
    fact: Mapping[str, object]
    def _accepts_binding(self, binding: CompatibleBindingT_contra) -> None: ...

class FunctionRef[**P, R_co]:
    def __new__(cls) -> Never: ...

def function_identity_for_query(
    function: FunctionRef[..., object],
) -> tuple[str, Mapping[str, object]]: ...
def function_ref_for_projection(
    function_id: str,
    signature: Mapping[str, object],
) -> FunctionRef[..., object]: ...

class ModelBase:
    __projection__: Mapping[str, object]
    __runtime_projection__: PyRuntimeProjection
    __type_id__: str
    __model_form__: str
    __plan_roles__: ClassVar[Sequence[tuple[object, bool]]]
    @property
    def iid(self) -> Iid | None: ...
    @property
    def deleted(self) -> bool: ...
    @classmethod
    def manager[ModelT: ModelBase](
        cls: type[ModelT],
        connection: Database | TransactionContext | MigrationTransaction | ProxyConnection,
    ) -> ProjectedModelManager[ModelT]: ...
    @overload
    @classmethod
    def query[ModelT: ModelBase](
        cls: type[ModelT],
        connection: StagedTransaction,
        *,
        resources: QueryExecutionResourceLimits | None = ...,
        cancellation: QueryCancellation | None = ...,
        query_limits: QueryLimits | None = ...,
    ) -> QuerySession[Literal[True]]: ...
    @overload
    @classmethod
    def query[ModelT: ModelBase](
        cls: type[ModelT],
        connection: DirectQueryConnection,
        *,
        resources: QueryExecutionResourceLimits | None = ...,
        cancellation: QueryCancellation | None = ...,
        query_limits: QueryLimits | None = ...,
    ) -> QuerySession[Literal[False]]: ...
    def runtime_values(self) -> dict[str, object]: ...
    def encode_create(self, **options: Unpack[_CanonicalCodecOptions]) -> bytes: ...
    @classmethod
    def decode_create[ModelT: ModelBase](
        cls: type[ModelT], data: bytes, **options: Unpack[_CanonicalCodecOptions]
    ) -> ModelT: ...
    def encode_snapshot(self, **options: Unpack[_CanonicalCodecOptions]) -> bytes: ...
    @classmethod
    def decode_snapshot[ModelT: ModelBase](
        cls: type[ModelT], data: bytes, **options: Unpack[_CanonicalCodecOptions]
    ) -> ModelT: ...
    def initialize_runtime_values(
        self,
        values: Mapping[str, object],
    ) -> None: ...
    def attach_runtime_iid(self, iid: Iid) -> None: ...

def require_live(instance: ModelBase) -> None: ...

class AttributeBase(ModelBase):
    @property
    def value(self) -> object: ...
    @property
    def canonical(self) -> str | None: ...
    def runtime_attribute_value(self) -> object: ...
    def encode_attribute(self, **options: Unpack[_CanonicalCodecOptions]) -> bytes: ...
    @classmethod
    def decode_attribute[AttributeT: AttributeBase](
        cls: type[AttributeT], data: bytes, **options: Unpack[_CanonicalCodecOptions]
    ) -> AttributeT: ...
    def initialize_runtime_attribute(self, value: object, scalar: str) -> None: ...
    @classmethod
    def _from_validated_query_value(cls, value: object) -> AttributeBase: ...
    @classmethod
    @overload
    def owners[AttributeT: AttributeBase](
        cls: type[AttributeT],
        connection: Database | TransactionContext,
        value: object = ...,
        *,
        kind: Literal["entity"],
        lookup: _OwnerLookup = ...,
    ) -> list[EntityBase]: ...
    @classmethod
    @overload
    def owners[AttributeT: AttributeBase](
        cls: type[AttributeT],
        connection: Database | TransactionContext,
        value: object = ...,
        *,
        kind: Literal["relation"],
        lookup: _OwnerLookup = ...,
    ) -> list[RelationBase]: ...

def attribute_scalar_domain(attribute: type[AttributeBase]) -> str: ...
def wrap_attribute_input(
    attribute: type[AttributeBase], scalar: str, item: object
) -> AttributeBase: ...
def model_is_abstract(model: type[ModelBase]) -> bool: ...
def attribute_model_for_query_label(label: str) -> type[AttributeBase]: ...

class TextAttributeBase(AttributeBase): ...
class OrderedAttributeBase(AttributeBase): ...
class BooleanAttributeBase(AttributeBase): ...
class DateAttributeBase(OrderedAttributeBase): ...
class DateTimeAttributeBase(OrderedAttributeBase): ...
class DateTimeTzAttributeBase(OrderedAttributeBase): ...
class DecimalAttributeBase(OrderedAttributeBase): ...
class DurationAttributeBase(AttributeBase): ...

class LongAttributeBase(OrderedAttributeBase):
    @property
    def value(self) -> int: ...

class DoubleAttributeBase(OrderedAttributeBase):
    @property
    def value(self) -> float: ...

class EntityBase(ModelBase, GeneratedEntityProjection):
    @classmethod
    def has[AttributeT: AttributeBase](
        cls,
        connection: Database | TransactionContext,
        attribute: type[AttributeT],
        value: object = ...,
        *,
        lookup: _OwnerLookup = ...,
    ) -> list[EntityBase]: ...

class RelationBase(ModelBase, GeneratedRelationProjection):
    @classmethod
    def has[AttributeT: AttributeBase](
        cls,
        connection: Database | TransactionContext,
        attribute: type[AttributeT],
        value: object = ...,
        *,
        lookup: _OwnerLookup = ...,
    ) -> list[RelationBase]: ...

class CrudEvent(Enum):
    PRE_INSERT = "pre_insert"
    POST_INSERT = "post_insert"
    PRE_UPDATE = "pre_update"
    POST_UPDATE = "post_update"
    PRE_DELETE = "pre_delete"
    POST_DELETE = "post_delete"
    PRE_PUT = "pre_put"
    POST_PUT = "post_put"

class HookCancelled(Exception):  # noqa: N818 - stable generated runtime API
    reason: str
    event: CrudEvent | None
    hook: CrudHook[Never] | None
    def __init__(
        self,
        reason: str = "",
        *,
        event: CrudEvent | None = None,
        hook: CrudHook[Never] | None = None,
    ) -> None: ...

class CrudHook[ModelT: ModelBase]:
    def should_run(self, event: CrudEvent, sender: type[ModelT]) -> bool: ...
    def pre_insert(self, sender: type[ModelT], instance: ModelT) -> None: ...
    def post_insert(self, sender: type[ModelT], instance: ModelT) -> None: ...
    def pre_update(self, sender: type[ModelT], instance: ModelT) -> None: ...
    def post_update(self, sender: type[ModelT], instance: ModelT) -> None: ...
    def pre_delete(self, sender: type[ModelT], instance: ModelT) -> None: ...
    def post_delete(self, sender: type[ModelT], instance: ModelT) -> None: ...
    def pre_put(self, sender: type[ModelT], instance: ModelT) -> None: ...
    def post_put(self, sender: type[ModelT], instance: ModelT) -> None: ...

class ProjectedModelNotFoundError(LookupError): ...

class ProjectedManagerComparison(StrEnum):
    EQ = "eq"
    NE = "ne"
    LT = "lt"
    LE = "le"
    GT = "gt"
    GE = "ge"

class ProjectedModelFilter[ModelT: ModelBase]:
    def where[AttributeT: AttributeBase](
        self,
        field: FieldToken[ModelT, AttributeT],
        comparison: ProjectedManagerComparison,
        value: AttributeT,
    ) -> ProjectedModelFilter[ModelT]: ...
    def update(self, instance: ModelT) -> WriteResult[ModelT]: ...
    def delete(self) -> None: ...
    def all(self) -> list[ModelT]: ...
    def first(self) -> ModelT | None: ...
    def count(self) -> int: ...
    def exists(self) -> bool: ...
    @property
    def explain(self) -> FilterExplain[ModelT]:
        """This filter's terminals, returning the program each would send."""
        ...

class FilterExplain[ModelT: ModelBase]:
    """The terminals of one filter, explained instead of executed, without provider I/O."""
    def update(self, instance: ModelT) -> ExecutionProgramExplanation: ...
    def delete(self) -> ExecutionProgramExplanation: ...
    def all(self) -> ExecutionProgramExplanation: ...
    def first(self) -> ExecutionProgramExplanation: ...
    def count(self) -> ExecutionProgramExplanation: ...
    def exists(self) -> ExecutionProgramExplanation: ...

class ManagerExplain[ModelT: ModelBase]:
    """The terminals of one manager, explained instead of executed.

    No provider I/O; CRUD hooks never run.
    """
    def insert(self, instance: ModelT) -> ExecutionProgramExplanation: ...
    def insert_many(self, instances: Sequence[ModelT]) -> ExecutionProgramExplanation: ...
    def put(self, instance: ModelT) -> ExecutionProgramExplanation: ...
    def put_many(self, instances: Sequence[ModelT]) -> ExecutionProgramExplanation: ...
    def update(self, instance: ModelT) -> ExecutionProgramExplanation: ...
    def update_many(self, instances: Sequence[ModelT]) -> ExecutionProgramExplanation: ...
    def delete(
        self, instance_or_iid: ModelT | Iid | None = None
    ) -> ExecutionProgramExplanation: ...
    def delete_returning(self, instance: ModelT) -> ExecutionProgramExplanation: ...
    def delete_many_returning(self, instances: Sequence[ModelT]) -> ExecutionProgramExplanation: ...
    def delete_many(
        self,
        instances: Sequence[ModelT],
        *,
        strict: bool = False,
    ) -> ExecutionProgramExplanation: ...
    def all(self) -> ExecutionProgramExplanation: ...
    def first(self) -> ExecutionProgramExplanation: ...
    def count(self) -> ExecutionProgramExplanation: ...
    def exists(self) -> ExecutionProgramExplanation: ...
    def get_by_iid(self, iid: Iid) -> ExecutionProgramExplanation: ...

class ProjectedModelManager[ModelT: ModelBase]:
    def add_hook(self, hook: CrudHook[ModelT]) -> ProjectedModelManager[ModelT]: ...
    def remove_hook(self, hook: CrudHook[ModelT]) -> None: ...
    def insert(self, instance: ModelT) -> WriteResult[ModelT]: ...
    def insert_many(self, instances: Sequence[ModelT]) -> BatchWriteResult[ModelT]: ...
    def put(self, instance: ModelT) -> WriteResult[ModelT]: ...
    def put_many(self, instances: Sequence[ModelT]) -> BatchWriteResult[ModelT]: ...
    def update(self, instance: ModelT) -> WriteResult[ModelT]: ...
    def update_many(self, instances: Sequence[ModelT]) -> BatchWriteResult[ModelT]: ...
    @overload
    def delete(self, instance_or_iid: ModelT) -> ModelT: ...
    @overload
    def delete(self, instance_or_iid: Iid) -> None: ...
    @overload
    def delete(self) -> None: ...
    def delete_returning(self, instance: ModelT) -> WriteResult[ModelT]: ...
    def delete_many_returning(self, instances: Sequence[ModelT]) -> BatchWriteResult[ModelT]: ...
    def delete_many(
        self,
        instances: Sequence[ModelT],
        *,
        strict: bool = False,
    ) -> list[ModelT]: ...
    def filter(
        self,
        *,
        iid: Iid = ...,
        _iid: Iid = ...,
        iid__eq: Iid = ...,
        _iid__eq: Iid = ...,
        iid__in: Iterable[Iid] = ...,
        _iid__in: Iterable[Iid] = ...,
        **filters: object,
    ) -> ProjectedModelManager[ModelT]: ...
    @overload
    def where(self) -> ProjectedModelFilter[ModelT]: ...
    @overload
    def where[AttributeT: AttributeBase](
        self,
        field: FieldToken[ModelT, AttributeT],
        comparison: ProjectedManagerComparison,
        value: AttributeT,
    ) -> ProjectedModelFilter[ModelT]: ...
    def all(self) -> list[ModelT]: ...
    def first(self) -> ModelT | None: ...
    def count(self) -> int: ...
    def exists(self) -> bool: ...
    def get_by_iid(self, iid: Iid) -> ModelT | None: ...
    @property
    def explain(self) -> ManagerExplain[ModelT]:
        """This manager's terminals, returning the program each would send; no hook runs."""
        ...

class ReferenceBase:
    __projection__: Mapping[str, object]
    __type_id__: str
    __model_form__: str
    @property
    def iid(self) -> Iid | None: ...
    def runtime_values(self) -> dict[str, object]: ...
    def encode_reference(self, **options: Unpack[_CanonicalCodecOptions]) -> bytes: ...
    @classmethod
    def decode_reference[ReferenceT: ReferenceBase](
        cls: type[ReferenceT], data: bytes, **options: Unpack[_CanonicalCodecOptions]
    ) -> ReferenceT: ...
    def initialize_runtime_reference(
        self,
        iid: Iid | None,
        values: Mapping[str, object],
    ) -> None: ...

class StructValueBase:
    __struct_id__: str
    __runtime_projection__: PyRuntimeProjection
    def encode(self, **options: Unpack[_CanonicalCodecOptions]) -> bytes: ...
    @classmethod
    def decode[StructT: StructValueBase](
        cls: type[StructT], data: bytes, **options: Unpack[_CanonicalCodecOptions]
    ) -> StructT: ...

def encode_archive(records: Sequence[bytes]) -> bytes: ...
def decode_archive(data: bytes) -> list[bytes]: ...
def encode_archive_controlled(
    records: Sequence[bytes],
    *,
    cancellation: QueryCancellation | None = ...,
    timeout_milliseconds: int | None = ...,
    max_input_bytes: int | None = ...,
    max_output_bytes: int | None = ...,
    max_depth: int | None = ...,
    max_records: int | None = ...,
    max_members: int | None = ...,
) -> bytes: ...
def decode_archive_controlled(
    data: bytes,
    *,
    cancellation: QueryCancellation | None = ...,
    timeout_milliseconds: int | None = ...,
    max_input_bytes: int | None = ...,
    max_output_bytes: int | None = ...,
    max_depth: int | None = ...,
    max_records: int | None = ...,
    max_members: int | None = ...,
) -> list[bytes]: ...

class FieldDescriptor[
    OwnerT: ModelBase,
    AttributeT: AttributeBase,
    ReadT_co,
    AssignT_contra,
    PlanScalarT,
    Domain,
]:
    @overload
    def __get__[AccessOwnerT: ModelBase](
        self,
        instance: None,
        owner: type[AccessOwnerT],
    ) -> _PlanFieldToken[AccessOwnerT, AttributeT, PlanScalarT, Domain]: ...
    @overload
    def __get__(
        self,
        instance: OwnerT,
        owner: type[OwnerT] | None = ...,
    ) -> ReadT_co: ...
    def __set__(
        self,
        instance: OwnerT,
        value: AssignT_contra,
    ) -> None: ...

class RoleDescriptor[
    OwnerT: ModelBase,
    PlayerT_co: ModelBase,
    CompatibleBindingT_contra,
    ReadT_co,
    AssignT_contra,
]:
    @overload
    def __get__[AccessOwnerT: ModelBase](
        self,
        instance: None,
        owner: type[AccessOwnerT],
    ) -> RoleToken[AccessOwnerT, PlayerT_co, CompatibleBindingT_contra]: ...
    @overload
    def __get__(
        self,
        instance: OwnerT,
        owner: type[OwnerT] | None = ...,
    ) -> ReadT_co: ...
    def __set__(
        self,
        instance: OwnerT,
        value: AssignT_contra,
    ) -> None: ...

def load_mapping(source: str) -> Mapping[str, object]: ...
def initialize_model(
    instance: ModelBase,
    values: Mapping[str, object],
) -> None: ...
def initialize_reference(
    instance: ReferenceBase,
    iid: Iid,
    values: Mapping[str, object],
) -> None: ...
def initialize_attribute(
    instance: AttributeBase,
    value: object,
    scalar: str,
) -> None: ...
def freeze_struct(
    instance: StructValueBase,
    values: Mapping[str, object],
) -> None: ...
def install_model(
    owner: type[ModelBase],
    reference: type[ReferenceBase] | None,
    projection: Mapping[str, object],
) -> None: ...
def install_runtime_projection(
    projection_json: str,
    semantic_fingerprint_json: str,
    projection_fingerprint_json: str,
    models: Sequence[tuple[type[ModelBase], type[ReferenceBase] | None]],
    schema_authority: bytes,
    structs: Sequence[type[StructValueBase]] = ...,
) -> None: ...

class DirectTlsMode(StrEnum):
    DISABLED = "disabled"
    NATIVE_ROOTS = "native_roots"
    CUSTOM_ROOT = "custom_root"

@dataclass(frozen=True, slots=True, repr=False)
class DirectConnectionPolicy:
    endpoint: str
    database: str
    username: str | None = ...
    password: str | None = ...
    http_port: int = ...
    tls: DirectTlsMode = ...
    tls_root_ca: str | None = ...
    connection_limits: QueryExecutionResourceLimits | None = ...
    answer_limits: QueryExecutionResourceLimits | None = ...
    query_limits: QueryLimits | None = ...

def connect(
    policy: DirectConnectionPolicy,
    *,
    cancellation: QueryCancellation | None = ...,
) -> Database: ...
