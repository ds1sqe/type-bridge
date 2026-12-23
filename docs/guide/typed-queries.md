# Immutable generated queries

Python applications compose model steps and fire them with `db.read` or `db.write`.
The examples below also show how to build and execute TypeScript and Rust step plans.

See [Debugging plans](debugging.md) to inspect built plans and follow native
execution and hydration through the host logger.

TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect.

## Bind a model

In Python, start with a model binding from the [quick-start schema](../getting-started/quickstart.md):

```python
from app_models import Employment, Person, select

people = Person.where(Person.age >= 18)
jobs = Employment.where(Employment.employee == people)
rows = db.read(select(people, jobs))
```

Use `await db.read(...)` on the generated asynchronous handle.
In TypeScript, generated models are step values. A connection's `read`
and `write` fire the plans built from them (see the
[TypeScript guide](typescript.md#read)).

Abstract models have no direct instances. Use the SDK read form below to read
concrete descendants. Concrete model managers and `exact(ConcreteModel)` retain
exact matching.

| SDK | Reading an abstract type |
| --- | --- |
| Python | `db.read(Party.all())` returns concrete descendants. |
| Node | `Party.all()` and `Party.where(...)` read concrete descendants. Use `Person.exact()` on a concrete model to exclude its subtypes. |
| C | `<pkg>_party_all` selects concrete descendants. Read the variant through `<pkg>_party_at`. |
| Rust | `Party::all()` reads the closed `PartyFamily`. Use `exact()` on a concrete parent to read its own model. |

The session APIs and generic recordings require an explicit subtype binding for abstract
types. Dynamic exact bindings report `query_plan_abstract_exact_read` before
provider I/O. Generic plans report the same diagnostic at build time.

In the session APIs, use `exact(Model)` for exactly one concrete schema type and `subtypes(Model)` for a
polymorphic binding. Concrete result evidence determines the generated class
used for hydration.

## Match fields and roles

A binding exposes its model's fields and roles as members. Predicates take
raw values of the field's value type. Python predicates and Rust session
predicates also accept generated attribute wrappers. In TypeScript, pass
`attribute.value` when comparing with an attribute from a loaded row.


```ts
const person = Person.where(Person.age.ge(18n));
const employment = Employment.where(Employment.employee.eq(person));
const rows = await db.read(select(person, employment).sort(person.displayName).limit(100)); // [Person, Employment][]
```

```rust
use app_models::*;

let person = Person::where_(Person::AGE.ge(18));
let employment = Employment::where_(Employment::EMPLOYEE.eq(&person));
let rows: Vec<(Person, Employment)> = db
    .read(select((&person, &employment)).limit(100))
    .await?;
```

Rust plans are typed step values ([Rust Client](rust.md#plans)): a
binding accepts field-token and expression comparisons. Its fields
(`person.age()`) come from the generated `PersonFields` trait. Building a
plan is infallible; an invalid literal is reported by `explain` or when the
plan is fired, before any provider call.

In Python use `absent()` to test for a missing field. See [queries and predicates](queries.md).
TypeScript fields expose `eq`, `ne`, `lt`, `le`, `gt` and `ge`.

A field or role whose name collides with a binding method (`select`, `where`,
`links`, `eq`, ...) is escaped, and generation reports the escaped name. A
relation that owns `x` and relates `x` exposes the field as `x` and the role as
`x_2` in every SDK.

Bindings, field tokens, role tokens, predicates, selections, and queries are
immutable and carry one projection identity. Cross-package composition fails
before execution.

### Scalar schema functions

Pass a binding as a thing argument. A scalar argument can be a literal or
another call, so calls can nest. Select the result in the function's
declared scalar domain. A reduction inside a function can return a row
with a missing cell. Check for `None` in Python and `null` in TypeScript
before using the result. A function that yields no row gives an empty
result for that input.

=== "Python"

    Use the package generated from the schema that declares `qualifying-score`.

    ```python
    from app_models import Person, functions, select

    person = Person.all()
    score = functions.qualifying_score(person, 1)
    rows = db.read(select(functions.qualifying_score(person, score)))
    ```

=== "TypeScript"

    Import the function and its model from the package generated for the
    scoring schema. The inner call supplies the outer call's integer
    argument.

    ```ts
    import { Person as ScoredPerson, qualifyingScore } from "./generated_package/dist/index.js";

    const candidate = ScoredPerson.all();
    const score = qualifyingScore(candidate, 1n);
    const scores: [bigint | null][] = await db.read(select(qualifyingScore(candidate, score)));
    ```

=== "Rust"

    ```rust
    let person = Person::all();
    let score = qualifying_score(&person, 1);
    let rows: Vec<(Option<i64>,)> =
        db.read(select((qualifying_score(&person, score),))).await?;
    ```

### Comparison domains

TypeScript step comparisons take a literal or expression of the field's value type.
The same rule applies to Rust query sessions and canonical manager filters.
Integer, double and decimal
are distinct domains there, as are date, naive datetime and zoned datetime.
Use raw TypeQL, or outside TypeScript the generic Plan builder, for cross-numeric-type comparisons;
these pass the comparison to TypeDB unchanged and use TypeDB semantics, without
a client-side predicate evidence comparison.

Cross-type numeric comparison can lose precision. On TypeDB 3.16.0-rc0,
integer `9007199254740993` compares equal to double
`9007199254740992.0`. The server also reports decimal
`-0.10000000000000001dec > -0.1` (double), a probable upstream ordering bug.
Cross-type results can also depend on query shape: a hand-written attribute
comparison and a statement with explicit typed attribute bindings can return
different match sets. A generic Plan follows the result of its exact emitted
TypeQL statement. TypeBridge keeps typed-query and manager evidence checks
within one numeric domain rather than approximating that undocumented
cross-type comparator.

### Vectors

A vector attribute (TypeDB 3.16, see [Attributes](attributes.md))
is a Python field of floats, written, replaced and cleared like any other and
read back as a tuple with the same float32 bits. TypeDB orders no vectors, so a
vector field compares by `==` and `!=` only. Integers are taken as float32
elements, as TypeDB takes them. A vector of another length is another value
type: it is refused with `wrong_scalar_domain` at its field before anything
is sent. An empty vector, one with more than 65,535 elements or one with a
non-finite element is refused with `invalid_canonical_scalar`, at the field
when written or compared with one. Compared with a vector field, a valid
vector of another length is refused by the plan with
`query_plan_value_type_mismatch`. The shop's story, run live on TypeDB 3.16:

```python
from app_models import Item
from type_bridge import TypeBridgeError

db.write(Item.insert(item_id="Coke", embedding=[0.9, 0.1, 0.0, 0.0]))
db.write(Item.get("Coke").set(embedding=[0.0, 1.0, 0.0, 0.0]))
(coke,) = db.read(Item.where(Item.embedding == [0.0, 1.0, 0.0, 0.0]))
assert coke.embedding.value == (0.0, 1.0, 0.0, 0.0)
try:
    db.write(Item.get("Coke").set(embedding=[1.0, 0.0, 0.0]))
except TypeBridgeError as refused:
    assert refused.code == "wrong_scalar_domain"
else:
    raise AssertionError("a length-3 embedding is refused")
db.write(Item.get("Coke").set(embedding=None))  # cleared
```

## Native plans

In Python use `plan(...)` to compose dependent writes, `cross(...)` for a
Cartesian product and `select(...)` for a typed tuple. The [model guide](models.md#composing-and-explaining-python-steps)
shows collection, windows and reductions. The [Python upgrade guide](upgrade-3.0.md#python-generated-model-steps)
pages a root binding before collecting its children.

Generated Rust step plans use the same core validation and execution.

TypeScript joins step values into one statement with `plan(...)`. Use
`cross(left, right)` for an intentional Cartesian product. See
[TypeScript plans](typescript.md#one-statement-plan) and the
[3.0 upgrade guide](upgrade-3.0.md#native-plan-execution-replaces-v1v2).

## Bounded reachability

Python's `reachable(left, right, Relation, Relation.from_role, Relation.to_role,
minimum=1, maximum=3)` connects two model bindings through the declared
roles of a relation. Use the condition in `where`. Each hop must admit the
selected player types. A bounded traversal and a direct role join both
declare how the selected models are connected. The condition negates
(`~reachable(...)`) and joins one branch of `|` like any other, as TypeQL
places the hop disjunction inside `not` or `or`.

## Selection shapes

Python `select(a, b)` returns rows of typed tuples. Up to eight columns retain
their individual types. Use `collect(children)` for a list per parent or
`optional(child)` for a child that may be absent. Page the parent binding
before selecting its children. A selection ends like a binding, with
`first()`, `one()`, `count()` and, in a read, `exists()`, in Python,
TypeScript and Rust. The count is the number of rows the selection answers:
each value of a multi-valued column, or each member of an optional column,
is a row, and a collected column adds none: it lists the members of its
row's own person, even when two rows show equal values. An optional
column with nothing else matched, such as `select(optional(links))`
alone, answers the rows its `try` makes, as TypeDB does: one row with
the cell absent when nothing matches. Match or select the person to get
a row per person. `limit()` and
`offset()` bound those rows, with each row's collected list kept whole.
`sort()` by a selected column orders the rows by that cell and keeps
every row, an absent value first ascending and last descending; a sort
key that is not a column drops a row without the value and repeats one
per value of a multi-valued key, as a sort on a binding does.
`distinct()` merges rows equal on every column, keeping a row whose value
is absent. The person a collected column's members join, or a sort key
that is not a column reads, must be a model or optional column: without
it, `select(person.score, collect(links)).distinct()` and its count are
refused with `query_plan_step_collect_scope`; select `person` too. A
member condition given the same Rust `Value` as a column (a clone)
compares with that row's cell, so `distinct()` needs only that column;
Python and TypeScript read a field afresh on each access. TypeDB answers
`count()` and `exists()` without fetching a column, so
`select(person).distinct().count()` counts distinct persons in one
statement. A `select` before another step keeps only its columns, binds
a selected value as required, and a later match sees equal rows once.

TypeScript `select(a, b, ...)` answers one tuple per row.
To sort on an optional product, put the sort on the selection.
See [stores and their buyers](shop-queries.md#stores-and-their-buyers)
for a store with no products and a product with no buyers.

### Arithmetic inside a condition

A comparison in one branch can read a field the other branch
doesn't need. For example, a person with no recorded age can still
match by ID. The calculation stays inside its branch.

```python
adult_next_year = Person.age + 1 >= 18
included = db.read(Person.where((Person.person_id == "p1") | adult_next_year))
remaining = db.read(Person.where(~adult_next_year))
```

The second query keeps a person with no recorded age. If both branches of
the first match, both answers can be present. Select the person and
use `distinct()` when each person should appear once. A step's `count()`
asks TypeDB for `reduce count`. On 3.16.0-rc1, a match with overlapping
branches can return five rows and count four. To count the rows
you fetched, use `len(included)`.
TypeBridge also keeps the order you wrote the alternatives in.
When a field has several values, reversing the alternatives can
change how often a person appears on this server version.

### One write per drink

A write runs once per input row. When the same product occurs
in two pairs, `select(product).distinct()` passes it on just once.
See [shop listings](shop-queries.md#one-write-per-drink) for an
example with two drinks and three matching pairs.

## Terminals

TypeScript windows a binding or a selection. To read a page and its total
from the same transaction, stage both reads in the block below.

```ts
const people = Person.all().sort(Person.personId);
await db.read(people.offset(0).limit(100)); // Person[]
const [page, total] = await db.read((tx) => [tx.stage(people.limit(25)), tx.stage(people.count())]);
await db.read(people.first()); // Person | null
```

In Rust, sort the selection before applying a bounded terminal:

```rust
let people = Person::all().sort(Person::PERSON_ID);
db.read(people.clone().limit(100)).await?;
db.read(people.clone().offset(100).limit(100)).await?;
// A page and its total from one snapshot.
let mut read = db.read_transaction().await?;
let page = read.stage(people.limit(25))?;
let total = read.stage(Person::all().count())?;
read.commit().await?;
```

### Explain a terminal

Rust session terminals expose an `explain` view. For TypeScript, call
`explain()` on the plan you would pass to `read` or `write`. The Rust
step example below explains a sorted, bounded plan.

```ts
people.limit(100).explain(); // TypeScript: every plan explains itself
```

```rust
Person::all().sort(Person::PERSON_ID).limit(100).explain()?; // Rust
```

Grouped queries, managers and filters have the same view. See
[Debugging plans](debugging.md#typed-queries-and-managers).

## Direct reductions and grouping

In Python, group or reduce a binding directly, as in `db.read(people.reduce(count()))`.
Use `count(people.nickname)` to count rows with a nickname. Use
`people.group_by(5).reduce(count())` for one group keyed by `5` when
there are matching people. See [Python models](models.md) for results
on empty input.

Rust plans take `count()`, `sum(Person::SCORE)`, `min`, `max`, `mean`, `median`
and `std` from `type_bridge::step` and group by one field.
TypeScript exports `count`, `sum`, `min`, `max`, `mean`, `median` and `std`.
Reduce a binding or a selection. Its `count()` takes no binding and
`groupBy` takes one field.

```ts
const [population, totalAge] = await db.read(Person.all().reduce(count(), sum(Person.age))); // [bigint, bigint]
const byAge = await db.read(Person.all().groupBy(Person.age).reduce(count())); // groups by age
```

```rust
let (people, total): (u64, i64) = db
    .read(Person::all().reduce((count(), sum(Person::SCORE))))
    .await?;
let by_score: Vec<(i64, (u64,))> = db
    .read(Person::all().group_by(Person::SCORE).reduce((count(),)))
    .await?;
```

## Proxy connections

Use the generated `connect_proxy(endpoint, headers=...)` in Python. The
handle accepts the same read and write steps as a direct connection.
TypeScript fires the same plans on a proxy connection's `read` and `write`.

```ts
import { QueryExecutionResourceLimits, connectProxy } from "app-models";

const proxy = await connectProxy("https://typebridge.example", {
  headers: [["Authorization", `Bearer ${token}`]],
});
const bounded = proxy.withLimits(new QueryExecutionResourceLimits({ items: 100n, timeoutMilliseconds: 30_000n }));
const boundedRows = await bounded.read(Person.all().limit(50)); // Person[]
```

`connectProxy` takes `advertisement`, `headers`, `tls`, and `answerLimits`
options. Building a plan stays local; one `read` or `write` performs one
exchange and materializes through the same package projection as direct
execution.

Rust opens either connection from one policy with `SCHEMA.connect(policy)`
([Direct or proxy](rust.md#direct-or-proxy)); C fires each statement of
steps on a proxy connection with the same arguments as on a database
([Fire a statement](c.md#fire-a-statement)).

### Deletion snapshots

In the manager APIs use `delete_returning` when you need the stored values of the things being
deleted. Plain `delete` keeps its existing return value and execution path.
The returning operation captures the matching things, then deletes them in the
same transaction. A failure does not return a successful deletion snapshot.
Deleting a relation captures its players without deleting those players.

#### 1. Code

Exact-type manager calls return a fresh model hydrated from the database,
rather than the object passed by the application.

For Python use `db.write(Person.where(Person.iid == iid).delete())`. Each returned
snapshot carries the stored fields and IID.

```typescript
const deleted = await db.write(Person.get("ada").delete()); // Person[], each marked deleted
```

In TypeScript, `Person.get("ada")` also matches a subtype with that key.
A missing key gives an empty array.

```rust
// A delete answers the models it deleted, in one statement.
let deleted: Vec<Person> = database.write(Person::get("ada").delete()).await?;
assert!(deleted.iter().all(Person::deleted));
```

Batch snapshots preserve input order and omit missing things; their parallel
input indexes retain each snapshot's original row. A missing single target
returns `count: 0`, empty `items`, and absent `item`. A returned deleted root
cannot be submitted for another mutation: it is refused with `thing_deleted`.
A surviving relation player remains usable. Python and TypeScript expose
`deleted`; generated Rust models and their subtype-family enums expose
`deleted()`. A TypeScript `delete()` always answers the deleted models; its
`count()` answers the number without reading them.

A manager bound to an existing transaction returns its snapshot without
committing that transaction. The caller must still commit; receiving the
snapshot does not prove that the deletion was committed. Staged-plan answers
become available only after the staged transaction completes successfully.

#### 2. Plan

The core snapshot construct is a fetch immediately before the terminal delete.
This abbreviated plan shows the operation and answer shape; bindings, authority,
inputs and the exact match are omitted:

```json
{
  "pipeline": [
    {"kind": "match", "patterns": ["exact type and requested identity"]},
    {"kind": "fetch", "thing": 0, "roles": []},
    {"kind": "delete", "items": [{"kind": "thing", "binding": 0}]}
  ],
  "operation": {"kind": "write", "returns": "rows"},
  "output": {"kind": "rows", "columns": []}
}
```

Such a plan requires `query.write.delete-snapshot`. A relation capture includes
a player list for every declared role in each snapshot. A subtype-inclusive plan retains each root's concrete `_type`. Manager
calls above select their exact type; they do not implicitly delete subtypes.

#### 3. TypeQL

The batch entity path matches the requested IIDs in the statement. For three
IIDs, its capture statement and then its deletion, sent on the same
transaction:

```typeql
match $root0 isa! person; { $root0 iid 0x20; } or { $root0 iid 0x21; } or { $root0 iid 0x22; }; fetch { "_iid": iid($root0), "_type": ( match $root0 isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $root0.*}};
```

```typeql
match $root0 isa! person; { $root0 iid 0x20; } or { $root0 iid 0x21; } or { $root0 iid 0x22; }; delete $root0;
```

#### 4. Result and cost

The capture's `_type` selects the generated model; `_iid` supplies its identity,
and `attributes` supplies its stored fields. The returned Python `Person` or
Rust `Person` is marked deleted. For example, a stored age of 18 remains 18 in
the snapshot even if the caller changed its local object's age to 99 without
saving it. For a subtype-inclusive core plan, `_type: "report"` and
`_type: "memo"` hydrate the corresponding concrete document types.

Snapshot deletion reads and materializes the selected data before deleting
it. Plain deletion avoids that work. To estimate the cost for your workload,
compare the two operations on the same data, including commit and answer
materialization. For a proxy, include the signed request and reply.

### Generated plan authoring

TypeScript joins generated model steps with `plan(...)` and reads the result
when the plan fires. C uses a plan opened by the generated package. C handles
belong to their plan. Rust composes generated
steps with `plan((..))`. Comparisons and assignments forward to the shared
Rust builder. Caller literals become
typed `given` columns; see the
[implicit input naming rule](../reference/query-plan.md#implicit-input-names).
Building and inspecting a plan performs no database I/O. Staging defers its
execution until commit. A result can be read only after commit succeeds.

In a [statement authored as steps](../reference/query-plan.md#statements-as-steps),
a field read by a `set`, `insert` or `put` value is bound in the match, as
TypeQL's `has`: a thing that lacks the field is not a row, and no write
runs for it. An answer-only scalar is read after the rows
are fixed, so a missing value gives a null cell.

#### Purchase: code

The following examples select inserted `Purchase` models. The
[conformance purchase program](https://github.com/ds1sqe/type-bridge/tree/master/examples/purchase)
ends the same steps with `count()` to measure how many rows the purchase wrote.

Steps run in order, and a condition first mentioned after a write does not
gate that write ([Rows](../reference/query-plan.md#stages-run-in-order)), so
each purchase names `buyer` first: its match checks the stock and the
balance before any write.
For the equivalent Python steps see [an atomic purchase](models.md#an-atomic-purchase).
=== "TypeScript"

    ```typescript
    const item = Item.where(Item.itemId.eq("I1"), Item.stock.gt(0n)); // Binding of Item
    const buyer = Account.where(Account.accountId.eq("A1"), Account.balance.ge(item.price)); // Binding of Account
    const order = plan( // Rows<Purchase, "write">
      buyer, // matched first: its checks gate every write after it
      item.set({ stock: item.stock.sub(1n) }),
      buyer.set({ balance: buyer.balance.sub(item.price) }),
      Purchase.insert({ orderId: "O1", buyer, item }),
    );
    const orders = await db.write(order); // Purchase[]; orders[0]?.orderId?.value === "O1"
    ```

=== "Rust"

    ```rust
    let item = Item::get("I1").where_(Item::STOCK.gt(0)); // Binding<Item>
    let buyer = Account::get("A1").where_(Account::BALANCE.ge(item.price()));
    let order = plan(( // Rows<Purchase, Write, AppSchema>
        buyer.clone(), // matched first: its checks gate every write after it
        item.set(Item::STOCK, item.stock() - 1),
        buyer.set(Account::BALANCE, buyer.balance() - item.price()),
        Purchase::insert().order_id("O1").buyer(&buyer).item(&item),
    ));
    let mut tx = db.write_transaction().await?;
    let staged = tx.stage(order)?; // Staged<Vec<Purchase>>
    tx.commit().await?;
    let orders = staged.result()?; // Vec<Purchase>; orders[0].order_id == Some("O1")
    ```

=== "C"

    The [C purchase example](c.md#write-statements-as-steps) refines two
    handles, updates both and inserts an order line. The three write steps
    run in one transaction.

#### Purchase: plan

The first match checks stock and balance before the stock update. A second
match reads the balance and price again for the charge. The insert links
the buyer and item, then the fetch returns the new purchase with its players.
All four SDKs use the same core fetch implementation and validate the answer
before commit.

```json
{"operation":{"kind":"write","returns":"rows"},"pipeline":[{"kind":"match"},{"kind":"update"},{"kind":"match"},{"kind":"update"},{"kind":"insert"},{"kind":"fetch","thing":12}]}
```

#### Purchase: TypeQL

`order.explain()` shows the statement and its input declarations. In column
order the input row carries the decrement (`1`), account ID (`A1`), item ID
(`I1`), stock threshold (`0`) and order ID (`O1`). See
[Debugging plans](debugging.md) for printing the exact text in each language.

With the conformance schema's unkeyed `item-id`, `explain()` reports
`lint_set_values` at stage 3 because the balance update can see more than
one price, while the Rust example's keyed `item-id` produces no such lint.

```typeql
given $stock: integer, $account_id: string, $item_id: string, $stock_2: integer, $order_id: string;
match $account isa account;
$item isa item;
$account has account-id $account_account_id;
$account has balance $account_balance;
$item has item-id $item_item_id;
$item has price $item_price;
$item has stock $item_stock;
$item has stock $item_stock_2;
$account_account_id == $account_id;
$item_item_id == $item_id;
$item_stock_2 > $stock_2;
$account_balance >= $item_price;
let $item_stock_3 = ($item_stock - $stock);
update $item has stock == $item_stock_3;
match $account has balance $account_balance_2;
$item has price $item_price_2;
let $account_balance_3 = ($account_balance_2 - $item_price_2);
update $account has balance == $account_balance_3;
insert $purchase isa purchase, links (buyer: $account, item: $item), has order-id == $order_id;
fetch {
  "_iid": iid($purchase),
  "_type": ( match $purchase isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ),
  "attributes": {  $purchase.*},
  "_role_0_players": [
    match
      $purchase links (buyer: $PlanFetchRole0);
      $PlanFetchRole0 isa! $PlanFetchRole0Type;
    fetch {
      "_iid": iid($PlanFetchRole0),
      "_type": label($PlanFetchRole0Type),
      "attributes": {  $PlanFetchRole0.*}
    };
  ],
  "_role_1_players": [
    match
      $purchase links (item: $PlanFetchRole1);
      $PlanFetchRole1 isa! $PlanFetchRole1Type;
    fetch {
      "_iid": iid($PlanFetchRole1),
      "_type": label($PlanFetchRole1Type),
      "attributes": {  $PlanFetchRole1.*}
    };
  ]
};
```

#### Purchase: result

A successful model selection returns generated `Purchase` models in Python,
TypeScript, and Rust, with their existing attribute wrappers. C returns an
owner with borrowed typed views. A failed stock/balance match returns an empty
model sequence. A staged result retains the Core proof and its origin; it does
not perform a second query while it is read.

#### Delete snapshot: code

=== "TypeScript"

    ```typescript
    const removed = Item.where(Item.itemId.eq("I1")).delete(); // Rows<Item, "write">
    const snapshots = await db.write(removed); // Item[], marked deleted
    ```

=== "Rust"

    ```rust
    let staged = tx.stage(Item::get("I1").delete())?; // Staged<Vec<Item>>
    tx.commit().await?;
    let snapshots = staged.result()?; // Vec<Item>, marked deleted
    ```

=== "C"

    ```c
    tb_step_t removed;
    CHECK(shop_item_delete(p, item, &removed));
    CHECK(type_bridge_database_write(db, p, &removed, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                     &rows, &diagnostics));
    /* shop_item_at reads the deleted snapshot. */
    ```

#### Delete snapshot: plan

```json
{"operation":{"kind":"write","returns":"rows"},"pipeline":[{"kind":"match"},{"kind":"fetch","thing":0},{"kind":"delete","items":[{"binding":0,"kind":"thing"}]}]}
```

This abbreviated view omits authority and binding tables. Core captures the
pre-delete model before executing the deletion.

#### Delete snapshot: TypeQL


```typeql
given $item_item_id_2: string;
match $item isa! item;
$item has item-id $item_item_id;
$item_item_id == $item_item_id_2;
fetch { "_iid": iid($item), "_type": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $item.*}};

given $item_item_id_2: string;
match $item isa! item;
$item has item-id $item_item_id;
$item_item_id == $item_item_id_2;
delete $item;
```

#### Delete snapshot: result

The result is a sequence of generated `Item` snapshots, including the identifier,
stock, and price as they stood before deletion. C exposes the same snapshot as a
borrowed `shop_item_plan_view_t`. The deletion marker blocks later mutation
through these snapshots. The owner remains readable after the recording and
transaction are released.

#### Bulk insert: code

For Python, pass a list of exact generated entities as shown in [batch writes](crud.md#batches).
The recording APIs below use the generated schema's `Values` type. Required fields are constructor
arguments; optional fields may be omitted.

=== "TypeScript"

    Pass an array of plain objects containing the entity's field values.

    ```typescript
    const batch = [{ itemId: "I2", price: 3n }, { itemId: "I3", price: 5n }];
    const items = await db.write(Item.insert(batch)); // Item[]
    ```

=== "Rust"

    ```rust
    let staged = tx.stage(Item::insert_many([Item::insert("I2").price(3)]))?;
    tx.commit().await?;
    let items: Vec<Item> = staged.result()?;
    ```

=== "C"

    ```c
    tb_writes_item_values_t items[] = {{.item_id = "I2", .has_item_id = true,
                                       .price = 3, .has_price = true}};
    tb_step_t inserted;
    CHECK(tb_writes_item_insert_many(p, items, 1, &inserted));
    CHECK(type_bridge_database_write(db, p, &inserted, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                     &rows, &diagnostics));
    ```

#### Bulk insert: plan

```json
{"given_rows":[[{"kind":"string","value":"I2"},{"kind":"long","value":3}]],"operation":{"kind":"write","returns":"rows"},"pipeline":[{"kind":"insert"},{"kind":"fetch","thing":0}]}
```

This abbreviated view omits authority, ownership, and binding tables. One insert
program consumes a typed given table. Core groups optional field presence,
splits within captured limits, and correlates documents with authored rows
before commit.

#### Bulk insert: TypeQL


```typeql
given $item_item_id: string, $item_price: integer;
insert $item isa item, has item-id == $item_item_id, has price == $item_price;
fetch { "_iid": iid($item), "_type": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $item.*}};
```

#### Bulk insert: result

The result is an ordered sequence of generated `Item` models, or borrowed C
views. An empty input is an empty model result and performs no provider I/O.

A Rust plan takes values directly. A function that builds it from its
arguments is the template (`fn purchase(order: &str) -> Rows<..>`).

In TypeScript, use a function that returns a plan as the template.

C can fire the same steps again or add steps to the plan after firing.
Returned rows outlive the plan. See [C plan lifetimes](c.md#read-rows).

### Reading a thing back

A relation read returns generated models with their role players.
The conformance programs read purchase `R1` after inserting it and its
two players in the same write.

#### 1. Code

The Rust statement filters only by order ID. The returned `Purchase`
already carries its buyer and item.

```rust
let order = Purchase::where_(Purchase::ORDER_ID.eq("R1"));
let rows: Vec<Purchase> = db.read(order).await?;
```

In C, the generated `tb_writes_purchase_rows` step selects the same model.
The example's `order_keyed` helper filters on the order ID. After commit,
the program reads the purchase and its players through the generated
[rows view](c.md#read-rows).

```c
--8<-- "examples/purchase/c/program.c:read_back"
```

#### 2. Plan

The programs stage one read. Its first plan selects the matching purchases.
The second fetches the selected models by IID with their attributes and
role players. The conformance schema allows either role to be empty, so
the fetch keeps a purchase even when a player is absent.

```json
{"kind":"fetch","thing":0,"roles":[
  {"declaring_relation":"purchase","label":"buyer"},
  {"declaring_relation":"purchase","label":"item"}
]}
```

#### 3. TypeQL

The first plan matches `R1` using a typed input. The second fetches
both lists as in the [purchase write](#purchase-typeql). The buyer
field in the fetch object is

```typeql
  "_role_0_players": [
    match
      $purchase links (buyer: $PlanFetchRole0);
      $PlanFetchRole0 isa! $PlanFetchRole0Type;
    fetch {
      "_iid": iid($PlanFetchRole0),
      "_type": label($PlanFetchRole0Type),
      "attributes": {  $PlanFetchRole0.*}
    };
  ]
```

The purchase stays in the result even if its buyer list is empty.
To select only purchases with a buyer, add `$purchase links (buyer: $account);`
in the first plan's match. Each matching buyer can produce a row.

#### 4. Result

All four SDKs report one row (`["rows", 1]`) and check the same values
from the purchase and its players after commit.

```json
{"type":"purchase","order_id":"R1","buyer":"A2","item":"I2"}
```

### Staged transactions over the proxy

In Python stage writes inside `with db.write() as tx`; exiting the block
commits them together. TypeScript `proxy.read` and `proxy.write` each run one
transaction, taking either a plan or a block.
Rust opens a proxy transaction with `read_transaction().await?` or `write_transaction().await?`, stages plans with
`stage`, then commits. The commit sends the whole stack as one
`typebridge.query-remote-request/v3` envelope to `POST /v3/staged`; the server
runs it on one TypeDB transaction and returns a signed reply that the SDK
verifies before resolving any answer. Answers and typed failures are the same
as direct execution, and `commit_outcome_unknown` stays an unknown outcome.

Each commit is one request under a fresh nonce, and the proxy keeps no
replies. A dropped or unverifiable reply, and a cancelled commit, leave the
outcome unknown (`commit_outcome_unknown`): the writes may have applied, and
the caller reads the database to find out, as after a lost direct commit.
Every other signed refusal keeps the server's code and applied nothing.
Typed reads compile to plans in the staged stack. Raw TypeQL is refused at
stage time over the proxy.

The SDK verifies staged replies only under the signer it already trusts: the
`/v3/capabilities` advertisement must name the same executor and reply key as
the connection's advertisement, or the transaction fails with
`query_remote_advertisement_mismatch`. It is fetched once per connection,
or pinned out of band (Rust `ProxyConnectionPolicy::staged_advertisement`,
TypeScript `stagedAdvertisement`).

The server admits a staged write only from a caller an interceptor vouches for
(`on_write_authority`), or from any caller when the operator sets
`[staged] allow_unauthenticated_staged_writes`; otherwise the commit fails with the
typed `staged_write_not_authorized` failure. The [staged remote envelope](../reference/query-plan.md#staged-remote-envelope)
defines the wire format.

## Query limits

A query is held to limits on its size and shape: encoded bytes, nesting depth,
bindings, Boolean terms, and so on. They default to fixed ceilings. A
connection can lower them for an untrusted workload or raise them for a query
the defaults refuse. An insert of one relation with 90 players, for example,
is over the default 256 `boolean_terms`:

```python
from type_bridge import Database
from type_bridge_core import QueryLimits

# Python sets query limits on the connection.
limited_db = Database(
    address="localhost:1729",
    database="app",
    query_limits=QueryLimits(boolean_terms=1024),
)
```

```ts
import { Database } from "@type-bridge/node";
import { QueryLimits } from "app-models";

// TypeScript sets query limits on the connection.
const limitedDb = Database.connect("localhost:1729", "app", {
  queryLimits: new QueryLimits({ boolean_terms: 1024n }),
});
```

```rust
use type_bridge::{DirectConnectionPolicy, QueryLimits};

// Rust sets query limits on the connection policy.
let policy = DirectConnectionPolicy::new("localhost:1729", "app", "admin", "password")
    .query_limits(QueryLimits::from_overrides([("boolean_terms", 1024)])?)?;
```

Proxy sessions take the same option, since a proxy connection is passed to
the same session. In TypeScript, pass `queryLimits` to `connectProxy` or the
generated `DirectConnectionPolicy`. C callers pass named query-limit overrides when opening
a database or proxy connection. See
[Connections and limits](c.md#connections-and-limits).

Limits are named identically in every language. The engine validates them, so
an unknown name or an unsupported value fails when the limits are built.

They bound every plan the connection fires, alone, in a transaction or in a
migration callback. `explain()` has no connection and uses the defaults.
`with_limits` (`withLimits`) sets something else, the
[answer limits](../development/typed-query-contract.md#answer-limits): how
much a plan may read.

Raising a limit locally is not enough for a remote query: the executor
advertises the limits it enforces and a request is held to the stricter of the
two. A refusal names the `limit`, the `maximum` it was held to, and a `source`
of `default`, `configured`, or `advertised`, so it is clear whether changing
the session's limits can help. The
[typed-query contract](../development/typed-query-contract.md#query-limits)
lists every limit with its default.

Manager reads, including `get_by_iid`, split relation role projections that
exceed the effective query budget. All fetch statements share one transaction,
and the engine combines their evidence before returning a complete model.
For one concrete relation type, a split read uses
`2 + ceil(roles / per-fetch capacity)` statements: selection, mapping, then
bounded fetches.
In-budget reads retain one fetch. An explicit statement ceiling still applies;
an unset ceiling accommodates the prepared fetch stack. Shapes that cannot fit
even a single role within the limits are still refused.

## Schema changes: fail, then catch

Neither a direct connection nor a proxy verifies the live TypeDB schema per
query. Both trust their schema authority: the generated package's, or the
proxy server's authority file. Plans are validated against that authority
before they leave the client, so a query that matches it runs without any
schema read, export or comparison. A proxy validates each plan against its
own authority and checks, in memory, the connected TypeDB's semantic profile;
it does not compare authority fingerprints, so a package with the same
schema but another managed scope or profile runs.

If the schema is changed out of band, a query fails at TypeDB or returns
different types or values. After a schema migration, deploy the regenerated
package, and restart or redeploy any proxy server so that it serves the
matching authority.

The lowering also trusts the authority for two shortcuts that do not fail
when it is wrong. An exact ownership omits `$v isa! A` when the authority
declares no subtype of `A`, so an attribute subtype added out of band is
also matched. A window ordered by a declared `@key` or card-1 `@unique`
field of the selected binding omits the IID tie-break, so if the data holds
duplicate values for that field (constraint not enforced or added out of
band), rows that tie on it can come back in any order or page. Keep the
schema and the authority in step through migrations.

Do not add a pre-flight check: run the query and catch the failure. These
codes mean the schema and the authority disagree:

| Code | Raised when | Do |
| --- | --- | --- |
| `stale_schema` | TypeDB refused a statement naming a type, role, attribute or function its schema lacks, or a value of a type an attribute no longer declares (TypeDB codes `INF2`, `INF3`, `QUA7`, `QUA8`, `REP4`, `DVL15`, kept in the failure details) | Refresh the package or authority, then retry |
| `query_plan_unknown_type`, `query_plan_undeclared_owns`, `query_plan_undeclared_plays`, `query_plan_undeclared_relates`, `query_plan_unknown_function`, `query_plan_abstract_insert`, `query_plan_abstract_exact_read` | A proxy's authority lacks or declares differently a type, ownership, role, function or abstractness the plan uses (a newer package against a proxy not yet restarted) | Restart the proxy with the migrated authority, or use its authority |
| `provider_hydration_failed`, `runtime_projection_mismatch` | TypeDB answered, but the answer does not fit the package's models (for example a changed value type) | Refresh the package or authority |
| `provider_operation_failed` | TypeDB refused the statement for another reason, or the provider was unreachable | Inspect the failure details before retrying |

A proxy refuses such a plan while validating it against its own
authority, before any transaction opens; everything the proxy's authority
admits runs, and a schema that moved under the proxy fails at TypeDB as
`stale_schema`. TypeDB's `INF11` (no compatible types) stays
`provider_operation_failed`: it also fires for plans that are valid under an
unchanged schema, so it does not prove the schema moved.

`query_remote_semantic_profile_mismatch` means the proxy's TypeDB server
version moved to another semantic profile; `query_remote_advertisement_mismatch`
means the proxy restarted and the advertisement must be fetched again, not
the schema.

In Python, catch `TypeBridgeError` and inspect `error.code` before choosing a recovery action.

### Authority on demand

A proxy serves its authority to clients that ask: `GET /v3/authority/fingerprint`
answers the 64-hex authority fingerprint embedded in the canonical
schema-authority bytes (the `typebridge.fingerprint/v1` digest of the
authority content), and `GET /v3/authority` the bytes themselves. A proxy
that does not publish (`[staged].publish_authority = false`) answers
`query_remote_authority_unpublished`, which every accessor raises. Ask "is my copy current?" by
comparing fingerprints, and build a verified plan authority from downloaded
bytes without a generated package. The entry verifies the bytes against the
fingerprint and refuses others with `schema_authority_fingerprint_mismatch`
(a malformed fingerprint is `schema_authority_fingerprint_invalid`). No
query path calls these: queries never fetch or compare the authority.
Bytes and a fingerprint fetched from the same proxy prove integrity only,
not authenticity: pin the fingerprint out of band, or fetch over
authenticated TLS.

| SDK | Proxy fingerprint | Download | Plan authority from bytes | Package fingerprint |
| --- | --- | --- | --- | --- |
| TypeScript | `await proxy.authorityFingerprint()` | `await proxy.schemaAuthority()` | `PlanAuthority.fromSchemaAuthority(bytes, fingerprint)` | `authority.authorityFingerprint` |
| Rust | `proxy.authority_fingerprint().await?` | `proxy.schema_authority().await?` | `SchemaAuthority::from_bytes(&bytes, &fingerprint)?` | `package.authority_fingerprint()?` |
| C | `type_bridge_proxy_connection_authority_fingerprint` | `type_bridge_proxy_connection_schema_authority` | `type_bridge_schema_authority_open` (C decodes no plan bytes) | `type_bridge_schema_package_authority_fingerprint` |

TypeScript uses the downloaded authority to compare fingerprints. Rust step
plans use the authority of their generated package. Fingerprint checks are
opt-in for clients. The proxy does not
compare fingerprints.

A plan built under the downloaded authority has the same canonical bytes,
managed semantics and answers as the same plan built under the generated
package that embeds those bytes.

## Safety contract

- Schema and projection fingerprints are verified at package installation.
- Only exact registered generated classes and tokens are accepted.
- Queries are immutable and package-scoped.
- Result evidence is revalidated before hydration.
- Remote limits and capability advertisements fail closed.
- No query reads the live schema or compares authority fingerprints; a
  changed schema fails at TypeDB or at the proxy's plan validation.

The normative cross-language behavior is maintained in the
[unified typed-query contract](../development/typed-query-contract.md).


Rust stages plans in typed transactions (`db.read_transaction()`,
`db.write_transaction()`): `stage(plan)` returns `Staged<T>`, and after
`tx.commit().await?`, `staged.result()?` is the plan's answer, the same type
`db.read(plan)` gives. Reads see earlier staged writes and publish only after
a successful commit, directly and over the proxy. See
[Rust Client](rust.md#transactions).

For Python use `with db.read() as tx` and `tx.stage(binding.count())`; read
the pending result after exit.

TypeScript stages reads in a block: `db.read` (or `proxy.read`) runs every
staged plan in one read transaction and resolves to their results, with
their exact generated model and scalar types.

```typescript
const [firstTen, headCount] = await db.read((tx) => [
  tx.stage(Person.all().limit(10)),
  tx.stage(Person.all().count()),
]); // [Person[], bigint]
```
