/**
 * The shop checkout of the `writes` SDK conformance suite, in TypeScript.
 *
 * A checkout takes a whole cart at once: every line must be in stock and the
 * account must cover the total, and then every stock, the balance and the
 * order lines change together. So a cart is one statement, and one statement
 * is one TypeQL query: the checks and the writes run in the same query, and
 * the database decides. If any check fails the match is empty, nothing is
 * written, and the statement counts 0 rows: check the answer. Statements
 * staged in one transaction commit together, and each sees the writes staged
 * before it. In the race step several buyers commit the same cart at once,
 * each in its own transaction; the losers get a retry-safe conflict, run
 * again on a fresh snapshot, and find the lamp gone.
 *
 * When a live target is configured, it runs the steps of the program directly
 * and over the proxy and prints one JSON report. It compiles as part of the
 * generated package (`./index.js`); see
 * tests/contracts/sdk_conformance/writes/shop.
 */
import { TypeBridgeError } from "@type-bridge/node";
import type { Database, Plan, ProxyConnection } from "@type-bridge/node";
import {
  Account,
  DirectConnectionPolicy,
  Item,
  OrderLine,
  connect,
  connectProxy,
  plan,
} from "./index.js";

// The generated package carries no Node typings; this is all the program uses.
declare const process: {
  readonly env: Readonly<Record<string, string | undefined>>;
  readonly stdout: { write(text: string): boolean };
  readonly stderr: { write(text: string): boolean };
};

type Statement = Plan<bigint, "read" | "write">;
type Connection = Database | ProxyConnection;
/** One cart line: an item's sku and the quantity taken. */
type CartLine = readonly [string, bigint];

/** Three accounts in one statement, counted. */
function seedAccounts(): Statement {
  const rows = [
    ["A1", 100n],
    ["A2", 30n],
    ["R1", 100n],
  ] as const;
  return Account.insert(rows.map(([accountId, balance]) => ({ accountId, balance }))).count();
}

/** Four items with a price and a stock in one statement, counted. */
function seedItems(): Statement {
  const rows = [
    ["pen", 3n, 10n],
    ["book", 40n, 1n],
    ["mug", 12n, 5n],
    ["lamp", 10n, 1n],
  ] as const;
  return Item.insert(rows.map(([sku, price, stock]) => ({ sku, price, stock }))).count();
}

// --8<-- [start:checkout]
/** The whole cart in one query: check every line and the total, then write. */
function checkout(accountId: string, orderId: string, cart: readonly CartLine[]): Statement {
  const lines = cart.map(([sku, quantity]) => ({
    item: Item.get(sku).where(Item.stock.ge(quantity)),
    quantity,
  }));
  const total = lines
    .map(({ item, quantity }) => item.price.mul(quantity))
    .reduce((sum, cost) => sum.add(cost));
  // The buyer is matched first, so its match holds every check.
  const buyer = Account.get(accountId).where(Account.balance.ge(total));
  const takes = lines.map(({ item, quantity }) => item.set({ stock: item.stock.sub(quantity) }));
  const orders = lines.map(({ item, quantity }) =>
    OrderLine.insert({ orderId, quantity, buyer, item }),
  );
  // A cart has at least one line, so the plan ends in an order line.
  const last = orders.pop() as (typeof orders)[number];
  return plan(
    buyer,
    ...takes,
    buyer.set({ balance: buyer.balance.sub(total) }),
    ...orders,
    last,
  ).count();
}
// --8<-- [end:checkout]

/** Count the accounts whose id and balance hold the given values. */
function balanceIs(accountId: string, value: bigint): () => Statement {
  return () => Account.get(accountId).where(Account.balance.eq(value)).count();
}

/** Count the items whose sku and stock hold the given values. */
function stockIs(sku: string, value: bigint): () => Statement {
  return () => Item.get(sku).where(Item.stock.eq(value)).count();
}

function orderLines(): Statement {
  return OrderLine.all().count();
}

function cart(accountId: string, orderId: string, ...lines: readonly CartLine[]): () => Statement {
  return () => checkout(accountId, orderId, lines);
}

const STATEMENTS: Record<string, () => Statement> = {
  seed_accounts: seedAccounts,
  seed_items: seedItems,
  checkout_a1: cart("A1", "O1", ["pen", 2n], ["book", 1n]),
  a1_paid: balanceIs("A1", 54n),
  book_sold_out: stockIs("book", 0n),
  pens_left: stockIs("pen", 8n),
  lines: orderLines,
  checkout_a2: cart("A2", "O2", ["mug", 1n], ["book", 1n]),
  checkout_short: cart("A2", "O3", ["mug", 3n]),
  mugs_kept: stockIs("mug", 5n),
  a2_kept: balanceIs("A2", 30n),
  checkout_a2_mug: cart("A2", "O4", ["mug", 1n]),
  checkout_a2_pens: cart("A2", "O5", ["pen", 6n]),
  a2_spent: balanceIs("A2", 0n),
  pens_final: stockIs("pen", 2n),
  mugs_final: stockIs("mug", 4n),
  race_lamp: cart("R1", "L1", ["lamp", 1n]),
  lamp_sold_out: stockIs("lamp", 0n),
  r1_paid_once: balanceIs("R1", 90n),
};
const STEPS: ReadonlyArray<readonly [string, readonly string[]]> = [
  ["seed", ["seed_accounts", "seed_items"]],
  ["checkout", ["checkout_a1"]],
  ["checked_out", ["a1_paid", "book_sold_out", "pens_left", "lines"]],
  ["sold_out", ["checkout_a2"]],
  ["short", ["checkout_short"]],
  ["unchanged", ["mugs_kept", "a2_kept", "lines"]],
  ["two_carts", ["checkout_a2_mug", "checkout_a2_pens"]],
  ["final", ["a2_spent", "pens_final", "mugs_final", "lines"]],
  ["race", ["race_lamp"]],
  ["raced", ["lamp_sold_out", "r1_paid_once", "lines"]],
];
const READS: ReadonlySet<string> = new Set(["checked_out", "unchanged", "final", "raced"]);
// The race step: this many buyers commit its one statement at once.
const BUYERS = 8;
const ATTEMPTS = 20;

