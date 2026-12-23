# Read and write data

Use generated model steps in [Python](models.md), [TypeScript](typescript.md),
[Rust](rust.md) and [C](c.md) for [single-model operations](crud.md),
[joins and aggregation](typed-queries.md). Building a plan is local.
Execute it on a direct or proxy connection. The Rust engine validates field
ownership, role players and result shapes.

## Conditional writes

Put every condition that guards a group of writes in the first match of
**one plan**. In [Checkout](checkout.md), both stock checks and the account
balance check run before the first update. If any check fails, the cart
matches zero rows and writes nothing.

You can also stage several plans in one transaction. Each sees earlier
writes, and a zero-row result in one plan still allows the others to commit.
See [Concurrency and conditional writes](concurrency.md) for conflicts,
retries and transaction boundaries.
