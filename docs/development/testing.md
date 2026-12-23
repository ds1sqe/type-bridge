# Testing TypeBridge

Current FULL-SDK acceptance is governed by the machine-readable capability
manifest and versioned sdk contracts. A clean Split-YAML workspace must
generate Python, TypeScript/Node, and Rust packages that perform every accepted
operation for that binding. The old operation inventory is retained cutover
evidence and a manifest seed, not current acceptance authority. Handwritten
schema declarations are not test fixtures for active application behavior.

## Test tiers

### Fast offline tests

```bash
uv run pytest
```

The default marker expression excludes live integration, proxy, and benchmark
tests. It includes Python unit tests plus compatibility, artifact, release,
inventory, and generated-package contract tests.

### Generated-package acceptance

The schema-codegen suite emits fresh packages and checks their target-language
types and runtime behavior:

```bash
cargo test -p type-bridge-schema-codegen
```

Key evidence:

- `crates/schema-codegen/tests/acceptance/` — generated Python type/runtime checks
- `crates/schema-codegen/tests/typescript_acceptance/` — generated TypeScript checks
- `crates/schema-codegen/tests/rust_acceptance.rs` — external generated Rust crate
- `crates/schema-codegen/tests/c_emitter.rs` — deterministic internal C package
  and strict installed-compiler checks
- `tests/contracts/sdk_conformance/manifest.json` — capability,
  proof-profile, binding-state, and transition authority
- `tests/contracts/sdk_conformance/<suite>/` — executable catalogs,
  journeys, report schemas, and evidence contracts
- `tests/fixtures/generated-only-operation-parity-inventory.json` — retained
  generated-only cutover evidence and manifest seed
- `tests/fixtures/handwritten-operation-removal-map.json` — frozen mapping from
  removed test families to generated successors or separately retained query
  contracts

The five suite directories are `queries`, `models`, `administration`,
`serialization`, and `artifacts`. Queries includes the former smoke rows.
Each suite selects a TypeDB profile; administration regenerates a native
four-migration copy for non-default profiles. Suite producers, report formats
and predecessor rules are documented in
`tests/contracts/sdk_conformance/README.md`.

### Node package checks

```bash
cd type-bridge-core/crates/node
npm run build
npm run test:unit
npm run test:dts
npm run smoke:package
```

The package smoke validates the packed tarball, not only the source tree. The
public package must contain generated-runtime, query, connection, and native
surfaces and reject descriptor/model factory payloads.

### Rust workspace checks

```bash
cd type-bridge-core
cargo fmt --all -- --check
cargo test --workspace
```

Generated projection live acceptance additionally exercises a dependency-
isolated consumer crate, preventing success through workspace-private paths.

### C SDK and runtime checks

```bash
./scripts/check.sh c
```

This source-only gate emits a generated C package, installs the private runtime
and generated package into an isolated prefix, discovers both with CMake, and
compiles and runs a clean C17 consumer on the current native host. It also
compile-checks the installed public headers as C++17. Its platform branches
fail closed unless GCC/g++ and Clang/clang++ are available on Linux,
Clang/clang++ are available on macOS, or both MSVC and clang-cl are available
on Windows. Current accepted evidence covers the native-host run; the
configured hosted macOS and Windows lanes remain unverified and cannot support
platform claims. Linux additionally runs address/undefined-behavior sanitizers
and checks the Rust-owned C boundary on MSRV 1.88. ABI 3.0 coverage includes
verified flat and chunked schema packages, projected values/models, synchronous
runtime, policy-aware database and distinct read/write transactions,
cancellation, classified commit outcomes, parent/child ownership, generated
nominal exact entity and relation CRUD/count, homogeneous atomic mutation
batches, and closed role-player unions. It also covers bounded generated create
arguments and the native streaming create builder, plus the generated nominal
query, reduction, schema-function, and caller-owned remote-transport facades.

The full integration suite runs the ordinary generated C17 CRUD and typed-query
consumer and strict generated C17/C++17 ABI 3.0 consumers on the
3.16 lane. The successor lane leaves
ordered attributes and ordered role-player lists empty and therefore does not
claim live list-instance evidence. These checks do not make C a supported SDK
or release artifact.

### Live integration

```bash
./test.sh         # live tier on TypeDB 3.16, the tested server
./test.sh --tls   # the same, with the TLS lane
```

