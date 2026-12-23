---
name: type-bridge
description: Build, migrate, query, or operate TypeDB applications with TypeBridge across Python, TypeScript/Node, generated Rust, Split-YAML schema workspaces, immutable typed queries, and the TypeBridge server. Use when defining TypeDB models, implementing CRUD or queries, generating SDKs, managing schema migrations, selecting a TypeBridge language surface, or troubleshooting TypeBridge compatibility and runtime behavior.
---

# Use TypeBridge

Treat TypeBridge as a multi-language TypeDB application toolkit. One Rust
semantic engine owns schema, query, migration, validation, code generation,
ORM, and provider behavior. Python and Node expose language-native facades;
generated Rust applications and the query server consume the same contracts.

## Choose the surface

| Task | Surface | Read first |
| --- | --- | --- |
| Build a Python application | `type-bridge` | `getting-started/quickstart.md`, `guide/models.md`, `guide/data.md` |
| Build a Node application | `@type-bridge/node` | `guide/typescript.md` |
| Build a Rust application | generated schema crate + `type-bridge` | `guide/rust.md` |
| Own a canonical schema | Split-YAML workspace and CLI | `guide/schema-workflows.md`, `guide/split-yaml-v1.md` |
| Run remote queries | TypeBridge server | `guide/server-container.md`, `guide/typed-queries.md` |
| Upgrade an existing app | compatibility guides | `guide/upgrade-3.0.md`, `guide/migrations.md` |

Resolve these paths relative to this file when the repository documentation is
available. Otherwise use <https://ds1sqe.github.io/type-bridge/>.

## Start every task

1. Determine whether the target is this repository or an application consuming
   TypeBridge.
2. Inspect the target's `pyproject.toml`, `package.json`, `Cargo.toml`,
   `typebridge.yaml`, and schema files as applicable. Do not assume the
   documentation branch matches the installed version.
3. Identify the language surface, TypeBridge version, TypeDB server version,
   and whether execution is direct or remote.
4. Identify the canonical Split-YAML workspace. Treat existing TypeQL or
   released Python/Node declarations as migration input, never as a second
   active writer for the same scope.
5. Read only the relevant guide pages from the routing table before changing
   an API boundary.
6. Implement through the language facade and let the Rust engine own semantic
   validation.
7. Verify the focused behavior, then run the surface-level check.

When working in this repository, read `../DEVELOPMENT.md` first. Locate public
behavior in these ownership areas:

| Boundary | Source |
| --- | --- |
| Python facade | `../type_bridge/` |
| Shared engines and contracts | `../type-bridge-core/crates/` |
| TypeScript/Node facade | `../type-bridge-core/crates/node/` |
| Public Rust client | `../type-bridge-core/crates/rust/` |
| Schema generation | `../type-bridge-core/crates/schema-codegen/` |
| Tests and parity contracts | `../tests/` |

## Preserve the contracts

- Keep Rust as the only semantic engine. Do not implement schema, query,
  migration, validation, or ORM rules independently in Python or TypeScript.
- Use Split-YAML as the sole active desired-schema authority. Applications
  consume generated packages, immutable queries, and staged plans.
- Treat generated Python, TypeScript, Rust, and C files as projections. Regenerate
  them after schema changes; do not edit them by hand.
- Apply the schema migration before inserting application data.
- Use attribute instances at typed model boundaries.
- Use JavaScript `bigint` for TypeDB integer values.
- Resolve the Rust SDK from crates.io.
- Preserve exact compatibility, deprecation, remote-trust, and resource-limit
  behavior from the relevant guide.

## Model TypeDB semantics directly

- Define attributes as reusable independent types. Let entities and relations
  own them.
- Mark stable identity with Split-YAML `key: true` and non-key uniqueness with
  `unique: true`.
- Express optional and repeated ownership with explicit `card` bounds.
- Put `ordered` and `distinct` on the exact ownership or role edge that carries
  those semantics.
- Keep relates-side and plays-side cardinalities separate.
- Use abstract schema types and explicit `sub` edges for polymorphic contracts.
- Treat schema labels as authority; target-language names are generated
  projections.

