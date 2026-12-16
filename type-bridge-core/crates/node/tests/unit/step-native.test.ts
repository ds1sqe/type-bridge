import assert = require("node:assert/strict");
import { spawnSync } from "node:child_process";
import { once } from "node:events";
import fs = require("node:fs");
import path = require("node:path");
import test = require("node:test");
import { Worker } from "node:worker_threads";

import { debug, setDebugListener, type DebugEvent, PlanAuthority } from "../../typescript/public.js";
import { loadNative } from "../../typescript/internal/native.js";
import { planAuthorityHandle } from "../../typescript/internal/plan-internals.js";

// The native step layer the TypeScript step surface builds on; it is not
// part of the package's typed native module yet.
interface StepThing {
  and(condition: StepCondition): StepThing;
  links(role: string, player: StepThing): StepCondition;
  field(label: string): StepValue;
  set(owns: string[], values: StepValue[]): Step;
  unset(owns: string[]): Step;
  step(): Step;
}
interface StepValue {
  compare(comparator: string, other: StepValue): StepCondition;
}
type StepCondition = object;
interface Step {
  count(): Step;
  limit(rows: number): Step;
}
interface StepProgram {
  planBytes(): Buffer[];
  explainJson(): string;
  explainText(): string;
  resultJson(): string;
}
interface StepNative {
  NodeStepThing: {
    get(type: string, key: string, value: StepValue): StepThing;
    exact(type: string): StepThing;
  };
  stepSelect(kinds: string[], things: (StepThing | null)[], values: (StepValue | null)[]): Step;
  NodeStepValue: {
    literal(valueType: string, value: unknown): StepValue;
    arith(op: string, lhs: StepValue, rhs: StepValue): StepValue;
    thing(thing: StepThing): StepValue;
  };
  stepInsertMany(type: string, owns: string[][], values: StepValue[][], roles: string[][], players: StepThing[][]): Step;
  NodeStepProgram: { withAuthority(authority: unknown, step: Step): StepProgram };
  stepInsert(
    type: string,
    owns: string[],
    values: StepValue[],
    roles: string[],
    things: StepThing[],
  ): { step: Step; thing: StepThing };
  stepPlan(steps: Step[]): Step;
  NodePlanBuilder: new () => {
    subtypes(type: string): number;
    field(owner: number, owns: string): number;
    fieldValue(owner: number, owns: string): number;
    bindValue(owner: number, field: string, valueType: string, value: unknown): number;
    compare(left: Operand, comparator: string, right: Operand): void;
    exprOperand(operand: Operand): number;
    exprArith(op: string, lhs: number, rhs: number): number;
    letValue(owner: number, field: string, expr: number): number;
    update(owner: number, owns: string, value: Operand): void;
    insert(type: string): number;
    thingField(thing: number, owns: string, value: Operand): void;
    thingPlayer(thing: number, role: string, player: number): void;
    count(): void;
    build(authority: unknown): { canonicalBytes(): Buffer };
  };
}
interface Operand {
  kind: "binding" | "input" | "literal";
  index: number;
}

// Written by the Rust test `typescript_purchase_fixture_is_the_rust_hand_built_purchase`.
const fixture = JSON.parse(
  fs.readFileSync(path.resolve(process.cwd(), "tests/fixtures/plan-builder-purchase.json"), "utf8"),
) as { scope: string; profile: string; declared_hex: string };

const native = loadNative() as unknown as StepNative;
const authority = planAuthorityHandle(
  new PlanAuthority(Buffer.from(fixture.declared_hex, "hex"), fixture.scope, fixture.profile),
);

const ITEM = JSON.stringify({ kind: "entity", label: "item" });
const ACCOUNT = JSON.stringify({ kind: "entity", label: "account" });
const PURCHASE = JSON.stringify({ kind: "relation", label: "purchase" });
const owns = (owner: string, attribute: string) =>
  JSON.stringify({ owner: JSON.parse(owner) as unknown, attribute });
const role = (label: string) => JSON.stringify({ declaring_relation: "purchase", label });
const text = (value: string) => native.NodeStepValue.literal("string", value);
const integer = (value: bigint) => native.NodeStepValue.literal("integer", value);

