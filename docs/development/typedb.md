# TypeDB integration

## Server and driver compatibility

TypeBridge 3.0 supports only **TypeDB 3.16**, starting with `3.16.0-rc0`.
Use `typedb/typedb:3.16.0-rc1` for the tested server. TypeBridge embeds
one driver, `typedb-driver` 3.16.0-rc0, which speaks protocol 8.3 (band 10).

The connection checks the server version before opening an application
transaction. It refuses older servers with `provider_version_unsupported`.
Pre-release versions follow SemVer ordering, so `3.16.0-alpha` falls below
the floor and `3.16.0` is above it. Newer lines are **unsupported**.
TypeBridge admits them with one `typedb_runtime_unmeasured_server` warning
per connection and uses the same driver and frozen profile.

Generated Python, TypeScript/Node, Rust and C packages and migrations
share this check. To move an existing database, follow the
[3.0 upgrade guide](../guide/upgrade-3.0.md#move-to-typedb-316).

| Dimension | Supported value |
| --- | --- |
| Supported TypeDB window | 3.16 (from `3.16.0-rc0`) |
| Tested server | `3.16.0-rc1` |
| Admitted, untested | newer than 3.16, with a warning |
| Refused at connect | below 3.16.0-rc0 |
| Semantic profile | `typedb-3.13.6/v1` (identifier, not a server requirement) |
| Protocol providers | band 10 (protocol 8.3) |
| CPython | 3.12–3.14 |
| Node | 18+; primary lane 20 |
| Public Rust SDK | Rust 1.88+ |

CI, the local harness and the live SDK performance pipelines use TypeDB
`3.16.0-rc1`. The separate [released-version comparison](performance.md#released-versions)
still configures TypeDB 3.14.0, which head refuses at connect. Released
2.3.x packages cannot parse `3.16.0-rc0`, so the comparison has no common
server and is skipped until the final performance pass.

`migration apply`, `migration verify`, `migration rollback --execute`, and
`migration upgrade-profile` run on the workspace semantic profile
`typedb-3.13.6/v1`, the only selectable profile. A profile name identifies
frozen schema semantics, not a server; every admitted server uses
`typedb-3.13.6/v1`. The retired `typedb-3.12.1/v1` is no longer
selectable or generated; migration histories recorded on it still replay once
TypeBridge 2.3.x has bridged them, see
[Move a history to a new TypeDB line](../guide/migrations.md#move-a-history-to-a-new-typedb-line).

### Protocol providers

The native runtime uses band 10 on every admitted server. Applications
use the same provider for all operations.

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
port (default `8000`) and then opens the native driver. Configure the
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

The runtime validates the declaration before opening the driver. It rejects
raw band numbers, malformed versions and versions below the floor. If a
declaration bypasses discovery but the server refuses the driver's protocol,
the connection reports the server's protocol refusal.

Node exposes the same options:

```ts
import { Database } from "@type-bridge/node";

const pinned = Database.connect("localhost:1729", "application", {
  httpPort: 9000,
  serverVersion: "3.16.0-rc1",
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

### Schema annotations and input rows

TypeDB 3.16 supports `@doc`, `@meta` and `given`. These features need no
additional version check. A custom backend must still report its server
version and support row transport to execute parameterized `given` queries.

### Optional write blocks

TypeBridge guards a write with one `isset` for each optional input the
item reads. This deletion runs only when both the owner and the old value
are present.

```typeql
delete if { isset $owner; isset $old; } then { has $old of $owner; };
```

An item with no optional inputs runs in every row. Offline `lower` and
`explain`, direct execution and proxy execution use the same spelling.
Avoid raw `try` blocks in write stages. TypeDB 3.16.0-rc0 can crash when
the first of two optional things is present and the second is absent.

### Optional reads

An earlier `try`, an empty `min` or an optional `given` column can leave a
variable unset. TypeBridge uses the following forms on TypeDB 3.16.

| Read | TypeQL |
| --- | --- |
| Match block reading optional variables | Start the block with `isset $a, $b;` |
| Presence or absence of an input | `isset $in;` or `not { isset $in; };` |
| Optional fetch entry | `"k": $x?` or `{ $x?.* }` |
| IID or label of an optional role player | Compute `let $x_iid = iid($x);` in the `try` that binds the player and fetch `$x_iid?`. Use the same pattern for `label`. |

For a binding from an earlier stage, the fetch entry uses
`( match isset $x; let $v = iid($x); return first $v; )`. It returns null
when `$x` is absent and avoids merging rows in a match before the fetch.

## Lifecycle

Binding-owned database handles close the embedded driver explicitly. Leases
held by active transactions keep their provider alive until terminal cleanup;
once explicit close begins, new operations fail and in-flight work is
cancelled. Close is idempotent.

Node synchronous native work occupies the JavaScript event-loop thread, so
`Database.close()` cannot interrupt a synchronous call out of band.
Cancellable Node work uses Promise-returning execution plus a deadline. TypeBridge uses the
unmodified upstream driver for shutdown.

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

1. Update the Rust version authority first.
2. Preserve fail-closed discovery before data work.
3. Exercise the embedded driver and every binding that advertises the path.
4. Regenerate native notices when dependencies change.
5. Validate exact wheel, npm, Cargo, and container artifacts.
6. Keep the public support table, workflow matrix, and runtime diagnostics
   coherent.
