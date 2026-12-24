# TypeBridge

[![CI](https://github.com/ds1sqe/type-bridge/actions/workflows/ci.yml/badge.svg)](https://github.com/ds1sqe/type-bridge/actions/workflows/ci.yml)
[![PyPI](https://img.shields.io/pypi/v/type-bridge.svg)](https://pypi.org/project/type-bridge/)
[![npm](https://img.shields.io/npm/v/%40type-bridge%2Fnode.svg)](https://www.npmjs.com/package/@type-bridge/node)
[![crates.io](https://img.shields.io/crates/v/type-bridge.svg)](https://crates.io/crates/type-bridge)
[![Documentation](https://img.shields.io/badge/docs-TypeBridge-67e8f9)](https://ds1sqe.github.io/type-bridge/)
[![MIT license](https://img.shields.io/badge/license-MIT-8b5cf6.svg)](https://github.com/ds1sqe/type-bridge/blob/master/LICENSE)

Build **atomic queries** for [TypeDB](https://typedb.com/) with generated
Python, TypeScript, Rust and C models. In TypeBridge 3.0, you compose typed
steps to check conditions, calculate values and change related records in
one TypeQL statement.

## Buy a whole cart in one query

A customer wants two pens and the last book. Only sell them if **both**
items are in stock and the account can cover the **whole** order. Otherwise,
leave the stock, balance and order lines untouched.

```python
from shop import Account, Item, OrderLine, plan

from type_bridge.steps import StepConnection


def checkout(db: StepConnection) -> int:
    pen_qty, book_qty = 2, 1
    pens = Item.get("pen").where(Item.stock >= pen_qty)
    books = Item.get("book").where(Item.stock >= book_qty)
    cost = pens.price * pen_qty + books.price * book_qty
    buyer = Account.get("A1").where(Account.balance >= cost)

    cart = plan(
        buyer,  # Check both stocks and the full balance before the first update.
        pens.set(stock=pens.stock - pen_qty),
        books.set(stock=books.stock - book_qty),
        buyer.set(balance=buyer.balance - cost),
        OrderLine.insert(order_id="O1", quantity=pen_qty, buyer=buyer, item=pens),
        OrderLine.insert(order_id="O1", quantity=book_qty, buyer=buyer, item=books),
    ).count()
    return db.write(cart)
```

The first step, `buyer`, depends on both items through `cost`. TypeDB checks
both stocks and the account balance **before changing anything**. The only
database call is `db.write(cart)`. The result counts carts, so buying two
lines returns `1`. A failed match returns `0`.

| Starting state | Result | Balance after | Pens left | Books left | New lines |
| --- | ---: | ---: | ---: | ---: | ---: |
| 100 credit, 10 pens at 3, one book at 40 | 1 | 54 | 8 | 0 | 2 |
| Same cart, book sold out | 0 | 100 | 10 | 0 | 0 |
| Same cart, only 45 credit | 0 | 45 | 10 | 1 | 0 |

For a variable cart, require at least one item and positive quantities,
and combine duplicate SKUs.
Keep every condition that guards a write in the first match. A zero count
doesn't roll back other statements in a transaction. The
[checkout guide](https://ds1sqe.github.io/type-bridge/guide/checkout/)
shows the query, all four SDKs and how to handle competing buyers.

## Install the 3.0 preview

`3.0.0-rc0` is a preview for testing. Name the exact version: a command without
one installs 2.3.x, which has a different API.

```bash
pip install "type-bridge==3.0.0rc0"
uv add "type-bridge==3.0.0rc0" "type-bridge-core==3.0.0rc0"
npm install @type-bridge/node@3.0.0-rc0
cargo add type-bridge@=3.0.0-rc0
cargo install type-bridge-cli --version 3.0.0-rc0 --locked
```

It needs TypeDB 3.16, for example `typedb/typedb:3.16.0-rc1`. The
[release notes](https://github.com/ds1sqe/type-bridge/releases/tag/v3.0.0-rc0)
list the known limits, the server image and the C archives. To stay on 2.x,
pin `type-bridge<3`.

## Run the shop from source

Use a checkout of the `v3.0.0-rc0` tag,
[uv](https://docs.astral.sh/uv/), Python 3.12–3.14, Rust 1.88+ and a local
**TypeDB 3.16** server (starting with `3.16.0-rc0`). Older servers are
refused at connect. Read the [upgrade guide](https://ds1sqe.github.io/type-bridge/guide/upgrade-3.0/)
before moving an existing application.

From the repository root, use a fresh `typebridge-shop` database on
`localhost:1729`. These commands use the default local development credentials.
The example copies the [shop schema](https://github.com/ds1sqe/type-bridge/tree/v3.0.0-rc0/tests/contracts/sdk_conformance/writes/shop/schema)
into a new application directory.

```bash
uv sync
source .venv/bin/activate
mkdir shop-demo
cp -R tests/contracts/sdk_conformance/writes/shop/schema shop-demo/
cp examples/shop/python/typebridge.example.yaml shop-demo/typebridge.yaml
cp examples/shop/python/checkout.py shop-demo/
cd shop-demo
export TYPEDB_USERNAME=admin TYPEDB_PASSWORD=password
type-bridge schema check
type-bridge migration make --name initial
type-bridge schema generate
type-bridge migration apply --environment local
type-bridge migration verify --environment local
python checkout.py
```

The [program](https://github.com/ds1sqe/type-bridge/blob/v3.0.0-rc0/examples/shop/python/checkout.py)
seeds the account and items, buys the cart and tries it again with the book
sold out. Expect `1` then `0`, a final balance of `54`, eight pens, no books
and two order lines. The seed uses inserts, so run it once per fresh database.

## One schema, four SDKs

Define attributes, entities, relations, roles and keys in a
[Split-YAML workspace](https://ds1sqe.github.io/type-bridge/guide/split-yaml-v1/).
The CLI validates it, creates migrations and generates the configured
packages. Each embeds the schema information its steps need. The Rust
engine validates and executes the plans directly or through the
[query server](https://ds1sqe.github.io/type-bridge/guide/server-container/).

| Build with | Start here |
| --- | --- |
| [Python](https://ds1sqe.github.io/type-bridge/getting-started/quickstart/) | Generate Pydantic models and use typed steps with sync or async connections. |
| [TypeScript / Node](https://ds1sqe.github.io/type-bridge/guide/typescript/) | Build the generated package and import its `dist/index.js`. Integer fields and counts use `bigint`. |
| [Rust](https://ds1sqe.github.io/type-bridge/guide/rust/) | Generate a schema crate and run typed plans on an async connection. |
| [C](https://ds1sqe.github.io/type-bridge/guide/c/) | Link a generated schema package to ABI 3.0 with CMake or pkg-config. The runtime targets Ubuntu 24.04 x86_64. |

## Documentation

- [Installation and supported versions](https://ds1sqe.github.io/type-bridge/getting-started/installation/)
- [Model data in Split-YAML](https://ds1sqe.github.io/type-bridge/guide/models/)
- [Read and write generated models](https://ds1sqe.github.io/type-bridge/guide/data/)
- [Manage schemas and migrations](https://ds1sqe.github.io/type-bridge/guide/schema-workflows/)
- [Run the query server](https://ds1sqe.github.io/type-bridge/guide/server-container/)
- [Browse the Cargo package index](https://ds1sqe.github.io/type-bridge/guide/cargo-packages/)
- [Upgrade to 3.0: compatibility and removals](https://ds1sqe.github.io/type-bridge/guide/upgrade-3.0/)

## Development

See [DEVELOPMENT.md](https://github.com/ds1sqe/type-bridge/blob/master/DEVELOPMENT.md) for source setup and verification.

## License

TypeBridge-authored code is MIT licensed. Native artifacts also include
third-party TypeDB components under Apache-2.0 and MPL-2.0. Exact notices ship
with each artifact.
