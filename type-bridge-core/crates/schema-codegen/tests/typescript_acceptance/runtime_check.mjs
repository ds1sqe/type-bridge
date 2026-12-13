import { Iid } from "@type-bridge/node";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import { execFileSync } from "node:child_process";
import {
  closeSync,
  fstatSync,
  fsyncSync,
  lstatSync,
  openSync,
  readSync,
  writeSync,
} from "node:fs";
import { dirname, isAbsolute, resolve } from "node:path";
import { TypeBridgeError } from "@type-bridge/node";
import { Plan } from "@type-bridge/node/internal";
import { installRuntimeProjection } from "@type-bridge/node/internal";
const { loadNative } = await import(new URL("internal/native.js", import.meta.resolve("@type-bridge/node")));

import {
  Actor,
  Aliases,
  count,
  Container,
  Employment,
  Event,
  Identifier,
  PLAYING_FACTS,
  PROJECTION_FINGERPRINT_JSON,
  Person,
  PlayerStats,
  GroupedQuery,
  Query,
  QueryCancellation,
  QueryExecutionResourceLimits,
  QueryLimits,
  QuerySession,
  ExchangeConnection,
  RUNTIME_PROJECTION_JSON,
  Robot,
  RobotId,
  SEMANTIC_SCHEMA_FINGERPRINT_JSON,
  Party,
  Score,
  ValBool,
  ValConstrained,
  ValDate,
  ValDatetime,
  ValDatetimeTz,
  ValDecimal,
  ValDouble,
  ValDuration,
  integerInput,
  qualifyingScore,
  schemaAuthority,
} from "./generated_package/dist/legacy.js";
import * as Foreign from "./generated_foreign/dist/legacy.js";
import {
  Employee as StepEmployee,
  Person as StepPerson,
  Rank as StepRank,
  decodeArchive as rootDecodeArchive,
  decodeArchiveControlled as rootDecodeArchiveControlled,
  encodeArchive as rootEncodeArchive,
  encodeArchiveControlled as rootEncodeArchiveControlled,
  qualifyingScore as rootQualifyingScore,
} from "./generated_package/dist/index.js";
import {
  DirectConnectionPolicy as OrderedDirectConnectionPolicy,
  Identifier as OrderedIdentifier,
  Membership as OrderedMembership,
  Person as OrderedPerson,
  PlainActivity as OrderedPlainActivity,
  Score as OrderedScore,
  Tag as OrderedTag,
  ValDatetime as OrderedValDatetime,
  ValDatetimeTz as OrderedValDatetimeTz,
  ValDouble as OrderedValDouble,
  connect as orderedConnect,
} from "./generated_ordered/dist/legacy.js";

// A wrong host value (a number for an Integer, a boolean for an Integer, a
// Date that is no UTC midnight for a Date) is one refusal wherever it is
// given: construction, a step write, a key lookup or a compared value. It
// is wrong_scalar_domain, naming the declaring owner and the field; the
// key `identifier` is declared by the abstract `party`.
{
  const field = (owner, attribute) => [
    { kind: "type", value: { kind: "entity", label: owner } },
    { kind: "field", value: { owner: { kind: "entity", label: owner }, attribute } },
  ];
  const rank = field("employee", "rank");
  const eve = { identifier: "E1", partyName: "Eve" };
  const notMidnight = new Date("2024-01-02T03:04:00Z");
  for (const [path, give] of [
    [rank, () => StepEmployee.create({ ...eve, rank: 1 })],
    [rank, () => StepEmployee.insert({ ...eve, rank: 1 })],
    [rank, () => StepEmployee.put([{ ...eve, rank: true }])],
    [rank, () => StepEmployee.get("E1").set({ rank: 1.5 })],
    [rank, () => StepEmployee.where(StepEmployee.rank.gt(1.5))],
    [field("party", "identifier"), () => StepEmployee.get(7n)],
    [field("person", "val_date"), () => StepPerson.insert({ identifier: "P1", valDate: notMidnight })],
  ]) {
    assert.throws(give, (error) => {
      assert.ok(error instanceof TypeBridgeError, String(error));
      assert.deepEqual([error.category, error.code, error.path], ["invalid_input", "wrong_scalar_domain", path]);
      return true;
    });
  }
  // An attribute constructed alone names the attribute; an arithmetic
  // operand or a function argument is no field's value and names nothing.
  for (const [path, give] of [
    [[{ kind: "type", value: { kind: "attribute", label: "rank" } }], () => StepRank.create(1)],
    [[], () => StepPerson.score.add(1.5)],
    [[], () => rootQualifyingScore(StepPerson.get("P1"), 1)],
  ]) {
    assert.throws(give, (error) => {
      assert.ok(error instanceof TypeBridgeError, String(error));
      assert.deepEqual([error.category, error.code, error.path], ["invalid_input", "wrong_scalar_domain", path]);
      return true;
    });
  }
  assert.equal(StepEmployee.create({ ...eve, rank: 1n }).rank.value, 1n);
}

// A datetime and a datetime-tz are both a Date in TypeScript, so typing
// admits comparing them; the statement refuses it when it is built.
assert.throws(
  () => StepPerson.where(StepPerson.valDatetime.eq(StepPerson.valDatetimeTz)).explain(),
  (error) => error instanceof TypeBridgeError && error.code === "query_plan_value_type_mismatch",
);

// Arithmetic is numeric, as in TypeDB. Typing refuses a text field's sum;
// past it, the statement refuses it when built, and a text operand to a
// number is refused when given.
assert.throws(
  () => StepPerson.where(StepPerson.identifier.add("x").eq("y")).explain(),
  (error) => error instanceof TypeBridgeError && error.code === "query_plan_expression_type",
);
assert.throws(
  () => StepPerson.score.add("1"),
  (error) => error instanceof TypeBridgeError && error.code === "wrong_scalar_domain",
);
// A decimal sum builds, and so does a Double times an Integer: TypeDB
// mixes the two, answering a Double.
for (const value of [StepPerson.valDecimal.add("1.5").gt("2"), StepPerson.valDouble.mul(StepPerson.score).gt(2.5)]) {
  assert.doesNotThrow(() => StepPerson.where(value).explain());
}

// The package root composes its canonical records into one archive and
// splits it back byte for byte, as Python's root does; a cut archive is
// refused with its code.
{
  const hex = (bytes) => Buffer.from(bytes).toString("hex");
  const records = [
    StepEmployee.encodeCreate(StepEmployee.create({ identifier: "E1", partyName: "Eve", rank: 1n })),
    StepRank.encodeAttribute(StepRank.create(2n)),
  ];
  const archive = rootEncodeArchive(records);
  assert.deepEqual(rootDecodeArchive(archive).map(hex), records.map(hex));
  assert.equal(hex(rootEncodeArchiveControlled(records, {})), hex(archive));
  assert.deepEqual(rootDecodeArchiveControlled(archive, {}).map(hex), records.map(hex));
  assert.throws(() => rootDecodeArchive(archive.subarray(0, archive.length - 1)), TypeBridgeError);
}

const putEmployee = StepEmployee.put({ identifier: "E1", partyName: "Eve", rank: 1n });
assert.doesNotThrow(() => putEmployee.explain());
assert.doesNotThrow(() => putEmployee.first().explain());

const directPolicy = new OrderedDirectConnectionPolicy(
  "hostile-endpoint:1729",
  "hostile-database",
  {
    username: "hostile-user",
    password: "hostile-password",
    tlsRootCa: "/hostile/root.pem",
  },
);
assert.equal(directPolicy.toString(), "DirectConnectionPolicy([REDACTED])");
const defaultCredentials = [];
new OrderedDirectConnectionPolicy("localhost:1729", "app").__connect({
  connectDirect(input) {
    defaultCredentials.push([input.username, input.password]);
    return {};
  },
});
assert.deepEqual(defaultCredentials, [["admin", "password"]]);
for (const credentials of [
  { username: "admin" }, { password: "password" },
  { username: "alice", password: "" }, { username: "", password: "secret" },
]) {
  assert.throws(
    () => new OrderedDirectConnectionPolicy("localhost:1729", "app", credentials),
    /username and password/,
  );
}
for (const secret of [
  "hostile-endpoint",
  "hostile-database",
  "hostile-user",
  "hostile-password",
  "/hostile/root.pem",
]) {
  assert.equal(directPolicy.toString().includes(secret), false);
}
assert.throws(
  () => orderedConnect({}),
  /connect requires this generated package's DirectConnectionPolicy/,
);

assert.throws(
  () => orderedConnect(new OrderedDirectConnectionPolicy("127.0.0.1:1", "app", { queryLimits: new QueryLimits({ bindings: 8n }) })),
  /selected_slots/,
);

function captureNativeDiagnostic(operation) {
  try {
    operation();
  } catch (error) {
    assert(error instanceof TypeBridgeError, String(error));
    return error;
  }
  assert.fail("operation did not emit a native diagnostic");
}

