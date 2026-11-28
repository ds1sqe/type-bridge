import assert = require("node:assert/strict");
import { spawnSync } from "node:child_process";
import { once } from "node:events";
import fs = require("node:fs");
import path = require("node:path");
import test = require("node:test");
import { Worker } from "node:worker_threads";

import { debug, setDebugListener, type DebugEvent, Iid, PlanAuthority, TypeBridgeError } from "../../typescript/public.js";
import { Plan, PlanBuilder, PlanExpr, decimal, type PlanFieldToken, type PlanModelToken, type PlanRoleToken } from "../../typescript/internal/index.js";

import { loadNative } from "../../typescript/internal/native.js";
import { planAuthorityHandle } from "../../typescript/internal/plan-internals.js";

// Written and checked by the Rust test
// `typescript_purchase_fixture_is_the_rust_hand_built_purchase`: the Rust
// SDK's hand-built purchase and the declared schema it was built under.
interface Fixture {
  readonly scope: string;
  readonly profile: string;
  readonly declared_hex: string;
  readonly purchase: { readonly order: string; readonly item_id: string; readonly account_id: string };
  readonly purchase_hex: string;
  readonly read_back_hex: string;
  readonly read_back_optional_hex: string;
}

const fixture = JSON.parse(
  fs.readFileSync(path.resolve(process.cwd(), "tests/fixtures/plan-builder-purchase.json"), "utf8"),
) as Fixture;

function authority(): PlanAuthority {
  return new PlanAuthority(Buffer.from(fixture.declared_hex, "hex"), fixture.scope, fixture.profile);
}

// The shapes a generated package's tokens carry (`Item`, `Item.stock`,
// `Purchase.roles.buyer`).
type Kind = "entity" | "relation";
function model<Id extends string>(kind: Kind, label: string): PlanModelToken<Id> {
  return { typeKey: JSON.stringify({ kind, label }) as Id };
}
function field<Id extends string>(owner: PlanModelToken<Id>, attribute: string): PlanFieldToken<Id> {
  return {
    kind: "field",
    owner: owner.typeKey,
    metadata: { declaring_id: { attribute, owner: JSON.parse(owner.typeKey) as unknown } },
  };
}
function role<Id extends string>(owner: PlanModelToken<Id>, label: string): PlanRoleToken<Id> {
  const relation = (JSON.parse(owner.typeKey) as { label: string }).label;
  return {
    kind: "role",
    owner: owner.typeKey,
    role: JSON.stringify({ declaring_relation: relation, label }),
  };
}

const Item = model<"item">("entity", "item");
const Account = model<"account">("entity", "account");
const Purchase = model<"purchase">("relation", "purchase");
const ItemFields = {
  itemId: field(Item, "item-id"),
  stock: field(Item, "stock"),
  price: field(Item, "price"),
};
const AccountFields = { accountId: field(Account, "account-id"), balance: field(Account, "balance") };
const PurchaseTokens = {
  orderId: field(Purchase, "order-id"),
  buyer: role(Purchase, "buyer"),
  item: role(Purchase, "item"),
};

/** The purchase as the guide writes it, in the Rust SDK's call order. */
function purchase(order: string, itemId: string, accountId: string, under: PlanAuthority = authority()): Plan {
  const plan = Plan.builder();
  const item = plan.exact(Item);
  const buyer = plan.exact(Account);
  const orderInput = plan.input("order_id", "string");
  const itemInput = plan.input("item_id", "string");
  const accountInput = plan.input("account_id", "string");
  const itemKey = plan.field(item, ItemFields.itemId);
  const buyerKey = plan.field(buyer, AccountFields.accountId);
  const stock = plan.field(item, ItemFields.stock);
  const price = plan.field(item, ItemFields.price);
  const balance = plan.field(buyer, AccountFields.balance);
  plan
    .where(itemKey.eq(itemInput))
    .where(buyerKey.eq(accountInput))
    .where(stock.gt(0n))
    .where(balance.ge(price));
  const nextStock = plan.let("next_stock", stock.sub(1n));
  const nextBalance = plan.let("next_balance", balance.sub(price));
  plan.update(item, ItemFields.stock, nextStock).update(buyer, AccountFields.balance, nextBalance);
  plan
    .insert(Purchase)
    .field(PurchaseTokens.orderId, orderInput)
    .player(PurchaseTokens.buyer, buyer)
    .player(PurchaseTokens.item, item);
  plan.row([orderInput.value(order), itemInput.value(itemId), accountInput.value(accountId)]);
  return plan.build(under);
}

