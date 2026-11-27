# Rust Client

TypeBridge 3.0 ships a public, generated-schema Rust application surface with
the same model, CRUD, immutable-query, transaction, and one-exchange remote
contracts as the Python and TypeScript bindings. Rust 1.88 or newer is
required.

## Distribution

The Rust SDK is distributed from crates.io as a complete,
version-locked package graph. Generated application crates depend only on the
public `type-bridge` package; they do not expose the supporting engine crates.

```toml
[dependencies]
models = { package = "type-bridge-generated-schema", path = "generated/rust" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
type-bridge = "3"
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
and create types, type/field/role tokens, schema fingerprints, canonical
compiled authority, and the owner-branded `SCHEMA` package used at connection
time. Its managers and query sessions need no external JSON authority.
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

## CRUD

Generated constructors require complete schema-valid input. For the reference
workspace's `person` type:

```rust
use models::Person;

let create = Person::new().display_name("Ada Lovelace").employee_id("EMP-001");

// put is idempotent by the generated key; retain its complete result.
let result = db.entities::<Person>().put(create).await?;
let ada = result.item().expect("expected exactly one person");
let iid = ada.iid().to_owned();

let same = db
    .entities::<Person>()
    .get_by_iid(&iid)
    .await?
    .expect("person exists");
assert_eq!(same.employee_id().value(), "EMP-001");

let all = db.entities::<Person>().all().await?;
let count = db.entities::<Person>().count().await?;
assert_eq!(all.len() as u64, count);

db.entities::<Person>().delete(&iid).await?;
```

`insert`, `insert_many`, `put_many`, and `update` are also available.
Generated `put` and `update` replace the complete non-key state: an omitted
optional or empty multivalue deletes its prior ownership. Relation managers
provide the corresponding keyed lifecycle, role replacement, repeated
players, and IID/key-fallback references.

Batch methods use the shared native plan executor for both current and older
generated packages. Repeated Put keys fail with `duplicate_batch_key`;
repeated Update or Delete IIDs fail with `duplicate_batch_target` before
provider work. For keyless models, `put` and `put_many` are TypeQL `put` of
each row's given values on the exact model type: identical rows return the same
instance, and a row matching several instances refuses the call with
`put_ambiguous_match`. Distinct rows of one shape share one put statement. See
[Keyless put](upgrade-3.0.md#keyless-put).

For several operations that must commit together, borrow managers from one
write transaction:

```rust
let write = db.write().await?;
let person = write.entities::<Person>().put(create).await?;
// Other entity/relation operations borrow the same open context.
write.commit().await?;
```

Single writes materialize their generated models while the mutation lease is
held. A materialization failure leaves a borrowed write transaction rollback-only;
roll it back before continuing.

Dropping an open write transaction never commits it; `commit` and `rollback`
consume the transaction. Use `rollback_keep(&mut self)` to discard writes and
continue using the same transaction before an explicit commit.

## Exact manager filters

Generated field tokens also build immutable single-model filters without
opening the broader typed-query grammar:

```rust
use type_bridge::ProjectedManagerComparison;

let adult = db.entities::<Person>().where_(
    Person::AGE,
    ProjectedManagerComparison::Ge,
    &Age::new(18)?,
)?;
let people: Vec<Person> = adult.all().await?;

let ada = db.entities::<Person>().where_(
    Person::PERSON_ID,
    ProjectedManagerComparison::Eq,
    &PersonId::new("ada")?,
)?.first().await?;
```

`where_`, `iid`, and `iids` return sibling filters. `where_` accepts the six
canonical scalar comparisons. By-IID reads take `&Iid` and permanently redirect to
`filter()?.iid(iid)?.first()`, including subtype and transaction managers.
Generated model `iid()` accessors return `&Iid`
(and reference accessors return `Option<&Iid>`); use `.as_str()` for text. IID predicates accept validated `Iid` values;
`iids` can be combined with field comparisons. An empty IID set matches nothing
and completes without a provider request.

```rust
use type_bridge::Iid;