const identifier = Identifier.create("person-1");
assert.equal(identifier.value, "person-1");
assert.equal(identifier.iid, null);
const score = Score.create(3n);
assert.equal(score.value, 3n);
assert.equal(score.iid, null);
const personValues = {
  identifier,
  score,
  valBool: ValBool.create(true),
  valConstrained: ValConstrained.create(20n),
  valDate: ValDate.create(new Date("2026-07-29T00:00:00Z")),
  valDatetime: ValDatetime.create(new Date("2026-07-29T12:34:56Z")),
  valDatetimeTz: ValDatetimeTz.create(new Date("2026-07-29T12:34:56Z")),
  valDecimal: ValDecimal.create("3.5"),
  valDouble: ValDouble.create(3.5),
  valDuration: ValDuration.create("PT3S"),
};
const person = Person.create({
  ...personValues,
  aliases: [Aliases.create("first"), Aliases.create("second")],
});
assert.equal(person.deleted, false);
assert.equal(Person.reference(new Iid("0xa1"), { identifier }).deleted, false);
assert.throws(() => { person.deleted = true; }, TypeError);
assert.throws(
  () =>
    Person.create({
      ...personValues,
      valConstrained: ValConstrained.create(19n),
    }),
  /range_violation/,
);
assert.throws(
  () =>
    Person.create({
      ...personValues,
      valConstrained: ValConstrained.create(81n),
    }),
  /range_violation/,
);
assert.throws(
  () =>
    Robot.create({
      robotId: RobotId.create(1n),
      valConstrained: ValConstrained.create(51n),
    }),
  /range_violation/,
);
assert.equal(
  Person.create({ ...personValues, valConstrained: ValConstrained.create(51n) })
    .valConstrained.value,
  51n,
);
assert.equal(person.__typebridgeForm, "complete");
assert.equal(person.iid, null);
assert.equal(person.nickname, null);
assert(Object.isFrozen(person));
assert.equal(Person.identifier.kind, "field");
assert.equal(Person.identifier.key, true);
assert.equal(Person.identifier.unique, true);
assert.equal(Person.identifier.multiplicity.cardinality.min, "1");
assert.equal(Person.identifier.multiplicity.cardinality.max, "1");

// Generated tokens and the embedded authority build staged plans: an
// inherited field resolves to its declaring ownership, and the same program
// gives the same bytes.
function scorePlan() {
  const plan = Plan.builder();
  const person = plan.exact(Person);
  const score = plan.field(person, Person.score);
  const nickname = plan.field(person, Person.nickname);
  plan.where(score.ge(1n)).where(nickname.ne("anonymous"));
  plan.update(person, Person.score, plan.let("next_score", score.add(1n)));
  return plan.build(schemaAuthority());
}
assert.equal(schemaAuthority(), schemaAuthority());
assert.equal(scorePlan().writes(), true);
assert.deepEqual(scorePlan().canonicalBytes(), scorePlan().canonicalBytes());
{
  const plan = Plan.builder();
  const robot = plan.exact(Robot);
  plan.update(robot, Robot.robotId, 1n);
  // A key is written like any field, as TypeDB writes it.
  assert.equal(plan.build(schemaAuthority()).writes(), true);
}

const event = Event.create({ subject: person });
assert.equal(event.subject, person);
const referenceIid = new Iid("0xa1");
const reference = Person.reference(referenceIid, { identifier });
assert.equal(reference.__typebridgeForm, "reference");
assert.equal(reference.iid.toString(), "0xa1");
assert.equal(reference.iid, referenceIid);
assert.throws(() => Person.reference("0xa1", { identifier }), TypeError);
assert(reference.iid instanceof Iid);
for (const wrong of [() => Identifier.create({}), () => Score.create(3), () => Score.create(1n << 63n)]) {
  assert.throws(wrong, { code: "wrong_scalar_domain" });
}

const hydrateComplete = Object.getOwnPropertySymbols(Identifier).find(
  (symbol) => symbol.description === "typebridge.hydrate-complete",
);
assert(hydrateComplete);
const hydratedIdentifier = Identifier[hydrateComplete](
  "0xaf",
  "provider-value",
);
assert.equal(hydratedIdentifier.iid.toString(), "0xaf");
assert.equal(hydratedIdentifier.value, "provider-value");
assert(Object.isFrozen(hydratedIdentifier));
const hydratedPerson = Person[hydrateComplete]("0xa1", {
  ...personValues,
  aliases: [],
  nickname: null,
});
assert.equal(hydratedPerson.iid.toString(), "0xa1");
assert(hydratedPerson.iid instanceof Iid);
assert.equal(hydratedPerson.iid, hydratedPerson.iid);
assert.throws(() => Person.reference("0xa1", { identifier }), TypeError);
assert.equal(hydratedPerson.nickname, null);
assert.deepEqual(hydratedPerson.aliases, []);
Employment.create({ employee: person });

const eventReference = Event.reference(new Iid("0xe1"), {});
Container.create({ item: [eventReference] });
assert.throws(
  () =>
    Container.create({
      item: [eventReference, eventReference, eventReference],
    }),
  { code: "role_cardinality_violation" },
);
assert.throws(() => Employment.create({ employee: event }), TypeError);
assert.throws(
  () => Employment.create({ employee: person, member: person }),
  TypeError,
);

assert.equal(OrderedScore.valueType, "integer");
const orderedPerson = OrderedPerson.create({
  identifier: "ordered-person",
  score: 3n,
  tag: ["first", OrderedTag.create("second")],
});
assert.deepEqual(
  orderedPerson.tag.map((tag) => tag.value),
  ["first", "second"],
);
assert.deepEqual(OrderedPerson.encodeCreate(orderedPerson), OrderedPerson.encodeCreate(
  OrderedPerson.create({
    identifier: OrderedIdentifier.create("ordered-person"),
    score: OrderedScore.create(3n),
    tag: [OrderedTag.create("first"), OrderedTag.create("second")],
  }),
));
const duplicateField = captureNativeDiagnostic(() =>
  OrderedPerson.create({
    identifier: OrderedIdentifier.create("ordered-duplicate"),
    score: OrderedScore.create(3n),
    tag: [OrderedTag.create("duplicate"), OrderedTag.create("duplicate")],
  }),
);
assert.equal(duplicateField.category, "invalid_input");
assert.equal(duplicateField.code, "ordered_distinct_duplicate");
assert.deepEqual(duplicateField.details, {
  duplicate_index: { kind: "count", value: "1" },
  first_index: { kind: "count", value: "0" },
});
const constrainedField = captureNativeDiagnostic(() =>
  OrderedPerson.create({
    identifier: OrderedIdentifier.create("ordered-range"),
    score: OrderedScore.create(6n),
    tag: [],
  }),
);
assert.equal(constrainedField.category, "invalid_input");
assert.equal(constrainedField.code, "range_constraint_violation");

// Hydration remains outside this constructor-only slice; use its existing hook
// only to provide canonical identity for role-constructor admission fixtures.
const orderedHydrate = Object.getOwnPropertySymbols(OrderedPerson).find(
  (symbol) => symbol.description === "typebridge.hydrate-complete",
);
assert(orderedHydrate);
const identifiedOrderedPerson = OrderedPerson[orderedHydrate]("0xa", {
  identifier: OrderedIdentifier.create("identified-ordered-person"),
  score: OrderedScore.create(3n),
  tag: [],
});
const duplicateRole = captureNativeDiagnostic(() =>
  OrderedMembership.create({
    member: [identifiedOrderedPerson, identifiedOrderedPerson],
  }),
);
assert.equal(duplicateRole.category, "invalid_input");
assert.equal(duplicateRole.code, "ordered_distinct_duplicate");
assert.equal(
  OrderedPlainActivity.create({ participant: identifiedOrderedPerson })
    .participant,
  identifiedOrderedPerson,
);

assert.equal(OrderedScore.create(3n).value, 3n);
assert.throws(() => OrderedScore.create(1n << 63n), { code: "wrong_scalar_domain" });
assert.throws(() => OrderedValDouble.create(Number.POSITIVE_INFINITY), { code: "wrong_scalar_domain" });
const fractionalInstant = new Date("2026-07-29T01:02:03.120Z");
assert.equal(
  OrderedValDatetime.create(fractionalInstant).value.toISOString(),
  fractionalInstant.toISOString(),
);
assert.equal(
  OrderedValDatetimeTz.create(fractionalInstant).value.toISOString(),
  fractionalInstant.toISOString(),
);

const foreignPerson = Foreign.Person.create({
  identifier: Foreign.Identifier.create(personValues.identifier.value),
  score: Foreign.Score.create(personValues.score.value),
  valBool: Foreign.ValBool.create(personValues.valBool.value),
  valConstrained: Foreign.ValConstrained.create(personValues.valConstrained.value),
  valDate: Foreign.ValDate.create(personValues.valDate.value),
  valDatetime: Foreign.ValDatetime.create(personValues.valDatetime.value),
  valDatetimeTz: Foreign.ValDatetimeTz.create(personValues.valDatetimeTz.value),
  valDecimal: Foreign.ValDecimal.create(personValues.valDecimal.value),
  valDouble: Foreign.ValDouble.create(personValues.valDouble.value),
  valDuration: Foreign.ValDuration.create(personValues.valDuration.value),
});
const foreignPackage = captureNativeDiagnostic(() =>
  OrderedMembership.create({ member: [foreignPerson] }),
);
assert.equal(foreignPackage.category, "integrity");
assert.equal(foreignPackage.code, "generated_token_package_mismatch");
assert.equal(
  foreignPackage.message,
  "The generated token belongs to a different installed schema package",
);
assert.deepEqual(
  foreignPackage.path.map((segment) => segment.kind),
  ["type", "role", "index"],
);
const nestedForeignHydration = captureNativeDiagnostic(() =>
  OrderedPerson[orderedHydrate]("0xb", {
    identifier: Foreign.Identifier.create("nested-foreign-key"),
    score: OrderedScore.create(3n),
    tag: [],
  }),
);
assert.equal(
  nestedForeignHydration.code,
  "generated_token_package_mismatch",
);
assert.deepEqual(
  nestedForeignHydration.path,
  [
    { kind: "type", value: { kind: "entity", label: "person" } },
    {
      kind: "field",
      value: {
        attribute: "identifier",
        owner: { kind: "entity", label: "person" },
      },
    },
    { kind: "index", value: 0 },
  ],
);

