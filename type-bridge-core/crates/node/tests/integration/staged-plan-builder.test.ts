import assert from "node:assert/strict";
import * as fs from "node:fs";
import * as path from "node:path";
import { createRequire } from "node:module";
import { test } from "node:test";
import type { PlanFieldToken, PlanModelToken, PlanRoleToken } from "../../typescript/internal/index.js";

// Load the built package like the shared helpers do, so classes are shared.
const packageRoot = process.env["TYPE_BRIDGE_NODE_PACKAGE_ROOT"] ?? process.cwd();
const requirePackage = createRequire(import.meta.url);
const { PlanAuthority, TypeBridgeError, Database } = requirePackage(packageRoot) as typeof import(
  "../../typescript/public.js"
);
const { Plan, proxyTransaction, stagedTransaction } = requirePackage(
  path.join(packageRoot, "dist/internal/index.js"),
) as typeof import("../../typescript/internal/index.js");
const { ProxyConnection } = requirePackage(
  path.join(packageRoot, "dist/runtime-projection.js"),
) as typeof import("../../typescript/runtime-projection.js");

type Plan = InstanceType<typeof Plan>;
type PlanAuthority = InstanceType<typeof PlanAuthority>;

// A fresh instance of the live fixture `sdk_staged_fixture_serves_until_stopped`
// (crates/server/tests/staged_integration_tests.rs), separate from the one
// staged-proxy.test.ts consumes: every purchase here needs unbought stock.
interface Fixture {
  readonly direct_database: string;
  readonly profile: string;
  readonly declared_hex: string;
  readonly proxies: Record<"purchase" | "lost_reply" | "refused", {
    readonly database: string;
    readonly endpoint: string;
    readonly scope: string;
  }>;
}

const fixtureDir = process.env["TB_STAGED_BUILDER_FIXTURE_DIR"];
const skip = !fixtureDir
  && "requires a fresh staged proxy live fixture (TB_STAGED_BUILDER_FIXTURE_DIR)";

function fixture(): Fixture {
  return JSON.parse(
    fs.readFileSync(path.join(fixtureDir as string, "fixture.json"), "utf8"),
  ) as Fixture;
}

function connect(database: string) {
  return Database.connect(process.env["TYPEDB_ADDRESS"] ?? "localhost:1730", database, {
    httpPort: Number(process.env["TYPEDB_HTTP_PORT"] ?? "8000"),
  });
}

// The generated token shapes for the race schema.
function model<Id extends string>(kind: "entity" | "relation", label: string): PlanModelToken<Id> {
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
  return { kind: "role", owner: owner.typeKey, role: JSON.stringify({ declaring_relation: "purchase", label }) };
}
const Item = model<"item">("entity", "item");
const Account = model<"account">("entity", "account");
const Purchase = model<"purchase">("relation", "purchase");

/** The one-query purchase, built in TypeScript. */
function purchase(authority: PlanAuthority, order: string): Plan {
  const plan = Plan.builder();
  const item = plan.exact(Item);
  const buyer = plan.exact(Account);
  const orderInput = plan.input("order_id", "string");
  const itemInput = plan.input("item_id", "string");
  const accountInput = plan.input("account_id", "string");
  const itemKey = plan.field(item, field(Item, "item-id"));
  const buyerKey = plan.field(buyer, field(Account, "account-id"));
  const stock = plan.field(item, field(Item, "stock"));
  const price = plan.field(item, field(Item, "price"));
  const balance = plan.field(buyer, field(Account, "balance"));
  plan
    .where(itemKey.eq(itemInput))
    .where(buyerKey.eq(accountInput))
    .where(stock.gt(0n))
    .where(balance.ge(price));
  plan.update(item, field(Item, "stock"), plan.let("next_stock", stock.sub(1n)));
  plan.update(buyer, field(Account, "balance"), plan.let("next_balance", balance.sub(price)));
  plan
    .insert(Purchase)
    .field(field(Purchase, "order-id"), orderInput)
    .player(role(Purchase, "buyer"), buyer)
    .player(role(Purchase, "item"), item);
  plan.row([orderInput.value(order), itemInput.value("I1"), accountInput.value("A1")]);
  return plan.build(authority);
}

function authorityFor(live: Fixture): PlanAuthority {
  return new PlanAuthority(
    Buffer.from(live.declared_hex, "hex"),
    live.proxies.purchase.scope,
    live.profile,
  );
}

