#!/usr/bin/env node
/** Produce Node's Projected live-subset report on one exact models matrix server. */

import crypto from "node:crypto";
import {
  closeSync,
  constants,
  fstatSync,
  lstatSync,
  openSync,
  readFileSync,
  readSync,
} from "node:fs";
import { createRequire } from "node:module";
import { basename, isAbsolute, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import {
  ProducerError,
  canonicalString,
  expectedServerVersion,
  publishReport,
  realDirectory,
  requireCondition,
  validateOutputTarget,
} from "./live_support.mjs";
export {
  ProducerError,
  MAX_REPORT_BYTES,
  canonicalBytes,
  publishReport,
} from "./live_support.mjs";

export const REPORT_FORMAT = "typebridge.projected-live-report/v1";
export const SEMANTIC_PROFILE = "typedb-3.13.6/v1";
export const SEMANTIC_SCHEMA_FINGERPRINT = Object.freeze({
  algorithm: "sha256",
  canonicalization: "typebridge.schema-canonical-json/v1",
  digest: "c12a59e1ac1ec08936b71338453108f553a26d007ece4d5efb765c223e0995e3",
  domain: "typebridge.schema.semantic",
  semantic_profile: SEMANTIC_PROFILE,
});
export const PROJECTION_FINGERPRINT = Object.freeze({
  algorithm: "sha256",
  canonicalization: "typebridge.binding-projection/v1",
  digest: "4136e0a35e29c0f6089309a936270b36a21c69f5a52532c46a289356f089c356",
  domain: "typebridge.binding.projection",
  semantic_profile: SEMANTIC_PROFILE,
});
// `SEMANTIC_PROFILE` and the two fingerprints above are the models catalog's own
// identity. A run reports the models profile-matrix entry it selects instead.
export const SEMANTIC_PROFILE_ENV = "TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE";
export const PROFILE_MATRIX_RELATIVE =
  "tests/contracts/sdk_conformance/models/profiles.json";
const MODULE_REPOSITORY_ROOT = fileURLToPath(new URL("../../../../../", import.meta.url));

/**
 * Select the models profile-matrix entry a run reports: the profile named by
 * `TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE`, else the catalog's own profile
 * (mirrors `scripts/ci/sdk_profile_matrix.py` `requested`).
 */
export function profileIdentity(root = MODULE_REPOSITORY_ROOT, environment = {}) {
  const profile = environment[SEMANTIC_PROFILE_ENV] || SEMANTIC_PROFILE;
  let matrix;
  try {
    matrix = JSON.parse(readFileSync(resolve(root, PROFILE_MATRIX_RELATIVE), "utf8"));
  } catch (error) {
    throw new ProducerError(
      "invalid_profile_matrix",
      "models profile matrix is unreadable",
      { cause: error },
    );
  }
  const profiles = matrix?.suite === "models" ? matrix.profiles : undefined;
  const entry =
    profiles !== null && typeof profiles === "object" && Object.hasOwn(profiles, profile)
      ? profiles[profile]
      : undefined;
  const fingerprints = entry?.expected_fingerprints;
  requireCondition(
    typeof entry?.live_server_version === "string" &&
      fingerprints?.semantic?.semantic_profile === profile &&
      fingerprints?.projections?.node?.semantic_profile === profile,
    "semantic_profile_mismatch",
    `models has no profile-matrix entry for ${JSON.stringify(profile)}`,
  );
  return Object.freeze({
    semanticProfile: profile,
    liveServerVersion: expectedServerVersion(profile, entry.live_server_version, environment),
    semantic: fingerprints.semantic,
    projection: fingerprints.projections.node,
  });
}

/** The models catalog's own matrix entry; the default of offline seams. */
export function catalogIdentity() {
  return profileIdentity(MODULE_REPOSITORY_ROOT, {});
}

export const OUTPUT_ENV = "TYPE_BRIDGE_PROJECTED_LIVE_REPORT";
export const ADDRESS_ENV = "TYPE_BRIDGE_PROJECTED_LIVE_ADDRESS";
export const DATABASE_ENV = "TYPE_BRIDGE_PROJECTED_LIVE_DATABASE";
export const HTTP_PORT_ENV = "TYPE_BRIDGE_PROJECTED_LIVE_HTTP_PORT";
export const PACKAGE_ROOT_ENV = "TYPE_BRIDGE_PROJECTED_NODE_PACKAGE_ROOT";
export const REPOSITORY_ROOT_ENV = "TYPE_BRIDGE_PROJECTED_REPOSITORY_ROOT";
export const MAX_AUTHORITY_BYTES = 1024 * 1024;

export const SOURCE_PATHS = Object.freeze({
  schema: "tests/contracts/sdk_conformance/models/schema.yaml",
  journey: "tests/contracts/sdk_conformance/models/journey.json",
  provider:
    "tests/contracts/sdk_conformance/models/provider.tql",
});
export const SOURCE_SHA256 = Object.freeze({
  schema: "74b9161e3d8fd70a1f22c3a8b7fc70a823b18cb07973064e2e10ce0940f76f1f",
  journey: "e58da433dedfd46f6e76fa7f5ad3f8d090637242acc781afbdfbaff4c356c86f",
  provider: "af61aaece22d666e19d2c1357f8ebc39b8cbcf4bff7b98a19a56daf171a1faba",
});
export const OBSERVATION_REFS = Object.freeze([
  "canonical_scalar_values",
  "cleanup",
  "inherited_plain_activity_role_lifecycle",
  "integer_key_polymorphic_optional_role",
  "relation_as_player",
]);

const LIVE_REFS = new Set([
  "container-event",
  "data-ada",
  "data-dana",
  "event-ada",
  "interaction-absent",
  "interaction-person",
  "interaction-robot",
  "plain-activity-ada",
  "robot-7",
  "robot-negative-7",
]);
const SCALAR_FIELDS = Object.freeze({
  boolean: "valBool",
  date: "valDate",
  datetime: "valDatetime",
  datetime_tz: "valDatetimeTz",
  decimal: "valDecimal",
  double: "valDouble",
  duration: "valDuration",
  long: "score",
  string: "nickname",
});
const EXPECTED_MODEL_TYPES = Object.freeze({
  Container: '{"kind":"relation","label":"container"}',
  Event: '{"kind":"relation","label":"event"}',
  Interaction: '{"kind":"relation","label":"interaction"}',
  Person: '{"kind":"entity","label":"person"}',
  PlainActivity: '{"kind":"relation","label":"plain-activity"}',
  Robot: '{"kind":"entity","label":"robot"}',
});

function boundedRegularBytes(path, label) {
  let metadata;
  try {
    metadata = lstatSync(path);
  } catch (error) {
    throw new ProducerError(
      "invalid_authority",
      `${label} cannot be inspected`,
      { cause: error },
    );
  }
  if (metadata.isSymbolicLink() || !metadata.isFile()) {
    throw new ProducerError(
      "invalid_authority",
      `${label} must be a regular non-symlink file`,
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
    throw new ProducerError(
      "invalid_authority",
      `${label} cannot be read`,
      { cause: error },
    );
  } finally {
    if (descriptor !== undefined) closeSync(descriptor);
  }
}

export function sourceAuthority(root) {
  const authority = {};
  const sources = {};
  for (const label of ["schema", "journey", "provider"]) {
    const relative = SOURCE_PATHS[label];
    const bytes = boundedRegularBytes(
      resolve(root, relative),
      `Projected ${label}`,
    );
    const digest = crypto.createHash("sha256").update(bytes).digest("hex");
    if (digest !== SOURCE_SHA256[label]) {
      throw new ProducerError(
        "authority_hash_mismatch",
        `Projected ${label} is not the frozen exact authority`,
      );
    }
    authority[label] = { path: relative, sha256: digest };
    sources[label] = bytes;
  }
  return { authority, sources };
}

function requiredEnvironment(name, environment) {
  const value = environment[name];
  if (typeof value !== "string" || value.length === 0) {
    throw new ProducerError(
      "missing_environment",
      `${name} must be set and non-empty`,
    );
  }
  const encoded = Buffer.from(value, "utf8");
  if (
    encoded.toString("utf8") !== value ||
    encoded.length > 4096 ||
    [...value].some((character) => character.codePointAt(0) < 32)
  ) {
    throw new ProducerError(
      "invalid_environment",
      `${name} is not a bounded UTF-8 text value`,
    );
  }
  return value;
}

export function httpPort(environment = process.env) {
  const value = requiredEnvironment(HTTP_PORT_ENV, environment);
  if (!/^[0-9]+$/.test(value)) {
    throw new ProducerError(
      "invalid_http_port",
      `${HTTP_PORT_ENV} must be an ASCII integer`,
    );
  }
  const port = Number(value);
  if (!Number.isSafeInteger(port) || port < 1 || port > 65_535) {
    throw new ProducerError(
      "invalid_http_port",
      `${HTTP_PORT_ENV} must be in 1..65535`,
    );
  }
  return port;
}

export function outputPath(environment = process.env) {
  const value = requiredEnvironment(OUTPUT_ENV, environment);
  if (!isAbsolute(value) || ["", ".", ".."].includes(basename(value))) {
    throw new ProducerError(
      "invalid_output_path",
      "report path must be an absolute file path",
    );
  }
  validateOutputTarget(value);
  return value;
}

function packageObject(value, label) {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new ProducerError(
      "generated_package_identity",
      `${label} is malformed`,
    );
  }
  return value;
}

export function validateGeneratedPackage(package_, identity = catalogIdentity()) {
  let semantic;
  let runtimeProjection;
  try {
    semantic = JSON.parse(package_.SEMANTIC_SCHEMA_FINGERPRINT_JSON);
    runtimeProjection = JSON.parse(package_.RUNTIME_PROJECTION_JSON);
  } catch (error) {
    throw new ProducerError(
      "generated_package_identity",
      "generated package has no parseable projection identity",
      { cause: error },
    );
  }
  packageObject(semantic, "generated semantic fingerprint");
  packageObject(runtimeProjection, "generated runtime projection");
  let identityMatches = false;
  try {
    identityMatches =
      canonicalString(semantic) === canonicalString(identity.semantic) &&
      canonicalString(runtimeProjection.semantic_fingerprint) ===
        canonicalString(identity.semantic) &&
      canonicalString(JSON.parse(package_.PROJECTION_FINGERPRINT_JSON)) ===
        canonicalString(identity.projection) &&
      canonicalString(runtimeProjection.projection_fingerprint) ===
        canonicalString(identity.projection) &&
      runtimeProjection.target === "typescript";
  } catch {
    identityMatches = false;
  }
  if (!identityMatches) {
    throw new ProducerError(
      "generated_package_identity",
      "generated package is not the frozen Models schema projection",
    );
  }
  const declared = new Map(
    (runtimeProjection.models ?? []).map((model) => [
      model.target_name,
      canonicalString(model.id),
    ]),
  );
  for (const [name, typeKey] of Object.entries(EXPECTED_MODEL_TYPES)) {
    const model = package_[name];
    if (
      model === null ||
      typeof model !== "object" ||
      declared.get(name) !== typeKey ||
      typeof model.insert !== "function" ||
      typeof model.where !== "function"
    ) {
      throw new ProducerError(
        "generated_package_identity",
        `generated ${name} token does not match Models`,
      );
    }
  }
}

function regularPackagePath(path, label, directory) {
  let metadata;
  try {
    metadata = lstatSync(path);
  } catch (error) {
    throw new ProducerError(
      "generated_package_import",
      `${label} is absent`,
      { cause: error },
    );
  }
  const correctKind = directory ? metadata.isDirectory() : metadata.isFile();
  if (metadata.isSymbolicLink() || !correctKind) {
    throw new ProducerError(
      "generated_package_import",
      `${label} must be a real filesystem object`,
    );
  }
}

export async function loadGeneratedPackage(packageRoot, identity = catalogIdentity()) {
  const generatedRoot = resolve(packageRoot, "generated_projected");
  const manifest = resolve(generatedRoot, "package.json");
  const entry = resolve(generatedRoot, "dist/index.js");
  regularPackagePath(generatedRoot, "generated package", true);
  regularPackagePath(manifest, "generated package manifest", false);
  regularPackagePath(entry, "generated package entry", false);
  let package_;
  let runtime;
  try {
    package_ = await import(pathToFileURL(entry).href);
    const require = createRequire(manifest);
    runtime = require("@type-bridge/node");
  } catch (error) {
    throw new ProducerError(
      "generated_package_import",
      "generated Node package or its public runtime cannot be imported",
      { cause: error },
    );
  }
  validateGeneratedPackage(package_, identity);
  if (
    runtime === null ||
    typeof runtime !== "object" ||
    typeof runtime.Database?.connect !== "function"
  ) {
    throw new ProducerError(
      "generated_package_import",
      "@type-bridge/node has no public Database connection facade",
    );
  }
  return { package_, runtime };
}

function versionEndpoint(address, port) {
  let parsed;
  try {
    parsed = new URL(address.includes("://") ? address : `http://${address}`);
  } catch (error) {
    throw new ProducerError(
      "invalid_address",
      `${ADDRESS_ENV} cannot be used for the HTTP version probe`,
      { cause: error },
    );
  }
  if (
    parsed.hostname.length === 0 ||
    parsed.username.length !== 0 ||
    parsed.password.length !== 0 ||
    (parsed.pathname !== "" && parsed.pathname !== "/") ||
    parsed.search.length !== 0 ||
    parsed.hash.length !== 0
  ) {
    throw new ProducerError(
      "invalid_address",
      `${ADDRESS_ENV} is not a bare TypeDB host and port`,
    );
  }
  const host = parsed.hostname.includes(":")
    ? `[${parsed.hostname.replace(/^\[|\]$/g, "")}]`
    : parsed.hostname;
  return `http://${host}:${port}/v1/version`;
}

export async function detectServerVersion(
  address,
  port,
  fetchImplementation = fetch,
) {
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), 30_000);
  try {
    const response = await fetchImplementation(versionEndpoint(address, port), {
      redirect: "error",
      signal: controller.signal,
    });
    if (response.status !== 200 || response.body === null) {
      throw new ProducerError(
        "server_version_probe_failed",
        "TypeDB HTTP version probe returned an invalid response",
      );
    }
    const reader = response.body.getReader();
    const chunks = [];
    let length = 0;
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      length += value.byteLength;
      if (length > 4096) {
        await reader.cancel();
        throw new ProducerError(
          "server_version_probe_failed",
          "TypeDB HTTP version probe exceeded its response limit",
        );
      }
      chunks.push(Buffer.from(value));
    }
    if (length === 0) {
      throw new ProducerError(
        "server_version_probe_failed",
        "TypeDB HTTP version probe returned an empty response",
      );
    }
    let document;
    try {
      const text = new TextDecoder("utf-8", { fatal: true }).decode(
        Buffer.concat(chunks, length),
      );
      document = JSON.parse(text);
    } catch (error) {
      throw new ProducerError(
        "server_version_probe_failed",
        "TypeDB HTTP version probe returned invalid UTF-8 JSON",
        { cause: error },
      );
    }
    if (
      document === null ||
      typeof document !== "object" ||
      Array.isArray(document) ||
      typeof document.version !== "string" ||
      !/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(document.version)
    ) {
      throw new ProducerError(
        "server_version_probe_failed",
        "TypeDB HTTP version probe returned an invalid version",
      );
    }
    return document.version;
  } finally {
    clearTimeout(timeout);
  }
}

