from __future__ import annotations

import json
import logging
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta
from decimal import Decimal
from enum import Enum, StrEnum
from typing import (
    TYPE_CHECKING,
    ClassVar,
    Literal,
    Never,
    Protocol,
    Self,
    TypedDict,
    TypeGuard,
    Unpack,
    cast,
    overload,
    runtime_checkable,
)
from weakref import ReferenceType, ref

from type_bridge_core import (
    Iid,
    MatchRequestError,
    QueryCancellation,
    QueryExecutionResourceLimits,
    QueryLimits,
    canonical_enum_spelling,
)

from type_bridge._runtime_projection import GeneratedEntityProjection, GeneratedRelationProjection
from type_bridge.plan import ExecutionProgramExplanation
from type_bridge.plan import FieldToken as _AuthoringFieldToken
from type_bridge.write_result import BatchWriteResult, WriteResult

if TYPE_CHECKING:
    from type_bridge_core import (
        PlanAuthority,
        ProxyConnection,
        PyProjectedManagerFilter,
        PyProjectedModelManager,
        PyRuntimeProjection,
        QueryCancellation,
        QueryExecutionResourceLimits,
        QueryLimits,
    )

    from type_bridge.migration import MigrationTransaction
    from type_bridge.session import Database, TransactionContext

    from ._query import QueryConnection, QuerySession


logger = logging.getLogger(__name__)


class _CanonicalCodecOptions(TypedDict, total=False):
    cancellation: QueryCancellation | None
    timeout_milliseconds: int | None
    max_input_bytes: int | None
    max_output_bytes: int | None
    max_depth: int | None
    max_members: int | None


def _is_object_dict(value: object) -> TypeGuard[dict[object, object]]:
    return isinstance(value, dict)


def _is_string_mapping(value: object) -> TypeGuard[dict[str, object]]:
    if not _is_object_dict(value):
        return False
    return all(isinstance(key, str) for key in value)


def _mapping(value: object) -> Mapping[str, object]:
    if not _is_string_mapping(value):
        raise TypeError("projected metadata value is not a string-keyed mapping")
    return value


def _is_object_list(value: object) -> TypeGuard[list[object]]:
    return isinstance(value, list)


def _is_object_sequence(value: object) -> TypeGuard[Sequence[object]]:
    return isinstance(value, Sequence)


def _is_object_tuple(value: object) -> TypeGuard[tuple[object, ...]]:
    return isinstance(value, tuple)


def _sequence(value: object) -> tuple[object, ...]:
    if not _is_object_list(value):
        raise TypeError("projected metadata value is not a list")
    return tuple(value)


def _string(value: object) -> str:
    if not isinstance(value, str):
        raise TypeError("projected metadata value is not a string")
    return value


def _boolean(value: object) -> bool:
    if not isinstance(value, bool):
        raise TypeError("projected metadata value is not a boolean")
    return value


def _canonical(value: object) -> str:
    return json.dumps(value, sort_keys=True, separators=(",", ":"))


def load_mapping(source: str) -> Mapping[str, object]:
    value: object = json.loads(source)
    return _mapping(value)


class FieldToken:
    __slots__ = ("owner", "fact", "__weakref__")

    def __init__(
        self,
        owner: type[ModelBase],
        fact: Mapping[str, object],
    ) -> None:
        self.owner = owner
        self.fact = fact


class _PlanFieldToken(FieldToken, _AuthoringFieldToken[object]):
    __slots__ = ()


def plan_authority() -> PlanAuthority:
    from . import schema_authority

    return schema_authority()


_issued_field_tokens: dict[
    int, tuple[ReferenceType[_PlanFieldToken], type[ModelBase], str, str]
] = {}


def _issue_field_token(
    owner: type[ModelBase],
    name: str,
    fact: Mapping[str, object],
) -> FieldToken:
    token = _PlanFieldToken(owner, fact)
    token_id = id(token)

    def forget(reference: ReferenceType[_PlanFieldToken]) -> None:
        issued = _issued_field_tokens.get(token_id)
        if issued is not None and issued[0] is reference:
            del _issued_field_tokens[token_id]

    token_reference = ref(token, forget)
    _issued_field_tokens[token_id] = (
        token_reference,
        owner,
        name,
        _canonical(fact),
    )
    return token


class RoleToken:
    __slots__ = ("owner", "fact")

    def __init__(
        self,
        owner: type[ModelBase],
        fact: Mapping[str, object],
    ) -> None:
        self.owner = owner
        self.fact = fact


_FUNCTION_REF_BRAND = object()
_function_refs: dict[FunctionRef, tuple[str, Mapping[str, object]]]


class FunctionRef:
    __slots__ = ()

    def __init__(
        self,
        brand: object,
        function_id: str,
        signature: Mapping[str, object],
    ) -> None:
        if brand is not _FUNCTION_REF_BRAND:
            raise TypeError("schema-function tokens can only be created by generated code")
        _function_refs[self] = (function_id, signature)


_function_refs = {}


class CreateAbsent(Enum):
    ABSENT = 0


CREATE_ABSENT = CreateAbsent.ABSENT


def function_ref_for_projection(
    function_id: str,
    signature: Mapping[str, object],
) -> FunctionRef:
    return FunctionRef(_FUNCTION_REF_BRAND, function_id, signature)


def function_identity_for_query(function: FunctionRef) -> tuple[str, Mapping[str, object]]:
    identity = _function_refs.get(function)
    if type(function) is not FunctionRef or identity is None:
        raise TypeError("schema-function token is not installed by this generated package")
    return identity


