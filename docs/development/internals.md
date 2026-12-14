# TypeBridge internals

TypeBridge 3.0 has one active authoring path and one semantic engine:

```text
Split-YAML workspace
  -> strict Rust schema resolution
  -> one `schema generate` workspace snapshot
  -> compiled schema authority + canonical fingerprints
       -> generated Python / TypeScript / Rust projections with embedded authority
       -> optional configured source-free generic-server authority artifact
  -> package projection registration and exact generated values
  -> Rust ORM/query/migration/provider execution
  -> typed hydrated results
```

Target-language classes do not define schema. Generation is an offline
projection of canonical workspace bytes.

## Authority and evidence

`typebridge.yaml` selects a closed schema-set root, compatibility profile,
migration directory, binding outputs, optional
`artifacts.schema-authority.output`, and environments. Resolution produces
canonical compiled authority. Each generated package embeds:

- the versioned authority envelope, declared schema, and projection descriptor
  bytes;
- exact required capabilities, managed scope, and semantic profile;
- schema, projection, target, and package fingerprints;
- exact entity, relation, attribute, reference, field-token, and role-token
  identities;
- generated Python model steps or the corresponding CRUD and query facade for the binding.

Python and Node register those immutable bytes and exact emitted identities at
package import. Registration rejects forged classes, structural lookalikes,
changed fingerprints, duplicate/conflicting installations, and unbounded input.
Rust binds the same evidence through its generated `SchemaPackage`.

When configured for a generic-server deployment, the same generation snapshot
writes a byte-equivalent `typebridge.schema-authority/v1` artifact. Canonical
JSON is only its bounded language-neutral codec: it is never parsed as authored
schema or maintained independently. The server reconstructs all authority
through Rust constructors and trusts it: it does not export or compare the
live TypeDB schema, so a schema migration requires a server restart. Per
request it compares only, in memory, the connected server's semantic profile
with that authority and validates plans against its schema. It serves
the artifact and its fingerprint on demand at `GET /v3/authority` and
`GET /v3/authority/fingerprint`. Generated Python and TypeScript remote
sessions instead reconstruct their authority from private package evidence
and accept no authority-file argument.

Generated integration uses exact, projection-owned nominal classes. Package
registration, model ownership and role tokens retain that identity through
validation and hydration.

## Rust ownership

The principal layers are:

| Layer | Responsibility |
| --- | --- |
| `contract` | Stable schema/query/runtime wire identities and limits |
| `schema` | Split-YAML resolution and projection facts |
| `schema-codegen` | Deterministic Python, TypeScript, Rust and C emitters |
| `query` | Immutable query authority, validation, and lowering |
| `schema-migration` / `schema-migration-typedb` | Canonical migration planning, state, and TypeDB execution |
| `orm` | Generated projection CRUD, query, hydration, and transactions |
| `typedb-runtime` | Retained TypeDB provider routing and lifecycle |
| `python` / `node` / `rust` / `c` | Language boundaries over the shared engine |

Bindings validate target-language types and snapshot hostile byte inputs before
crossing FFI. They do not reimplement schema meaning, query semantics, limits,
or provider selection.

## Generated reads and writes

Generated Python models construct steps. Model fields and role bindings refer
to the installed package. The connection submits the composed program for
native validation, execution and hydration. The other SDKs also expose managers
over the shared ORM. See [Python bindings](../guide/models.md#python-bindings).

Field and role tokens retain their owner and session. Query preparation lowers
the complete immutable graph once in Rust, authenticates the prepared request,
and applies the same result-shape validation for direct and remote execution.
Bindings expose language-native typed builders without embedding pre-authored
plan bytes.

Python raw TypeQL builders (`Query`, `QueryBuilder`) are removed in 3.0.
Generated packages own typed query construction; explicit raw TypeQL text
executes through `Database.execute_query`.

## Transactions and lifecycle

On the manager and query-session surfaces, a database handle owns a
bounded operation transaction; a caller-owned transaction groups several
operations atomically. Native database, transaction, prepared-request, and
reply handles are one-shot/lease-aware and reject use after close or consume.

The runtime discovers the exact server version or accepts an explicit
declaration. It supports only TypeDB 3.16 from `3.16.0-rc0` and refuses
older servers at connect. It admits newer lines with a warning per
connection. Every connection uses the same embedded driver (band 10). See
[TypeDB integration](typedb.md).

## Migration and archive separation

Active change authority is the workspace migration flow:

```text
migration make -> plan -> apply -> verify
```

Python/JSON archive recovery, sidecar conversion, and archive adoption are
removed in 3.0. Adopt frozen histories with 2.3.x first. Existing canonical
adopted histories retain their permanent ledger and anchor checks. Historical
TOML conversion requires 2.3.x before upgrading; 3.0 uses Split-YAML.

## Compatibility and release closure

The release graph is closed:

- TypeBridge product crates share the exact product version.
- TypeDB band 10 (protocol 8.3) is the only active provider.
- Python, npm, and Cargo archive validators inspect exact member sets and
  reject removed authoring/provider payloads.
- Native notices are generated from the packaged Cargo graph.
- Registry preflight distinguishes immutable pre-existing provider crates from
  new release keys and verifies official checksums.

The executable operation inventory and removal map are the audit authority for
1:1 parity. A deleted handwritten test family is acceptable only when every
operation maps to generated evidence or a separately retained query/archive
contract.

Legacy caller-owned query nodes and String compiler adapters are removed.
The core adapter owns official TypeQL parsing and rendering. Typed operations
lower directly to checked adapter nodes; no compatibility AST is reconstructed.
The frozen schema reader is internal compatibility machinery for adopted-genesis
and shadow comparisons, not an SDK authoring API. Scalar formatting and
historical migration match fragments retain checked official-AST conversion.

Typed read lowering builds opaque adapter nodes for patterns, local functions,
modifiers, document fetches and execution bounds. The adapter renders the
complete pipeline. Canonical plan bytes and driver given-row values retain
their existing contract. Pre-change query snapshots compare official ASTs
for each captured plan and invocation.

## Change checklist

When changing a shared operation:

1. Change the Rust contract/engine first.
2. Update each generated facade that advertises it.
3. Regenerate type/runtime acceptance fixtures.
4. Add hostile boundary cases and live materialization evidence.
5. Update the cross-language operation inventory.
6. Inspect release artifacts so private implementation does not become public.

See [Testing](testing.md), [typed-query contract](typed-query-contract.md), and
[Rust generated parity](rust-generated-parity.md) for executable evidence.

Active schema emitters and readers use the same official-AST adapter.
Existing snapshot and migration bytes keep their checksums;
new artifacts use official-AST rendering. Caller-owned function bodies retain
their exact bytes after official validation; headers use AST rendering, and
restored output must reparse to the same AST. This preserves provider-export
fingerprints for commented function bodies. Change detection compares typed
schema structures or managed semantic fingerprints, independently of text
formatting. Snapshot integrity still hashes the actual stored bytes.

Migration execution belongs to `schema-migration` and its TypeDB provider.
The provider retains a read-only importer for the frozen legacy ledger; the
independent legacy executor and state writers are removed. ORM schema sync
and its legacy writer guard are removed; no ORM path defines schema.