function parseJourney(raw) {
  let journey;
  try {
    journey = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(raw));
  } catch (error) {
    throw new ProducerError(
      "invalid_journey",
      "models journey is not valid UTF-8 JSON",
      { cause: error },
    );
  }
  if (
    journey === null ||
    typeof journey !== "object" ||
    Array.isArray(journey) ||
    journey.format !== "typebridge.sdk-models-journey/v1" ||
    journey.fixture_id !== "models" ||
    journey.version !== 3 ||
    journey.semantic_profile !== SEMANTIC_PROFILE
  ) {
    throw new ProducerError(
      "invalid_journey",
      "models journey identity drifted",
    );
  }
  const groups = journey.records;
  if (groups === null || typeof groups !== "object" || Array.isArray(groups)) {
    throw new ProducerError("invalid_journey", "models records are malformed");
  }
  const records = new Map();
  const index = (record, group) => {
    if (
      record === null ||
      typeof record !== "object" ||
      Array.isArray(record) ||
      typeof record.ref !== "string" ||
      record.ref.length === 0 ||
      typeof record.model !== "string" ||
      record.model.length === 0 ||
      records.has(record.ref)
    ) {
      throw new ProducerError(
        "invalid_journey",
        `journey record in ${group} is malformed or duplicated`,
      );
    }
    records.set(record.ref, record);
  };
  for (const group of [
    "people",
    "robots",
    "counters",
    "memberships",
    "network_links",
    "interactions",
  ]) {
    if (!Array.isArray(groups[group])) {
      throw new ProducerError(
        "invalid_journey",
        `journey group ${group} is malformed`,
      );
    }
    for (const record of groups[group]) index(record, group);
  }
  for (const group of ["plain_activity", "event", "container"]) {
    index(groups[group], group);
  }
  const createOrder = journey.create_order;
  const cleanupOrder = journey.cleanup_order;
  if (
    !Array.isArray(createOrder) ||
    !Array.isArray(cleanupOrder) ||
    [...createOrder, ...cleanupOrder].some((ref) => typeof ref !== "string") ||
    new Set(createOrder).size !== createOrder.length ||
    createOrder.length !== records.size ||
    createOrder.some((ref) => !records.has(ref)) ||
    canonicalString(cleanupOrder) !== canonicalString([...createOrder].reverse()) ||
    [...LIVE_REFS].some((ref) => !records.has(ref))
  ) {
    throw new ProducerError(
      "invalid_journey",
      "journey operation order is not exact",
    );
  }
  return { records, createOrder, cleanupOrder };
}