class ModelBase:
    __slots__ = ("_iid", "_values")
    __projection__: Mapping[str, object]
    __runtime_projection__: PyRuntimeProjection
    __type_id__: str
    __model_form__: str
    __plan_roles__: ClassVar[Sequence[tuple[object, bool]]]
    _iid: Iid | None
    _values: dict[str, object]

    @property
    def iid(self) -> Iid | None:
        """The retained identifier; reading it does not parse or copy its text."""
        return self._iid

    @property
    def deleted(self) -> bool:
        return self.__runtime_projection__.instance_deleted(self)

    @classmethod
    def manager(
        cls,
        connection: Database | TransactionContext | MigrationTransaction | ProxyConnection,
    ) -> ProjectedModelManager[Self]:
        from type_bridge._runtime_projection import projected_manager_for

        projection = cls.__dict__.get("__runtime_projection__")
        if projection is None:
            raise RuntimeError("generated model package has no installed runtime projection")
        native = projected_manager_for(projection, cls, connection)
        return ProjectedModelManager(cls, native)

    @classmethod
    def query(
        cls,
        connection: QueryConnection,
        *,
        resources: QueryExecutionResourceLimits | None = None,
        cancellation: QueryCancellation | None = None,
        query_limits: QueryLimits | None = None,
    ) -> QuerySession[bool]:
        from ._query import QuerySession

        return QuerySession(
            connection,
            resources=resources,
            cancellation=cancellation,
            query_limits=query_limits,
        )

    def runtime_values(self) -> dict[str, object]:
        return self._values

    def encode_create(self, **options: Unpack[_CanonicalCodecOptions]) -> bytes:
        return self.__runtime_projection__.encode_record_controlled(
            "create", type(self), self, **options
        )

    @classmethod
    def decode_create(cls, data: bytes, **options: Unpack[_CanonicalCodecOptions]) -> Self:
        return cast(
            Self,
            cls.__runtime_projection__.decode_record_controlled("create", cls, data, **options),
        )

    def encode_snapshot(self, **options: Unpack[_CanonicalCodecOptions]) -> bytes:
        return self.__runtime_projection__.encode_record_controlled(
            "snapshot", type(self), self, **options
        )

    @classmethod
    def decode_snapshot(cls, data: bytes, **options: Unpack[_CanonicalCodecOptions]) -> Self:
        return cast(
            Self,
            cls.__runtime_projection__.decode_record_controlled("snapshot", cls, data, **options),
        )

    def initialize_runtime_values(
        self,
        values: Mapping[str, object],
    ) -> None:
        self._iid = None
        self._values = dict(values)

    def attach_runtime_iid(self, iid: Iid) -> None:
        if type(iid) is not Iid:
            raise TypeError("projected IID must be an Iid")
        self._iid = iid


def require_live(instance: ModelBase) -> None:
    """Refuse mutations of a deleted generated-model snapshot."""
    if instance.deleted:
        raise ValueError("thing_deleted: a deleted snapshot cannot be mutated")


class CrudEvent(Enum):
    PRE_INSERT = "pre_insert"
    POST_INSERT = "post_insert"
    PRE_UPDATE = "pre_update"
    POST_UPDATE = "post_update"
    PRE_DELETE = "pre_delete"
    POST_DELETE = "post_delete"
    PRE_PUT = "pre_put"
    POST_PUT = "post_put"


class HookCancelled(Exception):  # noqa: N818 - intentional control-flow identity
    def __init__(
        self,
        reason: str = "",
        *,
        event: CrudEvent | None = None,
        hook: CrudHook[Never] | None = None,
    ) -> None:
        self.reason = reason
        self.event = event
        self.hook = hook
        super().__init__(reason)


class CrudHook[ModelT: ModelBase]:
    """Subclass and override only the generated-model lifecycle methods needed."""

    def should_run(self, event: CrudEvent, sender: type[ModelT]) -> bool:
        return True

    def pre_insert(self, sender: type[ModelT], instance: ModelT) -> None:
        pass

    def post_insert(self, sender: type[ModelT], instance: ModelT) -> None:
        pass

    def pre_update(self, sender: type[ModelT], instance: ModelT) -> None:
        pass

    def post_update(self, sender: type[ModelT], instance: ModelT) -> None:
        pass

    def pre_delete(self, sender: type[ModelT], instance: ModelT) -> None:
        pass

    def post_delete(self, sender: type[ModelT], instance: ModelT) -> None:
        pass

    def pre_put(self, sender: type[ModelT], instance: ModelT) -> None:
        pass

    def post_put(self, sender: type[ModelT], instance: ModelT) -> None:
        pass


class ProjectedModelNotFoundError(LookupError):
    """A strict generated-manager mutation could not resolve one input."""


class ProjectedManagerComparison(StrEnum):
    """Closed comparison algebra for canonical generated-manager filters."""

    EQ = "eq"
    NE = "ne"
    LT = "lt"
    LE = "le"
    GT = "gt"
    GE = "ge"


_MISSING = object()


class ProjectedModelFilter[ModelT: ModelBase]:
    """Persistent exact-model filter with identity-strict ``first``."""

    __slots__ = ("_model", "_native")

    def __init__(
        self,
        model: type[ModelT],
        native: PyProjectedManagerFilter,
    ) -> None:
        self._model = model
        self._native = native

    def where(
        self,
        field: FieldToken | object,
        comparison: ProjectedManagerComparison | object,
        value: object,
    ) -> ProjectedModelFilter[ModelT]:
        if not isinstance(comparison, ProjectedManagerComparison):
            raise TypeError("canonical manager comparison must use ProjectedManagerComparison")
        issued = _issued_field_tokens.get(id(field)) if isinstance(field, FieldToken) else None
        if issued is None or issued[0]() is not field:
            native = self._native.reject_unissued_field()
        else:
            _, owner, name, metadata_json = issued
            native = self._native.where_field(
                owner,
                name,
                metadata_json,
                comparison.value,
                value,
            )
        return ProjectedModelFilter(self._model, native)

    def update(self, instance: ModelT) -> WriteResult[ModelT]:
        """Replace every match without instance hooks; return all written models."""
        return self._native.update(instance)

    def delete(self) -> None:
        """Delete every match without instance hooks; use instance operations for hooks."""
        self._native.delete()

    def all(self) -> list[ModelT]:
        return cast(list[ModelT], self._native.all())

    def first(self) -> ModelT | None:
        return cast(ModelT | None, self._native.first())

    def count(self) -> int:
        return self._native.count()

    def exists(self) -> bool:
        return self._native.exists()

    @property
    def explain(self) -> FilterExplain[ModelT]:
        """This filter's terminals, returning the program each would send."""
        return FilterExplain(self._native)


class FilterExplain[ModelT: ModelBase]:
    """The terminals of one filter, explained instead of executed.

    Each method takes its terminal's arguments and returns the ordered
    program it would send, without provider I/O.
    """

    __slots__ = ("_native",)

    def __init__(self, native: PyProjectedManagerFilter) -> None:
        self._native = native

    def update(self, instance: ModelT) -> ExecutionProgramExplanation:
        return ExecutionProgramExplanation.from_json(self._native.explain_update(instance))

    def delete(self) -> ExecutionProgramExplanation:
        return ExecutionProgramExplanation.from_json(self._native.explain_delete())

    def all(self) -> ExecutionProgramExplanation:
        return ExecutionProgramExplanation.from_json(self._native.explain_read("all"))

    def first(self) -> ExecutionProgramExplanation:
        return ExecutionProgramExplanation.from_json(self._native.explain_read("first"))

    def count(self) -> ExecutionProgramExplanation:
        return ExecutionProgramExplanation.from_json(self._native.explain_read("count"))

    def exists(self) -> ExecutionProgramExplanation:
        return ExecutionProgramExplanation.from_json(self._native.explain_read("exists"))


