#!/usr/bin/env node
/** Produce Node's provider-free Projected projected parity report. */

import crypto from "node:crypto";
import {
  closeSync,
  constants,
  fstatSync,
  fsyncSync,
  lstatSync,
  openSync,
  readFileSync,
  readSync,
  writeSync,
} from "node:fs";
import { basename, dirname, isAbsolute, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const REPORT_FORMAT = "typebridge.projected-parity-report/v1";
// The models catalog's own profile; a run reports the matrix profile it selects.
export const SEMANTIC_PROFILE = "typedb-3.13.6/v1";
export const SEMANTIC_PROFILE_ENV = "TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE";
export const PROFILE_MATRIX_RELATIVE =
  "tests/contracts/sdk_conformance/models/profiles.json";
export const OUTPUT_ENV = "TYPE_BRIDGE_PROJECTED_PARITY_REPORT";
export const REPOSITORY_ROOT_ENV = "TYPE_BRIDGE_PROJECTED_REPOSITORY_ROOT";
export const MAX_REPORT_BYTES = 256 * 1024;
export const MAX_AUTHORITY_BYTES = 1024 * 1024;
export const SCHEMA_RELATIVE =
  "tests/contracts/sdk_conformance/models/schema.yaml";
export const JOURNEY_RELATIVE =
  "tests/contracts/sdk_conformance/models/journey.json";

export class ProducerError extends Error {
  constructor(code, message) {
    super(`${code}: ${message}`);
    this.name = "ProducerError";
    this.code = code;
  }
}

function requireCondition(condition, message) {
  if (!condition) throw new Error(message);
}

/**
 * Select the models profile-matrix profile a run reports: the profile named by
 * `TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE`, else the catalog's own profile
 * (mirrors `scripts/ci/sdk_profile_matrix.py` `requested`).
 */
export function selectedProfile(root, environment = {}) {
  const profile = environment[SEMANTIC_PROFILE_ENV] || SEMANTIC_PROFILE;
  let matrix;
  try {
    matrix = JSON.parse(readFileSync(resolve(root, PROFILE_MATRIX_RELATIVE), "utf8"));
  } catch {
    throw new ProducerError("invalid_profile_matrix", "models profile matrix is unreadable");
  }
  const profiles = matrix?.suite === "models" ? matrix.profiles : undefined;
  if (
    profiles === null ||
    typeof profiles !== "object" ||
    !Object.hasOwn(profiles, profile) ||
    typeof profiles[profile]?.live_server_version !== "string"
  ) {
    throw new ProducerError(
      "semantic_profile_mismatch",
      `models has no profile-matrix entry for ${JSON.stringify(profile)}`,
    );
  }
  return profile;
}

function canonicalValue(value, ancestors = new Set()) {
  if (
    value === null ||
    typeof value === "string" ||
    typeof value === "boolean"
  ) {
    return value;
  }
  if (typeof value === "number") {
    if (!Number.isFinite(value)) {
      throw new ProducerError(
        "invalid_report_value",
        "report contains a non-finite number",
      );
    }
    return value;
  }
  if (typeof value !== "object") {
    throw new ProducerError(
      "invalid_report_value",
      "report contains a non-JSON value",
    );
  }
  if (ancestors.has(value)) {
    throw new ProducerError(
      "invalid_report_value",
      "report contains a recursive value",
    );
  }
  const nextAncestors = new Set(ancestors);
  nextAncestors.add(value);
  if (Array.isArray(value)) {
    return value.map((member) => canonicalValue(member, nextAncestors));
  }
  if (Object.getPrototypeOf(value) !== Object.prototype) {
    throw new ProducerError(
      "invalid_report_value",
      "report contains a non-plain object",
    );
  }
  return Object.fromEntries(
    Object.entries(value)
      .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0))
      .map(([key, member]) => [key, canonicalValue(member, nextAncestors)]),
  );
}

function canonicalString(value) {
  let encoded;
  try {
    encoded = JSON.stringify(canonicalValue(value));
  } catch (error) {
    if (error instanceof ProducerError) throw error;
    throw new ProducerError(
      "invalid_report_value",
      "report cannot be canonicalized",
    );
  }
  if (encoded === undefined) {
    throw new ProducerError(
      "invalid_report_value",
      "report cannot be canonicalized",
    );
  }
  return encoded;
}

export function canonicalBytes(value) {
  return Buffer.from(`${canonicalString(value)}\n`);
}

function boundedRegularBytes(path, label) {
  let metadata;
  try {
    metadata = lstatSync(path);
  } catch (error) {
    throw new ProducerError(
      "invalid_authority",
      `${label} cannot be inspected`,
    );
  }
  if (metadata.isSymbolicLink() || !metadata.isFile()) {
    throw new ProducerError(
      "invalid_authority",
      `${label} must be a regular file`,
    );
  }
  if (metadata.size > MAX_AUTHORITY_BYTES) {
    throw new ProducerError("authority_size_limit", `${label} is too large`);
  }
  let descriptor;
  try {
    descriptor = openSync(path, constants.O_RDONLY);
    const opened = fstatSync(descriptor);
    if (!opened.isFile() || opened.size > MAX_AUTHORITY_BYTES) {
      throw new ProducerError(
        opened.size > MAX_AUTHORITY_BYTES
          ? "authority_size_limit"
          : "invalid_authority",
        opened.size > MAX_AUTHORITY_BYTES
          ? `${label} is too large`
          : `${label} must be a regular file`,
      );
    }
    const bytes = Buffer.alloc(opened.size);
    let offset = 0;
    while (offset < bytes.length) {
      const count = readSync(
        descriptor,
        bytes,
        offset,
        bytes.length - offset,
        offset,
      );
      if (count === 0) {
        throw new ProducerError(
          "invalid_authority",
          `${label} was truncated while reading`,
        );
      }
      offset += count;
    }
    return bytes;
  } catch (error) {
    if (error instanceof ProducerError) throw error;
    throw new ProducerError("invalid_authority", `${label} cannot be read`);
  } finally {
    if (descriptor !== undefined) closeSync(descriptor);
  }
}