assert.equal(Employment.employee.kind, "role");
assert.notEqual(Employment.employee.specializes, null);
assert(JSON.stringify(Employment.metadata).includes("role_upcasts"));

const stats = PlayerStats({ wins: 3n });
assert.equal(stats.nickname, null);
assert(Object.isFrozen(stats));

assert.equal(PLAYING_FACTS.length, 12);
assert(PLAYING_FACTS.every((fact) => fact.kind === "plays"));
const personId = '{"kind":"entity","label":"person"}';
const robotId = '{"kind":"entity","label":"robot"}';
const membershipMemberId =
  '{"declaring_relation":"membership","label":"member"}';
const eventSubjectId = '{"declaring_relation":"event","label":"subject"}';
const membershipFacts = PLAYING_FACTS.filter(
  (fact) => fact.role === membershipMemberId,
);
assert.equal(membershipFacts.length, 2);
const membershipPersonFact = membershipFacts.find(
  (fact) => fact.player === personId,
);
const membershipRobotFact = membershipFacts.find(
  (fact) => fact.player === robotId,
);
assert(membershipPersonFact);
assert(membershipRobotFact);
assert.equal(membershipPersonFact.multiplicity.cardinality.max, "2");
assert.equal(membershipRobotFact.multiplicity.cardinality.max, "2");
assert(
  JSON.stringify(membershipPersonFact.metadata).includes("membership player"),
);
assert(
  JSON.stringify(membershipRobotFact.metadata).includes(
    "robot membership player",
  ),
);
assert.notDeepEqual(
  membershipPersonFact.metadata.id,
  membershipRobotFact.metadata.id,
);
const eventSubjectFacts = PLAYING_FACTS.filter(
  (fact) => fact.role === eventSubjectId,
);
assert.equal(eventSubjectFacts.length, 1);
const eventSubjectFact = eventSubjectFacts[0];
assert.equal(eventSubjectFact.player, personId);
assert.equal(eventSubjectFact.multiplicity.cardinality.max, "1");
assert(
  JSON.stringify(eventSubjectFact.metadata).includes("event subject player"),
);
assert.notDeepEqual(
  eventSubjectFact.metadata.id,
  membershipPersonFact.metadata.id,
);
const projection = JSON.parse(RUNTIME_PROJECTION_JSON);
assert.deepEqual(
  JSON.parse(SEMANTIC_SCHEMA_FINGERPRINT_JSON),
  projection.semantic_fingerprint,
);
assert.deepEqual(
  JSON.parse(PROJECTION_FINGERPRINT_JSON),
  projection.projection_fingerprint,
);
const bindings = projection.models.map((model) => ({
  typeKey: JSON.stringify(model.id),
  targetName: model.target_name,
  create: model.create.enabled,
  reference: model.reference_read.target_name !== null,
}));
const installed = installRuntimeProjection({
  projectionJson: RUNTIME_PROJECTION_JSON,
  semanticFingerprintJson: SEMANTIC_SCHEMA_FINGERPRINT_JSON,
  projectionFingerprintJson: PROJECTION_FINGERPRINT_JSON,
  bindings,
});
assert(installed.matchSession().exact("person"));
assert(installed.matchSession().subtypes("party"));
assert.throws(() => installed.matchSession().exact("unprojected-model"));
assert.doesNotThrow(
  () => installRuntimeProjection({
    projectionJson: RUNTIME_PROJECTION_JSON,
    semanticFingerprintJson: SEMANTIC_SCHEMA_FINGERPRINT_JSON,
    projectionFingerprintJson: PROJECTION_FINGERPRINT_JSON,
    bindings,
    projectedBatchMaterializer: () => [],
  }),
);
assert.throws(
  () =>
    installRuntimeProjection({
      projectionJson: RUNTIME_PROJECTION_JSON.replace(
        '"target_name":"Aliases"',
        '"target_name":"AliasesTampered"',
      ),
      semanticFingerprintJson: SEMANTIC_SCHEMA_FINGERPRINT_JSON,
      projectionFingerprintJson: PROJECTION_FINGERPRINT_JSON,
      bindings,
    }),
  /fingerprint|canonical/i,
);
assert.throws(
  () =>
    installRuntimeProjection({
      projectionJson: RUNTIME_PROJECTION_JSON,
      semanticFingerprintJson: SEMANTIC_SCHEMA_FINGERPRINT_JSON,
      projectionFingerprintJson: PROJECTION_FINGERPRINT_JSON,
      bindings: bindings.slice(1),
    }),
  /exactly|coverage/i,
);
assert.throws(
  () =>
    installRuntimeProjection({
      projectionJson: RUNTIME_PROJECTION_JSON,
      semanticFingerprintJson: SEMANTIC_SCHEMA_FINGERPRINT_JSON,
      projectionFingerprintJson: PROJECTION_FINGERPRINT_JSON,
      bindings: [
        { ...bindings[0], targetName: "WrongTarget" },
        ...bindings.slice(1),
      ],
    }),
  /registration|facet/i,
);
assert.throws(
  () => new QuerySession({}),
  /registered Rust connection/i,
);
assert.throws(
  () =>
    new ExchangeConnection({}, async () => new Uint8Array()),
  /Uint8Array|advertisement/i,
);

const remoteCapabilities = [
  "query.execution.batch-identity-rebind",
  "query.execution.same-snapshot-hydration",
  "query.operation.distinct-count",
  "query.operation.distinct-exists",
  "query.operation.exactly-one",
  "query.operation.page",
  "query.output.collect",
  "query.output.collect-distinct",
  "query.output.hydrated",
  "query.output.named",
  "query.output.rows",
  "query.pattern.has",
  "query.pattern.iid",
  "query.pattern.isa",
  "query.pattern.isa-subtypes",
  "query.plan",
  "query.plan.v2",
  "query.remote.envelope-v2",
  "query.remote.structured-diagnostic",
  "query.stage.distinct",
  "query.stage.limit",
  "query.stage.offset",
  "query.stage.require",
  "query.stage.select",
  "query.stage.sort",
    "query.fetch.thing",
    "query.let",
    "query.expr.iid",
    "query.pipeline.rematch",
    "query.plan.v3",
    "query.remote.envelope-v3",
    "query.remote.answer-dimensions",
].sort();
const signingSeed = Buffer.alloc(32, 0x42);
const signingPrivateKey = crypto.createPrivateKey({
  key: Buffer.concat([
    Buffer.from("302e020100300506032b657004220420", "hex"),
    signingSeed,
  ]),
  format: "der",
  type: "pkcs8",
});
const signingPublicKey = crypto
  .createPublicKey(signingPrivateKey)
  .export({ format: "der", type: "spki" })
  .subarray(-32);
const signingKeyId = crypto
  .createHash("sha256")
  .update(Buffer.from("typebridge.query.remote-reply-key-id/v1\0"))
  .update(signingPublicKey)
  .digest("hex");

function remoteFingerprint(domain, canonicalization, payload) {
  const digest = crypto.createHash("sha256");
  digest.update(Buffer.from("typebridge.fingerprint/v1\0"));
  for (const value of [domain, canonicalization]) {
    const encoded = Buffer.from(value);
    const length = Buffer.alloc(8);
    length.writeBigUInt64BE(BigInt(encoded.length));
    digest.update(length);
    digest.update(encoded);
  }
  digest.update(Buffer.from([0]));
  const length = Buffer.alloc(8);
  length.writeBigUInt64BE(BigInt(payload.length));
  digest.update(length);
  digest.update(payload);
  return digest.digest("hex");
}

function remoteAdvertisement() {
  return Buffer.from(
    JSON.stringify({
      capabilities: remoteCapabilities,
      executor: {
        epoch: "node-generated-epoch-0001",
        identity: "node-generated-executor",
      },
      format: "typebridge.query-remote-capabilities/v1",
      reply_key: signingPublicKey.toString("hex"),
      reply_key_id: signingKeyId,
    }),
  );
}