class ProjectedModelManager[ModelT: ModelBase]:
    __slots__ = ("_filtered", "_hooks", "_model", "_native")

    def __init__(
        self,
        model: type[ModelT],
        native: PyProjectedModelManager,
        hooks: list[CrudHook[ModelT]] | None = None,
        *,
        filtered: bool = False,
    ) -> None:
        self._model = model
        self._native = native
        self._hooks = [] if hooks is None else hooks
        self._filtered = filtered

    def add_hook(self, hook: CrudHook[ModelT]) -> ProjectedModelManager[ModelT]:
        self._hooks.append(hook)
        return self

    def remove_hook(self, hook: CrudHook[ModelT]) -> None:
        self._hooks.remove(hook)

    def insert(self, instance: ModelT) -> WriteResult[ModelT]:
        self._run_pre(CrudEvent.PRE_INSERT, instance)
        result = self._native.insert(instance)
        self._run_post_many(CrudEvent.POST_INSERT, result.items)
        return result

    def insert_many(self, instances: Sequence[ModelT]) -> BatchWriteResult[ModelT]:
        values = list(instances)
        self._run_pre_many(CrudEvent.PRE_INSERT, values)
        result = self._native.insert_many(values)
        self._run_post_many(CrudEvent.POST_INSERT, result.items)
        return result

    def put(self, instance: ModelT) -> WriteResult[ModelT]:
        self._run_pre(CrudEvent.PRE_PUT, instance)
        result = self._native.put(instance)
        self._run_post_many(CrudEvent.POST_PUT, result.items)
        return result

    def put_many(self, instances: Sequence[ModelT]) -> BatchWriteResult[ModelT]:
        values = list(instances)
        self._run_pre_many(CrudEvent.PRE_PUT, values)
        result = self._native.put_many(values)
        self._run_post_many(CrudEvent.POST_PUT, result.items)
        return result

    def update(self, instance: ModelT) -> WriteResult[ModelT]:
        """Replace a filter selection, or use an instance's IID with instance hooks.

        An attached instance selects ``filter(iid=instance.iid).update(instance)``.
        Filtered updates run no instance hooks.
        """
        if self._filtered:
            return self.where().update(instance)
        self._run_pre(CrudEvent.PRE_UPDATE, instance)
        if instance.iid is None:
            type(instance).__runtime_projection__.validate_create(type(instance), instance)
        result = self._native.update(instance)
        self._run_post_many(CrudEvent.POST_UPDATE, result.items)
        return result

    def update_many(self, instances: Sequence[ModelT]) -> BatchWriteResult[ModelT]:
        values = list(instances)
        self._run_pre_many(CrudEvent.PRE_UPDATE, values)
        result = self._native.update_many(values)
        self._run_post_many(CrudEvent.POST_UPDATE, result.items)
        return result

    @overload
    def delete(self, instance_or_iid: ModelT) -> ModelT: ...

    @overload
    def delete(self, instance_or_iid: Iid) -> None: ...

    @overload
    def delete(self) -> None: ...

    def delete(self, instance_or_iid: ModelT | Iid | None = None) -> ModelT | None:
        """Delete a filter selection, or an explicit instance with hooks.

        An ``Iid`` argument redirects to ``filter(iid=iid).delete()``.
        """
        if instance_or_iid is None:
            if not self._filtered:
                raise TypeError("delete() without an instance requires filter(...)")
            return self.where().delete()
        if isinstance(instance_or_iid, str):
            raise TypeError("delete IID arguments require Iid, not a plain string")
        if isinstance(instance_or_iid, Iid):
            self._native.delete(instance_or_iid)
            return None
        self._run_pre(CrudEvent.PRE_DELETE, instance_or_iid)
        self._native.delete(instance_or_iid)
        self._run_post(CrudEvent.POST_DELETE, instance_or_iid)
        return instance_or_iid

    def delete_returning(self, instance: ModelT) -> WriteResult[ModelT]:
        """Delete an instance and return its stored pre-delete snapshot."""
        self._run_pre(CrudEvent.PRE_DELETE, instance)
        result = cast(
            WriteResult[ModelT], self._native.delete_by_iid_returning(cast(Iid, instance.iid))
        )
        self._run_post_many(CrudEvent.POST_DELETE, result.items)
        return result

    def delete_many_returning(self, instances: Sequence[ModelT]) -> BatchWriteResult[ModelT]:
        """Return existing deletion snapshots in input order."""
        values = list(instances)
        self._run_pre_many(CrudEvent.PRE_DELETE, values)
        snapshots = cast(
            BatchWriteResult[ModelT],
            self._native.delete_many_returning([cast(Iid, value.iid) for value in values]),
        )
        self._run_post_many(CrudEvent.POST_DELETE, snapshots.items)
        return snapshots

    def delete_many(
        self,
        instances: Sequence[ModelT],
        *,
        strict: bool = False,
    ) -> list[ModelT]:
        values = list(instances)
        self._run_pre_many(CrudEvent.PRE_DELETE, values)
        self._native.delete_many([cast(Iid, value.iid) for value in values])
        self._run_post_many(CrudEvent.POST_DELETE, values)
        return values

    def filter(self, **filters: object) -> ProjectedModelManager[ModelT]:
        return ProjectedModelManager(
            self._model,
            self._native.filter(**filters),
            self._hooks,
            filtered=True,
        )

    def where(
        self,
        field: FieldToken | object = _MISSING,
        comparison: ProjectedManagerComparison | object = _MISSING,
        value: object = _MISSING,
    ) -> ProjectedModelFilter[ModelT]:
        canonical = ProjectedModelFilter(self._model, self._native.canonical_filter())
        if field is _MISSING and comparison is _MISSING and value is _MISSING:
            return canonical
        if field is _MISSING or comparison is _MISSING or value is _MISSING:
            raise TypeError("where() requires either zero arguments or field, comparison, value")
        if not isinstance(comparison, ProjectedManagerComparison):
            raise TypeError("canonical manager comparison must use ProjectedManagerComparison")
        return canonical.where(field, comparison, value)

    def all(self) -> list[ModelT]:
        return cast(list[ModelT], self._native.all())

    def first(self) -> ModelT | None:
        return cast(ModelT | None, self._native.first())

    def count(self) -> int:
        return self._native.count()

    def exists(self) -> bool:
        return self._native.exists()

    def get_by_iid(self, iid: Iid) -> ModelT | None:
        """Permanent redirect to ``filter(iid=iid).first()``."""
        return cast(ModelT | None, self._native.get_by_iid(iid))

    @property
    def explain(self) -> ManagerExplain[ModelT]:
        """This manager's terminals, returning the program each would send.

        No CRUD hook runs; the explanation covers the instance as given.
        """
        return ManagerExplain(self._native, self.where if self._filtered else None)

    def _run_pre(self, event: CrudEvent, instance: ModelT) -> None:
        require_live(instance)
        for hook in self._hooks:
            if not hook.should_run(event, self._model):
                continue
            method = getattr(hook, event.value)
            try:
                method(self._model, instance)
            except HookCancelled as error:
                if error.event is None:
                    error.event = event
                if error.hook is None:
                    error.hook = hook
                raise

    def _run_post(self, event: CrudEvent, instance: ModelT) -> None:
        for hook in reversed(self._hooks):
            if not hook.should_run(event, self._model):
                continue
            method = getattr(hook, event.value)
            try:
                method(self._model, instance)
            except Exception:
                logger.exception("generated CRUD post-hook failed for %s", event.value)

    def _run_pre_many(self, event: CrudEvent, instances: Sequence[ModelT]) -> None:
        for instance in instances:
            self._run_pre(event, instance)

    def _run_post_many(self, event: CrudEvent, instances: Sequence[ModelT]) -> None:
        for instance in instances:
            self._run_post(event, instance)


