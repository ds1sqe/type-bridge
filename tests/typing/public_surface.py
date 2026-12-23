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
    PyDatabase,
    PyManagedDatabaseDeletionPlan,
    Rows,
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
    RawQueryError,
    RawTransaction,
    TypeBridgeError,
    debug,
)
from type_bridge.migration import MigrationTransaction, migration_state_schema
from type_bridge.steps import Plan
from type_bridge.typedb_driver import Credentials, DriverOptions, create_driver_options


async def public_surface(
    db: Database,
    plan: Plan[int],
    rejected: CommitRejected | CommitOutcomeUnknown | CommitConflict,
    raw: RawQueryError,
    error: TypeBridgeError,
) -> None:
    assert_type(Database(address="localhost:1729", database="typing"), Database)
    assert_type(db.connect(), None)
    assert_type(db.raw_transaction(), RawTransaction)
    assert_type(create_driver_options(), DriverOptions)
    assert_type(Credentials("user", "password"), Credentials)
    assert_type(Iid("0x1"), Iid)
    assert_type(plan.explain(), ExecutionProgramExplanation)
    assert_type(db.write(plan), int)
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
    with db.write() as staged:
        pending = staged.stage(plan)
    assert_type(pending.result(), int)
    assert_type(debug.flush(), None)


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
