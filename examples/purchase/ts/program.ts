/**
 * The purchase program of the `writes` SDK conformance suite, in TypeScript.
 *
 * Every plan is a step statement of the generated package. When a live
 * target is configured, the program runs them directly and over the proxy:
 * seed, stage the purchase, a touch and a batch of 50 orders in one
 * transaction, commit, and read the state back; then the journeys (a put, an
 * update answering rows, an insert whose players it inserts, a delete) in one
 * transaction, and a second read; last, a block that stages a doctor and is
 * discarded by an exception, then a block that stages another doctor and
 * commits. It prints one JSON report. It compiles as part of the generated
 * package (`./index.js`); see tests/contracts/sdk_conformance/writes/purchase.
 */
import { TypeBridgeError } from "@type-bridge/node";
import type { Database, Failure, Plan, ProxyConnection } from "@type-bridge/node";
import {
  Account,
  DirectConnectionPolicy,
  Doctor,
  Item,
  Purchase,
  connect,
  connectProxy,
  plan,
} from "./index.js";

// The generated package carries no Node typings; this is all the program uses.
declare const process: {
  readonly env: Readonly<Record<string, string | undefined>>;
  readonly stdout: { write(text: string): boolean };
};

type Statement = Plan<unknown, "read" | "write">;
type Connection = Database | ProxyConnection;

const BATCH_ORDERS = Array.from(
  { length: 50 },
  (_, index) => `B${String(index + 1).padStart(2, "0")}`,
);

/** One item in stock, one funded account and one on-call doctor. */
function seed() {
  return plan(
    Item.insert({ itemId: "I1", stock: 1n, price: 40n }),
    Account.insert({ accountId: "A1", balance: 100n }),
    Doctor.insert({ name_: "D1", onCall: true }),
  ).count();
}

// --8<-- [start:purchase]
/** The purchase as one statement: take one item at its price, record the order. */
function purchase() {
  const item = Item.where(Item.itemId.eq("I1")).where(Item.stock.gt(0n));
  const buyer = Account.where(Account.accountId.eq("A1")).where(Account.balance.ge(item.price));
  // The buyer is matched first, so its match holds both checks; an empty
  // match writes nothing and counts 0.
  return plan(
    buyer,
    item.set({ stock: item.stock.sub(1n) }),
    buyer.set({ balance: buyer.balance.sub(item.price) }),
    Purchase.insert({ orderId: "O1", buyer, item }),
  ).count();
}
// --8<-- [end:purchase]

/** Rewrite every doctor's on-call value with itself, taking its lock. */
function touch() {
  const doctor = Doctor.all();
  return doctor.set({ onCall: doctor.onCall }).count();
}

/** Fifty orders of the item by the account, in one statement. */
function batch() {
  const item = Item.where(Item.itemId.eq("I1"));
  const buyer = Account.where(Account.accountId.eq("A1"));
  return Purchase.insert(BATCH_ORDERS.map((orderId) => ({ orderId, buyer, item }))).count();
}

const soldOut = () => Item.where(Item.itemId.eq("I1")).where(Item.stock.eq(0n)).count();
const charged = () =>
  Account.where(Account.accountId.eq("A1")).where(Account.balance.eq(60n)).count();
const orders = () => Purchase.all().count();
const onCall = () => Doctor.where(Doctor.onCall.eq(true)).exists();

/** Put a second doctor, off call: created, since none matches. */
const putDoctor = () => Doctor.put({ name_: "D2", onCall: false }).count();

/** Put the second doctor on call; the write answers the doctor it updated. */
const returns = () => Doctor.where(Doctor.name_.eq("D2")).set({ onCall: true });

/** A purchase whose players are the item and account this write inserts. */
function refer() {
  // Each binding is matched where the plan first mentions it: after the
  // inserts, so it finds the new item and account.
  return plan(
    Item.insert({ itemId: "I2", stock: 3n, price: 10n }),
    Account.insert({ accountId: "A2", balance: 50n }),
    Purchase.insert({
      orderId: "R1",
      buyer: Account.where(Account.accountId.eq("A2")),
      item: Item.where(Item.itemId.eq("I2")),
    }),
  ).count();
}