class ManagerExplain[ModelT: ModelBase]:
    """The terminals of one manager, explained instead of executed.

    Each method takes its terminal's arguments and returns the ordered
    program it would send, without provider I/O. CRUD hooks never run.
    """

    __slots__ = ("_native", "_selection")

    def __init__(
        self,
        native: PyProjectedModelManager,
        selection: Callable[[], ProjectedModelFilter[ModelT]] | None,
    ) -> None:
        self._native = native
        # A filtered manager's update/delete redirect to its filter.
        self._selection = selection

    def _explained(self, text: str) -> ExecutionProgramExplanation:
        return ExecutionProgramExplanation.from_json(text)

    def insert(self, instance: ModelT) -> ExecutionProgramExplanation:
        require_live(instance)
        return self._explained(self._native.explain_insert(instance))

    def insert_many(self, instances: Sequence[ModelT]) -> ExecutionProgramExplanation:
        values = list(instances)
        for value in values:
            require_live(value)
        return self._explained(self._native.explain_insert_many(values))

    def put(self, instance: ModelT) -> ExecutionProgramExplanation:
        require_live(instance)
        return self._explained(self._native.explain_put(instance))

    def put_many(self, instances: Sequence[ModelT]) -> ExecutionProgramExplanation:
        values = list(instances)
        for value in values:
            require_live(value)
        return self._explained(self._native.explain_put_many(values))

    def update(self, instance: ModelT) -> ExecutionProgramExplanation:
        if self._selection is not None:
            return self._selection().explain.update(instance)
        require_live(instance)
        if instance.iid is None:
            type(instance).__runtime_projection__.validate_create(type(instance), instance)
        return self._explained(self._native.explain_update(instance))

    def update_many(self, instances: Sequence[ModelT]) -> ExecutionProgramExplanation:
        values = list(instances)
        for value in values:
            require_live(value)
        return self._explained(self._native.explain_update_many(values))

    def delete(self, instance_or_iid: ModelT | Iid | None = None) -> ExecutionProgramExplanation:
        if instance_or_iid is None:
            if self._selection is None:
                raise TypeError("delete() without an instance requires filter(...)")
            return self._selection().explain.delete()
        if isinstance(instance_or_iid, str):
            raise TypeError("delete IID arguments require Iid, not a plain string")
        if not isinstance(instance_or_iid, Iid):
            require_live(instance_or_iid)
        return self._explained(self._native.explain_delete(instance_or_iid))

    def delete_returning(self, instance: ModelT) -> ExecutionProgramExplanation:
        require_live(instance)
        return self._explained(
            self._native.explain_delete_by_iid_returning(cast(Iid, instance.iid))
        )

    def delete_many_returning(self, instances: Sequence[ModelT]) -> ExecutionProgramExplanation:
        values = list(instances)
        for value in values:
            require_live(value)
        return self._explained(
            self._native.explain_delete_many_returning([cast(Iid, value.iid) for value in values])
        )

    def delete_many(
        self,
        instances: Sequence[ModelT],
        *,
        strict: bool = False,
    ) -> ExecutionProgramExplanation:
        values = list(instances)
        for value in values:
            require_live(value)
        return self._explained(
            self._native.explain_delete_many([cast(Iid, value.iid) for value in values])
        )

    def all(self) -> ExecutionProgramExplanation:
        return self._explained(self._native.explain_read("all"))

    def first(self) -> ExecutionProgramExplanation:
        return self._explained(self._native.explain_read("first"))

    def count(self) -> ExecutionProgramExplanation:
        return self._explained(self._native.explain_read("count"))

    def exists(self) -> ExecutionProgramExplanation:
        return self._explained(self._native.explain_read("exists"))

    def get_by_iid(self, iid: Iid) -> ExecutionProgramExplanation:
        return self._explained(self._native.explain_get_by_iid(iid))


