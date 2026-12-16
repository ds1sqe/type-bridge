# Checkout: a whole cart in one query

A shop sells items from stock to accounts that pay from a balance. A
checkout takes a whole cart. Every line must be in stock and the account
must cover the total. Then every stock, the balance and the order lines
change together, or nothing changes.

This page builds that checkout with generated model steps in Python,
TypeScript, Rust and C. The four-SDK `shop` conformance program compares
recorded plans, answers and stored state directly and over HTTP.

## Why one query

The obvious version reads first and writes later. With two buyers of the last
book:

```text
buyer A  read   book stock 1          check passes
buyer B  read   book stock 1          check passes
buyer A  write  book stock 0, order
buyer B  write  book stock 0, order   the book is sold twice
```

A transaction alone does not fix this when the check
only reads (see [what conflicts](concurrency.md#what-conflicts)).

Put the check and the write in the same query instead. The query matches the
account and every item, compares the stock and the balance, computes the new
values, and writes them, all in one TypeQL pipeline on one snapshot.
Concurrent buyers write the same `stock` or `balance`, so TypeDB lets only
one of them commit; the other gets a conflict it can retry.

## The cart as one plan

Bind each item, check its stock and add its cost to the total. Check the
buyer's balance against that total before updating stock and balance and
inserting one order line per item. The steps run in order, and a condition
first mentioned after a write does not gate that write
([Rows](../reference/query-plan.md#stages-run-in-order)), so the plan names
`buyer` first: its match holds every check. The Python example uses a
two-line cart; the other tabs take a cart of any length.

```python
from shop import Account, Item, OrderLine, plan

pens = Item.get("pen").where(Item.stock >= 2)
books = Item.get("book").where(Item.stock >= 1)
cost = pens.price * 2 + books.price
buyer = Account.get("A1").where(Account.balance >= cost)
checkout = plan(
    buyer,
    pens.set(stock=pens.stock - 2),
    books.set(stock=books.stock - 1),
    buyer.set(balance=buyer.balance - cost),
    OrderLine.insert(order_id="O1", quantity=2, buyer=buyer, item=pens),
    OrderLine.insert(order_id="O1", quantity=1, buyer=buyer, item=books),
).first()
```

=== "TypeScript"

    ```ts
    --8<-- "examples/shop/ts/program.ts:checkout"
    ```

=== "Rust"

    ```rust
    --8<-- "examples/shop/rust/main.rs:checkout"
    ```

=== "C (ABI 3.0)"

    ```c
    --8<-- "examples/shop/c/program.c:checkout"
    ```

For the cart `pen x2, book x1` this plan becomes one query of this shape. Each
step after the first reads its values where it runs, after the writes before
it:

```typeql
match
  $buyer isa account, has account-id "A1", has balance $balance;
  $pen isa item, has sku "pen", has stock $pen_stock, has price $pen_price;
  $book isa item, has sku "book", has stock $book_stock, has price $book_price;
  $pen_stock >= 2;
  $book_stock >= 1;
  let $total = $pen_price * 2 + $book_price;
  $balance >= $total;
  let $pen_left = $pen_stock - 2;
update
  $pen has stock == $pen_left;
match
  $book has stock $book_now;
  let $book_left = $book_now - 1;
update
  $book has stock == $book_left;
match
  $buyer has balance $balance_now;
  $pen has price $pen_price_now;
  $book has price $book_price_now;
  let $balance_after = $balance_now - ($pen_price_now * 2 + $book_price_now);
update
  $buyer has balance == $balance_after;
insert
  (buyer: $buyer, item: $pen) isa order-line, has order-id "O1", has quantity 2;
  (buyer: $buyer, item: $book) isa order-line, has order-id "O1", has quantity 1;
```

The variable names are illustrative; the plan derives its own.

## Stage, then commit once

A staged transaction sends the plans together when it commits. In Python,
the last inserted order line is available after commit. An empty match
returns `None`.

```python
with db.write() as tx:
    pending = tx.stage(checkout)
completed = pending.result() is not None
```

Through the proxy, the whole transaction is one request.

## Read the answer

Every check is in the first match, so if any item is out of stock or the
balance is short, that match is empty and the commit writes nothing. The
Python step above returns `None`; a successful checkout returns its last
order line. The conformance programs end the plan in `count()` instead: 1
for a bought cart, 0 when a check failed.

The program runs these steps, each in its own transaction:

| Step | Cart | Answer | Why |
| --- | --- | --- | --- |
| checkout | A1: pen x2, book x1 (46 of 100) | 1 | in stock, balance covers it |
| sold out | A2: mug x1, book x1 | 0 | the book is sold out, so the mug is not taken either |
| short | A2: mug x3 (36 of 30) | 0 | the balance is short |
| two carts | A2: mug x1 (12), then pen x6 (18) | 1, 1 | the second cart sees the first one's charge |
| race | eight buyers, one lamp in stock | one 1, seven 0 | see [when the commit fails](#when-the-commit-fails) |

## One plan or several

Plans staged in one transaction commit together, and each one sees the
writes staged before it: in the last step, the pen cart sees a balance of 18
after the mug cart's charge. But each plan's check is its own. A plan that
matches nothing does not stop the others, and they still commit.

So:

- Put every check that must gate the purchase in the same plan as its
  writes. A cart is one plan.
- Stage several plans in one transaction when each is complete on its own and
  they should commit together, such as two independent carts or a cart and an
  audit record that does not depend on it.

## When the commit fails

A lost race is a typed conflict at commit, and nothing from the transaction
is stored. For this conflict, the error's `retry_safe` is true: run the whole transaction
again on a fresh snapshot, so the retried checkout sees the stock the winner
left. Safe to retry does not mean likely to succeed: deterministic type-inference,
validation, and constraint rejections fail again unchanged.

Eight buyers check out the last lamp at the same moment, each in its own transaction.

One commit wins. The other seven lose with a retry-safe conflict, run again,
find the lamp sold out and count 0. The sum of the counts is
exactly 1, the lamp's stock is 0, the account is charged once and there is
one order line, in every language and through the proxy. [Commit, and retry a conflict](concurrency.md#commit-and-retry-a-conflict)
shows the loop, and [Typed failures](concurrency.md#typed-failures) lists the
outcomes, including the unknown outcome a proxy can report.

## Run it

The programs are `examples/shop/{python,ts,rust,c}`, and their schema is the
workspace in `tests/contracts/sdk_conformance/writes/shop`. Run them on TypeDB
3.16 starting with `3.16.0-rc0`. TypeBridge refuses older servers at connect.

```bash
uv run python scripts/ci/run_sdk_conformance.py writes \
    --semantic-profile typedb-3.13.6/v1 --address localhost:1729 \
    --http-port 8000 --output tmp/sdk-writes
```

The runner generates the four packages, runs every writes program directly
and through a proxy, and compares their reports.
