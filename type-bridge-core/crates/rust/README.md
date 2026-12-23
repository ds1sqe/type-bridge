# type-bridge

The public Rust client SDK for TypeBridge. Applications consume Rust models and
their step functions generated from a split-YAML workspace, build plans as
typed step values, and use this crate to fire them over direct TypeDB
connections or proxy connections through a TypeBridge server. The
generated schema package—not handwritten entity or relation declarations—is
the application authority.

## Dependency

```toml
[dependencies]
type-bridge = "=3.0.0-rc0"
```

Run `type-bridge schema generate`, import the generated package, and open a
connection with `SCHEMA.connect(policy)`: a `DirectConnectionPolicy` runs
plans against TypeDB, a `ProxyConnectionPolicy` through a TypeBridge server,
and the plans are the same for both. The
[crate API](https://docs.rs/type-bridge/3.0.0-rc0) documents the step values
(`type_bridge::step`), `read`, `write` and the typed transactions, limits and
remote transport.
Generated `all()`, `where_(..)` and keyed `get(..)` include subtypes.
A parent returns its family enum, with a variant for the concrete model.
Use `exact()` on a concrete parent to read only its own model.

`Item::get(..)`, `Item::insert(..)` and `Item::put(..)` return `Vec<Item>`;
`.one()` and `.first()` narrow it. Use `set(F, None)` to clear
an optional field. Concrete entities with only scalar fields, and relations,
also provide `Item::insert_many([Item::insert(..), ..])` and
`Item::put_many([Item::put(..), ..])`; a relation's rows name their players
as its single insert does. Inspect the provider statements with
`plan.explain()?.text()`. In migration callbacks, `tx.read(plan).await?` and
`tx.write(plan).await?` use the migration's transaction. Bulk plans require a
staged write transaction.

The generated crate embeds its verified authority and never reads the separate
generic-server authority artifact.

## Feature flags

| Feature | Default | Effect |
| --- | --- | --- |
| `typedb` | yes | Enables local TypeDB connections through the shared ORM |
| `band10` | yes | Enables TypeDB 3.16 provider support |
| `test-harness` | no | Enables generated-package acceptance fixtures |

The SDK is released in lockstep with the TypeBridge 3.0.0-rc0 crate graph and
requires Rust 1.88+.

TypeBridge 3.0 supports only TypeDB 3.16, starting with `3.16.0-rc0`.
Older servers are unsupported and refused at connect.

[Repository](https://github.com/ds1sqe/type-bridge) ·
[API documentation](https://docs.rs/type-bridge/3.0.0-rc0) ·
[MIT license](https://github.com/ds1sqe/type-bridge/blob/master/LICENSE)
