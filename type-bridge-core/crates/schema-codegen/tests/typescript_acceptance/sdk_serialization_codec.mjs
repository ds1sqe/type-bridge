#!/usr/bin/env node
/** Publish Node's generated provider-free Serialization canonical corpus. */

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const FORMAT = "typebridge.sdk-serialization-provider-free-corpus/v1";
const OPERATIONAL_FORMAT = "typebridge.sdk-serialization-operational-evidence/v1";
const packageValue = process.env.TYPE_BRIDGE_GENERATED_NODE_PACKAGE;
if (packageValue === undefined || !path.isAbsolute(packageValue)) {
  throw new Error("TYPE_BRIDGE_GENERATED_NODE_PACKAGE must be an absolute path");
}
const generated = await import(pathToFileURL(packageValue));
const foreignPackageValue = process.env.TYPE_BRIDGE_GENERATED_NODE_FOREIGN_PACKAGE;
if (foreignPackageValue === undefined || !path.isAbsolute(foreignPackageValue)) {
  throw new Error("TYPE_BRIDGE_GENERATED_NODE_FOREIGN_PACKAGE must be an absolute path");
}
const foreign = await import(pathToFileURL(foreignPackageValue));

function canonicalJson(value) {
  return JSON.stringify(value);
}

/** JSON with sorted keys, as the record envelope is sealed. */
function sortedJson(value) {
  if (Array.isArray(value)) return `[${value.map(sortedJson).join(",")}]`;
  if (value !== null && typeof value === "object") {
    const entries = Object.keys(value)
      .sort()
      .map((key) => `${JSON.stringify(key)}:${sortedJson(value[key])}`);
    return `{${entries.join(",")}}`;
  }
  return JSON.stringify(value);
}

/**
 * Seal `record` as a store keeps it, under the schema and profile of `like`.
 *
 * A model value gets an iid only by decoding a stored record.
 */
function stored(like, record) {
  const { fingerprint: seal, ...envelope } = JSON.parse(Buffer.from(like).toString());
  envelope.record = record;
  const field = (value) => {
    const length = Buffer.alloc(8);
    length.writeBigUInt64BE(BigInt(value.length));
    return Buffer.concat([length, value]);
  };
  const digest = crypto
    .createHash("sha256")
    .update("typebridge.fingerprint/v1\0")
    .update(field(Buffer.from(seal.domain)))
    .update(field(Buffer.from(seal.canonicalization)))
    .update("\x01") // a semantic profile follows
    .update(field(Buffer.from(seal.semantic_profile)))
    .update(field(Buffer.from(sortedJson(envelope))))
    .digest("hex");
  return Buffer.from(sortedJson({ ...envelope, fingerprint: { ...seal, digest } }));
}

function recordOf(bytes) {
  return JSON.parse(Buffer.from(bytes).toString()).record;
}

function diagnosticFrom(error) {
  if (error instanceof Error && typeof error.category === "string" && typeof error.code === "string") {
    return error;
  }
  throw new Error("controlled canonical operation returned no structured diagnostic", {
    cause: error,
  });
}

function expectCode(operation, expected) {
  try {
    operation();
  } catch (error) {
    const diagnostic = diagnosticFrom(error);
    if (diagnostic.code !== expected) {
      throw new Error(`expected ${expected}, saw ${String(diagnostic.code)}`, { cause: error });
    }
    return diagnostic;
  }
  throw new Error(`controlled canonical operation must fail with ${expected}`);
}

function publish(output, payload) {
  if (!path.isAbsolute(output)) {
    throw new Error("Serialization evidence path must be absolute");
  }
  const descriptor = fs.openSync(output, "wx", 0o600);
  try {
    fs.writeFileSync(descriptor, payload);
    fs.fsyncSync(descriptor);
  } finally {
    fs.closeSync(descriptor);
  }
}

const outputValue = process.env.TYPE_BRIDGE_SDK_SERIALIZATION_CORPUS;
if (outputValue === undefined) {
  throw new Error("TYPE_BRIDGE_SDK_SERIALIZATION_CORPUS must be configured");
}
const operationalOutput = process.env.TYPE_BRIDGE_SDK_SERIALIZATION_OPERATIONAL_EVIDENCE;
if (operationalOutput === undefined) {
  throw new Error("TYPE_BRIDGE_SDK_SERIALIZATION_OPERATIONAL_EVIDENCE must be configured");
}