class AttributeBase(ModelBase):
    __slots__ = ("_attribute_value",)
    _attribute_value: object

    @property
    def value(self) -> object:
        if (
            type(self._attribute_value) is not str
            or _mapping(self.__projection__["declaration"])["value_type"] == "string"
        ):
            return self._attribute_value
        return type(self).__runtime_projection__.attribute_native_value(
            type(self), self._attribute_value
        )

    @property
    def canonical(self) -> str | None:
        """Exact temporal text, independent of the native view's precision."""
        return type(self).__runtime_projection__.attribute_canonical_text(
            type(self), self._attribute_value
        )

    def runtime_attribute_value(self) -> object:
        return self._attribute_value

    def encode_attribute(self, **options: Unpack[_CanonicalCodecOptions]) -> bytes:
        return self.__runtime_projection__.encode_record_controlled(
            "attribute", type(self), self, **options
        )

    @classmethod
    def decode_attribute(cls, data: bytes, **options: Unpack[_CanonicalCodecOptions]) -> Self:
        return cast(
            Self,
            cls.__runtime_projection__.decode_record_controlled("attribute", cls, data, **options),
        )

    def initialize_runtime_attribute(self, value: object, scalar: str) -> None:
        if not _matches_scalar(value, scalar):
            raise TypeError("projected attribute has an incompatible scalar value")
        type(self).__runtime_projection__.validate_attribute_value(type(self), value)
        self.initialize_runtime_values({})
        object.__setattr__(self, "_attribute_value", value)

    @classmethod
    def _from_validated_query_value(cls, value: object) -> AttributeBase:
        cls.__runtime_projection__.validate_attribute_value(cls, value)
        instance = object.__new__(cls)
        instance.initialize_runtime_values({})
        object.__setattr__(instance, "_attribute_value", value)
        return instance

    @classmethod
    def owners(
        cls,
        connection: Database | TransactionContext,
        value: object = None,
        *,
        kind: Literal["entity", "relation"],
        lookup: str = "eq",
    ) -> list[ModelBase]:
        return _owner_lookup(
            connection,
            cls,
            value,
            kind=kind,
            lookup=lookup,
        )


class TextAttributeBase(AttributeBase):
    __slots__ = ()


class OrderedAttributeBase(AttributeBase):
    __slots__ = ()


class BooleanAttributeBase(AttributeBase):
    __slots__ = ()


class DateAttributeBase(OrderedAttributeBase):
    __slots__ = ()


class DateTimeAttributeBase(OrderedAttributeBase):
    __slots__ = ()


class DateTimeTzAttributeBase(OrderedAttributeBase):
    __slots__ = ()


class DecimalAttributeBase(OrderedAttributeBase):
    __slots__ = ()


class DurationAttributeBase(AttributeBase):
    __slots__ = ()


class LongAttributeBase(OrderedAttributeBase):
    __slots__ = ()


class DoubleAttributeBase(OrderedAttributeBase):
    __slots__ = ()


class EntityBase(ModelBase, GeneratedEntityProjection):
    __slots__ = ()

    @classmethod
    def has(
        cls,
        connection: Database | TransactionContext,
        attribute: type[AttributeBase],
        value: object = None,
        *,
        lookup: str = "eq",
    ) -> list[ModelBase]:
        return _owner_lookup(
            connection,
            attribute,
            value,
            kind="entity",
            model=cls,
            lookup=lookup,
        )


class RelationBase(ModelBase, GeneratedRelationProjection):
    __slots__ = ()

    @classmethod
    def has(
        cls,
        connection: Database | TransactionContext,
        attribute: type[AttributeBase],
        value: object = None,
        *,
        lookup: str = "eq",
    ) -> list[ModelBase]:
        return _owner_lookup(
            connection,
            attribute,
            value,
            kind="relation",
            model=cls,
            lookup=lookup,
        )


def _is_model_class(value: object) -> TypeGuard[type[ModelBase]]:
    return isinstance(value, type) and issubclass(value, ModelBase)


def _is_attribute_class(value: object) -> TypeGuard[type[AttributeBase]]:
    return isinstance(value, type) and issubclass(value, AttributeBase)


def model_is_abstract(model: type[ModelBase]) -> bool:
    declaration = _mapping(model.__projection__["declaration"])
    return _boolean(declaration["is_abstract"])


def _attribute_label(attribute: type[AttributeBase]) -> str:
    raw_identity: object = json.loads(attribute.__type_id__)
    identity = _mapping(raw_identity)
    if _string(identity["kind"]) != "attribute":
        raise TypeError("generated owner lookup requires an attribute model class")
    return _string(identity["label"])


def attribute_model_for_query_label(label: str) -> type[AttributeBase]:
    if _package_runtime_projection is None:
        raise RuntimeError("generated package runtime projection is not installed")
    for model in _package_models:
        if issubclass(model, AttributeBase) and _attribute_label(model) == label:
            return model
    raise TypeError("generated field identifies an unknown package attribute model")


def _field_name_for_attribute(
    model: type[ModelBase],
    attribute_label: str,
) -> str | None:
    query = _mapping(model.__projection__["query_tokens"])
    for raw_field in _sequence(query["fields"]):
        field = _mapping(raw_field)
        identity = _mapping(field["id"])
        if _string(identity["attribute"]) == attribute_label:
            return _string(field["target_name"])
    return None


def _owner_lookup(
    connection: Database | TransactionContext,
    attribute: object,
    value: object = None,
    *,
    kind: Literal["entity", "relation"],
    model: object | None = None,
    lookup: str = "eq",
) -> list[ModelBase]:
    """Find projected attribute owners and hydrate their exact generated models."""
    if not _is_attribute_class(attribute):
        raise TypeError("generated owner lookup requires an attribute model class")
    projection = _package_runtime_projection
    if projection is None:
        raise RuntimeError("generated package runtime projection is not installed")
    if attribute.__dict__.get("__runtime_projection__") is not projection:
        raise TypeError("generated owner lookup requires an attribute from this package")
    # The core owns the lookup vocabulary; an unknown spelling raises
    # UnknownEnumValueError (a ValueError). Aliases become canonical (exact -> eq).
    lookup = canonical_enum_spelling("owner_lookup", lookup)
    if lookup == "present" and value is not None:
        raise TypeError("generated owner lookup 'present' does not accept a value")
    if value is None and lookup not in {"eq", "present"}:
        raise TypeError("generated owner lookup comparison requires a value")

    expected_base: type[ModelBase]
    if kind == "entity":
        expected_base = EntityBase
    elif kind == "relation":
        expected_base = RelationBase
    else:
        raise ValueError("generated owner lookup kind must be 'entity' or 'relation'")

    if model is None:
        candidates = tuple(
            candidate
            for candidate in _package_models
            if issubclass(candidate, expected_base) and not model_is_abstract(candidate)
        )
    else:
        if not _is_model_class(model) or not issubclass(model, expected_base):
            raise TypeError(f"generated {kind} owner lookup received the wrong model kind")
        if model.__dict__.get("__runtime_projection__") is not projection:
            raise TypeError("generated owner lookup requires a model from this package")
        candidates = tuple(
            candidate
            for candidate in _package_models
            if issubclass(candidate, model) and not model_is_abstract(candidate)
        )

    attribute_label = _attribute_label(attribute)
    results: list[ModelBase] = []
    for candidate in candidates:
        field_name = _field_name_for_attribute(candidate, attribute_label)
        if field_name is None:
            continue
        filters: dict[str, object]
        if value is None:
            filters = {f"{field_name}__isnull": False}
        elif lookup == "in":
            if isinstance(value, (str, bytes)) or not _is_object_sequence(value):
                raise TypeError("generated owner lookup 'in' requires a non-string sequence")
            filters = {f"{field_name}__in": list(value)}
        else:
            filter_name = field_name if lookup == "eq" else f"{field_name}__{lookup}"
            filters = {filter_name: value}
        results.extend(candidate.manager(connection).filter(**filters).all())
    return results