function record(records, ref, model) {
  const value = records.get(ref);
  if (value === undefined || value.model !== model) {
    throw new ProducerError(
      "invalid_journey",
      `journey record ${ref} is absent or changed`,
    );
  }
  return value;
}

function fields(recordValue, label) {
  const value = recordValue.fields;
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new ProducerError("invalid_journey", `${label} fields are malformed`);
  }
  return value;
}

function field(fieldValues, name, kind) {
  const value = fieldValues[name];
  const keys = kind === "double" ? ["bits", "kind"] : ["kind", "value"];
  if (
    value === null ||
    typeof value !== "object" ||
    Array.isArray(value) ||
    Object.keys(value).sort().join("\0") !== keys.join("\0") ||
    value.kind !== kind
  ) {
    throw new ProducerError(
      "invalid_journey",
      `field ${name} is not an exact ${kind} value`,
    );
  }
  return value;
}

function primitive(authored) {
  if (authored.kind === "double") {
    if (
      typeof authored.bits !== "string" ||
      !/^[0-9a-f]{16}$/.test(authored.bits)
    ) {
      throw new ProducerError("invalid_journey", "double bits are malformed");
    }
    return Buffer.from(authored.bits, "hex").readDoubleBE(0);
  }
  if (authored.kind === "long") {
    if (typeof authored.value !== "string" || !/^-?[0-9]+$/.test(authored.value)) {
      throw new ProducerError("invalid_journey", "long value is malformed");
    }
    return BigInt(authored.value);
  }
  if (authored.kind === "boolean" && typeof authored.value === "boolean") {
    return authored.value;
  }
  if (
    [
      "date",
      "datetime",
      "datetime_tz",
      "decimal",
      "duration",
      "string",
    ].includes(authored.kind) &&
    typeof authored.value === "string"
  ) {
    if (authored.kind === "date") return new Date(`${authored.value}T00:00:00Z`);
    if (authored.kind === "datetime") return new Date(`${authored.value}Z`);
    if (authored.kind === "datetime_tz") return new Date(authored.value);
    return authored.value;
  }
  throw new ProducerError(
    "invalid_journey",
    `unsupported authored scalar ${String(authored.kind)}`,
  );
}

