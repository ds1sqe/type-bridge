# type-bridge-schema

Canonical schema loading, lossless YAML normalization, resolution, projection,
managed-scope differencing, and compiled schema-authority verification for
TypeBridge. This is a supporting engine crate for tooling and binding authors;
applications normally use generated models through
[`type-bridge`](https://crates.io/crates/type-bridge).

## Dependency

```toml
[dependencies]
type-bridge-schema = "=3.0.0-rc0"
```

Use the staged APIs documented at
[`type_bridge_schema`](https://docs.rs/type-bridge-schema/3.0.0-rc0): load a schema
set from an explicitly bounded source, normalize and resolve it, then project
or compare only the resulting verified schema values. Split YAML remains the
authoring source; emitted authority artifacts are generated outputs.

This crate has no optional features. It is released in lockstep with TypeBridge
3.0.0-rc0 and requires Rust 1.88+. Resolution uses the frozen
`typedb-3.13.6/v1` profile. The retired `typedb-3.12.1/v1` profile is
retained for recorded migration history.

TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect.

[Repository](https://github.com/ds1sqe/type-bridge) ·
[API documentation](https://docs.rs/type-bridge-schema/3.0.0-rc0) ·
[MIT license](https://github.com/ds1sqe/type-bridge/blob/master/LICENSE)