class ReferenceBase:
    __slots__ = ("_iid", "_values")
    __projection__: Mapping[str, object]
    __type_id__: str
    __model_form__: str
    _iid: Iid | None
    _values: dict[str, object]

    @property
    def iid(self) -> Iid | None:
        """The retained identifier; reading it does not parse or copy its text."""
        return self._iid

    def runtime_values(self) -> dict[str, object]:
        return self._values

    def encode_reference(self, **options: Unpack[_CanonicalCodecOptions]) -> bytes:
        return _require_package_runtime_projection().encode_record_controlled(
            "reference", type(self), self, **options
        )

    @classmethod
    def decode_reference(cls, data: bytes, **options: Unpack[_CanonicalCodecOptions]) -> Self:
        return cast(
            Self,
            _require_package_runtime_projection().decode_record_controlled(
                "reference", cls, data, **options
            ),
        )

    def initialize_runtime_reference(
        self,
        iid: Iid | None,
        values: Mapping[str, object],
    ) -> None:
        if iid is not None and type(iid) is not Iid:
            raise TypeError("projected IID must be null or an Iid")
        self._iid = iid
        self._values = dict(values)


class StructValueBase:
    __slots__ = ()
    __struct_id__: str
    __runtime_projection__: PyRuntimeProjection

    def encode(self, **options: Unpack[_CanonicalCodecOptions]) -> bytes:
        return self.__runtime_projection__.encode_record_controlled(
            "struct", type(self), self, **options
        )

    @classmethod
    def decode(cls, data: bytes, **options: Unpack[_CanonicalCodecOptions]) -> Self:
        return cast(
            Self,
            cls.__runtime_projection__.decode_record_controlled("struct", cls, data, **options),
        )

    def __setattr__(self, name: str, value: object) -> None:
        raise AttributeError("projected struct values are immutable")


@runtime_checkable
class _ProjectedModelValue(Protocol):
    __type_id__: str
    __model_form__: str


@runtime_checkable
class _ProjectedStructValue(Protocol):
    __struct_id__: str


class _Descriptor(Protocol):
    def __set_name__(self, owner: type[object], name: str) -> None: ...


class _ProjectedField:
    __slots__ = ("fact", "create", "read", "name", "role", "_attribute", "_scalar")

    def __init__(
        self,
        fact: Mapping[str, object],
        create: Mapping[str, object] | None,
        read: Mapping[str, object] | None,
        *,
        role: bool,
    ) -> None:
        self.fact = fact
        self.create = create
        self.read = read
        self.name = ""
        self.role = role
        self._attribute: type[AttributeBase] | None = None
        self._scalar = ""

    def __set_name__(self, owner: type[object], name: str) -> None:
        self.name = name

    def __get__(
        self,
        instance: ModelBase | None,
        owner: type[ModelBase],
    ) -> object:
        if instance is None:
            if self.role:
                return RoleToken(owner, self.fact)
            return _issue_field_token(owner, self.name, self.fact)
        values = instance.runtime_values()
        if self.name not in values:
            raise AttributeError(self.name)
        return values[self.name]

    def __set__(self, instance: ModelBase, value: object) -> None:
        values = instance.runtime_values()
        had_value = self.name in values
        previous = values.get(self.name)
        self.set_value(instance, value)
        try:
            type(instance).__runtime_projection__.validate_create(type(instance), instance)
        except BaseException:
            if had_value:
                values[self.name] = previous
            else:
                del values[self.name]
            raise

    def set_value(self, instance: ModelBase, value: object) -> None:
        require_live(instance)
        if self.create is None:
            raise AttributeError(f"{self.name} is read-only")
        multiplicity = _mapping(self.create["multiplicity"])
        try:
            normalized = _normalize(value, multiplicity)
        except TypeError as error:
            raise TypeError(
                f"{type(instance).__name__}.{self.name} received {type(value).__name__}; "
                "expected a list or tuple of projected member values"
            ) from error
        if _string(multiplicity["container"]) == "sequence":
            count = len(cast(tuple[object, ...], normalized))
        else:
            count = 0 if normalized is None else 1
        # The core decides the cardinality rule and raises its structured
        # ProjectedCardinalityError (a ValueError).
        type(instance).__runtime_projection__.validate_member_cardinality(
            type(instance),
            self.name,
            count,
        )
        if self._attribute is not None and normalized is not None:
            if _is_object_tuple(normalized):
                normalized = tuple(self._wrap(instance, item) for item in normalized)
            else:
                normalized = self._wrap(instance, normalized)
        _validate_projected(normalized, self.create, role=self.role)
        if self._attribute is None and not self.role and normalized is not None:
            values = normalized if _is_object_tuple(normalized) else (normalized,)
            for item in values:
                type(instance).__runtime_projection__.validate_field_value(
                    type(instance),
                    self.name,
                    item,
                )
        instance.runtime_values()[self.name] = normalized

    def bind_attribute(self, attributes: Mapping[str, type[AttributeBase]]) -> None:
        if self.role or self.create is None:
            return
        spec = _mapping(self.create["value"])
        if spec["kind"] == "model":
            identity = _mapping(_mapping(spec["value"])["id"])
            if identity["kind"] == "attribute":
                self._attribute = attributes[_string(identity["label"])]
                self._scalar = attribute_scalar_domain(self._attribute)

    def _wrap(self, instance: ModelBase, item: object) -> object:
        attribute = self._attribute
        assert attribute is not None
        scalar = self._scalar
        received = type(item).__name__
        try:
            wrapped = wrap_attribute_input(attribute, scalar, item)
            type(instance).__runtime_projection__.validate_field_value(
                type(instance), self.name, wrapped
            )
            return wrapped
        except (TypeError, ValueError, OverflowError, MatchRequestError) as error:
            accepted = _RAW_FIELD_TYPES[scalar]
            message = (
                f"{type(instance).__name__}.{self.name} received {received}; "
                f"expected {attribute.__name__} or {accepted}: {error}"
            )
            error.args = (message,)
            if isinstance(error, MatchRequestError):
                error.message = message
            raise


