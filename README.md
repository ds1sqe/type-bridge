<p align="center">
  <img src="https://raw.githubusercontent.com/ds1sqe/type-bridge/master/docs/assets/typebridge-hero.svg" alt="TypeBridge connects typed Python, TypeScript, and Rust applications to TypeDB through one semantic engine." width="100%">
</p>

<p align="center">
  <a href="https://github.com/ds1sqe/type-bridge/actions/workflows/ci.yml"><img src="https://github.com/ds1sqe/type-bridge/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://pypi.org/project/type-bridge/"><img src="https://img.shields.io/pypi/v/type-bridge.svg" alt="PyPI"></a>
  <a href="https://www.npmjs.com/package/@type-bridge/node"><img src="https://img.shields.io/npm/v/%40type-bridge%2Fnode.svg" alt="npm"></a>
  <a href="https://crates.io/crates/type-bridge"><img src="https://img.shields.io/crates/v/type-bridge.svg" alt="crates.io"></a>
  <a href="https://ds1sqe.github.io/type-bridge/"><img src="https://img.shields.io/badge/docs-TypeBridge-67e8f9" alt="Documentation"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-8b5cf6.svg" alt="MIT license"></a>
</p>

TypeBridge is a typed application toolkit for [TypeDB](https://typedb.com/).
A versioned Split-YAML workspace is the schema authority. TypeBridge validates
that workspace and generates Python, TypeScript/Node, Rust, and C bindings that
share one Rust-owned schema, query, migration, validation, and ORM engine.

TypeBridge 3.0 supports only **TypeDB 3.16**, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect. Follow the
[upgrade guide](https://ds1sqe.github.io/type-bridge/guide/upgrade-3.0/)
before switching an existing application from 2.3.x.

## One system, four generated SDKs

| Surface | Generated application API | Distribution |
| --- | --- | --- |
| Python | Pydantic models, typed steps, direct/HTTP transactions | [`type-bridge`](https://pypi.org/project/type-bridge/) |
| TypeScript / Node | Step model values, plans, direct and proxy reads and writes | [`@type-bridge/node`](https://www.npmjs.com/package/@type-bridge/node) |
| Rust | Schema-bound create/model types, async CRUD and immutable queries | [`type-bridge`](https://crates.io/crates/type-bridge) |
| C | Generated nominal models, transactions, direct/remote queries | [Ubuntu 24.04 x86_64 shared runtime](https://ds1sqe.github.io/type-bridge/guide/c/) |
| CLI | Split-YAML checks, migrations, and all four projections | Python package or standalone Linux archive |
| Server | Remote staged query execution over the same generated contract | `ghcr.io/ds1sqe/type-bridge-server` |

TypeBridge preserves TypeDB concepts directly: independent attributes,
entities, relations, roles, inheritance, cardinality, ordering, keys, and
uniqueness remain typed from schema through hydrated results.

## Start from Split-YAML

Install the CLI and Python runtime:

```bash
pip install type-bridge
```

Create `typebridge.yaml`, a schema-set manifest, and one or more schema
fragments. Configure the generated package output in the workspace, then run:

```bash
type-bridge --manifest typebridge.yaml schema check
type-bridge --manifest typebridge.yaml schema generate
type-bridge --manifest typebridge.yaml migration make --name initial
type-bridge --manifest typebridge.yaml migration apply --environment development
```

One generation snapshot writes every configured Python, TypeScript, Rust, and C
package. Generated packages privately embed the verified authority used by
their typed reads and writes, so ordinary applications never
configure or read an external authority JSON. A workspace deploying the optional
generic server can additionally configure `artifacts.schema-authority.output`;
the server mounts that generated, source-free artifact instead of compiling
YAML or accepting a user-maintained JSON schema.

Use generated steps to write a person and read adults through a connected
handle `db`:

```python
from app_models import Person

(ada,) = db.write(Person.put(person_id="ada", age=36))
adults = db.read(Person.where(Person.age >= 18).sort(Person.person_id).limit(100))
```

Continue with the [Python quick start](https://ds1sqe.github.io/type-bridge/getting-started/quickstart/),
[Split-YAML reference](https://ds1sqe.github.io/type-bridge/guide/split-yaml-v1/),
and [data guide](https://ds1sqe.github.io/type-bridge/guide/data/).

## TypeScript / Node

```bash
npm install @type-bridge/node
```

Import application models from the generated package and connection primitives
from `@type-bridge/node`. A generated model is a value that builds plans;
nothing is sent until `read` or `write` fires one:

```ts
import { Database } from "@type-bridge/node";
import { Person } from "./generated/models/index.js";

const db = Database.connect("localhost:1729", "example", {
  username: "admin",
  password: "password",
});
await db.write(Person.put({ personId: "ada", age: 36n })); // Person[]
const people = await db.read(Person.where(Person.age.ge(18n)).limit(100)); // Person[]
```

See the [TypeScript/Node guide](https://ds1sqe.github.io/type-bridge/guide/typescript/)
for plans, transactions, and direct/proxy connections.

Integer data in rows, counts and aggregates is always `bigint`, including
computed integers; doubles remain `number`. Raw queries
keep safe integers as `number` and use `bigint` outside the safe range.
For JSON, use a bigint replacer such as
`(_key, value) => typeof value === "bigint" ? value.toString() : value`.

## Rust

The same workspace emits a schema-bound Rust crate. The generated SDK uses
Rust 1.88+ and the crates.io `type-bridge` runtime:

```toml
[dependencies]
type-bridge = "3"
```

Follow the [Rust client guide](https://ds1sqe.github.io/type-bridge/guide/rust/)
for generation, direct execution, transactions, and remote queries.

## C

TypeBridge 3.0 ships a C ABI 3.0 shared runtime and standalone CLI for
Ubuntu 24.04 on x86_64 GNU/Linux. Generate an application schema package from
Split-YAML, then link C17 or C++17 consumers with CMake or pkg-config.

See the [C SDK guide](https://ds1sqe.github.io/type-bridge/guide/c/) for signed
archives, installation, generation, and the exact supported matrix.

## Documentation

- [Install a surface](https://ds1sqe.github.io/type-bridge/getting-started/installation/)
- [Model data in Split-YAML](https://ds1sqe.github.io/type-bridge/guide/models/)
- [Read and write generated models](https://ds1sqe.github.io/type-bridge/guide/data/)
- [Manage schemas and migrations](https://ds1sqe.github.io/type-bridge/guide/schema-workflows/)
- [Run the query server](https://ds1sqe.github.io/type-bridge/guide/server-container/)
- [Browse the Cargo package index](https://ds1sqe.github.io/type-bridge/guide/cargo-packages/)
- [Upgrade to 3.0: compatibility and removals](https://ds1sqe.github.io/type-bridge/guide/upgrade-3.0/)

## Development

```bash
uv sync --extra dev
uv run pytest
./test.sh
./scripts/check.sh all
uv run --extra docs mkdocs build --strict
```

See [DEVELOPMENT.md](DEVELOPMENT.md) for repository boundaries and verification.

## License

TypeBridge-authored code is MIT licensed. Native artifacts also include
third-party TypeDB components under Apache-2.0 and MPL-2.0; exact notices ship
with each artifact.
