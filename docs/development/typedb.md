# TypeDB integration

## Server and driver compatibility

TypeBridge supports TypeDB 3.16, from `3.16.0-rc0` (container
`typedb/typedb:3.16.0-rc0`, moving to `3.16.0` when TypeDB releases it). The
window is what the embedded driver reaches: typedb-driver 3.16.0-rc0 speaks
network protocol 8.3, and a server accepts only a driver whose protocol is not
newer than its own, so 3.14 and 3.15 (protocol 8.2) refuse it. The 3.14.0
driver reached 3.14 to 3.16 but cannot carry vectors: on 3.16 it hangs on any
answer that holds one. Pre-release versions order by SemVer, so `3.16.0-rc0`
is below `3.16.0` and `3.16.0-alpha` is below the window.

The connection is the one version check. A server older than 3.16.0-rc0 is
refused at connect with `provider_version_unsupported` ("3.16.0-rc0 or
newer"), before TypeBridge opens an application data transaction. A server
newer than 3.16 is admitted with one warning per connection,
`typedb_runtime_unmeasured_server`: "not tested or supported by this
TypeBridge release". It reuses `typedb-3.13.6/v1`, protocol band 10 and the
accepted-band set `[10, 9]`; admission does not guarantee compatibility. Generated packages, the C runtime and
migrations have no second version gate: they run on whatever the connection
admits. Generated Python, TypeScript/Node, Rust and C use the same Rust rule.
Earlier releases' windows are listed in
[TypeDB versions](../getting-started/installation.md#typedb-versions).

| Dimension | Supported value |
| --- | --- |
| Supported TypeDB window | 3.16 (from `3.16.0-rc0`) |
| Tested server | 3.16 (`3.16.0-rc0` until `3.16.0` is released) |
| Admitted, untested | newer than 3.16, with a warning |
| Refused at connect | below 3.16.0-rc0 |
| Semantic profile | `typedb-3.13.6/v1` (identifier, not a server requirement) |
| Protocol providers | band 10 (protocol 8.3) |
| CPython | 3.12–3.14 |
| Node | 18+; primary lane 20 |
| Public Rust SDK | Rust 1.88+ |

CI and the local harness run on one server, 3.16. The one exception is the
performance `released` comparison job, which runs on 3.14.0 until TypeDB
3.16.0 is released: the released 2.3.x library it compares against cannot
parse `3.16.0-rc0`. See [Performance](performance.md).

`migration apply`, `migration verify`, `migration rollback --execute`, and
`migration upgrade-profile` run on the workspace semantic profile
`typedb-3.13.6/v1`, the only selectable profile. A profile name identifies
frozen schema semantics, not a server; every admitted server uses
`typedb-3.13.6/v1`. The retired `typedb-3.12.1/v1` is no longer
selectable or generated; migration histories recorded on it still replay once
TypeBridge 2.3.x has bridged them, see
[Move a history to a new TypeDB line](../guide/migrations.md#move-a-history-to-a-new-typedb-line).

### Protocol providers

The native runtime uses the official `typedb-driver` 3.16.0-rc0 provider for
protocol band 10 (network protocol 8.3) on every admitted server. No
application-side provider selection is required. Band 9 is protocol 8.2, the
3.14.0 driver's; a 3.16 server accepts both, a 3.14 server only band 9.

A vector value (`vector(N, "float32")`) crosses the runtime as its float32
elements: a `given` input is `GivenValue::Vector`, and a row value or a fetch
document holds a JSON array of the elements widened to f64, the same numbers
TypeDB's own fetch prints (`0.9` stored as float32 reads back as
`0.8999999761581421`).

The engine builds and parses TypeQL with the `typeql` crate, pinned to
`=3.16.0-rc0`: the first line of the support window that can spell every
query and schema the library emits (the vector value type exists from typeql
3.16). The driver does not depend on `typeql`, so the two pins move
independently; `scripts/ci/validate_latest_typedb_driver_pin.py` enforces the
`typeql` line.

The Python `typedb-driver` extra is independent of generated ORM execution. It
exists for direct driver calls and accepts `typedb-driver>=3.16.0rc0,<3.17` on all
supported interpreters. The embedded TypeBridge runtime admits newer servers
using the measured driver, with the warning above and without a compatibility
guarantee.

### Version discovery

By default, `Database.connect()` probes `GET /v1/version` on the TypeDB HTTP
port (default `8000`) and then opens the matching native provider. Configure the
HTTP port when it is remapped. Here the environment supplies the address,
database name and HTTP port for the running server:

```python
from os import environ
from type_bridge import Database

address = environ["TYPEDB_ADDRESS"]
database = environ["TYPEDB_DATABASE"]
http_port = int(environ.get("TYPEDB_HTTP_PORT", "8000"))
admin = Database(address=address, database=database, http_port=http_port)
admin.connect()
admin.close()
```

If HTTP discovery is unavailable, the connection is refused before constructing
the gRPC driver. Configure a reachable HTTP version endpoint or supply the
exact server version through the existing declaration below.

For gRPC-only deployments, supply an exact supported server version to skip
discovery:

```python
admin = Database(address=address, database=database, server_version=environ["TYPEDB_VERSION"])
admin.connect()
admin.close()
```

An explicit version skips HTTP discovery, validates the semantic version, and
selects the matching provider. Raw band numbers, malformed versions, and
unsupported versions are rejected before provider work.

Node exposes the same options:

```ts
import { Database } from "@type-bridge/node";

const pinned = Database.connect("localhost:1729", "application", {
  httpPort: 9000,
  serverVersion: "3.16.0",
});
```

### Generated-package connections

Ordered generated Python and TypeScript packages expose a package-owned
`DirectConnectionPolicy` and `connect` function. Use these for application
data work so the connection is bound to the package's embedded schema
authority; use the low-level database facade only for administrative setup such
as creating the database or installing schema.

```python
import app_models as app

policy = app.DirectConnectionPolicy(address, database, http_port=http_port)
direct = app.connect(policy)
try:
    people = direct.read(app.Person.all())
finally:
    direct.close()
```

```ts
import {
  connect,
  DirectConnectionPolicy,
  Person,
} from "app-models";

const db = connect(
  new DirectConnectionPolicy("localhost:1729", "application"),
);
try {
  const people = await db.read(Person.all()); // Person[]
} finally {
  db.close();
}
```

Plaintext is explicit by default. For a private CA, select `CUSTOM_ROOT` and
`tls_root_ca` in Python, or `"custom_root"` and `tlsRootCa` in TypeScript. A
root path does not enable TLS implicitly. Policies are immutable, redact
credentials when rendered, reject policies from another generated package,
and inherit their optional connection and answer limits across data
operations. Repeated `close()` calls are safe.

### Feature gates

The connection check determines whether TypeBridge can attempt a connection;
individual features may have a higher minimum. The current gated features,
`@doc` / `@meta` schema annotations and `given` rows, exist from TypeDB 3.12,
below the 3.16.0-rc0 window floor, so every admitted server passes them.

Feature gates live in the Rust version authority and are consumed by all
bindings. A too-old server produces the same actionable TypeBridge diagnostic
instead of a server-side syntax failure.

### Optional write blocks

An optional write (a field set only in some rows of `update_many`, a `put`
row that sets nothing, an optional plan item) is spelled for the server the
connection reports, by the same version authority:

```typeql
# TypeDB 3.15 and newer
delete if { isset $owner; isset $old; } then { has $old of $owner; };
# TypeDB 3.14 (no `if` in write stages)
delete try { has $old of $owner; };
```

TypeDB 3.15 deprecates `try` in write stages ("Try blocks are no longer
supported in write stages"), and 3.16.0-rc0 crashes on a write `try` whose
two optional things are the first present and the second absent in a row.
The `isset` list names every optional variable the item reads; an item that
reads none is written as the plain statement. Without a server version
(offline `lower` and `explain`) the library prints the `if` form. The plan
does not change; only its TypeQL does.

The spelling is only as right as the version the connection reports. A
custom `DriverBackend` whose `server_version()` returns `None` gets the `if`
form, which TypeDB 3.14 refuses with a syntax error, so a backend in front
of 3.14 must report its version. A caller-supplied `server_version` in the
connect options (the gRPC-only path that skips the HTTP probe) that is
older than the real server, such as 3.14 declared for a 3.16 server, sends
`try` to 3.16, which can crash 3.16.0-rc0.

### Optional reads

A read of a variable that may be absent (bound in an earlier `try`, a
`min` that may have no value, an optional `given` column) is spelled by the
same version switch as write blocks. TypeDB 3.15 and newer log "Deprecated usage of optional
variable or try blocks" for the 3.14 forms and inject the `isset`
themselves, so both spellings answer the same rows and documents:

| Read | TypeDB 3.15 and newer | TypeDB 3.14 |
| --- | --- | --- |
| a match block that reads an optional variable | `isset $a, $b;` first in that block | the block as is |
| presence / absence of an optional input | `isset $in;` / `not { isset $in; };` | `$in == $in;` / `not { $in == $in; };` |
| `iid` / `label` of an optional variable in a fetch | in the `try` that binds an optional role player `$x`, `let $x_iid = iid($x);`, read as `$x_iid?`; for a `$x` of an earlier stage, the fetch entry `( match isset $x; let $x_iid = iid($x); return first $x_iid; )`, so no match before the fetch merges rows | `iid($x)` |
| a fetch entry over an optional variable | `"k": $x?`, `{ $x?.* }` | `"k": $x`, `{ $x.* }` |

TypeDB 3.14.0 has neither form and refuses each with a syntax error
(`[TQL03]`): `match isset $n;` fails at `$n`, and `fetch { "name": $n? };`
fails at the `?`. So 3.14 gets the 3.14 column byte for byte, and without a
server version the library prints the 3.15 column, as for write blocks.

## Lifecycle

Binding-owned database handles close the embedded driver explicitly. Leases
held by active transactions keep their provider alive until terminal cleanup;
once explicit close begins, new operations fail and in-flight work is
cancelled. Close is idempotent.

Node synchronous native work occupies the JavaScript event-loop thread, so
`Database.close()` cannot interrupt a synchronous call out of band.
Cancellable Node work uses Promise-returning execution plus a deadline. The
explicit shutdown behavior tracks the upstream 3.12.1 lifecycle issue in #196
and does not patch the packaged TypeDB driver.

## TypeDB concepts preserved by generated projections

Split-YAML maps directly to TypeDB concepts:

- attributes declare scalar domains, inheritance, independence, and value
  constraints;
- entities and relations declare ownership and cardinality;
- relations declare roles and role cardinality;
- `plays` declares the exact entity/relation player contract;
- subtype facts preserve inherited ownership and roles;
- keys, uniqueness, ordering, distinctness, documentation, and metadata remain
  explicit schema facts.

The generator projects those facts into exact wrapper/model/reference and
field/role-token types. It does not infer schema from application classes.

Example Split-YAML:

```yaml
format: typebridge.schema/v2

attributes:
  person-id: {value: string}
  age:
    value:
      type: integer
      range: {min: 0, max: 150}

entities:
  person:
    owns:
      person-id: {key: true}
      age: {card: {min: 0, max: 1}}
```

Applications can now [use generated model steps](../getting-started/quickstart.md#3-put-and-filter-one-type)
against the migrated database.

## TypeQL lowering rules

The Rust engine owns TypeQL emission and hydration. Binding code must not build
query strings by interpolating generated values.

Important invariants:

- every schema/data statement uses exact resolved labels;
- string, regex, temporal, decimal, duration, and binary values use canonical
  escaping/encoding;
- optional ownership absence is distinct from scalar null (TypeDB has no null
  attribute instance);
- multivalue ownership, repeated role players, and missing fields retain their
  declared shape;
- updates and deletes identify instances by IID or complete generated key
  evidence;
- query variables, fields, and roles retain owner/session identity;
- selected result shape is validated before hydration.

Use `Database.execute_query` for raw TypeQL and staged plans for explicit
transactions. Raw text does not become model authority and cannot install a
generated projection.

## Transactions

Python callers stage generated steps in `with db.write() as tx`. See
[staging model writes](../guide/models.md#firing-python-steps).

A single step uses an operation-owned transaction. Staging groups several
steps into an atomic sequence. Python direct-driver transactions are
separate from TypeBridge's Rust-owned handles.

## TLS and credentials

Workspace credentials are environment references, never committed literals.
TLS configuration is validated as one closed transport contract: system roots,
custom roots, domain override, and insecure/plaintext choices cannot be mixed
contradictorily. The same normalized contract is exercised across Python,
Node, Rust, CLI, and server paths.

## Testing provider behavior

The full suite manages an isolated 3.16 server (see
[Testing](testing.md#live-integration)):

```bash
./test.sh
```

Use a retained existing server deliberately:

```bash
USE_DOCKER=false TYPEDB_HTTP_PORT=9000 ./test.sh --no-isolated
```

Focused version/provider tests live in `crates/core`, `crates/typedb-runtime`,
binding session tests, generated live acceptance, and the release identity
validators. Positive live tests run on 3.16 only; older versions appear only
as rejection evidence.

## Maintainer checklist

When changing TypeDB integration:

1. Update the Rust version/feature authority first.
2. Preserve fail-closed discovery before data work.
3. Exercise both retained providers and every binding that advertises the path.
4. Regenerate native notices when dependencies change.
5. Validate exact wheel, npm, Cargo, and container artifacts.
6. Keep the public support table, workflow matrix, and runtime diagnostics
   coherent.