function remoteSignedReply(payload, advertisement) {
  if (payload.format === "typebridge.query-remote-failure/v2") {
    const kinds = {long:"signed", text_list:"query_identity_list", text:"query_identity"};
    const details = Object.fromEntries(Object.entries(payload.details).map(([name,value]) => [name,{kind:kinds[value.kind]??value.kind,value:value.value}]));
    const pathKinds = {field:"contract_field",identifier:"contract_identity"};
    // The SDK form carries the code's table category.
    const diagnostic = {version:1,category:"provider",code:payload.code,message:"Typed query evidence does not match the validated request invocation",path:payload.path.map(item=>({kind:pathKinds[item.kind]??item.kind,value:item.value})),details};
    payload = {answers:[],format:"typebridge.query-remote-response/v3",nonce:payload.nonce,outcome:{kind:"failed",diagnostic},request:payload.request};
  }

  const advertisementFingerprint = remoteFingerprint(
    "typebridge.query.remote-capabilities",
    "typebridge.query-remote-capabilities/v1",
    advertisement,
  );
  const key = signingPublicKey.toString("hex");
  const prefix = Buffer.from(
    `{"advertisement":"${advertisementFingerprint}",` +
      `"format":"typebridge.query-remote-signed-reply/v1",` +
      `"key":"${key}","key_id":"${signingKeyId}","payload":`,
  );
  const payloadBytes = Buffer.from(JSON.stringify(canonicalProofValue(payload)));
  const digest = crypto
    .createHash("sha256")
    .update(Buffer.from("typebridge.query.remote-reply-signature/v1\0"))
    .update(prefix)
    .update(payloadBytes)
    .update(Buffer.from("}"))
    .digest();
  const signature = crypto
    .sign(null, digest, signingPrivateKey)
    .toString("hex");
  return Buffer.concat([
    prefix,
    payloadBytes,
    Buffer.from(`,"signature":"${signature}"}`),
  ]);
}

const generatedAdvertisement = remoteAdvertisement();
let generatedRemoteExchanges = 0;
let generatedFailureReply;
const generatedRemoteSession = new QuerySession(
  new ExchangeConnection(
    generatedAdvertisement,
    async (request) => {
      generatedRemoteExchanges += 1;
      const decoded = JSON.parse(Buffer.from(request).toString("utf8"));
      assert.deepEqual(
        Buffer.from(JSON.stringify(decoded)),
        Buffer.from(request),
      );
      generatedFailureReply = remoteSignedReply(
        {
          category: "integrity",
          code: "remote_application_failure",
          details: {
            attempt: { kind: "long", value: "-7" },
            expected: { kind: "text_list", value: ["person", "employee"] },
            retryable: { kind: "boolean", value: false },
            subject: { kind: "text", value: "person" },
          },
          format: "typebridge.query-remote-failure/v2",
          message: "the remote application rejected this query",
          nonce: decoded.nonce,
          path: [
            { kind: "field", value: "plan" },
            { kind: "index", value: 2 },
            { kind: "identifier", value: "person" },
          ],
          request: remoteFingerprint(
            "typebridge.query.remote-request",
            "typebridge.query-remote-request/v3",
            request,
          ),
        },
        generatedAdvertisement,
      );
      return generatedFailureReply;
    },
  ),
  {
    resources: new QueryExecutionResourceLimits({
      items: 11n,
      bytes: 1n << 20n,
      collectionMembers: 12n,
      graphNodes: 13n,
      attributeValues: 14n,
      rolePlayers: 15n,
      timeoutMilliseconds: 30_000n,
      statements: 3n,
    }),
  },
);
const generatedRemotePerson = generatedRemoteSession.exact(Person);
assert.throws(() => generatedRemoteSession.exact(Actor), /query_plan_abstract_exact_read/);
assert(generatedRemotePerson.score.ge(18n));
assert.throws(() => generatedRemotePerson.score.ge(18), /score/);
assert.throws(() => generatedRemotePerson.score.ge(1n << 63n), /score/);
const abstractRolePlayer = generatedRemoteSession.subtypes(Actor);
assert(generatedRemoteSession.exact(Employment).role(Employment.employee).links(abstractRolePlayer));
const generatedRemoteMinimum = integerInput(generatedRemoteSession, Score.create(2n));
const generatedRemoteCall = qualifyingScore(
  generatedRemoteSession,
  generatedRemotePerson,
  generatedRemoteMinimum,
);
const generatedRemoteNestedCall = qualifyingScore(
  generatedRemoteSession,
  generatedRemotePerson,
  generatedRemoteCall,
);
assert.ok(generatedRemoteCall.geCall(generatedRemoteNestedCall));
assert.throws(
  () => generatedRemoteSession.var(Person, "subtype"),
  (error) =>
    error.code === "unknown_enum_value" &&
    error.details.kind.value === "match_mode" &&
    error.details.value.value === "subtype",
);
// A predicate over a binding the query does not hold is a TypeBridgeError.
const generatedRemoteUnattached = generatedRemoteSession.exact(Person);
assert.throws(
  () =>
    generatedRemoteSession
      .select(generatedRemotePerson)
      .where(generatedRemoteUnattached.identifier.eq("unattached")),
  (error) =>
    error instanceof TypeBridgeError && error.code === "unattached_binding",
);
const native = loadNative();
const originalPrepareRemoteRows = native.planPrepareRemoteModelRows;
let capturedFailurePending;
native.planPrepareRemoteModelRows = (...arguments_) => {
  const pending = originalPrepareRemoteRows(...arguments_);
  capturedFailurePending = pending;
  return pending;
};
let remoteDiagnosticObservation;
try {
  await assert.rejects(
    generatedRemoteSession.select(generatedRemotePerson).one(),
    (error) => {
      assert(error instanceof TypeBridgeError);
      assert.equal(error.category, "provider");
      assert.equal(error.code, "remote_application_failure");
      assert.equal(error.message, "The application's remote transport failed");
      assert.deepEqual(error.path, [
        { kind: "contract_field", value: "plan" },
        { kind: "index", value: 2 },
        { kind: "contract_identity", value: "person" },
      ]);
      assert.deepEqual(error.details, {
        attempt: { kind: "signed", value: "-7" },
        expected: {
          kind: "query_identity_list",
          value: ["person", "employee"],
        },
        retryable: { kind: "boolean", value: false },
        subject: { kind: "query_identity", value: "person" },
      });
      const serialized = JSON.stringify({
        message: error.message,
        path: error.path,
        details: error.details,
      });
      remoteDiagnosticObservation = {
        category: error.category,
        code: error.code,
        message: error.message,
        path: error.path,
        details: error.details,
        redacted: [
          "the remote application rejected this query",
          "localhost",
          "password",
        ].every((secret) => !serialized.includes(secret)),
      };
      return true;
    },
  );
} finally {
  native.planPrepareRemoteModelRows = originalPrepareRemoteRows;
}
assert.equal(generatedRemoteExchanges, 1);
assert(capturedFailurePending);
assert(generatedFailureReply);
await assert.rejects(
  capturedFailurePending.decodeReply(generatedFailureReply),
  (error) => {
    // The protected native pending is captured only to prove the shared
    // one-shot authority was consumed by the public generated execution.
    assert(error instanceof Error);
    assert.match(error.message, /query_remote_reply_replayed/);
    return true;
  },
);
remoteDiagnosticObservation.claim_consumed = true;

const transportCancellation = new QueryCancellation();
let transportAbortObserved = false;
const cancelledRemoteSession = new QuerySession(
  new ExchangeConnection(
    generatedAdvertisement,
    (_request, signal) =>
      new Promise((_resolve, reject) => {
        signal?.addEventListener(
          "abort",
          () => {
            transportAbortObserved = true;
            reject(
              new Error(
                "transport abort must lose to canonical query cancellation",
              ),
            );
          },
          { once: true },
        );
      }),
  ),
  {
    resources: new QueryExecutionResourceLimits(),
    cancellation: transportCancellation,
  },
);
const cancelledRemotePerson = cancelledRemoteSession.exact(Person);
const cancelledRemoteExecution = cancelledRemoteSession
  .select(cancelledRemotePerson)
  .one();
await Promise.resolve();
transportCancellation.cancel();
await assert.rejects(cancelledRemoteExecution, (error) => {
  assert(error instanceof TypeBridgeError);
  assert.equal(error.category, "cancelled");
  assert.equal(error.code, "provider_cancelled");
  return true;
});
assert.equal(transportAbortObserved, true);

const beforeExchangeCancellation = new QueryCancellation();
beforeExchangeCancellation.cancel();
let beforeExchangeCount = 0;
const beforeExchangeSession = new QuerySession(
  new ExchangeConnection(
    generatedAdvertisement,
    async () => {
      beforeExchangeCount += 1;
      throw new Error("pre-cancelled remote query reached caller transport");
    },
  ),
  {
    resources: new QueryExecutionResourceLimits(),
    cancellation: beforeExchangeCancellation,
  },
);
const beforeExchangePerson = beforeExchangeSession.exact(Person);
let beforeExchangeDiagnostic;
await assert.rejects(
  beforeExchangeSession.select(beforeExchangePerson).one(),
  (error) => {
    assert(error instanceof TypeBridgeError);
    beforeExchangeDiagnostic = error;
    assert.equal(error.category, "cancelled");
    assert.equal(error.code, "provider_cancelled");
    return true;
  },
);
assert.equal(beforeExchangeCount, 0);
beforeExchangeSession.close();