function attribute(package_, className, authored) {
  const token = package_[className];
  if (typeof token?.create !== "function") {
    throw new ProducerError(
      "generated_package_identity",
      `generated ${className} attribute token is absent`,
    );
  }
  return token.create(primitive(authored));
}

function personValue(package_, recordValue) {
  const value = fields(recordValue, "person");
  if (!Array.isArray(value.aliases)) {
    throw new ProducerError("invalid_journey", "person list field is malformed");
  }
  const input = {
    identifier: attribute(package_, "Identifier", field(value, "identifier", "string")),
    score: attribute(package_, "Score", field(value, "score", "long")),
    valBool: attribute(package_, "ValBool", field(value, "val_bool", "boolean")),
    valConstrained: attribute(
      package_,
      "ValConstrained",
      field(value, "val_constrained", "long"),
    ),
    valDate: attribute(package_, "ValDate", field(value, "val_date", "date")),
    valDatetime: attribute(
      package_,
      "ValDatetime",
      field(value, "val_datetime", "datetime"),
    ),
    valDatetimeTz: attribute(
      package_,
      "ValDatetimeTz",
      field(value, "val_datetime_tz", "datetime_tz"),
    ),
    valDecimal: attribute(
      package_,
      "ValDecimal",
      field(value, "val_decimal", "decimal"),
    ),
    valDouble: attribute(
      package_,
      "ValDouble",
      field(value, "val_double", "double"),
    ),
    valDuration: attribute(
      package_,
      "ValDuration",
      field(value, "val_duration", "duration"),
    ),
  };
  for (const [source, target, className, kind] of [
    ["nickname", "nickname", "Nickname", "string"],
    ["foo__bar", "fooBar", "FooBar", "long"],
    ["score__gte", "scoreGte", "ScoreGte", "long"],
  ]) {
    if (Object.hasOwn(value, source)) {
      input[target] = attribute(package_, className, field(value, source, kind));
    }
  }
  return package_.Person.create(input);
}