function buildError(build: () => unknown): TypeBridgeError {
  try {
    build();
  } catch (error) {
    assert.ok(error instanceof TypeBridgeError, `expected TypeBridgeError, got ${String(error)}`);
    return error;
  }
  assert.fail("build unexpectedly succeeded");
}

test("the TypeScript purchase equals the Rust hand-built purchase byte for byte", () => {
  const { order, item_id, account_id } = fixture.purchase;
  const plan = purchase(order, item_id, account_id);
  assert.equal(Buffer.from(plan.canonicalBytes()).toString("hex"), fixture.purchase_hex);
  assert.equal(plan.writes(), true);
  assert.match(plan.fingerprint(), /^[0-9a-f]{64}$/);
  // Another row is another plan: different bytes, same shape.
  assert.notEqual(Buffer.from(purchase("O2", item_id, account_id).canonicalBytes()).toString("hex"), fixture.purchase_hex);
});

test("derived names follow labels and take a suffix on collision", () => {
  const plan = new PlanBuilder();
  const left = plan.exact(Item);
  const right = plan.exact(Item);
  const leftStock = plan.field(left, ItemFields.stock);
  const rightStock = plan.field(right, ItemFields.stock);
  // A read must connect its things.
  plan.where(leftStock.ge(rightStock));
  plan.returning([leftStock, rightStock]);
  const json = JSON.parse(Buffer.from(plan.build(authority()).canonicalBytes()).toString("utf8")) as {
    bindings: { variable: string }[];
  };
  assert.deepEqual(
    json.bindings.map((binding) => binding.variable),
    ["item", "item_2", "item_stock", "item_2_stock"],
  );
});

test("reads answer rows, count or exists, and never write", () => {
  const operations = (["rows", "count", "exists"] as const).map((terminal) => {
    const plan = new PlanBuilder();
    const item = plan.subtypes(Item);
    const stock = plan.field(item, ItemFields.stock);
    const doubled = plan.let("doubled", PlanExpr.max(stock.mul(2n), PlanExpr.abs(-1n)));
    plan.where(doubled.gt(0n));
    if (terminal === "rows") plan.returning([item, doubled]);
    if (terminal === "count") plan.count();
    if (terminal === "exists") plan.exists();
    const built = plan.build(authority());
    assert.equal(built.writes(), false);
    return (JSON.parse(Buffer.from(built.canonicalBytes()).toString("utf8")) as { operation: unknown })
      .operation;
  });
  assert.equal(new Set(operations.map((operation) => JSON.stringify(operation))).size, 3);
});

test("builder calls never throw on content; build reports the first error", () => {
  const duplicate = new PlanBuilder();
  duplicate.input("order_id", "string");
  duplicate.input("order_id", "string");
  assert.equal(buildError(() => duplicate.build(authority())).code, "query_plan_builder_duplicate_name");

  const countedWrite = new PlanBuilder();
  const item = countedWrite.exact(Item);
  countedWrite.update(item, ItemFields.stock, 1n).exists();
  assert.equal(buildError(() => countedWrite.build(authority())).code, "query_plan_builder_write_operation");

  const badLiteral = new PlanBuilder();
  const priced = badLiteral.exact(Item);
  badLiteral.where(badLiteral.field(priced, ItemFields.price).gt(decimal("not-a-decimal")));
  badLiteral.input("order_id", "string");
  badLiteral.input("order_id", "string");
  // The literal came first, so it is the reported error.
  assert.notEqual(buildError(() => badLiteral.build(authority())).code, "query_plan_builder_duplicate_name");

  const badIdentity = new PlanBuilder();
  badIdentity.exact({ typeKey: "not json" });
  assert.equal(buildError(() => badIdentity.build(authority())).code, "invalid_model_identity");

  const unowned = new PlanBuilder();
  const account = unowned.exact(Account);
  unowned.update(account, ItemFields.stock as unknown as PlanFieldToken<"account">, 1n);
  buildError(() => unowned.build(authority()));
});

test("handles belong to their builder", () => {
  const first = new PlanBuilder();
  const second = new PlanBuilder();
  const item = first.exact(Item);
  assert.throws(() => second.field(item, ItemFields.stock), TypeError);
  assert.throws(() => second.delete(item), TypeError);
});