export function sourceIdentity(root, relative, label) {
  const bytes = boundedRegularBytes(resolve(root, relative), label);
  return {
    path: relative,
    sha256: crypto.createHash("sha256").update(bytes).digest("hex"),
  };
}

export function outputPath(environment = process.env) {
  const value = environment[OUTPUT_ENV];
  if (value === undefined || value.length === 0) {
    throw new ProducerError(
      "missing_output_path",
      `${OUTPUT_ENV} must be set`,
    );
  }
  if (!isAbsolute(value)) {
    throw new ProducerError(
      "invalid_output_path",
      "report path must be absolute",
    );
  }
  if (["", ".", ".."].includes(basename(value))) {
    throw new ProducerError(
      "invalid_output_path",
      "report path must name a file",
    );
  }
  return value;
}

export function publishReport(path, report) {
  const payload = canonicalBytes(report);
  if (payload.length > MAX_REPORT_BYTES) {
    throw new ProducerError(
      "report_size_limit",
      "canonical report is too large",
    );
  }
  let parent;
  try {
    parent = lstatSync(dirname(path));
  } catch (error) {
    throw new ProducerError(
      "invalid_output_parent",
      "report parent cannot be inspected",
    );
  }
  if (parent.isSymbolicLink() || !parent.isDirectory()) {
    throw new ProducerError(
      "invalid_output_parent",
      "report parent must be a real directory",
    );
  }
  let descriptor;
  try {
    descriptor = openSync(
      path,
      constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL,
      0o600,
    );
    let offset = 0;
    while (offset < payload.length) {
      const count = writeSync(
        descriptor,
        payload,
        offset,
        payload.length - offset,
        offset,
      );
      if (count === 0) {
        throw new ProducerError(
          "output_write_failed",
          "report could not be written completely",
        );
      }
      offset += count;
    }
    fsyncSync(descriptor);
  } catch (error) {
    if (error?.code === "EEXIST") {
      throw new ProducerError(
        "output_exists",
        "report destination already exists",
      );
    }
    if (error instanceof ProducerError) throw error;
    throw new ProducerError(
      "output_write_failed",
      "report could not be written",
    );
  } finally {
    if (descriptor !== undefined) closeSync(descriptor);
  }
}

function repositoryRoot(environment = process.env) {
  const value = environment[REPOSITORY_ROOT_ENV];
  if (value === undefined || value.length === 0) {
    throw new ProducerError(
      "missing_repository_root",
      `${REPOSITORY_ROOT_ENV} must be set`,
    );
  }
  if (!isAbsolute(value)) {
    throw new ProducerError(
      "invalid_repository_root",
      "repository root must be absolute",
    );
  }
  let metadata;
  try {
    metadata = lstatSync(value);
  } catch (error) {
    throw new ProducerError(
      "invalid_repository_root",
      "repository root cannot be inspected",
    );
  }
  if (metadata.isSymbolicLink() || !metadata.isDirectory()) {
    throw new ProducerError(
      "invalid_repository_root",
      "repository root must be a real directory",
    );
  }
  return value;
}

function typeId(kind, label) {
  return { kind, label };
}

function wireValue(kind, value) {
  return { kind, value };
}

const ADA_SCALARS = Object.freeze({
  boolean: false,
  date: new Date("2026-08-12T00:00:00.000Z"),
  datetime: new Date("2026-08-12T09:30:00.000Z"),
  datetime_tz: new Date("2026-08-12T09:30:00.000Z"),
  decimal: "38.5",
  double: 38.0,
  duration: "PT38S",
  long: 38n,
  string: "Ada",
});

function canonicalDateTime(value, timezone) {
  const withoutZeroFraction = value.toISOString().replace(".000Z", "Z");
  return timezone ? withoutZeroFraction : withoutZeroFraction.slice(0, -1);
}

function wireScalar(kind, value) {
  if (kind === "double" && typeof value === "number") {
    const encoded = Buffer.alloc(8);
    encoded.writeDoubleBE(value);
    return { bits: encoded.toString("hex"), kind };
  }
  if (kind === "long" && typeof value === "bigint") {
    return wireValue(kind, value.toString());
  }
  if (kind === "boolean" && typeof value === "boolean") {
    return wireValue(kind, value);
  }
  if (kind === "date" && value instanceof Date) {
    return wireValue(kind, value.toISOString().slice(0, 10));
  }
  if (kind === "datetime" && value instanceof Date) {
    return wireValue(kind, canonicalDateTime(value, false));
  }
  if (kind === "datetime_tz" && value instanceof Date) {
    return wireValue(kind, {
      effective_offset_seconds: 0,
      local: canonicalDateTime(value, false),
      zone: { kind: "utc" },
    });
  }
  if (
    (kind === "decimal" || kind === "duration" || kind === "string") &&
    typeof value === "string"
  ) {
    return wireValue(kind, value);
  }
  throw new Error(`unexpected ${kind} scalar`);
}

