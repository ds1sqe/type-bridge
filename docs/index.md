<p align="center">
  <img src="assets/typebridge-hero.svg" alt="TypeBridge connects typed Python, TypeScript, Rust, and C applications to TypeDB through one semantic engine.">
</p>

# Build typed TypeDB applications

TypeBridge is a multi-language application toolkit for TypeDB. Define a schema
once, project typed models for Python, TypeScript/Node, Rust, and C, then use the
same Rust-owned query, migration, validation, and ORM semantics locally or
through the TypeBridge server.

TypeBridge 3.0 supports only [TypeDB 3.16](getting-started/installation.md#typedb-versions)
from `3.16.0-rc0`. It refuses older servers at connect.

<div class="grid cards" markdown>

-   :fontawesome-brands-python:{ .lg .middle } **Python**

    ---

    Generated Pydantic models and typed reads, writes and staged transactions
    over direct or HTTP connections.

    [:octicons-arrow-right-24: Python quick start](getting-started/quickstart.md)

-   :fontawesome-brands-node-js:{ .lg .middle } **TypeScript / Node**

    ---

    Generated branded values, typed managers, native execution, and direct or
    remote queries.

    [:octicons-arrow-right-24: Node SDK](guide/typescript.md)

-   :fontawesome-brands-rust:{ .lg .middle } **Rust**

    ---

    Generated schema crates, async CRUD, transactions, and immutable queries
    bound to a canonical schema.

    [:octicons-arrow-right-24: Rust client](guide/rust.md)

-   :material-code-braces:{ .lg .middle } **C**

    ---

    Generated nominal models and ABI 3.0 shared runtime for C17/C++17
    applications on Ubuntu 24.04 x86_64.

    [:octicons-arrow-right-24: C SDK](guide/c.md)

-   :material-server-security:{ .lg .middle } **Schema and server**

    ---

    Versioned Split-YAML workspaces, migrations, multi-target generation, and a
    hardened remote query server.

    [:octicons-arrow-right-24: Schema workflows](guide/schema-workflows.md)

</div>

## One semantic engine

```text
       Split-YAML workspace
             │
             ▼
  Rust schema · query · migration · ORM
       │             │              │
       ▼             ▼              ▼
    Python     TypeScript/Node    Rust / C SDKs
       └─────────────┬──────────────┘
                     ▼
              TypeDB 3.x / server
```

Python and Node generated packages are typed language projections, not schema
authorities or independent implementations. Generated Rust and C applications and
the standalone server consume the same canonical contracts. This keeps
cardinality, roles, inheritance, value coercion, query validation, and
migration behavior aligned.

## Choose a path

- New to TypeBridge? [Install the surface you need](getting-started/installation.md).
- Modeling entities and relations? Start with [modeling TypeDB data](guide/models.md).
- Building reads and writes? Use the [data workflows](guide/data.md).
- Owning schema evolution? Follow [schema and migration workflows](guide/schema-workflows.md).
- Evaluating languages and deployment shapes? [Compare the SDKs](guide/sdks.md).
- Upgrading an application? Read [Upgrading to 3.0](guide/upgrade-3.0.md).
  The [2.3](guide/upgrade-2.3.md) and [2.1](guide/upgrade-v2.md) guides describe
  historical upgrades.
- Contributing? Start with the [development guide](development/index.md).

The exact retained provider window and upgrade policy are in the
[server and driver matrix](development/typedb.md#server-and-driver-compatibility)
and [3.0 compatibility and removals](guide/upgrade-3.0.md).