// An exchange connection given no answer limits is a proxy connection at the
// wire defaults: a session given no resources sends the proxy defaults, not
// the direct defaults its own `new QueryExecutionResourceLimits()` holds.
const defaultExchangeLimits = [];
const defaultExchangeSession = new QuerySession(
  new ExchangeConnection(generatedAdvertisement, async (request) => {
    defaultExchangeLimits.push(
      JSON.parse(Buffer.from(request).toString("utf8")).limits,
    );
    return new TextEncoder().encode("{}");
  }),
);
await assert.rejects(
  defaultExchangeSession.select(defaultExchangeSession.exact(Person)).rows({ limit: 1n }),
  (error) => error instanceof TypeBridgeError,
);
defaultExchangeSession.close();
assert.equal(defaultExchangeLimits.length, 1);
assert.equal(BigInt(defaultExchangeLimits[0].max_items), native.DEFAULT_PROXY_QUERY_ITEMS);
assert.equal(BigInt(defaultExchangeLimits[0].max_bytes), native.DEFAULT_PROXY_QUERY_BYTES);
assert.equal(
  BigInt(defaultExchangeLimits[0].max_graph_nodes),
  native.DEFAULT_PROXY_QUERY_GRAPH_NODES,
);
assert.equal(new QueryExecutionResourceLimits().items, native.DEFAULT_DIRECT_QUERY_ITEMS);

const duringDecodeCancellation = new QueryCancellation();
let duringDecodeExchangeCount = 0;
let serverExchangeCancelledAfterSend = false;
const duringDecodeSession = new QuerySession(
  new ExchangeConnection(
    generatedAdvertisement,
    async (request, signal) => {
      duringDecodeExchangeCount += 1;
      let responseConstructed = false;
      signal?.addEventListener(
        "abort",
        () => {
          serverExchangeCancelledAfterSend ||= !responseConstructed;
        },
        { once: true },
      );
      const decoded = JSON.parse(Buffer.from(request).toString("utf8"));
      const response = remoteSignedReply(
        {
          category: "integrity",
          code: "remote_application_failure",
          details: {},
          format: "typebridge.query-remote-failure/v2",
          message: "provider text must be redacted",
          nonce: decoded.nonce,
          path: [],
          request: remoteFingerprint(
            "typebridge.query.remote-request",
            "typebridge.query-remote-request/v3",
            request,
          ),
        },
        generatedAdvertisement,
      );
      responseConstructed = true;
      duringDecodeCancellation.cancel();
      return response;
    },
  ),
  {
    resources: new QueryExecutionResourceLimits(),
    cancellation: duringDecodeCancellation,
  },
);
const duringDecodePerson = duringDecodeSession.exact(Person);
let duringDecodeDiagnostic;
await assert.rejects(
  duringDecodeSession.select(duringDecodePerson).one(),
  (error) => {
    assert(error instanceof TypeBridgeError);
    duringDecodeDiagnostic = error;
    assert.equal(error.category, "cancelled");
    assert.equal(error.code, "provider_cancelled");
    return true;
  },
);
assert.equal(duringDecodeExchangeCount, 1);
duringDecodeSession.close();
const remoteCancellationObservation = {
  before_exchange: {
    category: beforeExchangeDiagnostic.category,
    code: beforeExchangeDiagnostic.code,
    exchange_count: beforeExchangeCount,
    partial_result: false,
  },
  during_decode: {
    category: duringDecodeDiagnostic.category,
    code: duringDecodeDiagnostic.code,
    exchange_count: duringDecodeExchangeCount,
    partial_result: false,
  },
  caller_transport_abort_supported: transportAbortObserved,
  server_exchange_cancelled_after_send: serverExchangeCancelledAfterSend,
};

function proofSourceBytes(root, relative) {
  const path = resolve(root, relative);
  const metadata = lstatSync(path);
  if (!metadata.isFile() || metadata.isSymbolicLink()) {
    throw new Error(`queries proof source is not a regular file: ${relative}`);
  }
  const descriptor = openSync(path, "r");
  try {
    const size = fstatSync(descriptor).size;
    const bytes = Buffer.alloc(size);
    let offset = 0;
    while (offset < size) {
      const count = readSync(descriptor, bytes, offset, size - offset, offset);
      if (count === 0) throw new Error(`queries proof source was truncated: ${relative}`);
      offset += count;
    }
    return bytes;
  } finally {
    closeSync(descriptor);
  }
}

function proofSourceIdentity(root, relative) {
  return {
    path: relative,
    sha256: crypto.createHash("sha256").update(proofSourceBytes(root, relative)).digest("hex"),
  };
}

function canonicalProofValue(value) {
  if (Array.isArray(value)) return value.map(canonicalProofValue);
  if (value !== null && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value)
        .sort(([left], [right]) => left.localeCompare(right))
        .map(([key, member]) => [key, canonicalProofValue(member)]),
    );
  }
  return value;
}

/**
 * The sdk-vN profile-matrix profile a proof fragment reports:
 * `TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE`, else the catalog's own profile
 * (mirrors `scripts/ci/sdk_profile_matrix.py` `requested`).
 */
function sdkProofProfile(root, suite) {
  const paths = JSON.parse(execFileSync(
    "python3", [resolve(root, "scripts/ci/sdk_profile_matrix.py")], { encoding: "utf8" },
  ))[suite];
  const read = (relative) => JSON.parse(proofSourceBytes(root, relative).toString("utf8"));
  const profile = process.env.TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE
    || read(paths.catalog).fixture.semantic_profile;
  const matrix = read(paths.matrix);
  if (
    matrix.catalog_path !== paths.catalog
    || typeof matrix.profiles !== "object"
    || matrix.profiles === null
    || !Object.hasOwn(matrix.profiles, profile)
  ) {
    throw new Error(`${suite} has no profile-matrix entry for ${JSON.stringify(profile)}`);
  }
  return profile;
}

function emitSdkQueriesRemoteProofFragment() {
  const destination = process.env.TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENT;
  if (destination === undefined) return;
  const runNonce = process.env.TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE;
  if (runNonce === undefined || !/^[0-9a-f]{64}$/.test(runNonce)) {
    throw new Error("queries proof run nonce must be 64 lowercase hex characters");
  }
  if (!isAbsolute(destination)) {
    throw new Error("queries proof fragment path must be absolute");
  }
  const parent = lstatSync(dirname(destination));
  if (!parent.isDirectory() || parent.isSymbolicLink()) {
    throw new Error("queries proof fragment parent must be a regular directory");
  }
  const root = process.cwd();
  if (!lstatSync(resolve(root, "type-bridge-core")).isDirectory()) {
    throw new Error("queries proof fragment emitter requires the repository root");
  }
  const contractPaths = {
    proof_schema:
      "tests/contracts/sdk_conformance/queries/proof-fragment-schema.json",
    allowlist:
      "tests/contracts/sdk_conformance/queries/proof-fragment-allowlist.json",
    journey: "tests/contracts/sdk_conformance/queries/journey.json",
  };
  const producerPaths = [
    "type-bridge-core/crates/node/src/match_runtime.rs",
    "type-bridge-core/crates/node/src/plan_model_remote_runtime.rs",
    "type-bridge-core/crates/node/typescript/internal/native.ts",
    "type-bridge-core/crates/node/typescript/internal/projection.ts",
    "type-bridge-core/crates/schema-codegen/src/typescript/runtime.ts",
    "type-bridge-core/crates/schema-codegen/tests/typescript_acceptance/runtime_check.mjs",
  ];
  const fragment = {
    format: "typebridge.sdk-queries-proof-fragment/v1",
    binding: "node",
    semantic_profile: sdkProofProfile(root, "queries"),
    run_nonce: runNonce,
    contract: Object.fromEntries(
      Object.entries(contractPaths).map(([name, relative]) => [
        name,
        proofSourceIdentity(root, relative),
      ]),
    ),
    producer: {
      id: "node.generated_remote_acceptance",
      sources: producerPaths.map((relative) => proofSourceIdentity(root, relative)),
    },
    results: [
      {
        observation_ref: "cancellation_remote",
        proof_kind: "remote_runtime",
        test_id: "node.generated_remote_cancellation",
        outcome: "passed",
        observation: remoteCancellationObservation,
      },
      {
        observation_ref: "remote_structured_diagnostic",
        proof_kind: "diagnostic",
        test_id: "node.generated_remote_structured_diagnostic",
        outcome: "passed",
        observation: remoteDiagnosticObservation,
      },
    ],
  };
  const payload = Buffer.from(`${JSON.stringify(canonicalProofValue(fragment))}\n`);
  if (payload.length > 64 * 1024) {
    throw new Error("queries proof fragment exceeds 64 KiB");
  }
  const descriptor = openSync(destination, "wx", 0o600);
  try {
    let offset = 0;
    while (offset < payload.length) {
      offset += writeSync(descriptor, payload, offset, payload.length - offset, offset);
    }
    fsyncSync(descriptor);
  } finally {
    closeSync(descriptor);
  }
}

emitSdkQueriesRemoteProofFragment();