/** The design's purchase: take the item, charge the buyer, record it. */
function purchaseSteps(order: string): Step {
  const { NodeStepThing: Thing, NodeStepValue: Value } = native;
  let item = Thing.get(ITEM, "item-id", text("I1"));
  item = item.and(item.field("stock").compare("greater", integer(0n)));
  let buyer = Thing.get(ACCOUNT, "account-id", text("A1"));
  buyer = buyer.and(item.field("price").compare("less_or_equal", buyer.field("balance")));
  const take = item.set(
    [owns(ITEM, "stock")],
    [Value.arith("sub", item.field("stock"), integer(1n))],
  );
  const charge = buyer.set(
    [owns(ACCOUNT, "balance")],
    [Value.arith("sub", buyer.field("balance"), item.field("price"))],
  );
  const record = native.stepInsert(
    PURCHASE,
    [owns(PURCHASE, "order-id")],
    [text(order)],
    [role("buyer"), role("item")],
    [buyer, item],
  ).step;
  return native.stepPlan([take, charge, record]);
}

/** The purchase as native steps, take, charge, record, lowers to one statement whose stages follow the steps. */
test("the purchase as native steps runs its stages in order and explains offline", () => {
  const program = native.NodeStepProgram.withAuthority(authority, purchaseSteps("O1").count());
  assert.equal(program.planBytes().length, 1);
  assert.deepEqual(JSON.parse(program.resultJson()), { kind: "count" });
  const explanation = JSON.parse(program.explainJson()) as {
    steps: { plan: { statements: string[] } }[];
  };
  assert.equal(explanation.steps.length, 1);
  const statement = explanation.steps[0]?.plan.statements[0] ?? "";
  // The buyer is first mentioned by the charge, so it is matched after the
  // stock write, in a match of its own; each write runs once per row.
  const stages = statement
    .split("; ")
    .map((part) => part.split(" ")[0])
    .filter((word) => ["match", "update", "insert", "reduce"].includes(word ?? ""));
  assert.deepEqual(stages, ["match", "update", "match", "update", "insert", "reduce"], statement);
  assert.match(statement, /reduce \$PlanCount = count;$/);
});

test("native steps refuse a model answer without a registry and a thing used before it exists", () => {
  assert.throws(
    () => native.NodeStepProgram.withAuthority(authority, purchaseSteps("O1")),
    /plan_returning_models_shape/,
  );
  const created = native.stepInsert(ITEM, [owns(ITEM, "item-id")], [text("I9")], [], []);
  const early = created.thing.set([owns(ITEM, "stock")], [integer(1n)]);
  assert.throws(
    () => native.NodeStepProgram.withAuthority(authority, native.stepPlan([early, created.step]).count()),
    /query_plan_step_not_created/,
  );
});

/** A lookup by a field that is no key counts every item it matches, as TypeQL's `has` does; it fails if the lookup is refused. */
test("get by a field that is no key counts every match", () => {
  const step = native.NodeStepThing.get(ITEM, "stock", integer(1n)).step().count();
  const program = native.NodeStepProgram.withAuthority(authority, step);
  const explanation = JSON.parse(program.explainJson()) as {
    steps: { plan: { statements: string[] } }[];
  };
  const statement = explanation.steps[0]?.plan.statements[0] ?? "";
  assert.match(statement, /\$item has stock /, statement);
  assert.match(statement, /reduce \$PlanCount = count;$/);
});

test("a collected column reaches the step core as a model read only by its column", () => {
  const { NodeStepThing: Thing } = native;
  const account = Thing.exact(ACCOUNT);
  let purchase = Thing.exact(PURCHASE);
  purchase = purchase.and(purchase.links(role("buyer"), account));
  const collected = native.stepSelect(["model", "collect"], [account, purchase], [null, null]).limit(2);
  assert.throws(
    () => native.NodeStepProgram.withAuthority(authority, collected),
    /plan_returning_models_shape/,
  );
  const twice = native.stepSelect(
    ["model", "model", "collect"],
    [account, purchase, purchase],
    [null, null, null],
  );
  assert.throws(
    () => native.NodeStepProgram.withAuthority(authority, twice),
    /query_plan_step_collect_scope/,
  );
});

test("a native step program explains as text its statements in order", () => {
  const program = native.NodeStepProgram.withAuthority(authority, purchaseSteps("O1").count());
  const explanation = JSON.parse(program.explainJson()) as { steps: { plan: { statements: string[] } }[] };
  assert.equal(program.explainText(), explanation.steps.flatMap((step) => step.plan.statements).join("\n\n"));
  const item = native.NodeStepThing.get(ITEM, "item-id", text("I1"));
  const unset = native.NodeStepProgram.withAuthority(authority, item.unset([owns(ITEM, "price")]).count());
  assert.match(unset.explainText(), /delete/);
});