function robotValue(package_, recordValue) {
  const value = fields(recordValue, "robot");
  return package_.Robot.create({
    robotId: attribute(package_, "RobotId", field(value, "robot_id", "long")),
    valConstrained: attribute(
      package_,
      "ValConstrained",
      field(value, "val_constrained", "long"),
    ),
  });
}

function modelLabel(value) {
  let identity;
  try {
    identity = JSON.parse(value.__typebridgeModel);
  } catch (error) {
    throw new ProducerError(
      "invalid_hydration",
      "hydrated value has no model identity",
      { cause: error },
    );
  }
  if (
    identity === null ||
    typeof identity !== "object" ||
    typeof identity.label !== "string"
  ) {
    throw new ProducerError(
      "invalid_hydration",
      "hydrated value has no model label",
    );
  }
  return identity.label;
}

function reportScalar(kind, value) {
  if (kind === "double" && typeof value === "number" && Number.isFinite(value)) {
    const bits = Buffer.alloc(8);
    bits.writeDoubleBE(value);
    return { bits: bits.toString("hex"), kind };
  }
  if (kind === "long" && typeof value === "bigint") {
    return { kind, value: value.toString() };
  }
  if (kind === "boolean" && typeof value === "boolean") {
    return { kind, value };
  }
  if (kind === "string" && typeof value === "string") {
    return { kind, value };
  }
  if (
    ["decimal", "duration"].includes(kind) &&
    typeof value === "string"
  ) {
    return { kind, value };
  }
  if (["date", "datetime", "datetime_tz"].includes(kind) && value instanceof Date) {
    const encoded = value.toISOString();
    if (kind === "date" && encoded.endsWith("T00:00:00.000Z")) {
      return { kind, value: encoded.slice(0, 10) };
    }
    if (kind === "datetime") {
      return { kind, value: encoded.replace(/\.000Z$/, "") };
    }
    if (kind === "datetime_tz") {
      return { kind, value: encoded.replace(/\.000Z$/, "Z") };
    }
  }
  throw new ProducerError(
    "invalid_hydration",
    `hydrated ${kind} scalar has the wrong type`,
  );
}

function canonicalScalars(person) {
  if (person.__typebridgeModel !== EXPECTED_MODEL_TYPES.Person) {
    throw new ProducerError("invalid_hydration", "Ada did not hydrate as Person");
  }
  const hydrated = Object.fromEntries(
    Object.entries(SCALAR_FIELDS).map(([kind, property]) => [
      kind,
      reportScalar(kind, person[property].value),
    ]),
  );
  return { hydrated, model: modelLabel(person), ref: "data-ada" };
}

/** A member's projection fact, as the package's runtime projection states it. */
function fact(package_, model, member) {
  const entry = JSON.parse(package_.RUNTIME_PROJECTION_JSON).models.find(
    (candidate) => candidate.target_name === model,
  );
  const tokens = entry?.query_tokens;
  const found = [...(tokens?.fields ?? []), ...(tokens?.roles ?? [])].find(
    (token) => token.target_name === member,
  );
  if (found === undefined) {
    throw new ProducerError(
      "invalid_projection",
      `${model}.${member} has no projection fact`,
    );
  }
  return found;
}