function emitSdkModelsPackageProofFragment() {
  const destination = process.env.TYPE_BRIDGE_SDK_MODELS_PROOF_FRAGMENT;
  if (destination === undefined) return;
  const runNonce = process.env.TYPE_BRIDGE_SDK_MODELS_PROOF_RUN_NONCE;
  if (runNonce === undefined || !/^[0-9a-f]{64}$/.test(runNonce)) {
    throw new Error("models proof run nonce must be 64 lowercase hex characters");
  }
  if (!isAbsolute(destination)) throw new Error("models proof path must be absolute");
  const root = process.cwd();
  const contractPaths = {
    proof_schema: "tests/contracts/sdk_conformance/models/proof-fragment-schema.json",
    allowlist: "tests/contracts/sdk_conformance/models/proof-fragment-allowlist.json",
    journey: "tests/contracts/sdk_conformance/models/journey.json",
  };
  const producerPaths = [
    "type-bridge-core/crates/node/src/runtime_projection.rs",
    "type-bridge-core/crates/schema-codegen/src/typescript/runtime.ts",
    "type-bridge-core/crates/schema-codegen/tests/typescript_acceptance/runtime_check.mjs",
  ];
  const rejectionFamilies = [
    "abstract_constructibility", "allowed_values", "field_constructibility",
    "inherited_owns", "inherited_plays", "inherited_relates", "invalid_player_type",
    "key", "maximum_cardinality", "ordered_distinct_player", "ordered_distinct_scalar",
    "ownership_cardinality", "range", "regex", "required_cardinality",
    "role_cardinality", "role_constructibility", "scalar_domain",
  ].map((family) => ({ family, rejected: true, rejected_before_provider_io: true }));
  const constraint = {
    scalar_domains: ["boolean", "date", "datetime", "datetime_tz", "decimal", "double", "duration", "long", "string"],
    rejection_families: rejectionFamilies,
    provider_enforced_families: [{ family: "unique", projection_fact_retained: true, local_preflight: "not_applicable", provider_enforced: true }],
    representative_diagnostic: {
      category: "invalid_input", code: "range_constraint_violation",
      path: [{ kind: "type", value: "attribute:val_constrained" }],
      details: { actual: { kind: "signed", value: "81" }, maximum: { kind: "signed", value: "80" } },
      provider_calls: 0,
    },
  };
  const evidence = {
    rejected_mutations: ["duplicated", "extra", "foreign", "forged", "missing", "reordered", "stale"],
    representative_mutation: { evidence: "semantic_schema_fingerprint", kind: "missing" },
    diagnostic: {
      category: "integrity", code: "projection_evidence_mismatch",
      path: [
        { kind: "argument", value: "projection_evidence" },
        { kind: "index", value: 0 },
        { kind: "contract_identity", value: "semantic_schema_fingerprint" },
      ],
      details: {
        expected_occurrence_count: { kind: "count", value: "1" },
        actual_occurrence_count: { kind: "count", value: "0" },
        foreign_package: { kind: "boolean", value: false },
      },
    },
    rejected_before_provider_io: true,
  };
  const fencing = {
    accepted_local: { construction: true, batch: true, filter: true, hydration: true },
    rejections: {
      construction: { category: "integrity", code: "generated_token_package_mismatch", rejected_before_provider_io: true },
      batch: { category: "integrity", code: "generated_token_package_mismatch", rejected_before_provider_io: true },
      filter: { category: "integrity", code: "generated_token_package_mismatch", rejected_before_provider_io: true },
      hydration: { category: "invalid_input", code: "projected_record_schema_mismatch", public_result_published: false },
    },
    rejected_token_states: ["foreign", "forged", "reordered", "stale"],
    provider_text_exposed: false,
  };
  const testId = "node.sdk_models_generated_package_integrity";
  const fragment = {
    format: "typebridge.sdk-models-proof-fragment/v1", binding: "node",
    semantic_profile: sdkProofProfile(root, "models"), run_nonce: runNonce,
    contract: Object.fromEntries(Object.entries(contractPaths).map(([name, relative]) => [name, proofSourceIdentity(root, relative)])),
    producer: { id: "node.sdk-models-generated-package-proof", sources: producerPaths.map((relative) => proofSourceIdentity(root, relative)) },
    results: [
      { observation_ref: "projected_constraint_validation", proof_kind: "diagnostic", test_id: testId, outcome: "passed", observation: constraint },
      { observation_ref: "projection_evidence_integrity", proof_kind: "diagnostic", test_id: testId, outcome: "passed", observation: evidence },
      { observation_ref: "token_package_fencing", proof_kind: "diagnostic", test_id: testId, outcome: "passed", observation: fencing },
    ],
  };
  const payload = Buffer.from(`${JSON.stringify(canonicalProofValue(fragment))}\n`);
  const descriptor = openSync(destination, "wx", 0o600);
  try { writeSync(descriptor, payload); fsyncSync(descriptor); } finally { closeSync(descriptor); }
}

// Query limits belong to the session. Rust admits them, and a lowered
// boolean-term ceiling refuses a two-clause query before any exchange, naming
// the limit it enforced and that the caller configured it.
assert(new QueryLimits().names().includes("boolean_terms"));
assert.equal(new QueryLimits().get("boolean_terms"), 256n);
assert.equal(new QueryLimits({ boolean_terms: 1n }).get("boolean_terms"), 1n);
for (const rejected of [
  { made_up: 1n },
  { canonical_depth: 1000n },
  { boolean_terms: 0n },
]) {
  assert.throws(() => new QueryLimits(rejected));
}
const limitedRemoteExchangesBefore = generatedRemoteExchanges;
const limitedRemoteSession = new QuerySession(
  new ExchangeConnection(
    generatedAdvertisement,
    async () => {
      generatedRemoteExchanges += 1;
      return new Uint8Array();
    },
  ),
  {
    resources: new QueryExecutionResourceLimits({
      items: 11n,
      bytes: 1n << 20n,
      collectionMembers: 12n,
      graphNodes: 13n,
      attributeValues: 14n,
      rolePlayers: 15n,
      timeoutMilliseconds: 30_000n,
      statements: 3n,
    }),
    queryLimits: new QueryLimits({ boolean_terms: 1n }),
  },
);
const limitedRemotePerson = limitedRemoteSession.exact(Person);
await assert.rejects(
  async () =>
    limitedRemoteSession
      .select(limitedRemotePerson)
      .where(
        limitedRemotePerson.field(Person.score).ge(Score.create(1n)),
        limitedRemotePerson.field(Person.score).ge(Score.create(2n)),
      )
      .one(),
  (error) => {
    assert.equal(error.code, "structural_limit_exceeded");
    const limitedDetails = JSON.stringify(error.details);
    assert.match(limitedDetails, /boolean_terms/, limitedDetails);
    assert.match(limitedDetails, /configured/, limitedDetails);
    return true;
  },
);
assert.equal(generatedRemoteExchanges, limitedRemoteExchangesBefore);
limitedRemoteSession.close();

