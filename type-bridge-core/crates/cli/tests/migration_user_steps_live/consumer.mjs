import assert from "node:assert/strict";
import { MigrationCancellation } from "@type-bridge/node";
import {
  Person, DirectConnectionPolicy, connect, openMigrationCatalog,
} from "./dist/index.js";

const db = connect(new DirectConnectionPolicy(
  process.env.TYPEDB_ADDRESS,
  process.env.TYPE_BRIDGE_CALLBACK_DATABASE,
  {
    username: process.env.TYPEDB_USERNAME ?? "admin",
    password: process.env.TYPEDB_PASSWORD ?? "password",
    httpPort: Number(process.env.TYPEDB_HTTP_PORT),
  },
));
assert.equal(db.inspectDatabasePair(), "absent");
db.createDatabaseOutcome();
const catalog = openMigrationCatalog();
const ids = Array.from({ length: catalog.length }, (_, i) => catalog.entry(i).id);

function plan(applied, targets, reverse = false) {
  const preview = reverse
    ? catalog.previewRollback(applied, targets)
    : catalog.previewApply(applied, targets);
  const builder = preview.approvalBuilder();
  for (let i = 0; i < preview.migrationCount(); i++) {
    if (["opaque", "destructive"].includes(preview.migration(i).safety)) builder.approve(i);
  }
  return preview.authorize(builder.finish());
}

console.log((await plan([], [ids[0]]).execute(db, "node-initial")).status);
await db.executeQuery(
  'insert $p isa person, has ssn "1231"; $q isa person, has ssn "1232";', "write",
);
const escaped = [];
let fail = true;
let cancellation;
let rawOutcome;
let caughtWrite;
catalog.register("derive-gender", async tx => {
  escaped.push(tx);
  const all = Person.all().sort(Person.ssn);
  const [people, total] = await tx.read(block => [block.stage(all), block.stage(Person.all().count())]);
  assert.equal(total, 2n);
  assert.deepEqual(people.map(person => person.ssn.value), ["1231", "1232"]);
  await assert.rejects(tx.read(block => [block.stage(Person.all().set({ gender: "wrong" }))]),
    { code: "query_plan_read_only" });
  await assert.rejects(tx.write(Person.insert([{ ssn: "bulk1" }, { ssn: "bulk2" }])),
    { code: "plan_batch_requires_staging" });

  await assert.rejects(tx.write(async block => {
    await Promise.resolve();
    return [block.stage(Person.all().set({ gender: "wrong" }))];
  }), { name: "TypeError", message: "a transaction block returns an array of the plans it staged" });
  const cause = new Error("user boom");
  await assert.rejects(tx.write(async block => {
    block.stage(Person.all().set({ gender: "wrong" }));
    await new Promise(resolve => setImmediate(resolve));
    throw cause;
  }), error => error instanceof TypeError && error.cause === cause);

  const [after, before] = await tx.write(block => {
    const before = block.stage(Person.where(Person.gender.isPresent()).count());
    for (const person of people) {
      const ssn = person.ssn.value;
      const gender = Number(ssn.at(-1)) % 2 ? "male" : "female";
      block.stage(Person.get(ssn).set({ gender }));
    }
    return [block.stage(all), before];
  });
  assert.equal(before, 0n);
  assert.deepEqual(after.map(person => person.gender.value), ["male", "female"]);
  if (fail) throw new Error("private failure detail");
  if (caughtWrite) return caughtWrite(tx);
  if (cancellation) {
    // Keep the count in flight until the callback is cancelled.
    await tx.executeQuery("insert " + Array.from({ length: 100 }, (_, i) =>
      `$p${i} isa person, has ssn "cancel-${i}";`).join(" "));
    rawOutcome = tx.executeQuery("match $a isa person; $b isa person; $c isa person; reduce $n = count;")
      .then(() => "ok", error => error.code);
    setTimeout(() => cancellation.cancel(), 50);
    await rawOutcome;
    return;
  }
  const answer = await tx.executeQuery(
    'match $p isa person; fetch { "ssn": $p.ssn, "gender": $p.gender };',
  );
  assert.equal(answer.answers.length, 2);
}, async tx => {
  assert.equal(await tx.write(Person.all().set({ gender: null }).count()), 2n);
});

const genderValues = 'match $p isa person, has gender $g; fetch {"gender":$g};';
await assert.rejects(
  plan([ids[0]], [ids[1]]).execute(db, "node-error"), /migration catalog rejected \[migration_user_step_failed\].*private failure detail/,
);
assert.equal((await db.executeQuery(genderValues, "read")).answers.length, 0);
fail = false;
const setBoth = Person.all().set({ gender: "changed" }).one();
for (const [mode, write] of [
  ["catch-one", tx => tx.write(setBoth)],
  ["catch-block", tx => tx.write(block => [
    block.stage(Person.get("1231").set({ gender: "first" })), block.stage(setBoth),
  ])],
  ["catch-provider", tx => tx.write(Person.insert({ ssn: "1231" }))],
]) {
  const code = mode === "catch-provider" ? "provider_operation_failed" : "query_model_exactly_one";
  const label = `${mode}: a caught write reports ${code}`;
  let first;
  const sameCause = error => {
    assert.equal(error.code, code);
    assert.ok(!error.message.includes("1231"));
    const { category, message, path, details, failure, retrySafe } = error;
    const observed = { category, message, path, details, failure, retrySafe };
    first ??= observed;
    assert.deepEqual(observed, first, label);
    return true;
  };
  caughtWrite = async tx => {
    await assert.rejects(write(tx), sameCause);
    await assert.rejects(tx.read(Person.all()), sameCause);
    await assert.rejects(tx.write(Person.get("1232").set({ gender: "after" })), sameCause);
    await assert.rejects(tx.executeQuery("match $p isa person; reduce $n = count;"), sameCause);
  };
  await assert.rejects(plan([ids[0]], [ids[1]]).execute(db, mode), error => {
    assert.ok(first, label);
    return sameCause(error);
  });
  assert.equal((await db.executeQuery(genderValues, "read")).answers.length, 0, label);
  console.log(label);
}
caughtWrite = undefined;
cancellation = new MigrationCancellation();
await assert.rejects(
  plan([ids[0]], [ids[1]]).executeControlled(db, "node-cancel", { cancellation }),
  /migration_execution_cancelled/,
);
assert.equal(await rawOutcome, "provider_cancelled");
cancellation = undefined;
assert.equal((await db.executeQuery(genderValues, "read")).answers.length, 0);
console.log((await plan([ids[0]], [ids[1]]).execute(db, "node-data")).status);
for (const tx of escaped) {
  await assert.rejects(tx.read(Person.all()), { code: "transaction_state_invalid" });
  await assert.rejects(
    tx.executeQuery('match $p isa person; fetch {"ssn":$p.ssn};'),
    error => error.code === "raw_transaction_closed",
  );
}
console.log((await plan(ids, [ids[1]], true).execute(db, "node-reverse")).status);
assert.equal((await db.executeQuery(genderValues, "read")).answers.length, 0);
console.log((await plan([ids[0]], [ids[1]]).execute(db, "node-reapply")).status);
console.log("PASS Node callback plans + raw + error/cancellation rollback + reverse + escaped handles");
db.close();