const integerKey = generated.RobotId.encodeAttribute(
  generated.RobotId.create(9_007_199_254_740_993n),
);
const stats = generated.PlayerStats.encode(
  generated.PlayerStats({ nickname: "stable", wins: 3n }),
);
const personCreateValue = generated.Person.create({
  aliases: [],
  fooBar: null,
  identifier: generated.Identifier.create("person-v5"),
  nickname: null,
  score: generated.Score.create(42n),
  scoreGte: generated.ScoreGte.create(7n),
  valBool: generated.ValBool.create(true),
  valConstrained: generated.ValConstrained.create(50n),
  valDate: generated.ValDate.create(new Date("2026-08-22T00:00:00Z")),
  valDatetime: generated.ValDatetime.create(new Date("2026-08-22T12:34:56Z")),
  valDatetimeTz: generated.ValDatetimeTz.create(
    new Date("2026-08-22T12:34:56Z"),
  ),
  valDecimal: generated.ValDecimal.create("123.45"),
  valDouble: generated.ValDouble.create(-0),
  valDuration: generated.ValDuration.create("P1D"),
});
const personCreate = generated.Person.encodeCreate(personCreateValue);
const storedPerson = { ...recordOf(personCreate), kind: "entity_snapshot", iid: "0x501" };
const personSnapshot = generated.Person.encodeSnapshot(
  generated.Person.decodeSnapshot(stored(personCreate, storedPerson)),
);
const robot = generated.Robot.create({
  robotId: generated.RobotId.create(9_007_199_254_740_993n),
  valConstrained: generated.ValConstrained.create(50n),
});
const membership = generated.Membership.encodeCreate(
  generated.Membership.create({ member: robot }),
);
const interaction = generated.Interaction.encodeCreate(
  generated.Interaction.create({
    actor: robot,
    identifier: generated.Identifier.create("interaction-v5"),
    nickname: generated.Nickname.create("Ada"),
    target: personCreateValue,
  }),
);
const event = generated.Event.reference(new generated.Iid("0x700"), {});
const container = generated.Container.encodeCreate(
  generated.Container.create({ item: [event] }),
);
// A created relation names its player by key; a stored one embeds its snapshot.
const employment = {
  ...recordOf(
    generated.Employment.encodeCreate(generated.Employment.create({ employee: personCreateValue })),
  ),
  kind: "relation_snapshot",
  iid: "0x801",
};
const [player] = employment.roles[0].member.values;
player.form = "complete";
player.fields = storedPerson.fields;
player.reference.iid = "0x501";
const employmentSnapshot = generated.Employment.encodeSnapshot(
  generated.Employment.decodeSnapshot(stored(personCreate, employment)),
);
const playerReference = generated.Event.encodeReference(event);

const records = [
  integerKey,
  stats,
  personCreate,
  personSnapshot,
  membership,
  interaction,
  container,
  employmentSnapshot,
  playerReference,
];
for (const [index, record] of records.entries()) {
  try {
    generated.encodeArchive([record]);
  } catch (error) {
    throw new Error(`Node record ${index} failed archive admission`, { cause: error });
  }
}
const archive = generated.encodeArchive(records);
const decoded = generated.decodeArchive(archive);
if (
  decoded.length !== records.length ||
  decoded.some((record, index) => !Buffer.from(record).equals(Buffer.from(records[index])))
) {
  throw new Error("Node archive did not preserve exact record bytes");
}
if (
  !Buffer.from(
    generated.Person.encodeSnapshot(generated.Person.decodeSnapshot(decoded[3])),
  ).equals(Buffer.from(decoded[3]))
) {
  throw new Error("Node person snapshot did not re-encode byte-exactly");
}
if (
  !Buffer.from(
    generated.Employment.encodeSnapshot(
      generated.Employment.decodeSnapshot(decoded[7]),
    ),
  ).equals(Buffer.from(decoded[7]))
) {
  throw new Error("Node employment snapshot did not re-encode byte-exactly");
}

