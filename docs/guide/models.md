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
carry an IID and the key material for the referenced player.

The generated packages deliberately differ at language boundaries: Python uses
keyword constructors, TypeScript writes plain field values (`bigint` for
integers) through model values that build plans, and Rust separates create
values from hydrated models. They preserve the
same labels, cardinalities, roles, keys, and query outcomes.

## Python model values

Import Pydantic models from the generated package root. The `models` submodule
exports the same classes and step operations.
For existing manager or query-session code, see the [Python upgrade table](upgrade-3.0.md#python-generated-model-steps).
For a schema with a string key `sku` and an integer `stock`:

```python
from shop import Item, Stock

item = Item(sku="ABC", stock=Stock(4))
assert item.stock == Stock(4)
assert Item.model_validate_json(item.model_dump_json()) == item

stored = db.read(Item.get("ABC").first())
if stored is not None:
    snapshot = Item.decode_snapshot(stored.encode_snapshot())
    assert snapshot.iid == stored.iid
```

Constructors accept raw scalars or their generated attribute classes.
Optional fields default to `None` and collection fields accept lists.
Relation fields accept their projected player classes. On a class, a field
such as `Item.stock` is a schema token. On an instance it is the stored
nominal attribute. JSON spells each value as TypeDB's `fetch` prints it
(`"1.25dec"` for a decimal, temporal text that keeps nanoseconds, zone
names and duration months), read and printed by the core. Pass a `timedelta`
for a duration input. For canonical text such as `"P1M"`, use
`pydantic.TypeAdapter(Span).validate_python("P1M")`, where `Span` is
your generated duration attribute.

A model also travels as the object TypeDB's `fetch { $x.* }` prints: a
field answers to its attribute's label (`in-stock`) beside its Python name
(`in_stock`), and `model_dump_json(by_alias=True)` prints the labels.
`model_json_schema()` names its properties by label too.
`model_validate_json` reads `fetch`'s text and checks every rule the schema
declares. What it raises for a broken document:

| The document | Raises |
| --- | --- |
| is not JSON text, or not one object | pydantic `ValidationError` (`json_invalid`, `model_type`) |
| has a key no field answers to | pydantic `ValidationError` (`extra_forbidden`) |
| leaves out a required field | pydantic `ValidationError` (`missing`) |
| names a key twice: a field by name or by label, or an unknown key | `TypeBridgeError` `record_json_malformed` |
| spells a value in another JSON type or text than `fetch` does | `TypeBridgeError` `json_value_invalid` |
| breaks a schema rule | `TypeBridgeError` with the rule's code, such as `regex_constraint_violation` |

Only `Item.model_validate_json(text)` sees the text's keys, so only it
refuses a key named twice. `TypeAdapter(Item).validate_json(text)` and a
model read inside another model's JSON are parsed by pydantic, and a dict
(FastAPI decodes a request body to one first) by `json`; both keep the
last value.

`insert` and `put` take one entity model, loaded or read, and write every
field it holds:

```python
# A supplier's feed for item I1.
feed = '{"price":3,"sku":"I1","stock":5}'
(i1,) = db.write(Item.put(Item.model_validate_json(feed)))
# Printed with the labels, the stored item is the feed again.
assert i1.model_dump_json(by_alias=True) == feed
# A read model is written again without naming its fields.
same = db.write(Item.put(i1))
```

An empty field prints as `null` or `[]` where `fetch` leaves it out.
Both load back the same.

### Player keys in a relation write

A relation insert or put can take a player model. For example,
`OrderLine.insert(item=pen)` matches the item by `pen.sku`. It does
the same lookup as `OrderLine.insert(item=Item.get(pen.sku))`. Only
the key participates. The item must already exist. The write leaves
the item's stock and price alone.

This rule also applies to a model read from the database. If a different
item now holds the SKU, the order line refers to that item. If the SKU
has no match, the row writes no line. For a particular stored identity,
pass a binding such as `Item.where(Item.iid == iid)`. Use bindings for conditions,
`link` and `unlink`, or when the player has no single unambiguous key.

For a compact record, use `line.to_json()` and `OrderLine.from_json(text)`.
The latter returns a write input. For example, passing
`'{"item":{"sku":"I1"},"quantity":2}'` to `OrderLine.from_json` gives
a record for `OrderLine.insert(record)`. To keep a player's other fields
in a Pydantic document, use `model_dump_json` and `model_validate_json`.
If a role accepts several player types, the full Pydantic document
includes `"$type"` on each player. Keep this label when you load the
document. A parent and child can have identical fields but match
different things. A role with one player type needs no label.

The compact form uses schema labels. Give one key object for a single
player and an array of key objects for a list. If several allowed player
types use the same key label, include the concrete type, for example
`{"$type":"book","sku":"I1"}`. Use named inputs if a field and role
share a label.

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
Use `Item.exact()` to restrict a scan to the concrete `Item` type,
or `Item.get_exact("ABC")` for a key lookup on that type alone.
Abstract models expose `all()` and `where(...)`. A model exposes `get`
when its single declared or inherited key pins at most one result across
its subtree. For a `datetime-tz` key, use `Meeting.where(Meeting.zoned == value)`.
Different stored zones can represent the same instant, so this lookup returns a list.

```python
from shop import Item, OrderLine

item = Item.get("ABC").where(Item.stock > 0)
other = Item.where(Item.stock > item.stock)
lines = OrderLine.where(OrderLine.item == item)
```

The generated stub types `ItemQuery` as an `Item`. At runtime,
`isinstance(Item.get("I1"), Item)` is false. `db.read(item)` returns a
list of loaded models, empty when no item has the key. `db.read(item.one())`
returns the model, and `db.read(item.first())` the model or `None`. Truth
testing, iteration and model operations such as `model_dump()` on a binding raise
`step_binding_requires_loaded_model`. Printing the binding gives
`<binding Item>`, and printing its stock gives `<plan field Item.stock>`.

A required field such as `item.stock` has type `Stock` on a keyed lookup
and on a scan. Each row supplies one stock value. An optional field such
as `person.nickname` has type `Scalar[Nickname, None]` on a binding.
Selecting it returns `Nickname | None` in that column. A loaded person
holds `Nickname | None` directly.

A field with multiple values has type `Many[Tag]` when the minimum is zero
and `RequiredMany[Tag]` when at least one tag is required. A loaded person
holds a `list[Tag]`. Selecting the field reads a tag per matching row.
The column can be `None` only when a row can lack the value, for example
if the minimum is zero or the binding is optional.

Sort rows by a field on the scan or a joined binding, for
example `people.sort(people.code.desc())` or `lines.sort(items.sku)`. A
multi-valued sort key gives one row per value, as TypeQL's `has` binds it.
Operators on loaded attributes use Python
semantics on their `.value` operands, so comparisons can be used in an `if`.

Each scan introduces a distinct variable. A class field refers to the
receiver of `where`. A field taken from a binding retains that variable,
including across roles and scalar schema function calls. Refining a
binding preserves its identity. Pass a binding such as `Item.get("ABC")` for a
role player or either endpoint of `reachable(...)`. Use `present()` or `absent()` for
ownership. A type test `p.is_(Person)` includes subtypes,
and `p.is_exact(Person)` matches only a `Person`. Combine predicates
with `&`, `|` and `~`, parenthesizing comparisons. Building a binding
requires no connection.

For a schema function with a thing parameter, pass an entity or relation
binding of the declared type or a subtype. For example,
`select(functions.qualifying_score(Person.get("A"), 3))` selects the
function's scalar result. Its selected type is `Integer | None`. A function
can leave its cell empty, for example when no score reaches the threshold.
Expressions such as `functions.qualifying_score(person, 3) + 1` preserve
that possibility.

## Python write steps

`Item.put(sku="ABC")` matches an item or any subtype with the supplied
fields. `Item.put_exact(sku="ABC")` matches only an `Item`. Both return
every match as stored and create an `Item` when there is no match.
The same choice applies to whole models and lists. Build each row in
a list with the same method you use to write the list.

`Item.insert(sku="ABC", stock=4)` and `Item.put(sku="ABC", stock=4)`
accept raw keyword values. An insert or put returns a list with one stored
model per row, also when it passes an attribute object (loaded, computed, or a
plan field) or a player binding. Write `.one()` for the model, as in
`db.write(Item.insert(sku="ABC").one())`.

For an entity with only scalar ownerships, pass a positional list of its
exact generated model to `insert` or `put`. For example,
`db.write(Item.insert([Item(sku="A"), Item(sku="B")]))` returns the stored
models in input order. A list `put` runs every row as TypeDB
does and returns the models TypeDB answers for them. An empty list returns `[]`. `.count()` on either
returns the number of rows written instead, as each statement's `reduce
$n = count;` added up. Each list is a standalone statement that can be
staged in a write block. A list may also hold the model's own keyword
writes. A relation's list can contain its own models, records loaded
from JSON, or named writes such as
`OrderLine.insert(quantity=1, buyer=Account.get("A1"), item=Item.get("I1"))`.
Use one form throughout a list. Consecutive rows
that differ only in their literals are one statement, and the statements
run in the rows' order, so a row whose player matches nothing writes
nothing; what TypeDB does with equal rows is TypeDB's ([How often a write
runs](../reference/query-plan.md#how-often-a-write-runs)). The list returns
the relations each statement wrote, in TypeDB's order.

```python
item = Item.get("ABC")
in_stock = item.where(Item.stock > 0)
decrement = in_stock.set(stock=in_stock.stock - 1)
line = OrderLine.insert(item=item)
attach = OrderLine.all().link(item=item)
detach = OrderLine.all().unlink(item=item)
remove = item.delete()
```

Use `set` for scalar non-key fields; a many-valued field, `None` included, is
refused with `query_plan_update_cardinality`. A multi-valued source gives one row per
value, as TypeQL's `has` binds it, and the write runs once per row.
Pass `None` to clear an optional field, as in `employee.set(name=None)`.
You can set and clear fields in one call. Omitted fields keep their values.
A write value that reads an optional field skips the things that lack it, as
TypeQL's `has` does: `Person.all().set(n=Person.n + 1)` writes only the
persons that have an `n`.
With `lines = OrderLine.where(OrderLine.quantity.present())`,
`lines.set(quantity=OrderLine.quantity * 2)` doubles each matched line’s quantity.
The binding field `lines.quantity` has type `Quantity`. You can also write
`lines.set(quantity=lines.quantity * 2)`.
Each `link` or `unlink` changes one
edge between the relation and a player binding. A delete returns the
target’s pre-delete snapshot when fired.

## Composing and explaining Python steps

Import `plan`, `select`, `optional`, `collect`, `cross` and the reducers
`count`, `sum_`, `min_`, `max_`, `mean`, `median` and `std` from the generated
package root. They are also available from `type_bridge.steps`.

```python
from shop import Item, OrderLine, collect, count, mean, plan, select

item = Item.get("ABC")
lines = OrderLine.where(OrderLine.item == item)
items = Item.all()
page = items.sort(Item.sku).limit(10)
orders = OrderLine.where(OrderLine.item == page)
selected = select(page, collect(orders))
total = items.count()
explanation = selected.explain()
summary = items.group_by(Item.sku).reduce(count(), mean(Item.stock))
update = plan(item, lines.delete()).count()
```

A selection ends a plan. Selecting a binding, keyed or not, or a scalar
field returns a list of one-tuples. Pyright preserves each column’s type
through width eight.
Wider selections use `tuple[object, ...]` for each row.
`select(person.identifier, person.nickname)` can return a missing nickname
while keeping a required identifier. Use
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

`count()` counts rows. `count(people.nickname)` counts present nicknames.
With one nickname among two people,
`db.read(people.reduce(count(), count(people.nickname)))` gives `(2, 1)`.
Group by a constant with `people.group_by(5).reduce(count())` to get
`[(5, (2,))]`. With no people the global counts are both zero and there
are no groups. Grouping by `people.nickname` matches only people who
have a nickname.

A literal group key keeps its Python type. Selected fields and field
group keys keep their attribute class. Expressions and numeric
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
A plan answers what its last step answers: a plan that ends in a literal
insert returns a list of the inserted models.

`explain()` returns an `ExecutionProgramExplanation` built offline from
the core’s program JSON. Its fingerprint, ordered steps and statement
bounds describe the compiled program for the installed schema. Use
`str(explanation)` to see the provider statements in dispatch order,
including templates for steps that depend on earlier answers.

## An atomic purchase

With a connected shop handle `db`, bind the item and the buyer, then fire
one write. The steps run in order, and a condition gates only the writes
after the step that first mentions it, so the plan names `buyer` first:
its match checks the stock and the balance before any write
([Rows](../reference/query-plan.md#stages-run-in-order)). Both updates and
the order line then commit together, or nothing is written.

```python
from shop import Account, Item, OrderLine, plan

item = Item.get("I1").where(Item.stock > 0)
buyer = Account.get("A1").where(Account.balance >= item.price)
purchase = plan(
    buyer,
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
with db.write() as tx:
    changed = tx.stage(Item.get("ABC").set(stock=5))
    total = tx.stage(Item.all().count())
updated_items = changed.result()
inventory_size = total.result()
```

`db.read(statement)` and `db.write(statement)` each commit one transaction
and return its typed result. To commit multiple statements together, use
`with db.read() as tx` or `with db.write() as tx`. The transaction runs
staged statements in order on clean exit. Read each handle with
`result()` after the block succeeds. An exception in the block discards
the staged work. Reading a handle before commit raises `staged_not_committed`.
After the block, a handle the exception discarded raises
`transaction_rolled_back`, and a handle whose commit failed raises that
failure, the cause the block's exception carries.
Models returned by a delete have `deleted == True` and
retain their fields and IID from before deletion.

Use `db.with_limits(QueryExecutionResourceLimits(...))` to tighten the
budget for a call or a block. Each supplied dimension is clamped to its
parent’s ceiling. Omitted dimensions inherit that ceiling. The derived
handle shares the connection, so other callers keep their own budgets.
`db.with_cancellation(token)` accepts a `QueryCancellation` and retains
any parent tokens. Both policy classes are available from `type_bridge_core`.

To obtain an async handle `adb`, await the generated `connect_async(policy)` or
`connect_proxy_async(endpoint, ...)`. Await individual reads and
writes. In an async block, stage locally and read the committed results
after exit.

```python
from type_bridge.steps import AsyncStepConnection

async def read_inventory(adb: AsyncStepConnection):
    async with adb.read() as tx:
        found = tx.stage(Item.get("ABC").one())
        total = tx.stage(Item.all().count())
    return found.result(), total.result()
```