test("an inserted thing takes fields and players; a plain value is not a plan", () => {
  const plan = new PlanBuilder();
  const item = plan.exact(Item);
  const buyer = plan.exact(Account);
  // A put's players alone do not connect two matches.
  plan.where(plan.field(item, ItemFields.price).le(plan.field(buyer, AccountFields.balance)));
  const created = plan.put(Purchase).player(PurchaseTokens.item, item).player(PurchaseTokens.buyer, buyer).thing();
  plan.returning([created]);
  assert.equal(plan.build(authority()).writes(), true);
  assert.throws(() => Plan.prototype.canonicalBytes.call({} as Plan), TypeError);
});

// Compile-time checks only; never called.
function typeChecks(plan: PlanBuilder): void {
  const item = plan.exact(Item);
  const account = plan.exact(Account);
  // @ts-expect-error a field token of another model
  plan.field(item, AccountFields.balance);
  // @ts-expect-error a role of another relation's model
  plan.links(account, PurchaseTokens.buyer, item);
  // @ts-expect-error numbers are not literals
  plan.field(item, ItemFields.stock).gt(1);
}
void typeChecks;

for (const required of [false, true]) {
  test(`fetch bytes equal the core builder (item required=${required})`, () => {
    const plan = Plan.builder();
    const purchase = plan.exact(Purchase);
    const key = plan.field(purchase, PurchaseTokens.orderId);
    const order = plan.input("order_id", "string");
    plan.where(key.eq(order)).fetch(purchase, [PurchaseTokens.buyer, [PurchaseTokens.item, required]]);
    plan.row([order.value("O1")]);
    assert.equal(Buffer.from(plan.build(authority()).canonicalBytes()).toString("hex"),
      required ? fixture.read_back_hex : fixture.read_back_optional_hex);
  });
}
for (const fetchFirst of [false, true]) {
  for (const terminal of ["fetch", "returning", "count", "exists"] as const) {
    test(`fetch terminal conflict ${terminal}, fetch first=${fetchFirst}`, () => {
      const plan = Plan.builder();
      const thing = plan.exact(Purchase);
      if (fetchFirst) plan.fetch(thing);
      if (terminal === "fetch") plan.fetch(thing);
      else if (terminal === "returning") plan.returning([]);
      else plan[terminal]();
      if (!fetchFirst) plan.fetch(thing);
      assert.equal(buildError(() => plan.build(authority())).code,
        `query_plan_builder_${terminal === "fetch" ? "fetch_once" : "terminal_conflict"}`);
    });
  }
}



test("plan build forwards debug metadata to the host listener", async () => {
  const events: DebugEvent[] = [];
  setDebugListener((event) => events.push(event));
  try {
    for (let index = 0; index < 100; index++) purchase("LOG_SECRET", `I${index}`, "A1").canonicalBytes();
    // Records are queued for the JS thread; the flush waits for every one.
    await debug.flush();
    assert.equal(events.filter((event) => event.name === "type_bridge.plan.build").length, 100);
    assert.ok(!JSON.stringify(events).includes("LOG_SECRET"));
  } finally {
    setDebugListener(null);
  }
});

test("debug.flush resolves at once without a listener", { timeout: 5_000 }, async () => {
  setDebugListener(null);
  purchase("UNHEARD", "I1", "A1").canonicalBytes();
  await debug.flush();
});

test("a pending debug.flush keeps Node running until the records arrive", () => {
  // The record queue does not keep Node alive; the flush's own promise must.
  const script = `
    const sdk = require('./dist/public.js');
    const { Plan } = require('./dist/internal/index.js');
    const fixture = require('./tests/fixtures/plan-builder-purchase.json');
    const authority = new sdk.PlanAuthority(Buffer.from(fixture.declared_hex, 'hex'), fixture.scope, fixture.profile);
    let builds = 0;
    sdk.setDebugListener((event) => { if (event.name === 'type_bridge.plan.build') builds++; });
    for (let index = 0; index < 10; index++) {
      const builder = Plan.builder();
      builder.exact({typeKey: JSON.stringify({kind: 'entity', label: 'item'})});
      builder.count();
      builder.build(authority);
    }
    sdk.debug.flush().then(() => console.log('builds=' + builds));
  `;
  const result = spawnSync(process.execPath, ["-e", script], { encoding: "utf8", timeout: 30_000 });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim(), "builds=10");
});

