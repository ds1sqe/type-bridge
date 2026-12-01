import assert from "node:assert/strict";
import test from "node:test";

import { createRustDatabaseFromNative, Iid, TypeBridgeError, type NativeDatabase, type NativeTransactionContext, type Database } from "../../typescript/index.js";
import { count, defineModel, sum, type One, type Role, type StepPackage, type Tx } from "../../typescript/steps.js";
import { type TransactionContext } from "../../typescript/internal/index.js";
import { InstalledRuntimeProjection, projectedManagerNativeCall, type RuntimeProjectionConnection } from "../../typescript/internal/index.js";
import {
  isRegisteredConnection,
  registerDatabaseHandle,
  registerTransactionHandle,
  rustDatabaseHandle,
} from "../../typescript/internal/runtime-handles.js";

test("package-owned native databases are registered and retain idempotent close", () => {
  let closed = false;
  const native = {
    close: (): void => {
      closed = true;
    },
    isConnected: (): boolean => !closed,
  } as NativeDatabase;
  const database = createRustDatabaseFromNative(native);

  assert.equal(isRegisteredConnection(database), true);
  assert.equal(rustDatabaseHandle(database), native);
  assert.equal(database.isConnected(), true);
  database.close();
  database.close();
  assert.equal(database.isConnected(), false);
});

test("step writes require a plain object for each field row", () => {
  const Item = defineModel<unknown, object, null, unknown, true>({} as StepPackage, {
    type: JSON.stringify({ kind: "entity", label: "item" }), concrete: true, key: null, fields: {}, roles: {},
  });
  const items = Item.all();
  const error = { name: "TypeError", message: /plain object/ };
  for (const row of [new Map([["nick", "value"]]), new Date(), Object.create({ nick: "inherited" }) as object]) {
    assert.throws(() => Item.insert(row), error);
    assert.throws(() => Item.put(row), error);
    assert.throws(() => Item.insert([{}, row]), error);
    assert.throws(() => Item.put([{}, row]), error);
    assert.throws(() => items.set(row), error);
  }
  assert.throws(() => Item.insert([[]]), error);
  Item.insert(Object.create(null));
});

test("class fields, roles and IIDs are checked against the receiving model while building the statement", () => {
  const pkg = {} as StepPackage;
  const qty = {
    attribute: "qty", kind: "integer", attributeType: '{"kind":"attribute","label":"qty"}',
    owns: '{"owner":{"kind":"entity","label":"device"},"attribute":"qty"}',
  };
  type Fields = { qty: One<{ value: bigint }, bigint> };
  const model = (label: string) => defineModel<unknown, Fields, null, unknown, true>(pkg, {
    type: JSON.stringify({ kind: "entity", label }), concrete: true, key: null, fields: { qty }, roles: {},
  });
  const device = model("device").all();
  const Phone = model("phone");
  const phoneQty = Phone.qty;
  const error = { constructor: TypeError, message: "phone.qty cannot be used on a device binding. Bind phone instead." };
  assert.throws(() => device.where(device.qty.gt(phoneQty)), error);
  assert.throws(() => device.where(phoneQty.isPresent()), error);
  assert.throws(() => device.sort(phoneQty.desc()).explain(), error);
  assert.throws(() => device.set({ qty: phoneQty }).explain(), error);
  assert.throws(() => device.reduce(sum(phoneQty)).explain(), error);
  assert.throws(() => device.groupBy(phoneQty).reduce(count()).explain(), error);
  assert.throws(() => device.where(Phone.iid.eq(new Iid("0x10"))), {
    constructor: TypeError, message: "phone.iid cannot be used on a device binding. Bind phone instead.",
  });
  const Lease = defineModel<unknown, { held: Role<unknown, true> }, null, unknown, true>(pkg, {
    type: JSON.stringify({ kind: "relation", label: "lease" }), concrete: true, key: null, fields: {},
    roles: { held: { role: '{"declaring_relation":"lease","label":"held"}' } },
  });
  assert.throws(() => device.where(Lease.held.eq(device)), {
    constructor: TypeError, message: "lease.held cannot be used on a device binding. Bind lease instead.",
  });
});

test("a retained stage method closes as soon as its block returns or throws", async () => {
  const db = createRustDatabaseFromNative({
    isConnected: () => true,
    stagedTransaction: () => ({ async commit() {}, close() {} }),
  } as NativeDatabase);
  const items = defineModel({} as StepPackage, {
    type: JSON.stringify({ kind: "entity", label: "item" }), concrete: true, key: null, fields: {}, roles: {},
  }).all();
  let stage!: Tx<"read">["stage"];
  const done = db.read((tx) => { stage = tx.stage; return []; });
  assert.throws(() => stage(items), { code: "transaction_closed" });
  assert.deepEqual(await done, []);

  const failure = new Error("block failed");
  await assert.rejects(db.read((tx) => { stage = tx.stage; throw failure; }), failure);
  assert.throws(() => stage(items), { code: "transaction_closed" });
});

