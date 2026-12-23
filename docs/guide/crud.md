# CRUD and transactions

Python models build steps. Pass a write to `db.write(...)` or a read to
`db.read(...)`. Each answers a list with one model per row; `.one()` narrows it
to exactly one model and `.first()` to one or `None`. These examples use the
[quick-start schema and connection](../getting-started/quickstart.md).

TypeScript models build step values that a connection executes with `read` and
`write`. See [TypeScript writes](typescript.md#write).

```python
from app_models import Person

ada = db.write(Person.put(person_id="ada", age=36).one())
target = Person.get("ada")
(updated,) = db.write(target.set(age=37))
stored = db.read(Person.where(Person.iid == ada.iid).first())
assert stored == updated
```

## Filters

Pass comparisons to `where(...)`. `db.read(Person.where(Person.age >= 18).count())`
counts matching people. See [queries and predicates](queries.md) for joins and windows.

## Batches

An entity whose ownerships are all scalar accepts a list of its exact generated
model. Inserts return models in input order. Puts run every row as TypeDB does
and return the models TypeDB answers for them. For example:

```python
rows = db.write(Person.put([Person(person_id="grace", age=45), Person(person_id="lin", age=32)]))
assert sorted(person.person_id.value for person in rows) == ["grace", "lin"]
```

## Caller-owned transactions

Stage related steps in one write transaction. Results become available after
the block commits. A delete returns the pre-delete snapshot:

```python
with db.write() as tx:
    removed = tx.stage(Person.get("ada").delete())
    remaining = tx.stage(Person.all().count())
assert removed.result()[0].deleted
```

## Atomic conditional writes

Put the precondition in the write plan so both the match and the write use
one transaction. See [an atomic purchase](models.md#an-atomic-purchase).
For a relation write, pass a binding for each player as shown in
[Relations](relations.md#construct-and-write-a-generated-relation).

## Manager results in other SDKs

In Rust a single manager write returns a `WriteResult`. Its `items`
contain one root per result row, in answer order. If two player matches
return the same relation IID, `count()` is two and `item()` is empty.
Batch results also associate each returned root with its original
input index. Missing inputs contribute no items. A returning delete captures
the stored fields and IID before removing the model.

An update of a row named by its IID writes a key like any other field, as
TypeDB does; a row named by its key uses that key to find the thing. Only
the Rust dynamic managers can leave the key out of a replacement, which then
keeps the stored key; the TypeScript and C managers require it. TypeDB
refuses a write that leaves two things with one key (`CNT9`). Pass the existing transaction to
its manager to group writes. TypeScript rows are immutable. Change stored data with a
write plan such as `Item.get(key).set({ .. })`. The [TypeScript](typescript.md), [Rust](rust.md) and [C](c.md)
guides give the language-specific signatures.
