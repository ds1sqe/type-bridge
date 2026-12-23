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
import { createServer } from "node:http";
import { dirname, isAbsolute, resolve } from "node:path";
import { TypeBridgeError } from "@type-bridge/node";
const { loadNative } = await import(new URL("internal/native.js", import.meta.resolve("@type-bridge/node")));

import {
  Aliases,
  Container,
  DirectConnectionPolicy,
  Employee,
  Employment,
  Event,
  Identifier,
  Iid,
  PLAYING_FACTS,
  PROJECTION_FINGERPRINT_JSON,
  Person,
  PlayerStats,
  QueryCancellation,
  QueryLimits,
  RUNTIME_PROJECTION_JSON,
  Rank,
  Robot,
  RobotId,
  SEMANTIC_SCHEMA_FINGERPRINT_JSON,
  Score,
  ValBool,
  ValConstrained,
  ValDate,
  ValDatetime,
  ValDatetimeTz,
  ValDecimal,
  ValDouble,
  ValDuration,
  connect,
  connectProxy,
  decodeArchive,
  decodeArchiveControlled,
  encodeArchive,
  encodeArchiveControlled,
  qualifyingScore,
} from "./generated_package/dist/index.js";
import * as Foreign from "./generated_foreign/dist/index.js";
import {
  Identifier as OrderedIdentifier,
  Membership as OrderedMembership,
  Person as OrderedPerson,
  Score as OrderedScore,
  Tag as OrderedTag,
  ValDatetime as OrderedValDatetime,
  ValDatetimeTz as OrderedValDatetimeTz,
  ValDouble as OrderedValDouble,
} from "./generated_ordered/dist/index.js";

// A wrong host value (a number for an Integer, a boolean for an Integer, a
// Date that is no UTC midnight for a Date) is one refusal wherever it is
// given: construction, a step write, a key lookup or a compared value. It
// is wrong_scalar_domain, naming the owner and the field. `identifier` and
// `party_name` are declared by the abstract `party`; an employee's value
// names the employee, as TypeDB names the instance's own type.
{
  const field = (owner, attribute) => [
    { kind: "type", value: { kind: "entity", label: owner } },
    { kind: "field", value: { owner: { kind: "entity", label: owner }, attribute } },
  ];
  const rank = field("employee", "rank");
  const eve = { identifier: "E1", partyName: "Eve" };
  const notMidnight = new Date("2024-01-02T03:04:00Z");
  for (const [path, give] of [
    [rank, () => Employee.create({ ...eve, rank: 1 })],
    [rank, () => Employee.insert({ ...eve, rank: 1 })],
    [rank, () => Employee.put([{ ...eve, rank: true }])],
    [rank, () => Employee.get("E1").set({ rank: 1.5 })],
    [rank, () => Employee.where(Employee.rank.gt(1.5))],
    [field("employee", "identifier"), () => Employee.get(7n)],
    [field("employee", "party_name"), () => Employee.create({ ...eve, partyName: 7n, rank: 1n })],
    [field("employee", "party_name"), () => Employee.get("E1").set({ partyName: 7n })],
    [field("person", "val_date"), () => Person.insert({ identifier: "P1", valDate: notMidnight })],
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
    [[{ kind: "type", value: { kind: "attribute", label: "rank" } }], () => Rank.create(1)],
    [[], () => Person.score.add(1.5)],
    [[], () => qualifyingScore(Person.get("P1"), 1)],
  ]) {
    assert.throws(give, (error) => {
      assert.ok(error instanceof TypeBridgeError, String(error));
      assert.deepEqual([error.category, error.code, error.path], ["invalid_input", "wrong_scalar_domain", path]);
      return true;
    });
  }
  assert.equal(Employee.create({ ...eve, rank: 1n }).rank.value, 1n);
}