/** Delete the first purchase. */
const remove = () => Purchase.where(Purchase.orderId.eq("O1")).delete().count();

// --8<-- [start:read_back]
/** Read the inserted purchase; the model carries both players. */
const readBack = () => Purchase.where(Purchase.orderId.eq("R1"));
// --8<-- [end:read_back]

const doctorsOnCall = () => Doctor.where(Doctor.onCall.eq(true)).count();

function referred() {
  const buyer = Account.where(Account.accountId.eq("A2"));
  return Purchase.where(Purchase.orderId.eq("R1")).where(Purchase.buyer.eq(buyer)).count();
}

const removed = () => Purchase.where(Purchase.orderId.eq("O1")).exists();

/** A third doctor, on call: staged in a block that an exception discards. */
const ghost = () => Doctor.insert({ name_: "D3", onCall: true }).count();

/** A fourth doctor, off call: staged after the discarded block and committed. */
const kept = () => Doctor.insert({ name_: "D4", onCall: false }).count();

const seedDoctor = () => Doctor.insert({ name_: "D1", onCall: true }).count();
/** A second doctor named D1: the key rejects the commit. */
const duplicateDoctor = () => Doctor.insert({ name_: "D1", onCall: false }).count();

/** Purchases, rushes included, and their buyers (`buyerId` alone if given). */
function bought(buyerId?: string) {
  const buyer =
    buyerId === undefined ? Account.all() : Account.where(Account.accountId.eq(buyerId));
  return Purchase.where(Purchase.buyer.eq(buyer)).count();
}

/** Exact purchases and their buyers: no rush. */
const boughtExactly = () => Purchase.exact().where(Purchase.buyer.eq(Account.all())).count();

interface Suite {
  readonly statements: Record<string, () => Statement>;
  readonly steps: ReadonlyArray<readonly [string, readonly string[]]>;
  /** Statements a step stages in a block it discards before its own block. */
  readonly rolledBack: ReadonlyMap<string, readonly string[]>;
  readonly reads: ReadonlySet<string>;
}

/** The suite a run reports, named by TYPE_BRIDGE_SDK_WRITES_SUITE. */
const SUITES: Record<string, () => Suite> = {
  purchase: () => ({
    statements: {
      seed,
      purchase,
      touch,
      batch,
      sold_out: soldOut,
      charged,
      orders,
      on_call: onCall,
      put_doctor: putDoctor,
      returns,
      refer,
      remove,
      read_back: readBack,
      doctors_on_call: doctorsOnCall,
      referred,
      removed,
      ghost,
      kept,
    },
    steps: [
      ["seed", ["seed"]],
      ["program", ["purchase", "touch", "batch"]],
      ["read", ["sold_out", "charged", "orders", "on_call"]],
      ["journeys", ["put_doctor", "returns", "refer", "remove"]],
      ["read_back", ["read_back"]],
      ["after", ["doctors_on_call", "referred", "removed"]],
      ["rollback", ["kept"]],
    ],
    rolledBack: new Map([["rollback", ["ghost"]]]),
    reads: new Set(["read", "after", "read_back"]),
  }),
  constraints: () => ({
    statements: { seed_doctor: seedDoctor, duplicate_doctor: duplicateDoctor },
    steps: [
      ["seed", ["seed_doctor"]],
      ["reject", ["duplicate_doctor"]],
    ],
    rolledBack: new Map(),
    reads: new Set(),
  }),
  // The provider seeds O1 bought by A1 and R1, a rush (a purchase subtype),
  // bought by A2.
  subtypes: () => ({
    statements: {
      bought: () => bought(),
      bought_by_a2: () => bought("A2"),
      bought_exactly: boughtExactly,
    },
    steps: [["read", ["bought", "bought_by_a2", "bought_exactly"]]],
    rolledBack: new Map(),
    reads: new Set(["read"]),
  }),
};
const SUITE = (SUITES[process.env["TYPE_BRIDGE_SDK_WRITES_SUITE"] ?? "purchase"] as () => Suite)();

type Answer =
  | readonly [string, number]
  | readonly ["failure", Pick<Failure, "phase" | "reason" | "code"> & { readonly retry_safe: boolean }];