test("the TypeScript purchase commits directly and over the proxy with the same answers", { skip }, async () => {
  const live = fixture();
  const authority = authorityFor(live);
  const plans = [purchase(authority, "O1"), purchase(authority, "O2")];

  const db = connect(live.direct_database);
  const direct = stagedTransaction(db);
  const directAnswers = plans.map((plan) => direct.stage(plan));
  await direct.commit();

  const connection = await ProxyConnection.connect(authority, live.proxies.purchase.endpoint);
  const remote = await proxyTransaction(connection);
  const remoteAnswers = plans.map((plan) => remote.stage(plan));
  assert.throws(() => remoteAnswers[0]?.result(), /transaction_not_committed/);
  await remote.commit();

  const expected = [{ kind: "matched", value: 1 }, { kind: "matched", value: 0 }];
  assert.deepEqual(directAnswers.map((answer) => answer.result()), expected);
  assert.deepEqual(remoteAnswers.map((answer) => answer.result()), expected);

  // Dispose closes without committing; a closed transaction refuses work.
  await direct[Symbol.asyncDispose]();
  await direct[Symbol.asyncDispose]();
  assert.throws(() => direct.stage(plans[0] as Plan));
  await remote[Symbol.asyncDispose]();
  db.close();
});

test("await using closes without committing", { skip }, async () => {
  const live = fixture();
  const db = connect(live.proxies.lost_reply.database);
  const plan = purchase(authorityFor(live), "O-disposed");
  {
    await using tx = stagedTransaction(db);
    const answer = tx.stage(plan);
    assert.throws(() => answer.result(), /transaction_not_committed/);
  }
  // Nothing was bought: the next purchase still finds the stock.
  const tx = stagedTransaction(db, "write");
  const answer = tx.stage(purchase(authorityFor(live), "O-after"));
  await tx.commit();
  assert.deepEqual(answer.result(), { kind: "matched", value: 1 });
  tx.close();
  db.close();
});

test("a read transaction refuses a write plan", { skip }, () => {
  const live = fixture();
  const db = connect(live.direct_database);
  const tx = stagedTransaction(db, "read");
  // Lifecycle refusals are plain errors, as in the Rust SDK.
  assert.throws(() => tx.stage(purchase(authorityFor(live), "O-read")), /transaction_read_only/);
  tx.close();
  db.close();
});

test("two TypeScript transactions race for the last item and never oversell", { skip }, async () => {
  const live = fixture();
  const authority = authorityFor(live);
  // The refused proxy's database is seeded, and no test here writes to it.
  const db = connect(live.proxies.refused.database);
  const racer = async (order: string) => {
    const tx = stagedTransaction(db);
    const answer = tx.stage(purchase(authority, order));
    try {
      await tx.commit();
      return answer.result();
    } catch (error) {
      return error;
    } finally {
      await tx[Symbol.asyncDispose]();
    }
  };
  const outcomes = await Promise.all([racer("R1"), racer("R2")]);
  const bought = outcomes.filter(
    (outcome) => JSON.stringify(outcome) === JSON.stringify({ kind: "matched", value: 1 }),
  );
  assert.equal(bought.length, 1, `exactly one racer buys: ${JSON.stringify(outcomes)}`);
  for (const outcome of outcomes) {
    if (outcome instanceof Error) {
      assert.ok(outcome instanceof TypeBridgeError, String(outcome));
      assert.ok(outcome.failure, `the loser carries a typed failure: ${outcome.code}`);
    } else {
      assert.equal((outcome as { kind: string }).kind, "matched");
    }
  }
  db.close();
});

// The native step layer the TypeScript step surface builds on, from the same
// built package so the plan authority handles are shared.
interface StepValue { compare(comparator: string, other: StepValue): object }
interface StepThing {
  and(condition: object): StepThing;
  field(label: string): StepValue;
  set(owns: string[], values: StepValue[]): StepPlan;
  step(): StepPlan;
}
interface StepPlan { count(): StepPlan }
interface StagedStep { outcomeJson(): string }
interface StepProgram { explainJson(): string; stage(transaction: unknown): StagedStep }
interface StepNative {
  NodeStepThing: { get(type: string, key: string, value: StepValue): StepThing };
  NodeStepValue: {
    literal(valueType: string, value: unknown): StepValue;
    arith(op: string, lhs: StepValue, rhs: StepValue): StepValue;
  };
  NodeStepProgram: { withAuthority(authority: unknown, step: StepPlan): StepProgram };
  stepInsert(
    type: string,
    owns: string[],
    values: StepValue[],
    roles: string[],
    things: StepThing[],
  ): { step: StepPlan };
  stepPlan(steps: StepPlan[]): StepPlan;
}
const { loadNative } = requirePackage(path.join(packageRoot, "dist/internal/native.js")) as {
  loadNative(): unknown;
};
const { planAuthorityHandle } = requirePackage(path.join(packageRoot, "dist/internal/plan-internals.js")) as {
  planAuthorityHandle(authority: object): unknown;
};

