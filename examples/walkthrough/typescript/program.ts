/** Typed shop walkthrough; the runner owns schema setup and database cleanup. */
import { debug, setDebugListener } from "@type-bridge/node";
import type { Database, Kind, Plan } from "@type-bridge/node";
import { Account, DirectConnectionPolicy, Document, Item, OrderLine, Report, Memo, connect, plan } from "./index.js";

declare const process: {
  readonly env: Readonly<Record<string, string | undefined>>;
  readonly stdout: { write(text: string): boolean };
};

type Row = Account | Item | OrderLine | Report | Memo;

/** Collect the documented provider TRACE events, which arrive asynchronously. */
let captured: string[] = [];
setDebugListener(event => {
  if (event.name === "type_bridge.io.provider.statement") captured.push(String(event.fields["statement"]));
});

async function finish(): Promise<string[]> {
  await debug.flush();
  const events = captured;
  captured = [];
  return events;
}

function emit(name: string, step: string, value: unknown): void {
  // Raw documents carry integers as bigint; the transcript compares them as
  // JSON numbers with the other SDKs.
  const plain = (_key: string, item: unknown): unknown => {
    if (typeof item !== "bigint") return item;
    if (!Number.isSafeInteger(Number(item))) throw new Error(`integer ${item} does not fit a JSON number`);
    return Number(item);
  };
  process.stdout.write(`${JSON.stringify({ case: name, step, value }, plain)}\n`);
}

const integer = (value: { readonly value: bigint } | null): number | null => value === null ? null : Number(value.value);

function models(values: readonly Row[]): unknown[] {
  return values.map(row => {
    const identity = { iid: row.iid?.toString() ?? null, deleted: row.deleted };
    const type: string = JSON.parse(row.__typebridgeModel).label;
    switch (type) {
      case "account": {
        const value = row as Account;
        return { ...identity, type, account_id: value.accountId.value, balance: integer(value.balance) };
      }
      case "item": {
        const value = row as Item;
        return { ...identity, type, sku: value.sku.value, price: integer(value.price), stock: integer(value.stock) };
      }
      case "order-line": {
        const value = row as OrderLine;
        return {
          ...identity, type, order_id: value.orderId?.value ?? null, quantity: integer(value.quantity),
          buyer: value.buyer === null ? null : { type: "account", iid: value.buyer.iid?.toString() ?? null },
          item: value.item === null ? null : { type: "item", iid: value.item.iid?.toString() ?? null },
        };
      }
      case "report": case "memo": {
        const value = row as Report | Memo;
        return { ...identity, type, doc_id: value.docId.value, status: value.status.value };
      }
      default: throw new Error(`unexpected model ${type}`);
    }
  });
}

/** Every plan the statements run, in order, without their transported rows. */
function plans(statements: readonly Plan<unknown, Kind>[]): unknown[] {
  return statements.flatMap(statement => statement.planBytes()).map(bytes => {
    const shape = JSON.parse(new TextDecoder().decode(bytes));
    delete shape.given_rows;
    return shape;
  });
}

/** Print a case's plans, explanations and answers; return each statement's answer. */
async function show(db: Database, name: string, call: string, statements: readonly Plan<unknown, Kind>[], read = false): Promise<Row[][]> {
  emit(name, "call", call);
  emit(name, "plan", plans(statements));
  const explained = statements.map(statement => String(statement.explain()));
  emit(name, "explain", explained);
  const answers = read
    ? await db.read(tx => statements.map(statement => tx.stage(statement as Plan<unknown, "read">)))
    : await db.write(tx => statements.map(statement => tx.stage(statement)));
  const sent = await finish();
  if (JSON.stringify(sent) !== JSON.stringify(explained.join("\n\n").split("\n\n"))) {
    throw new Error(`${name}: explain differs from provider statements`);
  }
  return answers as Row[][];
}

