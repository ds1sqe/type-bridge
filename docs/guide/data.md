# Read and write data

Python applications use [model steps](models.md) for reads, writes, joins
and reductions. Pass a model binding to `db.read` or a write step to
`db.write`. To group operations, stage them in one read or write block.
Both direct and HTTP connections accept the generated package’s steps.

In TypeScript, a connection executes [step values](typescript.md) built from
generated models. Stage related plans in one `read` or `write` block.

Rust and C also expose [managers](crud.md) for single-model
operations and [query sessions](typed-queries.md) for joins and aggregation.
The Rust engine validates field ownership, role players and result shapes.

For a write that must happen only if a condition holds, stage a typed plan in
a staged transaction: the check and the writes commit together or not at all.
[Concurrency and conditional writes](concurrency.md) shows the pattern and the
lock rules in every SDK, and [Checkout](checkout.md) applies it to a whole
shopping cart.