Define relation roles and owned attributes in Split-YAML:

```yaml
format: typebridge.schema/v2
attributes:
  name: { value: string }
  age: { value: integer }
entities:
  person:
    owns:
      name: { key: true }
      age: { card: { min: 0, max: 1 } }
  company:
    owns:
      name: { key: true }
relations:
  employment:
    relates:
      employee: { card: 1 }
      employer: { card: 1 }
plays:
  person:
    employment: { employee: {} }
  company:
    employment: { employer: {} }
```

Read `guide/attributes.md`, `guide/entities.md`, `guide/relations.md`, and
`guide/cardinality.md` before implementing inheritance, overridden roles,
ordered values, schema metadata, or unusual cardinality.

## Python workflow

Install Python 3.12–3.14 support:

```bash
pip install "type-bridge==3.0.0rc0"
```

Apply the reviewed migration and generate the package. With a connected
handle `db`, put a person by their declared name key and read the adults:

```python
from app_models import Person

db.write(Person.put(name="ada", age=36))
adults = db.read(Person.where(Person.age >= 18))
```

For changes to one target, bind it with `Person.get("ada")` and fire
`set(...)` or `delete()` with `db.write(...)`. For an atomic sequence, stage
steps in `with db.write() as tx` and read each result after exit. Use role
bindings and `select(...)` for joins. See the [Python quick start](getting-started/quickstart.md)
and [model guide](guide/models.md).

Change schema through Split-YAML and a reviewed migration. Never recreate a
database to resolve a conflict without explicit authorization for data loss.
Use raw TypeQL when generated steps cannot express the operation.

With a generated Python proxy handle, the staged transaction sends its stack
to `/v3/staged` at commit.

In TypeScript, use `where`, `select` and `cross` for connected matches and
explicit cross joins. Compose steps with `plan(...)` from the generated
package. Keep handles, tokens and models within the package that issued them.
A `Database` or the `ProxyConnection` from `await connectProxy(url)` executes
the plan with `read` or `write`. Use `proxy.write(plan)` for one plan or
stage several in a write block for one `/v3/staged` exchange. The connection
verifies the signed reply. If the commit outcome is unknown, read by key
before retrying. Both packages use their embedded authority.

## TypeScript and Node workflow

```bash
npm install @type-bridge/node@3.0.0-rc0
```

```ts
import { Person } from "./generated/app-models/dist/index.js";
import { Database } from "@type-bridge/node";

const db = Database.connect("localhost:1729", "example");
await db.write(Person.put({ name_: "ada", age: 36n })); // Person[]
const adults = await db.read(Person.where(Person.age.ge(18n)).limit(100)); // Person[]
```

Import models and the step functions (`plan`, `select`, `cross`, the
aggregates) from the generated package, and `Database` and the errors from
`@type-bridge/node`. Consult `guide/typescript.md` for database lifecycle,
integer `bigint` values, plans, transactions, and generation.

Use scheme-free `host:port` addresses by default. Keep URI scheme and
`tlsEnabled` consistent. Require `tlsEnabled: true` when supplying
`tlsRootCa`. Close `Database` handles when finished, but do not treat
synchronous `close()` as an out-of-band cancellation mechanism for a native
call occupying the event-loop thread. Bound reads and writes with
`db.withLimits(...)` and its `timeoutMilliseconds`.

## Canonical schema and generation workflow

For new multi-language systems:

```bash
type-bridge --manifest typebridge.yaml schema check
type-bridge --manifest typebridge.yaml schema generate
type-bridge --manifest typebridge.yaml migration make --name initial
type-bridge --manifest typebridge.yaml migration plan
type-bridge --manifest typebridge.yaml migration apply --environment development
```

Keep credentials in environment references, not committed workspace files.
Review a migration plan before applying it. Generation is offline and does not
change TypeDB.

Use this lifecycle:

1. Validate the schema set and workspace offline.
2. Generate every configured language package from that checked snapshot.
3. Create a named migration.
4. Review its TypeQL, plan, and destructive classifications.
5. Apply only in an environment whose policy permits migration.
6. Verify the resulting database and journal state.
7. Commit Split-YAML, `typebridge.yaml`, migrations, and generated packages
   together when the repository tracks generated outputs.

