# C SDK

TypeBridge 3.0 uses native ABI 3.0 for **Ubuntu 24.04, x86_64 GNU/Linux,
shared runtime**. C17 and C++17 applications consume generated schema packages
through CMake or pkg-config. Release
publication and platform claims follow the [C release procedure](../development/c-release.md).

The SDK shares Rust-owned schema, statement, migration, serialization,
cancellation, diagnostics and resource policies with the other SDKs. It
supports only TypeDB 3.16, starting with `3.16.0-rc0`. It refuses older
servers at connect. See
[TypeDB integration](../development/typedb.md#server-and-driver-compatibility).
The selected distribution does not cover static linking or other platforms.

## Install the runtime

For the source preview, [set up the native toolchain](../development/setup.md)
and activate the source checkout's Python environment for the CLI.
From the repository root, install a local development build into a
private directory. Keep `prefix` set in this shell for the next steps.

```bash
prefix="$PWD/tmp/c-sdk"
cargo build --locked --manifest-path type-bridge-core/Cargo.toml -p type-bridge-c --no-default-features --lib
cmake -S type-bridge-core/crates/c -B tmp/c-runtime \
    -DTYPE_BRIDGE_C_LIBRARY="${CARGO_TARGET_DIR:-$PWD/type-bridge-core/target}/debug/libtype_bridge_c.so" \
    -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_INSTALL_LIBDIR=lib
cmake --install tmp/c-runtime
```

Once 3.0 is published, use a matching ABI 3.0 runtime archive and CLI from
the release assets. Verify
the signed files using the [documented signing identity and provenance](../development/c-release.md#protected-promotion).
The runtime contains `type_bridge.h`, `libtype_bridge_c.so`, CMake configuration
and pkg-config metadata. The standalone CLI provides `bin/type-bridge`.

Application execution needs the shared runtime and its system libraries.
Builds additionally need a C17 or C++17 compiler and CMake 3.20+ or pkg-config;
Python and Cargo are not application runtime dependencies. Regenerate packages
built for ABI 1.x (2.3.x) or the unreleased ABI 2.0 before linking against ABI
3.0; see [Require ABI 3.0](#require-abi-30).

## Generate an application schema package

In your application's Split-YAML workspace, add a C output to
`typebridge.yaml`. This example uses the [checkout](checkout.md) schema.
The explicit prefix gives the package and its C functions the name `shop`.

```yaml
bindings:
  c:
    prefix: shop
    output: generated/c
```

Generate the package and install it alongside the runtime. If you are
using a release archive, set `prefix` to its extracted root first.

```bash
type-bridge --manifest typebridge.yaml schema check
type-bridge --manifest typebridge.yaml schema generate
cmake -S generated/c -B build/shop -DCMAKE_PREFIX_PATH="$prefix" \
    -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_INSTALL_LIBDIR=lib
cmake --build build/shop
cmake --install build/shop
```

Distribute the complete generated package with your application. It contains
typed declarations, generated C source, embedded schema authority, package
identity, and build metadata. Keep the physical schema in Split-YAML and
regenerate rather than editing emitted declarations or runtime resources.

### Large schemas

Each generated model normally includes functions for creating and
inspecting projected values, references and snapshots. For portability, TypeBridge
allows at most 4,095 external identifiers in one C translation unit,
including those declared by the runtime header. If `schema check` reports
`c_emitter_translation_unit_identifier_limit_exceeded`, you can turn off
those functions in your workspace.

```yaml
bindings:
  c:
    output: generated/c
    prefix: shop
    projected-models: false
```

Regenerate and rebuild callers. Step handles, typed result views,
JSON records and schema tokens keep the same names. Ordered packages
keep their canonical codecs and migration catalog. The limit still
applies to every external function in the smaller package. Leave
`projected-models` at its default of `true` if your code calls the
projected-model helpers.

## Link an application

Include `<shop/models.h>` from `main.c`. For CMake, save the following
as `CMakeLists.txt` alongside `main.c`.

```cmake
cmake_minimum_required(VERSION 3.20)
project(example LANGUAGES C CXX)
find_package(TypeBridge 3.0.0 EXACT CONFIG REQUIRED)
find_package(shop 1.0.0 EXACT CONFIG REQUIRED)
add_executable(example main.c)
set_target_properties(example PROPERTIES C_STANDARD 17 C_STANDARD_REQUIRED YES)
target_link_libraries(example PRIVATE shop::schema)
```

Build the application with the installed packages.

```bash
cmake -S . -B build/app -DCMAKE_PREFIX_PATH="$prefix"
cmake --build build/app
```

For pkg-config, link against the installed schema library and the
runtime. Make the shared runtime visible to the loader when you run
the application.

```bash
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
cc -std=c17 main.c $(pkg-config --cflags --libs shop) -o example
export LD_LIBRARY_PATH="$prefix/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
```

## Write statements as steps

A plan object, opened with the generated `shop_plan_open(options, &p,
&diagnostics)`, holds the steps of any number of statements. The generated
wrappers in `<shop/models.h>` name things, values and conditions on it, and
each write gives a `tb_step_t` that borrows that plan. A statement is the
list of steps you pass when you fire it. Its last step is its result. How
it answers (every row, at most one, exactly one, a count, whether a read
matches) is the firing call's `result` argument, so no step can follow a
narrowing.

In a [statement of steps](../reference/query-plan.md#how-often-a-write-runs),
add a mandatory condition for each nullable field used in a write value.
The buyer's condition depends on the item's price. Start the statement
with `shop_account_rows` to require both a stocked item and an account
that can pay before taking any stock. A later match that finds no rows
does not undo an earlier update. The last step records the order line.

```c
type_bridge_plan_builder_t *p = NULL;
shop_item_handle_t item;
shop_account_handle_t buyer;
tb_step_t steps[4];

OK(shop_plan_open(NULL, &p, &diagnostics));
OK(shop_item_get(p, "I1", &item));
OK(shop_item_where(p, &item, tb_integer_64_gt(shop_item_plan_stock(p, item), tb_integer_64(0))));
OK(shop_account_get(p, "A1", &buyer));
OK(shop_account_where(p, &buyer, tb_integer_64_ge(shop_account_plan_balance(p, buyer),
                                                  shop_item_plan_price(p, item))));
OK(shop_account_rows(p, buyer, &steps[0]));
OK(shop_item_set(p, item, &(shop_item_set_t){
    .stock = tb_integer_64_sub(shop_item_plan_stock(p, item), tb_integer_64(1))}, &steps[1]));
OK(shop_account_set(p, buyer, &(shop_account_set_t){
    .balance = tb_integer_64_sub(shop_account_plan_balance(p, buyer),
                                 shop_item_plan_price(p, item))}, &steps[2]));
OK(shop_order_line_insert(p, &(shop_order_line_values_t){
    .order_id = "O1", .has_order_id = true, .quantity = 1, .has_quantity = true,
    .buyer = buyer, .item = item}, &steps[3], NULL));
OK(type_bridge_database_write(db, p, steps, 4, TYPE_BRIDGE_PLAN_STEP_FIRST, &rows,
                              &diagnostics));
type_bridge_plan_builder_free(&p);
```

`OK` stands for a check that jumps to cleanup on a status other than
`TYPE_BRIDGE_STATUS_OK`. The schema determines which `static inline` calls are
available.

| Call | Meaning |
| --- | --- |
| `<m>_all(p, &h)` | every thing of the model, subtypes included |
| `<m>_exact(p, &h)` | only instances of this concrete model (generated when it has subtypes) |
| `<m>_get(p, key, &h)` | look up one thing by key (see below) |
| `<m>_where(p, &h, condition)` | refine `h` in place: the same thing, also satisfying `condition` |
| `<m>_plan_<field>(p, h)` | the field's value, as the typed carrier of its domain |
| `<m>_set(p, h, &set, &step)` | write the non-zero members of `<m>_set_t`, once per matched row |
| `<m>_delete(p, h, &step)` | delete the matched things |
| `<m>_insert` / `<m>_put(p, &values, &step, &created)` | insert one thing from `<m>_values_t` (put: unless an equal one exists); `created`, when given, names it for later steps |
| `<m>_insert_many` / `<m>_put_many(p, rows, n, &step)` | insert or put an array of `<m>_values_t` as a standalone write when the fields and roles in each input row are all scalar |
| `<rel>_link_<role>` / `<rel>_unlink_<role>(p, h, player, &step)` | add or remove one player in one role, once per matched row |
| `<rel>_links_<role>(p, h, player)` | the condition that `h` holds `player` in the role |
| `<m>_rows(p, h, &step)` | `h` as a statement: rows of its model |
| `<m>_at`, `<m>_collect_at` | read a model cell of a result, see [Read rows](#read-rows) |

Start with `<m>_all` and refine with `<m>_where` to read, update or delete
matching subtypes as well. An abstract model has no `<m>_exact`.
The generator emits `<m>_get` when the model declares or inherits exactly
one `@key` and its type is eligible. The lookup includes subtypes.
A `datetime-tz` key is ineligible. If the model has two keys, use
`<m>_where` with the field you intend to match, even if just one of the
keys is eligible. Keys declared on descendants belong to those descendants.

For concrete types with an eligible key, `<m>_get_exact` looks up only
that type. A plain `<m>_put` or `<m>_put_many` can return a subtype.
Check the returned view's `kind` before reading the corresponding union
member. Use `<m>_put_exact` or `<m>_put_exact_many` to restrict the
match to the named model. Both modes insert that model on a miss.

In the generic step API, `type_bridge_plan_step_is` takes a `subtypes`
flag of 1 for `isa` and 0 for `isa!`. The `put` argument of
`type_bridge_plan_step_insert` and `type_bridge_plan_step_insert_rows`
takes 0 for insert, 1 for put or 2 for an exact put.

`<m>_values_t` takes host values: a required field is a plain member, an
optional one has a `has_` flag, a role takes the player's handle. For a
role with several player types, initialize the union member for that model,
for example `.guest = {.asset = asset}`. The handle carries its model
ordinal. A NULL recording omits a single player. For an unordered
role with several players, supply an array of handles or player unions
and its length, for example `.member = players, .member_count = 2`.
A many-valued field likewise takes an array and a count.

An abstract model's handle plays a role as TypeDB has it. A write
(`<m>_insert`, `<rel>_link_<role>`, `<rel>_unlink_<role>`) takes it when
every concrete subtype plays the role: such a role takes a union
`<rel>_plan_<role>_player_t`, even with one concrete player. A condition
takes it when any concrete subtype plays the role, since TypeDB narrows it
to those: where that admits more models than the write,
`<rel>_links_<role>` takes `<rel>_plan_<role>_match_t`.

A supplied host string must have a non-NULL pointer. A NULL string returns
`TYPE_BRIDGE_STATUS_INVALID_ARGUMENT`. Decimal and duration host strings
must use canonical text, for example `"1.5"` and `"P1DT7200S"`.
Firing or explaining a statement with `"1.50"` or `"PT2H"` reports
`c_plan_builder_value_invalid`. Canonical spelling gives each scalar
value one representation in a recorded plan. A double that is not finite
(`NAN`, `INFINITY`) or a Boolean other than 0 or 1 reports
`wrong_scalar_domain`, as construction does; written to a field by
`<m>_insert`, `<m>_set` or `<m>_get`, or compared with one, its path names
the declaring owner and the field.

`<m>_set_t` takes carriers, so an update can compute from the matched row; a
zero member leaves its field unchanged. Set an optional member to
`tb_<domain>_none()` to clear it, for example
`(shop_item_set_t){.stock = tb_integer_64_none()}`. A single set step can
assign one field and clear another. Handles, carriers and steps
borrow their plan. A step used with another plan returns
`TYPE_BRIDGE_STATUS_INVALID_ARGUMENT`. Their types keep a model's handle
out of another model's calls, a player out of the wrong role and a value
out of another domain's field: such code does not compile.

Values and conditions use the typed carriers `tb_<domain>_t` and
`tb_cond_t`: literals such as `tb_integer_64(1)` and `tb_string(view)`,
arithmetic (`tb_integer_64_add`, `_sub`, `_mul`), comparisons (`_eq`, `_ne`,
`_lt`, `_le`, `_gt`, `_ge`), and the generic conditions
`type_bridge_plan_step_has`, `_is`, `_not`, `_any`, `_all` and `_reachable`,
which take and return `tb_cond_t`. Calls never fail on content: the first
unknown id or invalid value stays on the plan and is refused when the
statement is fired or explained, with its diagnostic. Once the plan records
a build error, every later statement on that plan returns the same diagnostic.

For what the wrappers do not spell, the generic step calls take a handle's
`binding` id: `type_bridge_plan_step_select` chooses result columns (a
`MODEL`, an `OPTIONAL` model that may be absent, a `VALUE`, or the models of
a thing that `COLLECT` with each row), `_sort`, `_offset` and `_limit` page
a statement, `_reduce` groups and reduces values, and `_cross` pairs two
things nothing connects. The buyer once with its order lines:

```c
uint32_t kinds[2] = {TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL, TYPE_BRIDGE_PLAN_STEP_COLUMN_COLLECT};
uint32_t ids[2];
tb_step_t step;
shop_order_line_handle_t lines;

OK(shop_order_line_all(p, &lines));
OK(shop_order_line_where(p, &lines, shop_order_line_links_buyer(p, lines, buyer)));
ids[0] = buyer.binding;
ids[1] = lines.binding;
OK(type_bridge_plan_step_select(p, kinds, ids, 2, &step));
```

A write can end in a select of several models, as its rows bind them.
Append a `type_bridge_plan_step_select` to the write steps. Pass
`TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL` for each selected handle, for example
`item.binding` and `buyer.binding`. Fire with `TYPE_BRIDGE_PLAN_STEP_ROWS`
and read column 0 with `shop_item_at` and column 1 with `shop_account_at`.

### Vectors

A TypeDB 3.16 vector attribute (`value: { type: 'vector(4, "float32")',
index: hnsw:cosine }`) is one `type_bridge_float_view_t` member,
`{ const float *data; size_t length; }`, shaped like a byte view. A view
passed in is borrowed for the call and copied into the recording; a view
read from a model view or `type_bridge_rows_result_vector` lives as long as
its rows result. `tb_vector(view)` is a literal carrier, `tb_vector_none()`
clears an optional one, and a vector compares only with `tb_vector_eq` and
`tb_vector_ne`, as TypeDB compares vectors. An empty vector, a non-finite
element or more than 65,535 elements gives `invalid_canonical_scalar`.
A valid vector of another length gives `wrong_scalar_domain`. Opening the
attribute names it in the error. Firing or explaining a write names the
owner and field before anything is sent. Compared with a vector field, an
invalid vector names the owner and field too, and a valid one of another
length is refused by the plan with `query_plan_value_type_mismatch`. Loading
either invalid value from record JSON gives `json_value_invalid` at that
field.

```c
static const float drink[4] = {0.0f, 1.0f, 0.0f, 0.0f};
shop_item_handle_t coke;
OK(shop_item_get(p, "Coke", &coke));
OK(shop_item_set(p, coke,
                 &(shop_item_set_t){.embedding = tb_vector((type_bridge_float_view_t){drink, 4})},
                 &step));
/* ... fire it, then clear it: */
OK(shop_item_set(p, coke, &(shop_item_set_t){.embedding = tb_vector_none()}, &step));
```

## Fire a statement

| Target | Read | Write |
| --- | --- | --- |
| `type_bridge_database_t` | `type_bridge_database_read` | `type_bridge_database_write` |
| `type_bridge_proxy_connection_t` | `type_bridge_proxy_connection_read` | `type_bridge_proxy_connection_write` |
| a migration callback's `type_bridge_write_transaction_t` | `type_bridge_migration_transaction_read` | `type_bridge_migration_transaction_write` |

Each call runs the statement in its own transaction: `(db, p, steps, count,
result, &rows, &diagnostics)`. `result` is `TYPE_BRIDGE_PLAN_STEP_ROWS`
(every row, also for a key lookup or an insert), `_FIRST` (at most one),
`_ONE` (exactly one, else `query_model_exactly_one`), `_COUNT` or
`_EXISTS`; a read refuses a statement that writes. The same program runs
unchanged against TypeDB directly or through a TypeBridge server; only the
target differs. Firing neither consumes nor freezes the
plan, and one plan can hold a page and its count.

In a migration callback the statement runs at once in the migration's
transaction instead, which commits when the callback succeeds; see
[user data steps](migrations.md#registered-user-data-steps).

Fire `<m>_insert_many` or `<m>_put_many` as a single step with
`TYPE_BRIDGE_PLAN_STEP_ROWS`. An empty batch returns zero rows.
`TYPE_BRIDGE_PLAN_STEP_COUNT` returns the number of rows written (each
statement ends in `reduce $n = count;` and the counts add up) and
`_EXISTS` whether it is above zero. `_FIRST` and `_ONE` return
`TYPE_BRIDGE_STATUS_INVALID_ARGUMENT` with `query_plan_step_rows_alone`.

`type_bridge_plan_step_explain(p, steps, count, result, &bytes,
&diagnostics)` returns the core's UTF-8 text without opening a connection.
It lists provider statements in dispatch order, separated by blank lines.
Hydration uses a template for IIDs that execution will supply. Read it with
`type_bridge_canonical_bytes_view` and close it with
`type_bridge_canonical_bytes_close`. See [Debugging plans](debugging.md).
`type_bridge_plan_step_plan_bytes` takes the same arguments and returns the
canonical bytes of each plan the statement runs, one plan's canonical JSON
per line, each line ending in a newline: the bytes every SDK gives for the
same statement and caller values.

To run several statements in one transaction, open it with
`type_bridge_database_transaction(db, TYPE_BRIDGE_TRANSACTION_WRITE, &tx,
&diagnostics)` or `type_bridge_proxy_connection_transaction`, stage each
statement with `type_bridge_staged_transaction_stage_step(tx, p, steps,
count, result, &staged, &diagnostics)`, and commit:

```c
OK(type_bridge_database_transaction(db, TYPE_BRIDGE_TRANSACTION_WRITE, &tx, &diagnostics));
OK(type_bridge_staged_transaction_stage_step(tx, p, first, 4, TYPE_BRIDGE_PLAN_STEP_COUNT,
                                             &staged[0], &diagnostics));
OK(type_bridge_staged_transaction_stage_step(tx, p, second, 4, TYPE_BRIDGE_PLAN_STEP_COUNT,
                                             &staged[1], &diagnostics));
OK(type_bridge_staged_transaction_commit(tx, &diagnostics)); /* one provider transaction */
OK(type_bridge_staged_step_rows(staged[0], &counted, &diagnostics));
```

Staging sends nothing. A staged statement sees the earlier ones. Reading a
staged step's rows before commit returns `TYPE_BRIDGE_STATUS_IN_USE`
(`staged_not_committed`); after a rollback it returns
`transaction_rolled_back`, and after a failed commit that commit's
failure. The handle is a reusable logical transaction, as in the other
SDKs: commit and
`type_bridge_staged_transaction_rollback(tx)` keep it usable, and
`type_bridge_staged_transaction_close(&tx)` is the only release. The open
handle keeps its database busy until close. On a proxy connection the
transaction fetches the server's staged advertisement at open, commit is one
signed exchange carrying every staged statement, and the transaction may
outlive the connection. Free each staged step with
`type_bridge_staged_step_free`.

A failed commit returns one of three statuses, classified once by the core
on every commit path (direct, staged, proxy and raw):

| Status | Meaning |
| --- | --- |
| `TYPE_BRIDGE_STATUS_COMMIT_CONFLICT` | It lost a concurrent commit and stored nothing; run the whole transaction again on a fresh snapshot. |
| `TYPE_BRIDGE_STATUS_COMMIT_REJECTED` | The provider proves it stored nothing; the same write fails again. |
| `TYPE_BRIDGE_STATUS_COMMIT_OUTCOME_UNKNOWN` | It may have applied; reconcile before repeating it. |

After `COMMIT_OUTCOME_UNKNOWN`, direct or over the proxy, the writes may have
applied: read the database to find out; the handle stages new work. A raw
commit has no typed failure, so it reports a lost race as
`TYPE_BRIDGE_STATUS_COMMIT_REJECTED`, never `COMMIT_CONFLICT`. A rejection
while a statement runs (failure phase `query`), a rollback-only commit and a
lifecycle refusal return `TYPE_BRIDGE_STATUS_EXECUTION_FAILED`. Commit
diagnostics keep the `commit_definitely_aborted`, `commit_outcome_unknown`
and `provider_operation_failed` codes, paths and details; the typed failure
is read through its own accessor, see [Typed failures](#typed-failures).

## Read rows

A fired or committed statement answers a `type_bridge_rows_result_t`, owned by
the caller: free it with `type_bridge_rows_result_free`. It outlives the plan
and the transaction; the views and strings read from it borrow it.
`type_bridge_rows_result_count` and `_column_count` give its shape. Columns
follow the statement's result: a statement of one thing has one model
column; a selection has its columns in order. `COUNT` and `EXISTS` answer one
row of one integer or boolean cell.

| Cell | Reader |
| --- | --- |
| a model | `<m>_at(rows, row, column, &view, &diagnostics)`: a `<m>_plan_view_t`, NULL where an optional column is absent |
| a collected column | `type_bridge_rows_result_collect_count(rows, row, column, &count, &diagnostics)`, then `<m>_collect_at(rows, row, column, index, &view, &diagnostics)`, in IID order; zero when no model matches the row |
| a value | `type_bridge_rows_result_integer_64`, `_double_64`, `_bool`, `_string`, `_date`, `_datetime`, `_datetime_tz`, `_decimal`, `_duration`, `_vector` |

Use the reader for the model selected in that column, including an abstract
model. When concrete subtypes can occur, its `<m>_plan_view_t` has a
`kind` tag and a union of concrete views. Compare `kind` with the
concrete model token's ordinal before reading the corresponding member.
This reads the title of a `lead` selected through its abstract ancestor
`party`.

```c
const tree_party_plan_view_t *party;
OK(tree_party_at(rows, row, 0, &party, &diagnostics));
if (party && party->kind == tree_lead_model.ordinal)
    puts(party->value.lead.title);
```

`<m>_collect_at` returns the same view for each collected member.
`<m>_exact` uses the same reader and every row has the requested model's
kind. A concrete model with no concrete descendants uses its plain view.

`type_bridge_rows_result_absent(rows, row, column, &absent, &diagnostics)`
sets `absent` to true when the cell has no value. A value selected from an
absent optional model is absent too. A global reduce over no matches
returns one row with absent `max`, `min`, `mean`, `median` and `std` cells.
Its `count` is zero. Check `absent` before calling the typed scalar reader.

A reader of another cell kind or domain refuses with
`plan_cell_kind_mismatch`; a view of another model refuses with
`plan_cell_model_mismatch`.

## JSON records

A thing's JSON is what TypeDB's `fetch { $x.* }` prints for it: an object
keyed by the schema's labels (`in-stock`, not `in_stock`). The core reads
and prints it, with the same rules and codes in every SDK.

- `<m>_values_from_json(package, json, &values, &record, &diagnostics)`
  fills `<m>_values_t` for an entity with unordered fields. A
  many-valued field such as `tag` takes a JSON array. The values
  are in `values.tag` with `values.tag_count` elements. An omitted or
  empty list gives zero and a null pointer. A document that breaks a
  schema rule is refused here with the core's code
  (`regex_constraint_violation`, `record_json_unknown_key`, ...), before
  anything is sent. The text is borrowed for the call. The arrays, strings and
  vector views in `values` borrow from `record`. Close it with `type_bridge_record_json_close`
  after the last use of `values`. `put` and `insert` copy what they read.
  A datetime-tz with a named zone reads as `<local>[<zone>]`, as in every
  C view; in a fall-back hour, where that local time names two instants,
  the offset stays beside the zone
  (`2026-10-25T01:30:00+01:00[Europe/London]`), and `put` takes that text.
- `<m>_get_from_view(p, view, &handle)` matches the current holder of the
  key on a concrete model view. Pass that handle to a relation write.
  If the key is missing from the database, the row writes no relation.
  To match an IID, supply that condition explicitly.
- `<rel>_insert_json(p, json, &step, &created)` and
  `<rel>_put_json(p, json, &step, &created)` take a relation record with
  [player keys](models.md#player-keys-in-a-relation-write). Pass `NULL` for
  `created` if the plan doesn't need the new binding. With scalar fields,
  `<rel>_insert_many_json(p, json, &step)` takes an array of relation
  records. Each record can have a different number of players in an
  unordered many-valued role. The plan copies the values it needs during
  the call.
- `<m>_view_to_json(rows, view, &json, &diagnostics)` prints a model view
  that `<m>_at` or `<m>_collect_at` returned from `rows` as that JSON; a
  view nested in another view, such as a relation's role player, is
  refused with `plan_row_out_of_range`. The caller owns `json`, which
  outlives `rows`: close it with `type_bridge_canonical_bytes_close`.
- `type_bridge_rows_result_view_snapshot(rows, &<m>_model, view, &bytes,
  &diagnostics)` encodes the same view as its canonical snapshot record,
  the bytes `type_bridge_canonical_record_encode_snapshot_v1` gives for
  that thing, which `type_bridge_canonical_record_decode_snapshot_v1`
  reads back. The caller owns `bytes`, as for the JSON.

A read view goes back to values through its JSON, so it is written again
without naming its fields. Here, the supplier's feed for Coke contains
`"tag":["cold","fizzy"]`. Read both values and store the whole item.
After printing the stored view, load it again for a second put.

```c
type_bridge_record_json_t *record = NULL;
type_bridge_canonical_bytes_t *json = NULL;
type_bridge_byte_view_t text;
shop_item_values_t coke;
const shop_item_plan_view_t *stored;

OK(shop_item_values_from_json(package, feed, &coke, &record, &diagnostics));
for (size_t i = 0; i < coke.tag_count; ++i) puts(coke.tag[i]);
OK(shop_item_put(p, &coke, &step, NULL));
type_bridge_record_json_close(&record);
/* write the step, then read `Coke` back into `rows` */
OK(shop_item_at(rows, 0, 0, &stored, &diagnostics));
OK(shop_item_view_to_json(rows, stored, &json, &diagnostics));
OK(type_bridge_canonical_bytes_view(json, &text)); /* the feed, byte for byte */
OK(shop_item_values_from_json(package, text, &coke, &record, &diagnostics));
OK(shop_item_put(p, &coke, &step, NULL)); /* the same Coke */
type_bridge_record_json_close(&record);
type_bridge_canonical_bytes_close(&json);
```

## Connections and limits

A direct database opens with `type_bridge_database_config_t`. Its
`connection_limits` bound the open; its `answer_limits` are a ceiling every
statement and transaction on the database runs under. The ceiling's
`timeout_milliseconds` and `collect_phase_timestamps` also set each
transaction's deadline and phase collection; without answer limits the
deadline is 60,000 ms and collection is off. A proxy connection opens with
`type_bridge_proxy_connection_options_v1_t`; it is synchronous and blocks the
calling thread:

```c
type_bridge_proxy_header_v1_t auth = {
    {(const uint8_t *)"Authorization", 13},
    {(const uint8_t *)token, token_length},
};
type_bridge_proxy_connection_options_v1_t options = {0};
options.struct_size = sizeof options;
options.version = TYPE_BRIDGE_PROXY_CONNECTION_OPTIONS_VERSION;
options.endpoint = (type_bridge_byte_view_t){(const uint8_t *)url, strlen(url)};
options.tls_mode = TYPE_BRIDGE_TLS_NATIVE_ROOTS; /* or _DISABLED, _CUSTOM_ROOT_CA */
options.headers = &auth;
options.header_count = 1;
options.answer_limits = &ceiling; /* NULL selects the proxy defaults */

type_bridge_proxy_connection_t *proxy = NULL;
OK(type_bridge_proxy_connection_open_v1(package, &options, NULL, &proxy, &diagnostics));
/* ... type_bridge_proxy_connection_read / _write / _transaction ... */
type_bridge_proxy_connection_close(&proxy);
```

With TLS mode `TYPE_BRIDGE_TLS_CUSTOM_ROOT_CA`, `custom_root_ca_path` names a
PEM bundle. An empty `pinned_advertisement` fetches the server's capability
advertisement during open, bounded by `connection_limits`; a nonempty one is
used as is. Limit values are kept or refused, never clamped.

`TYPE_BRIDGE_QUERY_EXECUTION_LIMITS_V1_DEFAULT` holds the proxy defaults
and leaves the statement ceiling unset: its `statements` is
`TYPE_BRIDGE_QUERY_STATEMENTS_UNSET`, so each statement of steps may send
the provider statements its program needs, as in the other SDKs. A
`statements` limit of 3 refuses a read that needs four statements to
fetch a relation and its players. An empty selection costs just one
statement. All steps in the transaction share the ceiling. A limit of
zero refuses every provider call.

For tighter limits on some statements, derive a handle over the same
connection with `type_bridge_database_with_limits(db, &limits, &derived,
&diagnostics)` or `type_bridge_proxy_connection_with_limits`. Its statements
and transactions run under `limits`, clamped dimension by dimension to the
parent's: a derived handle never widens its parent. It closes with
`type_bridge_database_close` or `type_bridge_proxy_connection_close`, before
or after its parent.

To stop statements from another thread, derive a handle with
`type_bridge_database_with_cancellation(db, cancellation, &derived,
&diagnostics)` or `type_bridge_proxy_connection_with_cancellation`, and call
`type_bridge_cancellation_request(cancellation)`. Its step reads, writes and
transactions then stop: one not yet sent sends nothing, and a read whose
answer is pending answers `provider_cancelled`. A handle derived from it
answers to both cancellations.

Independent connection query limits use
`type_bridge_database_open_with_query_limits` or
`type_bridge_proxy_connection_open_with_query_limits_v1`. Pass the existing
transport configuration plus an array of `type_bridge_query_limit_override_v1_t`
entries and its count. Names and values follow the shared `QueryLimits` policy:
for example, `bindings = 1024` and `boolean_terms = 512` raise those dimensions
independently. The binding default is 256, with a supported ceiling of 65,536.
The constructor captures the values before provider I/O; override storage may
be released after it returns. Proxy limits intersect the staged server ceiling.

`shop_plan_open(options, &p, &diagnostics)` captures the verified package and
its query limits once, and every statement on the plan is built under them:
with `selected_slots = 4`, a select of five columns answers
`query_plan_output_limit`. Without limits in `options`, or with `NULL`
options, a statement is built under its connection's query limits, else the
defaults. When both are given, each limit is decided alone: the stricter value
where both name it, the named value where only one does, else the default. A
connection with `boolean_terms = 512` and a plan with `selected_slots = 65`
give a statement both. A proxy server still enforces its own limits. A string
literal is checked when it is recorded, before the plan meets a connection, so
raise `canonical_string_bytes` on the plan. A generated call on a plan of another package refuses with
`generated_token_package_mismatch`. C schema packages always require
canonical schema authority at admission.

The release evidence covers relocated installation, strict C17/C++17 headers,
direct and proxy statements, custom-root TLS, migrations, model
serialization, cancellation, resource limits, and cleanup. See the
[release procedure](../development/c-release.md#public-verification-and-support)
for the public verification record and exact support boundary.

## Diagnostics, failures and the ABI

### Diagnostics

A call that fails returns its status and, through its diagnostics output,
`type_bridge_execution_diagnostics_t`. Each diagnostic view has `category`,
`code`, `message`, a typed path and typed details. `category` is the code's
category in the error code table every SDK shares
(`tests/contracts/error-codes.json`):

| Value | Category | Value | Category |
| --- | --- | --- | --- |
| 1 | `INVALID_INPUT` | 8 | `INTERNAL` |
| 2 | `UNSUPPORTED_CAPABILITY` | 9 | `INVALID_CONTRACT` |
| 3 | `RESOURCE_LIMIT` | 10 | `INVALID_PLAN` |
| 4 | `INTEGRITY` | 11 | `CARDINALITY` |
| 5 | `PROVIDER` | 12 | `STALE_SCHEMA` |
| 6 | `TRANSACTION` | 13 | `RESULT_DECODE` |
| 7 | `CANCELLED` | | |

Each constant is `TYPE_BRIDGE_EXECUTION_DIAGNOSTIC_` plus the name. Compare
`code` bytes to tell refusals apart; codes are stable, messages may change.
A value read from the database that breaks a schema rule, such as a hydrated
snapshot repeating an ordered-distinct member, is
`stored_value_constraint_violation` (`INTEGRITY`) with the rule's code in the
`TEXT` detail `rule`; the same rule broken by a caller's value keeps its own
code and `INVALID_INPUT`.
Administration, migration and raw calls report contract diagnostics JSON
(`type_bridge_diagnostics_json`) with the same thirteen categories spelled in
snake case.

### Typed failures

`type_bridge_execution_diagnostics_failure_get_v1` reads the typed provider
failure of one diagnostic into `type_bridge_execution_failure_v1_t`: outcome
(rejected or indeterminate), phase, reason (conflict, cardinality, unique,
constraint, other), lock kind for a conflict, annotation for a constraint,
`retry_safe`, the staged `op_index` and the provider code. A diagnostic
without a typed failure reports `TYPE_BRIDGE_FAILURE_OUTCOME_NONE`. Two
purchases racing for the last item end with one commit and one
`TYPE_BRIDGE_STATUS_COMMIT_CONFLICT` whose failure is a retry-safe `STC2`
conflict with `TYPE_BRIDGE_FAILURE_LOCK_EXCLUSIVE`; see
[Concurrency](concurrency.md).

<a id="require-abi-17"></a>

### Require ABI 3.0

ABI 3.0 is a breaking target. Rebuild consumers and regenerate schema packages;
1.x and 2.0 descriptors and binaries are not supported by this header/runtime
pair. ABI minors are additive: a runtime serves packages of its own major up to
its own minor, so a later 3.x runtime keeps serving 3.0 packages. The runtime
refuses a package of another major or a newer minor before I/O with
`c_schema_descriptor_abi_unsupported`, and its admission cause names both the
package's ABI and the runtime's. Generated packages require the runtime the
same way: CMake finds any 3.x runtime at least as new as the package, and
pkg-config requires `type-bridge-abi >= 3.0.0, type-bridge-abi < 4.0.0`.

```cmake
find_package(TypeBridge 3.0.0 EXACT CONFIG REQUIRED)
```

```text
Requires: type-bridge = 3.0.0
```

Check `type_bridge_c_abi_major()` and `type_bridge_c_abi_minor()` when inspecting
the loaded runtime. C policies default to 60,000 ms; a nonpositive signed
execution timeout means no deadline. Pass `NULL` policy pointers for defaults.

ABI 3.0 drops the 2.x surfaces: managers, exact CRUD, projected batches, eager
transactions, the query session, the plan recording and its answer cursors,
and per-transaction options. `type_bridge.h` and the shipped runtime declare
and export only the statements of steps above; see
[the upgrade guide](upgrade-3.0.md#c-statements-of-steps).

### Explain and database debug callbacks

Caller values travel as parameters. Embedded plan constants remain visible
in the explanation text. See [Fire a statement](#fire-a-statement).

`type_bridge_debug_listener_set(database, callback, context)` receives that
handle's stage, commit, provider and answer records as borrowed JSON bytes.
Keep the context alive until clearing the callback or closing the database.
The callback must not retain the byte pointer, unwind or reenter TypeBridge.
Schema-only build events use tracing or `RUST_LOG`, since they have no database
handle. A null callback clears the listener. A handle derived with
`type_bridge_database_with_limits` has its own listener. See
[Debugging plans](debugging.md) for examples and record fields.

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
| `vector(N, "float32")` | `N` finite IEEE-754 binary32 floats in a `type_bridge_float_view_t` |

Temporal values stay canonical through hydration, codecs, and writes. Scalar
results retain their exact components without conversion through a narrower
native date type.


## Direct raw transaction errors

Direct raw transactions retain provider state after query errors. A caught error
allows continuation and normal commit while the provider still reports the
transaction open. If it has closed, further queries report
`raw_transaction_failed`, commit reports it with a definite abort outcome, and
earlier writes cannot commit.

Raw errors are contract diagnostics JSON with the table code and its
category and TypeDB's message verbatim. A provider refusal is
`provider_operation_failed` (`provider`) with TypeDB's code in detail
`provider_code`; a commit TypeDB rejected, such as a lost race (`STC2`),
is `commit_definitely_aborted` (`transaction`) with TypeDB's code in
`provider_code`; byte limits are `resource_limit`, lifecycle refusals such
as `raw_transaction_failed` are `transaction`. Only a commit, or a proxy
query that commits, has a commit outcome: it returns
`TYPE_BRIDGE_STATUS_COMMIT_REJECTED` or
`TYPE_BRIDGE_STATUS_COMMIT_OUTCOME_UNKNOWN`; raw calls do not tell a conflict
apart from other rejections. A query on a raw transaction the provider
closed returns `raw_transaction_failed` with
`TYPE_BRIDGE_STATUS_EXECUTION_FAILED`, as do other raw errors; the commit
that follows returns `COMMIT_REJECTED`.

## Raw TypeQL

Never compare an attribute variable with itself in raw TypeQL, such as
`$x == $x`. TypeBridge rejects attribute self-comparisons in typed plans.
Raw text bypasses this check. Bind two independent attribute witnesses or
remove the redundant comparison.
The upstream report is
[typedb/typedb#7725](https://github.com/typedb/typedb/issues/7725).

Raw TypeQL also bypasses the step layer's duration range check.
Use equality or compare a derived numeric value.

`type_bridge_database_execute_query` sends unchecked TypeQL to TypeDB.
See [raw execution](queries.md#raw-typeql-execution) for transaction behavior.

The C package prefix is `tb_` followed by the app label with hyphens written
as underscores, so `my-shop` and `my_shop` both use `tb_my_shop`. Set
`prefix` in the C binding (`bindings.c.prefix`) to choose another prefix.
Names are unique within one generated package. Packages generated separately
can share a symbol, which the linker reports as a duplicate: resolve a
package-wide clash (apps `my-shop` and `my_shop`) with a distinct `prefix`,
and a model clash (app `my` with entity `shop-item` against app `my-shop` with
entity `item`, both `tb_my_shop_item`) with a `type-names` override. See
[the generator guide](generator.md#c-package-prefix). An explicit override is
used verbatim. Callers own its uniqueness across packages.
