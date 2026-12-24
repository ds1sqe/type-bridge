# @type-bridge/node

TypeScript and Node SDK for the TypeBridge shared Rust semantic engine.

This package is the runtime boundary used by bindings generated from a split
schema YAML. Plan, hydration, and execution semantics live in the shared Rust
engine; application models, their fields and roles come only from the
generated package.

TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect.

## Install

`3.0.0-rc0` is a preview for testing. Name the exact version: a command without
one installs 2.3.x, which has a different API.

```bash
npm install @type-bridge/node@3.0.0-rc0
```

## Build

```bash
npm run build
```

The package entry is `dist/public.js`, with declarations emitted to
`dist/public.d.ts`. Applications import from the package root and from their
generated package; the other subpaths serve generated packages and are not an
application API.

For local smoke runs after `cargo build -p type-bridge-node`, copy the built
library to a `.node` file or point the loader at one:

```bash
TYPE_BRIDGE_NODE_NATIVE_PATH=/path/to/type_bridge_node.node npm run smoke:package
```

## Prebuilt Native Targets

The published npm tarball contains all native modules selected by the package
loader:

- Linux glibc on x64 and arm64
- macOS on x64 and arm64
- Windows on x64 and arm64

Release CI builds each module on its matching native GitHub-hosted runner,
combines the six immutable outputs into one tarball, and executes that tarball
on every target. Node 18 is the supported runtime floor; the full platform
matrix runs on Node 20, with an additional Node 18 acceptance run on Linux x64.
Linux musl and processor architectures outside this list are not prebuilt.

## Public Surface

```ts
import { Database } from "@type-bridge/node";
import { Person } from "./generated/index.js";

const db = Database.connect("127.0.0.1:1729", "example", {
  httpPort: 8000,
  serverVersion: "3.16.0-rc1",
});
await db.write(Person.put({ personId: "ada", age: 36n })); // Person[]
const adults = await db.read(Person.where(Person.age.ge(18n)).limit(100)); // Person[]
```

A generated model is a value that builds plans (`where`, `all`, `get`,
`insert`, `put`, field references) and a type, the row a read answers.
Nothing is sent until a connection's `read` or `write` fires a plan. The
package root exports `Database`, the error classes, `Iid` and the step
functions `plan`, `select`, `optional`, `cross`, `count`, `sum`, `min`, `max`,
`mean`, `median` and `std`, which the generated package re-exports.

There is no runtime API for registering handwritten entity or relation
descriptors. Change the schema YAML and regenerate the application package when
the model changes.

Scheme-free `host:port` addresses are recommended. Released matching URI forms
remain accepted: `http://host:port` with disabled TLS and
`https://host:port` with enabled TLS. The upstream driver rejects a URI scheme
that contradicts `tlsEnabled`. TLS is opt-in through `tlsEnabled`; with no
`tlsRootCa`, an enabled connection uses native trust roots, while a custom PEM
bundle requires both options explicitly:

```ts
const secureDb = Database.connect("db.example.com:1729", "example", {
  tlsEnabled: true,
  tlsRootCa: "/run/secrets/type-db-root.pem",
});
```

`tlsRootCa` with an omitted or false `tlsEnabled` is a configuration error and
never enables TLS implicitly.

### Connection close and limits

`db.close()` synchronously marks the connection terminal and dispatches the
upstream driver's shutdown request; once dispatched, the connection admits no
new work. Do not rely on close to join the final callback worker
synchronously or to interrupt an operation. `read` and `write` return
Promises and run off the JavaScript thread. Bound them with `db.withLimits(limits)`, a handle over the
same connection whose plans run under limits that only tighten
(`timeoutMilliseconds`, `items` and the other answer dimensions).

Proxy requests use the staged protocol and its bounded admission expiry. Do
not rely on a later synchronous `db.close()` call as the timeout mechanism.

## Plans and transactions

```ts
import { Account, Item, OrderLine, plan } from "./generated/index.js";

const item = Item.get("pen").where(Item.stock.gt(0n));
const buyer = Account.get("A1").where(Account.balance.ge(item.price));
const purchase = plan(
  item.set({ stock: item.stock.sub(1n) }),
  buyer.set({ balance: buyer.balance.sub(item.price) }),
  OrderLine.insert({ orderId: "O1", quantity: 1n, buyer, item }),
).first();

const line = await db.write(purchase); // OrderLine | null: null wrote nothing
const [page, total] = await db.read((tx) => [
  tx.stage(Item.all().sort(Item.sku).limit(25)),
  tx.stage(Item.all().count()),
]); // [Item[], bigint], one read transaction
console.log(String(purchase.explain())); // the statements, without I/O
```

`plan(...)` joins steps into one TypeQL statement whose last step is the
result. A block passed to `read` or `write` stages plans in one transaction
and resolves to the results it returns. See the
[TypeScript guide](https://ds1sqe.github.io/type-bridge/guide/typescript/)
for the complete surface.

## Proxy execution

```ts
import { Item, connectProxy } from "./generated/index.js";

// `headers`, `tls`, `advertisement` and `answerLimits` are options.
const proxy = await connectProxy("https://typebridge.example");
const rows = await proxy.read(Item.all().limit(50)); // Item[]
```

A `ProxyConnection` reads and writes the same plans as a `Database`, each
`read` or `write` in one staged request. It never reads a schema-authority
file or accepts a low-level `PlanAuthority` argument; the verified authority
is embedded in the generated package. The capability advertisement is a trust
input: retrieve it over authenticated TLS for the intended executor or pin its
bytes or fingerprint out of band. See the
[3.0 upgrade guide](https://ds1sqe.github.io/type-bridge/guide/upgrade-3.0/)
for replacements for the removed 2.x surfaces.

## BigInt Rule

TypeDB `integer` is a signed 64-bit value (Rust `i64`), so an integer field
takes a `bigint`, not a `number`: `item.set({ stock: 9223372036854775807n })`.

Rows, `count()` and integer aggregates always return integer data as `bigint`,
including computed integers. Doubles remain `number`, including integral
doubles, and decimal strings are unchanged. Raw `executeQuery` keeps safe
integer tokens as `number` and uses `bigint` outside the safe range.
`JSON.stringify` needs a bigint replacer, for example:

```ts
JSON.stringify(result, (_key, value) =>
  typeof value === "bigint" ? value.toString() : value);
```

## Supported Runtime Operations

The package exposes database handles, step plans (reads, selections,
aggregates, inserts, puts, sets, deletes and links, alone or joined by
`plan(...)`), read and write blocks, explanation, raw TypeQL, and migrations.

The typed path does not expose a direct TypeDB driver or accept
caller-provided TypeQL; raw TypeQL goes through `executeQuery` and
`rawTransaction`. The native Rust compiler and validator own the semantic plan
and execution boundary. Use `npm run scope:probe` to verify the Node crate
stays inside that boundary.