Treat `schema check`, migration planning, and generation as read-only with
respect to TypeDB. Only the explicit connected migration commands mutate the
managed schema. Split-YAML is the sole schema authoring authority. Historical
TOML conversion requires TypeBridge 2.3.x before upgrading to 3.0.

Configure every projection target in `typebridge.yaml`, then generate them from
the same checked workspace. No standalone JSON is required for generated
managers or package-owned query sessions.

If deploying the generic server, configure its authority artifact alongside the
bindings and commit it with the other generated outputs when the repository
tracks them:

```yaml
artifacts:
  schema-authority:
    output: generated/schema-authority.json
```

```bash
type-bridge --manifest typebridge.yaml schema check
type-bridge --manifest typebridge.yaml schema generate
```

One generation snapshot embeds compiled authority into every configured
package and, when configured, writes the byte-equivalent server artifact. Its
canonical JSON is an internal, source-free deployment codec, not a
user-maintained schema input.

## Rust and server boundaries

Use Rust 1.88 or newer. Bind the generated schema package to the database
before using generated models. Follow `guide/rust.md` for the dependency,
connection, transaction, CRUD, and remote-query forms.

Classify Rust SDK failures through `Error::category()`, `code()`, `path()`,
`details()` and `commit_failure()`; do not parse display messages. Preserve those
fields across direct and remote execution. In a caller-owned
`ProxyExchange`, wrap transport failures with `Error::remote` and a
stable lowercase snake-case code.

Use the server container only with the configuration, TLS, generated
`schema_authority_file`, explicit `authority_mode`, resource limits, and
immutable digest described in `guide/server-container.md`. Scope and semantic
profile come from the verified artifact rather than duplicate server settings.
The client owns remote transport, authentication, retry, and
capability-advertisement trust.

## Diagnose failures by boundary

| Symptom | Check |
| --- | --- |
| Connect or protocol failure | TypeDB 3.16 (from `3.16.0-rc0`), address, credentials and TLS options. Older servers are refused at connect. |
| Feature rejected before I/O | Provider capabilities and input row transport |
| Schema conflict | Existing types and migration history; do not jump to force recreation |
| Missing type during CRUD | Ensure the schema migration was applied before data operations |
| Relation player cannot be matched | Supply a hydrated IID or every key attribute |
| Node integer rejected | Use `bigint`, not JavaScript `number` |
| Generated model mismatch | Regenerate from the canonical schema and compare schema identity/fingerprint |
| Typed-query owner/session error | Recreate fields, roles, and variables from the same model owner and session |
| Remote reply rejected | Check embedded schema authority, capabilities, executor epoch, signature, deadline, and size limits |
| Closed-handle failure | Do not reuse a closed database or transaction; inspect lease ownership |

Read `development/typedb.md` before changing compatibility or provider
behavior. Read `development/typed-query-contract.md` before changing shared
typed-query semantics. Preserve structured diagnostics rather than replacing
them with facade-local generic errors.

## Verify changes

Select checks by changed surface:

| Change | Minimum verification |
| --- | --- |
| Python facade or models | focused `uv run pytest …`, then `./scripts/check.sh python` |
| Node facade or declarations | focused npm test/typecheck, then `./scripts/check.sh node` |
| Rust engine or SDK | focused Cargo test, then `./scripts/check.sh rust` |
| Schema generation | target acceptance test plus Python/TypeScript/Rust/C projection checks |
| Documentation or skill | `uv run --extra docs mkdocs build --strict` and skill validation |
| Cross-surface semantics | parity/contract tests plus `./test.sh` when live TypeDB behavior changes |

Use `./test.sh` for the full isolated source-tree suite with TypeDB. Exact
wheel, npm tarball, native-platform, container, and publication acceptance
remains workflow-only.

Before reporting completion:

- confirm generated files and documentation match the implemented surface;
- confirm no compatibility or deprecation promise was broadened accidentally;
- report which source and live tiers ran;
- distinguish local source checks from workflow-only artifact acceptance.