def attribute_scalar_domain(attribute: type[AttributeBase]) -> str:
    return _string(_mapping(attribute.__projection__["declaration"])["value_type"])


def wrap_attribute_input(
    attribute: type[AttributeBase], scalar: str, item: object
) -> AttributeBase:
    if isinstance(item, attribute):
        return item
    if scalar == "double" and type(item) is int:
        try:
            converted = float(item)
        except OverflowError as cause:
            raise TypeError("integer exceeds double range") from cause
        if converted != item:
            raise TypeError("integer cannot be represented exactly as a double")
        item = converted
    if not _matches_scalar(item, scalar):
        raise TypeError(f"expected {attribute.__name__} or {_RAW_FIELD_TYPES[scalar]}")
    wrapped = object.__new__(attribute)
    wrapped.initialize_runtime_attribute(item, scalar)
    return wrapped


_RAW_FIELD_TYPES = {
    "string": "str",
    "long": "signed 64-bit int",
    "double": "finite float or exactly representable int",
    "boolean": "bool",
    "decimal": "Decimal",
    "date": "date or canonical str",
    "datetime": "naive datetime or canonical str",
    "datetime_tz": "aware datetime or canonical str",
    "duration": "timedelta or canonical str",
}


class _ReferenceField:
    __slots__ = ("name",)

    def __init__(self) -> None:
        self.name = ""

    def __set_name__(self, owner: type[object], name: str) -> None:
        self.name = name

    def __get__(
        self,
        instance: ReferenceBase | None,
        owner: type[ReferenceBase],
    ) -> object:
        if instance is None:
            return self
        return instance.runtime_values()[self.name]


def _normalize(
    value: object,
    multiplicity: Mapping[str, object],
) -> object:
    if _string(multiplicity["container"]) == "scalar":
        return value
    if isinstance(value, (str, bytes)) or not _is_object_sequence(value):
        raise TypeError("projected multi-value field requires a sequence")
    return tuple(value)


def _validate_projected(
    value: object,
    create: Mapping[str, object],
    *,
    role: bool,
) -> None:
    if value is None:
        return
    multiplicity = _mapping(create["multiplicity"])
    if _string(multiplicity["container"]) == "sequence":
        if not _is_object_tuple(value):
            raise TypeError("normalized projected sequence is not a tuple")
        values: tuple[object, ...] = value
    else:
        values = (value,)
    specifications = _sequence(create["players"]) if role else (create["value"],)
    for item in values:
        if not any(
            _matches_projected(item, _mapping(specification), role=role)
            for specification in specifications
        ):
            raise TypeError("projected value has an incompatible runtime type")


def _matches_projected(
    value: object,
    specification: Mapping[str, object],
    *,
    role: bool,
) -> bool:
    if role:
        model_use = specification
    else:
        kind = _string(specification["kind"])
        if kind == "model":
            model_use = _mapping(specification["value"])
        elif kind == "struct":
            return isinstance(value, _ProjectedStructValue) and value.__struct_id__ == _canonical(
                specification["value"]
            )
        else:
            return _matches_scalar(value, _string(specification["value"]))
    return (
        isinstance(value, _ProjectedModelValue)
        and value.__type_id__ == _canonical(model_use["id"])
        and value.__model_form__ == _string(model_use["form"])
    )


def _matches_scalar(value: object, scalar: str) -> bool:
    if scalar in {"date", "datetime", "datetime_tz", "duration"} and type(value) is str:
        return True
    if scalar == "string":
        return isinstance(value, str)
    if scalar == "long":
        return type(value) is int
    if scalar == "double":
        return type(value) is float
    if scalar == "boolean":
        return type(value) is bool
    if scalar == "date":
        return type(value) is date
    if scalar == "datetime":
        return type(value) is datetime and value.tzinfo is None
    if scalar == "datetime_tz":
        return type(value) is datetime and value.tzinfo is not None
    if scalar == "decimal":
        return type(value) is Decimal
    if scalar == "duration":
        return type(value) is timedelta
    return False


def initialize_model(
    instance: ModelBase,
    values: Mapping[str, object],
) -> None:
    instance.initialize_runtime_values({})
    for name, value in values.items():
        descriptor: object | None = None
        for owner in type(instance).__mro__:
            if name in owner.__dict__:
                descriptor = owner.__dict__[name]
                break
        if not isinstance(descriptor, _ProjectedField):
            raise TypeError("generated model initializer requires a projected field")
        descriptor.set_value(instance, value)
    type(instance).__runtime_projection__.validate_create(type(instance), instance)


def initialize_reference(
    instance: ReferenceBase,
    iid: Iid,
    values: Mapping[str, object],
) -> None:
    instance.initialize_runtime_reference(iid, values)


def initialize_attribute(
    instance: AttributeBase,
    value: object,
    scalar: str,
) -> None:
    instance.initialize_runtime_attribute(value, scalar)


def freeze_struct(
    instance: StructValueBase,
    values: Mapping[str, object],
) -> None:
    for name, value in values.items():
        object.__setattr__(instance, name, value)


def _by_identity(
    values: object,
    key: str,
) -> dict[str, Mapping[str, object]]:
    indexed: dict[str, Mapping[str, object]] = {}
    for value in _sequence(values):
        item = _mapping(value)
        indexed[_canonical(item[key])] = item
    return indexed


def _install(
    owner: type[object],
    name: str,
    descriptor: _Descriptor,
) -> None:
    setattr(owner, name, descriptor)
    descriptor.__set_name__(owner, name)