test("native rows hold literals alone and a thing is only a function argument", () => {
  const item = native.NodeStepThing.get(ITEM, "item-id", text("I1"));
  const read = native.stepInsertMany(ITEM, [[owns(ITEM, "stock")]], [[item.field("stock")]], [[]], [[]]);
  assert.throws(() => native.NodeStepProgram.withAuthority(authority, read), /query_plan_step_rows_literal/);
  const rows = native.stepInsertMany(ITEM, [[owns(ITEM, "item-id")]], [[text("N1")]], [[]], [[]]);
  assert.throws(() => native.NodeStepProgram.withAuthority(authority, rows.limit(1)), /query_plan_step_rows_alone/);
  // Counted, the rows' statement ends in TypeDB's count of its rows.
  assert.match(native.NodeStepProgram.withAuthority(authority, rows.count()).explainText(), /reduce \$PlanCount = count;/);
  const thing = native.stepSelect(["value"], [null], [native.NodeStepValue.thing(item)]);
  assert.throws(() => native.NodeStepProgram.withAuthority(authority, thing), /query_plan_step_thing_value/);
});

/** The purchase for one order, built as a statement; building records one plan build. */
function buildPurchase(order: string): StepProgram {
  const program = native.NodeStepProgram.withAuthority(authority, purchaseSteps(order).count());
  program.planBytes();
  return program;
}

const counting = (count: () => void) => (event: DebugEvent) => {
  if (event.name === "type_bridge.plan.build") count();
};

test("a statement build forwards its debug record to the host listener without given values", async () => {
  const events: DebugEvent[] = [];
  setDebugListener((event) => events.push(event));
  try {
    for (let index = 0; index < 100; index++) buildPurchase(`LOG_SECRET_${index}`);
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
  buildPurchase("UNHEARD");
  await debug.flush();
});

test("debug.flush waits for the listener that was current at the call", async () => {
  let first = 0;
  let second = 0;
  setDebugListener(counting(() => first++));
  try {
    for (let index = 0; index < 5; index++) buildPurchase(`A${index}`);
    const queued = debug.flush();
    setDebugListener(counting(() => second++));
    for (let index = 0; index < 3; index++) buildPurchase(`B${index}`);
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
  buildPurchase("AFTER_WORKER");
  await debug.flush();
});

// A child process that builds a count of items as a statement, `times` times.
const childBuild = (times: number, then: string) => `
  const sdk = require('./dist/public.js');
  const { loadNative } = require('./dist/internal/native.js');
  const { planAuthorityHandle } = require('./dist/internal/plan-internals.js');
  const fixture = require('./tests/fixtures/plan-builder-purchase.json');
  const authority = planAuthorityHandle(new sdk.PlanAuthority(Buffer.from(fixture.declared_hex, 'hex'), fixture.scope, fixture.profile));
  const native = loadNative();
  let builds = 0;
  ${then === "count" ? "sdk.setDebugListener((event) => { if (event.name === 'type_bridge.plan.build') builds++; });" : ""}
  for (let index = 0; index < ${times}; index++) {
    const items = native.NodeStepThing.exact(JSON.stringify({ kind: 'entity', label: 'item' })).step().count();
    native.NodeStepProgram.withAuthority(authority, items).planBytes();
  }
  ${then === "count" ? "sdk.debug.flush().then(() => console.log('builds=' + builds));" : ""}
`;

test("a pending debug.flush keeps Node running until the records arrive", () => {
  // The record queue does not keep Node alive; the flush's own promise must.
  const result = spawnSync(process.execPath, ["-e", childBuild(10, "count")], { encoding: "utf8", timeout: 30_000 });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim(), "builds=10");
});

test("RUST_LOG fallback emits plan records on stderr", () => {
  const result = spawnSync(process.execPath, ["-e", childBuild(1, "log")], {
    env: { ...process.env, RUST_LOG: "type_bridge=debug" },
    encoding: "utf8",
  });
  assert.equal(result.status, 0, result.stderr);
  assert.ok(result.stderr.includes("type_bridge.plan.build"));
});

test("explain gives the statement's shape and counts without its given values", () => {
  const explanation = JSON.parse(buildPurchase("EXPLAIN_SECRET").explainJson()) as {
    fingerprint: { domain: string };
    write_statements: { min: number; max: number };
    steps: { plan: { given: { row_count: number } } }[];
  };
  assert.equal(explanation.fingerprint.domain, "typebridge.execution-program-shape");
  // Another order is the same shape.
  assert.deepEqual(explanation.fingerprint, JSON.parse(buildPurchase("OTHER").explainJson()).fingerprint);
  assert.deepEqual(explanation.write_statements, { min: 1, max: 1 });
  assert.equal(explanation.steps[0]?.plan.given.row_count, 1);
  assert.ok(!JSON.stringify(explanation).includes("EXPLAIN_SECRET"));
});
