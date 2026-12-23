# TypeBridge development

## Product boundary

TypeBridge is a multi-language TypeDB application toolkit, not only a Python
ORM. One Rust semantic engine owns schema, query, migration, validation,
generation, ORM, and provider behavior. The repository exposes that engine
through:

- the `type-bridge` Python package;
- the `@type-bridge/node` TypeScript/Node package;
- the crates.io-distributed generated Rust SDK;
- the generated C SDK and ABI 3.0.0 shared runtime for Ubuntu 24.04 x86_64;
- the `type-bridge` workspace and migration CLI;
- the `type-bridge-server` container.

Keep those distribution identities distinct while preserving their shared
contracts.

The C SDK is distributed as signed GitHub release archives for the selected
Ubuntu 24.04 x86_64 shared-runtime matrix. The `type-bridge-c` implementation
crate remains private to Cargo; consumers install the runtime archive and
generate their own schema packages. See the [C SDK guide](docs/guide/c.md).

## Requirements

- Python 3.12–3.14; `.python-version` pins the local default to 3.13
- [uv](https://docs.astral.sh/uv/) for Python and workspace dependencies
- Rust 1.88+ for the public SDK and Rust workspace
- Node 18+ for the Node package; the primary development matrix uses Node 20
- CMake 3.20+ plus C17 and C++17 compilers when changing the C
  schema package or native runtime; Unix checks also require `pkg-config`
- TypeDB 3.16 for integration tests (the supported window is 3.16)
- Podman or Docker for the default isolated live suite

## Set up the source tree

```bash
uv sync --extra dev --extra docs
```

Before running the Rust tests with a fresh Cargo cache, prepare the workspace
and the generated consumers. The offline tests compile both consumer variants
with their own lockfiles, including a live client checked without a server.

```bash
cargo fetch --locked --manifest-path type-bridge-core/Cargo.toml
python scripts/ci/refresh_rust_consumer_locks.py --fetch offline live
```

The patched PyO3 0.29 binding supports the declared CPython 3.12–3.14 source
matrix directly and preserves the abi3-py312 wheel baseline. No forward-
compatibility override is required. The module retains its GIL requirement.

## Repository map

| Path | Responsibility |
| --- | --- |
| `type_bridge/` | Python connection facade and generated runtime projection APIs |
| `type-bridge-core/crates/` | Rust contracts, engines, ORM, bindings, CLI, and server |
| `type-bridge-core/crates/node/` | N-API boundary and TypeScript package |
| `type-bridge-core/crates/rust/` | Public generated-model Rust client |
| `type-bridge-core/crates/c/` | C projected-value and provider-lifecycle ABI runtime |
| `docs/` | MkDocs source, guides, maintainer contracts, and site assets |
| `examples/` | Split-YAML workspace and generated-package application examples |
| `tests/` | Python unit, integration, compatibility, contract, and parity tests |
| `scripts/` | Source-tree checks, generated files, and focused live runners |

Browse the live tree with `fd`, `rg --files`, or `ls`; do not maintain a
duplicated directory snapshot here.

## Architecture invariants

- Rust is the only semantic engine for typed plans, CRUD and schema behavior.
- Python and Node bindings marshal typed values and expose language-native
  facades; they do not reimplement schema, query, migration, or ORM rules.
- The generated C package and native C ABI share the same semantic engine.
  ABI 3.0 is the single supported build target, with one header
  and exact runtime dependencies. Rust owns schema admission, projected
  values, transactions, CRUD, queries, migration, canonical serialization,
  diagnostics, resource limits, and cancellation. Generated nominal models
  enforce package and role boundaries, and generated packages write statements
  of steps through `static inline` wrappers. The 2.x APIs, their
  Cargo feature and the compatibility headers are gone. All builds export
  exactly the functions declared in `type_bridge.h`.
  TypeBridge refuses non-empty ordered writes and rejects
  populated ordered roles written by other clients at hydration. Public C
  support is limited to the verified Ubuntu 24.04 x86_64 shared-runtime matrix;
  extending that matrix requires complete artifact and public-consumer checks.
- Generated files are projections of canonical schema authority and must not be
  edited by hand.
- Python applications use generated model steps with `db.read` and `db.write`.
  Stage steps in a read or write block for an explicit transaction. Use
  `raw_transaction` / `execute_query` for raw TypeQL. Compatibility suites
  exercise the private manager and query facades against the same Rust engine.
- Canonical `schema-migration` and `schema-migration-typedb` own migrations;
  the former independent `type-bridge-migration` executor is removed. SDKs
  execute migrations through generated catalogs.
- Split-YAML is the only active schema/model authoring authority. Python,
  TypeScript/Node, Rust, and C applications consume generated projections.
- Rust releases resolve a complete, version-locked crates.io graph.
- TypeBridge supports TypeDB 3.16 from 3.16.0-rc0, the reach of its
  embedded driver. The connection is the one version check:
  servers below 3.16.0-rc0 are refused with `provider_version_unsupported`, and
  servers newer than 3.16 are admitted with one warning per connection.
  Generated packages, the C runtime and migrations add no second gate. See
  [TypeDB integration](docs/development/typedb.md#server-and-driver-compatibility).
- `typedb-3.13.6/v1` is the only selectable semantic profile; its name is a
  frozen identifier, not a server requirement. The retired `typedb-3.12.1/v1`
  only replays recorded migration history.
- Release-specific compatibility, trust, resource-limit, and security
  boundaries are contracts, not illustrative prose.

See [Internals](docs/development/internals.md),
[Core engine](docs/development/core-engine.md), and the
[unified typed-query contract](docs/development/typed-query-contract.md) before
changing a shared boundary.

## Test and check

Live test and CI bootstrap fixtures assume the default TypeDB `admin`/`password`
credentials for their disposable servers.

Use the smallest focused check while iterating, then the scope-level check
before handoff.

Rust scope checks require cargo-audit 0.22.2. The shared CI/release gate
`bash scripts/ci/check_dependency_security.sh` audits the workspace and retained
consumer lockfiles against a freshly fetched database without target/severity
filters.
Vulnerabilities, unsoundness, yanked crates and audit errors block acceptance.
The retained TypeDB transport graph requires rustls-pemfile 2.2.0 through
tonic 0.12.3. RUSTSEC-2025-0134 reports it unmaintained, not vulnerable; that
informational finding remains visible without an advisory ignore. The TypeDB
driver and TypeQL also require chrono 0.4.45 and chrono-tz 0.9.0, reported
unmaintained (not vulnerable) by RUSTSEC-2026-0543 and -0555; the C
distribution gate adjudicates these three runtime findings exactly. The
build-only chrono-tz-build 0.3.0 (RUSTSEC-2026-0559) is outside the shipped
runtime closure.

The models and queries SDK conformance runners compare captured native plans
across their exposed bindings and against committed plan twins. To review an
intentional plan change, record candidates into a new directory outside the
checkout:

```bash
uv run python scripts/ci/run_sdk_conformance.py models \
  --semantic-profile typedb-3.13.6/v1 --expected-server-version 3.16.0-rc1 \
  --address localhost:1729 --http-port 8000 \
  --record-plan-candidates --output "$HOME/.cache/typebridge-model-plan-candidates"
```

This runs the same runtime, answer, coverage and cross-binding checks, then
publishes `plan-candidates/typedb-3.13.6_v1/` alongside the reports and witnesses.
It refuses candidates when bindings disagree and never updates committed twins.
Review each changed candidate and its cause before copying it to the suite's
`tests/contracts/sdk_conformance/<suite>/plans/` profile directory; rerun without
`--record-plan-candidates` to check the committed bytes. The profile name describes
shared semantics: TypeDB 3.16 uses `typedb-3.13.6/v1`, while the reports retain
the actual server version separately.

Facade builds validate metadata in the exact digest-verified PyPI publisher
image with networking disabled before cross-registry publication. PyPI uses
the pinned metadata-2.5-compatible publisher with Trusted Publishing and
attestations enabled.

```bash
# Default offline Python tests
uv run pytest

# Full source-tree suite; starts and removes an isolated TypeDB by default
./test.sh

# Offline-only Rust + Python + Node + C tiers
./test.sh --no-integration

# Scope-level CI mirrors
./scripts/check.sh rust
./scripts/check.sh python
./scripts/check.sh node
./scripts/check.sh c
./scripts/check.sh all

# Python quality checks
uv run ruff check .
uv run ruff format --check .
uv run pyright type_bridge/
uv run pyright tests/
```

Use `CONTAINER_TOOL=podman ./test.sh` or
`CONTAINER_TOOL=docker ./test.sh` to choose an engine. Use
`./test.sh --no-isolated` only when intentionally targeting an existing
TypeDB.

On the server lane that supports given rows, the live suite also runs
`uv run python scripts/ci/run_sdk_deadlines.py`. After building the C
shared library, Node binding and Python extension, you can run it alone
with `TYPEDB_ADDRESS` and `TYPEDB_HTTP_PORT` set. See
[the deadline fixture](docs/development/testing.md#sdk-transaction-deadlines).

Tests and scripts that run a nested Cargo build place it with one helper,
`tests/support/build_target.rs` (Rust) or `scripts/ci/test_build_target.sh`
(shell): `ACCEPTANCE_TARGET_DIR` when set, else a named subdirectory of
`CARGO_TARGET_DIR`, else that subdirectory of `type-bridge-core/target` or of
the test's temporary stage. The Python and TypeScript acceptance stages live
under `CARGO_TARGET_DIR` too. With an absolute `CARGO_TARGET_DIR` outside the
checkout, no `target/` directory appears inside it; route any new nested build
through the helper. Set only `CARGO_TARGET_DIR` for whole-suite runs:
`./test.sh`, `run_sdk_conformance.py` and `run_generated_live.py` own
`ACCEPTANCE_TARGET_DIR` and refuse an inherited one, which is meant for a
single focused `cargo test`.

Exact wheel, npm tarball, native-platform, multi-platform container, and
publication acceptance remains workflow-only. Local source checks do not
replace those gates. See [Testing](docs/development/testing.md) for suite
selection and environment variables.

The C release path uses `c-release.yml`: read-only verification
consumes successful same-source master CI artifacts and runs all SDK suites
and FULL-C acceptance. Protected promotion consumes that exact verification
run, signs the unchanged bytes and adds only absent or identical assets to
the ordinary GitHub draft. See the [C release procedure](docs/development/c-release.md)
for the selected Ubuntu 24.04 shared-runtime matrix, provenance, partial-upload
recovery and independent public acceptance required before claiming support.

Maintained Rust consumer locks have one offline regeneration path. Seeded
resolution preserves registry versions and checksums; ordinary refreshes change
only local package records:

```bash
python scripts/ci/refresh_rust_consumer_locks.py
python scripts/ci/refresh_rust_consumer_locks.py --check
```

The check also runs in `scripts/check.sh rust`. For a deliberate advisory update,
cache the chosen release first and use `--update PACKAGE` (or
`PACKAGE@OLD_VERSION` when Cargo needs a disambiguating package specification).
Repeat the flag for every registry package allowed to change; unexpected
transitive changes refuse the entire refresh. The tool stages all five consumer
graphs and verifies them before writing any lock. It compiles no Rust code.

## Documentation system

The site uses MkDocs Material:

- `mkdocs.yml` owns navigation, theme, Markdown extensions, and plugins.
- `docs/` contains authored pages and repository-owned assets.
- `scripts/gen_ref_pages.py` generates the Python API reference from
  `type_bridge/` docstrings and copies `CHANGELOG.md` into the site.
- `.github/workflows/docs.yml` performs the strict build and publishes the
  default branch to GitHub Pages.

When changing public behavior:

1. Update the relevant task guide and generated-reference docstring.
2. Keep long-lived page paths stable where practical.
3. Put every maintained page in `nav` or explicitly exclude non-site content.
4. Keep the root `README.md` at no more than 200 lines; route detail into docs.
5. Update project descriptions when positioning changes across README, MkDocs,
   and package metadata.
6. Build strictly:

   ```bash
   uv run --extra docs mkdocs build --strict
   ```

The public site is <https://ds1sqe.github.io/type-bridge/>.

## Change conventions

- Follow existing ownership boundaries and extend the correct shared API
  instead of adding facade-local workarounds.
- Keep the maintenance surface narrow. Extend existing entry points and shared
  harnesses before adding parallel scripts or version-specific scaffolding.
  Give common behavior one owner, keep genuine contract differences explicit,
  and remove superseded callers in the same change. Measure simplification by
  the places a future change must touch, alongside file and line counts.
- Add public API documentation where behavior or compatibility depends on it.
- Add inline comments only for non-obvious reasons.
- Use modern Python 3.12+ typing and project-specific Rust error types.
- Land tests with behavior changes.
- Keep temporary probes, generated reports, and verification notes in `tmp/`;
  it is ignored by Git.
- Preserve unrelated user changes in a dirty worktree.
- Do not stage, commit, push, publish, dispatch workflows, or mutate GitHub
  unless the current task authorizes it.

For deeper setup, container, IDE, and debugging guidance, see
[Development setup](docs/development/setup.md).

### Typing guards

Run `scripts/check.sh python` and `scripts/check.sh node` to check the public
SDK annotations and generated consumer fixtures. Each reviewed Python finding
or known-gap probe in `scripts/ci/public_any_allowlist.json` has an occurrence
`count` and an `owner` minor. When a fix lands, reduce its count or remove the
retired entry. Move a newly rejected Python call to the negative fixture.
For TypeScript, replace its known-gap marker with the expected diagnostic code
in `negative.ts` and delete the corresponding JSON probe entry.
