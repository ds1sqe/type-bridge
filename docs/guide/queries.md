# Queries and predicates

Use model fields in `where` and run the resulting binding with `db.read`.
With the [quick-start schema](../getting-started/quickstart.md), this query
returns a page ordered by the required person key:

```python
from app_models import Person

adults = Person.where(Person.age >= 18)
page = db.read(adults.sort(Person.person_id).offset(0).limit(25))
```

A [sort key](../reference/query-plan.md#result-shapes) binds its field as
TypeQL's `has` does: a person without an age is not a row after
`.sort(Person.age)`. A multi-valued field as a sort key binds one row
per value, as TypeQL's `has` does.

## Comparison and string predicates

Use `==`, `!=` and the ordering operators with compatible values. String fields
also support `contains`, `starts_with`, `ends_with` and `like`. Use `present()`
or `absent()` to test ownership. Combine conditions with `&`, `|` and `~`,
parenthesizing comparisons. Multiple conditions passed to `where` must all match.

## Roles

Constrain a relation's role to the player binding you want to select:

```python
from app_models import Employment, select

jobs = Employment.where(Employment.employee == adults)
rows = db.read(select(adults, jobs))
```

For one result per parent, including parents without matches, use
`select(adults, collect(jobs))`. See [composing steps](models.md#composing-and-explaining-python-steps)
for grouped reductions and explicit cross joins.

## Raw TypeQL execution

Never compare an attribute variable with itself (for example, `$x == $x`) in
raw TypeQL. This crashes TypeDB 3.13.6 and 3.14.0, including other
comparison operators. Generic Plan builds refuse that shape before execution;
raw text cannot be guarded. Use two independent attribute witnesses or remove
the redundant comparison.
The upstream report is
[typedb/typedb#7725](https://github.com/typedb/typedb/issues/7725).

Raw TypeQL also bypasses the plan builder's duration range check.
On TypeDB 3.14.0 an owned `P2D` matched equality but neither `> P1D`
nor `< P3D`. Use equality or compare a derived numeric value.


Raw, unchecked TypeQL: the escape hatch. The TypeQL text is sent
to TypeDB as written, and TypeDB's output comes back as it
answered, in this SDK's native data types. TypeBridge adds no
validation, rewriting, hydration, hooks, limits or extra
queries. It runs in read, write and schema transactions and
accepts any TypeQL, schema-breaking changes included. The caller
owns its correctness; TypeBridge makes no promise about its
effects. On a proxy connection it posts to the server's opt-in
`/v3/raw` endpoint, which is off by default.

Every SDK has the same pair, spelled:

| SDK | Open a raw context | Execute TypeQL |
| --- | --- | --- |
| Python generated direct connection | `raw_transaction` | `execute_query` |
| TypeScript | `rawTransaction` | `executeQuery` |
| Rust | `raw_transaction` | `execute_query` |
| C | `type_bridge_database_raw_transaction` or `type_bridge_proxy_connection_raw_transaction` | `type_bridge_raw_transaction_execute_query` |

Direct contexts support several statements in one provider transaction.
In Python, use generated model steps for typed reads and writes over HTTP.

The result is the complete HTTP query-answer dictionary; `answers` contains
its rows or documents. Python integers preserve the provider's full precision.
Use an explicit raw context on a direct database handle to group writes.
This example discards both inserts:

```python
with direct.raw_transaction("write") as tx:
    tx.execute_query('insert $p isa person, has person-id "raw-ada";')
    tx.execute_query('insert $p isa person, has person-id "raw-grace";')
    tx.rollback()
```

Clean exit commits unless `commit_on_exit=False` or the caller already completed
the context. An exception escaping the `with` block closes without committing.
After a query error, TypeBridge checks whether the provider transaction remains
open. If it does, catching the error allows further queries and a normal commit.
If the provider closed it, earlier writes cannot commit: further queries raise
`raw_transaction_failed` and a clean exit's commit raises it as `CommitRejected`.
Open a new transaction in that case. Call `rollback()` or set
`commit_on_exit=False` to discard pending writes.

Measured on TypeDB 3.13.6 and 3.14.0: a failed `match` leaves both read
and write transactions open; a later valid query or write succeeds. A failed
`insert` closes its write transaction, and a failed `define` closes its schema
transaction. This behavior comes from provider state, rather than transaction
kind or query-text classification.
On a proxy connection a raw
transaction holds one query, because `/v3/raw` runs each request as its own
transaction. A second query raises `RawQueryError` with code
`raw_transaction_single_query`; rollback after a proxy write raises
`raw_transaction_already_committed`. A disabled host raises `raw_disabled`.
Raw byte-limit errors expose optional `details` with snake_case keys. `scope` identifies `http_request` or `raw_reply`, `actual` counts observed bytes, `maximum` reports the byte budget, and `actual_is_lower_bound` indicates that collection stopped early.

A provider refusal keeps TypeDB's text as `message`, verbatim; its `details`
hold `status` and TypeDB's code as `provider_code`. A failed raw commit raises
`CommitRejected` or `CommitOutcomeUnknown`; `CommitOutcomeUnknown` means
durability must be checked. Raw errors carry no typed failure, so a raw commit that loses a race
(`STC2`) raises `CommitRejected` with code `commit_definitely_aborted`, not
`CommitConflict`; its `provider_code` detail is `STC2`. A proxy reports the
same outcome for a commit TypeDB rejected. After a commit whose outcome is
unknown, a later query or rollback raises `RawQueryError` with code
`raw_transaction_closed`, not retry-safe, with detail `commit_outcome`
`unknown`.