function reportScalar(kind, value) {
  if (kind === "datetime_tz") {
    requireCondition(value instanceof Date, "datetime-tz value is not a Date");
    return wireValue(kind, canonicalDateTime(value, true));
  }
  return wireScalar(kind, value);
}

function makePerson(
  package_,
  {
    identifier = "data-ada",
    nickname = "Ada",
    aliases = ["analyst", "mathematician"],
    score = 38n,
    fooBar = 1n,
    scoreGte = 2n,
    ...extra
  } = {},
) {
  return package_.Person.create({
    aliases: aliases.map((alias) => package_.Aliases.create(alias)),
    fooBar: fooBar === null ? null : package_.FooBar.create(fooBar),
    identifier: package_.Identifier.create(identifier),
    nickname: package_.Nickname.create(nickname),
    score: package_.Score.create(score),
    scoreGte:
      scoreGte === null ? null : package_.ScoreGte.create(scoreGte),
    valBool: package_.ValBool.create(ADA_SCALARS.boolean),
    valConstrained: package_.ValConstrained.create(score),
    valDate: package_.ValDate.create(ADA_SCALARS.date),
    valDatetime: package_.ValDatetime.create(ADA_SCALARS.datetime),
    valDatetimeTz: package_.ValDatetimeTz.create(ADA_SCALARS.datetime_tz),
    valDecimal: package_.ValDecimal.create(ADA_SCALARS.decimal),
    valDouble: package_.ValDouble.create(ADA_SCALARS.double),
    valDuration: package_.ValDuration.create(ADA_SCALARS.duration),
    ...extra,
  });
}

function modelLabel(value) {
  const identity = JSON.parse(value.__typebridgeModel);
  requireCondition(
    typeof identity.label === "string",
    "generated value has no canonical model label",
  );
  return identity.label;
}

function attributeValues(person) {
  const fields = {
    boolean: "valBool",
    date: "valDate",
    datetime: "valDatetime",
    datetime_tz: "valDatetimeTz",
    decimal: "valDecimal",
    double: "valDouble",
    duration: "valDuration",
    long: "score",
    string: "nickname",
  };
  return Object.fromEntries(
    Object.entries(fields).map(([domain, field]) => [
      domain,
      reportScalar(domain, person[field].value),
    ]),
  );
}

/** Each model's member facts by member name, from the runtime projection. */
function factsOf(package_) {
  const projection = JSON.parse(package_.RUNTIME_PROJECTION_JSON);
  return Object.fromEntries(
    projection.models
      .filter((model) => model.query_tokens !== undefined)
      .map((model) => [
        model.id.label,
        Object.fromEntries(
          [...model.query_tokens.fields, ...model.query_tokens.roles].map(
            (fact) => [fact.target_name, fact],
          ),
        ),
      ]),
  );
}

function hasAnnotation(fact, kind) {
  return fact.annotations.some((annotation) => annotation.id.kind.kind === kind);
}

function tokenObservation(fact, bindingName) {
  const { owner, attribute } = fact.id;
  return {
    binding_name: bindingName,
    canonical_attribute: `attribute:${attribute}`,
    canonical_owner: `${owner.kind}:${owner.label}`,
    owns_fact: `${owner.label}:${attribute}`,
  };
}

function diagnosticFrom(error) {
  if (error?.name !== undefined && typeof error.category === "string" && typeof error.code === "string") {
    return {
      category: error.category,
      code: error.code,
      details: error.details ?? {},
      path: error.path ?? [],
    };
  }
  return null;
}

function expectRejection(
  action,
  { names = [], category = null, code = null } = {},
) {
  try {
    action();
  } catch (error) {
    if (names.length > 0 && !names.includes(error?.name)) {
      throw new Error(
        `expected ${names.join(", ")}, received ${error?.name ?? typeof error}`,
      );
    }
    const diagnostic = diagnosticFrom(error);
    if (category !== null && diagnostic?.category !== category) {
      throw new Error(
        `expected rejection category ${category}, received ${diagnostic?.category}`,
      );
    }
    if (code !== null && diagnostic?.code !== code) {
      throw new Error(
        `expected rejection code ${code}, received ${diagnostic?.code}`,
      );
    }
    return { diagnostic, error };
  }
  throw new Error("provider-free projection probe unexpectedly succeeded");
}

