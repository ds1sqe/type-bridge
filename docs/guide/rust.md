# Rust Client

TypeBridge 3.0 generates a Rust crate for your schema. Build plans as typed
steps and execute them in transactions. A plan returns the same Rust type
directly and over the proxy.
Rust 1.88 or newer is required.

TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect.

## Distribution

Install the 3.0 preview CLI with
`cargo install type-bridge-cli --version 3.0.0-rc0 --locked` and
[generate the schema crate](#generate-the-schema-crate) with it. The generated
crate requires exactly the same version of the public `type-bridge` package.

```toml
[dependencies]
models = { package = "type-bridge-generated-schema", path = "generated/rust" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
type-bridge = "=3.0.0-rc0"
```

To use a checkout next to the application instead, add this override to your
application's workspace root:

```toml
[patch.crates-io]
type-bridge = { path = "../type-bridge/type-bridge-core/crates/rust" }
```

Commit `Cargo.lock` after resolving the SDK and generated schema crate.

## Generate the schema crate

Declare the Rust output in the [Split-YAML workspace](split-yaml-v1.md):

```yaml
bindings:
  rust:
    output: generated/rust
```

Then validate and generate all configured projections:

```bash
type-bridge --manifest typebridge.yaml schema check
type-bridge --manifest typebridge.yaml schema generate
```

The Rust output is an ordinary application-owned crate. It contains the model
types and their step functions (`get`, `all`, `where_`, `insert`, `put`,
`exact`, and bulk writes on all-scalar entities), type/field/role tokens,
schema fingerprints, canonical compiled authority, and the owner-branded
`SCHEMA` package used at connection time.
Its plans need no external JSON authority.
Regenerate the crate whenever the canonical Split-YAML schema changes; do not
hand-edit generated code.

## Apply the schema

Generation is offline and never changes TypeDB. Commit a migration and apply
it through an environment whose workspace policy explicitly permits
migration:

```bash
type-bridge --manifest typebridge.yaml migration make --name initial
type-bridge --manifest typebridge.yaml migration plan
type-bridge --manifest typebridge.yaml migration apply --environment development
```

Credentials remain environment references in `typebridge.yaml`; provide their
values through the named environment rather than committing them.

## Connect and bind the generated authority

```rust
use models::{AppSchema, SCHEMA};
use type_bridge::{ConnectionOptions, Database};

async fn connect() -> type_bridge::Result<Database<AppSchema>> {
    let mut options = ConnectionOptions::new("localhost:1729", "example-development")
        .http_port(8000);
    let username = std::env::var("TYPEDB_USERNAME").ok();
    let password = std::env::var("TYPEDB_PASSWORD").ok();
    if username.is_some() || password.is_some() {
        options = options.credentials(username.unwrap_or_default(), password.unwrap_or_default());
    }

    Database::connect(options).await?.with_schema(SCHEMA)
}
```

Omit both credential variables to use the default pair. A partial pair or an
empty value is refused before connecting.

`with_schema` verifies and installs the generated runtime projection before it
changes `Database<Unbound>` into `Database<AppSchema>`. Models from another
generated package cannot be used with that handle. Enable verified TypeDB TLS
with `.tls(true)` and provision custom roots through the process's native
trust store.

## Plans

A plan is a typed value built from the generated models: what to match,
what to write, and what to answer. Building one performs no I/O; `db.read`
and `db.write` fire it, each in its own transaction. The examples use a shop
schema: `item` (key `item-id`, `stock`, `price`), `account` (key
`account-id`, `balance`), a `purchase` relation of a `buyer` and an
`item` that owns `order-id`, and a `person` (key `name`) with a
multi-valued `aliases`.

```rust
use models::*; // models, tokens and the step functions

// By key: Vec<Item> with none or one entry; `.first()` narrows to Option<Item>.
let item = db.read(Item::get("I1").first()).await?;

// A stored model supplies the typed IID for a lookup.
if let Some(stored) = item {
    let same = db.read(Item::all().where_iid(stored.iid()).one()).await?;
    assert_eq!(same, stored);
}

// Matches: Vec<Item>. Conditions combine with `and`, `or` and `!`.
let cheap = db
    .read(
        Item::where_(Item::PRICE.lt(10).and(Item::STOCK.gt(0)))
            .sort(Item::PRICE.desc())
            .offset(20)
            .limit(10),
    )
    .await?;

// Counts and existence: u64 and bool.
let items = db.read(Item::all().count()).await?;
let any = db.read(Item::all().exists()).await?;
```

Field tokens compare with `eq` and `ne`; ordered fields also with `lt`,
`le`, `gt` and `ge`; text fields with `contains`, `starts_with`,
`ends_with` and `like`. A comparison takes a literal or another binding's
single-valued field (`Account::BALANCE.ge(item.price())`), and numbers take `+`,
`-`, `*`, `/` and `%`.
`is_present()` tests that the thing owns a value of the field, and
`!Item::PRICE.is_present()` that it owns none.
`sort` takes a token (ascending), `token.desc()`, or a tuple of them.
`get` takes a literal key: a key read from another binding is a join,
which may match several, and is spelled `Item::where_(Item::ITEM_ID.eq(..))`.
`first()` answers `Option<M>`; `one()` answers `M` and refuses no row or
several with `query_model_exactly_one`.

`all()`, `where_(condition)` and `get(key)` include subtypes. For example,
`Party::all()` returns rows of `PartyFamily`, with one variant per concrete
type. A concrete parent also has `exact()`, which returns its own
model and accepts `where_(condition)`. Updates and deletes follow the
binding's selection. For an eligible key, `get_exact(key)` restricts
the lookup to the concrete type. Test a binding with `p.is::<Employee>()`
or `p.is_exact::<Employee>()`.

A parent `put` answers the same family as `get`. Use `put_exact` to
match only the parent and return its own model. Both insert the named
model on a miss. The corresponding list methods are `put_many` and
`put_exact_many`, and whole entities use `put_from` and `put_exact_from`.

With a `type_bridge::Iid`,
`Item::all().where_iid(&iid)` keeps only the matching item. A subtype IID also
matches a parent binding created with `all()`.

A keyed lookup needs a key declared on the model or inherited from its
parent. For a zoned datetime key, use `Model::where_(Model::KEY.eq(value))`.

Writes answer what they wrote:

```rust
// An insert answers Vec<Item>, one per row; `.one()` narrows to the model.
let item: Item = db.write(Item::insert("I2").price(30).stock(5).one()).await?;
// A put answers every matching model, creating one when none matches.
let accounts: Vec<Account> = db.write(Account::put("A2")).await?;
// A multi-valued field takes its values as a list.
let person: Person = db.write(Person::insert("ada").aliases(["Ada", "Countess"]).one()).await?;

// set and delete answer the models they changed; `.count()` the number.
let item = Item::get("I1");
let in_stock = item.clone().where_(Item::STOCK.gt(0));
let sold: Vec<Item> = db.write(in_stock.set(Item::STOCK, in_stock.stock() - 1)).await?;
// None clears an optional field. In a chain, clears run after assignments.
let updated: Vec<Item> = db.write(item.set(Item::STOCK, 3).set(Item::PRICE, None)).await?;
let gone: u64 = db.write(Item::where_(Item::STOCK.eq(0)).delete().count()).await?;
// link and unlink change a relation's players, one role edge each.
let (old, new) = (Account::get("A1"), Account::get("A2"));
let order = Purchase::where_(Purchase::ORDER_ID.eq("O1"));
let moved: Vec<Purchase> = db
    .write(plan((new.clone(), order.unlink(Purchase::BUYER, &old), order.link(Purchase::BUYER, &new))))
    .await?;
```

A model also travels as JSON: the object TypeDB's `fetch { $x.* }` prints,
keyed by the schema's labels (`item-id`, not `item_id`), with each value
spelled as `fetch` spells it. `type_bridge::Create<M>` is a create value of
`M` loaded from that text with `serde_json` (or `Create::from_json`); an
entity or relation model prints it with `serde_json`. Both impls are for `serde_json`
only: serde cannot tell an impl which format called it, so another format
fails to load and prints `serde_json`'s private raw-value wrapper. Loading
checks every rule the schema declares and refuses a broken document with
the core's code (for example `regex_constraint_violation`) before anything
is sent; through serde the code begins the error's message. `put_from` and `insert_from` write a
loaded value, or a read model, with every field it holds:

```rust
// A supplier's feed for Coke.
let feed = r#"{"item-id":"Coke","price":3,"stock":19}"#;
let coke: type_bridge::Create<Item> = serde_json::from_str(feed)?;
let stored: Item = db.write(Item::put_from(coke).one()).await?;
// Printed, the stored item is the feed again.
assert_eq!(serde_json::to_string(&stored)?, feed);
// A read model is written again without naming its fields.
let same: Vec<Item> = db.write(Item::put_from(&stored)).await?;
```

For a relation, `.item(&pen)` matches the current holder of the SKU
on the `Item` model, just like `.item(&Item::get("pen"))` for that SKU.
The setter also accepts a keyed `ItemRef`. An IID alone on a reference
is refused. An absent item leaves the row unwritten. Use a binding to
match an IID or add conditions. `Create::<OrderLine>::from_json` reads a key such
as `{"sku":"pen"}` under `"item"`, and `serde_json::to_string(&line)`
prints the [same key form](models.md#player-keys-in-a-relation-write).
Pass the resulting create value or `&line` to `OrderLine::insert_from`
or `OrderLine::put_from`.

Selections answer tuples, one per row:

```rust
let buyer = Account::get("A1");
let lines = Purchase::where_(Purchase::BUYER.eq(&buyer));

// optional(..) is None where the binding does not match;
// collect(..) holds the matching models, empty where none does.
let rows: Vec<(Account, Option<Purchase>)> = db.read(select((&buyer, optional(&lines)))).await?;
let orders: Vec<(Account, Vec<Purchase>)> = db.read(select((&buyer, collect(&lines)))).await?;

let item = Item::all();
let prices: Vec<(String, Option<i64>)> = db.read(select((item.item_id(), item.price()))).await?;
let rows: Vec<(Account, Option<Purchase>, Option<String>)> =
    db.read(select((&buyer, optional(&lines), lines.order_id()))).await?;

// Bindings that share no condition join only through cross(..).
let pairs: Vec<(Account, Item)> = db.read(cross((&Account::all(), &Item::all())).limit(10)).await?;

// Reductions: one tuple, or one per group.
let (item_count, revenue): (u64, i64) = db.read(Item::all().reduce((count(), sum(Item::PRICE)))).await?;
let per_price: Vec<(i64, (u64,))> = db
    .read(Item::all().group_by(Item::PRICE).reduce((count(),)))
    .await?;
// A tuple of fields groups by each combination, keyed by a tuple.
let per_pair: Vec<((i64, i64), (u64,))> = db
    .read(Item::all().group_by((Item::PRICE, Item::STOCK)).reduce((count(),)))
    .await?;
```

`max`, `min`, `mean`, `median` and `std` answer `Option`, which is `None`
over no rows. `sum` returns `i64`, `f64` or `Decimal` for integer, double or
decimal fields, respectively. `mean` and `median` return `Option<Decimal>`
for decimal fields and `Option<f64>` for integer and double fields.

A binding in a selection must share a condition with another
selected binding, or the core refuses the plan; `cross` says that the rows
multiply on purpose.

`select(..)` and `group_by(..).reduce(..)` end a plan: no step follows
them. A selection narrows with `first`, `one`, `limit` and `offset`.
Select a required binding or insert alongside `optional(..)` and `collect(..)`
to supply their rows.

A single scalar column, such as `select((item.price(),))`, returns one-element
tuples. A required field has cell type `T`. An optional field or the result
of `+`, `-` or `*` has cell type `Option<T>`. As in TypeDB, the result of `/`
is an optional double, and of `%` an optional integer for two integers and an
optional double otherwise. Selecting any `optional(..)` model makes
every scalar cell `Option<T>`. Multi-valued fields are available on the
hydrated model. A scalar selected after a write is read as its handle was
bound: a field first read by the selection reads the written value.

Generated schema functions take a binding by reference for a thing parameter
and a literal or expression for a scalar parameter. A binding of a subtype
also works. Every scalar function with result type `T` produces an
`Expr<Option<T>, AppSchema>`. A `return first` function can yield no value
for a row. A `return count` function represents a zero count as `Some(0)`.
Comparisons and nested calls use the underlying scalar type `T`.

```rust
let person = Person::all();
let score = qualifying_score(&person, 1);
let matches = person.clone().where_(score.clone().gt(10));
let rows: Vec<(Person, Option<i64>)> = db.read(select((&matches, score))).await?;
```

Only a single required built-in scalar result has a step callable.
Functions with an attribute-typed parameter or a thing, tuple or stream result have no step callable.
Compare a call in the root conjunction. A function result can be the
value of `set`.

An insert column is selected inside a `plan((..))` that inserts it first,
and using the selection as a standalone plan is a compile error. A joined
plan that omits the insert named by the column reports `query_plan_step_not_created`.
A write can select the model it inserts alongside a matched model it uses.
For example, `plan((&order, select((&order, &buyer))))` answers
`Vec<(Purchase, Account)>` when `order` inserts a purchase with `buyer`
as a player. Both models are read back in the same transaction.

## Joined plans

A binding sorts by a field token from its own model. To order rows by
a related model's field, take the rows of a plan. In the shop example,
`plan((shelf.clone(),)).sort(item.price()).limit(2)` selects the two
cheapest listings after matching `Listing::PRODUCT.eq(&item)`.
Use `plan((cheapest, shelf.delete()))` to remove just those listings.

State the same link from the player's side with `of`. For example, with
`let listing = Listing::all()`, the expression
`Item::all().where_(!Listing::PRODUCT.of(&listing))` matches products
that no store lists.

`plan((..))` joins up to eight steps into one statement that runs in one
TypeDB transaction: its steps run in order and the last one's rows are the
answer. A plan whose steps all read is a read plan, fired with `db.read`;
one write step makes the whole plan a write. A binding and its conditions
are matched where a step first mentions them, so a condition first
mentioned after a write does not gate that write ([Rows](../reference/query-plan.md#stages-run-in-order)). With
every check in a step before the first write, the plan writes all or
nothing. Which writes make it race-safe is in
[Concurrency and conditional writes](concurrency.md).

In this [purchase statement](../reference/query-plan.md#how-often-a-write-runs),
the plan names `buyer` first, so its match checks the stock and the
balance before either update.

<!-- rust-plan-example:begin -->
```rust
use models::*;
use type_bridge::Database;
use type_bridge::step::{Rows, Write};

fn purchase(order: &str) -> Rows<Purchase, Write, AppSchema> {
    let item = Item::get("I1").where_(Item::STOCK.gt(0));
    let buyer = Account::get("A1").where_(Account::BALANCE.ge(item.price()));
    plan((
        buyer.clone(),
        item.set(Item::STOCK, item.stock() - 1),
        buyer.set(Account::BALANCE, buyer.balance() - item.price()),
        Purchase::insert().order_id(order).buyer(&buyer).item(&item),
    ))
}

async fn buy(db: &Database<AppSchema>) -> type_bridge::Result<bool> {
    // No purchase: out of stock or short of funds; nothing was written.
    let bought = db.write(purchase("O1")).await?;
    Ok(!bought.is_empty())
}
```
<!-- rust-plan-example:end -->

`plan.explain()` returns the program the plan lowers to, without a
connection: the statements, their kinds and their parameters, the same
program a fired plan sends. Use `.text()` to print the provider statements in
dispatch order.

```rust
println!("{}", purchase("O1").explain()?.text());
```

A plan's invalid literal (a string over the limit, a token of another package)
is reported by `explain` or when the plan is fired, before any I/O.

## Plan types

Each plan's Rust type is its answer, and mistakes are compile errors:

| Plan | Answer |
|---|---|
| `Item::get(key)`, `Item::all()`, `where_(..)`, `.limit(n)` | `Vec<Item>` |
| `.first()` | `Option<Item>` |
| `.one()` | `Item` |
| `.count()`, `.exists()` | `u64`, `bool` |
| `insert`, `put`, `set`, `delete`, `link`, `unlink` | `Vec<Item>` |
| `select((..))`, `cross((..))` | `Vec<(A, B, ..)>` |
| `reduce((..))`, `group_by(F).reduce((..))`, `group_by((F, G)).reduce((..))` | `(..)`, `Vec<(key, (..))>`, `Vec<((f, g), (..))>` |
| `plan((.., last))` | the last step's answer |

A selection also takes `.first()`, `.one()` and `.count()`, and in a read
`.exists()`. Its count is the number of rows the selection answers.

`db.read` takes only plans that write nothing ("a write plan cannot be
fired by `read`"). A setter takes only a value of its field's type, and a
role accepts only models that can play it. Linking and unlinking take bindings. Nothing of one generated
package mixes with another's: a value read from another package's binding
is refused in a condition, a `set` or an insert, as are its fields in a
reduction, its steps in a plan and its plans on a database.

Call every required setter on a named `insert` or `put` before using it as
a step, column or plan. Omitting a required setter is a compile error.
A required list given no values is refused with `missing_required_field`
at that field before any I/O.

For concrete entities with only scalar fields (including inherited fields),
pass literal rows to a standalone write. `insert_many` returns models in input
order. `put_many` runs every row as TypeDB does and returns the models TypeDB
answers for them. An
empty input returns an empty vector. `.count()` returns the number of rows
written instead (each statement ends in `reduce $n = count;` and the counts
add up).

A relation's rows take player bindings or keyed models, as a single
insert does. Consecutive rows whose statements differ only in their literals
are one statement, as TypeQL runs `given` rows, and the statements run in
the rows' order: a row whose player matches nothing writes nothing, and
what TypeDB does with equal rows is TypeDB's
([How often a write runs](../reference/query-plan.md#how-often-a-write-runs)). They return the relations each statement
wrote, in TypeDB's order.

```rust
let items = db.write(Item::insert_many([Item::insert("I1"), Item::insert("I2")])).await?;
let items = db.write(Item::put_many([Item::put("I1"), Item::put("I1")])).await?;
let written: u64 = db.write(Item::insert_many([Item::insert("I3")]).count()).await?;
// Two lines when A1 and I1 exist and "nobody" does not.
let line = |buyer: &str, item: &str| {
    OrderLine::insert().quantity(1).buyer(&Account::get(buyer)).item(&Item::get(item))
};
let lines: u64 = db
    .write(OrderLine::insert_many([line("A1", "I1"), line("nobody", "I1"), line("A1", "I2")]).count())
    .await?;
```

Fire a bulk plan with `db.write` or stage it in a write transaction.
In a migration callback, `tx.read(plan).await?` and `tx.write(plan).await?`
run step plans in the migration's transaction. Bulk writes there return
`plan_batch_requires_staging`.

## Transactions

Several plans that must see one snapshot, or commit together, are staged
in one transaction. Nothing is sent until `commit`, which runs them in
order as one TypeDB transaction; each staged plan's answer is read after
it:

```rust
let mut read = db.read_transaction().await?;
let page = read.stage(Item::all().sort(Item::ITEM_ID).offset(20).limit(10))?;
let total = read.stage(Item::all().count())?;
read.commit().await?;
let (page, total) = (page.result()?, total.result()?);

let mut write = db.write_transaction().await?;
let bought = write.stage(purchase("O1"))?;
let restocked = write.stage(Item::get("I2").set(Item::STOCK, 9))?;
write.commit().await?;
```

A read transaction stages only plans that write nothing. `rollback`
discards the staged plans and keeps the transaction usable; `close` ends
it; dropping it never commits. A failed commit stores nothing, and its
error names the failing plan's index in `path()`; see
[Classified errors](#classified-errors). On a proxy connection the commit
is one signed request; a lost reply is `commit_outcome_unknown`, and the
caller reads the database to learn whether the plans applied.

## Direct or proxy

Plans fired on a `Connection` use the configured TypeDB or TypeBridge
server target: `connection.read(Item::all().count()).await?` works with
either policy, and `ProxyDatabase` fires the same plans directly. Only the
policy passed to `SCHEMA.connect` differs:

```rust
use models::{AppSchema, Item, RowStage, SCHEMA};
use type_bridge::{
    Connection, ConnectionPolicy, DirectConnectionPolicy, ProxyConnectionPolicy,
    ProxyEndpoint, QueryExecutionResourceLimits, TlsPolicy,
};

fn policy(proxy: bool) -> ConnectionPolicy {
    if proxy {
        ProxyConnectionPolicy::new(
            ProxyEndpoint::new("https://typebridge.example.com")
                .tls(TlsPolicy::native_roots())
                .header("Authorization", "Bearer <token>"),
        )
        .into()
    } else {
        DirectConnectionPolicy::new("localhost:1729", "example", "admin", "password").into()
    }
}

let connection: Connection<AppSchema> = SCHEMA.connect(policy(use_proxy)).await?;
// A handle over the same connection with tighter limits.
let small = connection.with_limits(QueryExecutionResourceLimits {
    items: 100,
    ..QueryExecutionResourceLimits::default()
});
let items: Vec<Item> = small.read(Item::all().limit(50)).await?;
```

Both policies take `answer_limits(..)`, the ceiling every plan and
transaction of the connection runs under, and `connection_limits(..)`, the
deadline for connecting. With nothing configured, they run under the
transport's defaults: the executor defaults direct, the wire limits (65,536
items, 32 MiB) through a proxy.

`with_limits(limits)` on a `Database`, `ProxyDatabase` or `Connection`
derives a handle whose plans and transactions run under `limits`. Limits
only tighten: each dimension looser than the handle's own is clamped to
it, so a derived handle never widens its parent. An answer over a limit is
refused before it is materialized (`processed_item_limit` for items).

`with_cancellation(token)` derives a handle whose plans and transactions
stop when `token`, an `AnswerCancellation`, is cancelled, or when a token
of the handle it was derived from is. A read cancelled before it is sent
sends nothing; one cancelled while TypeDB or the proxy is answering stops
waiting. Both answer `provider_cancelled`. A write cancelled after it was
sent may have been stored, as with any lost reply.

```rust
let token = type_bridge::AnswerCancellation::default();
let cancellable = db.with_cancellation(token.clone());
// From another task: token.cancel();
let count: u64 = cancellable.read(Item::all().count()).await?;
```

Direct connections also accept the full `QueryLimits` through
`DirectConnectionPolicy::query_limits`. Transactions inherit that policy.
Each dimension is independent: a 300-value full-match put needs both the
binding and Boolean-term ceilings raised to keep one statement. Leaving a
needed dimension at its default uses bounded pieces in the same transaction.

```rust
let mut limits = type_bridge::QueryLimits::PLAN;
limits.structural.bindings = 1024;
limits.structural.boolean_terms = 512;
let policy = type_bridge::DirectConnectionPolicy::new(
    "localhost:1729", "app", "admin", "password",
).query_limits(limits)?;
```

The binding default is 256 and the supported ceiling is 65,536. Raising
bindings preserves the other dimensions' defaults. Custom direct backends
can capture the same policy with `Database::with_query_limits`.

`ProxyConnectionPolicy::query_limits` accepts the same full policy. Each
dimension is tightened by the staged server advertisement; requesting a higher
ceiling retains the server's value. Unconfigured proxy transactions keep the
default policy path.

These limits bound every plan the connection fires. `explain()` has no
connection and uses the defaults.

A proxy connection fetches the server's `/v3/capabilities`
advertisement when it connects, or uses the exact bytes pinned with
`.advertisement(bytes)`. Fetch it only over TLS you trust, or pin it: the
advertisement carries the key every reply is verified with. Each terminal
then performs exactly one `POST /v3/staged` per fired plan or committed
transaction. The SDK binds the scope and
semantic profile embedded in `SCHEMA`, the nonce, request fingerprint,
deadline, limits, and reply identity before it materializes the same model
types as a direct connection.

A host that routes or authenticates requests itself implements
`ProxyExchange` and passes it to `ProxyConnectionPolicy::with_exchange`.
`capabilities()` returns the `GET /v3/capabilities` bytes and `exchange()`
performs one `POST /v3/staged`. Reads, writes and transactions use them,
with the connection's advertisement cache; a transaction sends all its
staged plans in one exchange at commit.

## Classified errors

Every fallible call returns `type_bridge::Error`. Handle it through the stable
category and code; the message is diagnostic text, not a machine-readable
contract. Each code has one category, from the same code table every SDK
reports:

```rust
use type_bridge::{CommitFailure, Error, ErrorCategory, ErrorCode};

fn inspect(error: &Error) {
    if error.code() == ErrorCode::QUERY_PLAN_DURATION_RANGE {
        eprintln!("compare a derived number or use equality");
    }
    match error.category() {
        ErrorCategory::InvalidPlan | ErrorCategory::InvalidInput => {
            eprintln!("refused {} at {:?}", error.code(), error.path());
        }
        ErrorCategory::UnsupportedCapability | ErrorCategory::ResourceLimit => {
            eprintln!("executor rejected {}: {}", error.code(), error.message());
        }
        _ => eprintln!("{error}"),
    }
    match error.commit_failure() {
        Some(CommitFailure::Conflict) => eprintln!("run the whole transaction again"),
        Some(CommitFailure::OutcomeUnknown) => eprintln!("reconcile before repeating it"),
        _ => {}
    }
}
```

Direct and remote query paths report the same code, typed `path()` and
deterministic `details()`. `Display` prints `code: message`. A value read from
the database that breaks an input rule is `stored_value_constraint_violation`
(`integrity`) with the rule's code in the `rule` detail. Implementations of
`ProxyExchange` wrap application-owned transport failures with
`Error::remote("stable_snake_case_code", message, source)`; a code the table
does not know is reported as `remote_code_unknown`, with the given code in the
`remote_code` detail. A transport that lost the reply after the request may
have reached the server returns `commit_outcome_unknown`: the error's
`commit_failure()` is `OutcomeUnknown` and `retry_safe()` is false. A
refused commit is `commit_definitely_aborted` (`Rejected`).

Provider rejections expose `error.failure()` with the shared
`type_bridge::failure::Failure` vocabulary. A failed commit names its outcome
in `error.commit_failure()`: `Rejected`, `Conflict` or `OutcomeUnknown`.
`error.retry_safe()` is false only for an unknown outcome: rerun the entire
transaction on a fresh snapshot after a rejection, and reconcile before retry
after an unknown outcome. Staged errors keep the failing plan's index in
`path()` and the schema identities supplied by plan metadata.

## Raw TypeQL

Never compare an attribute variable with itself in raw TypeQL, such as
`$x == $x`. TypeBridge rejects attribute self-comparisons in typed plans.
Raw text bypasses this check. Bind two independent attribute witnesses or
remove the redundant comparison.
The upstream report is
[typedb/typedb#7725](https://github.com/typedb/typedb/issues/7725).

Raw TypeQL also bypasses the plans' duration range check.
Use equality or compare a derived numeric value.


Raw, unchecked TypeQL: the escape hatch. The TypeQL text is sent
to TypeDB as written, and TypeDB's output comes back as it
answered, in this SDK's native data types. TypeBridge adds no
validation, rewriting, hydration, hooks, limits or extra
queries. It runs in read, write and schema transactions and
accepts any TypeQL, schema-breaking changes included. The caller
owns its correctness; TypeBridge makes no promise about its
effects. On a proxy connection it posts to the server's opt-in
`/v3/raw` endpoint, which is off by default.

`Database`, `ProxyDatabase` and `Connection` expose `execute_query(text, kind)`.
The answer is the complete TypeDB HTTP query-answer object as `serde_json::Value`.
Use `raw_transaction(kind)` for explicit completion:

```rust
use type_bridge::raw::TransactionKind;

let mut tx = db.raw_transaction(TransactionKind::Write).await?;
tx.execute_query("insert $x isa person, has name \"Ada\";").await?;
tx.rollback().await?;
```

Direct raw contexts share one real transaction across calls. After a query
error, a provider transaction that remains open can continue and commit normally.
When the provider closes it, further queries return
`raw_transaction_failed` and commit returns it with a definite abort outcome
(`commit_failure()` is `Rejected`); earlier writes cannot commit.

On a proxy
connection a raw transaction holds one query, because `/v3/raw` runs each
request as its own transaction. A second query returns
`raw_transaction_single_query` before I/O. After a proxy write or schema call,
`commit()` succeeds without another request; `rollback()` returns
`raw_transaction_already_committed`. A disabled endpoint returns `raw_disabled`.
A failed raw query keeps TypeDB's text as `message()`, verbatim, with
`status` and TypeDB's code as `provider_code` in `details()`. A failed raw
commit names its outcome in `commit_failure()`; raw errors carry no typed
failure, so a raw commit that loses a race (`STC2`) is `Rejected`, not
`Conflict`, with code `commit_definitely_aborted` and `provider_code`
`STC2`. An uncertain commit has code `commit_outcome_unknown` and requires
checking database state; a later query or rollback returns
`raw_transaction_closed` with `retry_safe()` false and detail
`commit_outcome` `unknown`, but no `commit_failure()`.

## Value ranges

| Schema value | Exact SDK representation and range |
| --- | --- |
| `integer` | Signed 64-bit, −2⁶³ through 2⁶³−1 |
| `double` | Finite IEEE-754 binary64, including signed zero |
| `decimal` | Canonical decimal, −9223372036854775808 through 9223372036854775807.9999999999999999999, at most 19 fractional digits |
| `boolean`, `string` | Boolean and Unicode scalar text (default maximum 1 MiB of UTF-8) |
| `date` | Gregorian components, years −262143 through 262142 |
| `datetime` | Date/time components with nanosecond precision, no leap seconds |
| `datetime-tz` | Local components, effective offset, and optional IANA zone; nanosecond precision |
| `duration` | Canonical month/day/second/nanosecond components; writes require nonnegative values, `u32` months/days and `u64` total time nanoseconds |
| `vector(N, "float32")` | `Vec<f32>` of exactly N finite elements; compares by equality only |

Temporal values stay canonical through hydration, codecs, and writes. Scalar
results retain their exact components without conversion through a narrower
native date type.

### Vectors

A vector attribute (TypeDB 3.16, see [Attributes](attributes.md)) is a
`Vec<f32>` field written, replaced and cleared like any other. The value reads
back with the same float32 bits, as a model field, a value column or a group
key. TypeDB orders no vectors, so a vector field
has `eq` and `ne` but no `lt`, `gt`, `max` or `min`. A vector outside the
[element and length limits](attributes.md#vectors-typedb-316) gives
`invalid_canonical_scalar`. A valid vector of another length gives
`wrong_scalar_domain`. Both errors name the field (or, built alone, the
attribute) before anything is sent. Compared with a vector field, on the
model or on a binding, an invalid vector names the field too, and a valid one
of another length is refused by the plan with `query_plan_value_type_mismatch`.

```rust
db.write(Item::insert("Coke").embedding(vec![0.9_f32, 0.1, 0.0, 0.0])).await?;
db.write(Item::get("Coke").set(Item::EMBEDDING, vec![0.0_f32, 1.0, 0.0, 0.0])).await?;
let found = db.read(Item::where_(Item::EMBEDDING.eq(vec![0.0_f32, 1.0, 0.0, 0.0]))).await?;
let column: Vec<(Option<Vec<f32>>,)> = db.read(select((Item::get("Coke").embedding(),))).await?;
let groups: Vec<(Vec<f32>, (u64,))> =
    db.read(Item::all().group_by(Item::EMBEDDING).reduce((count(),))).await?;
db.write(Item::get("Coke").set(Item::EMBEDDING, None)).await?; // cleared
let refused = db.write(Item::get("Coke").set(Item::EMBEDDING, vec![1.0_f32, 0.0, 0.0])).await;
assert_eq!(refused.unwrap_err().code().as_str(), "wrong_scalar_domain");
```
