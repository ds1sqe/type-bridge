import assert from "node:assert/strict";
import test from "node:test";

import { createRustDatabaseFromNative, Iid, type NativeDatabase } from "../../typescript/index.js";
import { count, defineModel, sum, type One, type Role, type StepPackage, type Tx } from "../../typescript/steps.js";
import { isRegisteredConnection, rustDatabaseHandle } from "../../typescript/internal/runtime-handles.js";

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
    field: '{"owner":{"kind":"entity","label":"device"},"attribute":"qty"}',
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
  // Every field of a tuple group is checked, not only the first.
  assert.throws(() => device.groupBy(device.qty, phoneQty).reduce(count()).explain(), error);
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