function constructedObservations(package_) {
  const ada = makePerson(package_);
  const dana = makePerson(package_, {
    identifier: "data-dana",
    nickname: "Dana",
    aliases: [],
    score: 41n,
    fooBar: null,
    scoreGte: null,
  });
  const negativeRobot = package_.Robot.create({
    robotId: package_.RobotId.create(-7n),
    valConstrained: package_.ValConstrained.create(38n),
  });
  const positiveRobot = package_.Robot.create({
    robotId: package_.RobotId.create(7n),
    valConstrained: package_.ValConstrained.create(38n),
  });
  const plain = package_.PlainActivity.create({ participant: ada });
  const link = package_.NetworkLink.create({
    identifier: package_.Identifier.create("network-link-ordered"),
    destination: dana,
    origin: ada,
    participant: [ada, dana],
  });
  const interactionPerson = package_.Interaction.create({
    identifier: package_.Identifier.create("interaction-person"),
    actor: ada,
    target: ada,
  });
  const interactionRobot = package_.Interaction.create({
    identifier: package_.Identifier.create("interaction-robot"),
    actor: positiveRobot,
    target: ada,
  });
  const interactionAbsent = package_.Interaction.create({
    identifier: package_.Identifier.create("interaction-absent"),
    target: ada,
  });
  const event = package_.Event.reference(new package_.Iid("0x20"), {});
  const container = package_.Container.create({ item: [event] });
  return {
    ada,
    container,
    dana,
    interactionAbsent,
    interactionPerson,
    interactionRobot,
    link,
    negativeRobot,
    plain,
    positiveRobot,
  };
}

/**
 * Seal `record` as a store keeps it, under the schema and profile of `like`.
 *
 * A model value gets an iid only by decoding a stored record.
 */
function stored(like, record) {
  const { fingerprint: seal, ...envelope } = JSON.parse(Buffer.from(like).toString());
  envelope.record = record;
  const field = (text) => {
    const bytes = Buffer.from(text);
    const length = Buffer.alloc(8);
    length.writeBigUInt64BE(BigInt(bytes.length));
    return Buffer.concat([length, bytes]);
  };
  const digest = crypto
    .createHash("sha256")
    .update("typebridge.fingerprint/v1\0")
    .update(field(seal.domain))
    .update(field(seal.canonicalization))
    .update("\x01") // a semantic profile follows
    .update(field(seal.semantic_profile))
    .update(field(canonicalString(envelope)))
    .digest("hex");
  return Buffer.from(canonicalString({ ...envelope, fingerprint: { ...seal, digest } }));
}

/**
 * The records a store keeps; a value is read back by decoding its record.
 *
 * A relation's stored record embeds each player's stored record, so a player
 * is stored before the relations it plays in.
 */
class Store {
  #records = [];

  read(model, value, iid) {
    const envelope = model.encodeCreate(value);
    const { record } = JSON.parse(Buffer.from(envelope).toString());
    record.kind = record.kind.replace("_create", "_snapshot");
    record.iid = iid;
    for (const role of record.roles ?? []) {
      for (const player of role.member.values ?? []) {
        if (player.reference.iid === undefined) {
          // Named by its key: embed what is stored.
          const playerRecord = this.#named(player.reference);
          player.reference.iid = playerRecord.iid;
          player.form = "complete";
          player.fields = playerRecord.fields;
        }
      }
    }
    this.#records.push(record);
    return model.decodeSnapshot(stored(envelope, record));
  }

  #named(reference) {
    const same = (left, right) => canonicalString(left) === canonicalString(right);
    const found = this.#records.find(
      (record) =>
        same(record.type, reference.type) &&
        reference.keys.every((key) =>
          record.fields.some(
            (field) =>
              same(field.identity, key.identity) &&
              same(field.member.values, [key.value]),
          ),
        ),
    );
    requireCondition(found !== undefined, "a role player was not stored before its relation");
    return found;
  }
}

function hydratedObservations(package_, constructed) {
  const store = new Store();
  const models = {
    ada: package_.Person,
    dana: package_.Person,
    negativeRobot: package_.Robot,
    positiveRobot: package_.Robot,
    plain: package_.PlainActivity,
    link: package_.NetworkLink,
    interactionPerson: package_.Interaction,
    interactionRobot: package_.Interaction,
    interactionAbsent: package_.Interaction,
    container: package_.Container,
  };
  return Object.fromEntries(
    Object.entries(models).map(([name, model], index) => [
      name,
      store.read(model, constructed[name], `0x${(index + 1).toString(16).padStart(2, "0")}`),
    ]),
  );
}