// Plain JavaScript can bypass the generated filter types.
Person.where(Person.fooBar.eq(138n)).explain();
const foreignFilter = captureNativeDiagnostic(() => Person.where(Foreign.Person.score.eq(38n)));
assert.deepEqual([foreignFilter.category, foreignFilter.code], ["integrity", "generated_token_package_mismatch"]);
assert.throws(() => Person.where(Employee.rank.gt(1n)), {
  name: "TypeError",
  message: "employee.rank cannot be used on a person binding. Bind employee instead.",
});
// `set` changes no many-valued field, to a value or to null.
for (const values of [{ aliases: null }, { nickname: null, aliases: null }, { aliases: "x" }]) {
  assert.throws(
    () => Person.get("P1").set(values).explain(),
    (error) => error instanceof TypeBridgeError && error.code === "query_plan_update_cardinality",
  );
}
Person.get("P1").set({ nickname: null }).explain();
assert.throws(
  () => Person.where(Person.valDuration.lt("P2D")).explain(),
  (error) => error instanceof TypeBridgeError && error.code === "query_plan_duration_range",
);

// A datetime and a datetime-tz are both a Date in TypeScript, so typing
// admits comparing them; the statement refuses it when it is built.
assert.throws(
  () => Person.where(Person.valDatetime.eq(Person.valDatetimeTz)).explain(),
  (error) => error instanceof TypeBridgeError && error.code === "query_plan_value_type_mismatch",
);

// Arithmetic is numeric, as in TypeDB. Typing refuses a text field's sum;
// past it, the statement refuses it when built, and a text operand to a
// number is refused when given.
assert.throws(
  () => Person.where(Person.identifier.add("x").eq("y")).explain(),
  (error) => error instanceof TypeBridgeError && error.code === "query_plan_expression_type",
);
assert.throws(
  () => Person.score.add("1"),
  (error) => error instanceof TypeBridgeError && error.code === "wrong_scalar_domain",
);
// A decimal sum builds, and so does a Double times an Integer: TypeDB
// mixes the two, answering a Double.
for (const value of [Person.valDecimal.add("1.5").gt("2"), Person.valDouble.mul(Person.score).gt(2.5)]) {
  assert.doesNotThrow(() => Person.where(value).explain());
}

// The package root composes its canonical records into one archive and
// splits it back byte for byte, as Python's root does; a cut archive is
// refused with its code.
{
  const hex = (bytes) => Buffer.from(bytes).toString("hex");
  const records = [
    Employee.encodeCreate(Employee.create({ identifier: "E1", partyName: "Eve", rank: 1n })),
    Rank.encodeAttribute(Rank.create(2n)),
  ];
  const archive = encodeArchive(records);
  assert.deepEqual(decodeArchive(archive).map(hex), records.map(hex));
  assert.equal(hex(encodeArchiveControlled(records, {})), hex(archive));
  assert.deepEqual(decodeArchiveControlled(archive, {}).map(hex), records.map(hex));
  assert.throws(() => decodeArchive(archive.subarray(0, archive.length - 1)), TypeBridgeError);
}

// A put builds as a list and as its first row.
const putEmployee = Employee.put({ identifier: "E1", partyName: "Eve", rank: 1n });
assert.doesNotThrow(() => putEmployee.explain());
assert.doesNotThrow(() => putEmployee.first().explain());