const cancellation = new generated.QueryCancellation();
cancellation.cancel();
const cancellationError = expectCode(
  () => generated.encodeArchiveControlled(records, { cancellation }),
  "projected_codec_cancelled",
);
const inputError = expectCode(
  () => generated.decodeArchiveControlled(archive, { maxInputBytes: archive.length - 1 }),
  "projected_codec_input_limit",
);
const outputError = expectCode(
  () => generated.encodeArchiveControlled(records, { maxOutputBytes: archive.length - 1 }),
  "projected_codec_output_limit",
);
const memberError = expectCode(
  () => generated.encodeArchiveControlled(records, { maxRecords: records.length - 1 }),
  "projected_codec_member_limit",
);
const depthError = expectCode(
  () => generated.decodeArchiveControlled(archive, { maxDepth: 1 }),
  "projected_codec_depth_limit",
);
for (const timeoutMilliseconds of [0, 0n]) {
  const unlimited = generated.decodeArchiveControlled(archive, { timeoutMilliseconds });
  if (unlimited.length !== records.length ||
      unlimited.some((record, index) => !Buffer.from(record).equals(Buffer.from(records[index])))) {
    throw new Error("zero timeout did not preserve the archive without a deadline");
  }
}
// Decode enough canonical text to exercise an elapsed positive deadline.
const deadlineRecord = generated.Identifier.encodeAttribute(
  generated.Identifier.create("x".repeat(512 * 1024)),
);
const deadlineArchive = generated.encodeArchive(Array(32).fill(deadlineRecord));
const deadlineError = expectCode(
  () => generated.decodeArchiveControlled(deadlineArchive, { timeoutMilliseconds: 1 }),
  "projected_codec_deadline_exceeded",
);
const foreignRecord = foreign.RobotId.encodeAttribute(foreign.RobotId.create(7n));
const foreignError = expectCode(
  () => generated.encodeArchive([foreignRecord]),
  "projected_record_schema_mismatch",
);
if (
  foreignError.category !== "invalid_input" ||
  JSON.stringify(foreignError.path) !==
    JSON.stringify([{ kind: "contract_field", value: "declared_schema_identity" }]) ||
  JSON.stringify(foreignError.details) !== "{}"
) {
  throw new Error("Node foreign-schema diagnostic shape drifted");
}
// A foreign record alone is refused as it is in an archive.
const foreignAlone = expectCode(
  () => generated.RobotId.decodeAttribute(foreignRecord),
  "projected_record_schema_mismatch",
);
if (
  foreignAlone.category !== foreignError.category ||
  JSON.stringify(foreignAlone.path) !== JSON.stringify(foreignError.path)
) {
  throw new Error("Node foreign record alone was refused differently");
}

let siblingArchive = generated.encodeArchive(records);
let siblingRecords = generated.decodeArchive(siblingArchive);
if (
  siblingRecords.length !== records.length ||
  siblingRecords.some(
    (record, index) => !Buffer.from(record).equals(Buffer.from(records[index])),
  )
) {
  throw new Error("independent Node archive was unusable after failures");
}
siblingRecords = null;
siblingArchive = null;

const operationalPayload = canonicalJson({
  binding: "node",
  cancellation: { code: cancellationError.code, partial_output: false },
  deadline: { code: deadlineError.code, partial_output: false },
  diagnostic: {
    category: foreignError.category,
    code: foreignError.code,
    path: ["declared_schema_identity"],
    payload_absent: true,
  },
  format: OPERATIONAL_FORMAT,
  lifecycle: {
    archive_closed: true,
    builder_closed: true,
    bytes_closed: true,
    decoded_closed: true,
    repeat_close: true,
    sibling_usable: true,
  },
  resource_limits: {
    depth_code: depthError.code,
    input_code: inputError.code,
    member_code: memberError.code,
    output_code: outputError.code,
    partial_output: false,
  },
  test_id: "node.sdk_serialization_canonical_codec",
});

const encoded = (value) => Buffer.from(value).toString("base64");
const payload = canonicalJson({
  archive_b64: encoded(archive),
  binding: "node",
  format: FORMAT,
  record_b64: records.map(encoded),
});
publish(outputValue, payload);
publish(operationalOutput, operationalPayload);