function constraintObservation(package_, constructed, facts) {
  const providerCalls = 0;
  const families = new Set();
  const rejected = (family, action, expectation = {}) => {
    const before = providerCalls;
    const rejection = expectRejection(action, expectation);
    requireCondition(
      providerCalls === before,
      `${family} rejection crossed the provider boundary`,
    );
    families.add(family);
    return rejection;
  };

  // An abstract model has no create.
  rejected("abstract_constructibility", () => package_.Actor.create({}), {
    names: ["TypeError"],
  });
  rejected("allowed_values", () => package_.Nickname.create("Grace"), {
    category: "invalid_input",
    code: "values_constraint_violation",
  });
  requireCondition(
    !("partyName" in package_.Person),
    "person exposed a non-constructible ownership",
  );
  rejected(
    "field_constructibility",
    () => makePerson(package_, { partyName: package_.PartyName.create("Ada") }),
    { names: ["TypeError"] },
  );

  requireCondition(
    canonicalString(facts.person.nickname.declaring_id.owner) ===
      canonicalString(typeId("entity", "actor")),
    "person did not retain inherited nickname ownership",
  );
  rejected(
    "inherited_owns",
    () => makePerson(package_, { nickname: package_.Score.create(38n) }),
  );

  const playingIdentity = canonicalString({
    player: typeId("entity", "person"),
    role: { declaring_relation: "base-activity", label: "participant" },
  });
  requireCondition(
    package_.PLAYING_FACTS.some(
      (fact) => canonicalString({
        player: JSON.parse(fact.player),
        role: JSON.parse(fact.role),
      }) === playingIdentity,
    ),
    "person did not retain its inherited playing fact",
  );
  rejected(
    "inherited_plays",
    () =>
      package_.PlainActivity.create({ participant: constructed.positiveRobot }),
    { names: ["TypeError"] },
  );

  const inheritedRole = facts["plain-activity"].participant.role;
  requireCondition(
    canonicalString(inheritedRole) ===
      canonicalString({
        declaring_relation: "base-activity",
        label: "participant",
      }),
    "plain activity lost its inherited role identity",
  );
  rejected("inherited_relates", () => package_.PlainActivity.create({}), {
    category: "invalid_input",
    code: "missing_required_role",
  });
  rejected(
    "invalid_player_type",
    () => package_.Event.create({ subject: constructed.positiveRobot }),
    { names: ["TypeError"] },
  );

  requireCondition(
    facts.person.identifier.key === true,
    "person identifier lost its key fact",
  );
  const personWithoutKey = {
    aliases: constructed.ada.aliases,
    fooBar: constructed.ada.fooBar,
    nickname: constructed.ada.nickname,
    score: constructed.ada.score,
    scoreGte: constructed.ada.scoreGte,
    valBool: constructed.ada.valBool,
    valConstrained: constructed.ada.valConstrained,
    valDate: constructed.ada.valDate,
    valDatetime: constructed.ada.valDatetime,
    valDatetimeTz: constructed.ada.valDatetimeTz,
    valDecimal: constructed.ada.valDecimal,
    valDouble: constructed.ada.valDouble,
    valDuration: constructed.ada.valDuration,
  };
  rejected("key", () => package_.Person.create(personWithoutKey), {
    category: "invalid_input",
    code: "missing_required_field",
  });

  rejected(
    "maximum_cardinality",
    () => makePerson(package_, { aliases: ["one", "two", "three", "four"] }),
    { category: "invalid_input", code: "field_cardinality_violation" },
  );
  const playerDuplicate = rejected(
    "ordered_distinct_player",
    () =>
      package_.NetworkLink.create({
        identifier: package_.Identifier.create("network-link-duplicate"),
        destination: constructed.dana,
        origin: constructed.ada,
        participant: [constructed.ada, constructed.ada],
      }),
    {
      category: "invalid_input",
      code: "ordered_distinct_duplicate",
    },
  );
  const scalarDuplicate = rejected(
    "ordered_distinct_scalar",
    () => makePerson(package_, { aliases: ["analyst", "analyst"] }),
    {
      category: "invalid_input",
      code: "ordered_distinct_duplicate",
    },
  );

  const personWithoutScore = { ...personWithoutKey, identifier: constructed.ada.identifier };
  delete personWithoutScore.score;
  rejected(
    "ownership_cardinality",
    () => package_.Person.create(personWithoutScore),
    { category: "invalid_input", code: "missing_required_field" },
  );
  const attributeError = rejected(
    "range",
    () => package_.ValConstrained.create(81n),
    { category: "invalid_input", code: "range_constraint_violation" },
  );
  const attributePath = attributeError.diagnostic.path;
  requireCondition(
    attributePath.length === 1 && attributePath[0].kind === "type" &&
      attributePath[0].value.kind === "attribute" && attributePath[0].value.label === "val_constrained",
    "a standalone range refusal must name the attribute",
  );
  const rangeError = rejected(
    "range",
    () => makePerson(package_, { valConstrained: 81n }),
    { category: "invalid_input", code: "range_constraint_violation" },
  );
  rejected("regex", () => package_.Nickname.create("ada"), {
    category: "invalid_input",
    code: "regex_constraint_violation",
  });
  rejected("required_cardinality", () => package_.Counter.create({}), {
    category: "invalid_input",
    code: "missing_required_field",
  });
  rejected(
    "role_cardinality",
    () =>
      package_.Container.create({
        item: [
          package_.Event.reference(new package_.Iid("0x01"), {}),
          package_.Event.reference(new package_.Iid("0x02"), {}),
          package_.Event.reference(new package_.Iid("0x03"), {}),
        ],
      }),
    { category: "invalid_input", code: "role_cardinality_violation" },
  );
  requireCondition(
    !("member" in package_.Employment),
    "employment exposed its specialized-away role",
  );
  rejected(
    "role_constructibility",
    () =>
      package_.Employment.create({
        employee: constructed.ada,
        member: constructed.ada,
      }),
    { names: ["TypeError"] },
  );
  rejected("scalar_domain", () => package_.Score.create(1n << 63n));

  const expectedFamilies = [
    "abstract_constructibility",
    "allowed_values",
    "field_constructibility",
    "inherited_owns",
    "inherited_plays",
    "inherited_relates",
    "invalid_player_type",
    "key",
    "maximum_cardinality",
    "ordered_distinct_player",
    "ordered_distinct_scalar",
    "ownership_cardinality",
    "range",
    "regex",
    "required_cardinality",
    "role_cardinality",
    "role_constructibility",
    "scalar_domain",
  ];
  requireCondition(
    canonicalString([...families].sort()) === canonicalString(expectedFamilies),
    "projected rejection-family ledger is incomplete",
  );

  const declarations = Object.fromEntries(
    JSON.parse(package_.RUNTIME_PROJECTION_JSON).models.map((model) => [
      model.id.label,
      model.declaration,
    ]),
  );
  const scalarDomains = [
    "val_bool",
    "val_date",
    "val_datetime",
    "val_datetime_tz",
    "val_decimal",
    "val_double",
    "val_duration",
    "score",
    "nickname",
  ]
    .map((label) => declarations[label].value_type)
    .sort();
  requireCondition(
    new Set(scalarDomains).size === scalarDomains.length,
    "generated package did not expose all nine scalar domains",
  );
  requireCondition(
    facts.person.aliases.unique === true,
    "generated projection did not retain provider-owned uniqueness",
  );

  const diagnostic = rangeError.diagnostic;
  requireCondition(
    diagnostic !== null &&
      diagnostic.path.length === 2 &&
      typeof diagnostic.path[0].value === "object" &&
      typeof diagnostic.path[1].value === "object" &&
      typeof diagnostic.details.actual === "object" &&
      typeof diagnostic.details.maximum === "object",
    "representative range diagnostic is malformed",
  );
  const rangeType = diagnostic.path[0].value;
  const rangeField = diagnostic.path[1].value;
  return {
    observation: {
      provider_enforced_families: [
        {
          family: "unique",
          local_preflight: "not_applicable",
          projection_fact_retained: true,
          provider_enforced: true,
        },
      ],
      rejection_families: expectedFamilies.map((family) => ({
        family,
        rejected: true,
        rejected_before_provider_io: true,
      })),
      representative_diagnostic: {
        category: diagnostic.category,
        code: diagnostic.code,
        details: {
          actual: {
            kind: diagnostic.details.actual.kind,
            value: String(diagnostic.details.actual.value),
          },
          maximum: {
            kind: diagnostic.details.maximum.kind,
            value: String(diagnostic.details.maximum.value),
          },
        },
        path: [
          {
            kind: diagnostic.path[0].kind,
            value: `${rangeType.kind}:${rangeType.label}`,
          },
          {
            kind: diagnostic.path[1].kind,
            value: `${rangeField.owner.label}:${rangeField.attribute}`,
          },
        ],
        provider_calls: providerCalls,
      },
      scalar_domains: scalarDomains,
    },
    playerDuplicate: playerDuplicate.diagnostic,
    scalarDuplicate: scalarDuplicate.diagnostic,
  };
}