async function main(): Promise<void> {
  const env = process.env;
  const db = connect(new DirectConnectionPolicy(env.TYPEDB_ADDRESS!, env.TYPE_BRIDGE_WALKTHROUGH_DATABASE!, {
    username: env.TYPEDB_USERNAME!, password: env.TYPEDB_PASSWORD!,
    httpPort: Number(env.TYPEDB_HTTP_PORT),
  }));
  try {
    await db.write(tx => [
      tx.stage(Account.insert({ accountId: "A1", balance: 10n })),
      tx.stage(Item.insert({ sku: "I1", price: 3n, stock: 5n })),
      tx.stage(Report.insert({ docId: "R1", status: "archived" })),
      tx.stage(Memo.insert({ docId: "M1", status: "archived" })),
    ]);
    await finish();

    const item = Item.get("I1").where(Item.stock.gt(0n));
    const buyer = Account.get("A1").where(Account.balance.ge(item.price));
    const purchase = plan(
      buyer,
      item.set({ stock: item.stock.sub(1n) }),
      buyer.set({ balance: buyer.balance.sub(item.price) }),
      OrderLine.insert({ orderId: "O1", quantity: 1n, buyer, item }),
    );
    const [bought] = await show(db, "purchase", `const item = Item.get("I1").where(Item.stock.gt(0n));
const buyer = Account.get("A1").where(Account.balance.ge(item.price));
const bought = await db.write(plan(
  buyer,
  item.set({ stock: item.stock.sub(1n) }),
  buyer.set({ balance: buyer.balance.sub(item.price) }),
  OrderLine.insert({ orderId: "O1", quantity: 1n, buyer, item }),
));`, [purchase]);
    emit("purchase", "models", models(bought!));
    if (bought!.length !== 1 || (bought![0] as OrderLine).orderId?.value !== "O1") throw new Error("purchase result mismatch");

    const [removed] = await show(db, "delete_subtypes",
      'const removed = await db.write(Document.where(Document.status.eq("archived")).delete());',
      [Document.where(Document.status.eq("archived")).delete()]);
    emit("delete_subtypes", "models", models(removed!));
    if (new Set(removed!.map(value => value.__typebridgeModel)).size !== 2 || !removed!.every(value => value.deleted)) {
      throw new Error("subtype delete result mismatch");
    }

    const [items] = await show(db, "bulk_insert",
      "const items = await db.write(Item.insert(Array.from({ length: 10_000 }, (_, n) => ({ sku: `B${n}`, price: 3n, stock: 10n }))));",
      [Item.insert(Array.from({ length: 10_000 }, (_, n) => ({ sku: `B${n}`, price: 3n, stock: 10n })))]);
    emit("bulk_insert", "models", models(items!));
    if (items!.length !== 10_000 || items!.some((value, n) => (value as Item).sku.value !== `B${n}`)) throw new Error("bulk order mismatch");

    const [made] = await show(db, "insert",
      'const made = await db.write(Item.insert({ sku: "M1", price: 3n, stock: 5n }));',
      [Item.insert({ sku: "M1", price: 3n, stock: 5n })]);
    emit("insert", "models", models(made!));
    const iid = made![0]!.iid!;

    const [, put] = await show(db, "put", `const [items] = await db.write(tx => {
  tx.stage(Item.put({ sku: "M1" }));
  return [tx.stage(Item.get("M1").set({ price: 3n, stock: 6n }))];
});`, [Item.put({ sku: "M1" }), Item.get("M1").set({ price: 3n, stock: 6n })]);
    emit("put", "models", models(put!));

    const [found] = await show(db, "typed_iid", "const items = await db.read(Item.where(Item.iid.eq(iid)));",
      [Item.where(Item.iid.eq(iid))], true);
    emit("typed_iid", "models", models(found!));
    if (found!.length !== 1 || !found![0]!.iid!.equals(iid)) throw new Error("IID filter mismatch");

    const [fetched] = await show(db, "filtered_fetch", 'const items = await db.read(Item.where(Item.sku.eq("M1")));',
      [Item.where(Item.sku.eq("M1"))], true);
    emit("filtered_fetch", "models", models(fetched!));

    const [updated] = await show(db, "update",
      "const updated = await db.write(Item.where(Item.iid.eq(iid)).set({ price: 3n, stock: 8n }));",
      [Item.where(Item.iid.eq(iid)).set({ price: 3n, stock: 8n })]);
    emit("update", "models", models(updated!));
    if ((updated![0] as Item).stock?.value !== 8n) throw new Error("update result mismatch");

    const [lines] = await show(db, "insert_many", `const lines = await db.write(OrderLine.insert(["L1", "L2"].map(key => (
  { orderId: key, quantity: 1n, buyer: Account.get("A1"), item: Item.get("I1") }
))));`, [OrderLine.insert(["L1", "L2"].map(key => (
      { orderId: key, quantity: 1n, buyer: Account.get("A1"), item: Item.get("I1") }
    )))]);
    emit("insert_many", "models", models(lines!));

    const [deleted] = await show(db, "delete_returning", "const deleted = await db.write(Item.where(Item.iid.eq(iid)).delete());",
      [Item.where(Item.iid.eq(iid)).delete()]);
    emit("delete_returning", "models", models(deleted!));
    if (!deleted![0]!.deleted) throw new Error("delete result mismatch");

    const staged = await show(db, "staged_transaction", `const [account, item, order] = await db.write(tx => [
  tx.stage(Account.insert({ accountId: "A2", balance: 20n })),
  tx.stage(Item.insert({ sku: "I2", price: 4n, stock: 3n })),
  tx.stage(OrderLine.insert({
    orderId: "O2", quantity: 1n, buyer: Account.get("A2"), item: Item.get("I2"),
  })),
]);
const answers = [...account, ...item, ...order];`, [
      Account.insert({ accountId: "A2", balance: 20n }),
      Item.insert({ sku: "I2", price: 4n, stock: 3n }),
      OrderLine.insert({ orderId: "O2", quantity: 1n, buyer: Account.get("A2"), item: Item.get("I2") }),
    ]);
    const values = staged.flat();
    emit("staged_transaction", "models", models(values));
    const order = values.at(-1) as OrderLine;
    if (order.buyer === null || order.item === null) throw new Error("staged dependency mismatch");

    const query = "match $x isa order-line; reduce $n = count;";
    emit("raw_unchecked", "call", `const tx = await db.rawTransaction("read");
try {
  const answer = await tx.executeQuery("match $x isa order-line; reduce $n = count;");
} finally {
  await tx.close();
}`);
    emit("raw_unchecked", "unchecked", "no plan, no hydration");
    const raw = await db.rawTransaction("read");
    try {
      emit("raw_unchecked", "raw", await raw.executeQuery(query));
    } finally {
      await raw.close();
    }
  } finally { db.close(); setDebugListener(null); }
}

await main();
