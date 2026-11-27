# Queries and predicates

Use a generated manager for a concise one-type filter. Use the generated
package's immutable query session when predicates or results span fields,
roles, or model types.

## Single-type filters

```python
people = Person.manager(db).filter(age__gte=18).all()
```

Manager suffixes are `eq`, `ne`, `gt`, `gte`, `lt`, and `lte`. Multiple keyword
filters are combined with AND. See [CRUD](crud.md#filters) for double-underscore
field names and the explicit `__eq` escape.

For the binding-neutral exact subset, build a canonical manager filter with an
issued field token and exact projected value. It is immutable and exposes
`all`, identity-strict `first`, `count`, `exists`, `update`, and `delete`; joins, roles, ordering,
pagination, and rich string predicates remain on the typed-query surface below.

## Owner-aware fields

```python
session = Person.query(db)
person = session.exact(Person)

age = person.age
name = person.name
```

A binding exposes its model's fields and roles as members.
`person.field(Person.age)` is the equivalent token form; `Person.age` is a
generated field token that can be bound only to a variable for its projected
owner. Tokens from another model or generated package are
rejected before query execution.

## Comparison and string predicates

```python
adult = age >= 18
not_retired = age < 65
named_ada = name == "Ada"
prefix = name.starts_with("A")
substring = name.contains("da")
pattern = name.like("^A.*")
```

Predicates take raw values of the field's value type; the generated wrappers
(`Age(18)`) are also accepted. A predicate is not a boolean, and `field == None`
is a type error: use `is_missing()`.

Generated fields provide scalar-appropriate predicates. Equality can also
compare compatible bound fields:

```python
same_age = person.age.eq_field(other.age)
```

## Boolean composition

Predicates are immutable and compose with methods or Python operators:

```python
working_age = adult & not_retired
ada_or_grace = named_ada | name.eq(Name("Grace"))
not_ada = ~named_ada

rows = await session.select(person).where(working_age, not_ada).rows(limit=100)
```

Each `where(...)` argument is ANDed. `and_`, `or_`, and `not_` are available
when operator syntax is inconvenient.

## Roles

```python
employment = session.exact(Employment)
employee = employment.role(Employment.employee).links(person)

rows = await session.select(person, employment).where(employee).rows(limit=100)
```

The generated role token proves its relation owner, declaring role, and allowed
player types.

## Ordering and windows

```python
rows = await (
    session.select(person)
    .where(adult)
    .sort(person.person_id.asc())
    .rows(limit=25, offset=50)
)
```

Rows are bounded. `sort(...)` is a query modifier that orders `rows`, `first`
and `page_by`; each call appends terms built with `asc()` or `desc()` on a
bound field of a selected binding.
Optional order fields must be filtered to present values, for example
`.where(person.field(Person.age).is_present())`, before sorting by that field.
Unfiltered optional sorts are refused; null-first and null-last ordering are
not supported. `one`, `first`, `rows`, `page_by`, `count`, `exists`,
`count_by`, and `exists_by` share the same immutable query. Each terminal is awaited, on a
direct or a proxy connection alike (see
[Typed queries](typed-queries.md#start-a-session)).

For a multi-valued field, each comparison needs a matching value independently.
A row with tags `"a"` and `"z"` satisfies both `tag == "a"` and `tag == "z"`.
It also satisfies `tag > "m"` and `tag < "c"` through two different values.
Managers and typed queries use this same rule for rows, first, count, and
existence. Requiring one attribute member to satisfy both conditions needs raw
TypeQL with a shared attribute variable.

String `contains` ignores case. `starts_with` and `ends_with` are case-sensitive.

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
| Python | `raw_transaction` | `execute_query` |
| TypeScript | `rawTransaction` | `executeQuery` |
| Rust | `raw_transaction` | `execute_query` |
| C | `type_bridge_database_raw_transaction` or `type_bridge_proxy_connection_raw_transaction` | `type_bridge_raw_transaction_execute_query` |

Direct contexts support several statements in one provider
transaction. Proxy contexts use the opt-in `/v3/raw` endpoint, which is off
by default. Use generated typed queries and plan builders when you need
schema validation and generated results.

The result is the complete HTTP query-answer dictionary; `answers` contains
its rows or documents. Python integers preserve the provider's full precision.
Use an explicit raw context to group direct statements:

```python
with db.raw_transaction("write") as tx:
    tx.execute_query('insert $p isa person, has name "Ada";')
    tx.execute_query('insert $p isa person, has name "Grace";')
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
