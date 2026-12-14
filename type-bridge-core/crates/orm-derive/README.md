# type-bridge-orm-derive

Procedural derives used by generated TypeBridge Rust query packages. The crate
currently provides `#[derive(SelectedRow)]`, which builds a declaration-ordered
named selection constructor. It is a supporting code-generation dependency;
most applications receive it transitively through generated code and
[`type-bridge`](https://crates.io/crates/type-bridge).

## Dependency

```toml
[dependencies]
type-bridge-orm-derive = "3.0.0"
```

Use the derive only on the generated selection shapes described in the
[crate API](https://docs.rs/type-bridge-orm-derive/3.0.0). Handwritten models
are not a TypeBridge schema-authoring path.

This crate has no optional features. It is released in lockstep with TypeBridge
3.0.0 and requires Rust 1.88+.

TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect.

[Repository](https://github.com/ds1sqe/type-bridge) ·
[API documentation](https://docs.rs/type-bridge-orm-derive/3.0.0) ·
[MIT license](https://github.com/ds1sqe/type-bridge/blob/master/LICENSE)