type Answer = readonly ["count", number];

// --8<-- [start:stage]
/** Stage `names` in one transaction, commit once, and read their counts. */
async function run(
  db: Connection,
  read: boolean,
  statements: ReadonlyMap<string, Statement>,
  names: readonly string[],
): Promise<Record<string, Answer>> {
  const plans = names.map((name) => statements.get(name) as Statement);
  const counts = read
    ? await db.read((tx) => plans.map((plan) => tx.stage(plan as Plan<bigint, "read">)))
    : await db.write((tx) => plans.map((plan) => tx.stage(plan)));
  // The transaction committed; each answer is known only now.
  return Object.fromEntries(names.map((name, index) => [name, ["count", Number(counts[index])]]));
}
// --8<-- [end:stage]

/** A typed commit conflict that a fresh transaction may retry. */
function retrySafeConflict(error: unknown): boolean {
  return (
    error instanceof TypeBridgeError &&
    error.failure?.reason === "conflict" &&
    error.retrySafe
  );
}

// --8<-- [start:race]
/**
 * BUYERS buyers commit `statement` at once; answer the sum of their counts.
 *
 * Each buyer writes the statement in its own transaction. All of them stage
 * before any transaction opens, so the commits overlap. A buyer that loses
 * the race gets a retry-safe conflict and nothing it staged is stored; it
 * runs the whole transaction again on a fresh snapshot, where the lamp is
 * gone.
 */
async function race(db: Connection, statement: Statement): Promise<Answer> {
  let conflicts = 0;

  async function buyer(): Promise<bigint> {
    for (let attempt = 0; ; attempt += 1) {
      try {
        return await db.write(statement);
      } catch (error) {
        if (!retrySafeConflict(error) || attempt + 1 === ATTEMPTS) throw error;
        conflicts += 1;
      }
    }
  }

  // Wait for every buyer, so all transactions are closed before a failure
  // propagates to the caller.
  const settled = await Promise.allSettled(Array.from({ length: BUYERS }, () => buyer()));
  const bought = settled.map((outcome) => {
    if (outcome.status === "rejected") throw outcome.reason;
    return Number(outcome.value);
  });
  // Diagnostic only: how many commits lost and were retried varies by run.
  process.stderr.write(`race: ${conflicts} conflicts retried\n`);
  return ["count", bought.reduce((sum, count) => sum + count, 0)];
}
// --8<-- [end:race]

/** Run every step; the race step runs its statement once per buyer at once. */
async function program(
  db: Connection,
  statements: ReadonlyMap<string, Statement>,
): Promise<Record<string, Record<string, Answer>>> {
  const results: Record<string, Record<string, Answer>> = {};
  for (const [step, names] of STEPS) {
    if (step === "race") {
      const [name] = names;
      if (name === undefined || names.length !== 1) {
        throw new Error("the race step stages exactly one statement");
      }
      results[step] = { [name]: await race(db, statements.get(name) as Statement) };
    } else {
      results[step] = await run(db, READS.has(step), statements, names);
    }
  }
  return results;
}

/** The statement's one plan, from the plan bytes accessor, as hex. */
function planHex(statement: Statement): string {
  const plans = statement.planBytes();
  if (plans.length !== 1) throw new Error(`expected one plan, got ${plans.length}`);
  return Array.from(plans[0] as Uint8Array, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

async function main(): Promise<void> {
  const statements = new Map(Object.entries(STATEMENTS).map(([name, build]) => [name, build()]));
  const results: Record<string, unknown> = {};
  const database = process.env["TYPE_BRIDGE_SDK_WRITES_DIRECT_DATABASE"];
  const endpoint = process.env["TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT"];
  if (database) {
    const db = connect(
      new DirectConnectionPolicy(process.env["TYPEDB_ADDRESS"] ?? "localhost:1729", database, {
        httpPort: Number(process.env["TYPEDB_HTTP_PORT"] ?? "8000"),
        username: process.env["TYPEDB_USERNAME"] ?? "",
        password: process.env["TYPEDB_PASSWORD"] ?? "",
      }),
    );
    try {
      results["direct"] = await program(db, statements);
    } finally {
      db.close();
    }
  }
  if (endpoint) {
    results["proxy"] = await program(await connectProxy(endpoint), statements);
  }
  const report = {
    binding: "node",
    plans: Object.fromEntries([...statements].map(([name, statement]) => [name, planHex(statement)])),
    results,
  };
  process.stdout.write(`${JSON.stringify(report)}\n`);
}

await main();
