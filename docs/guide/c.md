# C SDK

TypeBridge 3.0 uses native ABI 3.0 for **Ubuntu 24.04, x86_64 GNU/Linux,
shared runtime**. C17 and C++17 applications consume generated schema packages
through CMake or pkg-config. Release
publication and platform claims follow the [C release procedure](../development/c-release.md).

The SDK shares Rust-owned schema, CRUD, query, migration, serialization,
cancellation, diagnostics and resource policies with the other SDKs. Supported
TypeDB lines are 3.13–3.14, subject to each generated package's profile floor.
The selected distribution does not cover static linking or other platforms.

## Install the runtime

Use a matching ABI 3.0 runtime archive and CLI from the release assets. Verify
the signed files using the [documented signing identity and provenance](../development/c-release.md#protected-promotion).
The runtime contains `type_bridge.h`, `libtype_bridge_c.so`, CMake configuration
and pkg-config metadata. The standalone CLI provides `bin/type-bridge`.

Application execution needs the shared runtime and its system libraries.
Builds additionally need a C17 or C++17 compiler and CMake 3.20+ or pkg-config;
Python and Cargo are not application runtime dependencies. Regenerate packages
built for ABI 1.x (2.3.x) or the unreleased ABI 2.0 before linking against ABI
3.0; see [Require ABI 3.0](#require-abi-30).

## Generate an application schema package

Add a C output to your Split-YAML workspace:

```yaml
bindings:
  c:
    output: generated/c
```

Then run:

```bash
type-bridge --manifest typebridge.yaml schema check
type-bridge --manifest typebridge.yaml schema generate
```

Distribute the complete generated package with your application. It contains
typed declarations, generated C source, embedded schema authority, package
identity, and build metadata. Keep the physical schema in Split-YAML and
regenerate rather than editing emitted declarations or runtime resources.

## Link an application

For a generated example, CMake discovers both the runtime and generated
schema package:

```cmake
cmake_minimum_required(VERSION 3.20)
project(example LANGUAGES C CXX)
find_package(TypeBridge 3.0.0 EXACT CONFIG REQUIRED)
find_package(tb_sdk 1.0.0 EXACT CONFIG REQUIRED)
add_executable(example main.c)
set_target_properties(example PROPERTIES C_STANDARD 17 C_STANDARD_REQUIRED YES)
target_link_libraries(example PRIVATE tb_sdk::schema)
```

Set `TypeBridge_DIR` to the runtime's `lib/cmake/TypeBridge` directory and
`tb_sdk_DIR` to the example package's `lib/cmake/tb_sdk` directory. Include
`<tb_sdk/tb_sdk.h>` from the application. Use the package name emitted for
your own schema when replacing the example.

For pkg-config, add both packages' `lib/pkgconfig` directories to
`PKG_CONFIG_PATH`. Compile the source returned by
`pkg-config --variable=generated_source tb_sdk` together with your application,
using `pkg-config --cflags --libs tb_sdk`. Configure the dynamic loader to find
the installed runtime's `lib` directory.

## Run a query on a database or a TypeBridge server

A query session authors terminals; it holds no connection. Each connection
type has one execute call, and all of them return the same result family and
diagnostics:

| Connection | Execute call |
| --- | --- |
| `type_bridge_database_t` | `type_bridge_database_query_execute` |
| `type_bridge_read_transaction_t` | `type_bridge_read_transaction_query_execute` |
| `type_bridge_proxy_connection_t` | `type_bridge_proxy_query_execute` |

Each execute call has an explain twin with the same arguments
(`type_bridge_database_query_explain`, `type_bridge_read_transaction_query_explain`,
`type_bridge_proxy_query_explain`) that returns the canonical JSON program
explanation in `type_bridge_canonical_bytes_t` instead of a result, without
provider I/O. Generated packages add `{prefix}_{scope}_query_explain_{kind}`
beside each `_query_execute_{kind}` and `{manager}_{scope}_explain_{op}` beside
each manager operation; the runtime's `type_bridge_{scope}_manager_explain_{op}`,
the batch twins `type_bridge_{scope}_projected_batch_explain_v1` and
`..._projected_batch_explain_delete_returning` (the proxy pair is
`type_bridge_proxy_connection_projected_batch_explain[_delete_returning]`)
and `type_bridge_plan_explain_program` complete the set. See
[Debugging plans](debugging.md#typed-queries-and-managers).

So one program runs unchanged against TypeDB directly or through a
TypeBridge server; only the connection it opens differs. The proxy
connection is synchronous and blocks the calling thread:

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
type_bridge_execution_diagnostics_t *diagnostics = NULL;
status = type_bridge_proxy_connection_open_v1(
    package, &options, NULL, &proxy, &diagnostics);
type_bridge_execution_diagnostics_close(&diagnostics);
/* ... */
status = type_bridge_proxy_query_execute(
    proxy, terminal, kind, NULL, NULL, &result, &diagnostics);
type_bridge_execution_diagnostics_close(&diagnostics);
/* ... */
type_bridge_proxy_connection_close(&proxy);
```

With TLS mode `TYPE_BRIDGE_TLS_CUSTOM_ROOT_CA`, `custom_root_ca_path` names a
PEM bundle. An empty `pinned_advertisement` fetches the server's capability
advertisement during open, bounded by `connection_limits`; a nonempty one is
used as is. `answer_limits` is a ceiling: every terminal on the connection
runs under its own limits constrained by it, and limit values are kept or
refused, never clamped. Manager read terminals support database, borrowed read/write and proxy
targets; mutations use database, borrowed write or proxy targets.

Independent connection query limits use
`type_bridge_database_open_with_query_limits` or
`type_bridge_proxy_connection_open_with_query_limits_v1`. Pass the existing
transport configuration plus an array of `type_bridge_query_limit_override_v1_t`
entries and its count. Names and values follow the shared `QueryLimits` policy:
for example, `bindings = 1024` and `boolean_terms = 512` raise those dimensions
independently. The binding default is 256, with a supported ceiling of 65,536.
The constructor captures the values before provider I/O; override storage may
be released after it returns. Proxy limits intersect the staged server ceiling.
The original open functions keep their defaults and existing configuration
layouts and reserved words retain their meanings.

`type_bridge_write_transaction_rollback` consumes its owner slot.
Use `type_bridge_write_transaction_rollback_keep` to retain a reusable owner.

### Typed reads in a staged transaction

Open a staged transaction with `type_bridge_database_transaction` or
`type_bridge_proxy_connection_transaction`. Stage writes with the plan authoring
API, then stage the same immutable typed terminal used by execute:

```c
type_bridge_pending_t *pending = NULL;
status = type_bridge_staged_query_stage(
    transaction, terminal, kind, NULL, NULL, &pending, &diagnostics);
type_bridge_execution_diagnostics_close(&diagnostics);
/* No I/O yet. The pending result reports IN_USE before commit. */
status = type_bridge_staged_transaction_commit(transaction, &diagnostics);
type_bridge_execution_diagnostics_close(&diagnostics);
status = type_bridge_pending_query_result(pending, &result, &diagnostics);
type_bridge_execution_diagnostics_close(&diagnostics);
/* Use the existing query-result accessors. */
type_bridge_query_result_close(&result);
type_bridge_pending_free(&pending);
type_bridge_staged_transaction_close(&transaction);
```

A staged read sees earlier writes in the same transaction, directly or through
`/v3/staged`. NULL limits select defaults; explicit limits and cancellation use
the same checks as execute. A pending retains its query and schema proof, so
query sessions and terminals may close before commit. After commit, its result
remains readable after the transaction closes; repeated result calls share the
cached projection. A rollback or failed commit publishes no result.

Generated manager filter terminals accept direct databases, borrowed read
contexts and proxy connections through the same execute-call shape. Proxy calls
send one plan to `/v3/staged` and use the same result accessors. Staging one fails
with `c_query_manager_staged_unsupported` before I/O.
C schema packages always require canonical schema authority at admission;
unlike registry-only managers in other bindings, C has no schema-less package
mode.

### Caller-owned exchange

A host that owns the route to the server (its own HTTP stack, a message bus,
or an in-process server) uses the remote context instead of the built-in
proxy connection. It is the exchange extension point, not a second session:
`type_bridge_query_remote_context_open` validates the advertisement,
`type_bridge_query_remote_prepare` returns a pending request whose bytes
(`type_bridge_query_remote_pending_request_bytes`) the host sends, and the
reply goes through the one-shot `type_bridge_query_remote_pending_claim` and
`type_bridge_query_remote_claim_decode`. Both paths prepare and validate
requests through the same Rust proxy connection.

The release evidence covers relocated installation, strict C17/C++17 headers,
direct and caller-transport queries, custom-root TLS, migrations, model
serialization, cancellation, resource limits, and cleanup. See the
[release procedure](../development/c-release.md#public-verification-and-support)
for the public verification record and exact support boundary.

A failed commit returns one of three statuses, classified once by the core
on every commit path (direct, staged, proxy, raw, and the CRUD and batch
calls that commit):

| Status | Meaning |
| --- | --- |
| `TYPE_BRIDGE_STATUS_COMMIT_CONFLICT` | It lost a concurrent commit and stored nothing; run the whole transaction again on a fresh snapshot. |
| `TYPE_BRIDGE_STATUS_COMMIT_REJECTED` | The provider proves it stored nothing; the same write fails again. |
| `TYPE_BRIDGE_STATUS_COMMIT_OUTCOME_UNKNOWN` | It may have applied; reconcile before repeating it. |

A raw commit has no typed failure, so it reports a lost race as
`TYPE_BRIDGE_STATUS_COMMIT_REJECTED`, never `COMMIT_CONFLICT`. A rejection
while a plan runs (failure phase `query`), a rollback-only commit, a
lifecycle refusal and a pending answer read after a failed commit return
`TYPE_BRIDGE_STATUS_EXECUTION_FAILED`. One reader keeps its earlier status:
after a commit whose outcome is unknown, `type_bridge_pending_query_result`
returns `TYPE_BRIDGE_STATUS_COMMIT_OUTCOME_UNKNOWN`, where the other pending
readers return `EXECUTION_FAILED`.
Commit diagnostics keep the `commit_definitely_aborted`,
`commit_outcome_unknown` and `provider_operation_failed` codes, paths and
details; the typed failure (`retry_safe`, `code`, `rejection`, `lock_kind`,
`annotation`) is read through its own accessor, see
[Typed failures](#typed-failures).

## Stage plans in one transaction

Deferred transactions execute `query-plan/v3` plans. A plan comes
from the plan builder or from canonical plan bytes
(`type_bridge_plan_decode`); C never serializes plans itself. Staging sends
nothing: `type_bridge_staged_transaction_commit` runs every staged plan in one
provider transaction, and each pending answer is read after the commit.

### Build a plan

The builder forwards to the one core builder every SDK uses, so the same
program gives the same plan bytes in C, Rust, Python and TypeScript.
Identities, values and expressions are registered once and named by `uint32_t`
ids, and operands are `(kind, id)` pairs. The one-query purchase (check stock
and balance, take one item and the price, record the purchase):

```c
type_bridge_plan_builder_t *b = NULL;
uint32_t item_t, account_t, purchase_t, item_key, account_key, stock_f, price_f,
    balance_f, order_f, buyer_r, item_r, item, account, order_in, item_in,
    account_in, key, akey, stock, price, balance, zero, one, e, next_stock,
    next_balance, purchase, row[3];

type_bridge_plan_builder_new(&b);
type_bridge_plan_builder_type(b, TYPE_BRIDGE_PLAN_THING_ENTITY, text("item"), &item_t);
type_bridge_plan_builder_type(b, TYPE_BRIDGE_PLAN_THING_ENTITY, text("account"), &account_t);
type_bridge_plan_builder_type(b, TYPE_BRIDGE_PLAN_THING_RELATION, text("purchase"), &purchase_t);
type_bridge_plan_builder_owns(b, item_t, text("item-id"), &item_key);
type_bridge_plan_builder_owns(b, account_t, text("account-id"), &account_key);
type_bridge_plan_builder_owns(b, item_t, text("stock"), &stock_f);
type_bridge_plan_builder_owns(b, item_t, text("price"), &price_f);
type_bridge_plan_builder_owns(b, account_t, text("balance"), &balance_f);
type_bridge_plan_builder_owns(b, purchase_t, text("order-id"), &order_f);
type_bridge_plan_builder_role(b, purchase_t, text("buyer"), &buyer_r);
type_bridge_plan_builder_role(b, purchase_t, text("item"), &item_r);

/* Match, in call order. */
type_bridge_plan_builder_exact(b, item_t, &item);
type_bridge_plan_builder_exact(b, account_t, &account);
type_bridge_plan_builder_input(b, text("order_id"), TYPE_BRIDGE_PROJECTED_VALUE_STRING, 0, &order_in);
type_bridge_plan_builder_input(b, text("item_id"), TYPE_BRIDGE_PROJECTED_VALUE_STRING, 0, &item_in);
type_bridge_plan_builder_input(b, text("account_id"), TYPE_BRIDGE_PROJECTED_VALUE_STRING, 0, &account_in);
type_bridge_plan_builder_field(b, item, item_key, &key);
type_bridge_plan_builder_field(b, account, account_key, &akey);
type_bridge_plan_builder_field(b, item, stock_f, &stock);
type_bridge_plan_builder_field(b, item, price_f, &price);
type_bridge_plan_builder_field(b, account, balance_f, &balance);
type_bridge_plan_builder_value_integer_64(b, 0, &zero);
type_bridge_plan_builder_value_integer_64(b, 1, &one);
type_bridge_plan_builder_compare(b, TYPE_BRIDGE_PLAN_OPERAND_BINDING, key,
    TYPE_BRIDGE_PLAN_COMPARE_EQUAL, TYPE_BRIDGE_PLAN_OPERAND_INPUT, item_in);
type_bridge_plan_builder_compare(b, TYPE_BRIDGE_PLAN_OPERAND_BINDING, akey,
    TYPE_BRIDGE_PLAN_COMPARE_EQUAL, TYPE_BRIDGE_PLAN_OPERAND_INPUT, account_in);
type_bridge_plan_builder_compare(b, TYPE_BRIDGE_PLAN_OPERAND_BINDING, stock,
    TYPE_BRIDGE_PLAN_COMPARE_GREATER, TYPE_BRIDGE_PLAN_OPERAND_VALUE, zero);
type_bridge_plan_builder_compare(b, TYPE_BRIDGE_PLAN_OPERAND_BINDING, balance,
    TYPE_BRIDGE_PLAN_COMPARE_GE, TYPE_BRIDGE_PLAN_OPERAND_BINDING, price);
type_bridge_plan_builder_expr_arith(b, TYPE_BRIDGE_PLAN_ARITH_SUB,
    TYPE_BRIDGE_PLAN_OPERAND_BINDING, stock, TYPE_BRIDGE_PLAN_OPERAND_VALUE, one, &e);
type_bridge_plan_builder_let(b, text("next_stock"), TYPE_BRIDGE_PLAN_OPERAND_EXPR, e, &next_stock);
type_bridge_plan_builder_expr_arith(b, TYPE_BRIDGE_PLAN_ARITH_SUB,
    TYPE_BRIDGE_PLAN_OPERAND_BINDING, balance, TYPE_BRIDGE_PLAN_OPERAND_BINDING, price, &e);
type_bridge_plan_builder_let(b, text("next_balance"), TYPE_BRIDGE_PLAN_OPERAND_EXPR, e, &next_balance);

/* Writes: both updates share one stage, then the insert. */
type_bridge_plan_builder_update(b, item, stock_f, TYPE_BRIDGE_PLAN_OPERAND_BINDING, next_stock);
type_bridge_plan_builder_update(b, account, balance_f, TYPE_BRIDGE_PLAN_OPERAND_BINDING, next_balance);
type_bridge_plan_builder_insert(b, purchase_t, &purchase);
type_bridge_plan_builder_thing_field(b, purchase, order_f, TYPE_BRIDGE_PLAN_OPERAND_INPUT, order_in);
type_bridge_plan_builder_thing_player(b, purchase, buyer_r, account);
type_bridge_plan_builder_thing_player(b, purchase, item_r, item);

/* One input row, one value id per input column. */
type_bridge_plan_builder_value_string(b, text("O1"), &row[0]);
type_bridge_plan_builder_value_string(b, text("I1"), &row[1]);
type_bridge_plan_builder_value_string(b, text("A1"), &row[2]);
type_bridge_plan_builder_row(b, row, 3);

status = type_bridge_plan_builder_build(b, package, &plan, &diagnostics);
type_bridge_execution_diagnostics_close(&diagnostics);
type_bridge_plan_builder_free(&b);
```

`text` stands for a helper returning a `type_bridge_byte_view_t` over a
string. The rules every SDK builder shares:

- Binding ids are dense in creation order. `exact`, `subtypes`, `field`,
  `links`, `compare` and `let` add to one leading match in call order.
- Writes append stages in call order; consecutive `update`, `insert`, `put`
  or `delete*` calls share a stage.
- Variable names come from labels (`item`, `item_stock`, then `_2`, `_3`, ...);
  `input` and `let` names are explicit and must be fresh.
- A plan with writes answers `TYPE_BRIDGE_PLAN_ANSWER_MATCHED`, or `ROWS`
  after `returning`; a read answers `ROWS`, `COUNT` (`count`) or `EXISTS`
  (`exists`).

Values use the C value conventions: UTF-8 strings, `int64_t`, exact IEEE-754
double bits, Booleans as exactly 0 or 1, and canonical text for date,
datetime, datetime-tz, decimal and duration. Builder calls never fail on
content. `type_bridge_plan_builder_build` reports the first invalid label,
constant, value or id, else the first invalid builder call, through its
diagnostics; only a broken pointer contract returns
`TYPE_BRIDGE_STATUS_INVALID_ARGUMENT` from the call itself. `build` validates
against the schema package's compiled authority and leaves the builder usable.

### Generated plan fields

The specification's `type_bridge_plan_open()` is the generated package-scoped
`shop_plan_open(options, out_builder, out_diagnostics)` in C. Passing NULL options selects the
canonical query limits. Opening captures the verified package and selected
limits once; later staging uses that retained context.

```c
type_bridge_plan_builder_t *p = NULL;
type_bridge_execution_diagnostics_t *diagnostics = NULL;
type_bridge_status_t status = shop_plan_open(NULL, &p, &diagnostics);
type_bridge_execution_diagnostics_close(&diagnostics);
```

Generated initializers always check their projection brand against the captured
package. A helper from another package refuses with
`generated_token_package_mismatch`. A generated helper on an unbound raw builder
reports `plan_context_missing`; its typed argument path names the required
package opener. Raw `type_bridge_plan_builder_new` and explicit-package `build`
remain available for the core-builder escape hatch.

Generated plan-value getters use `<model>_plan_<field>`. For example,
`shop_item_plan_stock(builder, item)` returns `tb_integer_64_t`. The authoring
specification's `shop_item_stock(p, h)` maps to this name because
`shop_item_stock` already reads an attribute from a hydrated `shop_item`.
Match, set, and insert helpers keep their model names, such as
`shop_item_match`, `shop_item_set`, and `shop_item_insert`.

The 3.0 C naming mappings preserve the existing owned models and getters:

| Specification name | Generated C name |
| --- | --- |
| `<model>_<field>(p, h)` plan getter | `<model>_plan_<field>(p, h)` |
| `<model>_t` borrowed result view | `<model>_plan_view_t` |
| Nested role-player view | `<model>_plan_player_view_t` |
| Held set returning hydrated models | `<model>_set`, then `<model>_row` |

`<model>_row(p, handle, &plan)` projects the handle as a model in the plan's
answer. Use it after a match, set, or link statement. It refuses a handle from
another recording. Insert and put return their model marker through the output
parameter; plain delete returns a matched marker and `delete_returning` returns
a model marker.

```c
shop_item_plan_t updated;
shop_item_set_t changes = { .stock = tb_integer_64(0) };
CHECK(shop_item_set(p, item, &changes));
CHECK(shop_item_row(p, item, &updated));
```

Markers borrow their recording until `type_bridge_plan_builder_free`. The first
typed stage freezes it. All mutations then refuse with `plan_already_built`;
read-only lazy field getters still work. Each held marker compiles only on its
first stage, and later stages retain the same compiled source. Unstaged markers
are never compiled. Pending and result owners may outlive the recording.
`type_bridge_plan_builder_diagnostics` snapshots the latest rejected frozen
mutation without clearing it; before any rejection it returns an empty snapshot.
Rejected mutations do not poison already compiled plans.

The specification's `returning(model, scalar)` is a held rows plan in C.
Column constructors record nothing; `type_bridge_plan_returning` consumes the
array in order, so argument evaluation order cannot reorder the projection.

```c
type_bridge_plan_column_t columns[] = {
  shop_item_column(item), tb_integer_64_column(shop_item_plan_stock(p, item))
};
type_bridge_rows_plan_t plan;
CHECK(type_bridge_plan_returning(p, columns, 2u, &plan));
type_bridge_rows_pending_t *pending = NULL;
CHECK(type_bridge_rows_stage(tx, plan, &pending, &diagnostics));
type_bridge_execution_diagnostics_close(&diagnostics);
CHECK(type_bridge_staged_transaction_commit(tx, &diagnostics));
type_bridge_execution_diagnostics_close(&diagnostics);
type_bridge_rows_result_t *rows = NULL;
CHECK(type_bridge_rows_pending_result(pending, &rows, &diagnostics));
type_bridge_execution_diagnostics_close(&diagnostics);
const shop_item_plan_view_t *model = NULL;
int64_t stock = 0;
CHECK(shop_item_rows_model_at(rows, 0u, 0u, &model, &diagnostics));
type_bridge_execution_diagnostics_close(&diagnostics);
CHECK(type_bridge_rows_result_integer_64(rows, 0u, 1u, &stock, &diagnostics));
type_bridge_execution_diagnostics_close(&diagnostics);
/* model and all its pointers borrow rows. */
type_bridge_rows_result_free(&rows);
type_bridge_rows_pending_free(&pending);
```

Each cell getter checks its column's kind and scalar domain. A model through a
scalar getter, an integer through a string getter, or an out-of-range row or column
returns a typed diagnostic. Empty results retain their declared column count.
Model cells use the same precommit proof and core ordinals as per-model results.

A result view borrows its result owner. Freeing that owner invalidates every
view obtained from it, including nested players and strings. Nested players are
one level deep, following the core's complete or reference role-player form;
their `deleted` flag is false. Textual fields use canonical NUL-terminated UTF-8.
An embedded NUL refuses result construction with `c_plan_view_embedded_nul`.


Generated model handles occupy 16 bytes with 8-byte alignment on the supported
x86_64 ABI, regardless of schema width: a recording pointer, binding ID, and
model ordinal. The recording caches field and role IDs on first use of each
model. Repeated initializers check the package brand and reuse that metadata;
field getters allocate nothing and record nothing until consumed.

Constructors record nothing until consumed; operands are recorded depth-first,
left to right. A field carrier borrows its builder until
`type_bridge_plan_builder_free`, like a generated model plan. Reusing a carrier
uses the same core field binding.

Generated C identifiers use underscores for hyphens and preserve ordinary
underscores and the letter `z`. The generator reserves helper names and
reports collisions. For example, when `stock` is optional, its presence flag
is `has_stock` and a physical field `has-stock` becomes `has_stock_2`. Bare
struct members that are C17 or C++17 keywords append `zk`, so `class`
becomes `classzk` and `classz` keeps its spelling.

Use the address of a generated schema token such as `&shop_item_model` or
`&shop_item_sku_field` wherever a runtime API accepts a projected token.
These addresses can initialize static pointers in both C17 and C++17.

Required insert and bulk values are raw host members. An optional scalar also
has a `bool has_<field>` member. For a schema with optional `stock`, these rows
write zero stock and omit stock, respectively:

```c
shop_item_values_t rows[] = {
  {.item_id = "I1", .price = 3, .stock = 0, .has_stock = true},
  {.item_id = "I2", .price = 3}
};
```

Generated bulk helpers read these host structs directly through one offset table
per model. They allocate no temporary cell frame: a 10,000-row, three-column
call avoids 720,000 temporary bytes. Row extents, field offsets, host alignment,
and presence offsets are checked before payload reads. Rows and their strings
are borrowed only during the call and may be freed immediately afterwards.
The explicit native cell-frame API remains available for raw callers.

An optional string uses the same presence flag. `has_<field> = true` with a
NULL string is an invalid-value build refusal; it does not omit the field.
Set structs
continue to use typed `tb_*` handles: a zero handle leaves its field untouched.

Ownership removal uses a boolean selection struct. Zero leaves every field
untouched; designated initializers select the ownerships to remove:

```c
shop_item_unset_t removed = { .stock = true };
CHECK(shop_item_unset(builder, item, &removed));
```

Unordered role edits use `<model>_link_t` and `<model>_unlink_t`. A role with one
accepted model takes that model's handle. A role with multiple accepted models
uses a generated tagged union; its explicit `none = 0` tag means no player.
Unknown tags produce a typed builder diagnostic. Many-role members take a
pointer and count. Their arrays are borrowed only during the call, so callers
may free them immediately afterwards; the recording retains the player IDs.
A zeroed link or unlink struct records nothing. Linking adds players while
preserving existing players; unlinking removes the specified role edges.

### Stage and commit

```c
type_bridge_staged_transaction_t *tx = NULL;
type_bridge_pending_t *pending = NULL;
type_bridge_plan_answer_kind_t kind;
uint64_t matched = 0;

type_bridge_database_transaction(database, TYPE_BRIDGE_TRANSACTION_WRITE, &tx, &diagnostics);
type_bridge_execution_diagnostics_close(&diagnostics);
type_bridge_staged_transaction_stage(tx, plan, &pending, &diagnostics);
type_bridge_execution_diagnostics_close(&diagnostics);
status = type_bridge_staged_transaction_commit(tx, &diagnostics);
type_bridge_execution_diagnostics_close(&diagnostics);
if (status == TYPE_BRIDGE_STATUS_OK)
    type_bridge_pending_answer(pending, &kind, &matched); /* MATCHED, 1 or 0 */
type_bridge_staged_transaction_close(&tx); /* the only release */
type_bridge_pending_free(&pending);
type_bridge_plan_free(&plan);
```

The handle is a reusable logical transaction, as in the other SDKs: commit and
`type_bridge_staged_transaction_rollback(tx)` keep it usable, and
`type_bridge_staged_transaction_close(&tx)` is the only release. After a
commit, successful or a typed failure, the handle stages new work; rollback
discards the staged plans. After
`TYPE_BRIDGE_STATUS_COMMIT_OUTCOME_UNKNOWN`, direct or over the proxy, the
writes may have applied: the caller reads the database to find out, and the
handle stages new work. The open handle keeps its database busy until close. Reading an answer
before commit returns `TYPE_BRIDGE_STATUS_IN_USE`; after a failed commit,
rollback or close it returns `TYPE_BRIDGE_STATUS_EXECUTION_FAILED`.

`type_bridge_proxy_connection_transaction(proxy, kind, &tx, &diagnostics)`
opens the same transaction on a proxy connection. It fetches the server's
staged advertisement at open; commit is one signed exchange that carries every
staged plan. The transaction may outlive the connection.

### Reading answers

`type_bridge_pending_answer` reports `DOCUMENTS` with its document count for
a fetch plan, or `ROWS` with its row count for a projected row plan. Read
individual values through borrowed cursors after commit:

```c
const type_bridge_document_t *doc = NULL, *buyer = NULL;
type_bridge_byte_view_t type = {NULL, 0u}, order_id = {NULL, 0u};
size_t count = 0u;
assert(type_bridge_pending_document_count(pending, &count) == TYPE_BRIDGE_STATUS_OK);
assert(count == 1u);
assert(type_bridge_pending_document(pending, 0u, &doc) == TYPE_BRIDGE_STATUS_OK);
assert(type_bridge_document_type(doc, &type) == TYPE_BRIDGE_STATUS_OK);
assert(type_bridge_document_attribute_string(doc, view("order-id"), 0u, &order_id)
       == TYPE_BRIDGE_STATUS_OK);
assert(type_bridge_document_role(doc, 0u, &buyer) == TYPE_BRIDGE_STATUS_OK);
```

For a row plan that projects a scalar variable:

```c
const type_bridge_row_t *row = NULL;
type_bridge_value_kind_t kind;
type_bridge_byte_view_t order_id = {NULL, 0u};
assert(type_bridge_pending_row(pending, 0u, &row) == TYPE_BRIDGE_STATUS_OK);
assert(type_bridge_row_value_kind(row, view("purchase_order_id"), &kind)
       == TYPE_BRIDGE_STATUS_OK);
assert(kind == TYPE_BRIDGE_VALUE_STRING);
assert(type_bridge_row_value_string(row, view("purchase_order_id"), &order_id)
       == TYPE_BRIDGE_STATUS_OK);
```

Include `<assert.h>` for these checked examples. Cursors and all returned
byte views borrow from `pending` until `type_bridge_pending_free`; the plan
and transaction may be freed earlier. Copy any bytes that must outlive the
pending handle. Cursor calls allocate nothing.

`document_attribute_count` returns zero for an absent schema-owned attribute;
a scalar has one value and a collection is indexed in its returned order.
`document_attribute_kind` lets callers select the typed getter for an element.
`document_role` returns `OK` and null for an absent optional player.
Unknown fields, wrong kinds, foreign cursor kinds and out-of-range indices
return `INVALID_ARGUMENT`. Before commit, pending cursors return `IN_USE`;
failed or discarded answers return `EXECUTION_FAILED`. Disjoint outputs are
zeroed on failure; overlapping outputs are rejected without changing inputs.

Both cursor types have string, integer_64, double, boolean, date, datetime,
datetime_tz, decimal and duration getters. Doubles return IEEE-754 bits,
booleans return 0/1, and temporal/decimal getters borrow canonical UTF-8
text. Row names are projected variables without `$`; absent, thing and list
row cells expose their kind and refuse scalar getters. Use a document fetch
to inspect a thing's identity, attributes and players.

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

### Explain and database debug callbacks

`type_bridge_plan_explain(plan, &bytes, &diagnostics)` returns owned canonical
JSON describing the exact executed statements. Caller values transported in
`given` rows are omitted; embedded plan constants remain visible. Read it with
`type_bridge_canonical_bytes_view` and close it with
`type_bridge_canonical_bytes_close`.

`type_bridge_debug_listener_set(database, callback, context)` receives that
handle's stage, commit, provider and answer records as borrowed JSON bytes.
Keep the context alive until clearing the callback or closing the database.
The callback must not retain the byte pointer, unwind or reenter TypeBridge.
Schema-only build events use tracing or `RUST_LOG`, since they have no database
handle. A null callback clears the listener. See [Debugging plans](debugging.md)
for examples and record fields.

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


## Direct raw transaction errors

Direct raw transactions retain provider state after query errors. A caught error
allows continuation and normal commit while the provider still reports the
transaction open. If it has closed, further queries report
`raw_transaction_failed`, commit reports it with a definite abort outcome, and
earlier writes cannot commit. On TypeDB 3.13.6 and 3.14.0, failed matches
leave read and write transactions open; failed inserts and defines close
their transactions.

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