let iid = Iid::new("0x1234")?;
let person = db.entities::<Person>().filter()?.iid(&iid)?.first().await?;
let people = db.entities::<Person>().filter()?.iids(&[
    iid,
    Iid::new("0x5678")?,
])?.all().await?;
```

Filter `delete()` and `update(replacement)` act on every exact match. Updates
return freshly hydrated models in a `WriteResult`; the replacement is the same
complete create input accepted by the manager's update method. Both terminals
require a writable target. Empty IID selections perform input admission but
emit no hooks or provider requests. A pure IID-list delete keeps the existing
batch input limits. Reads and updates that compile the list as an OR predicate
retain the 256-term Boolean limit and refuse oversized lists before I/O.

`delete_many(&[Iid])` permanently redirects to `filter()?.iids(iids)?.delete()`.
For different replacements per row, `update_many` takes `Vec<(Iid, Create)>` and
preserves ordinal batch results. `delete_many_returning(&[Iid])` returns ordinal
snapshots; `delete_returning(&Iid)` wraps a single returning batch row.

Filters inherit the manager's registered lifecycle hooks. Pure IID filters emit
one event per supplied IID. Field and mixed filters emit one invocation event
with no IID; update events carry the authored replacement. Use an IID filter or
a prior read when a hook needs individual row identity. Post-hooks run only after
success, after commit for owned transactions.

Use `manager.subtypes().filter()` to read a root and its concrete descendants.
It accepts the same `where_`, `iid`, and `iids` predicates and exposes `all`,
`first`, `count`, and `exists`. Results retain the generated concrete leaf or
family type. Subtype filters are read-only; use an exact manager for mutations.

`first` requires a singleton IID predicate or equality evidence for every
effective reference-key field and proves that at most one exact IID matched.
Use an explicit read transaction when several manager terminals and typed
queries must share one snapshot:

```rust
let read = db.read().await?;
let adults = read.entities::<Person>().where_(
    Person::AGE,
    ProjectedManagerComparison::Ge,
    &Age::new(18)?,
)?;
let count = adults.count().await?;
let exists = adults.exists().await?;
assert_eq!(exists, count != 0);
drop(adults);
read.close().await?;
```

Generated token types provide the package fence for ordinary Rust code, and
foreign-package tokens fail to compile against a local manager. The public
low-level `FieldToken` constructor remains available for compatibility; a
manually reconstructed token is therefore admitted only when its canonical
owner, ownership fact, attribute domain, and metadata are indistinguishable
from the installed projection.

## Immutable typed queries

```rust
use models::Person;
use models::query_members::*;

let mut session = db.query();
let person = session.exact::<Person>();
let employee_id = person.employee_id();

let query = session
    .select(person)
    .where_(employee_id.starts_with("EMP-"));

let people: Vec<Person> = query.sort(employee_id.asc()).rows(50).await?;
let exists = query.exists().await?;
let count = query.count().await?;
```

The same grammar supports exact and subtype bindings, attribute predicates,
role connections, bounded reachability, tuples, derived `SelectedRow`
shapes, collected children, pages, aggregates, and grouping. All bindings
carry the generated schema owner, so cross-schema comparisons fail at
compile time.

Field and role accessors such as `person.employee_id()` come from the
generated per-model extension traits in `models::query_members`; import them
once with `use models::query_members::*;`. `person.field(Person::EMPLOYEE_ID)`
is equivalent. Predicates take raw values (`person.age().ge(18)`) as well as
generated wrappers.

Composition does not return `Result`: `db.query()`, `exact`, `subtypes`,
`select`, `matching`, `where_`, `sort`, `group_by` and `allow_cross_join`
are infallible. The
first invalid input (a closed or foreign session, a binding from another
session, a missing schema authority) is reported by the terminal before any
provider call.

`sort(order)` orders `rows`, `first` and `page_by` and accepts only an order
whose binding model is in the selection. When two selected bindings share a
model, name the slot: `query.sort::<_, type_bridge::Slot<1>>(order)`. `Slot`
only resolves the type inference: it is not checked against the order, and
an order from the other same-model binding, or from an unselected binding of
a selected model, compiles; the core refuses an order outside the selection
before I/O (`order_scope_mismatch`).

`Order<S, M>` carries the binding model, so `Vec<Order<AppSchema>>` no longer
compiles. Hold one model's orders as `Vec<Order<AppSchema, Person>>` and
apply them with one `sort` call each; keep orders over different models in
separate collections, or build each `Order` where you call `sort`.
`rows` and `page_by` take a limit (`rows(50)`) or `RowsOptions`/`PageOptions`
for offsets and totals. `reduce` takes a tuple of aggregates, with
`aggregate::count(binding)` naming the selected root, and `group_by` takes a
binding, a field, or a tuple of fields.

## Reuse one read transaction

Database-owned query terminals may open their own read context. To preserve
one snapshot across several terminals, borrow a session from an explicit read
transaction:

```rust
let read = db.read().await?;
let mut session = read.query();
let person = session.exact::<Person>();
let query = session.select(person);

