# type-bridge-typedb-runtime

The shared asynchronous TypeDB driver layer for TypeBridge. It owns secure
connection preparation, provider-band negotiation, transaction execution,
bounded answers, and exact value conversion. Most applications should use the
generated client through [`type-bridge`](https://crates.io/crates/type-bridge)
instead of depending on this runtime directly.

## Dependency

```toml
[dependencies]
type-bridge-typedb-runtime = "=3.0.0-rc0"
```

Start with the secure connection types in the
[crate API](https://docs.rs/type-bridge-typedb-runtime/3.0.0-rc0) and keep the
resulting prepared trust material alive for the connection lifetime. Use
bounded answer limits for all provider reads.

## Feature flags

| Feature | Default | Provider |
| --- | --- | --- |
| `band10` | yes | Official TypeDB driver 3.16.0-rc0; supports TypeDB 3.16 |

`band10` is the only band and must be enabled. The crate is released in lockstep with
TypeBridge 3.0.0-rc0 and requires Rust 1.88+.

TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect.

[Repository](https://github.com/ds1sqe/type-bridge) ·
[API documentation](https://docs.rs/type-bridge-typedb-runtime/3.0.0-rc0) ·
[MIT license](https://github.com/ds1sqe/type-bridge/blob/master/LICENSE)