const nativeDiagnostic = Object.freeze({
  category: "cardinality",
  code: "not_unique",
  message: "the query returned more than one row",
  path: [{ kind: "operation" }],
  details: { actual: { kind: "count", value: "2" } },
  failure: null,
  commit_failure: null,
  retry_safe: true,
});

function throwNativeDiagnostic(): never {
  throw new Error(JSON.stringify(nativeDiagnostic));
}

test("generated manager calls preserve structured SDK diagnostics", () => {
  assert.throws(() => projectedManagerNativeCall(throwNativeDiagnostic), (error: unknown) => {
    assert.ok(error instanceof TypeBridgeError);
    assert.equal(error.category, nativeDiagnostic.category);
    assert.equal(error.code, nativeDiagnostic.code);
    assert.equal(error.message, nativeDiagnostic.message);
    assert.deepEqual(error.path, nativeDiagnostic.path);
    assert.deepEqual(error.details, nativeDiagnostic.details);
    return true;
  });
});

// Direct terminals are native Promises; a failure arrives as a rejection.
const rejectNativeDiagnostic = async (): Promise<never> => throwNativeDiagnostic();

function directExecutionFixture(): {
  projection: InstalledRuntimeProjection;
  query: never;
} {
  const projection = new InstalledRuntimeProjection({
    revalidateMatchDiagnostic: (diagnostic: string): string => diagnostic,
  } as never);
  const query = {
    fetchRowsDiagnostic: () => "{}",
    pageByDiagnostic: () => "{}",
    countByDiagnostic: () => "{}",
    existsByDiagnostic: () => "{}",
    reduceByDiagnostic: () => "{}",
    reduceByFieldDiagnostic: () => "{}",
    reduceByFieldsDiagnostic: () => "{}",
    executeFetchRowsOwned: rejectNativeDiagnostic,
    executeFetchRowsBorrowed: rejectNativeDiagnostic,
    executePageByOwned: rejectNativeDiagnostic,
    executePageByBorrowed: rejectNativeDiagnostic,
    executeCountByOwned: rejectNativeDiagnostic,
    executeCountByBorrowed: rejectNativeDiagnostic,
    executeExistsByOwned: rejectNativeDiagnostic,
    executeExistsByBorrowed: rejectNativeDiagnostic,
    executeReduceByOwned: rejectNativeDiagnostic,
    executeReduceByBorrowed: rejectNativeDiagnostic,
    executeReduceByFieldOwned: rejectNativeDiagnostic,
    executeReduceByFieldBorrowed: rejectNativeDiagnostic,
    executeReduceByFieldsOwned: rejectNativeDiagnostic,
    executeReduceByFieldsBorrowed: rejectNativeDiagnostic,
  } as never;
  return { projection, query };
}

test("direct generated terminals project native diagnostics for both ownership paths", async () => {
  const database = {} as Database;
  registerDatabaseHandle(database, {} as NativeDatabase);
  const transaction = {} as TransactionContext;
  registerTransactionHandle(
    transaction,
    {} as NativeTransactionContext,
  );
  const { projection, query } = directExecutionFixture();
  const root = {} as never;
  const field = {} as never;
  const calls: readonly [
    string,
    (connection: RuntimeProjectionConnection) => Promise<unknown>,
  ][] = [
    ["rows", (connection) =>
      projection.direct(connection).rows(query, [], 0n, 1n, "exactly_one")],
    ["page", (connection) =>
      projection.direct(connection).page(query, root, [], 0n, 1n, true)],
    ["count", (connection) =>
      projection.direct(connection).count(query, root)],
    ["exists", (connection) =>
      projection.direct(connection).exists(query, root)],
    ["reduce", (connection) =>
      projection.direct(connection).reduce(query, root, null, ["count"], [null])],
    ["reduceByField", (connection) =>
      projection.direct(connection).reduceByField(
        query,
        root,
        field,
        ["count"],
        [null],
      )],
    ["reduceByFields", (connection) =>
      projection.direct(connection).reduceByFields(
        query,
        root,
        [field],
        ["count"],
        [null],
      )],
  ];

  for (const [ownership, connection] of [
    ["owned", database],
    ["borrowed", transaction],
  ] as const) {
    for (const [terminal, invoke] of calls) {
      await assert.rejects(invoke(connection), (error: unknown) => {
        assert.ok(error instanceof TypeBridgeError, `${ownership} ${terminal}`);
        assert.equal(error.category, nativeDiagnostic.category);

        assert.equal(error.code, nativeDiagnostic.code);
        assert.equal(error.message, nativeDiagnostic.message);
        assert.deepEqual(error.path, nativeDiagnostic.path);
        assert.deepEqual(error.details, nativeDiagnostic.details);
        return true;
      });
    }
  }
});