/** One answer as [kind, value]: rows report their count, exists 0 or 1. */
function answer(value: unknown): Answer {
  if (typeof value === "boolean") return ["exists", value ? 1 : 0];
  if (typeof value === "bigint") return ["count", Number(value)];
  return ["rows", (value as readonly unknown[]).length];
}

/** Raised in a block to leave it without committing. */
class Discard extends Error {}

/** Stage `names` in a write block and leave it with an exception: nothing is sent. */
async function discard(db: Connection, statements: ReadonlyMap<string, Statement>, names: readonly string[]) {
  if (names.length === 0) return;
  try {
    await db.write((tx) => {
      for (const name of names) tx.stage(statements.get(name) as Statement);
      throw new Discard();
    });
  } catch (error) {
    if (!(error instanceof Discard)) throw error;
    return;
  }
  throw new Error("a discarded block committed");
}

/** Stage `names` in one block, commit, and read their answers. */
async function run(
  db: Connection,
  read: boolean,
  statements: ReadonlyMap<string, Statement>,
  names: readonly string[],
  snapshot: Record<string, unknown>,
): Promise<Record<string, Answer>> {
  const plans = names.map((name) => statements.get(name) as Statement);
  let values: readonly unknown[];
  try {
    values = read
      ? await db.read((tx) => plans.map((plan) => tx.stage(plan as Plan<unknown, "read">)))
      : await db.write((tx) => plans.map((plan) => tx.stage(plan)));
  } catch (error) {
    // A rejected commit answers every statement with its typed failure.
    if (!(error instanceof TypeBridgeError) || error.failure === null) throw error;
    const { phase, reason, code } = error.failure;
    const failed: Answer = ["failure", { phase, reason, code, retry_safe: error.retrySafe }];
    return Object.fromEntries(names.map((name) => [name, failed]));
  }
  const index = names.indexOf("read_back");
  if (index >= 0) {
    const [order, ...rest] = values[index] as readonly Purchase[];
    if (order === undefined || rest.length > 0) throw new Error("expected one purchase R1");
    Object.assign(snapshot, {
      type: JSON.parse(order.__typebridgeModel).label,
      order_id: order.orderId?.value,
      buyer: order.buyer?.accountId?.value,
      item: order.item?.itemId?.value,
    });
    if (JSON.stringify(snapshot) !== JSON.stringify({ type: "purchase", order_id: "R1", buyer: "A2", item: "I2" })) {
      throw new Error("purchase read-back differs");
    }
  }
  return Object.fromEntries(names.map((name, at) => [name, answer(values[at])]));
}

async function program(
  db: Connection,
  statements: ReadonlyMap<string, Statement>,
  snapshot: Record<string, unknown>,
): Promise<Record<string, Record<string, Answer>>> {
  const results: Record<string, Record<string, Answer>> = {};
  for (const [step, names] of SUITE.steps) {
    await discard(db, statements, SUITE.rolledBack.get(step) ?? []);
    results[step] = await run(db, SUITE.reads.has(step), statements, names, snapshot);
  }
  return results;
}

/**
 * The statement's plans in execution order, from the plan bytes accessor, as
 * hex: a relation read runs two, the models and then their players.
 */
function planHex(statement: Statement): string[] {
  return statement
    .planBytes()
    .map((bytes) => Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join(""));
}

async function main(): Promise<void> {
  const statements = new Map(
    Object.entries(SUITE.statements).map(([name, build]) => [name, build()] as const),
  );
  const results: Record<string, unknown> = {};
  const snapshots: Record<string, Record<string, unknown>> = {};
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
      snapshots["direct"] = {};
      results["direct"] = await program(db, statements, snapshots["direct"]);
    } finally {
      db.close();
    }
  }
  if (endpoint) {
    snapshots["proxy"] = {};
    results["proxy"] = await program(await connectProxy(endpoint), statements, snapshots["proxy"]);
  }
  const report = {
    binding: "node",
    plans: Object.fromEntries([...statements].map(([name, statement]) => [name, planHex(statement)])),
    results,
    ...(statements.has("read_back") ? { read_back: snapshots } : {}),
    ...(statements.has("purchase") ? { explanation: purchase().explain() } : {}),
  };
  process.stdout.write(`${JSON.stringify(report)}\n`);
}

await main();
