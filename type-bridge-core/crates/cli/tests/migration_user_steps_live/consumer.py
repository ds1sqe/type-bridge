import os
import time

from callback_models import DirectConnectionPolicy, Person, connect, open_migration_catalog
from type_bridge_core import MigrationCancellation, TypeBridgeError

from type_bridge._native import core_database_for
from type_bridge.migration import MigrationTransaction

name = os.environ["TYPE_BRIDGE_CALLBACK_DATABASE"]
connection = connect(
    DirectConnectionPolicy(
        endpoint=os.environ["TYPEDB_ADDRESS"],
        database=name,
        username=os.environ.get("TYPEDB_USERNAME", "admin"),
        password=os.environ.get("TYPEDB_PASSWORD", "password"),
        http_port=int(os.environ["TYPEDB_HTTP_PORT"]),
    )
)
db = core_database_for(connection)
assert db.inspect_database_pair() == "absent"
db.create_database_outcome()
catalog = open_migration_catalog()
ids = [catalog.entry(i).id for i in range(len(catalog))]


def plan(applied, targets, rollback=False):
    p = (
        catalog.preview_rollback(applied, targets)
        if rollback
        else catalog.preview_apply(applied, targets)
    )
    b = p.approval_builder()
    for i in range(p.migration_count()):
        if p.migration(i).safety in ("opaque", "destructive"):
            b.approve(i)
    return p.authorize(b.finish())


print(plan([], [ids[0]]).execute(db, "python-initial").status)
db.execute_query('insert $p isa person, has ssn "1231"; $q isa person, has ssn "1232";', "write")
escaped = []
caught = []
failure = "raise"
cancellation = None


def diagnostic(error: TypeBridgeError):
    return (
        error.code,
        error.category,
        error.message,
        error.path,
        error.details,
        error.failure,
        error.retry_safe,
    )


def stored_genders():
    return {
        p.ssn.value: p.gender.value if p.gender is not None else None
        for p in connection.read(Person.all())
    }


def derive(tx: MigrationTransaction) -> None:
    escaped.append(tx)
    people = tx.execute(Person.all())
    assert len(people) == 2
    assert tx.execute(Person.all().count()) == 2
    for person in people:
        value = "male" if int(person.ssn.value[-1]) % 2 else "female"
        key = Person.get(person.ssn)
        updated = tx.execute(key.set(gender=value))
        assert len(updated) == 1 and updated[0].gender.value == value
        assert tx.execute(key.one()).gender.value == value
    if failure in ("proof", "provider"):
        write = (
            Person.all().set(gender="value").one()
            if failure == "proof"
            else Person.insert(ssn="1231")
        )
        for call in (
            lambda: tx.execute(write),
            lambda: tx.execute(Person.all()),
            lambda: tx.execute(Person.get("1232").set(gender="after")),
            lambda: tx.execute_query("match $p isa person; reduce $n = count;"),
        ):
            try:
                call()
            except TypeBridgeError as err:
                caught.append(diagnostic(err))
                assert "1231" not in str(err)
            else:
                raise AssertionError("expected a refused operation")
        return
    if failure == "raise":
        raise RuntimeError("private failure detail")
    if cancellation is not None:
        cancellation.cancel()
        time.sleep(0.05)
        return
    print(
        "callback raw",
        tx.execute_query('match $p isa person; fetch { "ssn": $p.ssn, "gender": $p.gender };'),
    )


def reverse(tx: MigrationTransaction) -> None:
    assert len(tx.execute(Person.all().set(gender=None))) == 2


catalog.register("derive-gender", derive, reverse)
try:
    plan([ids[0]], [ids[1]]).execute(db, "python-error")
except Exception as e:
    assert "migration_user_step_failed" in str(e) and "RuntimeError: private failure detail" in str(
        e
    ), str(e)
else:
    raise AssertionError("callback error accepted")
assert stored_genders() == {"1231": None, "1232": None}
for failure, code in (
    ("proof", "query_model_exactly_one"),
    ("provider", "provider_operation_failed"),
):
    caught.clear()
    try:
        plan([ids[0]], [ids[1]]).execute(db, f"python-{failure}")
    except TypeBridgeError as error:
        assert error.code == code, error
        assert caught == [diagnostic(error)] * 4, caught
        assert "1231" not in str(error)
    else:
        raise AssertionError("a caught write failure committed")
    assert stored_genders() == {"1231": None, "1232": None}
    try:
        escaped[-1].execute(Person.all())
    except TypeBridgeError as error:
        assert error.code == "transaction_state_invalid", error
    else:
        raise AssertionError("failed callback's transaction survived")
failure = None
cancellation = MigrationCancellation()
try:
    plan([ids[0]], [ids[1]]).execute_controlled(db, "python-cancel", cancellation=cancellation)
except Exception as error:
    assert "migration_execution_cancelled" in str(error), str(error)
else:
    raise AssertionError("cancelled callback committed")
cancellation = None
assert stored_genders() == {"1231": None, "1232": None}
print(plan([ids[0]], [ids[1]]).execute(db, "python-data").status)
try:
    escaped[-1].execute(Person.all())
except TypeBridgeError as e:
    assert e.code == "transaction_state_invalid", e
else:
    raise AssertionError("escaped transaction survived")


assert stored_genders() == {"1231": "male", "1232": "female"}
print(plan(ids, [ids[1]], True).execute(db, "python-reverse").status)
assert stored_genders() == {"1231": None, "1232": None}
print(plan([ids[0]], [ids[1]]).execute(db, "python-reapply").status)
assert stored_genders() == {"1231": "male", "1232": "female"}
print("PASS Python borrowed steps, rollback, cancellation, reverse, reapply and expired handle")