let before = query.count().await?;
let any = query.exists().await?;
let after = query.count().await?;
assert_eq!(before, after);
assert_eq!(any, before != 0);

drop(query);
drop(session);
read.close().await?;
```

## Staged transactions and plans

A plan is one typed `query-plan/v3` pipeline: a match with comparisons and
`let` values, then updates, inserts, puts and deletes. A staged transaction
queues plans and runs them all at commit, in order, as one TypeDB
transaction. Nothing opens before `commit`, and a plan that matches no row
writes nothing, so one plan is a complete conditional write. Which writes
make it race-safe is in [Concurrency and conditional writes](concurrency.md).

The one-query purchase checks the stock and the balance, takes the item and
the price, and records the purchase:

<!-- rust-plan-example:begin -->
```rust
use models::{Account, AppSchema, Item, Plan, Purchase};
use type_bridge::staged::{PlanAnswer, TransactionOptions};
use type_bridge::Database;

fn purchase(order: &str, item_id: &str, account_id: &str) -> type_bridge::Result<Plan<PlanAnswer>> {
    let mut plan = Plan::builder();
    let item = plan.exact::<Item>();
    let buyer = plan.exact::<Account>();
    let order_input = plan.input::<String>("order_id");
    let item_input = plan.input::<String>("item_id");
    let account_input = plan.input::<String>("account_id");
    let item_key = plan.field(item, Item::ITEM_ID);
    let buyer_key = plan.field(buyer, Account::ACCOUNT_ID);
    let stock = plan.field(item, Item::STOCK);
    let price = plan.field(item, Item::PRICE);
    let balance = plan.field(buyer, Account::BALANCE);
    plan.where_(item_key.eq(item_input))
        .where_(buyer_key.eq(account_input))
        .where_(stock.gt(0_i64))
        .where_(balance.ge(price));
    let next_stock = plan.let_("next_stock", stock - 1_i64);
    let next_balance = plan.let_("next_balance", balance - price);
    plan.update(item, Item::STOCK, next_stock)
        .update(buyer, Account::BALANCE, next_balance);
    plan.insert::<Purchase>()
        .field(Purchase::ORDER_ID, order_input)
        .player(Purchase::BUYER, buyer)
        .player(Purchase::ITEM, item);
    plan.row([
        order_input.value(order.to_owned()),
        item_input.value(item_id.to_owned()),
        account_input.value(account_id.to_owned()),
    ]);
    plan.build(&models::SCHEMA)
}