function actorIdentity(actor) {
  if (actor === null) return null;
  const model = modelLabel(actor);
  if (actor.__typebridgeModel === EXPECTED_MODEL_TYPES.Person) {
    return { key: actor.identifier.value, model };
  }
  if (actor.__typebridgeModel === EXPECTED_MODEL_TYPES.Robot) {
    return { key: actor.robotId.value.toString(), model };
  }
  throw new ProducerError(
    "invalid_hydration",
    "Interaction actor has an unknown model",
  );
}

function byIid(model, iid) {
  return model.where(model.iid.eq(iid));
}

async function insertOne(package_, database, ref, model, statement, created, actualOrder) {
  const inserted = await database.write(statement.one());
  if (
    inserted === null ||
    typeof inserted !== "object" ||
    !(inserted.iid instanceof package_.Iid)
  ) {
    throw new ProducerError(
      "invalid_crud_result",
      `insert did not return an attached generated value for ${ref}`,
    );
  }
  created.set(ref, { model, iid: inserted.iid });
  actualOrder.push(ref);
  const hydrated = await database.read(byIid(model, inserted.iid).first());
  if (hydrated === null) {
    throw new ProducerError(
      "invalid_crud_result",
      `inserted value ${ref} did not hydrate`,
    );
  }
  return hydrated;
}

function countNumber(value, label) {
  if (typeof value !== "bigint" || value < 0n || value > BigInt(Number.MAX_SAFE_INTEGER)) {
    throw new ProducerError("invalid_crud_result", `${label} returned an invalid count`);
  }
  return Number(value);
}

async function cleanupCreated(database, created, cleanupOrder, models) {
  const actualOrder = [];
  const countsAtDelete = new Map();
  const readsAfterDelete = new Map();
  const failures = [];
  for (const ref of cleanupOrder) {
    const entry = created.get(ref);
    if (entry === undefined) continue;
    try {
      await database.write(byIid(entry.model, entry.iid).delete());
      const remained =
        (await database.read(byIid(entry.model, entry.iid).first())) !== null;
      readsAfterDelete.set(ref, remained);
      if (remained) {
        throw new ProducerError(
          "cleanup_failed",
          `deleted value ${ref} remained readable`,
        );
      }
      actualOrder.push(ref);
      countsAtDelete.set(
        ref,
        countNumber(await database.read(entry.model.all().count()), ref),
      );
    } catch (error) {
      failures.push(error);
    }
  }
  const zeroChecks = [];
  for (const model of [...models.keys()].sort()) {
    try {
      const count = countNumber(await database.read(models.get(model).all().count()), model);
      zeroChecks.push({ count_after_cleanup: count, model });
      if (count !== 0) {
        throw new ProducerError(
          "cleanup_failed",
          `model ${model} retained ${count} live values`,
        );
      }
    } catch (error) {
      failures.push(error);
    }
  }
  if (failures.length !== 0) {
    throw new ProducerError(
      "cleanup_failed",
      `${failures.length} generated CRUD cleanup operation(s) failed`,
      { cause: failures[0] },
    );
  }
  return { actualOrder, countsAtDelete, readsAfterDelete, zeroChecks };
}

