# Model TypeDB data

Split-YAML is the schema and model-authoring authority. Generated Python,
TypeScript/Node, Rust, and C packages project that authority into idiomatic value,
entity, relation, reference, field-token, and role-token types.

## Build a model

1. Declare [attribute types](attributes.md) and scalar constraints.
2. Declare [entities](entities.md), ownership, keys, and inheritance.
3. Declare [relations](relations.md), roles, and allowed players.
4. Express [cardinality, uniqueness, ordering, and metadata](cardinality.md).
5. Use [abstract types](abstract-types.md) for polymorphic query boundaries.
6. Run `type-bridge schema check`, create/review a migration, then run
   `type-bridge schema generate`.

Generated files are projections, not alternate schema authorities. Do not edit
or subclass their package-internal bases. Change Split-YAML and regenerate.

## Application values

Each generated attribute class wraps the target-language scalar for one schema
attribute. Generated entity and relation constructors accept only the exact
projected fields and role players declared by the workspace. Reference types
carry an IID plus the key material needed by relation writes.

The generated packages deliberately differ at language boundaries: Python uses
keyword constructors, TypeScript uses `create(...)` and `bigint` for integer
values, and Rust separates create values from hydrated models. They preserve the
same labels, cardinalities, roles, keys, and query outcomes.

## Python model values