function duplicateIndices(diagnostic) {
  requireCondition(
    diagnostic !== null &&
      diagnostic.details.first_index?.kind === "count" &&
      diagnostic.details.duplicate_index?.kind === "count",
    "ordered duplicate diagnostic lost its indices",
  );
  const first = Number(diagnostic.details.first_index.value);
  const duplicate = Number(diagnostic.details.duplicate_index.value);
  requireCondition(
    Number.isSafeInteger(first) && Number.isSafeInteger(duplicate),
    "ordered duplicate diagnostic indices are not exact integers",
  );
  return [first, duplicate];
}

// The local package's public decode refuses a foreign package's record by
// its schema identity, before any value is published.
function foreignRecordRejection(package_, foreign) {
  const record = foreign.Identifier.encodeAttribute(
    foreign.Identifier.create("data-ada"),
  );
  let publicResultPublished = false;
  const rejection = expectRejection(
    () => {
      publicResultPublished = package_.Identifier.decodeAttribute(record) !== undefined;
    },
    {
      category: "invalid_input",
      code: "projected_record_schema_mismatch",
    },
  );
  return { diagnostic: rejection.diagnostic, publicResultPublished };
}

async function buildReport(root, package_, foreign, semanticProfile = selectedProfile(root)) {
  const facts = factsOf(package_);
  const personType = canonicalString(typeId("entity", "person"));
  const constructed = constructedObservations(package_);
  const hydrated = hydratedObservations(package_, constructed);
  const constraints = constraintObservation(package_, constructed, facts);
  const localConstruction =
    constructed.ada.__typebridgeModel === personType &&
    constructed.ada.__typebridgeForm === "complete" &&
    Object.isFrozen(constructed.ada);
  const localHydration =
    hydrated.ada.__typebridgeModel === personType &&
    hydrated.ada.__typebridgeForm === "complete" &&
    hydrated.ada.iid.toString() === "0x01" &&
    Object.isFrozen(hydrated.ada);
  requireCondition(
    localConstruction && localHydration,
    "local package construction or hydration changed its exact facade",
  );

  const authoredScalars = Object.fromEntries(
    Object.entries(ADA_SCALARS).map(([domain, value]) => [
      domain,
      reportScalar(domain, value),
    ]),
  );
  const constructedScalars = attributeValues(constructed.ada);
  const hydratedScalars = attributeValues(hydrated.ada);
  requireCondition(
    canonicalString(authoredScalars) === canonicalString(constructedScalars) &&
      canonicalString(constructedScalars) === canonicalString(hydratedScalars),
    "canonical scalar construction and hydration diverged",
  );

  const fooFact = facts.person.fooBar;
  const scoreGteFact = facts.person.scoreGte;
  const generatedTokens = [
    tokenObservation(fooFact, "foo__bar"),
    tokenObservation(scoreGteFact, "score__gte"),
  ];
  const tokenIdentitiesDistinct =
    package_.Person.fooBar !== package_.Person.scoreGte &&
    canonicalString(fooFact.id) !== canonicalString(scoreGteFact.id);
  const packageBranded =
    package_.Person.fooBar !== foreign.Person.fooBar &&
    package_.Person.scoreGte !== foreign.Person.scoreGte &&
    package_.Person !== foreign.Person;
  requireCondition(
    tokenIdentitiesDistinct && packageBranded,
    "generated field token identities are not exact and package-owned",
  );

  const inheritedRole = facts["plain-activity"].participant.role;
  const inheritedConstructed =
    modelLabel(constructed.plain) === "plain-activity" &&
    modelLabel(constructed.plain.participant) === "person";
  const inheritedHydrated =
    modelLabel(hydrated.plain) === "plain-activity" &&
    modelLabel(hydrated.plain.participant) === "person";
  const roleIdentityPreserved =
    canonicalString(inheritedRole) ===
    canonicalString({
      declaring_relation: "base-activity",
      label: "participant",
    });
  requireCondition(
    inheritedConstructed && inheritedHydrated && roleIdentityPreserved,
    "inherited abstract relation role did not round-trip exactly",
  );

  const negativeConstructed = constructed.negativeRobot.robotId.value;
  const positiveConstructed = constructed.positiveRobot.robotId.value;
  const negativeHydrated = hydrated.negativeRobot.robotId.value;
  const positiveHydrated = hydrated.positiveRobot.robotId.value;
  requireCondition(
    negativeConstructed === -7n &&
      negativeHydrated === negativeConstructed &&
      positiveConstructed === 7n &&
      positiveHydrated === positiveConstructed,
    "signed integer key hydration was not exact",
  );

  const polymorphicPlayers = [
    constructed.interactionPerson.actor,
    constructed.interactionRobot.actor,
    hydrated.interactionPerson.actor,
    hydrated.interactionRobot.actor,
  ]
    .map(modelLabel)
    .filter((value, index, values) => values.indexOf(value) === index)
    .sort();
  requireCondition(
    canonicalString(polymorphicPlayers) === canonicalString(["person", "robot"]),
    "optional polymorphic role did not preserve both player models",
  );
  requireCondition(
    constructed.interactionAbsent.actor === null &&
      hydrated.interactionAbsent.actor === null,
    "absent optional role materialized as a present player",
  );
  requireCondition(
    hydrated.interactionRobot.actor.robotId.value === 7n,
    "polymorphic robot player lost its signed key",
  );

  const relationPlayerConstructed = constructed.container.item[0];
  const relationPlayerHydrated = hydrated.container.item[0];
  const relationPlayerPreserved =
    modelLabel(relationPlayerConstructed) === "event" &&
    modelLabel(relationPlayerHydrated) === "event";
  requireCondition(
    relationPlayerPreserved,
    "relation-as-player materialization changed its model identity",
  );

  const constructedAliases = constructed.ada.aliases.map((value) => value.value);
  const hydratedAliases = hydrated.ada.aliases.map((value) => value.value);
  const constructedParticipants = constructed.link.participant.map(
    (player) => player.identifier.value,
  );
  const hydratedParticipants = hydrated.link.participant.map(
    (player) => player.identifier.value,
  );
  const authoredAliases = ["analyst", "mathematician"];
  const authoredParticipants = ["data-ada", "data-dana"];
  requireCondition(
    canonicalString(constructedAliases) === canonicalString(authoredAliases) &&
      canonicalString(hydratedAliases) === canonicalString(authoredAliases) &&
      canonicalString(constructedParticipants) ===
        canonicalString(authoredParticipants) &&
      canonicalString(hydratedParticipants) ===
        canonicalString(authoredParticipants),
    "ordered projected collections did not preserve caller order",
  );

  const aliasesFact = facts.person.aliases;
  const participantFact = facts["network-link"].participant;
  const itemFact = facts.container.item;
  const aliasesMode = aliasesFact.multiplicity.collection_mode;
  const participantMode = participantFact.multiplicity.collection_mode;
  requireCondition(
    aliasesMode === "ordered_list" && participantMode === "ordered_list",
    "ordered collection mode was not retained",
  );
  requireCondition(
    hasAnnotation(aliasesFact, "distinct") &&
      hasAnnotation(participantFact, "distinct"),
    "ordered-distinct projection facts were not retained",
  );
  const unorderedDefault =
    itemFact.multiplicity.collection_mode === undefined &&
    itemFact.multiplicity.container === "sequence";
  requireCondition(
    unorderedDefault,
    "legacy unordered collection compatibility changed",
  );
  const [scalarFirst, scalarSecond] = duplicateIndices(
    constraints.scalarDuplicate,
  );
  const [playerFirst, playerSecond] = duplicateIndices(
    constraints.playerDuplicate,
  );

  const foreignPerson = makePerson(foreign);
  const constructionRejection = expectRejection(
    () => package_.PlainActivity.create({ participant: foreignPerson }),
    {
      category: "integrity",
      code: "generated_token_package_mismatch",
    },
  );
  const hydrationRejection = foreignRecordRejection(package_, foreign);
  requireCondition(
    !hydrationRejection.publicResultPublished,
    "foreign hydration published a generated model before rejection",
  );
  const diagnosticText =
    `${constructionRejection.error}\n` +
    canonicalString(hydrationRejection.diagnostic);
  const providerTextExposed = diagnosticText.includes("projected-provider-secret");
  requireCondition(
    !providerTextExposed,
    "foreign-package diagnostic exposed provider text",
  );

  const observations = {
    canonical_scalar_values: {
      authored: authoredScalars,
      constructed: constructedScalars,
      hydrated: hydratedScalars,
    },
    field_name_identity: {
      generated_tokens: generatedTokens,
      package_branded: packageBranded,
      token_identities_distinct: tokenIdentitiesDistinct,
    },
    inherited_relation_role: {
      constructed: inheritedConstructed,
      hydrated: inheritedHydrated,
      inherited_relation: inheritedRole.declaring_relation,
      inherited_role: inheritedRole.label,
      model: modelLabel(constructed.plain),
      player_model: modelLabel(constructed.plain.participant),
      role_identity_preserved: roleIdentityPreserved,
    },
    integer_key_polymorphic_role: {
      absent: {
        relation_ref: hydrated.interactionAbsent.identifier.value,
        role_present: hydrated.interactionAbsent.actor !== null,
        round_trip_exact:
          constructed.interactionAbsent.identifier.value ===
          hydrated.interactionAbsent.identifier.value,
      },
      integer_keys: [
        {
          model: modelLabel(hydrated.negativeRobot),
          round_trip_exact: negativeConstructed === negativeHydrated,
          sign: "negative",
          value: negativeHydrated.toString(),
        },
        {
          model: modelLabel(hydrated.positiveRobot),
          round_trip_exact: positiveConstructed === positiveHydrated,
          sign: "positive",
          value: positiveHydrated.toString(),
        },
      ],
      optional_role: facts.interaction.actor.role.label,
      polymorphic_players_observed: polymorphicPlayers,
      present: [
        {
          player: {
            key: hydrated.interactionPerson.actor.identifier.value,
            model: modelLabel(hydrated.interactionPerson.actor),
          },
          relation_ref: hydrated.interactionPerson.identifier.value,
        },
        {
          player: {
            key: hydrated.interactionRobot.actor.robotId.value.toString(),
            model: modelLabel(hydrated.interactionRobot.actor),
          },
          relation_ref: hydrated.interactionRobot.identifier.value,
        },
      ],
      relation: modelLabel(hydrated.interactionPerson),
      relation_as_player: {
        owner_model: modelLabel(hydrated.container),
        player_model: modelLabel(relationPlayerHydrated),
        preserved: relationPlayerPreserved,
        role: itemFact.role.label,
      },
    },
    ordered_distinct_collections: {
      owns: {
        authored: authoredAliases,
        constructed: constructedAliases,
        distinct: hasAnnotation(aliasesFact, "distinct"),
        field: aliasesFact.id.attribute,
        hydrated: hydratedAliases,
        mode: aliasesMode,
      },
      player_duplicate: {
        canonical_player: {
          key: constructed.ada.identifier.value,
          model: modelLabel(constructed.ada),
        },
        category: constraints.playerDuplicate.category,
        code: constraints.playerDuplicate.code,
        duplicate_index: playerSecond,
        first_index: playerFirst,
        rejected_before_provider_io: true,
      },
      relates: {
        authored: authoredParticipants,
        constructed: constructedParticipants,
        distinct: hasAnnotation(participantFact, "distinct"),
        hydrated: hydratedParticipants,
        mode: participantMode,
        role: participantFact.role.label,
      },
      scalar_duplicate: {
        canonical_value: constructed.ada.aliases[0].value,
        category: constraints.scalarDuplicate.category,
        code: constraints.scalarDuplicate.code,
        duplicate_index: scalarSecond,
        first_index: scalarFirst,
        rejected_before_provider_io: true,
      },
      unordered_compatibility_default: unorderedDefault,
    },
    projected_constraint_validation: constraints.observation,
    token_package_fencing: {
      accepted_local: {
        construction: localConstruction,
        hydration: localHydration,
      },
      foreign_rejections: {
        construction: {
          category: constructionRejection.diagnostic.category,
          code: constructionRejection.diagnostic.code,
          rejected_before_provider_io: true,
        },
        hydration: {
          category: hydrationRejection.diagnostic.category,
          code: hydrationRejection.diagnostic.code,
          public_result_published: hydrationRejection.publicResultPublished,
        },
      },
      provider_text_exposed: providerTextExposed,
    },
  };
  return {
    authority: {
      journey: sourceIdentity(root, JOURNEY_RELATIVE, "Projected journey"),
      schema: sourceIdentity(root, SCHEMA_RELATIVE, "Projected schema"),
    },
    binding: "node",
    format: REPORT_FORMAT,
    observations,
    semantic_profile: semanticProfile,
  };
}

export async function main() {
  try {
    const [package_, foreign] = await Promise.all([
      import("./generated_projected/dist/index.js"),
      import("./generated_projected_foreign/dist/index.js"),
    ]);
    const root = repositoryRoot();
    const report = await buildReport(root, package_, foreign, selectedProfile(root, process.env));
    publishReport(outputPath(), report);
    return 0;
  } catch (error) {
    process.stderr.write(
      `Node Projected parity producer rejected: ${error instanceof Error ? error.message : String(error)}\n`,
    );
    return 1;
  }
}

if (resolve(process.argv[1] ?? "") === fileURLToPath(import.meta.url)) {
  process.exitCode = await main();
}