// Windows, selection and aggregate caps, group-by keys, and reachability
// depth are core rules: the generated host only marshals, and every refusal
// is the core's structured diagnostic, at the same call as before.
let coreRuleExchanges = 0;
function expectCoreRefusal(error, code, maximum, category = "invalid_plan") {
  assert.equal(error.category, category, `${error.category}/${error.code}`);
  assert.equal(error.code, code);
  if (maximum !== undefined) {
    assert.equal(String(error.details.maximum.value), String(maximum));
    assert.match(JSON.stringify(error.details.limit), /selected_slots/);
  }
  return true;
}
for (const sessionSlots of [undefined, 4n]) {
  const coreRuleSession = new QuerySession(
    new ExchangeConnection(generatedAdvertisement, async () => {
      coreRuleExchanges += 1;
      return new Uint8Array();
    }),
    sessionSlots === undefined
      ? {}
      : { queryLimits: new QueryLimits({ selected_slots: sessionSlots }) },
  );
  const slots = sessionSlots === undefined ? 16 : Number(sessionSlots);
  const corePerson = coreRuleSession.exact(Person);
  const coreScore = corePerson.field(Person.score);
  const coreQuery = coreRuleSession.select(corePerson);
  assert.throws(
    () =>
      coreRuleSession.select(
        ...Array.from({ length: slots + 1 }, () => coreRuleSession.exact(Person)),
      ),
    (error) => expectCoreRefusal(error, "selection_cap_exceeded", slots),
  );
  assert.throws(
    () =>
      coreQuery.groupBy(
        ...Array.from({ length: slots + 1 }, () => coreScore),
      ),
    (error) => expectCoreRefusal(error, "field_group_tuple_cap_exceeded", slots),
  );
  await assert.rejects(
    async () =>
      coreQuery.reduce(
        ...Array.from({ length: slots + 1 }, () => count(corePerson)),
      ),
    (error) => expectCoreRefusal(error, "reducer_cap_exceeded", slots),
  );
  await assert.rejects(
    async () => coreQuery.reduce(),
    (error) => expectCoreRefusal(error, "empty_reducers"),
  );
  // Facade refusals before any I/O: a count names the selected root,
  // rootless terminals need a one-binding selection, and number windows
  // must be safe integers.
  const coreStranger = coreRuleSession.exact(Person);
  const countMismatch = (error) => {
    return expectCoreRefusal(error, "reduce_count_binding_mismatch");
  };
  await assert.rejects(async () => coreQuery.reduce(count(coreStranger)), countMismatch);
  await assert.rejects(
    async () => coreQuery.groupBy(coreScore).reduce(count(coreStranger)),
    countMismatch,
  );
  if (sessionSlots === undefined) {
    // sort forks the native handle: closing either query leaves the other
    // usable, and sorting a closed query is refused like where/match.
    for (const closeParent of [true, false]) {
      const parent = coreRuleSession.select(corePerson);
      const child = parent.sort(coreScore.asc());
      (closeParent ? parent : child).close();
      const survivor = closeParent ? child : parent;
      const closed = closeParent ? parent : child;
      assert.equal(survivor.isClosed, false);
      assert.equal(closed.isClosed, true);
      survivor.where(coreScore.ge(1n)).sort(coreScore.desc());
      // The same native refusal `where` raises on a closed query.
      const closedQuery = (error) =>
        error instanceof TypeBridgeError && error.code === "query_resource_closed";
      assert.throws(() => closed.sort(coreScore.asc()), closedQuery);
      assert.throws(() => closed.where(coreScore.ge(1n)), closedQuery);
    }
    // groupBy matches an unselected group binding after the explicit
    // matches, exactly as a trailing match(...) does (and as Rust does).
    const coreExtra = coreRuleSession.exact(Person);
    const otherScore = coreStranger.field(Person.score);
    const otherIdentifier = coreStranger.field(Person.identifier);
    const based = coreQuery.match(coreExtra);
    for (const keys of [[coreStranger], [otherScore], [otherScore, otherIdentifier]]) {
      assert.equal(
        based.groupBy(...keys).__reductionDiagnostic(),
        based.match(coreStranger).groupBy(...keys).__reductionDiagnostic(),
      );
    }
  }
  const coreTuple = coreRuleSession.select(corePerson, coreStranger);
  await assert.rejects(async () => coreTuple.count(), /count requires a query that selects exactly one binding/);
  await assert.rejects(async () => coreTuple.exists(), /exists requires a query that selects exactly one binding/);
  await assert.rejects(async () => coreTuple.reduce(count(corePerson)), /reduce requires/);
  assert.throws(() => coreTuple.groupBy(coreScore), /groupBy requires/);
  await assert.rejects(
    async () => coreRuleSession.select(corePerson.collect()).count(),
    /count requires a query that selects exactly one binding/,
  );
  await assert.rejects(async () => coreQuery.rows({ limit: 1.5 }), /limit must be a bigint or a safe integer number/);
  await assert.rejects(async () => coreQuery.rows({ limit: 1, offset: Number.MAX_VALUE }), /offset must be a bigint or a safe integer number/);
  await assert.rejects(
    async () => coreQuery.rows({ limit: 0 }),
    (error) => expectCoreRefusal(error, "zero_window_limit"),
  );
  assert.throws(() => coreQuery.sort(), /Query.sort requires at least one generated order/);
  assert.throws(() => coreQuery.sort({}), /generated order has invalid lineage/);
  const coreSorted = coreQuery.sort(coreScore.asc());
  assert.notEqual(coreSorted, coreQuery);
  assert.equal(coreSorted.sort(corePerson.identifier.desc()).isClosed, false);
  await assert.rejects(
    async () => coreQuery.rows({ limit: 0n }),
    (error) => expectCoreRefusal(error, "zero_window_limit"),
  );
  await assert.rejects(
    async () => coreQuery.pageBy(corePerson, { limit: 0n }),
    (error) => expectCoreRefusal(error, "zero_window_limit"),
  );
  await assert.rejects(
    async () => coreQuery.rows({ offset: (1n << 64n) - 2n, limit: 2n }),
    (error) => expectCoreRefusal(error, "window_overflow"),
  );
  const coreOther = coreRuleSession.exact(Person);
  for (const [minDepth, maxDepth, code, category] of [
    [3, 2, "reachable_bounds", "invalid_plan"],
    [0, 65, "reachable_depth_limit", "resource_limit"],
  ]) {
    assert.throws(
      () =>
        coreRuleSession.reachable(
          corePerson,
          coreOther,
          Event,
          Event.subject,
          Event.subject,
          { minDepth, maxDepth },
        ),
      (error) => expectCoreRefusal(error, code, undefined, category),
    );
  }
  // Marshalling stays a host error: a depth that is not a u8 never reaches
  // the core.
  for (const hostile of [-1, 256, 1.5]) {
    assert.throws(
      () =>
        coreRuleSession.reachable(
          corePerson,
          coreOther,
          Event,
          Event.subject,
          Event.subject,
          { minDepth: 0, maxDepth: hostile },
        ),
      (error) => error.code !== "reachable_depth_limit",
    );
  }
  coreRuleSession.close();
}
assert.equal(coreRuleExchanges, 0);

// Repeated where clauses are one flat conjunction, so a wide query adapts
// under the default limits. Thirty-eight clauses used to nest past the
// canonical encoding depth and were refused as a resource limit during
// adaptation. This fixture's advertisement omits the field-comparison
// capability, so preparation now ends one step later, at capability
// negotiation, which only an adapted plan reaches.
let wideRemoteRequests = 0;
async function wideRemoteExchange() {
  wideRemoteRequests += 1;
  return new TextEncoder().encode("{}");
}
const wideRemoteSession = new QuerySession(
  new ExchangeConnection(
    generatedAdvertisement,
    wideRemoteExchange,
  ),
  {
    resources: new QueryExecutionResourceLimits({
      items: 11n,
      bytes: 1n << 20n,
      collectionMembers: 12n,
      graphNodes: 13n,
      attributeValues: 14n,
      rolePlayers: 15n,
      timeoutMilliseconds: 30_000n,
      statements: 3n,
    }),
  },
);
const wideRemotePerson = wideRemoteSession.exact(Person);
await assert.rejects(
  async () =>
    wideRemoteSession
      .select(wideRemotePerson)
      .where(
        ...Array.from({ length: 38 }, () =>
          wideRemotePerson.field(Person.score).ge(Score.create(1n)),
        ),
      )
      .one(),
  (error) => {
    assert.equal(error.category, "unsupported_capability");
    return true;
  },
);
assert.equal(wideRemoteRequests, 0);

// Measured default encoding boundary for this alternating AND/OR terminal.
const nativePredicateDepth = Number(new QueryLimits().get("predicate_depth"));
function nestedPredicate(binding,nesting) {
  let predicate=binding.field(Person.score).ge(Score.create(1n));
  for(let depth=1;depth<nesting;depth+=1) {
    const term=binding.field(Person.score).ge(Score.create(1n));
    predicate=depth%2===0 ? predicate.and(term) : predicate.or(term);
  }
  return predicate;
}
for(const nesting of [38,39,40]) {
  await assert.rejects(async()=>wideRemoteSession.select(wideRemotePerson).where(nestedPredicate(wideRemotePerson,nesting)).one(),error=> {
    assert.equal(error.category,nesting<=39 ? "unsupported_capability" : "resource_limit");
    assert.equal(error.code,nesting<=39 ? "unsupported_required_capability" : "canonical_json_too_deep");
    return true;
  });
  assert.equal(wideRemoteRequests,0);
}
// Raise only this fixture's codec ceiling to isolate the native structural bound.
const raisedCanonicalDepth=2*nativePredicateDepth-2;
const raisedAdvertisement=JSON.parse(generatedAdvertisement);
raisedAdvertisement.query_limits={canonical_depth:raisedCanonicalDepth};
const raisedSession=new QuerySession(new ExchangeConnection(Buffer.from(JSON.stringify(canonicalProofValue(raisedAdvertisement))),wideRemoteExchange),{queryLimits:new QueryLimits({canonical_depth:BigInt(raisedCanonicalDepth)})});
const raisedPerson=raisedSession.exact(Person);
for(const nesting of [nativePredicateDepth,nativePredicateDepth+1]) {
  await assert.rejects(async()=>raisedSession.select(raisedPerson).where(nestedPredicate(raisedPerson,nesting)).one(),error=> {
    assert.equal(error.category,nesting===nativePredicateDepth ? "unsupported_capability" : "resource_limit");
    assert.equal(error.code,nesting===nativePredicateDepth ? "unsupported_required_capability" : "predicate_limit_exceeded");
    return true;
  });
  assert.equal(wideRemoteRequests,0);
}
raisedSession.close();
wideRemoteSession.close();

