# Generated-only examples

These examples start with one Split-YAML workspace, generate application
bindings, and use those bindings for data and queries. No Python or Node class
is used as schema authority.

TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect.

## Generate the bindings

From the repository root:

```bash
type-bridge --manifest examples/typebridge.yaml schema check
type-bridge --manifest examples/typebridge.yaml schema generate
type-bridge --manifest examples/typebridge.yaml migration make --name initial
type-bridge --manifest examples/typebridge.yaml migration apply --environment development
```

Set `TYPEDB_USERNAME` and `TYPEDB_PASSWORD` for the local TypeDB server before
the connected `migration apply` command. The preceding check, generation, and
migration authoring commands remain offline.

The manifest emits Python, TypeScript, and Rust packages from one captured
workspace. Each package embeds the verified schema authority used by its generated operations.

For the Python examples, expose the generated package and run any journey:

```bash
export PYTHONPATH="$PWD/examples/generated/python${PYTHONPATH:+:$PYTHONPATH}"
uv run python examples/basic/crud.py
uv run python examples/basic/crud_02_insert.py
uv run python examples/basic/crud_03_read.py
uv run python examples/basic/crud_04_update.py
uv run python examples/basic/crud_05_filter.py
uv run python examples/basic/crud_06_aggregate.py
uv run python examples/basic/crud_07_delete.py
uv run python examples/basic/crud_08_put.py
uv run python examples/advanced/crud_07_chainable_operations.py
uv run python examples/advanced/query_01_expressions.py
```

The scripts import model classes, step operations and connection factories from
`app_models`, the generated package.

## Where schema concepts live

- [`schema/application.yaml`](schema/application.yaml) demonstrates scalar
  constraints, abstract types, inheritance, optional and multivalue ownership,
  relations, role cardinality, and `plays` facts.
- [`typebridge.yaml`](typebridge.yaml) is the sole active schema, migration, and
  generation configuration for these application examples.
- `schema check` reports reserved labels, invalid cardinality, ownership, and
  role-player errors before generation.

Change Split-YAML, review and apply a migration, then regenerate. Do not edit
the generated packages or recreate their descriptors in application code.

## One staged program in four languages

[`purchase/`](purchase) holds the same staged-plan program in Python,
TypeScript, Rust and C: seed, stage a purchase, a touch and a batch of 50
orders in one transaction, commit, and read the state back, directly and over
the proxy. It runs on packages generated from
`tests/contracts/sdk_conformance/writes/purchase`; the SDK `writes`
conformance suite builds and runs all four and compares their plan bytes and
results (see that directory's README).

## Trace each call end to end

[`walkthrough/`](walkthrough) runs purchase, subtype deletion, a 10,000-row
bulk insert, manager calls and a dependent staged transaction in all four
SDKs. Set `TYPEDB_ADDRESS` and `TYPEDB_HTTP_PORT`, then run
`bash scripts/walkthrough.sh` from the repository root. The runner creates
and removes its own databases, compares plans and results, and checks the
[worked examples page](../docs/guide/worked-examples.md) against live output.
