"""Native connection helpers for generated Python applications."""

from __future__ import annotations

from typing import TYPE_CHECKING, NotRequired, Protocol, TypedDict

if TYPE_CHECKING:
    from type_bridge_core import (
        PyDatabase,
        PyRuntimeProjection,
        PyTransactionContext,
        QueryLimits,
        _MigrationStateDescriptor,
    )

    from type_bridge.session import Database


class _NativeModule(Protocol):
    @property
    def PyDatabase(self) -> type[PyDatabase]: ...
    @property
    def PyRuntimeProjection(self) -> type[PyRuntimeProjection]: ...
    def migration_state_schema(self) -> _MigrationStateDescriptor: ...
    def applied_migration_entity_label(self) -> str: ...
    def is_migration_state_type(self, kind: str, label: str) -> bool: ...
    def _derived_journal_database_name(self, database_name: str) -> str: ...
    def run_cli(self, arguments: list[str]) -> int: ...


class _ConnectOptions(TypedDict):
    http_port: int
    server_version: NotRequired[str]
    tls: NotRequired[bool]
    tls_root_ca: NotRequired[str]
    query_limits: NotRequired[QueryLimits]


def core_module() -> _NativeModule:
    """Import the native extension or report that it is missing."""
    try:
        import type_bridge_core
    except ImportError as exc:
        raise RuntimeError("The type_bridge_core native extension is required") from exc
    return type_bridge_core


def migration_state_schema() -> _MigrationStateDescriptor:
    """Return the canonical Rust-owned migration-state schema descriptor."""
    return core_module().migration_state_schema()


def applied_migration_entity_label() -> str:
    """Return the canonical applied-migration entity label."""
    return str(core_module().applied_migration_entity_label())


def is_migration_state_type(kind: str, label: str) -> bool:
    """Return whether a kind-and-label pair belongs to migration state."""
    return bool(core_module().is_migration_state_type(kind, label))


def schema_text(connection: object) -> str:
    """Export the live TypeDB schema as TypeQL text through the Rust driver."""
    return core_database_for(connection).schema_text()


def core_database_for(connection: object) -> PyDatabase:
    """Return or create a Rust database handle for a Python Database object."""
    from type_bridge.session import Database, TransactionContext

    if isinstance(connection, TransactionContext):
        return core_database_for(connection.database)
    if not isinstance(connection, Database):
        raise NotImplementedError(
            "Native connections require Database or TransactionContext; "
            "raw Python transaction handles cannot be shared with the native engine"
        )

    with connection._transport_lock:
        cached = getattr(connection, "_native_database", None)
        if cached is not None:
            return cached

        try:
            prepared = connection._prepared_connection_options()
            identity = prepared.identity
            connect_kwargs: _ConnectOptions = {"http_port": identity.http_port}
            if identity.server_version is not None:
                connect_kwargs["server_version"] = identity.server_version
            if identity.tls_argument is not None:
                connect_kwargs["tls"] = identity.tls_argument
            if prepared.tls_root_ca_snapshot is not None:
                connect_kwargs["tls_root_ca"] = prepared.tls_root_ca_snapshot

            if identity.query_limits is not None:
                connect_kwargs["query_limits"] = identity.query_limits

            native_db = core_module().PyDatabase.connect(
                identity.address,
                identity.database,
                identity.username,
                identity.password,
                **connect_kwargs,
            )
        except BaseException:
            connection._discard_uncommitted_transport()
            raise
        setattr(connection, "_native_database", native_db)
        connection._transport_committed = True
        return native_db


def database_from_core(
    endpoint: str,
    database_name: str,
    native_database: PyDatabase,
    query_limits: QueryLimits | None = None,
    *,
    http_port: int = 8000,
    username: str | None = None,
    password: str | None = None,
) -> Database:
    """Wrap one package-owned native database without reconnecting."""
    from type_bridge.session import Database

    database = Database(
        address=endpoint,
        database=database_name,
        query_limits=query_limits,
        http_port=http_port,
        username=username,
        password=password,
    )
    setattr(database, "_native_database", native_database)
    database._transport_committed = True
    return database


def core_transaction_for(connection: object) -> PyTransactionContext | None:
    """Return the native adapter for an ordinary or migration transaction."""
    from type_bridge.migration.transaction import MigrationTransaction
    from type_bridge.session import TransactionContext

    if not isinstance(connection, (TransactionContext, MigrationTransaction)):
        return None

    native_tx = getattr(connection, "_native_tx", None)
    if native_tx is None:
        raise RuntimeError("Native transaction context is not active")
    return native_tx