test("debug.flush waits for the listener that was current at the call", async () => {
  let first = 0;
  let second = 0;
  const builds = (count: () => void) => (event: DebugEvent) => {
    if (event.name === "type_bridge.plan.build") count();
  };
  setDebugListener(builds(() => first++));
  try {
    for (let index = 0; index < 5; index++) purchase("A", `I${index}`, "A1").canonicalBytes();
    const queued = debug.flush();
    setDebugListener(builds(() => second++));
    for (let index = 0; index < 3; index++) purchase("B", `I${index}`, "A1").canonicalBytes();
    // Settles although its listener was replaced, after that listener's records.
    await queued;
    assert.equal(first, 5);
    await debug.flush();
    assert.equal(second, 3);
    assert.equal(first, 5);
  } finally {
    setDebugListener(null);
  }
});

test("a listener left by an exited worker does not hold debug.flush", { timeout: 10_000 }, async () => {
  // The worker shares this process's native listener slot; its queue dies with it.
  const sdk = JSON.stringify(path.resolve(__dirname, "../../typescript/public.js"));
  const worker = new Worker(`require(${sdk}).setDebugListener(() => {});`, { eval: true });
  await once(worker, "exit");
  await debug.flush();
  purchase("AFTER_WORKER", "I1", "A1").canonicalBytes();
  await debug.flush();
});