Import Pydantic models from the generated package root. The `models` submodule
exports the same classes and step operations.
For existing manager or query-session code, see the [Python upgrade table](upgrade-3.0.md#python-generated-model-steps).
For a schema with a string key `sku` and an integer `stock`:

```python
from inventory import Item, Stock

item = Item(sku="ABC", stock=Stock(4))
assert item.stock.value == 4
assert Item.model_validate_json(item.model_dump_json()) == item

stored = db.read(Item.get("ABC"))
if stored is not None:
    snapshot = Item.decode_snapshot(stored.encode_snapshot())
    assert snapshot.iid == stored.iid
```

Constructors accept raw scalars or their generated attribute classes.
Optional fields default to `None` and collection fields accept lists.
Relation fields accept their projected player classes. On a class, a field
such as `Item.stock` is a schema token. On an instance it is the stored
nominal attribute. JSON uses decimal text and canonical temporal strings
to preserve nanoseconds, zone names and duration months. Pass a `timedelta`
for a duration input. For canonical text such as `"P1M"`, use
`pydantic.TypeAdapter(Span).validate_python("P1M")`, where `Span` is
your generated duration attribute.

Use `encode_create()` to serialize an authored entity or relation. To restore a
loaded model with its IID and projected players, use `encode_snapshot()` and
`decode_snapshot(data)`. The private `pkg._legacy` entry serves compatibility suites.
Package-root archive codecs accept records from either family.
Struct codecs remain at the package root.

The model generator first uses the projection’s Python member name.
It appends an underscore for method collisions such as `get` → `get_`
and `json` → `json_`, and when a field would hide a generated type in a
Python annotation (`Links` → `Links_`). For names starting with `model_` or an underscore it
prefixes `field_`, e.g. `model-dump` → `field_model_dump`. It adds further
underscores if the schema already uses that spelling. Generation reports
each affected model, original label and Python spelling. The generated class’s
`__tb_field_names__` maps changed projection names to constructor keywords.
TypeDB labels and canonical records retain their schema identities.

## Continue

- [Generated CRUD and transactions](crud.md)
- [Immutable generated queries](typed-queries.md)
- [Workspace generation](generator.md)
- [Split-YAML reference](split-yaml-v1.md)

## Python bindings

`Item.where(...)`, `Item.all()` and `Item.get("ABC")` match items and
their subtypes. Each result has its concrete generated class. A write
through the same binding updates or deletes matching descendants too.
Use `Item.exact()` to restrict a scan to the concrete `Item` type.
Abstract models expose `all()` and `where(...)`. A model exposes `get`
when its single declared or inherited key pins at most one result across
its subtree. For a `datetime-tz` key, use `Meeting.where(Meeting.zoned == value)`.
Different stored zones can represent the same instant, so this lookup returns a list.

```python
from inventory import Item, OrderLine

item = Item.get("ABC").where(Item.stock > 0)
other = Item.where(Item.stock > item.stock)
lines = OrderLine.where(OrderLine.product == item)
```

The generated stub types `ItemQuery` as an `Item`. At runtime,
`isinstance(Item.get("I1"), Item)` is false. Read the binding with
`db.read(item)` to obtain a loaded model. Truth testing, iteration and
model operations such as `model_dump()` on a binding raise
`step_binding_requires_loaded_model`. Printing the binding gives
`<binding Item>`, and printing its stock gives `<plan field Item.stock>`.

An `ItemQuery` from `get` exposes `item.stock` as `Stock`. On a scan it is
`Many[Stock]`. Both are references until the query runs. A loaded
optional stock is `Stock | None`. A multi-valued field such as `Person.tag` has
type `Many[Tag]` on the class and on every binding. A loaded person holds a
`list[Tag]`. Sort rows by a single-valued field on the scan or a joined binding,
for example `people.sort(people.code.desc())` or `lines.sort(items.sku)`.
Sorting by a collection currently returns one row per field value and can
repeat the owner.
Operators on loaded attributes use Python
semantics on their `.value` operands, so comparisons can be used in an `if`.

Each scan introduces a distinct variable. A class field refers to the
receiver of `where`. A field taken from a binding retains that variable,
including across roles and scalar schema function calls. Refining a
binding preserves its identity. Pass a binding such as `Item.get("ABC")` for a
role player or either endpoint of `reachable(...)`. Use `present()` or `absent()` for
ownership and `is_(ConcreteType)` for a type test. Combine predicates
with `&`, `|` and `~`, parenthesizing comparisons. Building a binding
requires no connection.

For a schema function with a thing parameter, pass an entity or relation
binding of the declared type or a subtype. For example,
`select(functions.qualifying_score(Person.get("A"), 3))` selects the
function's scalar result. A scan argument such as `Person.all()` makes
the expression a `Many[Integer]` for this integer-returning function.

## Python write steps

`Item.insert(sku="ABC", stock=4)` and `Item.put(sku="ABC", stock=4)`
record a single model write. Raw keyword values produce one model.
Passing an attribute object (loaded, computed, or a plan field) or a
player binding produces rows. A loaded attribute produces a list of one.
Use its `.value` to request the single-model form.

For an entity with only scalar ownerships, pass a positional list of its
exact generated model to `insert` or `put`. For example,
`db.write(Item.insert([Item(sku="A"), Item(sku="B")]))` returns the stored
models in input order. An empty list returns `[]`. Equal rows in a bulk
`put` share the stored IID and keep their positions in the answer. Each
list is a standalone statement that can be staged in a write block.

```python
item = Item.get("ABC")
decrement = item.set(stock=item.stock - 1)
line = OrderLine.insert(product=item)
attach = OrderLine.all().link(product=item)
detach = OrderLine.all().unlink(product=item)
remove = item.delete()
```

Use `set` for scalar non-key fields. Its source must be single-valued.
Pass `None` to clear an optional field, as in `employee.set(name=None)`.
You can set and clear fields in one call. Omitted fields keep their values.
A target missing a field the call reads keeps all its values, so
`Person.all().set(name=None, n=Person.n + 1)` leaves a person without `n` unchanged.
In a bulk update, `lines.set(total=OrderLine.quantity * 2)` reads each target
row’s own quantity, like SQL `UPDATE order_line SET total = quantity * 2`.
The binding field `lines.quantity` has type `Many[Quantity]`.
Each `link` or `unlink` changes one
edge between the relation and a player binding. A delete returns the
target’s pre-delete snapshot when fired.

## Composing and explaining Python steps

Import `plan`, `select`, `optional`, `collect`, `cross` and the reducer
functions from the generated package root. They are also
available from `type_bridge.steps`.

```python
from inventory import Item, OrderLine, collect, count, mean, plan, select

item = Item.get("ABC")
lines = OrderLine.where(OrderLine.product == item)
items = Item.all()
page = items.sort(Item.sku).limit(10)
orders = OrderLine.where(OrderLine.product == page)
selected = select(page, collect(orders))
total = items.count()
explanation = selected.explain()
summary = items.group_by(Item.sku).reduce(count(), mean(Item.stock))
update = plan(item, lines.delete()).count()
```

A selection ends a plan. Selecting only a keyed binding returns a
one-tuple or `None`. Selecting a scan or a scalar field returns a list
of one-tuples. Pyright preserves each column’s type through width eight.
Wider selections use `tuple[object, ...]` for each row. Use
`optional(lines)` for a model or `None`.
In `select(buyer, optional(lines), lines.quantity)`, the quantity can be
absent, and Pyright types every scalar cell in that selection as nullable.
`collect(lines)` keeps an outer row with no members and returns an empty
list for it. Collected members are distinct and ordered by IID. Apply
windows, counts and reductions to the source binding. Use the original
binding for the total across all pages.

On a binding, `item.iid` is an `Iid` plan operand. A selected IID and the
IID on a loaded model are both `type_bridge.Iid` values. You can compare
them directly or use either one to look up the same dictionary key.
Use `db.read(Item.where(Item.iid == iid).first())` to look up one stored
item by IID. It returns the concrete model or `None`.

Selected fields and group keys keep their attribute class. Expressions and numeric
reductions return their value-domain class. Counts are Python `int`s. A global
reduction returns a tuple. Grouped reductions pair each key (a tuple for multiple
keys) with its result tuple. For example, `dict(group_rows)[3]` looks up a
`Stock(3)` key. Printing that key gives `3`, and its repr is `Stock(3)`.
Wrap temporal text for lookup, as in `groups[Day("2024-01-01")]`, because
loaded temporals compare and hash by their exact Python value when available
and otherwise by their canonical value (the instant for zoned datetimes).
Plan fields raise `TypeError` when hashed. For JSON output, extract the
scalar’s `.value` or its lossless temporal `.canonical` text. Pyright tracks
up to three keys and three reducers.

Use `cross(left, right)` to declare an intentional Cartesian product.
On a binding, place `sort`, `offset` and `limit` before a write to
choose its targets. On a write, they window its results. A final
`first()` yields a value or `None`. `one()` requires exactly one row.
A write in a prefix or a projected column makes the whole plan a write.
For example, a raw insert after a matching prefix returns a model or
`None`, while consecutive unconditional raw inserts return the last model.

`explain()` returns an `ExecutionProgramExplanation` built offline from
the core’s program JSON. Its fingerprint, ordered steps and statement
bounds describe the compiled program for the installed schema. Use
`str(explanation)` to see the provider statements in dispatch order,
including templates for steps that depend on earlier answers.

## An atomic purchase

With a connected shop handle `db`, bind the item and the buyer, then fire
one write. Both updates and the order line commit together.

```python
from shop import Account, Item, OrderLine, plan

item = Item.get("I1").where(Item.stock > 0)
buyer = Account.get("A1").where(Account.balance >= item.price)
purchase = plan(
    item.set(stock=item.stock - 1),
    buyer.set(balance=buyer.balance - item.price),
    OrderLine.insert(order_id="O1", quantity=1, buyer=buyer, item=item),
).first()
line = db.write(purchase)
```

A successful purchase returns the new `OrderLine`. If stock is zero or
the buyer cannot cover the price, the match is empty, stock and balance stay
as they were and `line` is `None`. A cardinality violation rolls back all
three writes and raises a database error.

## Firing Python steps

Import `connect` and `DirectConnectionPolicy` from the generated model
package for a direct connection. Use `connect_proxy(endpoint, headers=...)`
from the same package for an HTTP proxy. Both handles accept the same steps.

```python
from inventory import DirectConnectionPolicy, Item, connect

db = connect(DirectConnectionPolicy("localhost:1729", "inventory"))
try:
    item = db.read(Item.get("ABC"))
    with db.write() as tx:
        changed = tx.stage(Item.get("ABC").set(stock=5))
        total = tx.stage(Item.all().count())
    updated_items = changed.result()
    inventory_size = total.result()
finally:
    db.close()
```

`db.read(statement)` and `db.write(statement)` each commit one transaction
and return its typed result. To commit multiple statements together, use
`with db.read() as tx` or `with db.write() as tx`. The transaction runs
staged statements in order on clean exit. Read each handle with
`result()` after the block succeeds. An exception in the block discards
the staged work. Reading a handle before commit or after the block fails raises
`staged_not_committed`. The exception from the block carries the failure cause.
Models returned by a delete have `deleted == True` and
retain their fields and IID from before deletion.

Use `db.with_limits(QueryExecutionResourceLimits(...))` to tighten the
budget for a call or a block. Each supplied dimension is clamped to its
parent’s ceiling. Omitted dimensions inherit that ceiling. The derived
handle shares the connection, so other callers keep their own budgets.
`db.with_cancellation(token)` accepts a `QueryCancellation` and retains
any parent tokens. Both policy classes are available from `type_bridge_core`.

For asyncio, await the generated `connect_async(policy)` or
`connect_proxy_async(endpoint, ...)`. Await individual reads and
writes. In an async block, stage locally and read the committed results
after exit.

```python
adb = await connect_async(policy)
try:
    async with adb.read() as tx:
        found = tx.stage(Item.get("ABC"))
        total = tx.stage(Item.all().count())
    item, size = found.result(), total.result()
finally:
    await adb.close()
```