export async function runJourney(
  package_,
  database,
  records,
  createOrder,
  cleanupOrder,
) {
  const models = new Map([
    ["container", package_.Container],
    ["event", package_.Event],
    ["interaction", package_.Interaction],
    ["person", package_.Person],
    ["plain-activity", package_.PlainActivity],
    ["robot", package_.Robot],
  ]);
  for (const [label, model] of models) {
    if ((await database.read(model.all().count())) !== 0n) {
      throw new ProducerError(
        "database_not_empty",
        `new database contains ${label} values`,
      );
    }
  }

  const created = new Map();
  const actualCreateOrder = [];
  const observations = {};
  let plainReadAfterCreate = false;
  let plainRolePreserved = false;
  let plainParticipant = null;
  let cleanup;
  const insert = (ref, model, statement) =>
    insertOne(package_, database, ref, model, statement, created, actualCreateOrder);
  try {
    const { Container, Event, Interaction, Person, PlainActivity, Robot } = package_;
    const hydratedAda = await insert(
      "data-ada",
      Person,
      Person.insert(personValue(package_, record(records, "data-ada", "person"))),
    );
    const hydratedDana = await insert(
      "data-dana",
      Person,
      Person.insert(personValue(package_, record(records, "data-dana", "person"))),
    );
    observations.canonical_scalar_values = canonicalScalars(hydratedAda);
    const adaPlayer = byIid(Person, hydratedAda.iid);
    const danaPlayer = byIid(Person, hydratedDana.iid);

    const hydratedRobot7 = await insert(
      "robot-7",
      Robot,
      Robot.insert(robotValue(package_, record(records, "robot-7", "robot"))),
    );
    const hydratedRobotNegative7 = await insert(
      "robot-negative-7",
      Robot,
      Robot.insert(robotValue(package_, record(records, "robot-negative-7", "robot"))),
    );

    // A step field takes its host value.
    const interactionIdentifier = (ref) =>
      primitive(
        field(fields(record(records, ref, "interaction"), "Interaction"), "identifier", "string"),
      );
    const interactions = {
      "interaction-robot": Interaction.insert({
        identifier: interactionIdentifier("interaction-robot"),
        actor: byIid(Robot, hydratedRobot7.iid),
        target: adaPlayer,
      }),
      "interaction-absent": Interaction.insert({
        identifier: interactionIdentifier("interaction-absent"),
        target: danaPlayer,
      }),
      "interaction-person": Interaction.insert({
        identifier: interactionIdentifier("interaction-person"),
        actor: adaPlayer,
        target: danaPlayer,
      }),
    };
    const hydratedInteractions = {};
    for (const [ref, statement] of Object.entries(interactions)) {
      hydratedInteractions[ref] = await insert(ref, Interaction, statement);
    }

    const hydratedPlain = await insert(
      "plain-activity-ada",
      PlainActivity,
      PlainActivity.insert({ participant: adaPlayer }),
    );
    const inheritedRole = fact(package_, "PlainActivity", "participant").role;
    plainParticipant = actorIdentity(hydratedPlain.participant);
    plainReadAfterCreate =
      hydratedPlain.__typebridgeModel === EXPECTED_MODEL_TYPES.PlainActivity &&
      hydratedPlain.participant.__typebridgeModel === EXPECTED_MODEL_TYPES.Person &&
      plainParticipant?.key === "data-ada";
    plainRolePreserved =
      inheritedRole.declaring_relation === "base-activity" &&
      inheritedRole.label === "participant";
    if (!plainReadAfterCreate || !plainRolePreserved) {
      throw new ProducerError(
        "invalid_hydration",
        "inherited PlainActivity role drifted",
      );
    }
    // BaseActivity has no instances of its own (its role is abstract);
    // read through it, TypeDB answers the plain activity as itself.
    const asBase = byIid(package_.BaseActivity, hydratedPlain.iid);
    const readAsBase = [
      await database.read(asBase.first()),
      ...(await database.read(asBase)),
    ];
    if (
      readAsBase.length !== 2 ||
      !readAsBase.every(
        (value) =>
          value?.__typebridgeModel === EXPECTED_MODEL_TYPES.PlainActivity &&
          value.iid.equals(hydratedPlain.iid),
      )
    ) {
      throw new ProducerError("invalid_hydration", "BaseActivity read drifted");
    }

    const hydratedEvent = await insert(
      "event-ada",
      Event,
      Event.insert({ subject: adaPlayer }),
    );
    const hydratedContainer = await insert(
      "container-event",
      Container,
      Container.insert({ item: byIid(Event, hydratedEvent.iid) }),
    );
    const relationPlayer = hydratedContainer.item[0];
    const relationPlayerPreserved =
      hydratedContainer.__typebridgeModel === EXPECTED_MODEL_TYPES.Container &&
      hydratedContainer.item.length === 1 &&
      relationPlayer?.__typebridgeModel === EXPECTED_MODEL_TYPES.Event &&
      relationPlayer.__typebridgeForm === "reference" &&
      relationPlayer.iid.equals(hydratedEvent.iid);
    if (!relationPlayerPreserved) {
      throw new ProducerError(
        "invalid_hydration",
        "Event-as-Container player drifted",
      );
    }
    observations.relation_as_player = {
      owner: { model: modelLabel(hydratedContainer), ref: "container-event" },
      player: { model: modelLabel(relationPlayer), ref: "event-ada" },
      preserved: relationPlayerPreserved,
      role: fact(package_, "Container", "item").role.label,
    };

    const expectedLiveCreate = createOrder.filter((ref) => LIVE_REFS.has(ref));
    if (canonicalString(actualCreateOrder) !== canonicalString(expectedLiveCreate)) {
      throw new ProducerError(
        "invalid_operation_order",
        "live creation order drifted",
      );
    }

    const robotValues = [
      ["robot-7", hydratedRobot7],
      ["robot-negative-7", hydratedRobotNegative7],
    ].sort((left, right) =>
      left[1].robotId.value < right[1].robotId.value
        ? -1
        : left[1].robotId.value > right[1].robotId.value
          ? 1
          : 0,
    );
    observations.integer_key_polymorphic_optional_role = {
      integer_keys: robotValues.map(([ref, robot]) => ({
        model: modelLabel(robot),
        ref,
        value: robot.robotId.value.toString(),
      })),
      optional_role: fact(package_, "Interaction", "actor").role.label,
      relation: modelLabel(hydratedInteractions["interaction-person"]),
      states: [
        "interaction-absent",
        "interaction-person",
        "interaction-robot",
      ].map((ref) => ({
        actor: actorIdentity(hydratedInteractions[ref].actor),
        relation_ref: ref,
      })),
    };
  } finally {
    cleanup = await cleanupCreated(
      database,
      created,
      cleanupOrder.filter((ref) => LIVE_REFS.has(ref)),
      models,
    );
  }

  const expectedLiveCleanup = cleanupOrder.filter((ref) => LIVE_REFS.has(ref));
  if (
    canonicalString(cleanup.actualOrder) !== canonicalString(expectedLiveCleanup)
  ) {
    throw new ProducerError(
      "invalid_operation_order",
      "live cleanup order drifted",
    );
  }
  observations.inherited_plain_activity_role_lifecycle = {
    count_after_delete: cleanup.countsAtDelete.get("plain-activity-ada"),
    created: created.has("plain-activity-ada"),
    deleted: cleanup.actualOrder.includes("plain-activity-ada"),
    inherited_relation: "base-activity",
    model: "plain-activity",
    participant: plainParticipant,
    read_after_create: plainReadAfterCreate,
    read_after_delete: cleanup.readsAfterDelete.get("plain-activity-ada"),
    ref: "plain-activity-ada",
    role: "participant",
    role_identity_preserved: plainRolePreserved,
  };
  observations.cleanup = {
    order: cleanup.actualOrder,
    zero_checks: cleanup.zeroChecks,
  };
  if (
    canonicalString(Object.keys(observations).sort()) !==
    canonicalString([...OBSERVATION_REFS].sort())
  ) {
    throw new ProducerError(
      "invalid_observation_ledger",
      "live observation ledger is incomplete",
    );
  }
  return observations;
}

