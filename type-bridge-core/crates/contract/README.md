# type-bridge-contract

Versioned, binding-neutral contract primitives for TypeBridge. This supporting
crate defines canonical identifiers, codecs, diagnostics, fingerprints, schema
facts, query plans, migration values, and generated-projection contracts. It is
intended for TypeBridge engine and binding authors; most applications should
depend on [`type-bridge`](https://crates.io/crates/type-bridge) instead.

## Dependency

```toml
[dependencies]
type-bridge-contract = "=3.0.0-rc0"
```

Start with the [crate API](https://docs.rs/type-bridge-contract/3.0.0-rc0): create
values through their validated constructors and use the canonical codec APIs
when bytes cross a process or persistence boundary. Do not invent a parallel
serialization for these contracts.

The default feature set is empty. `serde-backend-conformance` enables strict
Serde JSON backend checks and is not required by normal consumers.

All first-party TypeBridge Rust crates are released in version lockstep and
require Rust 1.88+.

TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect.

[Repository](https://github.com/ds1sqe/type-bridge) ·
[API documentation](https://docs.rs/type-bridge-contract/3.0.0-rc0) ·
[MIT license](https://github.com/ds1sqe/type-bridge/blob/master/LICENSE)