test("RUST_LOG fallback emits plan records on stderr", () => {
  const script = `
    const sdk = require('./dist/public.js');
    const { Plan } = require('./dist/internal/index.js');
    const fixture = require('./tests/fixtures/plan-builder-purchase.json');
    const authority = new sdk.PlanAuthority(Buffer.from(fixture.declared_hex, 'hex'), fixture.scope, fixture.profile);
    const builder = Plan.builder();
    builder.exact({typeKey: JSON.stringify({kind: 'entity', label: 'item'})});
    builder.count();
    builder.build(authority).canonicalBytes();
  `;
  const result = spawnSync(process.execPath, ["-e", script], { env: { ...process.env, RUST_LOG: "type_bridge=debug" }, encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  assert.ok(result.stderr.includes("type_bridge.plan.build"));
});

test("explain returns the shared metadata without given values", () => {
  const plan = purchase("EXPLAIN_SECRET", "I1", "A1");
  const explanation = plan.explain();
  assert.notEqual(explanation.fingerprint.digest, plan.fingerprint());
  assert.equal(explanation.fingerprint.domain, "typebridge.query.plan-shape");
  assert.deepEqual(explanation.fingerprint, purchase("OTHER_SECRET", "I2", "A2").explain().fingerprint);
  assert.equal(explanation.given.row_count, 1);
  assert.equal(explanation.write_statements, 1);
  assert.equal(explanation.read_statements, 0);
  assert.equal(explanation.statements.length, 1);
  assert.ok(!JSON.stringify(explanation).includes("EXPLAIN_SECRET"));
});

test("explainProgram wraps every staged plan without given values", () => {
  const plan = purchase("PROGRAM_SECRET", "I1", "A1");
  const program = plan.explainProgram();
  assert.equal(program.format, "typebridge.execution-program-explanation/v1");
  assert.equal(program.steps.length, 1);
  const [step] = program.steps;
  assert.equal(step?.kind, "bound");
  assert.deepEqual(step?.kind === "bound" ? step.plan : undefined, plan.explain());
  assert.deepEqual(program.write_statements, { min: 1, max: 1 });
  assert.ok(!JSON.stringify(program).includes("PROGRAM_SECRET"));
});

test("staged builder keeps typed IID references and rejects authored reference values", () => {
  const builder = new PlanBuilder();
  const iid = builder.input("target_iid", "iid");
  const item = builder.exact(Item);
  builder.byIidInput(item, iid).returning([item]);
  const reference = { input: iid, sourcePlan: 0, sourceColumn: 0, expectedTypes: [Item] };
  const staged = builder.buildStaged(authority(), [[iid.absent()], [iid.absent()]], [reference]);
  assert.deepEqual(JSON.parse(staged.nativeHandle().resultRefsJson()), [
    { input: 0, source_plan: 0, source_column: 0, expected_types: [{ kind: "entity", label: "item" }] },
  ]);
  assert.throws(() => builder.buildStaged(authority(), [[iid.value(new Iid("0x10"))]], [reference]), (error: unknown) => error instanceof TypeBridgeError && error.code === "query_stage_result_ref_template");
  const foreign = new PlanBuilder().input("foreign", "string");
  assert.throws(() => builder.buildStaged(authority(), [[foreign.absent()]], [reference]), /does not belong|plan handle does not belong/);
});


test("nominal IID literal and input authoring keep native plan bytes", () => {
  const schema = authority();
  const nativeAuthority = planAuthorityHandle(schema);
  assert.ok(nativeAuthority);
  const identity = new Iid("0xAb12");
  const typed = new PlanBuilder();
  const item = typed.exact(Item);
  typed.byIid(item, identity);
  typed.returning([item]);
  const native = new (loadNative().NodePlanBuilder)();
  const nativeItem = native.exact(Item.typeKey);
  native.byIid(nativeItem, "0xAb12");
  native.returning([nativeItem]);
  assert.deepEqual(typed.build(schema).canonicalBytes(), native.build(nativeAuthority).canonicalBytes());
  assert.throws(() => Reflect.apply(typed.byIid, typed, [item, "0xAb12"]), TypeError);
  for (const optional of [false, true]) {
    const builder = new PlanBuilder();
    const column = optional ? builder.optionalInput("target", "iid") : builder.input("target", "iid");
    const root = builder.exact(Item);
    builder.byIidInput(root, column).returning([root]);
    builder.row([column.value(identity)]);
    if (optional) builder.row([column.absent()]);
    const wire = new (loadNative().NodePlanBuilder)();
    const wireColumn = wire.input("target", "string", optional);
    const wireRoot = wire.exact(Item.typeKey);
    wire.byIidInput(wireRoot, wireColumn);
    wire.returning([wireRoot]);
    wire.row([wireColumn], [wire.literal("string", "0xAb12")]);
    if (optional) wire.row([wireColumn], [null]);
    assert.deepEqual(builder.build(schema).canonicalBytes(), wire.build(nativeAuthority).canonicalBytes());
    assert.throws(() => builder.row([Reflect.apply(column.value, column, ["0xAb12"])]), TypeError);
  }
});

test("untyped callers cannot declare long plan inputs", () => {
  const plan = new PlanBuilder();
  Reflect.apply(plan.input, plan, ["quantity", "long"]);
  plan.count();
  assert.equal(buildError(() => plan.build(authority())).code, "query_builder_value_type");
});

// Written and checked by the Rust test
// `downloaded_purchase_authority_fixture_matches_the_package`: the purchase
// package's canonical authority bytes as a proxy serves them.
interface AuthorityFixture {
  readonly authority_hex: string;
  readonly fingerprint: string;
  readonly mismatched_fingerprint: string;
  readonly purchase_hex: string;
}

const authorityFixture = JSON.parse(
  fs.readFileSync(
    path.resolve(process.cwd(), "../../../tests/fixtures/plan_builder/purchase_authority.json"),
    "utf8",
  ),
) as AuthorityFixture;

test("an authority from downloaded bytes builds the package's purchase byte for byte", () => {
  const bytes = Buffer.from(authorityFixture.authority_hex, "hex");
  const downloaded = PlanAuthority.fromSchemaAuthority(bytes, authorityFixture.fingerprint);
  assert.equal(downloaded.authorityFingerprint, authorityFixture.fingerprint);
  assert.equal(authority().authorityFingerprint, undefined);
  const { order, item_id, account_id } = fixture.purchase;
  assert.equal(
    Buffer.from(purchase(order, item_id, account_id, downloaded).canonicalBytes()).toString("hex"),
    authorityFixture.purchase_hex,
  );
  for (const [wrong, code] of [
    [authorityFixture.mismatched_fingerprint, "schema_authority_fingerprint_mismatch"],
    ["", "schema_authority_fingerprint_invalid"],
    [authorityFixture.fingerprint.toUpperCase(), "schema_authority_fingerprint_invalid"],
  ] as const) {
    assert.equal(buildError(() => PlanAuthority.fromSchemaAuthority(bytes, wrong)).code, code);
  }
  assert.throws(
    () => PlanAuthority.fromSchemaAuthority(bytes, 7 as unknown as string),
    TypeError,
  );
});

test("staged reads run on their own literal rows", () => {
  const builder = new PlanBuilder();
  const item = builder.exact(Item);
  const stock = builder.field(item, ItemFields.stock);
  builder.where(stock.ge(1n)).returning([item]);
  // No caller rows: the literal travels in the plan's own given row.
  builder.buildStaged(authority(), []);
});