The live tier creates and removes its own isolated TypeDB 3.16 (today
`3.16.0-rc1`) and runs under the semantic profile `typedb-3.13.6/v1`; see
[TypeDB integration](typedb.md#server-and-driver-compatibility) for the
supported window. The offline tiers run once.
`--no-integration` runs offline Rust, Python, Node, and C SDK and runtime
tiers. `--no-isolated` uses an existing server; its version picks the lane.

The live tier runs the Rust ORM, production staged server and generated Rust;
Python and Node integration and generated projections; SDK report fan-in and
projected exact-live parity; the C runtime and generated C CRUD; the staged C
ABI plans and the four-language writes suites; and the CLI workspace and
migration recovery lifecycles. Steps bound to the SDK conformance contracts
run because the SDK version matrix pairs `typedb-3.13.6/v1` with the lane's
server. TLS steps (`--tls`) assert the band-10 driver and apply a workspace
migration.

A compiled generated C17 consumer independently
verifies the detected server version and exercises read close, write commit,
rollback, active-write close, and parent-in-use behavior. A separate generated
C17 consumer exercises the exact Person and Membership database/read/write
CRUD paths, immutable typed queries, reductions and grouping, schema-function
calls, caller-owned remote transport, structured diagnostics, cancellation,
limits, and explicit query-resource close; it ends with every created resource
deleted. The ABI 3.0 lane compiles one generated consumer as both C17
and C++17, exercises both package-admission forms, policy entries, keyed entity
and relation batches, unkeyed IID lifecycles, and later-row rollback, then
removes its isolated database before evaluating process assertions. These
remain internal foundation evidence, not a public C support or distribution
claim.

The generated live journeys cover, where advertised by each binding:

- exact scalar, optional, multivalue, reference, and role-player construction;
- entity and relation insert/put/read/update/delete, batches, and atomicity;
- concise filters, including double-underscore field names and explicit lookup
  disambiguation;
- hooks, key fallback, IID predicates, subtype hydration, and transactions;
- immutable owner-aware field/role queries, rows/pages/count/existence,
  aggregation/grouping, and remote materialization.

### SDK transaction deadlines

The live suite runs `scripts/ci/run_sdk_deadlines.py` on the lane
that supports given rows. The server fixture creates a separate
database and loopback relay for each combination of SDK and transport.
Python, Node, Rust and C use their public transaction handles on both
the direct connection and the proxy.

Each client delays one call by two seconds under a one-second
deadline and checks the timeout and phase timestamps. With the
deadline disabled it delays one call by 61 seconds and commits.
After the clients finish, the fixture checks the stock, price,
balance and purchase count and deletes its databases. The runner
requires exactly one purchase per database, so skipping a client
fails the check. Allow a little over two minutes after compilation.

For a focused run, build the same SDKs as the live suite and set
`TYPEDB_ADDRESS` and `TYPEDB_HTTP_PORT` for your test server, then run
`uv run python scripts/ci/run_sdk_deadlines.py`. The runner assigns
`TB_DEADLINE_FIXTURE_DIR` to its child processes.

## Writing tests after the cutover

For an application operation:

1. Add the schema fact to a Split-YAML fixture.
2. Generate or use immutable generated evidence.
3. Exercise exact generated classes/tokens through the public binding.
4. Update the capability manifest and the applicable sdk catalog,
   journey, report schema, and evidence producers when the accepted contract
   expands; do not treat the retained operation inventory as mutable authority.
5. Run the equivalent bindings that advertise the operation.

Do not subclass private query-engine classes, build runtime descriptors by
hand, or widen generated values to `object`/`Any`. Exercise generated queries
and staged plans through their public binding APIs.

Historical migration fixtures are read-only evidence. Existing adopted
canonical histories retain ledger and anchor verification; new archive
adoption and TOML conversion require TypeBridge 2.3.x before upgrading.
Historical fixtures are never active authoring authority.

## Release and artifact gates

Source tests do not prove publication parity. Release acceptance separately
builds and inspects:

- Python facade wheel/sdist and native wheels;
- the npm tarball and its platform binaries;
- the exact 18-crate Cargo archive set;
- native notices and provider provenance;
- the server container and registry identities.

Hostile artifact tests inject removed modules, provider-band payloads, symlink
escapes, version drift, and missing graph members and require the validators to
reject them.

## Quality and documentation

```bash
uv run ruff check .
uv run ruff format --check .
uv run pyright type_bridge/
uv run pyright tests/
uv run --extra docs mkdocs build --strict
```

When a generated API changes, update the generated acceptance evidence,
declaration baselines, user guide, capability manifest, and applicable
sdk contracts together. Keep the old operation inventory as retained
cutover evidence.

The live Python docs test executes the Markdown blocks in page order against
generated packages on direct and HTTP connections. It includes the README,
quick start, task guides and current maintainer examples. With a configured
live server, run `uv run pytest -m integration tests/integration/schema/test_python_docs_live.py`.
The 2.x upgrade instructions and recorded compatibility transcripts have their
own SDK versions and evidence.

### Native manager statement fixtures

Regenerate the ORM's native manager TypeQL captures from its deterministic
mock-provider suite after changing shared lowering:

```bash
TYPE_BRIDGE_UPDATE_PLAN_FIXTURES=1 cargo test \
  --manifest-path type-bridge-core/Cargo.toml \
  -p type-bridge-orm --test projected_batch_executor
```

Run the command again without the environment variable to check the recorded
statements. The helper writes only the fixture selected by each test.

The schema integration tier runs the size-16 chain/star complex-query fixture
through Python, Node, Rust and C, alongside generated projection acceptance:

```bash
USE_DOCKER=false TYPEDB_ADDRESS=localhost:1729 TYPEDB_HTTP_PORT=8000 \
uv run pytest tests/integration/schema/test_query_complex_live.py -m integration -q
```

CI's Python schema integration job installs the Node consumer dependencies and
uses the same existing TypeDB service for all four SDKs. Install the repository
Python/dev and Node dependencies before running it locally. The standalone
`tests/live/query_complex/run.py --size N` command retains parameterized data
sizes for scaling measurements; see its README for multi-server invocation.