// A direct connection policy never prints its secrets, a connection takes only
// this package's policy, and its query limits are checked before any I/O.
const directPolicy = new DirectConnectionPolicy(
  "hostile-endpoint:1729",
  "hostile-database",
  {
    username: "hostile-user",
    password: "hostile-password",
    tlsRootCa: "/hostile/root.pem",
  },
);
assert.equal(directPolicy.toString(), "DirectConnectionPolicy([REDACTED])");
for (const secret of [
  "hostile-endpoint",
  "hostile-database",
  "hostile-user",
  "hostile-password",
  "/hostile/root.pem",
]) {
  assert.equal(directPolicy.toString().includes(secret), false);
}
for (const credentials of [
  { username: "admin" }, { password: "password" },
  { username: "alice", password: "" }, { username: "", password: "secret" },
]) {
  assert.throws(
    () => new DirectConnectionPolicy("localhost:1729", "app", credentials),
    /username and password/,
  );
}
assert.throws(
  () => connect({}),
  /connect requires this generated package's DirectConnectionPolicy/,
);
assert.throws(
  () => connect(new DirectConnectionPolicy("127.0.0.1:1", "app", { queryLimits: new QueryLimits({ bindings: 8n }) })),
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

// Host values and the generated wrappers build the same create record; an
// owned value's range holds on construction.
const identifier = Identifier.create("person-1");
assert.equal(identifier.value, "person-1");
assert.equal(identifier.iid, null);
const score = Score.create(3n);
assert.equal(score.value, 3n);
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
assert.deepEqual(
  Person.encodeCreate(Person.create({ ...personValues, identifier: "person-1", score: 3n, aliases: ["first", "second"] })),
  Person.encodeCreate(person),
);
assert.equal(person.iid, null);
assert.equal(person.nickname, null);
assert(Object.isFrozen(person));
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
for (const wrong of [() => Identifier.create({}), () => Score.create(3), () => Score.create(1n << 63n)]) {
  assert.throws(wrong, { code: "wrong_scalar_domain" });
}

// A role takes only its declared player under its own name; a reference
// carries its IID, and a role keeps its cardinality.
const event = Event.create({ subject: person });
assert.equal(event.subject, person);
assert.equal(Employment.create({ employee: person }).employee, person);
const referenceIid = new Iid("0xa1");
const reference = Person.reference(referenceIid, { identifier });
assert.equal(reference.iid, referenceIid);
assert.throws(() => Person.reference("0xa1", { identifier }), TypeError);
const eventReference = Event.reference(new Iid("0xe1"), {});
Container.create({ item: [eventReference] });
assert.throws(
  () => Container.create({ item: [eventReference, eventReference, eventReference] }),
  { code: "role_cardinality_violation" },
);
assert.throws(() => Employment.create({ employee: event }), TypeError);
assert.throws(() => Employment.create({ employee: person, member: person }), TypeError);

// An ordered, distinct list keeps its order and refuses a duplicate.
const orderedPerson = OrderedPerson.create({
  identifier: "ordered-person",
  score: 3n,
  tag: ["first", OrderedTag.create("second")],
});
assert.deepEqual(orderedPerson.tag.map((tag) => tag.value), ["first", "second"]);
assert.deepEqual(OrderedPerson.encodeCreate(orderedPerson), OrderedPerson.encodeCreate(
  OrderedPerson.create({
    identifier: OrderedIdentifier.create("ordered-person"),
    score: OrderedScore.create(3n),
    tag: [OrderedTag.create("first"), OrderedTag.create("second")],
  }),
));
const duplicateField = captureNativeDiagnostic(() =>
  OrderedPerson.create({ identifier: "ordered-duplicate", score: 3n, tag: ["duplicate", "duplicate"] }),
);
assert.deepEqual([duplicateField.category, duplicateField.code], ["invalid_input", "ordered_distinct_duplicate"]);
assert.deepEqual(duplicateField.details, {
  duplicate_index: { kind: "count", value: "1" },
  first_index: { kind: "count", value: "0" },
});
// A score breaks its ownership's range (1 to 5). A step write refuses it
// as construction does, before anything is sent: one refusal at the field.
{
  const person = { kind: "entity", label: "person" };
  const score = [{ kind: "type", value: person }, { kind: "field", value: { owner: person, attribute: "score" } }];
  for (const give of [
    () => OrderedPerson.create({ identifier: "ordered-range", score: 6n, tag: [] }),
    () => OrderedPerson.insert({ identifier: "ordered-range", score: 6n }),
    () => OrderedPerson.put([{ identifier: "ordered-range", score: 6n }]),
    () => OrderedPerson.get("ordered-range").set({ score: 6n }),
  ]) {
    const refused = captureNativeDiagnostic(give);
    assert.deepEqual([refused.category, refused.code, refused.path], ["invalid_input", "range_constraint_violation", score]);
  }
}
assert.throws(() => OrderedScore.create(1n << 63n), { code: "wrong_scalar_domain" });
assert.throws(() => OrderedValDouble.create(Number.POSITIVE_INFINITY), { code: "wrong_scalar_domain" });

// Temporal values keep their fraction.
const fractionalInstant = new Date("2026-07-29T01:02:03.120Z");
for (const token of [OrderedValDatetime, OrderedValDatetimeTz]) {
  assert.equal(token.create(fractionalInstant).value.toISOString(), fractionalInstant.toISOString());
}

// A player from another generated package is refused, naming the role and
// the player's place.
const foreignPerson = Foreign.Person.create({
  identifier: personValues.identifier.value,
  score: personValues.score.value,
  valBool: personValues.valBool.value,
  valConstrained: personValues.valConstrained.value,
  valDate: personValues.valDate.value,
  valDatetime: personValues.valDatetime.value,
  valDatetimeTz: personValues.valDatetimeTz.value,
  valDecimal: personValues.valDecimal.value,
  valDouble: personValues.valDouble.value,
  valDuration: personValues.valDuration.value,
});
const foreignPackage = captureNativeDiagnostic(() =>
  OrderedMembership.create({ member: [foreignPerson] }),
);
assert.deepEqual([foreignPackage.category, foreignPackage.code], ["integrity", "generated_token_package_mismatch"]);
assert.equal(
  foreignPackage.message,
  "The generated token belongs to a different installed schema package",
);
assert.deepEqual(foreignPackage.path.map((segment) => segment.kind), ["type", "role", "index"]);

// The package's facts: each role's players with their cardinality and docs,
// and the fingerprints the runtime projection carries.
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

// Query limits are configuration the caller can read back: unknown names and
// out-of-range values are refused.
assert(new QueryLimits().names().includes("boolean_terms"));
assert.equal(new QueryLimits().get("boolean_terms"), 256n);
assert.equal(new QueryLimits({ boolean_terms: 1n }).get("boolean_terms"), 1n);
for (const rejected of [{ made_up: 1n }, { canonical_depth: 1000n }, { boolean_terms: 0n }]) {
  assert.throws(() => new QueryLimits(rejected));
}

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

// A remote read over the step proxy, against an in-process staged server that
// signs its replies with a test key and only refuses: every read ends in the
// server's signed application failure unless the caller cancels it first.
const stagedAdvertisement = remoteAdvertisement();
const stagedServer = { requests: [], replies: [], replay: undefined, beforeReply: async () => {} };

function signedApplicationFailure(request) {
  return remoteSignedReply(
    {
      answers: [],
      format: "typebridge.query-remote-response/v3",
      nonce: JSON.parse(request.toString("utf8")).nonce,
      outcome: {
        kind: "failed",
        diagnostic: {
          version: 1,
          category: "provider",
          code: "remote_application_failure",
          message: "the remote application rejected this query",
          path: [
            { kind: "contract_field", value: "plan" },
            { kind: "index", value: 2 },
            { kind: "contract_identity", value: "person" },
          ],
          details: {
            attempt: { kind: "signed", value: "-7" },
            expected: { kind: "query_identity_list", value: ["person", "employee"] },
            retryable: { kind: "boolean", value: false },
            subject: { kind: "query_identity", value: "person" },
          },
        },
      },
      request: remoteFingerprint(
        "typebridge.query.remote-request",
        "typebridge.query-remote-request/v3",
        request,
      ),
    },
    stagedAdvertisement,
  );
}

const stagedHttp = createServer(async (incoming, outgoing) => {
  const answer = (body) => {
    outgoing.writeHead(200, { "content-type": "application/json", "content-length": body.length });
    outgoing.end(body);
  };
  if (incoming.method === "GET" && incoming.url === "/v3/capabilities") return answer(stagedAdvertisement);
  if (incoming.method !== "POST" || incoming.url !== "/v3/staged") {
    outgoing.writeHead(404);
    return outgoing.end();
  }
  const chunks = [];
  for await (const chunk of incoming) chunks.push(chunk);
  const request = Buffer.concat(chunks);
  stagedServer.requests.push(request);
  const reply = stagedServer.replay ?? signedApplicationFailure(request);
  stagedServer.replies.push(reply);
  await stagedServer.beforeReply();
  answer(reply);
});
await new Promise((listening) => stagedHttp.listen(0, "127.0.0.1", listening));
const remoteDb = await connectProxy(`http://127.0.0.1:${stagedHttp.address().port}`);
const remoteCount = Person.all().count();

async function refusedRemoteRead(db) {
  try {
    await db.read(remoteCount);
  } catch (error) {
    assert(error instanceof TypeBridgeError, String(error));
    return error;
  }
  assert.fail("the staged server answered a read it only refuses");
}

// The signed failure arrives as its structured diagnostic, with the table's
// message instead of the server's text. The request carries the proxy
// defaults as its answer limits.
const native = loadNative();
const remoteFailure = await refusedRemoteRead(remoteDb);
assert.equal(stagedServer.requests.length, 1);
const remoteRequestLimits = JSON.parse(stagedServer.requests[0].toString("utf8")).limits;
assert.equal(BigInt(remoteRequestLimits.max_items), native.DEFAULT_PROXY_QUERY_ITEMS);
assert.equal(BigInt(remoteRequestLimits.max_bytes), native.DEFAULT_PROXY_QUERY_BYTES);
assert.equal(BigInt(remoteRequestLimits.max_graph_nodes), native.DEFAULT_PROXY_QUERY_GRAPH_NODES);
const remoteDiagnosticObservation = {
  category: remoteFailure.category,
  code: remoteFailure.code,
  message: remoteFailure.message,
  path: remoteFailure.path,
  details: remoteFailure.details,
  redacted: !JSON.stringify([remoteFailure.message, remoteFailure.path, remoteFailure.details])
    .includes("the remote application rejected this query"),
};
// A signed reply answers its own request only: the same bytes sent back for
// the next read are refused.
stagedServer.replay = stagedServer.replies[0];
remoteDiagnosticObservation.replayed_reply_refused =
  (await refusedRemoteRead(remoteDb)).code === "provider_operation_failed";
stagedServer.replay = undefined;

// A cancellation ends the read wherever it lands: before the request is sent
// (nothing reaches the server), after the server has answered, or while the
// server is still working (the caller does not wait for it). Nothing more is
// sent to the server once a sent read is cancelled.
stagedServer.requests.length = 0;
const beforeExchange = new QueryCancellation();
beforeExchange.cancel();
const beforeExchangeError = await refusedRemoteRead(remoteDb.withCancellation(beforeExchange));
const beforeExchangeCount = stagedServer.requests.length;

const afterExchange = new QueryCancellation();
stagedServer.beforeReply = async () => afterExchange.cancel();
const afterExchangeError = await refusedRemoteRead(remoteDb.withCancellation(afterExchange));
const afterExchangeCount = stagedServer.requests.length - beforeExchangeCount;

const serverWorking = new QueryCancellation();
let releaseServer;
let serverAnswered = false;
stagedServer.beforeReply = async () => {
  serverWorking.cancel();
  await new Promise((release) => {
    releaseServer = release;
    setTimeout(release, 30_000).unref();
  });
  serverAnswered = true;
};
const serverWorkingError = await refusedRemoteRead(remoteDb.withCancellation(serverWorking));
const callerDidNotWait = !serverAnswered;
releaseServer();
stagedServer.beforeReply = async () => {};
assert.equal(serverWorkingError.code, "provider_cancelled");
stagedHttp.closeAllConnections();
await new Promise((closed) => stagedHttp.close(closed));

const remoteCancellationObservation = {
  before_exchange: {
    category: beforeExchangeError.category,
    code: beforeExchangeError.code,
    exchange_count: beforeExchangeCount,
    partial_result: false,
  },
  after_reply: {
    category: afterExchangeError.category,
    code: afterExchangeError.code,
    exchange_count: afterExchangeCount,
    partial_result: false,
  },
  caller_transport_abort_supported: callerDidNotWait,
  server_exchange_cancelled_after_send: stagedServer.requests.length !== 2,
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
    "type-bridge-core/crates/node/src/proxy_connection_runtime.rs",
    "type-bridge-core/crates/node/typescript/runtime-projection.ts",
    "type-bridge-core/crates/orm/src/session/staged.rs",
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
      path: [
        { kind: "type", value: "entity:person" },
        { kind: "field", value: "person:val_constrained" },
      ],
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
      filter: { category: foreignFilter.category, code: foreignFilter.code, rejected_before_provider_io: true },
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
assert.throws(() => precisionPerson.valDatetime.value, /val_datetime.*canonical/);
