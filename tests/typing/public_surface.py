"""Strict consumer probes, staged beside the freshly generated acceptance package."""

from typing import Any, assert_type

from generated_package import (
    Page,
    Person,
    ProjectedModelManager,
    Score,
    count,
    open_migration_catalog,
)
from type_bridge_core import (
    JsonValue,
    MigrationCancellation,
    MigrationCatalog,
    PlanAuthority,
    PyDatabase,
    PyManagedDatabaseDeletionPlan,
    Rows,
    Transaction,
    blocking,
)

from type_bridge import (
    BatchWriteResult,
    CommitConflict,
    CommitOutcomeUnknown,
    CommitRejected,
    Connection,
    Database,
    ErrorCategory,
    ErrorCode,
    ExecutionProgramExplanation,
    Failure,
    Iid,
    Plan,
    PlanExplanation,
    RawQueryError,
    RawTransaction,
    StagedPlan,
    StagedResultRef,
    TransactionContext,
    TypeBridgeError,
    WriteResult,
    debug,
)
from type_bridge.migration import MigrationTransaction, migration_state_schema
from type_bridge.plan import Handle, Value
from type_bridge.plan.core import PlanBuilder, PlanThing
from type_bridge.typedb_driver import Credentials, DriverOptions, create_driver_options


async def public_surface(
    db: Database,
    person: Person,
    plan: Plan[int],
    authority: PlanAuthority,
    result: StagedResultRef,
    connection: Connection,
    rejected: CommitRejected | CommitOutcomeUnknown | CommitConflict,
    raw: RawQueryError,
    error: TypeBridgeError,
) -> None:
    assert_type(Database(address="localhost:1729", database="typing"), Database)
    assert_type(db.connect(), None)
    assert_type(db.transaction(), TransactionContext)
    assert_type(db.staged_transaction(), Transaction)
    assert_type(db.raw_transaction(), RawTransaction)
    assert_type(create_driver_options(), DriverOptions)
    assert_type(Credentials("user", "password"), Credentials)
    assert_type(Iid("0x1"), Iid)
    assert_type(Plan.builder(), PlanBuilder)
    assert_type(plan.explain(), PlanExplanation)
    assert_type(plan.explain_program(), ExecutionProgramExplanation)
    assert_type(rejected.failure, Failure | None)
    assert_type(error.category, ErrorCategory)
    assert_type(error.code, ErrorCode)
    assert_type(error.message, str)
    assert_type(error.retry_safe, bool)
    assert_type(raw.code, ErrorCode)
    assert_type(db.raw_transaction().execute_query("match $x isa thing;"), dict[str, JsonValue])
    assert_type(db.plan_database_delete(), PyManagedDatabaseDeletionPlan)
    catalog = open_migration_catalog()
    assert_type(catalog, MigrationCatalog)
    assert_type(catalog.fingerprint_json(), str)

    def forward(transaction: MigrationTransaction) -> None:
        assert_type(Person.manager(transaction), ProjectedModelManager[Person])
        assert_type(transaction.execute_query("match $x isa thing;"), dict[str, JsonValue])

    assert_type(catalog.register("typing", forward), None)
    assert_type(
        db.plan_database_delete_controlled(cancellation=MigrationCancellation()),
        PyManagedDatabaseDeletionPlan,
    )
    assert_type(Plan.builder().exact(Person), PlanThing[Person])
    assert_type(Plan.builder().insert(Person).thing(), PlanThing[Person])
    assert_type(Rows([{"nested": [None, {"value": 3}]}]).rows, list[dict[str, JsonValue]])
    assert_type(Person.manager(db), ProjectedModelManager[Person])
    assert_type(Person.manager(db).insert(person), WriteResult[Person])
    assert_type(Person.manager(db).insert_many([person]), BatchWriteResult[Person])
    session = Person.query(db)
    root = session.exact(Person)
    query = session.select(root)
    assert_type(await query.one(), Person)
    assert_type(await query.first(), Person | None)
    assert_type(await query.rows(limit=1), list[Person])
    assert_type(await query.count_by(root), int)
    assert_type(await query.exists_by(root), bool)
    assert_type(await query.count(), int)
    assert_type(await query.exists(), bool)
    assert_type(await query.sort(root.score.asc()).first(), Person | None)
    assert_type(Plan.builder().build_staged(authority, [], [result]), StagedPlan)
    assert_type(result.source_column, int)
    assert_type(Person.manager(connection), ProjectedModelManager[Person])
    manager = Person.manager(db)
    assert_type(manager.filter(iid=Iid("0x1")), ProjectedModelManager[Person])
    assert_type(manager.get_by_iid(Iid("0x1")), Person | None)
    assert_type(manager.update(person), WriteResult[Person])
    assert_type(manager.delete(person), Person)
    assert_type(await query.page_by(root, limit=1), Page[Person])
    assert_type(await query.reduce(count(root)), tuple[int])
    grouped = query.group_by(root.field(Person.score))
    assert_type(await grouped.reduce(count(root)), tuple[tuple[Score, tuple[int]], ...])
    assert_type(query.explain.rows(limit=1), ExecutionProgramExplanation)
    assert_type(query.explain.page_by(root, limit=1), ExecutionProgramExplanation)
    assert_type(query.explain.reduce(count(root)), ExecutionProgramExplanation)
    assert_type(grouped.explain.reduce(count(root)), ExecutionProgramExplanation)
    assert_type(manager.explain.insert(person), ExecutionProgramExplanation)
    assert_type(manager.explain.delete(Iid("0x1")), ExecutionProgramExplanation)
    assert_type(manager.where().explain.count(), ExecutionProgramExplanation)
    with db.transaction() as transaction:
        assert_type(transaction, TransactionContext)
    with db.staged_transaction() as staged:
        pending = staged.stage(plan)
        staged.commit()
        assert_type(pending.result(), int)
        assert_type(pending.documents(), list[dict[str, JsonValue]])
    assert_type(debug.flush(), None)

    # Move a fixed rejected-call probe into negative.py.
    # Expected holes: narrowing these results or rejecting these calls retires the probe.
    assert_type(blocking(session), Any)  # known-gap: blocking-result
    Person.manager(db).filter(nonexistent_field=1)  # known-gap: unknown-filter


def heterogeneous_plan_rows(
    plan: Plan[int], person: Handle[Person], score: Value[int], flag: Value[bool], name: Value[str]
) -> None:
    assert_type(plan.returning(person, score, flag, name), Plan[list[tuple[object, ...]]])
    builder = Plan.builder()
    count_input = builder.input("count", "integer")
    text_input = builder.input("text", "string")
    assert_type(builder.row([count_input.value(1), text_input.value("a")]), PlanBuilder)


def native_schema_entries(native: PyDatabase) -> None:
    metadata = native.introspect_schema()
    role = metadata["relations"]["employment"]["roles"][0]
    assert_type(role["cardinality"], tuple[int, int | None] | None)
    assert_type(metadata["attributes"]["score"].get("range"), tuple[str | None, str | None] | None)
    for annotation in migration_state_schema()["entities"]["ledger"]["owned_attributes"][0][
        "annotations"
    ]:
        if isinstance(annotation, dict):
            assert_type(annotation["Card"], tuple[int, int | None])
