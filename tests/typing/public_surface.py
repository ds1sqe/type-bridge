"""Strict consumer probes, staged beside the freshly generated acceptance package."""

from typing import assert_type

from generated_package import (
    Contractor,
    Person,
    open_migration_catalog,
    select,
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
)

from type_bridge import (
    CommitConflict,
    CommitOutcomeUnknown,
    CommitRejected,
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
    debug,
)
from type_bridge.migration import MigrationTransaction, migration_state_schema
from type_bridge.plan import Handle, Value
from type_bridge.plan.core import PlanBuilder
from type_bridge.typedb_driver import Credentials, DriverOptions, create_driver_options


async def public_surface(
    db: Database,
    plan: Plan[int],
    authority: PlanAuthority,
    result: StagedResultRef,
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
        assert_type(transaction.execute(Person.get("ada")), list[Person])
        assert_type(transaction.execute(Person.all().set(score=1)), list[Person])
        assert_type(transaction.execute_query("match $x isa thing;"), dict[str, JsonValue])

    assert_type(catalog.register("typing", forward), None)
    assert_type(
        db.plan_database_delete_controlled(cancellation=MigrationCancellation()),
        PyManagedDatabaseDeletionPlan,
    )
    people = Person.where(Person.score > 0)
    assert_type(db.read(people), list[Person])
    # A key lookup answers rows; only first() and one() narrow.
    assert_type(db.read(Person.get("ada")), list[Person])
    assert_type(db.read(Person.get("ada").first()), Person | None)
    assert_type(db.read(Person.get("ada").one()), Person)
    assert_type(db.read(select(Person.get("ada"))), list[tuple[Person]])
    assert_type(db.read(select(people)), list[tuple[Person]])
    assert_type(db.read(people.count()), int)
    # A literal insert answers rows, as TypeDB does; only one() narrows.
    daniel = Contractor.insert(identifier="daniel", party_name="Daniel", contractor_code="D1")
    assert_type(db.write(daniel), list[Contractor])
    assert_type(db.write(daniel.one()), Contractor)
    assert_type(people.explain(), ExecutionProgramExplanation)
    assert_type(people.plan_bytes(), list[bytes])
    assert_type(Rows([{"nested": [None, {"value": 3}]}]).rows, list[dict[str, JsonValue]])
    assert_type(Plan.builder().build_staged(authority, [], [result]), StagedPlan)
    assert_type(result.source_column, int)
    with db.transaction() as transaction:
        assert_type(transaction, TransactionContext)
    with db.staged_transaction() as staged:
        pending = staged.stage(plan)
        staged.commit()
        assert_type(pending.result(), int)
        assert_type(pending.documents(), list[dict[str, JsonValue]])
    assert_type(debug.flush(), None)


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