/** The design's purchase as three native steps, counted like the walkthrough's. */
function stepPurchase(authority: PlanAuthority, order: string): StepProgram {
  const native = loadNative() as StepNative;
  const { NodeStepThing: Thing, NodeStepValue: Value } = native;
  const owns = (owner: PlanModelToken<string>, attribute: string) =>
    JSON.stringify({ owner: JSON.parse(owner.typeKey) as unknown, attribute });
  const text = (value: string) => Value.literal("string", value);
  const integer = (value: bigint) => Value.literal("integer", value);
  let item = Thing.get(Item.typeKey, "item-id", text("I2"));
  item = item.and(item.field("stock").compare("greater", integer(0n)));
  let buyer = Thing.get(Account.typeKey, "account-id", text("A2"));
  buyer = buyer.and(item.field("price").compare("less_or_equal", buyer.field("balance")));
  const take = item.set([owns(Item, "stock")], [Value.arith("sub", item.field("stock"), integer(1n))]);
  const charge = buyer.set(
    [owns(Account, "balance")],
    [Value.arith("sub", buyer.field("balance"), item.field("price"))],
  );
  const record = native.stepInsert(
    Purchase.typeKey,
    [owns(Purchase, "order-id")],
    [text(order)],
    [role(Purchase, "buyer").role, role(Purchase, "item").role],
    [buyer, item],
  ).step;
  return native.NodeStepProgram.withAuthority(
    planAuthorityHandle(authority),
    native.stepPlan([take, charge, record]).count(),
  );
}

/** How many `I2` items are sold out, as a counted native step read. */
function soldOut(authority: PlanAuthority): StepProgram {
  const native = loadNative() as StepNative;
  let item = native.NodeStepThing.get(Item.typeKey, "item-id", native.NodeStepValue.literal("string", "I2"));
  item = item.and(item.field("stock").compare("equal", native.NodeStepValue.literal("integer", 0n)));
  return native.NodeStepProgram.withAuthority(planAuthorityHandle(authority), item.step().count());
}

test("the purchase as native steps explains, stages and fires directly and over the proxy", { skip }, async () => {
  const live = fixture();
  const authority = authorityFor(live);
  const programs = [stepPurchase(authority, "S1"), stepPurchase(authority, "S2")];
  const explanation = JSON.parse(programs[0]?.explainJson() ?? "{}") as { steps: unknown[] };
  assert.equal(explanation.steps.length, 1, "one statement, explained without a connection");
  // Its own stock, so the earlier purchases here do not matter.
  const seed = 'insert $i isa item, has item-id "I2", has stock 1, has price 40; '
    + '$a isa account, has account-id "A2", has balance 100;';

  const db = connect(live.direct_database);
  await db.executeQuery(seed, "write");
  const direct = stagedTransaction(db);
  const directOutcomes = programs.map((program) => program.stage(direct.nativeHandle()));
  await direct.commit();

  const proxied = connect(live.proxies.purchase.database);
  await proxied.executeQuery(seed, "write");
  const connection = await ProxyConnection.connect(authority, live.proxies.purchase.endpoint);
  const remote = await proxyTransaction(connection);
  const remoteOutcomes = programs.map((program) => program.stage(remote.nativeHandle()));
  assert.throws(() => remoteOutcomes[0]?.outcomeJson(), /transaction_not_committed/);
  await remote.commit();

  const expected = [{ kind: "count", value: 1 }, { kind: "count", value: 0 }];
  const outcomes = (staged: StagedStep[]) => staged.map((step) => JSON.parse(step.outcomeJson()) as unknown);
  assert.deepEqual(outcomes(directOutcomes), expected);
  assert.deepEqual(outcomes(remoteOutcomes), expected);
  // The item is sold out on both targets.
  const read = stagedTransaction(db, "read");
  const remoteRead = await proxyTransaction(connection, "read");
  const checks = [soldOut(authority).stage(read.nativeHandle()), soldOut(authority).stage(remoteRead.nativeHandle())];
  await read.commit();
  await remoteRead.commit();
  assert.deepEqual(outcomes(checks), [{ kind: "count", value: 1 }, { kind: "count", value: 1 }]);
  for (const transaction of [direct, remote, read, remoteRead]) {
    transaction.close();
  }
  db.close();
  proxied.close();
});