def install_model(
    owner: type[ModelBase],
    reference: type[ReferenceBase] | None,
    projection: Mapping[str, object],
) -> None:
    owner.__projection__ = projection
    create = _mapping(projection["create"])
    read = _mapping(projection["complete_read"])
    query = _mapping(projection["query_tokens"])
    create_fields = _by_identity(create["fields"], "token")
    read_fields = _by_identity(read["fields"], "token")
    create_roles = _by_identity(create["roles"], "role")
    read_roles = _by_identity(read["roles"], "role")
    query_fields = _by_identity(query["fields"], "id")
    for identity, fact in query_fields.items():
        _install(
            owner,
            _string(fact["target_name"]),
            _ProjectedField(
                fact,
                create_fields.get(identity),
                read_fields.get(identity),
                role=False,
            ),
        )
    for identity, fact in _by_identity(query["roles"], "role").items():
        _install(
            owner,
            _string(fact["target_name"]),
            _ProjectedField(
                fact,
                create_roles.get(identity),
                read_roles.get(identity),
                role=True,
            ),
        )
    if reference is not None:
        reference.__projection__ = _mapping(projection["reference_read"])
        for identity in _sequence(reference.__projection__["key_fields"]):
            fact = query_fields[_canonical(identity)]
            _install(reference, _string(fact["target_name"]), _ReferenceField())


_package_runtime_projection: PyRuntimeProjection | None = None
_package_models: tuple[type[ModelBase], ...] = ()


def _require_package_runtime_projection() -> PyRuntimeProjection:
    if _package_runtime_projection is None:
        raise RuntimeError("generated package runtime projection is not installed")
    return _package_runtime_projection


def encode_archive(records: Sequence[bytes]) -> bytes:
    return _require_package_runtime_projection().encode_archive(records)


def decode_archive(data: bytes) -> list[bytes]:
    return _require_package_runtime_projection().decode_archive(data)


def encode_archive_controlled(
    records: Sequence[bytes],
    *,
    cancellation: QueryCancellation | None = None,
    timeout_milliseconds: int | None = None,
    max_input_bytes: int | None = None,
    max_output_bytes: int | None = None,
    max_depth: int | None = None,
    max_records: int | None = None,
    max_members: int | None = None,
) -> bytes:
    return _require_package_runtime_projection().encode_archive_controlled(
        records,
        cancellation=cancellation,
        timeout_milliseconds=timeout_milliseconds,
        max_input_bytes=max_input_bytes,
        max_output_bytes=max_output_bytes,
        max_depth=max_depth,
        max_records=max_records,
        max_members=max_members,
    )


def decode_archive_controlled(
    data: bytes,
    *,
    cancellation: QueryCancellation | None = None,
    timeout_milliseconds: int | None = None,
    max_input_bytes: int | None = None,
    max_output_bytes: int | None = None,
    max_depth: int | None = None,
    max_records: int | None = None,
    max_members: int | None = None,
) -> list[bytes]:
    return _require_package_runtime_projection().decode_archive_controlled(
        data,
        cancellation=cancellation,
        timeout_milliseconds=timeout_milliseconds,
        max_input_bytes=max_input_bytes,
        max_output_bytes=max_output_bytes,
        max_depth=max_depth,
        max_records=max_records,
        max_members=max_members,
    )


def install_runtime_projection(
    projection_json: str,
    semantic_fingerprint_json: str,
    projection_fingerprint_json: str,
    models: Sequence[tuple[type[ModelBase], type[ReferenceBase] | None]],
    schema_authority: bytes,
    structs: Sequence[type[StructValueBase]] = (),
) -> None:
    global _package_models, _package_runtime_projection
    if _package_runtime_projection is not None:
        raise RuntimeError("generated package runtime projection is already installed")
    from type_bridge._runtime_projection import (
        install_runtime_projection_with_authority as install_native,
    )

    from ._authority import SCHEMA_AUTHORITY_BYTES

    if schema_authority != SCHEMA_AUTHORITY_BYTES:
        raise ValueError("generated schema authority does not match the package authority")

    installed = install_native(
        projection_json,
        semantic_fingerprint_json,
        projection_fingerprint_json,
        models,
        schema_authority,
        structs=structs,
    )
    for model, _reference in models:
        model.__runtime_projection__ = installed
    for structure in structs:
        structure.__runtime_projection__ = installed
    _package_models = tuple(model for model, _reference in models)
    attributes = {
        _attribute_label(model): model for model in _package_models if _is_attribute_class(model)
    }
    for model in _package_models:
        for descriptor in vars(model).values():
            if isinstance(descriptor, _ProjectedField):
                descriptor.bind_attribute(attributes)
    _package_runtime_projection = installed
    from ._query import install_projection

    install_projection(installed)


class DirectTlsMode(StrEnum):
    DISABLED = "disabled"
    NATIVE_ROOTS = "native_roots"
    CUSTOM_ROOT = "custom_root"


@dataclass(frozen=True, slots=True, repr=False)
class DirectConnectionPolicy:
    endpoint: str
    database: str
    username: str | None = None
    password: str | None = field(default=None, repr=False)
    http_port: int = 8000
    tls: DirectTlsMode = DirectTlsMode.DISABLED
    tls_root_ca: str | None = None
    connection_limits: QueryExecutionResourceLimits | None = None
    answer_limits: QueryExecutionResourceLimits | None = None
    query_limits: QueryLimits | None = None

    def __repr__(self) -> str:
        return "DirectConnectionPolicy([REDACTED])"


def connect(
    policy: object,
    *,
    cancellation: QueryCancellation | None = None,
) -> Database:
    """Open a database owned and verified by this generated package."""
    if not isinstance(policy, DirectConnectionPolicy):
        raise TypeError("connect requires this generated package's DirectConnectionPolicy")
    projection = _package_runtime_projection
    if projection is None:
        raise RuntimeError("generated package runtime projection is not installed")
    from type_bridge.session import Database

    database = Database(
        address=policy.endpoint,
        database=policy.database,
        username=policy.username,
        password=policy.password,
        http_port=policy.http_port,
        tls=policy.tls != DirectTlsMode.DISABLED,
        tls_root_ca=policy.tls_root_ca,
        query_limits=policy.query_limits,
    )
    try:
        # Both transports consume the same retained root bytes, even if the
        # caller replaces the configured file after the native connection.
        # This package-owned adapter shares Database's private transport lifecycle.
        prepared = database._prepared_connection_options()  # pyright: ignore[reportPrivateUsage]
        native = projection.connect_direct(
            policy.endpoint,
            policy.database,
            prepared.identity.username,
            prepared.identity.password,
            policy.http_port,
            policy.tls.value,
            prepared.tls_root_ca_snapshot,
            policy.connection_limits,
            policy.answer_limits,
            cancellation,
            policy.query_limits,
        )
    except BaseException:
        database._discard_uncommitted_transport()  # pyright: ignore[reportPrivateUsage]
        raise
    setattr(database, "_native_database", native)
    database._transport_committed = True  # pyright: ignore[reportPrivateUsage]
    return database