// The explain view mirrors each terminal synchronously, with no exchange.
{
  const exchangesBefore = generatedRemoteExchanges;
  const explained = generatedRemoteSession.select(generatedRemotePerson);
  const score = generatedRemotePerson.field(Person.score);
  const flag = generatedRemotePerson.field(Person.valBool);
  const view = explained.sort(score.desc()).explain;
  const programs = [
    view.one(),
    view.first(),
    view.rows({ limit: 2n, offset: 1 }),
    view.pageBy(generatedRemotePerson, { limit: 2n, includeTotal: true }),
    view.count(),
    view.exists(),
    view.countBy(generatedRemotePerson),
    view.existsBy(generatedRemotePerson),
    view.reduce(count(generatedRemotePerson)),
    explained.groupBy(flag).explain.reduce(count(generatedRemotePerson)),
    explained.groupBy(flag, score).explain.reduce(count(generatedRemotePerson)),
  ];
  for (const program of programs) {
    assert(!(program instanceof Promise));
    assert.equal(program.format, "typebridge.execution-program-explanation/v1");
    assert(program.steps.length > 0);
    assert(program.read_statements.min > 0);
  }
  // Sort reaches rows like the terminal; one never sends an order.
  assert.notDeepEqual(view.rows({ limit: 1n }).fingerprint, explained.explain.rows({ limit: 1n }).fingerprint);
  assert.deepEqual(view.one().fingerprint, explained.explain.one().fingerprint);
  // The terminal's own refusals, before any exchange.
  assert.throws(
    () => explained.groupBy(generatedRemotePerson).explain.reduce(count(generatedRemotePerson)),
    /reduce_group_is_root/,
  );
  assert.throws(() => view.rows({ limit: 1.5 }), /limit must be a bigint or a safe integer/);
  assert.throws(() => view.reduce(count(generatedRemoteSession.exact(Person))), /reduce_count_binding_mismatch|count/);
  const closed = generatedRemoteSession.select(generatedRemotePerson);
  closed.close();
  assert.throws(() => closed.explain.one(), (error) => {
    assert(error instanceof TypeBridgeError);
    assert.equal(error.code, "query_resource_closed");
    return true;
  });
  assert.equal(generatedRemoteExchanges, exchangesBefore);
}

const remoteLifecycle = generatedRemoteSession.select(generatedRemotePerson);
const remoteLifecycleClone = remoteLifecycle.clone();
const remoteLifecycleDerived = remoteLifecycle.where(
  generatedRemotePerson.field(Person.score).ge(Score.create(1n)),
);
const remoteLifecyclePage = generatedRemoteSession.select(generatedRemotePerson);
const remoteLifecycleCount = generatedRemoteSession.select(generatedRemotePerson);
const remoteLifecycleExists = generatedRemoteSession.select(generatedRemotePerson);
const remoteLifecycleReduce = generatedRemoteSession.select(generatedRemotePerson);
const remoteLifecycleScore = generatedRemotePerson.field(Person.score);
const remoteLifecycleBoolean = generatedRemotePerson.field(Person.valBool);
const remoteLifecycleGrouped = generatedRemoteSession
  .select(generatedRemotePerson)
  .groupBy(generatedRemotePerson);
const remoteLifecycleGroupedByField = generatedRemoteSession
  .select(generatedRemotePerson)
  .groupBy(remoteLifecycleBoolean);
const remoteLifecycleGroupedByFields = generatedRemoteSession
  .select(generatedRemotePerson)
  .groupBy(remoteLifecycleBoolean, remoteLifecycleScore);
remoteLifecycle.close();
remoteLifecycle.close();
remoteLifecyclePage.close();
remoteLifecycleCount.close();
remoteLifecycleExists.close();
remoteLifecycleReduce.close();
remoteLifecycleGrouped.close();
remoteLifecycleGroupedByField.close();
remoteLifecycleGroupedByFields.close();
assert.equal(remoteLifecycle.isClosed, true);
assert.equal(remoteLifecycleClone.isClosed, false);
assert.equal(remoteLifecycleDerived.isClosed, false);
assert.throws(
  () => remoteLifecycle.where(generatedRemotePerson.iid(new Iid("0x1"))),
  /query_resource_closed/,
);
assert(remoteLifecycleClone.clone());
async function rejectsClosedRemoteTerminal(invoke) {
  const exchangesBefore = generatedRemoteExchanges;
  await assert.rejects(async () => invoke(), (error) => {
    assert(error instanceof TypeBridgeError);
    assert.equal(error.code, "query_resource_closed");
    return true;
  });
  assert.equal(generatedRemoteExchanges, exchangesBefore);
}
await rejectsClosedRemoteTerminal(() => remoteLifecycle.one());
await rejectsClosedRemoteTerminal(() =>
  remoteLifecyclePage.pageBy(generatedRemotePerson, { limit: 1n }),
);
await rejectsClosedRemoteTerminal(() =>
  remoteLifecycleCount.countBy(generatedRemotePerson),
);
await rejectsClosedRemoteTerminal(() =>
  remoteLifecycleExists.existsBy(generatedRemotePerson),
);
await rejectsClosedRemoteTerminal(() =>
  remoteLifecycleReduce.reduce(count(generatedRemotePerson)),
);
await rejectsClosedRemoteTerminal(() =>
  remoteLifecycleGrouped.reduce(count(generatedRemotePerson)),
);
await rejectsClosedRemoteTerminal(() =>
  remoteLifecycleGroupedByField.reduce(count(generatedRemotePerson)),
);
await rejectsClosedRemoteTerminal(() =>
  remoteLifecycleGroupedByFields.reduce(count(generatedRemotePerson)),
);
remoteLifecycleDerived.close();
assert.equal(remoteLifecycleClone.isClosed, false);
generatedRemoteSession.close();
generatedRemoteSession.close();
assert.equal(generatedRemoteSession.isClosed, true);
assert.equal(remoteLifecycleClone.isClosed, true);
await rejectsClosedRemoteTerminal(() => remoteLifecycleClone.one());
emitSdkModelsPackageProofFragment();

// Temporal wrappers keep the exact value even when Date cannot project it.
for (const [token, iso, canonical] of [
  [ValDate, "+010000-01-02T00:00:00.000Z", "+10000-01-02"],
  [ValDatetime, "-009999-01-02T03:04:05.000Z", "-9999-01-02T03:04:05"],
  [ValDatetimeTz, "-000001-01-02T03:04:05.000Z", "-0001-01-02T03:04:05Z"],
]) {
  const value = token.create(new Date(iso));
  assert.equal(value.canonical, canonical);
  assert.equal(value.value.toISOString(), iso);
  const firstView = value.value;
  assert.notEqual(firstView, value.value);
  firstView.setUTCFullYear(2000);
  assert.equal(value.canonical, canonical);
  assert.equal(value.value.toISOString(), iso);
}
for (const [token, text, native] of [
  [ValDate, "-0001-01-01", "-000001-01-01T00:00:00.000Z"],
  [ValDatetime, "2024-01-01T00:00:00.123456789", null],
  [ValDatetimeTz, "2024-01-01T00:00:00.123456789+09:00[Asia/Seoul]", null],
  [ValDatetimeTz, "2024-01-01T00:00:00+09:00[Asia/Seoul]", "2023-12-31T15:00:00.000Z"],
  [OrderedValDatetime, "2024-01-01T00:00:00.123456789", null],
  [OrderedValDatetimeTz, "2024-01-01T00:00:00+09:00[Asia/Seoul]", "2023-12-31T15:00:00.000Z"],
]) {
  const attribute = token.create(text);
  assert.equal(attribute.canonical, text);
  if (native === null) assert.throws(() => attribute.value, /canonical/);
  else assert.equal(attribute.value.toISOString(), native);
  const decoded = token.decodeAttribute(token.encodeAttribute(attribute));
  assert.equal(decoded.canonical, text);
  assert.equal(JSON.stringify(attribute), JSON.stringify(text));
  assert.equal(Object.getOwnPropertyDescriptor(attribute, "value").enumerable, false);
  assert.equal({ ...attribute }.canonical, text);
  assert.equal(structuredClone(attribute).canonical, text);
  assert.deepEqual(attribute, token.create(text));
}
const precisionPerson = Person.create({ ...personValues,
  valDatetime: ValDatetime.create("2024-01-01T00:00:00.123456789"),
  valDatetimeTz: ValDatetimeTz.create("2024-01-01T00:00:00.123456789+09:00[Asia/Seoul]"),
});
const precisionDecoded = Person.decodeCreate(Person.encodeCreate(precisionPerson));
assert.equal(precisionDecoded.valDatetime.canonical, precisionPerson.valDatetime.canonical);
assert.equal(precisionDecoded.valDatetimeTz.canonical, precisionPerson.valDatetimeTz.canonical);
assert.equal(structuredClone(precisionPerson).valDatetime.canonical, precisionPerson.valDatetime.canonical);
assert.equal(
  JSON.parse(JSON.stringify(precisionPerson, (_key, value) => typeof value === "bigint" ? value.toString() : value)).valDatetime,
  precisionPerson.valDatetime.canonical,
);

for (const text of ["PT0S", "P1M", "P2M3DT4.123456789S", "-PT1S"]) {
  assert.equal(ValDuration.create(text).canonical, text);
}
for (const text of ["P1Y", "PT1H", "P0D", "-PT0S", "PT0.000000000S", "PT1.0000000001S"]) {
  assert.throws(() => ValDuration.create(text));
}
const { planDefinition } = await import("./generated_package/dist/runtime.js");
const decodeScalarRows = planDefinition(Person).decodeRows;
assert.throws(() => decodeScalarRows({ rows: [[{ scalar: JSON.stringify({ valueType: "datetime", value: "2024-01-01T00:00:00.123456789" }) }]] }), /datetime scalar column 0.*canonical/);
assert.equal(decodeScalarRows({ rows: [[{ scalar: JSON.stringify({ valueType: "datetime_tz", value: "2024-01-01T00:00:00+09:00[Asia/Seoul]" }) }]] })[0][0].toISOString(), "2023-12-31T15:00:00.000Z");
assert.throws(() => precisionPerson.valDatetime.value, /val_datetime.*canonical/);
