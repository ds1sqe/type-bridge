"""Strict consumer probes, staged beside the freshly generated acceptance package."""

from typing import Any, assert_type

import type_bridge_core
from generated_package import (
    Employment,
    Page,
    Person,
    ProjectedModelManager,
    Robot,
    Score,
    ValBool,
    aggregate,
    open_migration_catalog,
)
from type_bridge_core import MigrationCatalog, PlanAuthority, Transaction, blocking

from type_bridge import (
    BatchWriteResult,
    CommitConflict,
    CommitOutcomeUnknown,
    CommitRejected,
    Connection,
    Credentials,
    Database,
    Failure,
    Iid,
    Plan,
    PlanBuilder,
    PlanExplanation,
    RawQueryError,
    RawTransaction,
    StagedPlan,
    StagedResultRef,
    TransactionContext,
    WriteResult,
    create_driver_options,
)
from type_bridge.typedb_driver import DriverOptions


async def public_surface(
    db: Database,
    person: Person,
    plan: Plan[int],
    authority: PlanAuthority,
    result: StagedResultRef,
    connection: Connection,
    rejected: CommitRejected | CommitOutcomeUnknown | CommitConflict,
    raw: RawQueryError,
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
    assert_type(rejected.failure, Failure)
    assert_type(raw.code, str)
    assert_type(raw.details, dict[str, str | int | bool] | None)
    assert_type(db.raw_transaction().execute_query("match $x isa thing;"), dict[str, Any])
    catalog = open_migration_catalog()
    assert_type(catalog, MigrationCatalog)
    assert_type(catalog.fingerprint_json(), str)
    assert_type(Person.manager(db), ProjectedModelManager[Person])
    assert_type(Person.manager(db).insert(person), WriteResult[Person])
    assert_type(Person.manager(db).insert_many([person]), BatchWriteResult[Person])
    session = Person.query(db)
    root = session.exact(Person)
    query = session.query(root)
    assert_type(await query.one(), Person)
    assert_type(await query.first(), Person | None)
    assert_type(await query.rows(limit=1), list[Person])
    assert_type(await query.count_by(root), int)
    assert_type(await query.exists_by(root), bool)
    assert_type(Plan.builder().build_staged(authority, [], [result]), StagedPlan)
    assert_type(result.source_column, int)
    assert_type(Person.manager(connection), ProjectedModelManager[Person])
    manager = Person.manager(db)
    assert_type(manager.filter(iid=Iid("0x1")), ProjectedModelManager[Person])
    assert_type(manager.get_by_iid(Iid("0x1")), Person | None)
    assert_type(manager.update(person), WriteResult[Person])
    assert_type(manager.delete(person), Person)
    assert_type(await query.page_by(root, limit=1), Page[Person])
    assert_type(await query.reduce(root, aggregate.count()), tuple[int])
    grouped = query.group_by(root, root.field(Person.score))
    assert_type(await grouped.reduce(aggregate.count()), tuple[tuple[Score, tuple[int]], ...])
    with db.transaction() as transaction:
        assert_type(transaction, TransactionContext)
    with db.staged_transaction() as staged:
        pending = staged.stage(plan)
        staged.commit()
        assert_type(pending.result(), int)

    # Move a fixed rejected-call probe into negative.py.
    # Expected holes: narrowing these results or rejecting these calls retires the probe.
    assert_type(blocking(session), Any)  # known-gap: blocking-result
    assert_type(db.plan_database_delete(), Any)  # known-gap: planned-deletion
    Person.manager(db).filter(nonexistent_field=1)  # known-gap: unknown-filter
    root.field(Person.score).contains(Score(1))  # known-gap: integer-contains
    root.field(Person.val_bool).lt(ValBool(True))  # known-gap: boolean-order
    session.exact(Employment).role(Employment.employee).links(
        session.exact(Robot)
    )  # known-gap: inline-role
    assert_type(type_bridge_core.typo_in_public_name, Any)  # known-gap: native-module-typo
