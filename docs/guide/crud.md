# CRUD and transactions

Python models build steps. Pass a write to `db.write(...)` to get the stored
model or rows, or pass a read to `db.read(...)`. These examples use the
[quick-start schema and connection](../getting-started/quickstart.md).

```python
from app_models import Person

ada = db.write(Person.put(person_id="ada", age=36))
target = Person.get("ada")
(updated,) = db.write(target.set(age=37))
stored = db.read(Person.where(Person.iid == ada.iid).first())
assert stored == updated
```

## Filters

Pass comparisons to `where(...)`. `db.read(Person.where(Person.age >= 18).count())`
counts matching people. See [queries and predicates](queries.md) for joins and windows.

TypeScript manager filters accept generated lookup names, including an explicit
`__eq` suffix when a field name ends in a lookup:

```ts
Person.manager(db).filter({ score__gte: Score.create(18n) }).all();
Person.manager(db).filter({ scoreGte__eq: ScoreGte.create(8n) }).all();
```

For an immutable TypeScript filter, use the issued field token and its exact value:

```ts
const root = Person.manager(db).where();
const adult = root.where(Person.age, "ge", Age.create(18n));
const ada = Person.manager(db)
  .where(Person.personId, "eq", PersonId.create("ada"))
  .first();
```

## Batches

An entity whose ownerships are all scalar accepts a list of its exact generated
model. The returned models follow input order. For example:

```python
rows = db.write(Person.put([Person(person_id="grace", age=45), Person(person_id="lin", age=32)]))
assert [person.person_id.value for person in rows] == ["grace", "lin"]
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

In Node and Rust a single manager write returns a `WriteResult`. Its `items`
contain every written root; `item` is present when exactly one root was
written. Batch results also associate each returned root with its original
input index. Missing inputs contribute no items. A returning delete captures
the stored fields and IID before removing the model.

Key fields are immutable on update. A keyed replacement that disagrees with
the stored key is refused. Pass the existing transaction to its manager
to group writes. The [TypeScript](typescript.md), [Rust](rust.md) and [C](c.md)
guides give the language-specific signatures.
