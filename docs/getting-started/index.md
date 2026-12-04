# Getting started

TypeBridge has several application surfaces over one shared engine. Choose the
surface that owns your application code; you can add schema generation or the
remote server later without changing semantic systems.

| If you are building… | Start here |
| --- | --- |
| A Python application | [Install Python](installation.md#python) → [Python quick start](quickstart.md) |
| A TypeScript or Node application | [Install Node](installation.md#typescript-node) → [TypeScript/Node guide](../guide/typescript.md) |
| A Rust application | [Rust distribution](installation.md#rust) → [Generate a Rust schema crate](../guide/rust.md) |
| A C17 or C++17 application on Ubuntu 24.04 x86_64 | [Install C](installation.md#c) → [C SDK guide](../guide/c.md) |
| A schema-first, multi-SDK workspace | [Install the CLI](installation.md#cli-and-code-generation) → [Schema workflows](../guide/schema-workflows.md) |
| A remote query service | [Server container](../guide/server-container.md) |

## Before connecting

TypeBridge supports TypeDB 3.14 up to 3.16 and is tested on 3.16; run 3.16.
3.14 and 3.15 are admitted but untested. Servers older than 3.14.0 are refused
at connect. Newer servers are admitted with a warning that they are
"not tested or supported by this TypeBridge release" and no compatibility
guarantee. The exact interpreter, native-target, provider-band, and server
matrix is maintained in [TypeDB compatibility](../development/typedb.md#server-and-driver-compatibility).

Schema parsing, validation, comparison, migration planning, and code generation
can run offline.
