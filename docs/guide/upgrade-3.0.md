# Upgrading to 3.0

This guide covers the 3.0 breaking changes. Regenerate every language package
from its Split-YAML workspace, upgrade the matching runtime, and rebuild your
application. Generated projection resources and nominal types must come from
one package generation; mixing old resources with a new runtime is unsupported.

The C release example now uses `tb_sdk` / `TB_SDK`, replacing `tb_sdkv3` /
`TB_SDKV3`. Regenerate its consumers and update includes, symbols, CMake and
pkg-config package names together.

## Runtime and server migration

- TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
  It refuses older servers at connect. Finish all 2.3.x work on TypeDB 3.14,
  [move both databases to 3.16](#move-to-typedb-316), then install 3.0.
- C moves to ABI 3.0.0, a breaking line: regenerate every C package and
  rebuild every consumer against the ABI 3.0 runtime; see
  [C ABI 3.0](#c-abi-30-package-and-database-names).
- Server `/query`, `/query/raw`, `/query/validate`, `/schema`, `/typed/query`,
  `/v2/query` and `/v2/capabilities` return
  HTTP 404. There are no redirect or compatibility execution routes. Use
  `/v3/staged` and `/v3/capabilities`; raw TypeQL uses opt-in `/v3/raw`.
  Rename the server `[v2]` configuration section to `[staged]` and migrate
  interceptors to staged authorization and audit hooks.
- Typed execution defaults to 60,000 ms in every SDK, including C. A
  nonpositive signed timeout selects no deadline; server ceilings still apply.
  Proxy admission expiry remains a separate positive finite window.
- Chained `filter(...).where(...)` predicates preserve the original filter.
  2.3.x has no backport of this correction.

For raw TypeQL behavior, see [the escape hatch](queries.md#raw-typeql-execution).
The following sections give common source migrations. The complete checklist
at the end includes every 3.0 Breaking entry and its replacement.

## Move to TypeDB 3.16

Keep TypeBridge 2.3.x on TypeDB 3.14 until the move is complete. Connect
TypeBridge 3.0 only after moving the databases to TypeDB 3.16. An older
server fails the 3.0 connection check with `provider_version_unsupported`.
The optional Python `typedb-driver` extra requires `>=3.16.0rc0,<3.17`.

1. **Finish on 2.3.x.** Use the latest TypeBridge 2.3.x (2.3.1 or later
    admits TypeDB 3.14). If necessary, move the managed database and its
    journal (`<database>__tbv2_journal`) together to TypeDB 3.14 first. Finish
    any legacy history adoption there.
2. **Bridge a retired profile on 2.3.x.** If the history uses
    `typedb-3.12.1/v1`, set the workspace profile as shown below. Run
    `migration upgrade-profile --environment <env> --to typedb-3.13.6/v1`
    in each environment and commit the bridge manifest. Skip this bridge
    for a history already on `typedb-3.13.6/v1`. The identifier names
    frozen schema semantics, independent of the server version.

    ```yaml
    compatibility:
      semantic-profile: typedb-3.13.6/v1
    ```

3. **Move both databases to TypeDB 3.16.** Stop writers, take a backup and
    keep the managed database and journal at the same point in time. Choose
    one of the two routes below.
4. **Install TypeBridge 3.0.** Regenerate all packages and rebuild the
    application. Keep writers stopped and use the migration history
    verified on 2.3.x. Run `migration apply --environment <env>` to
    [import the existing journal](#import-the-existing-journal-once).
    This command also applies any pending migrations. Run
    `migration verify --environment <env>` and check the applied
    head before resuming writes. If you run `verify` before importing
    the old journal, expect `migration_journal_import_pending`.

### Two ways to move the databases

- **Export and import.** Use TypeDB's documented transfer procedure. Run
  `database export` for each database in the 3.14 console and
  `database import` in the 3.16 console. In a test on a throwaway copy,
  TypeDB 3.16.0-rc0 imported a 3.14.0 export successfully. Schema and data
  reads returned the same results as on 3.14.0.
- **Open the data directory in place.** Stop TypeDB 3.14 before opening
  the directory with TypeDB 3.16. In a separate test, 3.16.0-rc0 opened a
  copy of a 3.14.0 data directory without a migration message. The schema
  (all nine scalar value types, `@key`, `@card` and a function) and data
  read back identically. A data write and a schema `define` both committed.

Those two tests used a database without a migration journal. A separate
export and import test moved a database and its 2.3.4 journal together
from 3.12.3 to 3.14.0. After 2.3.4 recorded the profile bridge, both
databases moved to 3.16.0-rc1. TypeBridge 3.0 imported the journal and
verified the same head. The item and its stock survived both transfers.
The bridged history also applied to an empty database.

### Histories on the retired profile { #drop-typedb-312 }

3.0 still verifies and replays migration histories recorded on
`typedb-3.12.1/v1` once they carry that bridge; the retired profile is kept
only for this. 3.0 does not author the bridge: `migration upgrade-profile`
refuses an unbridged 3.12.1 history with
`migration_upgrade_profile_retired_history`, and other migration commands
refuse it with ``hint: run TypeBridge 2.3.x `migration upgrade-profile
--environment <env> --to typedb-3.13.6/v1` first``. A workspace that still
names `typedb-3.12.1/v1` is refused with the same hint. See
[Move a history to a new TypeDB line](migrations.md#move-a-history-to-a-new-typedb-line).

Rust: `TYPEDB_3_12_SEMANTIC_PROFILE_ID` is removed; use
`TYPEDB_3_13_SEMANTIC_PROFILE_ID`. The 3.12.1-bound helpers
`typedb_3_12_1_profile`, `canonical_profile_bytes`, `profile_fingerprint` and
`schema_lowering_profile_binding` are removed; use
`MigrationProfile::Typedb3_13_6.profile()`, `.canonical_bytes()`,
`.fingerprint()` and `.binding()`. `SemanticProfileBinding::typedb_3_12_1` and
`SchemaLoweringProfileId::typedb_3_12_1` are removed; use
`SemanticProfileBinding::resolve` and `SchemaLoweringProfileId::typedb_3_13_6`.

### Version checks in application code

Remove calls to `Database.check_schema_annotation_support` in Python and
`Database::check_schema_annotation_support` in Rust. TypeDB 3.16 supports
`@doc`, `@meta`, `isset` and `given`. The Rust `Feature` enum and
`check_feature_supported` function are gone. For a custom backend, use
`supports_given_stage` to check whether the connection can transport input
rows.

## Python generated model steps

Regenerate the package and import its Pydantic models and step operations
from the package root. `pkg.models` exports the same model classes.
`pkg._legacy` is private to the compatibility suites.

For example, suppose an employee inherits a string key `code` and plays
the seller role in a deal. This read pages employees and fetches their
deals and the total employee count in one transaction.

```python
from sales import Employee, SpecialDeal, collect, select

employees = Employee.all()
page = employees.sort(Employee.code).offset(0).limit(20)
deals = SpecialDeal.where(SpecialDeal.seller == page)
with db.read() as tx:
    rows = tx.stage(select(page, collect(deals)))
    total = tx.stage(employees.count())

for employee, matches in rows.result():
    print(employee.code.value, len(matches))
print(total.result())
```

A call to `all`, `where` or `get` produces a binding typed as
`<Model>Query`, such as `EmployeeQuery`. Scans and key lookups include
subtypes and return the concrete generated class. Use `Employee.exact()`
for a concrete-type scan. An abstract model has no `exact()`. A single
declared or inherited key enables `get` when it pins a model across its
subtree. For a zoned datetime key, use `where(Model.key == value)` and
handle the list of matches.

| Previous Python API | Replacement |
| --- | --- |
| Plain model and descriptor constructors | Construct `Employee(code="E")`. Use `model_validate`, `model_dump` and `model_dump_json` for application data. Use the generated create, reference, snapshot and archive codecs for interoperable records. Load a stored model with `decode_snapshot`. |
| `Model.manager(db)`, keyword filters and attribute owner lookups | Put the predicate on its owner, as in `Employee.where(Employee.code == "E")`. Fire the binding or its `first()`, `count()` or `exists()` with `db.read(...)`. For a key use `db.read(Employee.get("E").one())`. |
| `get_by_iid` and IID-list filters | Use `db.read(Employee.where(Employee.iid == iid).first())`. Loaded and selected IIDs use the same `type_bridge.Iid`. For an ordered list of lookups, stage one statement per IID in input order. |
| Manager `insert`, `put`, `insert_many`, `put_many`, `WriteResult` and `BatchWriteResult` | An insert such as `db.write(Employee.insert(code="E"))` returns a list of the stored models; add `.one()` for the model. For an entity whose ownerships are all scalar, `db.write(Company.put([Company(cid="C")]))` runs every row as TypeDB does and returns the models TypeDB answers for them. |
| Instance updates, filtered mutations and returning deletes | Bind the target, then fire `target.set(n=3)`, `target.set(nick=None)` or `target.delete()`. A delete returns pre-delete snapshots. Use `target.delete().count()` for the row count. Stage separate assignments for heterogeneous targets. |
| Manager hooks, `CrudEvent`, `CrudHook` and hook cancellation | Run application validation before staging and post-commit work after successful block exit. |
| `Model.query(db)`, `QuerySession`, `BoundVar`, `match` and `require` | Create a binding per variable. Join with a role predicate such as `SpecialDeal.seller == employees`. Use a generated scalar schema function directly in a predicate or a selection. |
| `positional`, `query_as`, `binding.collect()` and named rows | Use `select(...)` for tuples and unpack them into application records. `collect(deals)` keeps an employee with no deals as `(employee, [])`. Collected members are distinct and ordered by IID. For `collect` after a write, upgrade the proxy to one with `query.fetch.collections`. The write runs once, even when you select several lists. With `optional(deals)`, select a field as `deals.n` and handle nullable scalar cells. |
| `allow_cross_join` and session aggregates | Declare an independent pair with `cross(a, b)`. Use `employees.reduce(count())` or `employees.group_by(Employee.code).reduce(count())`. |
| `Page`, `page_by`, `count_by`, `exists_by` and terminal sort arguments | Window the source binding before selection. Stage the unwindowed root’s `count()` or `exists()` separately, as above. For `count_by(root)`, read `select(root).distinct().count()`. |
| Manager and query explain views, `explain_program()` | Call `statement.explain()` offline. Inspect its structured steps or print it for the native provider text and hydration templates. |
| `plan.canonical_bytes()` of a built plan | `statement.plan_bytes()` gives the canonical bytes of each plan the statement runs, in execution order, offline. |
| `type_bridge.Plan`: `with Plan()`, `Plan.builder()`, `Plan.template()`, handles, `PlanExplanation`, `given`, explicit fetch and returning clauses | Write a function that takes ordinary Python arguments and returns a binding, `select(...)` or `plan(*steps)`. Annotate a composed result with `type_bridge.steps.Plan[T]`. |
| `Database.transaction()`, `Database.staged_transaction()`, `TransactionContext`, `StagedPlan`, `StagedResultRef`, `WriteResult`, `BatchWriteResult` and `pending.documents()` | Use `with db.write() as tx` or `with db.read() as tx`. Stage statements and read each `pending.result()` after clean exit. Compose data-dependent writes through bindings within a statement. In a migration callback use `tx.execute(statement)` on the borrowed context. |
| `blocking(session)`, host-supplied exchange callbacks and per-terminal policy | Use the synchronous connection or await `db.read` and `db.write` on an async connection. For HTTP use `connect_proxy(endpoint, headers=...)`. Derive a handle with `with_limits` or `with_cancellation`. |

A scalar field on a keyed binding has its generated attribute type. A
scan field or a multi-valued ownership produces `Many[A]` in a plan. Import
`Many` from `type_bridge.model_values` for annotations.
Selecting the field returns an `A` cell, and a loaded multi-valued
ownership holds a list. A multi-valued `set` source gives one row per value,
and the write runs once per row. To increment
each target’s own field, use the class field, as in
`Employee.where(Employee.n.present()).set(n=Employee.n + 1)`. For raw TypeQL on a direct
database, use `execute_query` or `raw_transaction`.
[Model values, write steps and connections](models.md#python-model-values)

### Model JSON follows `fetch`

A generated model's JSON mode reads and prints each value as TypeDB's
`fetch { $x.* }` spells it, and every attribute field also answers to its
label. For an existing caller:

- `model_json_schema()` names the properties by label (`in-stock`, not
  `in_stock`).
- `model_dump_json(by_alias=True)` prints the labels as keys. FastAPI
  serializes a response model by alias by default
  (`response_model_by_alias=True`), so an endpoint that returns a generated
  model answers with labels and `fetch`'s value text.
- `model_dump_json()` and `model_dump(mode="json")` print these values
  differently; a named-zone datetime
  (`"2026-12-09T10:15:30+09:00[Asia/Seoul]"`) prints as before:

  | Value type | Before | Now |
  | --- | --- | --- |
  | decimal | `"1.25"` | `"1.25dec"` |
  | duration | `"P14M3DT14706.789S"` | `"P1Y2M3DT4H5M6.789000000S"` |
  | datetime | `"2026-12-09T10:15:30"` | `"2026-12-09T10:15:30.000000000"` |
  | datetime-tz with an offset | `"2026-12-09T10:15:30Z"` | `"2026-12-09T10:15:30.000000000+00:00"` |

- `model_validate_json` raises `TypeBridgeError` `json_value_invalid` for
  two older texts: a decimal without its `dec` suffix (`"1.25"`, which
  TypeDB refuses as a decimal literal) and a bracketed zone without an
  offset (`"2026-12-09T10:15:30[Asia/Seoul]"`). Every other text the
  previous version printed loads as the same value.
- `Item.model_validate_json` now raises `TypeBridgeError`
  `record_json_malformed` for a document that names a key twice; pydantic
  kept the last value. Through `TypeAdapter`, inside another model's JSON,
  or from a dict (as FastAPI passes a request body), pydantic still parses
  the text and keeps the last value. An unknown key and a missing field
  still raise pydantic's `ValidationError`.
- Python mode reads and prints values as before (`model_validate`,
  constructors, `model_dump()`).

[JSON as `fetch` prints it](models.md#python-model-values)

## Key lookups and inserts answer lists

Every 3.0 statement answers a list with one entry per row, as TypeDB
answers rows. A key lookup answers a list of none or one, and an insert
answers a list of the models it stored. A put answers the model it
stored, or each stored thing it equals, one per row; it does not fail
when it equals two. A `plan(..)` that ends in a literal insert after a
match answers a list of none or one, and Python's `select(..)` of a key
lookup answers a list of tuples. Only the caller narrows: `.one()`
requires exactly one (else `query_model_exactly_one`), and `.first()`
answers one or none. Add one of them where the code expects one model.

```python
from sales import Employee

found = db.read(Employee.get("A"))  # list[Employee], none or one
employee = db.read(Employee.get("A").one())  # Employee
assert found == [employee]
assert db.read(Employee.get("Z").first()) is None
hired = db.write(Employee.insert(code="C").one())  # Employee
```

```ts
const found = await db.read(Person.get("ada")); // Person[], none or one
const ada = await db.read(Person.get("ada").first()); // Person | null
const grace = await db.write(Person.insert({ personId: "grace", displayName: "Grace" }).one()); // Person
```

```rust
let found: Vec<Item> = db.read(Item::get("I1")).await?;
let missing: Option<Item> = db.read(Item::get("none").first()).await?;
let item: Item = db.write(Item::insert("I2").price(30).stock(5).one()).await?;
```

In C, fire with `TYPE_BRIDGE_PLAN_STEP_ONE` or `TYPE_BRIDGE_PLAN_STEP_FIRST`;
`TYPE_BRIDGE_PLAN_STEP_ROWS` answers every row.

## Raw attribute inputs on generated writes

Python callers can replace `Item(sku=Sku("M1"), stock=Stock(5))` with
`Item(sku="M1", stock=5)`. Each write constructs the schema's attribute
wrapper and applies its validation. Reading `item.sku.value` still returns
the string. Elements of repeated fields accept the same inputs individually. Use lists for repeated fields on Python step writes.

| Schema type | Python write input | Rejected examples |
| --- | --- | --- |
| string | `str` | `bytes`, non-string values |
| integer | Signed 64-bit `int` | `bool`, floats, out-of-range integers |
| double | Finite `float` or exactly representable `int` | `bool`, NaN, infinity, `2**53 + 1` |
| decimal | `decimal.Decimal` within the schema domain | Floats, noncanonical or out-of-range values |
| boolean | `bool` | Integers, including `0` and `1` |
| date | `datetime.date` or canonical date text | `datetime.datetime`, invalid date text |
| datetime | Naive `datetime.datetime` or canonical datetime text | Aware datetimes, invalid datetime text |
| datetime-tz | Aware `datetime.datetime` or canonical timezone-aware text | Naive datetimes, missing or invalid timezones |
| duration | `datetime.timedelta` or a validated generated duration attribute | Raw strings in a step write |

Python's type checker admits some values that generated writes check at
runtime, including a datetime in a date field and a boolean in a numeric
field. A raw-value rejection identifies the model, field, received type
and accepted types. For months, validate canonical duration text with `TypeAdapter(Span).validate_python("P1M")` and pass the resulting attribute.

TypeScript writes take plain values typed by the field: replace
`Item.manager(db).insert(Item.create({ sku: Sku.create("M1"), stock: Stock.create(5n) }))`
with `await db.write(Item.insert({ sku: "M1", stock: 5n }))` (see
[TypeScript plans as step values](#typescript-plans-as-step-values)). Reads
expose the same generated attribute wrappers. The tagged-value helpers
(`integer64`, formerly `long`, and the others) are removed. C recording
uses `tb_integer_64_t` and `tb_integer_64(5)` for integer operands (see [width-named integer and double helpers](#width-named-integer-and-double-helpers)). Typed-query predicates retain their existing operand types.

| Schema type | TypeScript write input |
| --- | --- |
| string | `string` |
| integer | Signed 64-bit `bigint` |
| double | Finite `number` |
| decimal | Canonical decimal `string` |
| boolean | `boolean` |
| date | `Date` or canonical date text |
| datetime | `Date` or canonical datetime text |
| datetime-tz | `Date` or canonical timezone-aware text |
| duration | Canonical duration `string` |

Python and TypeScript packages reserve generated API names under
`typebridge.python/v2` and `typebridge.typescript/v2`. Regenerate v1
packages when opening their evidence reports
`python_naming_policy_requires_regeneration` or
`typescript_naming_policy_requires_regeneration`.

Rust naming policy `typebridge.rust/v2` places field and role constants on
the model. Replace `ItemType::stock` with `Item::STOCK`. A reserved member
such as `token` uses the reported method name `token_` and the field token
`TOKEN_` alongside the model's `TOKEN` constant. When opening old projection evidence reports
`rust_naming_policy_requires_regeneration`, regenerate the Rust package.

Rust create policy `typebridge.rust.validated-create-input/v2` generates one
insert for each concrete model. In a schema with required `item_id` and
`price`, replace `ItemValues { item_id: "I1".into(), price: 3, stock: Some(2) }`
with `Item::insert("I1", 3).stock(2)`, fired with `db.write(..)`; `Item::put`
takes the same arguments. Required fields are positional: they
follow schema owns order, followed by required roles in ascending role ID
order. When required scalar fields share a domain or required roles admit
the same player, use the zero-argument constructor and named setters. Omitting
a required setter is a compile error. Passing an empty list for a required
field reports `missing_required_field` at that field before execution. Regenerate
old create-policy evidence on `rust_create_policy_requires_regeneration`.

A setter takes a literal of its field's type, or a value read from a
binding in the same plan (`item.price()`):

| Schema type | Rust write input |
| --- | --- |
| string | `String` or `&str` |
| integer | `i64` |
| double | Finite `f64` |
| decimal | `models::Decimal` or `type_bridge::value::Decimal` |
| boolean | `bool` |
| date | `models::Date` or `type_bridge::value::Date` |
| datetime | `models::DateTime` or `type_bridge::value::DateTime` |
| datetime-tz | `models::DateTimeTz` or `type_bridge::value::DateTimeTz` |
| duration | `models::Duration` or `type_bridge::value::Duration`, including durations with months |

The C recording API uses typed operands. A string view carries a pointer and
byte length. Temporal and decimal literal constructors take the canonical
text as a view.

| Schema type | C literal input | Recording constructor |
| --- | --- | --- |
| string | UTF-8 `type_bridge_byte_view_t` | `tb_string` |
| integer | `int64_t` | `tb_integer_64` |
| double | Finite `double` | `tb_double_64` |
| decimal | Canonical decimal view | `tb_decimal` |
| boolean | `uint8_t` boolean | `tb_bool` |
| date | Canonical date view | `tb_date` |
| datetime | Canonical datetime view | `tb_datetime` |
| datetime-tz | Canonical timezone-aware view | `tb_datetime_tz` |
| duration | Canonical duration view | `tb_duration` |

### Width-named integer and double helpers

C helpers for TypeDB `integer` and `double` values carry the type
and its 64-bit width. The integer helpers were spelled `long`; the double
helpers gain `_64`. Node removes its helpers: a TypeScript write takes a
`bigint` or a `number` typed by the field. Schema value types and
diagnostics keep TypeDB's names, `integer` and `double`.

| Previous name | 3.0 name |
| --- | --- |
| `tb_long_t`, `tb_long()` | `tb_integer_64_t`, `tb_integer_64()` |
| `tb_long_<op>` (`eq`, `ne`, `lt`, `le`, `gt`, `ge`, `add`, `sub`, `mul`, `div`) | `tb_integer_64_<op>` |
| `type_bridge_plan_long_<op>` | `type_bridge_plan_integer_64_<op>` |
| `type_bridge_rows_result_long` | `type_bridge_rows_result_integer_64` |
| `type_bridge_projected_value_long`, `type_bridge_projected_value_long_open` | `type_bridge_projected_value_integer_64`, `type_bridge_projected_value_integer_64_open` |
| `type_bridge_projected_struct_member_long` | `type_bridge_projected_struct_member_integer_64` |
| `tb_double_t`, `tb_double()` | `tb_double_64_t`, `tb_double_64()` |
| `tb_double_<op>` (same operations as integers) | `tb_double_64_<op>` |
| `type_bridge_plan_double_<op>` | `type_bridge_plan_double_64_<op>` |
| `type_bridge_rows_result_double` | `type_bridge_rows_result_double_64` |
| `type_bridge_projected_value_double_bits`, `type_bridge_projected_value_double_open` | `type_bridge_projected_value_double_64_bits`, `type_bridge_projected_value_double_64_open` |
| `type_bridge_projected_struct_member_double_bits` | `type_bridge_projected_struct_member_double_64_bits` |
| Node `long()`, `longFromNumberUnsafe()`, `double()` | A `bigint` or `number` field value |

C no longer supports query sessions, recording plans or reading
documents and rows through cursors. Use `type_bridge_plan_step_reduce`
for reductions and the `type_bridge_rows_result_*` readers for scalar
cells. Projected values keep the kind tags
`TYPE_BRIDGE_PROJECTED_VALUE_INTEGER` and `TYPE_BRIDGE_PROJECTED_VALUE_DOUBLE`.
See [C statements of steps](#c-statements-of-steps).

## Migrations in 3.0

Use the canonical workspace migration commands and generated SDK catalogs.
The `type-bridge-migration` crate and its independent planner, executor, state
stores and recovery API are removed; 3.0 does not publish that crate. The
canonical provider retains only the read-only legacy ledger importer and
frozen state-label helpers. Python state-label helpers keep their old labels;
they do not describe the new journal schema.

Replace legacy `CopyAttribute` authoring with a declarative copy-attribute
backfill intent. Rollback removes only destination values equal to the source;
unlike the deleted executor it preserves other pre-existing destination values.
See [migration backfills](migrations.md#declarative-data-backfills).

Data steps are irreversible by default. A data step without a `reverse`
program is marked `IRREVERSIBLE` in the preview, and rollback refuses it with
`migration_rollback_irreversible_data` before any write. Declare `reverse`
where a safe inverse exists; see [atomic data steps](migrations.md#atomic-data-steps).

### Move the history directory and regenerate locks

The default is now `migrations/` beside `typebridge.yaml`. Remove the explicit
`migrations.directory` setting to use that default, or set another confined
path. An explicit `migrations/v2` path is still accepted. Without an explicit
setting, finding the old subdirectory returns `migration_directory_move_required`
(`WorkspaceConfigErrorCode::LegacyMigrationDirectory`) before history writes.

Stop migration writers and, from the manifest directory, move all entries,
including hidden authoring files, without overwriting existing files:

```bash
find migrations/v2 -mindepth 1 -maxdepth 1 -exec mv -n -t migrations/ -- {} + && rmdir migrations/v2
```

If a destination file already exists, inspect the collision before continuing.
Rename Rust workspace `MigrationV2Directory` to `MigrationDirectory`, and its
`migration_v2_directory` accessor/builder to `migration_directory`. The former
`InvalidMigrationV2Directory` suffix restriction is gone; ordinary confinement
errors remain `PathNotConfined`.

Regenerate application-owned workspace locks with `generate_workspace_lock`.
The old `migration_v2_directory` identity key was hashed into
`resolved_config_identity`, rather than stored as a top-level lock field.
Verification returns typed `WorkspaceLockErrorCode::Stale` for that old identity
and gives a regeneration hint. Lock verification never silently rewrites it.

### Await Node migration execution

`MigrationPlan.execute()` and `executeControlled()` now return Promises so
registered async callbacks can run on the JavaScript event loop. Update every
migration call, including schema-only plans:

```typescript
const report = await plan.execute(database, "deployment");
const controlled = await plan.executeControlled(database, "deployment", options);
```

Register callbacks before creating a preview. Regenerate Python packages so
their manager and typed-query connection types accept `MigrationTransaction`.
See [user data steps](migrations.md#registered-user-data-steps) for each SDK's
callback signature and transaction ownership.

Update error handlers that expect only `transaction_rollback_only` or
`migration_typedb_provider_error`. A failed data plan keeps its typed
code. If a callback catches a failed write and returns normally, the
migration reports the first error that required rollback. For example,
a failed one-row check returns `query_model_exactly_one`. Later operations
on that callback transaction also report the first error. The generic
codes remain fallbacks when there is no typed cause.

A refused commit on a rollback-only transaction sends no commit request.
A dispatched commit with a lost reply can still report
`commit_outcome_unknown`. Check the database before retrying it.

C callbacks fire step statements on their borrowed transaction with
`type_bridge_migration_transaction_read` and `_write`, in place of the
generated managers and typed queries on that handle.
C callback transactions become unusable when the callback ends, but their
handle allocations remain retained until the catalog and every derived plan
close. Close those owners before closing the database; database close is
refused while retained callback handles still hold it.

### Import the existing journal once

Stop all 2.x migration runners before the first 3.0 apply. Keep a backup of the
managed database and its `<database>__tbv2_journal` companion. The first 3.0
`apply`, `rollback`, or `upgrade-profile` verifies and copies that journal into
`<database>__tb_journal` under a fenced lease. It preserves old record payloads,
digests, sequences and recorded fences, and records the verified legacy applied
set and cutover sentinel in the new journal. It publishes the new managed fence
only after writing `import-complete`.

If interrupted, rerun the same command. Recovery keeps the new journal's owner
and monotonic fence, discards incomplete copied records under a new lease and
repeats the import. Read-only `verify` reports `migration_journal_import_pending`
until import completes. A later advance of the old journal reports
`migration_old_writer_after_import`; stop the old runner and reconcile the
histories before continuing.

The importer leaves the old database and managed legacy rows untouched. After
successful 3.0 verification and a checked backup, you may delete the exact old
companion database `<database>__tbv2_journal` with TypeDB administration. Retain
the old managed control declarations until schema maintenance can remove their
rows and declarations together; do not delete the new `typebridge-internal-*`
control state. Ordinary operations use the imported evidence, so the old
applied-ledger rows are no longer required after successful import. From then
on, back up and restore the managed database with `<database>__tb_journal`.

## Rust plans as step values

Rust plans are typed step values (`type_bridge::step`, generated
`Item::get`, `all`, `where_`, `insert`, `put`, `exact`), fired by
`db.read(plan)`, `db.write(plan)` or a typed transaction block. The
entity and relation managers, the query session, recorded plans, staged
`Transaction` and `Pending` answers, lifecycle hooks and `SelectedRow`
are no longer part of the public API. See [Rust Client](rust.md#plans).

| Before | After |
|---|---|
| `Plan::build(\|p\| Item::matching(p, "I1").where_(..).models())?` | `Item::get("I1").where_(..)` |
| `Item::subtypes()` | `Item::all()` |
| `Item::all()` for exactly a concrete parent | `Item::exact()` |
| `item.set().stock(item.stock() - 1_i64)` in a recording | `let item = item.where_(Item::STOCK.gt(0));` then `item.set(Item::STOCK, item.stock() - 1)`. |
| `handle.unset(Item::PRICE)` | `item.set(Item::PRICE, None)` |
| `Item::insert(p, Item::new("M1").price(3))` | `Item::insert("M1").price(3)` |
| `Item::insert_many(p, rows_of_ItemNew)` | `Item::insert_many(rows_of_Item::insert(..))` |
| `ItemNew<ManagerInput>`, `ItemNew<LiteralInput>` | `ItemNew`, one type with no mode parameter |
| `db.entities::<Item>().insert(x).await?` | `db.write(Item::insert(..).one()).await?` |
| `db.entities::<Item>().filter()?.iid(i)?.all()` | `db.read(Item::all().where_iid(i)).await?` |
| `.update(model)` / `.delete_returning(iid)` | `db.write(item.set(..))` / `db.write(item.delete())`; `.count()` for the number |
| `db.query().select(..).rows(n)`, `#[derive(SelectedRow)]` | `db.read(select((&a, &b)).limit(n))`, tuples of models or scalar field values |
| `allow_cross_join(a, b)` | `cross((&a, &b))` |
| `db.transaction(opts)`, `tx.stage(&plan)?`, `pending.result()?` | `db.write_transaction()`, `tx.stage(plan)?`, `staged.result()?` |
| `plan.explain()`, `plan.explain_program()`, `mgr.explain().insert(..)` | `plan.explain()` |
| `plan.canonical_bytes()` | `plan.plan_bytes()?`, one canonical plan per element in execution order |
| `db.read()` / `db.write()` eager transactions | `db.read(plan)` / `db.write(plan)` |
| `EntityManager::add_hook` | wrap the call site |

`Item::get(..)`, `Item::insert(..)` and `Item::put(..)` answer `Vec<Item>`.
Use `.one()` when exactly one is required. In migration
callbacks, run generated plans with `tx.read(plan).await?` and
`tx.write(plan).await?`. Use `plan.explain()?.text()` to inspect provider
statements in dispatch order.

Limits for one call come from a derived handle,
`db.with_limits(limits)`, whose limits only tighten.

## Rust model identifiers

Generated Rust models and families return `&Iid` from `iid()`; references return
`Option<&Iid>`. Pass `Iid::new("0x1234")?` to reference `from_iid` constructors.
Use `.as_str()` to borrow the identifier text or `.to_string()` to own it. Models
validate the IID during hydration and retain it, so repeated getters do not
parse or allocate. A Rust plan reads one model by key with `Item::get(key)`.

## Python identifiers

Import `Iid` from `type_bridge`. A binding’s IID is a plan operand, and
a loaded model’s IID is an `Iid` or `None` for an unattached model.
Use `str(iid)` for text. To delete one stored model, fire
`db.write(Employee.where(Employee.iid == iid).delete())`.

## Node identifiers

Import `Iid` from the generated package or `@type-bridge/node`. A row's `.iid`
property returns a retained `Iid` object; repeated getters return the same
object. Use `iid.toString()` for text and `iid.equals(other)` for value
equality. The manager, filter, query and builder IID arguments are removed
with those surfaces (see
[TypeScript plans as step values](#typescript-plans-as-step-values)).
Use `Person.where(Person.iid.eq(iid))` to match by IID.

## Single-item manager write results

In the Rust manager API, single-item `insert`, `put`, `update`, and
`delete_returning` calls return `WriteResult`, including calls made in an
explicit transaction. The result reports every root thing answered by
TypeDB, in answer order:

- `count`: the number of root things written;
- `items`: all hydrated root things;
- `item`: the single thing when `count == 1`, otherwise `None` / `null`.

Dynamic relation lookups using non-key fields can match two players and insert
two relations. Both appear in `items`; the call does not choose one or reject the
answer. Generated references remain key-only and cannot fan out by construction,
but use the same result shape. Repeated references to the same player follow
TypeQL behavior. A missing reference matches nothing: the write returns
`count == 0` and stores nothing.
No strict mode or additional pre-flight guard is added. The `_many` methods
return a `BatchWriteResult` whose `items` list every written model.

Python applications receive models directly from [generated model steps](#python-generated-model-steps).

TypeScript has no managers: a step write answers its models directly (see
[TypeScript plans as step values](#typescript-plans-as-step-values)).
A Rust insert answers `Vec<Item>`; `.one()` gives the model
(`let item: Item = db.write(Item::insert(..).one()).await?`).

## Match relation players by key

An insert or put takes a player model with one usable key. A model
read earlier uses the same lookup as a new model. Check for key reuse
if your application needs a particular stored player. In that case,
pass an explicit binding with an IID condition. A missing key match
writes no relation for that row. To require one result, use `one`.
Existing explicit bindings keep their meaning.

For Python dictionaries and full Pydantic documents, include
`"$type"` on players in a role that admits multiple types. Use the
concrete schema label, for example `"book"`. Regenerate these documents
from the original models when possible. Preserve the label when saving
or editing the document.

Regenerate the models for [compact relation JSON](models.md#player-keys-in-a-relation-write).
Use the matching C runtime for the new `type_bridge_plan_step_record_json`
entry point.

## Check selected values for absence

Regenerate Python and TypeScript models. Check an optional field or a
scalar function result for `None` or `null` before reading it. For example,
`select(person.identifier, person.nickname)` keeps a required identifier
and allows a missing nickname. A length or arithmetic expression using
an optional value can be missing too.

In Python a scan has the same field types as a key lookup. Replace
`Many[Stock]` with `Stock` for a required stock field. Use `Many[Tag]`
for a zero or more tag field and `RequiredMany[Tag]` for one or more.
Loaded model lists keep their existing shape.

## Match a type and its subtypes

A plain `put` matches the stored pattern on the named model or any
subtype. Suppose `Employee` extends `Person` and inherits its `code`
key. If employee `E1` already exists, `Person.put(code="E1")` returns
that employee with the same IID and its employee fields. It leaves
the stored values alone. On a miss, the put creates a `Person`.

Use the exact form for TypeQL `isa!`. In this example
`Person.put_exact(code="E1")` attempts to insert a `Person` and the
shared key refuses it. With no key, an exact put can create a separate
parent alongside the child. Check the entire put pattern. A different
value on a non-key field can also cause a miss and a key conflict.

| Operation | Python | TypeScript | Rust | Generated C suffix |
| --- | --- | --- | --- | --- |
| Key lookup | `get` / `get_exact` | `get` / `getExact` | `get` / `get_exact` | `_get` / `_get_exact` |
| Match before insert | `put` / `put_exact` | `put` / `putExact` | `put` / `put_exact` | `_put` / `_put_exact` |
| Put a list | `put` / `put_exact` | `put` / `putExact` | `put_many` / `put_exact_many` | `_put_many` / `_put_exact_many` |
| Type test on a binding | `is_` / `is_exact` | `is` / `isExact` | `is::<T>` / `is_exact::<T>` | `type_bridge_plan_step_is` with `subtypes` set to 1 / 0 |

The first spelling includes subtypes. The second requires the concrete
type. Use a keyed lookup only on a model with one eligible key. A
`datetime-tz` field can compare equal across zones. Filter it with a
field comparison on `all()` or `exact()` where available.

Regenerate C packages even if you generated them from an earlier 3.0
checkout. Old `models.h` files call the key lookup with one argument
missing. Rebuild callers with the matching runtime and headers. If calling
`type_bridge_plan_step_thing_key` directly, pass the match mode after
the builder, as for `type_bridge_plan_step_thing`. Pass
`TYPE_BRIDGE_PLAN_STEP_SUBTYPES` for `isa` or `TYPE_BRIDGE_PLAN_STEP_EXACT`
for `isa!`. Generated `_get` and `_get_exact` pass the mode for you.

Regenerate packages and check member names that collide with the new
methods. A Rust parent `put` now returns the same family as `get`.
Pattern-match the concrete variant, or choose `put_exact` for the
parent row type. In a saved plan, a `put` without `include_subtypes`
still matches exactly. New plain puts require `query.write.put-subtypes`.

## Keyless put

A standalone Rust step `Model::put(..)` returns all matching models in a
vector. In TypeScript, `db.write(Model.put(row))` also returns all matching
models. A step put of a list of rows runs every row as TypeDB does, in the
rows' order, and returns a flat list of the models TypeDB answers for its
rows.

The rest of this section describes the legacy manager's writes. Manager
`put` on a model without a key is TypeQL `put` of the whole given
pattern: every supplied field value and, for relations, every supplied role
player.

- It matches on the given values only. An existing instance with more values
  or players than the input still matches and is returned as stored.
- It never updates. If no instance matches the whole pattern, the whole
  pattern is inserted.
- It matches the exact model type. The manager hydrates one exact model, so an
  instance of a subtype is not matched and a new instance of the model is
  inserted.
- If the pattern matches more than one existing instance, for example
  duplicates left by earlier inserts, the put inserts nothing and answers
  every instance it matched, as TypeQL `put` does.
- The manager's `put_many` answers as sequential single-row puts in row order, in one
  transaction with one commit. Identical rows return the same instance. A
  row that matches several instances answers all of them in its place.
- Rows of one shape (the same fields and player references) share one put
  statement. A row that may match an earlier row's instance (equal values, or
  a subset of its fields and players) runs in a later statement, so it sees
  that instance. A call of distinct rows is one statement.
- Through the proxy one call holds at most 64 statements, one staged plan
  each; a call that needs more, such as 65 identical rows, is refused with
  `query_remote_plan_limit` before anything runs. A direct call is bounded by
  its effective resource limits; a caller-set `statements` limit is charged
  with the statements the call needs, before anything runs. Split larger
  inputs into several calls; each call commits on its own.
- A row too large for one plan is refused with the plan's limit diagnostic;
  a keyless put pattern is never split.
- TypeQL `put` does not guard against concurrent writers. Two transactions can
  each insert the same pattern; declare `@key` or `@unique` on a field when
  duplicates must be refused at commit.

Previously, single keyless `put` and Rust keyless `put_many` inserted a new
instance on every call, and Python, Node and C keyless `put_many` failed with
`put_requires_projected_key`. Code that relied on repeated `put` calls creating
separate instances must call `insert` instead. Keyed `put` is unchanged.

## ORM schema sync

Rust `SchemaManager` no longer defines schema from models. `sync_schema`,
`register_entity`, `register_relation`, `schema_info`, `generate_schema` and
`has_existing_schema` are removed; `SchemaManager::new` and the read-only
`introspect` remain. `SchemaError::Sync` is removed; exhaustive matches drop
that arm. Python and Node already had no sync.

Declare the schema in Split-YAML and apply it with a migration (see
[Schema workflows](schema-workflows.md)):

```bash
type-bridge migration make --name initial
type-bridge migration apply --environment <env>
```

The guard functions `require_legacy_writer_open` and
`require_legacy_writer_open_in_transaction` existed only for sync and are
removed. Importing a 2.x database leaves its cutover rows in place, so
released 2.x writers stay fenced. Custom backends drop their
`TransactionOps::schema_snapshot` override.

## Core manager construction

Construct core query builders through a registry-backed manager's `.query()`.
The database-only `EntityQuery::new` and `RelationQuery::new` constructors are
removed. Use `.group_by()` on those queries instead of
`GroupByEntityQuery::new` or `GroupByRelationQuery::new`.

Core descriptor managers require registry authority. Replace
`DynamicEntityManager::new` / `new_canonical` and
`DynamicRelationManager::new` / `new_canonical` with `::from_registry`.
Replace their `with_transaction` / `with_canonical_transaction` constructors
with `::with_registry_transaction`. Use `literal_values()` when the owning
provider requires literal transport.

The generic core `EntityManager<T>::new` and `RelationManager<R>::new`
constructors are replaced by `::from_registry` too. Their single writes and
the dynamic managers' single writes return `WriteResult`, including exact
put/update forms and returning deletes. Generic results contain hydrated models;
dynamic results contain hydrated rows. The many-result methods retain their
list contracts.

## Fetching relation players in a plan

Earlier 3.0 previews accepted `(role, required)` in Python and
`DocumentRole` in Rust. Pass the roles directly. To require a buyer while
keeping purchases that have no item, match the buyer before the fetch.
In the Rust core, pass a `Vec<RoleId>` to `PlanBuilder::fetch`.

```rust
use type_bridge_contract::id::{RoleId, TypeId, TypeKind};
use type_bridge_contract::query_plan::PlanBuilder;

let mut plan = PlanBuilder::new();
let purchase = plan.exact(TypeId::new(TypeKind::Relation, "purchase")?);
let buyer = plan.exact(TypeId::new(TypeKind::Entity, "account")?);
let buyer_role = RoleId::new("purchase", "buyer")?;
let item_role = RoleId::new("purchase", "item")?;
plan.links(purchase, buyer_role.clone(), buyer);
plan.fetch(purchase, vec![buyer_role, item_role]);
```

Omit `links` to keep purchases without a buyer. An explicit match can
produce one row per matching player. If two buyers match, each row
contains the complete list of buyers. Use an explicit `select` and
`distinct` when you want one result per purchase. In a conditional
write, match any required players before the mutation.

Raw documents now contain `_role_0_players` and `_role_1_players` in
this example. Each entry has `_iid`, `_type` and `attributes`. A missing
item gives `"_role_1_players": []`. Replace reads of `_role_N_iid`,
`_role_N_type` and `_role_N_attributes` with iteration over the list.
Generated models keep their declared role fields. Repeated input rows
now yield repeated models in the same order.

Rebuild saved plans and regenerate schema packages. Upgrade clients and
proxies together. Fetching roles requires `query.fetch.role-lists`.
The wire format takes role IDs directly and rejects the former `required`
and `collect` wrappers.

## Native plan execution replaces V1/V2

| Removed surface | Replacement |
| --- | --- |
| Rust V1/V2 `QueryPlan`, `QueryInvocation`, `QueryOperation`, legacy decoders and fingerprints | Native `query_plan::QueryPlan`, `PlanSpec`, `Operation`, `decode_query_plan`, and the native plan fingerprint |
| Rust `ModelQueryV2`, `QueryPlanV2Compatibility`, and the V2 model wrapper types | Generated model queries lowered directly to native plans |
| Rust `query_remote_v2` requests, responses, failures, limits and decoders | `query_remote` staged requests/replies; shared limits live in `query_model_limits` |
| `ValidatedQuery`, `validate_query_plan`, `validate_query_local_function` | Native plan construction performs validation |
| ORM `query_v2`, `query_v2_builder`, `query_v2_prepared`, `query_v2_remote` and the old integration adapter | Native builders, `plan_explain::explain`, and staged execution |
| `ProxyHttpClient` / `ProxyHttpTransport` `capabilities` and `exchange` | `staged_capabilities` and `exchange_staged` |
| Python `type_bridge.query_v2`, Node `@type-bridge/node/query-v2` | Python model bindings and `plan` from the generated package root. For Node, use step values from the generated package (see [TypeScript plans as step values](#typescript-plans-as-step-values)) |
| `AuthoredQueryPlan`, `AuthoredQueryInvocation`, `PendingQueryV2Remote`, `QueryV2RemoteLimits` | Rust: a built native `Plan`, staged pending answers and transaction resource limits. Python and Node: generated model steps run with `read` and `write` |
| Python `query_v2_execute_local`, `query_v2_remote_capabilities`, `query_v2_prepare_remote` | Generated model steps run with `db.read` and `db.write` on a direct or proxy connection |
| Node `queryV2ExecuteLocal`, `queryV2RemoteCapabilities`, `queryV2PrepareRemote` | `read` and `write` of step values on a `Database` or `ProxyConnection` |
| Rust `QueryAuthority::from_declared_bytes_query_only` | `QueryAuthority::from_declared_bytes` plus native staged execution |
| Native Python `PlanAuthority.query_only`, `plan_query_only_authority` | `type_bridge_core.PlanAuthority(...)` for native consumers. Generated applications use model steps. |
| Node `PlanAuthority.queryOnly`, `planQueryOnlyAuthority` | The generated package's embedded authority, used by its step values |

### Python imports and raw query answers

Import generated models and step operators from the package root. The
step plan annotation is `type_bridge.steps.Plan[T]`. Driver types such as
`TypeDB`, `Credentials` and `TransactionType` live in
`type_bridge.typedb_driver`. Raw query answers are `dict[str, JsonValue]`.
Import `JsonValue` from `type_bridge_core` and narrow nested values as needed.

V1/V2 plan bytes and envelopes are no longer accepted. Rebuild plans through
the native builder and regenerate schema packages. Native plan inputs are part
of the built program; there is no separate legacy invocation object.

## Python proxy connections

Use `connect_proxy(endpoint)` from the generated package. Fire steps with
`db.read(...)` and `db.write(...)`. Catch `type_bridge.TypeBridgeError` and
inspect its `code`; commit errors also carry structured failure details.

## Rust proxy names

Replace `RemoteDatabase`, `RemoteQueryTransport`, `RemoteConnectionOptions`,
and `RemoteQueryLimits` with `ProxyDatabase`, `ProxyExchange`,
`ProxyConnectionPolicy`, and `QueryExecutionResourceLimits`. Caller-owned
transports implement `ProxyExchange` directly.

## Node query facade

Replace package-root `TypedQuery`, `TypedGroupByQuery`, `QueryExpr`, and `agg`
with your generated package's step values (see
[TypeScript plans as step values](#typescript-plans-as-step-values)). Use
field conditions, `sort`, `groupBy` and the aggregates `count`, `sum`, `min`,
`max`, `mean`, `median` and `std` instead of `ComparisonExpr`, `BooleanExpr`,
`NotExpr`, `SortExpr`, `AggregateSpec`, and `QueryGroupField`. Catch
`TypeBridgeError` and read its `code` instead of the removed
`TypedQueryError`.

## Node host-exchange connections

`ExchangeConnection` is removed, so a TypeScript program no longer carries
its own transport to the query route. Connect with your generated package's
`connectProxy(endpoint, options)` instead. Put credentials and routing
headers in `headers`, and pass a provisioned advertisement as
`advertisement`. The proxy connection reads and writes plans like a direct
`Database`.

Replace `new QuerySession(new ExchangeConnection(advertisement, exchange))` with
the generated proxy connection.

```ts
const proxy = await connectProxy("https://bridge.example", {
  headers: [["Authorization", `Bearer ${token}`]],
  advertisement,
});
const people = await proxy.read(Person.all().limit(10));
```

## TypeScript plans as step values

TypeScript replaces its managers, query session, plan recording and staged
transactions with step values. A generated model is a value that builds plans
and a type, the row a read answers; a connection's `read` and `write` fire a
plan, or a block of staged plans, and resolve to the results. Regenerate the
package, then import models, step functions, `connectProxy`, `Iid` and the
limit classes from it, and `Database` and the error classes from
`@type-bridge/node`. See the [TypeScript guide](typescript.md) for the whole
surface.

Replace `Person.manager(db).filter(...).all()` with a read. Replace
`manager.update(iid, model)` with a field assignment. Use
`Person.where(Person.iid.eq(iid)).set({ age: 37n })` for an IID or
`Person.get("ada").set({ age: 37n })` for a key.
Fire a purchase plan with `db.write`, which owns the transaction.

```ts
const adults = await db.read(Person.where(Person.age.ge(18n)).limit(100)); // Person[]
await db.write(Person.get("ada").set({ age: 37n })); // Person[]
const line = await db.write(purchase); // a plan(...) value; null wrote nothing
```

| Removed TypeScript surface | Step values |
| --- | --- |
| `Item.manager(db).insert(item)` / `.put(item)` | `await db.write(Item.insert({ .. }))` / `Item.put({ .. })` with plain field values |
| `insertMany` / `putMany`, `Item.insertMany(rows)` | `await db.write(Item.insert(rows))` / `Item.put(rows)` on concrete entities with only single-valued fields |
| `manager.filter({ sku }).all()` / `.first()` / `.count()` / `.exists()`, `manager.where(field, "eq", value)` | `db.read(Item.where(Item.sku.eq(..)).limit(n))`, `.first()`, `.count()`, `.exists()`; `Item.get(key)` for a key |
| `manager.getByIid(iid)`, `Item.byIid(iid)`, `filter({ iid })` | `await db.read(Item.where(Item.iid.eq(iid)).first())` |
| `filter(..).update(model)`, `update(iid, model)`, `updateMany` | `binding.set({ .. })`, answering the written models |
| `delete`, `deleteMany`, `deleteReturning`, `deleteManyReturning` | `binding.delete()`, answering the deleted models; `.count()` for the number |
| `handle.unset(field)` | `binding.set({ field: null })` for an optional field |
| `query(db)`, `new QuerySession(db)`, `session.exact/subtypes/var/match`, `.where`, `.rows({ limit })`, `.first/one/count/exists` | `Item.exact()` for an exact match, `Item.where(..)` / `Item.all()` to include subtypes, `select(a, b)`, `.limit(n)`, `.first()`, `.one()`, `.count()`, `.exists()` |
| `.allowCrossJoin(a, b)` | `cross(a, b)` |
| `.pageBy(..)`, `countBy`, `existsBy` | `.sort(..).offset(n).limit(n)` and the same binding's `.count()`, in one `db.read((tx) => [..])` |
| `.groupBy(..)`, `reduce` with `count(binding)`, `sum`, ... | `.groupBy(Item.price).reduce(count(), ..)`, `.reduce(count(), sum(Item.stock))` |
| `queryNamed({ .. })`, `binding.collect()` | Tuples from `select(..)`; `select(owner, collect(binding))` returns an array for each owner |
| `Plan.build((p) => ..)`, `Plan.builder()`, `PlanBuilder`, `Item.match/subtypes`, handles, `handle.set/link/unlink/delete/deleteReturning`, `p.returning/count/exists/require` | `Item.get(key)` / `Item.where(..)`, `binding.set/link/unlink/delete`, `plan(..)`, `select(..)` |
| `Plan.template()`, `plan.bind(rows)` | A function returning a plan |
| Manager `explain.*`, query `explain`, `Plan.explainProgram()` | `plan.explain()`; `String(plan.explain())` for the statements |
| `plan.canonicalBytes()` | `plan.planBytes()`, one canonical plan per element in execution order |
| `db.stagedTransaction()`, `proxy.transaction()`, `tx.stage(plan)`, `await tx.commit()`, `Pending`, `pending.result()`, `Matched`, `StagedTransaction` | `const [a, b] = await db.write((tx) => [tx.stage(p), tx.stage(q)])`; `.count()` for a number of written things |
| `db.transaction(kind)`, `TransactionContext`, managers on a transaction | A `read` or `write` block; raw TypeQL keeps `db.rawTransaction(kind)` |
| Session and transaction `timeoutMilliseconds`, `resources` and `cancellation` options | `db.withLimits(new QueryExecutionResourceLimits({ .. }))`, `proxy.withLimits(..)`; `db.withCancellation(token)`, `proxy.withCancellation(token)` |
| `integer64`, `double64`, `decimal`, `date`, `datetime`, `datetimetz`, `duration`, `boolean`, `string`, `integer64FromNumberUnsafe`, `AttributeValue` | Plain values typed by the field: a `bigint` for an integer, a `number` for a double, a `string` for a decimal or duration, a `Date` or canonical text for a temporal |
| `ExchangeConnection` | `connectProxy(endpoint, { headers, advertisement })`; see [Node host-exchange connections](#node-host-exchange-connections) |
| Generated schema functions taking a session | Call the generated function in `select(..)` for a single required scalar result; pass bindings for model parameters |
| Imports from `@type-bridge/node/runtime-projection` or `@type-bridge/node/steps` | The generated package (`ProxyConnection`, `QueryLimits`, `QueryExecutionResourceLimits`, `QueryCancellation`), or the `@type-bridge/node` root (`plan`, `select`, the aggregates) |

Behavior that changes with the move:

- `where` and `all` match the model and its subtypes (TypeQL `isa`); a 2.x
  manager of a concrete model matched the exact type.
- A write answers models, not a `WriteResult` or `Matched`: an insert, a
  `set` or a `delete` answers the list of models it wrote, and
  `plan(..).first()` its model or `null` when the plan matched nothing. Counts are
  `bigint`.
- `withLimits` returns a cheap handle over the same connection whose `read`
  and `write` run under the given limits. Limits only tighten: a value looser
  than the handle's own (the connection's policy or the defaults) is clamped
  to it. `withCancellation(token)` derives a handle whose `read` and `write`
  a `QueryCancellation` interrupts.
- In a migration callback, `tx.read` and `tx.write` take a step plan or
  a synchronous block of staged plans. Use `tx.executeQuery` for raw TypeQL.
  The migration owns the transaction and commits or rolls it back.

## Python canonical filter mutations

Replace a filtered update with `db.write(Employee.where(predicate).set(n=3))`.
Use `db.write(Employee.where(predicate).delete())` for pre-delete snapshots
or append `.count()` to the delete step to return only the count.

Rust raw TypeQL uses `db.execute_query(text, kind)` or
`db.raw_transaction(kind).await?` followed by `tx.execute_query(text)`.
Typed staged `Transaction::query()` stays unchanged. Proxy raw contexts accept
one query and commit writes on the host; use a typed staged transaction when
several operations must commit together through a proxy.

Python `Database.execute_query(text, transaction_type)` now returns the complete
TypeDB HTTP query-answer dictionary, including `answerType`, `queryType` and
`answers`, instead of flattening answers into a list. It sends schema text
without the old annotation gate. For multiple direct raw statements use
`with db.raw_transaction("write") as tx: ...` and `tx.execute_query(text)`;
clean exit commits, exceptions close without committing, and explicit rollback
prevents an automatic commit. `commit_on_exit=False` leaves completion explicit.
A caught direct query error allows continuation while the provider transaction
remains open. When the provider has closed it, later queries raise
`raw_transaction_failed` and commit raises it as `CommitRejected`; earlier
writes cannot commit.
Proxy raw contexts accept one query and cannot roll back a committed write.

Node raw TypeQL uses `await db.executeQuery(text, kind)` or
`await db.rawTransaction(kind)` followed by `await tx.executeQuery(text)`.
The complete provider answer preserves integer tokens outside JavaScript's
safe range as `bigint`; safe integers and doubles remain `number`. Direct raw
transactions support multiple queries and atomic rollback. Proxy contexts
accept one query, commit writes on the host, and refuse a second query or
rollback of a committed write. Close raw contexts in `finally` blocks.

Python `Database.execute_with_rows`, `TransactionContext.execute`,
`TransactionContext.execute_with_rows`, and `context.transaction.execute` are
removed. Use `Database.execute_query` or an explicit `raw_transaction` context
with `execute_query`; the answer is the complete provider dictionary. For
batches, use the generated list form for entities with scalar ownerships.

Node `TransactionContext.query` (native `queryJson`) is removed. Use
`Database.executeQuery` or `rawTransaction` and its `executeQuery`; typed
reads and writes use step values.

## C ABI 3.0 package and database names

The C ABI of 3.0 is 3.0.0, numbered like the product. It is a breaking ABI
line: packages and consumers built for ABI 1.x (the 2.3.x releases, including
ABI 1.7 projections) or for the unreleased ABI 2.0 of earlier 3.0 sources
upgrade the same way. Regenerate every C package with the 3.0 generator,
which regenerates its embedded projection resources, and rebuild every
consumer against the ABI 3.0 runtime archive
(`type-bridge-c-runtime-3.0.0-rc0-abi-3.0-x86_64-unknown-linux-gnu.tar.gz`) with
the exact package dependency:

```cmake
find_package(TypeBridge 3.0.0 EXACT CONFIG REQUIRED)
```

```text
Requires: type-bridge = 3.0.0
```

A runtime serves packages of its own ABI major up to its own minor. It refuses
a package generated for another major or a newer minor before any I/O with
`TYPE_BRIDGE_STATUS_UNSUPPORTED` and `c_schema_descriptor_abi_unsupported`.
Its admission cause names both versions, for example `C schema descriptor
targets ABI 2.0, but this runtime implements ABI 3.0; regenerate the schema
package`, with `descriptor_abi` and `runtime_abi` details.
`type_bridge_c_abi_major()` and `type_bridge_c_abi_minor()` report 3 and 0;
`type_bridge_runtime_version()` still reports the product version.

Regenerated packages and the runtime use these names without a version
suffix; argument layouts and descriptor version values stay the same.

| Previous name | ABI 3.0 name |
| --- | --- |
| `type_bridge_schema_package_open_v2` | `type_bridge_schema_package_open` |
| `type_bridge_schema_package_open_chunked_v2` | `type_bridge_schema_package_open_chunked` |
| `type_bridge_database_config_validate_v2` | `type_bridge_database_config_validate` |
| `type_bridge_database_open_v2` | `type_bridge_database_open` |
| `type_bridge_database_open_with_query_limits_v2` | `type_bridge_database_open_with_query_limits` |
| `type_bridge_database_config_v2_t` | `type_bridge_database_config_t` |
| `TYPE_BRIDGE_DATABASE_CONFIG_V2_VERSION` | `TYPE_BRIDGE_DATABASE_CONFIG_VERSION` |
| `*_schema_package_open_v2` | `*_schema_package_open` |

The V1 `type_bridge_database_config_v1_t` and `type_bridge_database_open_v1`
are removed. Initialize `type_bridge_database_config_t` to zero, set
`struct_size = sizeof(config)` and
`version = TYPE_BRIDGE_DATABASE_CONFIG_VERSION` (layout value `2`), and call
`type_bridge_database_open(runtime, package, &config, NULL, &database, &diagnostics)`. Copy the old
`address`, `database`, `username`, `password`, and `http_port` fields unchanged;
retain `tls_mode` as `TYPE_BRIDGE_TLS_DISABLED` or
`TYPE_BRIDGE_TLS_NATIVE_ROOTS`. Keep `custom_root_ca_pem` empty for these modes
and reserved words zero. All-zero `connection_limits` and `answer_limits`
select the shared direct defaults; partially initialized policy descriptors
are rejected. Custom-root TLS uses `TYPE_BRIDGE_TLS_CUSTOM_ROOT_CA` and the PEM
byte view. The current open call returns execution diagnostics: release them
with `type_bridge_execution_diagnostics_close`.

The old generic-diagnostics `type_bridge_schema_package_open_v1` and
`type_bridge_schema_package_open_chunked_v1` are removed. Use the current
unsuffixed openers with `type_bridge_execution_diagnostics_t **` as the final
argument. Generated `*_schema_package_open` likewise has one signature with
execution diagnostics. Both runtime `type_bridge_migration_catalog_open` and
generated `*_migration_catalog_open` now use that same diagnostic output type.
Release these outputs with `type_bridge_execution_diagnostics_close` instead of
`type_bridge_diagnostics_close`.

Admission failures retain the underlying structured diagnostics in detail kind
`TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_DETAIL_ADMISSION_CAUSE` (`16`), with key
`admission_cause`. Its `primary` byte view is the exact canonical JSON array of
original diagnostic objects, including code, message, path and details. Read
it with `type_bridge_execution_diagnostics_detail_get_v1` while the execution
diagnostics owner is live. The enclosing typed admission code is retained.

ABI 3.0 removes the eager C read and write transaction functions,
including their `_v2` forms. Open a transaction with
`type_bridge_database_transaction` and stage the statements as described
in [C statements of steps](#c-statements-of-steps).

## C CRUD policy arguments

ABI 3.0 removes the C entity and relation CRUD calls, their `_v2` forms and
the generated `{model}_{target}_{operation}` wrappers. Write them as
statements of steps; see [C statements of steps](#c-statements-of-steps).

## C statements of steps

In ABI 3.0 a C program writes statements of steps on a plan object, through
the generated package's `static inline` wrappers, and fires each statement
on a database, a proxy connection or a staged transaction; see the
[C guide](c.md#write-statements-as-steps). The 2.x surfaces leave the ABI:
managers and manager filters, exact CRUD, projected batches, eager read and
write transactions, the query session (including the caller-owned remote
exchange), the plan recording, built plans and their answer cursors, and
per-transaction options. `type_bridge.h` declares 419 functions and the
runtime exports exactly those. Regenerate C packages to load unordered
many-valued fields through `<model>_values_from_json`. The returned arrays,
strings and vector contents borrow from the record until it is closed.
The five `type_bridge_record_json_*_sequence` readers require the matching
runtime.
Call `type_bridge_plan_step_distinct` on a selection to write once
per distinct combination of its columns. In Python and TypeScript,
use `select(drink).distinct()`. Rust accepts a single model in
`select((&drink,)).distinct()`. Place that step between the match and
the write. See [the example](shop-queries.md#one-write-per-drink).

| Before | After |
| --- | --- |
| `<m>_database_insert(db, ..)`, `*_manager_insert` / `_put` | `<m>_insert(p, &(<m>_values_t){..}, &step, NULL)` (or `<m>_put`), then `type_bridge_database_write(db, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &rows, &diagnostics)` |
| `manager_filter_*` with `*_manager_all` / `_first` / `_count` / `_exists` | `<m>_all` or `<m>_get`, `<m>_where`, `<m>_rows`, then `type_bridge_database_read(.., ROWS / FIRST / COUNT / EXISTS, ..)` |
| `*_manager_update`, `_delete`, `_delete_returning`, `_delete_many_returning` | `<m>_set`, `<m>_delete`; they answer the models they wrote, `COUNT` the number only |
| `<m>_match(p, key, &h)`, `_match_by` | `<m>_get` for an eligible key, or `<m>_all` followed by `<m>_where` |
| `<m>_subtypes`, `<m>_subtypes_by` | `<m>_all` includes descendants by default. Use `<m>_exact` for a concrete model with subtypes. |
| `<m>_link`, `<m>_unlink` with `<m>_link_t` | `<rel>_link_<role>`, `<rel>_unlink_<role>`: one player in one role per step |
| A `<player>_handle_t` for a role whose one concrete player has an abstract ancestor whose concrete subtypes all play the role, in `<rel>_link_t`, `<rel>_values_t` or a link call: `.member = person` | The role's union `<rel>_plan_<role>_player_t`, as for a role with several players: `.member = {.person = person}`, or `{.actor = actor}` for the ancestor's binding |
| Query session and `query_*` calls, generated `<pkg>_query_*` | steps on a plan: `type_bridge_plan_step_select`, `_sort` / `_offset` / `_limit`, `_reduce`, `<rel>_links_<role>` |
| Allowing a cross join in a query session | `type_bridge_plan_step_cross` |
| page and total | the same steps with `_sort`, `_offset`, `_limit`, and with `COUNT`, staged in one read transaction |
| `staged_transaction_stage_selection` with `pending_plan_result` and `<m>_result_at` | `type_bridge_staged_transaction_stage_step(tx, p, steps, n, result, &staged, &d)`, commit, `type_bridge_staged_step_rows` and `<m>_at` |
| Explaining a plan or program, `*_manager_explain_*`, `*_query_explain` | `type_bridge_plan_step_explain(p, steps, n, result, &bytes, &d)` returns UTF-8 statement text. Remove any JSON decoding of these bytes. |
| Reading canonical plan bytes | `type_bridge_plan_step_plan_bytes(p, steps, n, result, &bytes, &d)` returns one plan's canonical JSON per line, each line ending in a newline. |
| `read_transaction_open`, `write_transaction_open` / `_commit` | `type_bridge_database_transaction`, `stage_step`, commit |
| `*_transaction_with_options` | the connection's `answer_limits` (`timeout_milliseconds`, `collect_phase_timestamps`), or a handle from `type_bridge_database_with_limits` / `type_bridge_proxy_connection_with_limits` |
| Plan recording calls, `type_bridge_plan_<domain>_field`, `type_bridge_plan_t` | the generated wrappers |

Also changed:

- Conditions are `tb_cond_t` throughout: `type_bridge_plan_step_has`, `_is`,
  `_links`, `_not`, `_any`, `_all` and `_reachable` return one, and
  `_thing_and` takes one.
- `<rel>_links_<role>` also takes an abstract model's handle when any of its
  concrete subtypes plays the role, as TypeDB narrows it to those. Where that
  admits more models than a write, the condition takes
  `<rel>_plan_<role>_match_t`.
- A per-call `cancellation` argument becomes a handle from
  `type_bridge_database_with_cancellation` /
  `type_bridge_proxy_connection_with_cancellation`, whose statements and
  transactions stop when the cancellation is requested.
- A handle derived with `*_with_limits` runs its statements and
  transactions under limits clamped, dimension by dimension, to its
  parent's; it never widens them.
- `TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT` leaves the statement
  ceiling unset (`TYPE_BRIDGE_QUERY_STATEMENTS_UNSET`), as an omitted
  ceiling is in the other SDKs: a read of a relation with its players runs
  on limits started from it. To keep a ceiling of three, set `statements`
  to `TYPE_BRIDGE_QUERY_DEFAULT_STATEMENTS`; zero stays a zero ceiling.
- Schema tokens are header-local `static const` values: each translation
  unit holds its own copy, and the runtime compares them by content. Take a
  token's address only to pass it to the runtime.
- `<m>_at` and `<m>_collect_at` borrow the selected model's nominal view.
  Read a subtype from `view->value.<child>` when `view->kind` equals the
  child's model token ordinal. An absent optional model reads as NULL.
  Use `type_bridge_rows_result_absent` for nullable scalar cells.
- Pass an array of `<m>_values_t` to `<m>_insert_many` or `<m>_put_many`
  for a bulk statement on an entity with only scalar ownerships.
- Replace `type_bridge_plan_step_unset` with `tb_<domain>_none()` in
  `<m>_set_t`. A write can end with `type_bridge_plan_step_select` to
  return several model columns.
- The ABI 1.6 retention rule, under which every ABI 1.6 export stayed in 3.0
  under its 3.0 name, no longer holds: each 1.6 export is now either kept or
  among the removed surfaces.

Regenerate C packages and rebuild callers against `type_bridge.h`.
Generated `models.h` always declares step statements. The runtime and
generated packages no longer include a compatibility header, and there
is no Cargo feature or preprocessor switch to enable the 2.x calls.

## Removed Rust compatibility helpers

`Transaction` now refers to the staged transaction at the ORM session/root;
the Rust SDK's transactions are `type_bridge::step::Transaction`. Code using the old eager ORM alias must name `OwnedTransaction`.
Checked schema generation returns `Result` instead of silently returning an
empty string on invalid input. Select the semantic profile explicitly when
constructing a schema-lowering binding or validating a migration server.

| Removed Rust API | Replacement |
| --- | --- |
| `DirectTls` | TlsPolicy |
| `MAX_QUERY_ITEMS` | DEFAULT_PROXY_QUERY_ITEMS |
| `MAX_QUERY_BYTES` | DEFAULT_PROXY_QUERY_BYTES |
| `MAX_QUERY_GRAPH_NODES` | DEFAULT_PROXY_QUERY_GRAPH_NODES |
| `MAX_QUERY_ATTRIBUTE_VALUES` | DEFAULT_PROXY_QUERY_ATTRIBUTE_VALUES |
| `MAX_QUERY_COLLECTION_MEMBERS` | DEFAULT_PROXY_QUERY_COLLECTION_MEMBERS |
| `MAX_QUERY_ROLE_PLAYERS` | DEFAULT_PROXY_QUERY_ROLE_PLAYERS |
| `type_bridge_orm::Transaction; type_bridge_orm::session::Transaction (eager alias)` | OwnedTransaction for eager calls; Transaction now stages plans |
| `SchemaLoweringProfileFingerprint::compute(bytes)` | compute_for_profile(profile, bytes) |
| `SchemaLoweringBinding::current(capabilities)` | for_semantic_profile(profile, capabilities) or for_context(context) |
| `require_supported_migration_server(database)` | require_supported_migration_server_for_profile(database, profile) |
| `generate_define_block(info)` | try_generate_define_block(info), handling its Result |
| `card_annotation(min, max)` | checked tql::schema_card plus render_schema_annotations |
| `attribute_definition(attribute)` | attribute_node(attribute, true) plus tql::render_schema_definition |
| `attribute_constraint_definition(attribute)` | attribute_node(attribute, false) plus tql::render_schema_definition |

The backend hook `DriverBackend::open_schema_fenced_read_transaction` and its
`SchemaFencedReadTransaction::{new, into_parts}` wrapper are removed. Implement
`DriverBackend::open_with_options` with Write transactions that exclude schema
commits and enforce the deadline while opening and throughout their lifetime.
The existing database fenced-read entry point exports the schema while holding
that transaction, closes it on export failure, and never commits it.


Python replacements are listed under [generated model steps](#python-generated-model-steps).
Use these replacements for the TypeScript query aliases:

| Removed generated API | Replacement |
| --- | --- |
| `RemoteQuery` | A model binding or `select(...)` passed to `proxy.read` |
| `RemoteGroupedQuery` | `binding.groupBy(field).reduce(...)` passed to `proxy.read` |
| `RemoteQueryLimits` | `QueryExecutionResourceLimits` |
| `RemoteQuerySession` | Step values on the connection returned by `connectProxy` |
| TypeScript `RemoteQueryExchange` | `connectProxy(endpoint, { headers, advertisement })` |

In TypeScript pass limits to `withLimits` and rename `deadlineMs` to
`timeoutMilliseconds`. In Python pass
`QueryExecutionResourceLimits(timeout_milliseconds=...)` to `db.with_limits(...)`.


An explicit statement budget counts actual TypeDB statements across all
steps in the transaction. This includes plain counts, writes and each
fetch required to return models. Refusal rolls the whole transaction back. With a budget of one, an empty selection returns
an empty result. If the selected models require another statement, the read
fails with `statement_count_limit` after selection and before hydration.
When IID membership would exceed `predicate_nodes` or `predicate_depth`,
the executor splits the batch and charges each resulting statement.
An unset budget admits at most 4,096 statements, subject to enclosing limits.

The native Python package no longer exports the legacy `ValidationEngine`,
`ValueCoercer`, `coerce_value`, or `format_value` helpers. Its explicit
`__all__` excludes private binding seams. Generated values and plan builders
own validation and value conversion. Node removes the obsolete `FilterInput`,
`AggregateInput`, `AttributeInput`, and `RuntimeAttributeValue` root types.
The Rust ORM root no longer re-exports dynamic `Expr` or `EntityQuery`; use
generated managers and typed plans.
Runtime `ConnectOptions` and `SecureConnectOptions` are non-exhaustive. Create
them with `Default::default()` and assign public fields instead of constructing
struct literals, so later connection options can be added compatibly.

Legacy caller-owned query ASTs are removed. Build queries through generated
models and typed plan builders; raw TypeQL goes through the explicit raw
transaction API. Rust engine callers retain `QueryCompiler::compile_typed_*`
and `prepare_typed_*` for canonical typed operations.

| Removed API | Replacement |
| --- | --- |
| Rust `ast::{Value, LiteralValue, FunctionCallValue, ArithmeticValue, RolePlayer, Constraint, Pattern, Statement, Clause, LetAssignment, FetchItem, QueryNode, SortField, ReduceAssignment}` | Canonical typed query operations and plan builders |
| Rust `QueryCompiler::{compile, compile_node, compile_clause, compile_pattern, compile_statement, compile_constraint, compile_value, try_compile, try_compile_node}` | `compile_typed_*` / `prepare_typed_*` |
| Rust `query_parser::{parse_typeql_query, parse_typeql_query_checked, QueryParseError}` | Official TypeQL parsing for parser integrations; explicit raw transactions for execution |
| Python `QueryCompiler` (including `compile`, `compile_dicts`, `compile_node`, `compile_clause_body`, `parse` and private `_compile_query`, `_compile_batch`, `_compile_fetch_items`, `_compile_node`, `_compile_clause_body`) and `parse_typeql_query` | Generated model steps |
| Rust `ValidationEngine::{validate_pattern, validate_statement, validate_query}`; Python `ValidationEngine` and `_ArchivedTypeSchema.validate_query` | Typed query/plan validation; Rust identifier and custom entity-rule validation remain available |
| Rust `_parser::parse_typeql`, `_schema::TypeSchema::from_typeql`; Python `_ArchivedTypeSchema.from_typeql` | Split-YAML schema authority and checked schema adapters |
| Rust `AttributeValue::to_ast_value`, `Expr::to_patterns`, `Agg::to_reduce_assignment` | Pass values and expressions directly to native plan builders |

The Python wrappers for the removed AST vocabulary are also removed:
`LiteralValue`, `FunctionCallValue`, `ArithmeticValue`, `RolePlayer`, `IidConstraint`,
`HasConstraint`, `IsaConstraint`, `EntityPattern`, `RelationPattern`, `SubTypePattern`,
`AttributePattern`, `HasPattern`, `ValueComparisonPattern`, `NotPattern`, `OrPattern`,
`IidPattern`, `RawPattern`, `HasStatement`, `IsaStatement`, `RelationStatement`,
`DeleteThingStatement`, `RawStatement`, `MatchClause`, `MatchLetClause`, `LetAssignment`,
`InsertClause`, `DeleteClause`, `UpdateClause`, `FetchAttribute`, `FetchVariable`,
`FetchAttributeList`, `FetchFunction`, `FetchWildcard`, `FetchNestedWildcard`, `FetchClause`,
`AggregateExpr`, `ReduceAssignment`, `ReduceClause`.

The old generated-query `update_with(func)` and direct-driver
`type_bridge.session.Transaction` are gone. Use `binding.set(...)` and stage
statements in a `db.write()` block. Deprecated Rust `RemoteDatabase`,
`RemoteQueryTransport`, `RemoteConnectionOptions::{generated, new}` and
`RemoteQueryLimits` have also been removed. Their replacements are
`ProxyDatabase`, `ProxyExchange`, `ProxyConnectionPolicy` and
`QueryExecutionResourceLimits`, respectively.

## Complete breaking-change checklist

This checklist uses the same source as the 3.0 changelog so that removed names,
replacements and behavioral changes cannot drift between the two pages.

--8<-- "CHANGELOG.md:breaking-3-0"

## Contract imports

Use `type_bridge_contract::query_plan` for both plan vocabulary and builders;
use `type_bridge_contract::query_remote` for staged envelopes and signing.
`QueryPlanV3` becomes `QueryPlan`, and `StagedRequestV3`, `StagedAnswerV3`,
`StagedLimitsV3` and `StagedReplyV3` lose their `V3` suffix. The complete
old-to-new public-name table is included in the breaking-change inventory above.
These source renames do not change plan or envelope bytes.

## Server policy hooks

Import the router and staged executor from `transport::staged`. Rename
`on_v3_*` hooks to `on_*` and the `V3PolicyPlan`, `V3PolicyOutcome` and
`V3CommitOutcome` views to `PolicyPlan`, `PolicyOutcome` and `CommitOutcome`.
Remove `supports_v3` implementations and explicit coverage-check calls.
`request_context(metadata)` now returns the context directly; call
`begin_request` to run transport admission before handing a request to the executor.
The endpoint metadata key is `endpoint`, replacing `v3_endpoint`.

Removing `supports_v3` (formerly false by default) and `validate_v3_coverage`
removes the fail-closed opt-in check: every configured custom interceptor is
now applied to every request. Interceptor authors must check that their hooks
handle typed plans, raw requests and writes, enforce the intended authorization
for each, and explicitly reject unsupported operations; a missing hook override
no longer causes a coverage refusal.

## One error type

Python and TypeScript use `TypeBridgeError` for SDK diagnostics, and Rust
returns one `type_bridge::Error` (see [Rust](#rust) below), with
one category set and one code table shared by every SDK. Each error has
`category`, `code`, `message`, `path`, `details`, `failure` and
`retry_safe` (`retrySafe` in TypeScript); `str(error)` is
`"code: message"`. Each code has one category and a default text, from the
core table in `tests/contracts/error-codes.json`.

TypeScript throws `TypeError` for an ill-typed step, such as a class field
used on another model's binding.

The 13 categories are `invalid_input`, `invalid_plan`, `invalid_contract`,
`cardinality`, `unsupported_capability`, `stale_schema`, `resource_limit`,
`integrity`, `result_decode`, `provider`, `transaction`, `cancelled` and
`internal`. The separate SDK and query categories are gone: a refusal that
reported SDK category `invalid_input` with query category `cardinality`
now reports `cardinality`. `ErrorCategory` and `ErrorCode` are literal
unions, so a misspelled code fails the type checker.

A failed commit raises `CommitRejected` (nothing was stored),
`CommitConflict` (its subclass for a lost race) or `CommitOutcomeUnknown`
(the commit may have applied), all subclasses of `TypeBridgeError`, from
direct and proxy transactions alike. `retry_safe` moved from the failure
record to the error: it is false only for an unknown outcome.

A failed raw query raises `RawQueryError`, a `TypeBridgeError` whose
`message` is TypeDB's text, verbatim; `details` hold `status` and, for a
provider refusal, TypeDB's code as `provider_code`, under code
`provider_operation_failed`. A failed raw commit raises the commit classes;
a raw query never does. Raw errors carry no typed failure, so a raw commit
that loses a race (`STC2`) raises `CommitRejected` with code
`commit_definitely_aborted` (`transaction`), not `CommitConflict`; its
`provider_code` detail is `STC2`. A proxy reports the same outcome for a
commit TypeDB rejected. After a raw commit whose outcome is unknown, a
later query or rollback raises `RawQueryError` with code
`raw_transaction_closed`: not retry-safe, with detail `commit_outcome`
`unknown`.

A typed failure's diagnostic names TypeDB's code the same way: detail
`provider_code`, kind `text`, where 2.x wrote detail `code`, kind
`query_identity`. Only code that reads a staged reply's signed
diagnostic or `SdkExecutionDiagnostic::host_json()` sees the change. SDK
`details` and the C ABI 1.6 detail set never showed it; read TypeDB's
code from `failure.code`, which is unchanged.

A value read from the database that breaks an input rule, such as a
stored string outside its regular expression, reports
`stored_value_constraint_violation` (`integrity`) with the rule's code in
the `rule` detail and the path and details the input refusal has. The same
rule broken by a caller's value stays `invalid_input` under its own code.

An error's `message` is the text of the check that refused. A query
refusal's `message` is its code's own text, so code that matched the
per-category texts, such as "The typed query plan does not satisfy the
generated query contract", should match the `code` instead.

Generated packages raise `TypeBridgeError` too; regenerate them with this
release. Client and server must run the same release: a remote reply now
carries details of kind `code` (the `rule` above) and no `sdk_category` or
`query_category` field, which an older peer rejects as malformed. A server
refusal under a code this release does not know is `remote_code_unknown`,
with the received code in the `remote_code` detail, in every SDK.

In Python, import `CommitConflict`, `CommitOutcomeUnknown` and `TypeBridgeError`
from `type_bridge`. Retry a retry-safe commit conflict. For an unknown outcome,
read back durable state before deciding whether to retry. Other errors carry
`category`, `code` and `message`.

Replace `PlanError.failure`, `sdkCategory`, `queryCategory` and
`diagnosticMessage` with the typed error classes and their shared fields.
Read the old `failure.retry_safe` flag from `error.retrySafe`.

```ts
import { CommitConflict, CommitOutcomeUnknown, TypeBridgeError } from "@type-bridge/node";
if (error instanceof CommitConflict) retry();
else if (error instanceof CommitOutcomeUnknown) reconcile();
else if (error instanceof TypeBridgeError) console.log(error.category, error.code, error.message);
```

| Removed | Use |
| --- | --- |
| Python `PlanError`, `MatchRequestError`, `UnknownEnumValueError`, `ProjectedCardinalityError`, `InvalidQueryRequestError` | `TypeBridgeError`, by `code` |
| Python `type_bridge.failure` | `CommitRejected`, `CommitConflict`, `CommitOutcomeUnknown`, `Failure` from `type_bridge` |
| Python `except ValueError`, `RuntimeError` or `LookupError` around plan, query, commit, raw and lifecycle calls | `except TypeBridgeError`; `TypeError` stays for an ill-typed call |
| Python `VersionError` for a malformed `server_version=` argument | `TypeBridgeError` with code `invalid_server_version` (`invalid_input`) |
| `error.sdk_category`, `error.query_category` (TypeScript `sdkCategory`, `queryCategory`) | `error.category` |
| TypeScript `PlanError`, `diagnosticMessage` | `TypeBridgeError`, `message`; `String(error)` is `TypeBridgeError: code: message` |
| TypeScript `PlanErrorCategory`, `PlanErrorDetail`, `PlanErrorPathSegment` | `ErrorCategory`, `ErrorDetail`, `ErrorPathSegment` |
| TypeScript `TypeError` for a deleted snapshot | `TypeBridgeError` with code `thing_deleted` |
| TypeScript `ProviderFailure` (`lock_kind`, `op_index`) | `Failure` (`lockKind`, `opIndex`) |
| `error.failure.retry_safe` | `error.retry_safe` (`error.retrySafe`) |
| `RawQueryError.status`, `provider_code`, `commit_outcome` (TypeScript `providerCode`, `commitOutcome`) | `details["status"]`, `details["provider_code"]`; the commit classes |
| TypeScript `RawQueryError.details` `{ scope, actual, maximum, actual_is_lower_bound }` with numbers | tagged details: `details.actual` is `{ kind: "byte_count", value: "1048577" }`, `details.status` `{ kind: "count", value: "400" }` |

### Rust

`type_bridge::Error` is one struct. `category()` returns the 13-value
`ErrorCategory` and `code()` an `ErrorCode`; `message()`, `path()` (typed),
`details()`, `failure()`, `commit_failure()` and `retry_safe()` complete it,
and `Display` prints `code: message`.

```rust,ignore
// before
match tx.commit().await {
    Err(e) if e.failure.as_deref().is_some_and(|f| matches!(f,
        Failure::Rejected { reason: Reason::Conflict { .. }, .. })) => retry(),
    Err(e) if e.diagnostic().code().as_str() == "commit_outcome_unknown" => reconcile(),
    Err(e) => return Err(e.into()),
    Ok(()) => {}
}
match error.category() { ErrorCategory::QueryAuthoring => .., ErrorCategory::ModelValidation => .., _ => .. }
error.code() == Some("query_plan_duration_range");

// after
use type_bridge::{CommitFailure, ErrorCategory, ErrorCode};
if let Err(e) = tx.commit().await {
    match e.commit_failure() {
        Some(CommitFailure::Conflict) => retry(),
        Some(CommitFailure::OutcomeUnknown) => reconcile(),
        _ => return Err(e),
    }
}
match error.category() { ErrorCategory::InvalidPlan => .., ErrorCategory::InvalidInput => .., _ => .. }
error.code() == ErrorCode::QUERY_PLAN_DURATION_RANGE;
```

| Removed | Use |
| --- | --- |
| `Error` variants (`ModelValidation`, `Classified`, `SchemaVerification`, `Connection`, `QueryExecution`, `Transaction`, `NotFound`, `Database`, `Other`) | the accessors; match on `code()` or `category()` |
| `ErrorCategory` values `connection`, `schema`, `model_validation`, `query_authoring`, `query_execution`, `remote`, `capability`, `not_found`, `lifecycle`, `database`, `other` | the 13 categories, by code: query authoring is `invalid_plan`, query execution and database `provider`, capability `unsupported_capability` |
| `sdk_category()`, `model_validation_phase()`, `ModelValidationPhase`, `diagnostic_path()`, `ErrorDiagnostic`, `QueryDiagnosticCategory`, `ErrorDetail::QueryCategory` | `category()`, `path()`, `details()` |
| `code() -> Option<&str>`, `path() -> Option<&[String]>`, `details() -> Option<&BTreeMap<..>>`, `failure() -> Option<Failure>` | `code() -> ErrorCode`, `path() -> &[ErrorPathSegment]`, `details() -> &BTreeMap<..>`, `failure() -> Option<&Failure>` |
| `staged::CommitError`, `staged::PendingError` from `Transaction::{stage, commit, rollback, close}` and `Pending::get` | `Error`; the lifecycle codes `transaction_not_committed`, `transaction_closed`, `transaction_rolled_back`, `transaction_read_only` |
| `RawQueryError` from `RawTransaction` and `execute_query`, `raw::CommitFailureCertainty` | `Error`: TypeDB's text in `message()`, `status` and `provider_code` in `details()`, the outcome in `commit_failure()` |
| `type_bridge_contract` `DiagnosticCategory`, `DiagnosticCode`, `SdkDiagnosticCategory`, `SdkDiagnosticCode`, `SdkQueryDiagnosticCategory`; `type_bridge_orm` `MatchErrorCategory`, `MatchErrorCode` | `ErrorCode` and `ErrorCategory`: `Diagnostic::new(code, message)`, `SdkExecutionDiagnostic::new(code, message)` and `from_code(code)`; `category()` is the code's table category |
| `ProxyExchange::exchange_raw` returning `RawQueryError` | return `Error`; build it with `Error::remote(code, message, source)`. Code `commit_outcome_unknown` (for a reply lost after the request may have reached the server) sets `commit_failure()` to `OutcomeUnknown` and `retry_safe()` to false; `commit_definitely_aborted` sets `Rejected` |

Rust now reports the core codes instead of its 2.x renames, for example
`mutation_rehydration_missing` for `missing_post_write_row`,
`hydrated_type_mismatch` for `wrong_concrete_type`, `hydrated_iid_missing` for
`missing_iid` and `hydrated_iid_mismatch` for `noncanonical_iid` on a provider
row. A code an application transport passes to `Error::remote` that the table
does not know is reported as `remote_code_unknown`, with the given code in the
`remote_code` detail.

### C

C keeps a status plus a diagnostics handle. The execution diagnostic
view's `category` is the code's category from the same table: values 1-8
keep their meaning and `TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_CONTRACT`
(9), `_INVALID_PLAN` (10), `_CARDINALITY` (11), `_STALE_SCHEMA` (12) and
`_RESULT_DECODE` (13) are new. The `query_category` text detail is gone, so
a query refusal has one detail fewer. The status follows the category:
`INVALID_PLAN`, `CARDINALITY` and `INVALID_CONTRACT` return
`TYPE_BRIDGE_STATUS_INVALID_ARGUMENT`, and `STALE_SCHEMA` and
`RESULT_DECODE` return `TYPE_BRIDGE_STATUS_EXECUTION_FAILED`, as the
`INVALID_INPUT` and `INTEGRITY` they replace did. A code whose table
category differs from the one its call site chose returns that category's
status: `tls_native_roots_unavailable` is `UNSUPPORTED`, not
`INVALID_ARGUMENT`. A stored-value refusal carries its
`rule` as a `TEXT` detail. Contract diagnostics JSON
(`type_bridge_diagnostics_json`) spells the same thirteen categories.

A failed commit returns `TYPE_BRIDGE_STATUS_COMMIT_REJECTED` (9),
`TYPE_BRIDGE_STATUS_COMMIT_CONFLICT` (10) or the existing
`TYPE_BRIDGE_STATUS_COMMIT_OUTCOME_UNKNOWN` (7) on every commit path,
direct, staged, proxy and raw, where a rejection returned
`TYPE_BRIDGE_STATUS_EXECUTION_FAILED`. A rejection while a plan runs, a
rollback-only commit and lifecycle refusals still return
`EXECUTION_FAILED`; other statuses are unchanged. Raw errors name the table
code and category: a provider refusal is `provider_operation_failed`
(`provider`) with TypeDB's code in detail `provider_code`, where `code` was
TypeDB's code and `category` always `provider`.

```c
/* before */
status = type_bridge_staged_transaction_commit(tx, &d);
if (status == TYPE_BRIDGE_STATUS_COMMIT_OUTCOME_UNKNOWN) reconcile();
else if (status == TYPE_BRIDGE_STATUS_EXECUTION_FAILED) {
  type_bridge_execution_failure_v1_t f = {.struct_size = sizeof f};
  type_bridge_execution_diagnostics_failure_get_v1(d, 0, &f);
  if (f.reason == TYPE_BRIDGE_FAILURE_REASON_CONFLICT && f.retry_safe) retry();
}
/* an invalid plan: INVALID_INPUT plus a "query_category" text detail */

/* after */
switch (type_bridge_staged_transaction_commit(tx, &d)) {
case TYPE_BRIDGE_STATUS_COMMIT_CONFLICT: retry(); break;
case TYPE_BRIDGE_STATUS_COMMIT_OUTCOME_UNKNOWN: reconcile(); break;
default: break;
}
/* an invalid plan: view.category == TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_INVALID_PLAN */
```

| C before | C after |
| --- | --- |
| Commit rejection: `EXECUTION_FAILED`, then `failure_get_v1` `reason` | `COMMIT_REJECTED`, or `COMMIT_CONFLICT` for a lost race |
| Category `INVALID_INPUT` or `INTEGRITY` plus detail `query_category` | `INVALID_PLAN`, `CARDINALITY`, `STALE_SCHEMA` or `RESULT_DECODE` |
| Raw `code` TypeDB's code, `category` `provider` | `provider_operation_failed` with `details.provider_code`; a rejected commit `commit_definitely_aborted` (`transaction`); limits `resource_limit`, lifecycle `transaction` |
| A category the call site chose, even without a `query_category` detail | the code's table category: `c_schema_descriptor_layout_mismatch` `INVALID_INPUT` is `INVALID_CONTRACT`, `cross_owner_field` is `INVALID_PLAN`, and a provider refusal under a decoding code such as `malformed_solution_row` is `RESULT_DECODE`, not `PROVIDER` |

## Diagnostic code names

Active internal plan diagnostics lose their historical query-version prefix.
SDK diagnostic categories, typed paths and details retain their meaning.
Mixed 2.x clients with a 3.0 server, or 3.0 clients with older servers, receive
no diagnostic-code translation. The `typed_transport_diagnostic` compatibility
adapter was removed; update client/server code together and match the current
codes below rather than relying on old version-prefix normalization.

Historical `old_code` entries in the migration ledger keep the original
spelling; they are not active diagnostic producers.

| Previous code | Current code |
| --- | --- |
| `query_plan_v2_compatibility_value_chunks` | `query_plan_compatibility_value_chunks` |
| `query_plan_v2_compatibility_value_lexical` | `query_plan_compatibility_value_lexical` |
| `query_plan_v2_compatibility_value_limit` | `query_plan_compatibility_value_limit` |
| `query_remote_v2_diagnostic_detail_key_invalid` | `query_remote_diagnostic_detail_key_invalid` |
| `query_remote_v2_diagnostic_long_invalid` | `query_remote_diagnostic_long_invalid` |
| `query_remote_v2_diagnostic_too_large` | `query_remote_diagnostic_too_large` |
| `query_remote_v2_evidence_mismatch` | `query_remote_evidence_mismatch` |
| `query_remote_v2_native_only_operation` | `query_remote_native_only_operation` |
| `query_remote_v3_advertisement_mismatch` | `query_remote_advertisement_mismatch` |
| `query_remote_v3_answer_concept` | `query_remote_answer_concept` |
| `query_remote_v3_answer_count` | `query_remote_answer_count` |
| `query_remote_v3_answer_dimensions` | `query_remote_answer_dimensions` |
| `query_remote_v3_answer_invalid` | `query_remote_answer_invalid` |
| `query_remote_v3_answer_items` | `processed_item_limit` |
| `query_remote_v3_answer_kind` | `query_remote_answer_kind` |
| `query_remote_v3_binding_mismatch` | `query_remote_binding_mismatch` |
| `query_remote_v3_diagnostic` | `query_remote_diagnostic` |
| `query_remote_v3_diagnostic_limit` | `query_remote_diagnostic_limit` |
| `query_remote_v3_diagnostic_too_large` | `query_remote_diagnostic_too_large` |
| `query_remote_v3_document_attribute` | `query_remote_document_attribute` |
| `query_remote_v3_document_key` | `query_remote_document_key` |
| `query_remote_v3_document_role` | `query_remote_document_role` |
| `query_remote_v3_document_type` | `query_remote_document_type` |
| `query_remote_v3_document_value` | `query_remote_document_value` |
| `query_remote_v3_execution_timeline` | `query_remote_execution_timeline` |
| `query_remote_v3_execution_timeline_limit` | `query_remote_execution_timeline_limit` |
| `query_remote_v3_expired` | `query_remote_expired` |
| `query_remote_v3_format` | `query_remote_format` |
| `query_remote_v3_format_unsupported` | `query_remote_format_unsupported` |
| `query_remote_v3_given_mismatch` | `query_remote_given_mismatch` |
| `query_remote_v3_internal_failure` | `query_remote_internal_failure` |
| `query_remote_v3_kind` | `query_remote_kind` |
| `query_remote_v3_limits` | `query_remote_limits` |
| `query_remote_v3_noncanonical` | `query_remote_noncanonical` |
| `query_remote_v3_nonce` | `query_remote_nonce` |
| `query_remote_v3_partial_answers` | `query_remote_partial_answers` |
| `query_remote_v3_plan_bytes` | `query_remote_plan_bytes` |
| `query_remote_v3_plan_limit` | `query_remote_plan_limit` |
| `query_remote_v3_query_limits` | `query_remote_query_limits` |
| `query_remote_v3_reply_bytes` | `response_byte_limit` |
| `query_remote_v3_failure_binding` | `query_remote_failure_binding` |
| `query_remote_v3_failure_unexpected_binding` | `query_remote_failure_unexpected_binding` |
| `query_remote_v3_failure_wire_mismatch` | `query_remote_failure_wire_mismatch` |
| `query_remote_v3_reply_shape` | `query_remote_reply_shape` |
| `query_remote_v3_statement_limit` | `statement_count_limit` |
| `query_remote_v3_time` | `query_remote_time` |
| `query_remote_v3_unexpected_rows` | `query_remote_unexpected_rows` |
| `query_v2_adapter_collection_order_proof` | `query_adapter_collection_order_proof` |
| `query_v2_adapter_descriptor_malformed` | `query_adapter_descriptor_malformed` |
| `query_v2_adapter_function_scope` | `query_adapter_function_scope` |
| `query_v2_adapter_function_state` | `query_adapter_function_state` |
| `query_v2_adapter_literal_byte_limit` | `query_adapter_literal_byte_limit` |
| `query_v2_adapter_literal_state` | `query_adapter_literal_state` |
| `query_v2_adapter_registry_authority_mismatch` | `query_adapter_registry_authority_mismatch` |
| `query_v2_adapter_registry_projection` | `query_adapter_registry_projection` |
| `query_v2_adapter_role_owner` | `query_adapter_role_owner` |
| `query_v2_adapter_schema_mismatch` | `query_adapter_schema_mismatch` |
| `query_v2_adapter_unknown_binding` | `query_adapter_unknown_binding` |
| `query_v2_adapter_validated_literal_malformed` | `query_adapter_validated_literal_malformed` |
| `query_v2_ast_lowering` | `query_ast_lowering` |
| `query_v2_diagnostic_unencodable` | `query_diagnostic_unencodable` |
| `query_v2_expected_one` | `query_expected_one` |
| `query_v2_given_value_unsupported` | `query_given_value_unsupported` |
| `query_v2_host_string_type` | `query_host_string_type` |
| `query_v2_host_string_unicode` | `query_host_string_unicode` |
| `query_v2_missing_input_value` | `query_missing_input_value` |
| `query_v2_model_attribute_limit` | `query_model_attribute_limit` |
| `query_v2_model_byte_limit` | `response_byte_limit` |
| `query_v2_model_collection_limit` | `query_model_collection_limit` |
| `query_v2_model_complete_rows_exceeded` | `query_model_complete_rows_exceeded` |
| `query_v2_model_contract_missing` | `query_model_contract_missing` |
| `query_v2_model_count_overflow` | `query_model_count_overflow` |
| `query_v2_model_exactly_one` | `query_model_exactly_one` |
| `query_v2_model_future_unmapped_code` | `query_model_future_unmapped_code` |
| `query_v2_model_graph_limit` | `query_model_graph_limit` |
| `query_v2_model_hydration_attributes` | `query_model_hydration_attributes` |
| `query_v2_model_hydration_authority` | `query_model_hydration_authority` |
| `query_v2_model_hydration_binding` | `query_model_hydration_binding` |
| `query_v2_model_hydration_conflict` | `query_model_hydration_conflict` |
| `query_v2_model_hydration_descriptor` | `query_model_hydration_descriptor` |
| `query_v2_model_hydration_document` | `query_model_hydration_document` |
| `query_v2_model_hydration_iid` | `query_model_hydration_iid` |
| `query_v2_model_hydration_kind` | `query_model_hydration_kind` |
| `query_v2_model_hydration_limit` | `query_model_hydration_limit` |
| `query_v2_model_hydration_missing` | `query_model_hydration_missing` |
| `query_v2_model_hydration_role_player` | `query_model_hydration_role_player` |
| `query_v2_model_hydration_roles` | `query_model_hydration_roles` |
| `query_v2_model_hydration_state` | `query_model_hydration_state` |
| `query_v2_model_hydration_unexpected` | `query_model_hydration_unexpected` |
| `query_v2_model_hydration_value_order` | `query_model_hydration_value_order` |
| `query_v2_model_hydration_value_type` | `query_model_hydration_value_type` |
| `query_v2_model_item_limit` | `processed_item_limit` |
| `query_v2_model_order_missing` | `query_model_order_missing` |
| `query_v2_model_order_non_scalar` | `query_model_order_non_scalar` |
| `query_v2_model_order_value_type` | `query_model_order_value_type` |
| `query_v2_model_page_binding` | `query_model_page_binding` |
| `query_v2_model_page_document` | `query_model_page_document` |
| `query_v2_model_page_kind` | `query_model_page_kind` |
| `query_v2_model_page_root_set` | `query_model_page_root_set` |
| `query_v2_model_page_total_length` | `query_model_page_total_length` |
| `query_v2_model_page_total_plan` | `query_model_page_total_plan` |
| `query_v2_model_page_unexpected_root` | `query_model_page_unexpected_root` |
| `query_v2_model_predicate_equal_type` | `query_model_predicate_equal_type` |
| `query_v2_model_predicate_evidence` | `query_model_predicate_evidence` |
| `query_v2_model_predicate_order_type` | `query_model_predicate_order_type` |
| `query_v2_model_predicate_string_type` | `query_model_predicate_string_type` |
| `query_v2_model_provider_not_exhausted` | `query_model_provider_not_exhausted` |
| `query_v2_model_provider_plan_mismatch` | `query_model_provider_plan_mismatch` |
| `query_v2_model_provider_plan_missing` | `query_model_provider_plan_missing` |
| `query_v2_model_reduction_descriptor` | `query_model_reduction_descriptor` |
| `query_v2_model_reduction_group` | `query_model_reduction_group` |
| `query_v2_model_regex` | `query_model_regex` |
| `query_v2_model_role_edge_evidence` | `query_model_role_edge_evidence` |
| `query_v2_model_role_player_limit` | `query_model_role_player_limit` |
| `query_v2_model_root_binding` | `query_model_root_binding` |
| `query_v2_model_root_kind` | `query_model_root_kind` |
| `query_v2_model_root_malformed` | `query_model_root_malformed` |
| `query_v2_model_rows_collection` | `query_model_rows_collection` |
| `query_v2_model_solution_binding` | `query_model_solution_binding` |
| `query_v2_model_solution_duplicate_binding` | `query_model_solution_duplicate_binding` |
| `query_v2_model_solution_kind` | `query_model_solution_kind` |
| `query_v2_model_solution_limit` | `processed_item_limit` |
| `query_v2_model_solution_malformed` | `query_model_solution_malformed` |
| `query_v2_model_solution_malformed_iid` | `query_model_solution_malformed_iid` |
| `query_v2_model_solution_unknown_binding` | `query_model_solution_unknown_binding` |
| `query_v2_model_tuple_evidence` | `query_model_tuple_evidence` |
| `query_v2_model_tuple_plan` | `query_model_tuple_plan` |
| `query_v2_model_unstable_provider_order` | `query_model_unstable_provider_order` |
| `query_v2_reachable_scope` | `query_reachable_scope` |
| `query_v2_reachable_source_domain` | `query_reachable_source_domain` |
| `query_v2_shared_buffer_unsupported` | `query_shared_buffer_unsupported` |
| `query_v2_unknown_binding` | `query_unknown_binding` |

## Comparison methods and lookup tokens

Use Python operators `!=`, `<=`, `>=` and the string method `like`.
TypeScript step conditions use `ne`, `le`, `ge` and `like`. The same method
takes a value or another field. C step conditions use typed comparisons such
as `tb_integer_64_ge` and `tb_string_like`.

Generated query and recording fields support the following predicates. Rust,
Python and TypeScript check the domain of field-to-field comparisons.

| Field domain | Predicates |
| --- | --- |
| All scalar domains | Equality and inequality, plus presence checks on query fields |
| String | Contains, prefix, suffix and regex predicates |
| Integer, double, decimal, date, datetime, datetime-tz | Less than, at most, greater than and at least |

Use equality for durations or compare a derived numeric value. SDK types now reject duration ranges.
The core already rejected them at plan build with `query_plan_duration_range`,
so runtime behavior is unchanged. The SDKs also reject boolean ordering. Python
integer predicates reject boolean literals. Double fields also accept an
exactly representable integer literal. Recording values retain their
scalar domain when compared with another field.

Pass literals, attribute expressions or bindings to generated Python schema
functions according to their parameter types. Use Python comparisons such as
`Employee.n >= 3` for predicates. Rust field tokens compare with `ge` and `le`.

TypeScript managers are removed. Use comparisons on model fields.

For Rust ORM expressions, replace `type_bridge_orm::expr::Expr::gte` and
`Expr::lte` with `Expr::ge` and `Expr::le`. Match the variants `Ge` and
`Le` in place of `Gte` and `Lte`. On `FieldRef` and `RolePlayerFieldRef`,
rename the methods `gte` and `lte` to `ge` and `le`. Python callers of
`type_bridge_core.DynamicExpr.gte` and `.lte` should use `.ge` and `.le`.

In C, use `TYPE_BRIDGE_PLAN_COMPARE_GE` and `TYPE_BRIDGE_PLAN_COMPARE_LE`
with steps. These replace `GREATER_OR_EQUAL` and `LESS_OR_EQUAL` under the
same prefix. The query session's comparison constants were removed.

Use TypeScript model fields directly, for example `Person.age` in place of
`Person.fields.age`. Supply `"integer"` wherever Python plans
previously accepted the `"long"` type selector. In C use
`TYPE_BRIDGE_PROJECTED_VALUE_INTEGER` in place of
`TYPE_BRIDGE_PROJECTED_VALUE_LONG`. Rust plan inputs infer the same domain
from `i64`. Plan explanations report the canonical encoding `long` for the
`integer` selector.

TypeScript converts member labels to camel case and appends one underscore
when the result is reserved. For example, `kind` becomes `kind_` and
`to-string` becomes `toString_`. Generation reports each escape and fails
if two members resolve to the same name. Reserved step names include
`all`, `exact`, `get`, `getExact`, `is`, `isExact`, `putExact`, `sort` and `groupBy`. Other reserved names include

`__proto__`, `byIid`, `completeRead`, `constructor`, `create`, `declaration`,
`decodeAttribute`, `decodeCreate`, `decodeReference`, `decodeSnapshot`,
`definition`, `delete`, `deleteReturning`, `deleted`, `encodeAttribute`,
`encodeCreate`, `encodeReference`, `encodeSnapshot`, `field`, `fields`,
`hasOwnProperty`, `id`, `iid`, `insert`, `insertMany`, `isPrototypeOf`, `kind`,
`length`, `link`, `linkPlayers`, `manager`, `match`, `metadata`, `modelType`,
`models`, `name`, `open`, `plays`, `propertyIsEnumerable`, `prototype`, `put`,
`putMany`, `recording`, `reference`, `roles`, `set`, `setFields`, `subtypes`,
`thing`, `toLocaleString`, `toString`, `typeKey`, `typeToken`, `unlink`,
`unset`, `valueOf`, `valueType`, `where`.

## Query entry, `select` and binding members

`session.query(selections...)` is renamed `session.select(selections...)` in
Rust. In TypeScript, use generated step values in place of the query session
(see [TypeScript plans as step values](#typescript-plans-as-step-values)).
Bindings expose their model's fields and roles as members, and predicates
accept raw values. In the Rust session, `binding.field(Model.token)`,
`binding.role(Model.token)` and attribute wrappers keep working.

For Python, use `people = Person.where(Person.age >= 18).sort(Person.person_id).limit(10)` and
`rows = db.read(people)` on a sync handle.

TypeScript:

Replace `session.exact(Person)` with `Person.exact()`, then read the
filtered binding in place of `session.query(person).where(...).rows({ limit })`.

```ts
await db.read(Person.exact().where(Person.age.ge(18n)).limit(10));
```

Rust plans are step values; see [Rust plans as step values](#rust-plans-as-step-values).

Replace Python's `QuerySession.query(...)` with the generated `select(...)`.
Use the generated `select(...)` for TypeScript step bindings. C selects
columns with `type_bridge_plan_step_select`.

## Generated query binding members

TypeScript and Rust reserve `select`, `field`, `role`, `links`,
`eq`, `ne`, `lt`, `le`, `gt`, `ge`, `collect`, and `iid` on bindings.
Python uses the [generated model member names](models.md#python-model-values). TypeScript reserves `where` and
`iidIn`. Rust reserves `where_`, `iid_in`, `try_into` and `binding_key`.

Generation reports the escaped member name. The escape renames the member
on the model as well as on its bindings: Python model attributes and
constructor keyword arguments, TypeScript model fields and write inputs
(for example a field named `role` or `links` becomes `role_` or `links_`),
and Rust struct fields and accessors. A relation that both owns an
attribute named `x` and relates a role named `x` exposes the field as `x`
and the role as `x_2`. The C descriptor API uses the same field-first
ordering with its configured symbol prefix.

## Exact reads of abstract types

Python reads descendants with `Party.all()`. In TypeScript, `Party.all()` and
`Party.where(...)` match subtypes.
C callers use `<pkg>_party_all` and read each concrete variant with
`<pkg>_party_at`. There is no `<pkg>_party_exact`.
Rust step plans use `Party::all()`. Abstract managers continue
to return concrete descendants, including through the proxy.

A new server receiving a raw exact match request for an abstract type from
an older client returns `query_plan_abstract_exact_read`. Update the client
to use the subtype read form of its SDK.

## Sorting

Ordering is a query modifier. Move Python `order_by=`/`sort=` onto `.sort(...)`
before the terminal. In TypeScript, replace `orderBy:`/`sort:` with `.sort(...)`
on the binding. `first()` takes no argument. Plans
are unchanged.

In Python use `db.read(people.sort(Person.name).limit(10))` or `db.read(people.sort(Person.name).first())`.

Move the `rows({ limit, sort })` arguments onto the binding.

```ts
await db.read(Person.all().sort(Person.displayName).limit(10));
```

Rust sorts a binding: `Person::all().sort(Person::NAME).limit(10)`.

A sort key must come from a selected binding. Except for nominal
subclasses, Pyright now rejects an order whose binding model is
not selected; another binding of a selected model passes statically and the
core refuses it with `order_scope_mismatch`. TypeScript limits and offsets
take a `number`. `FirstOptions` is removed. In Python sort the
source binding before selecting its fields or collecting children. C applies
`type_bridge_plan_step_sort` to the selection step.

A `limit` or `offset` keeps TypeDB's order. 2.x ordered an unsorted window,
and rows that tie on every sort key, by IID, and refused a window without a
sort (`query_plan_unordered_truncation`). Now the window cuts the rows as
TypeDB returns them, and `lint_window_order` warns when the cut rows are not
fixed. To fix them, write the tie-break step right after the sort
(`Step::tie_break()`), or sort by a key or by the IID. A delete
that answers what it deleted still orders its window by IID, so that the
rows it answers are the rows it deleted.

## Matching and role edges

In Python, replace `role.connects(player)` with `role == player`. A TypeScript role matches its
player with `eq`, as in `OrderLine.buyer.eq(buyer)`.
Rust queries add additional bindings through `.matching(binding)`, replacing
`.match_(binding)`. In C, refine a relation handle with `<rel>_where` and
the generated `<rel>_links_<role>` condition.

## Query terminals

In Python, reduce or group the source binding, then read the resulting plan.
In the session APIs, reductions take their root from a one-binding selection.
Drop the root argument of `reduce` and `group_by`, attach a grouping binding
with `match` or let `group_by` match it. Python’s reducer functions are
`count()`, `sum_`, `min_`, `max_`, `mean`, `median`, and `std`.
TypeScript reduces a binding with `count()`, `sum`, `min`, `max`, `mean`,
`median`, and `std`. Rust uses
`aggregate::count(binding)` (field methods such as `.sum()` are unchanged).
Rust `group_by_field` and `group_by_fields` become `group_by(field)` and
`group_by((field, ..))`. Python, TypeScript and Rust call `count()` or
`exists()` on a read binding or selection. Rust and C also expose rootless
count and existence terminals.
Python pages and totals use separate staged steps. A schema function whose
generated name would collide with a public reducer name (`count`, `mean`,
`median`, `std`; also `sum`, `min`, `max` in TypeScript) now generates with
a trailing `_` (`count_`); generation reports the escape. Grouped and ungrouped
reductions previously spelled `.aggregate(terms)` are `.reduce(terms)`.

In Python reduce the bound rows with `db.read(people.reduce(count(), sum_(people.score)))`.
For counts per score, use `db.read(people.group_by(people.score).reduce(count()))`.

Replace `people.reduce(person, [aggregate.count(), ...])` and
`groupBy(person, field)` with reducers and field grouping on the binding.

```ts
await db.read(Person.all().reduce(count(), sum(Person.age)));
await db.read(Person.all().groupBy(Person.age).reduce(count()));
```

Rust reduces a binding: `Person::all().reduce((count(), sum(Person::SCORE)))`.

In C, pass `TYPE_BRIDGE_PLAN_STEP_COUNT` or `TYPE_BRIDGE_PLAN_STEP_EXISTS`
when firing a read. Use `type_bridge_plan_step_reduce` for aggregates.

### Plan authoring and pending answers

In Python, build statements with model bindings and `plan(...)`.
Rust plans are step values. See [Rust plans as step values](#rust-plans-as-step-values).

TypeScript `PendingPlanAnswer` is removed with staged transactions: a
`read` or `write` resolves to the result (see
[TypeScript plans as step values](#typescript-plans-as-step-values)).
A Rust staged plan answers through `Staged::result()`.

### Staged answer conversions

Use these unversioned Rust names; conversion behavior and wire bytes are unchanged.

| Removed name | Replacement |
| --- | --- |
| `to_staged_v3` | `to_staged` |
| `from_staged_v3` | `from_staged` |
| `QueryV2RuntimeAnswerLimits` | `QueryRuntimeAnswerLimits` |

### Native CLI bridge

Direct native callers should replace `type_bridge_core.run_v2_cli` with
`type_bridge_core.run_cli`. Console command arguments and exit codes are unchanged.

## Execution budget diagnostics

Python, TypeScript, Rust and C report the same four codes for execution budgets. The diagnostic identifies the scope and the observed and maximum counts. A streaming refusal may report a lower bound for the observed size.

| Previous execution code | 3.0 code |
| --- | --- |
| `projected_batch_transport_byte_limit` | `request_byte_limit` |
| `projected_crud_transport_byte_limit` | `request_byte_limit` |
| `batch_byte_limit` | `request_byte_limit` |
| `manager_filter_byte_limit` | `request_byte_limit` |
| `canonical_json_too_large` (staged request body) | `request_byte_limit` |
| `raw_request_invalid` (raw request body over its byte ceiling) | `request_byte_limit` |
| `query_remote_envelope_oversized` (body length only, kept for other body read failures) | `request_byte_limit` |
| `query_remote_plan_bytes` (encoded length only, kept for invalid hexadecimal input) | `request_byte_limit` |
| `projected_batch_reply_byte_limit` | `response_byte_limit` |
| `projected_crud_reply_byte_limit` | `response_byte_limit` |
| `query_remote_reply_bytes` | `response_byte_limit` |
| `query_remote_response_oversized` | `response_byte_limit` |
| `query_remote_envelope_too_large` | `response_byte_limit` |
| `proxy_response_too_large` (execution responses only, kept for capability advertisements) | `response_byte_limit` |
| `c_query_remote_response_limit_exceeded` | `response_byte_limit` |
| `raw_answer_byte_limit` | `response_byte_limit` |
| `query_model_byte_limit` | `response_byte_limit` |
| `projected_batch_reply_item_limit` | `processed_item_limit` |
| `projected_crud_reply_item_limit` | `processed_item_limit` |
| `query_remote_answer_items` | `processed_item_limit` |
| `solution_scan_limit` | `processed_item_limit` |
| `query_model_solution_limit` | `processed_item_limit` |
| `query_model_item_limit` | `processed_item_limit` |
| `projected_batch_statement_limit` | `statement_count_limit` |
| `projected_crud_statement_limit` | `statement_count_limit` |
| `batch_statement_limit` (logical admission) | `statement_count_limit` |
| `batch_statement_limit` (physical split) | `statement_size_limit` |
| `query_remote_statement_limit` | `statement_count_limit` |
| `provider_statement_limit` | `statement_count_limit` |

A physical split refusal previously called `batch_statement_limit` now uses `statement_size_limit`. Its `dimension` is `rows` or `plan_bytes`, and its details include the input ordinal when known.

If the staged HTTP body reader fails without observing a byte-limit violation, it retains the legacy `query_remote_envelope_oversized` refusal. Capability advertisements retain their independent `proxy_response_too_large` handshake refusal. The embedded-plan byte ceiling uses `request_byte_limit`. Invalid hexadecimal encoding still reports `query_remote_plan_bytes`.

Older proxies pass their diagnostic codes through unmapped. Rust callers matching `ProxyHttpError` must handle `AdvertisementTooLarge`. Callers constructing `RawQueryError` must supply its new optional `details` field.


### Generated C identifiers


The C package prefix is `tb_` followed by the app label with hyphens written
as underscores. For example, `my-shop` and `my_shop` both use `tb_my_shop`
(2.x wrote `tb_my_hshop` and `tb_my_ushop`). Labels longer than 60 bytes, and
labels that end in or repeat a separator, use a `tbh_sha256_` digest prefix:
`shop-`, which 2.x wrote as `tb_shop_h`, now takes the digest prefix. Set
`prefix` in the C binding (`bindings.c.prefix`) to keep a chosen prefix.
Packages generated separately can share a symbol; the linker reports a
duplicate. Resolve a package-wide clash with a distinct `bindings.c.prefix`
and a model clash with a `type-names` override. An explicit override is used
verbatim. Callers own its uniqueness across packages. See
[the generator guide](generator.md#c-package-prefix).

C naming policy `typebridge.c/v2` replaces `typebridge.c/v1`. Opening a v1
package reports `c_naming_policy_requires_regeneration`. Regenerate C packages and update callers to use the new spellings. For example,
a schema label `order-line` previously generated `tb_shop_orderzhline` and now
generates `tb_shop_order_line`. Literal `z` and interior underscores retain
their spelling. Boundary separators and non-ASCII bytes are encoded to keep
identifiers portable across C17 and C++17.

When names collide in a projection namespace, the first identity in canonical
allocation order keeps the readable spelling. Later identities receive the
first available numeric suffix starting at `_2`. Generation reports the
assigned names. Adding a type earlier in the allocation order can rename an
existing symbol. Rebuild callers when regeneration reports a new spelling.

Replace the ordinal token for `item` (formerly
`tb_shop_projected_model_token_N`, where `N` was its ordinal) with
`tb_shop_item_model`. Use schema-named tokens such as `&tb_shop_item_model` and
`&tb_shop_item_sku_field` in C runtime calls and static pointer initializers.
Token kinds and numeric ordinals retain their layout in the runtime ABI.

### Staged server statement logging

Upgraded servers display positional placeholders for literal values and
IIDs in provider statement traces, including requests sent by older
clients. The staged wire format and exact request digests are unchanged.
Older servers can log literal values even when a newer client's local
explanation displays placeholders.

### Returning writes matched by IID

The provider statement-byte ceiling applies to each rendered literal-IID
predicate. A deletion batch that exceeds it is halved before dispatch. Each
capture and mutation counts toward the explicit statement budget. Requests
that previously fit both tight ceilings with Given rows may now receive
`statement_count_limit`. Raise the statement budget to admit the extra
chunks. A single identity whose statement exceeds the byte ceiling gives
`statement_size_limit`. Raise the statement-byte ceiling for that case.

Literal-transport bulk deletes can now split a batch that previously failed
with `query_plan_lowered_typeql_byte_limit`. An indivisible oversize statement
reports `statement_size_limit`. Returning deletion charges request bytes for
the physical capture and mutation statements. Replacing a Given join changes
that charge and the remaining shared answer budget.
