# type-bridge-workspace

Validated TypeBridge workspace configuration and orchestration. The crate
binds split-YAML schema sources, managed scope, semantic profile, environments,
migration directories, generated outputs, symbolic secrets, and workspace
locks without performing implicit network I/O. Most applications should use
the `type-bridge` CLI rather than instantiate these services directly.

## Dependency

```toml
[dependencies]
type-bridge-workspace = "=3.0.0-rc0"
```

Begin with `TypeBridgeConfigSpec` and `TypeBridgeWorkspace` in the
[crate API](https://docs.rs/type-bridge-workspace/3.0.0-rc0). Provide explicit
source, secret-reference, and extension services, then keep generated paths
confined to the validated workspace authority.

This crate has no optional features. It is released in lockstep with TypeBridge
3.0.0-rc0 and requires Rust 1.88+. Each workspace selects the frozen
`typedb-3.13.6/v1` semantic profile.

TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect.

[Repository](https://github.com/ds1sqe/type-bridge) ·
[API documentation](https://docs.rs/type-bridge-workspace/3.0.0-rc0) ·
[MIT license](https://github.com/ds1sqe/type-bridge/blob/master/LICENSE)
