# type-bridge-orm

The shared asynchronous execution engine behind generated TypeBridge clients.
It provides database sessions, transactions, lifecycle hooks, staged
query execution, and verified runtime projections. Public models are generated
from split YAML; handwritten model registration is not the application path.
Most applications should depend on [`type-bridge`](https://crates.io/crates/type-bridge).

## Dependency

```toml
[dependencies]
type-bridge-orm = "=3.0.0-rc0"
```

Direct runtime integrations should begin with `Database` and the secure
connection types in the [crate API](https://docs.rs/type-bridge-orm/3.0.0-rc0), then
execute generated projections rather than handwritten descriptors.

## Feature flags

| Feature | Default | Effect |
| --- | --- | --- |
| `typedb` | via `band10` | Enables the TypeDB runtime |
| `band10` | yes | Enables TypeDB 3.16 provider support |
| `integration-tests` | no | Exposes the repository's live parity test seam |

The crate is released in lockstep with TypeBridge 3.0.0-rc0 and requires Rust 1.88+.

TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect.

[Repository](https://github.com/ds1sqe/type-bridge) ·
[API documentation](https://docs.rs/type-bridge-orm/3.0.0-rc0) ·
[MIT license](https://github.com/ds1sqe/type-bridge/blob/master/LICENSE)
