# type-bridge-schema-codegen

Deterministic Python, TypeScript, Rust, and C package emitters over
validated, binding-neutral TypeBridge model projections. It is a supporting
generator crate; application code should run `type-bridge schema generate` and
consume the generated package rather than constructing emitters itself.

## Dependency

```toml
[dependencies]
type-bridge-schema-codegen = "=3.0.0-rc0"
```

Generator integrations begin with `PythonEmitter`, `TypeScriptEmitter`,
`RustEmitter`, or `CEmitter` from the
[crate API](https://docs.rs/type-bridge-schema-codegen/3.0.0-rc0). Only pass
projections produced by the canonical schema engine, and write every file in
the returned `GeneratedPackage` as one atomic generation operation.

Every generated C package targets ABI 3.0 through one header and exact
runtime dependencies. Schema features select the projection format. Ordered
packages provide nominal CRUD, typed mutation batches, and field-token
manager filters with database and borrowed read-transaction terminals.
Generated handles retain their native owners and share the C boundary's
close, recovery, and alias checks. Public C support covers the signed
Ubuntu 24.04 x86_64 shared-runtime release archives.

This crate has no optional features. It is released in lockstep with TypeBridge
3.0.0-rc0 and requires Rust 1.88+. Generated runtime packages use the frozen
`typedb-3.13.6/v1` profile.

TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect.

[Repository](https://github.com/ds1sqe/type-bridge) ·
[API documentation](https://docs.rs/type-bridge-schema-codegen/3.0.0-rc0) ·
[MIT license](https://github.com/ds1sqe/type-bridge/blob/master/LICENSE)
