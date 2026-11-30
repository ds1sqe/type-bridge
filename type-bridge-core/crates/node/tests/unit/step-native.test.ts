import assert = require("node:assert/strict");
import fs = require("node:fs");
import path = require("node:path");
import test = require("node:test");

import { PlanAuthority } from "../../typescript/public.js";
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
  stepInsertMany(type: string, owns: string[][], values: StepValue[][]): Step;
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

/** The same purchase recorded call by call: each comparison reads its own field, and the writes share theirs. */
function purchaseRecording(order: string): Buffer {
  const p = new native.NodePlanBuilder();
  const binding = (index: number): Operand => ({ kind: "binding", index });
  const input = (index: number): Operand => ({ kind: "input", index });
  const item = p.subtypes(ITEM);
  p.compare(binding(p.field(item, owns(ITEM, "item-id"))), "equal", input(p.bindValue(item, "item-id", "string", "I1")));
  const stock = p.field(item, owns(ITEM, "stock"));
  p.compare(binding(stock), "greater", input(p.bindValue(item, "stock", "integer", 0n)));
  const buyer = p.subtypes(ACCOUNT);
  p.compare(binding(p.field(buyer, owns(ACCOUNT, "account-id"))), "equal", input(p.bindValue(buyer, "account-id", "string", "A1")));
  const price = p.field(item, owns(ITEM, "price"));
  const balance = p.field(buyer, owns(ACCOUNT, "balance"));
  p.compare(binding(price), "less_or_equal", binding(balance));
  const taken = p.fieldValue(item, owns(ITEM, "stock"));
  const one = p.exprOperand(input(p.bindValue(item, "stock", "integer", 1n)));
  const nextStock = p.letValue(item, "stock", p.exprArith("sub", p.exprOperand(binding(taken)), one));
  p.update(item, owns(ITEM, "stock"), binding(nextStock));
  const charged = p.fieldValue(buyer, owns(ACCOUNT, "balance"));
  const cost = p.fieldValue(item, owns(ITEM, "price"));
  const nextBalance = p.letValue(
    buyer,
    "balance",
    p.exprArith("sub", p.exprOperand(binding(charged)), p.exprOperand(binding(cost))),
  );
  p.update(buyer, owns(ACCOUNT, "balance"), binding(nextBalance));
  const orderId = p.letValue(item, "order-id", p.exprOperand(input(p.bindValue(item, "order-id", "string", order))));
  const created = p.insert(PURCHASE);
  p.thingField(created, owns(PURCHASE, "order-id"), binding(orderId));
  p.thingPlayer(created, role("buyer"), buyer);
  p.thingPlayer(created, role("item"), item);
  p.count();
  return p.build(authority).canonicalBytes();
}

/** The plan without the `select; distinct` its writes run over; the native builder records the rest of the same calls. */
function withoutWriteProjection(bytes: Uint8Array): unknown {
  const plan = JSON.parse(Buffer.from(bytes).toString("utf8")) as {
    pipeline: { kind: string; bindings?: number[] }[];
    required_capabilities: string[];
  };
  assert.deepEqual(plan.pipeline.slice(1, 3).map((stage) => stage.kind), ["select", "distinct"]);
  assert.equal(plan.pipeline[1]!.bindings!.length, 5);
  plan.pipeline = [plan.pipeline[0]!, ...plan.pipeline.slice(3)];
  const projection = new Set(["query.stage.select", "query.stage.distinct", "query.pipeline.write-projection"]);
  plan.required_capabilities = plan.required_capabilities.filter((capability) => !projection.has(capability));
  return plan;
}

test("the purchase as native steps records the same calls and explains offline", () => {
  const program = native.NodeStepProgram.withAuthority(authority, purchaseSteps("O1").count());
  const plans = program.planBytes();
  assert.equal(plans.length, 1);
  assert.deepEqual(withoutWriteProjection(plans[0]!), JSON.parse(purchaseRecording("O1").toString("utf8")));
  assert.deepEqual(JSON.parse(program.resultJson()), { kind: "count" });
  const explanation = JSON.parse(program.explainJson()) as {
    steps: { plan: { statements: string[] } }[];
  };
  assert.equal(explanation.steps.length, 1);
  assert.match(explanation.steps[0]?.plan.statements[0] ?? "", /reduce \$PlanCount = count;$/);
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

test("get validates the key under the supplied authority", () => {
  const step = native.NodeStepThing.get(ITEM, "stock", integer(1n)).step().count();
  assert.throws(() => native.NodeStepProgram.withAuthority(authority, step), /query_plan_step_get_non_key/);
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
  const read = native.stepInsertMany(ITEM, [[owns(ITEM, "stock")]], [[item.field("stock")]]);
  assert.throws(() => native.NodeStepProgram.withAuthority(authority, read), /query_plan_step_rows_literal/);
  const rows = native.stepInsertMany(ITEM, [[owns(ITEM, "item-id")]], [[text("N1")]]);
  assert.throws(() => native.NodeStepProgram.withAuthority(authority, rows.count()), /query_plan_step_rows_alone/);
  const thing = native.stepSelect(["value"], [null], [native.NodeStepValue.thing(item)]);
  assert.throws(() => native.NodeStepProgram.withAuthority(authority, thing), /query_plan_step_thing_value/);
});