async fn buy(db: &Database<AppSchema>) -> type_bridge::Result<bool> {
    let mut tx = db.transaction(TransactionOptions::default());
    let bought = tx.stage(&purchase("O1", "I1", "A1")?)?;
    tx.commit().await?;
    // `Matched(0)`: out of stock or short of funds; nothing was written.
    Ok(*bought.get()? == PlanAnswer::Matched(1))
}
```
<!-- rust-plan-example:end -->

Generated models also expose a closure recorder. Class conditions use the
existing token namespace (`Item::STOCK.gt(0)`), while a matched handle's
`stock()` returns a typed plan value. A named match finishes explicitly:

```rust
let count: models::Plan<i64> = models::Plan::build(|p| {
    models::Item::matching_by(p)
        .item_id("I1")
        .stock(2_i64)
        .handle();
    p.count()
})?;
```

Supplying the same named field twice refuses the build with
`plan_duplicate_match_field`. The raw builder remains available; its value,
expression, and condition types are `PlanValue`, `PlanExpr`, and
`PlanCondition`. Generated helpers use `Value<T>`, `Expr<T>`, and `Condition`.

The builder's handles (`item`, `stock`, `order_input`) come from generated
model and field tokens, so a field another model owns does not compile.
`build` validates the plan against the generated schema and returns the
first invalid call; nothing is checked against TypeDB until commit.

- **Reads.** A plan without writes answers rows of the columns passed to
  `returning`, or `count()` / `exists()`.
- **Writes.** A write plan answers `Matched(n)`, the number of rows its
  pipeline wrote, or with `returning(..)` the rows from the same pipeline.
- **Batches.** Each `row` binds the inputs once; many rows run the one plan
  over all of them.
- **Answers.** Each `stage` returns a `Pending` answer that resolves after a
  successful commit. A failed commit stores nothing and reports the failing
  plan's index and its typed failure; see
  [Classified errors](#classified-errors).
- **Kinds.** `TransactionOptions::default().with_kind(..)` makes the
  transaction `Read`, `Write` or `Schema`; without one, a staged write makes
  it `Write`. `Read` refuses write plans and `Schema` refuses every plan.
- **Reuse.** `rollback` discards the queued plans and keeps the transaction;
  `close` ends it. Dropping it never commits.

`ProxyDatabase::transaction` returns the same `Transaction`. Its commit is
one signed request; a lost reply is `commit_outcome_unknown`, and the caller
reads the database to learn whether the plans applied.

Building is deterministic: handles are numbered in creation order, match
terms keep their call order, consecutive writes of one kind share a stage,
and names come from labels (`item`, `item_stock`). The same program always
has the same canonical plan bytes (`Plan::canonical_bytes`).

## Direct or proxy

Generated managers and typed queries on a `Connection` use the configured
TypeDB or TypeBridge server target. For example,
`connection.entities::<Person>().count().await?` works with either policy.
`ProxyDatabase` also exposes `entities()` and `relations()` directly. Only
the policy passed to `SCHEMA.connect` differs:

```rust
use models::{AppSchema, Person, SCHEMA};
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
let mut session = connection.query_with_resources(
    QueryExecutionResourceLimits {
        items: 100,
        ..QueryExecutionResourceLimits::default()
    },
    type_bridge::AnswerCancellation::default(),
);
let person = session.exact::<Person>();
let rows: Vec<Person> = session
    .select(person)
    .rows(50)
    .await?;
```

Both policies take `answer_limits(..)`, the ceiling every session of the
connection is constrained by, and `connection_limits(..)`, the deadline for
connecting. A session's resources are the stricter of its own and the
ceiling, on either transport. With nothing configured, a session runs under
its transport's defaults: the executor defaults direct, the wire limits
(65,536 items, 32 MiB) through a proxy.

Direct manager connections also accept the full `QueryLimits` through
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

A proxy connection fetches the server's `/v3/capabilities`
advertisement when it connects, or uses the exact bytes pinned with
`.advertisement(bytes)`. Fetch it only over TLS you trust, or pin it: the
advertisement carries the key every reply is verified with. Each terminal
then performs exactly one `POST /v3/staged`. The SDK binds the scope and
semantic profile embedded in `SCHEMA`, the nonce, request fingerprint,
deadline, limits, and reply identity before it materializes the same model
types as a direct connection.

A host that routes or authenticates requests itself implements
`ProxyExchange` and passes it to `ProxyConnectionPolicy::with_exchange`.
`capabilities()` returns the `GET /v3/capabilities` bytes and `exchange()`
performs one `POST /v3/staged`. Native terminals and transactions both use
them, with the connection's advertisement cache.
A staged transaction sends its complete plan stack in one exchange at commit.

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

`Database`, `ProxyDatabase` and `Connection` expose `execute_query(text, kind)`.
The answer is the complete TypeDB HTTP query-answer object as `serde_json::Value`.
Use `raw_transaction(kind)` for explicit completion:

```rust,ignore
use type_bridge::raw::TransactionKind;

let mut tx = db.raw_transaction(TransactionKind::Write).await?;
tx.execute_query("insert $x isa person, has name \"Ada\";").await?;
tx.rollback().await?;
```

Direct raw contexts share one real transaction across calls. After a query
error, a provider transaction that remains open can continue and commit normally.
When the provider closes it, further queries return
`raw_transaction_failed` and commit returns it with a definite abort outcome
(`commit_failure()` is `Rejected`); earlier writes cannot commit. On TypeDB
3.13.6 and 3.14.0, failed matches leave read and write transactions open,
while failed inserts and defines close their transactions.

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

Temporal values stay canonical through hydration, codecs, and writes. Scalar
results retain their exact components without conversion through a narrower
native date type.