function teardownError(code, message, error, prior) {
  let cause = error;
  if (prior !== undefined) {
    cause = new Error(
      error instanceof Error ? error.message : String(error),
      { cause: prior },
    );
  }
  return new ProducerError(code, message, { cause });
}

export async function runOwnedDatabase({
  package_,
  runtime,
  address,
  databaseName,
  port,
  providerSchema,
  records,
  createOrder,
  cleanupOrder,
  versionDetector = detectServerVersion,
  journeyRunner = runJourney,
  liveServerVersion = catalogIdentity().liveServerVersion,
}) {
  const database = runtime.Database.connect(address, databaseName, {
    httpPort: port,
  });
  let ownsDatabase = false;
  let observations;
  let failure;
  try {
    const detected = await versionDetector(address, port);
    if (detected !== liveServerVersion) {
      throw new ProducerError(
        "server_version_mismatch",
        "live evidence requires the actually detected TypeDB server version " +
          `${liveServerVersion}; detected ${JSON.stringify(detected)}`,
      );
    }
    if (database.databaseExists()) {
      throw new ProducerError(
        "database_preexisting",
        `${DATABASE_ENV} must name an absent isolated database`,
      );
    }
    database.createDatabase();
    ownsDatabase = true;
    if (!database.databaseExists()) {
      throw new ProducerError(
        "database_create_failed",
        "isolated database was not created",
      );
    }
    await database.executeQuery(providerSchema, "schema");
    observations = await journeyRunner(
      package_,
      database,
      records,
      createOrder,
      cleanupOrder,
    );
  } catch (error) {
    failure = error;
  }

  if (ownsDatabase) {
    try {
      database.deleteDatabase();
      if (database.databaseExists()) {
        throw new ProducerError(
          "database_teardown_failed",
          "isolated database remained after deletion",
        );
      }
    } catch (error) {
      failure = teardownError(
        "database_teardown_failed",
        "isolated database could not be deleted",
        error,
        failure,
      );
    }
  }
  try {
    database.close();
  } catch (error) {
    failure = teardownError(
      "database_close_failed",
      "TypeDB connection could not be closed",
      error,
      failure,
    );
  }
  if (failure !== undefined) throw failure;
  return observations;
}

export function buildReport(authority, observations, identity = catalogIdentity()) {
  return {
    authority,
    binding: "node",
    format: REPORT_FORMAT,
    observations,
    semantic_profile: identity.semanticProfile,
  };
}

export async function produce(environment = process.env) {
  const output = outputPath(environment);
  const root = realDirectory(
    requiredEnvironment(REPOSITORY_ROOT_ENV, environment),
    REPOSITORY_ROOT_ENV,
  );
  const packageRoot = realDirectory(
    requiredEnvironment(PACKAGE_ROOT_ENV, environment),
    PACKAGE_ROOT_ENV,
  );
  const address = requiredEnvironment(ADDRESS_ENV, environment);
  const databaseName = requiredEnvironment(DATABASE_ENV, environment);
  const port = httpPort(environment);
  const identity = profileIdentity(root, environment);
  const { authority, sources } = sourceAuthority(root);
  const { package_, runtime } = await loadGeneratedPackage(packageRoot, identity);
  const { records, createOrder, cleanupOrder } = parseJourney(sources.journey);
  let providerSchema;
  try {
    providerSchema = new TextDecoder("utf-8", { fatal: true }).decode(
      sources.provider,
    );
  } catch (error) {
    throw new ProducerError(
      "invalid_authority",
      "provider schema is not UTF-8",
      { cause: error },
    );
  }
  const observations = await runOwnedDatabase({
    package_,
    runtime,
    address,
    databaseName,
    port,
    providerSchema,
    records,
    createOrder,
    cleanupOrder,
    liveServerVersion: identity.liveServerVersion,
  });
  publishReport(output, buildReport(authority, observations, identity));
}

export async function main(environment = process.env) {
  try {
    await produce(environment);
    return 0;
  } catch (error) {
    process.stderr.write(
      `Node Projected live producer rejected: ${
        error instanceof Error ? error.message : String(error)
      }\n`,
    );
    return 1;
  }
}

if (resolve(process.argv[1] ?? "") === fileURLToPath(import.meta.url)) {
  process.exitCode = await main();
}
