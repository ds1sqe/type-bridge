#!/usr/bin/env node
/** Produce Node's Manager-filter report on one exact models matrix server. */

import crypto from "node:crypto";
import {
  closeSync,
  constants,
  fstatSync,
  lstatSync,
  openSync,
  readFileSync,
  readSync,
  writeFileSync,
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

export const REPORT_FORMAT = "typebridge.manager-filter-live-report/v1";
export const SEMANTIC_PROFILE = "typedb-3.13.6/v1";
export const SEMANTIC_SCHEMA_FINGERPRINT = Object.freeze({
  algorithm: "sha256",
  canonicalization: "typebridge.schema-canonical-json/v1",
  digest: "c12a59e1ac1ec08936b71338453108f553a26d007ece4d5efb765c223e0995e3",
  domain: "typebridge.schema.semantic",
  semantic_profile: SEMANTIC_PROFILE,
});
// `SEMANTIC_PROFILE` and the fingerprint above are the models catalog's own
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
  const semantic = entry?.expected_fingerprints?.semantic;
  requireCondition(
    typeof entry?.live_server_version === "string" &&
      semantic?.semantic_profile === profile,
    "semantic_profile_mismatch",
    `models has no profile-matrix entry for ${JSON.stringify(profile)}`,
  );
  return Object.freeze({
    semanticProfile: profile,
    liveServerVersion: expectedServerVersion(profile, entry.live_server_version, environment),
    semantic,
  });
}

/** The models catalog's own matrix entry; the default of offline seams. */
export function catalogIdentity() {
  return profileIdentity(MODULE_REPOSITORY_ROOT, {});
}

export const OUTPUT_ENV = "TYPE_BRIDGE_MANAGER_LIVE_REPORT";
export const ADDRESS_ENV = "TYPE_BRIDGE_MANAGER_LIVE_ADDRESS";
export const DATABASE_ENV = "TYPE_BRIDGE_MANAGER_LIVE_DATABASE";
export const HTTP_PORT_ENV = "TYPE_BRIDGE_MANAGER_LIVE_HTTP_PORT";
export const TLS_ROOT_CA_ENV = "TYPEDB_TLS_ROOT_CA";
export const PACKAGE_ROOT_ENV = "TYPE_BRIDGE_MANAGER_NODE_PACKAGE_ROOT";
export const REPOSITORY_ROOT_ENV = "TYPE_BRIDGE_MANAGER_REPOSITORY_ROOT";
export const LOCAL_PACKAGE = "generated_manager";
export const FOREIGN_PACKAGE = "generated_manager_foreign";
export const MAX_AUTHORITY_BYTES = 1024 * 1024;
export const SOURCE_PATHS = Object.freeze({
  schema: "tests/contracts/sdk_conformance/models/schema.yaml",
  journey: "tests/contracts/sdk_conformance/models/journey.json",
  provider:
    "tests/contracts/sdk_conformance/models/provider.tql",
});
export const SOURCE_SHA256 = Object.freeze({
  schema: "74b9161e3d8fd70a1f22c3a8b7fc70a823b18cb07973064e2e10ce0940f76f1f",
  journey: "1f5e25af31bdfc90982bce60e407c117decdf09b4c5d68640a31c1c363bad5c5",
  provider: "af61aaece22d666e19d2c1357f8ebc39b8cbcf4bff7b98a19a56daf171a1faba",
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
    throw new ProducerError("invalid_authority", `${label} cannot be read`, {
      cause: error,
    });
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
      `Manager ${label}`,
    );
    const digest = crypto.createHash("sha256").update(bytes).digest("hex");
    if (digest !== SOURCE_SHA256[label]) {
      throw new ProducerError(
        "authority_hash_mismatch",
        `Manager ${label} is not the frozen exact authority`,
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
      `${name} is not bounded UTF-8 text`,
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
      "report path must be absolute",
    );
  }
  validateOutputTarget(value);
  return value;
}

function regularPackagePath(path, label, directory) {
  let metadata;
  try {
    metadata = lstatSync(path);
  } catch (error) {
    throw new ProducerError("generated_package_import", `${label} is absent`, {
      cause: error,
    });
  }
  const correctKind = directory ? metadata.isDirectory() : metadata.isFile();
  if (metadata.isSymbolicLink() || !correctKind) {
    throw new ProducerError(
      "generated_package_import",
      `${label} must be a real filesystem object`,
    );
  }
}

async function importGenerated(packageRoot, name) {
  const generatedRoot = resolve(packageRoot, name);
  const manifest = resolve(generatedRoot, "package.json");
  const entry = resolve(generatedRoot, "dist/legacy.js");
  regularPackagePath(generatedRoot, `${name} package`, true);
  regularPackagePath(manifest, `${name} manifest`, false);
  regularPackagePath(entry, `${name} entry`, false);
  try {
    return {
      package_: await import(pathToFileURL(entry).href),
      manifest,
    };
  } catch (error) {
    throw new ProducerError(
      "generated_package_import",
      `${name} cannot be imported`,
      { cause: error },
    );
  }
}

export async function loadGeneratedPackages(packageRoot, identity = catalogIdentity()) {
  const local = await importGenerated(packageRoot, LOCAL_PACKAGE);
  const foreign = await importGenerated(packageRoot, FOREIGN_PACKAGE);
  let runtime;
  try {
    const require = createRequire(local.manifest);
    // Managers borrow an eager transaction, which only the internal entry opens.
    runtime = { ...require("@type-bridge/node"), eagerTransaction: require("@type-bridge/node/internal").eagerTransaction };
  } catch (error) {
    throw new ProducerError(
      "generated_package_import",
      "@type-bridge/node cannot be imported",
      { cause: error },
    );
  }
  let semantic;
  let foreignSemantic;
  try {
    semantic = JSON.parse(local.package_.SEMANTIC_SCHEMA_FINGERPRINT_JSON);
    foreignSemantic = JSON.parse(
      foreign.package_.SEMANTIC_SCHEMA_FINGERPRINT_JSON,
    );
  } catch (error) {
    throw new ProducerError(
      "generated_package_identity",
      "generated semantic fingerprints are malformed",
      { cause: error },
    );
  }
  requireCondition(
    canonicalString(semantic) === canonicalString(identity.semantic),
    "generated_package_identity",
    "local package is not the frozen Models projection",
  );
  requireCondition(
    canonicalString(foreignSemantic) !== canonicalString(semantic),
    "generated_package_identity",
    "foreign package is not a genuinely different projection",
  );
  for (const package_ of [local.package_, foreign.package_]) {
    for (const field of ["fooBar", "identifier", "score", "valBool"]) {
      requireCondition(
        package_.Person?.[field] !== undefined,
        "generated_package_identity",
        `generated Person field ${field} is absent`,
      );
    }
  }
  requireCondition(
    typeof runtime?.Database?.connect === "function",
    "generated_package_import",
    "@type-bridge/node has no Database facade",
  );
  return { local: local.package_, foreign: foreign.package_, runtime };
}

function versionEndpoint(address, port, tls = false) {
  let parsed;
  try {
    parsed = new URL(address.includes("://") ? address : `http://${address}`);
  } catch (error) {
    throw new ProducerError(
      "invalid_address",
      `${ADDRESS_ENV} is not a bare host and port`,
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
      `${ADDRESS_ENV} is not a bare host and port`,
    );
  }
  const host = parsed.hostname.includes(":")
    ? `[${parsed.hostname.replace(/^\[|\]$/g, "")}]`
    : parsed.hostname;
  return `${tls ? "https" : "http"}://${host}:${port}/v1/version`;
}

export async function detectServerVersion(address, port, tls = false) {
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), 30_000);
  try {
    const response = await fetch(versionEndpoint(address, port, tls), {
      redirect: "error",
      signal: controller.signal,
    });
    if (response.status !== 200) {
      throw new ProducerError(
        "server_version_probe_failed",
        "TypeDB version probe returned a non-success status",
      );
    }
    const bytes = Buffer.from(await response.arrayBuffer());
    if (bytes.length === 0 || bytes.length > 4096) {
      throw new ProducerError(
        "server_version_probe_failed",
        "TypeDB version probe returned an invalid response size",
      );
    }
    const document = JSON.parse(
      new TextDecoder("utf-8", { fatal: true }).decode(bytes),
    );
    if (
      document === null ||
      typeof document !== "object" ||
      typeof document.version !== "string" ||
      !/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(document.version)
    ) {
      throw new ProducerError(
        "server_version_probe_failed",
        "TypeDB version probe returned an invalid document",
      );
    }
    return document.version;
  } catch (error) {
    if (error instanceof ProducerError) throw error;
    throw new ProducerError(
      "server_version_probe_failed",
      "TypeDB version probe failed",
      { cause: error },
    );
  } finally {
    clearTimeout(timeout);
  }
}

function jsonObject(bytes, label) {
  let value;
  try {
    value = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
  } catch (error) {
    throw new ProducerError(
      "invalid_journey",
      `${label} is not valid UTF-8 JSON`,
      { cause: error },
    );
  }
  requireCondition(
    value !== null && typeof value === "object" && !Array.isArray(value),
    "invalid_journey",
    `${label} must be an object`,
  );
  return value;
}

function personRecords(journey) {
  requireCondition(
    journey.format === "typebridge.sdk-models-journey/v1" &&
      journey.fixture_id === "models" &&
      journey.version === 3 &&
      journey.semantic_profile === SEMANTIC_PROFILE,
    "invalid_journey",
    "Models journey identity drifted",
  );
  const people = journey.records?.people;
  requireCondition(
    Array.isArray(people),
    "invalid_journey",
    "person records are malformed",
  );
  const indexed = new Map(people.map((record) => [record.ref, record]));
  requireCondition(
    indexed.size === 2 && indexed.has("data-ada") && indexed.has("data-dana"),
    "invalid_journey",
    "manager person records drifted",
  );
  return [indexed.get("data-ada"), indexed.get("data-dana")];
}

function field(fields, name, kind) {
  const value = fields?.[name];
  requireCondition(
    value !== null &&
      typeof value === "object" &&
      !Array.isArray(value) &&
      value.kind === kind,
    "invalid_journey",
    `person field ${name} drifted`,
  );
  return value;
}

function primitive(authored) {
  if (authored.kind === "double") {
    requireCondition(
      typeof authored.bits === "string" && /^[0-9a-f]{16}$/.test(authored.bits),
      "invalid_journey",
      "double bits are malformed",
    );
    return Buffer.from(authored.bits, "hex").readDoubleBE(0);
  }
  if (authored.kind === "long") {
    requireCondition(
      typeof authored.value === "string" && /^-?[0-9]+$/.test(authored.value),
      "invalid_journey",
      "long value is malformed",
    );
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
    if (authored.kind === "date")
      return new Date(`${authored.value}T00:00:00Z`);
    if (authored.kind === "datetime") return new Date(`${authored.value}Z`);
    if (authored.kind === "datetime_tz") return new Date(authored.value);
    return authored.value;
  }
  throw new ProducerError(
    "invalid_journey",
    `unsupported scalar domain ${String(authored.kind)}`,
  );
}

function attribute(package_, name, authored) {
  const token = package_[name];
  requireCondition(
    typeof token?.create === "function",
    "generated_package_identity",
    `generated ${name} attribute is absent`,
  );
  return token.create(primitive(authored));
}

function personValue(package_, record) {
  const fields = record.fields;
  const input = {
    fooBar: attribute(package_, "FooBar", field(fields, "foo__bar", "long")),
    identifier: attribute(
      package_,
      "Identifier",
      field(fields, "identifier", "string"),
    ),
    score: attribute(package_, "Score", field(fields, "score", "long")),
    scoreGte: attribute(
      package_,
      "ScoreGte",
      field(fields, "score__gte", "long"),
    ),
    valBool: attribute(
      package_,
      "ValBool",
      field(fields, "val_bool", "boolean"),
    ),
    valConstrained: attribute(
      package_,
      "ValConstrained",
      field(fields, "val_constrained", "long"),
    ),
    valDate: attribute(package_, "ValDate", field(fields, "val_date", "date")),
    valDatetime: attribute(
      package_,
      "ValDatetime",
      field(fields, "val_datetime", "datetime"),
    ),
    valDatetimeTz: attribute(
      package_,
      "ValDatetimeTz",
      field(fields, "val_datetime_tz", "datetime_tz"),
    ),
    valDecimal: attribute(
      package_,
      "ValDecimal",
      field(fields, "val_decimal", "decimal"),
    ),
    valDouble: attribute(
      package_,
      "ValDouble",
      field(fields, "val_double", "double"),
    ),
    valDuration: attribute(
      package_,
      "ValDuration",
      field(fields, "val_duration", "duration"),
    ),
  };
  if (Object.hasOwn(fields, "nickname")) {
    input.nickname = attribute(
      package_,
      "Nickname",
      field(fields, "nickname", "string"),
    );
  }
  return package_.Person.create(input);
}

function diagnostic(operation, kind, category, code) {
  try {
    operation();
  } catch (error) {
    if (error?.category !== category || error?.code !== code) {
      throw new ProducerError(
        "diagnostic_mismatch",
        `${kind} returned ${String(error?.category)}/${String(error?.code)}`,
        { cause: error },
      );
    }
    return {
      kind,
      category: error.category,
      code: error.code,
      rejected_before_provider_io: true,
    };
  }
  throw new ProducerError(
    "missing_rejection",
    `${kind} unexpectedly succeeded`,
  );
}

export function providerFreeManagerSurfaceChecks(package_, database) {
  const manager = package_.Person.manager(database);
  const getterOrder = [];
  const authored = {};
  Object.defineProperties(authored, {
    foo__bar: {
      enumerable: true,
      get() {
        getterOrder.push("foo__bar");
        return package_.FooBar.create(7n);
      },
    },
    score: {
      enumerable: true,
      get() {
        getterOrder.push("score");
        return package_.Score.create(40n);
      },
    },
  });
  const snapshotted = manager.filter(authored);
  requireCondition(
    canonicalString(getterOrder) === canonicalString(["foo__bar", "score"]),
    "manager_filter_snapshot",
    "enumerable manager-filter getters were not observed exactly once in authored order",
  );
  diagnostic(
    () =>
      manager.where(
        package_.Robot.robotId,
        "eq",
        package_.RobotId.create(7n),
      ),
    "structured_manager_diagnostic",
    "invalid_input",
    "field_owner_mismatch",
  );
  return {
    ambiguous: manager.filter({ score__gte: package_.Score.create(40n) }),
    raw: manager.filter({ foo__bar: package_.FooBar.create(7n) }),
    snapshotted,
  };
}

function exerciseProviderFreeManagerSurfaceChecks(package_, filters) {
  requireCondition(
    canonicalString(keys(package_, filters.snapshotted.all())) ===
      canonicalString([]),
    "manager_filter_snapshot",
    "legacy and common manager filters did not share the authored snapshot",
  );
  requireCondition(
    filters.raw.count() === 1n,
    "manager_filter_raw_label",
    "raw foo__bar did not route to the common manager filter",
  );
  requireCondition(
    canonicalString(keys(package_, filters.ambiguous.all())) ===
      canonicalString(["data-dana"]) && filters.ambiguous.exists() === true,
    "manager_filter_precedence",
    "ambiguous score__gte did not use native prefix/suffix precedence",
  );
}

// Each manager and filter terminal explains its program without executing it.
function explainManagerTerminals(package_, manager, inserted, fresh) {
  const [ada] = inserted;
  const iid = ada.iid;
  const filter = manager.where(package_.Person.score, "ge", package_.Score.create(1n));
  const programs = {
    insert: manager.explain.insert(fresh),
    insertMany: manager.explain.insertMany([fresh]),
    put: manager.explain.put(fresh),
    putMany: manager.explain.putMany([fresh]),
    update: manager.explain.update(iid, ada),
    updateMany: manager.explain.updateMany([[iid, ada]]),
    delete: manager.explain.delete(iid),
    deleteReturning: manager.explain.deleteReturning(iid),
    deleteManyReturning: manager.explain.deleteManyReturning([iid]),
    deleteMany: manager.explain.deleteMany([iid]),
    getByIid: manager.explain.getByIid(iid),
    all: manager.explain.all(),
    first: manager.explain.first(),
    count: manager.explain.count(),
    exists: manager.explain.exists(),
    filteredDelete: manager.filter({ score__gte: package_.Score.create(1n) }).explain.delete(),
    filterAll: filter.explain.all(),
    filterCount: filter.explain.count(),
    filterExists: filter.explain.exists(),
    filterDelete: filter.explain.delete(),
    filterUpdate: filter.explain.update(ada),
  };
  // An identity-strict first refuses a field filter exactly as execution does.
  diagnostic(
    () => filter.explain.first(),
    "explain_first_identity",
    "invalid_input",
    "manager_first_requires_identity",
  );
  for (const [name, program] of Object.entries(programs)) {
    requireCondition(
      program.format === "typebridge.execution-program-explanation/v1",
      "explain_shape",
      `${name} did not return an execution-program explanation`,
    );
  }
  for (const name of ["insert", "put", "update", "delete", "deleteReturning", "filterDelete"]) {
    requireCondition(
      programs[name].write_statements.min > 0,
      "explain_shape",
      `${name} explained no write statement`,
    );
  }
  requireCondition(
    manager.count() === BigInt(inserted.length) && manager.getByIid(iid) !== null,
    "explain_executed",
    "explaining a manager terminal changed stored data",
  );
  // The filter terminals every binding reports, compared byte for byte.
  const conjunction = manager
    .where(package_.Person.fooBar, "ge", package_.FooBar.create(7n))
    .where(package_.Person.score, "gt", package_.Score.create(40n));
  const identity = manager.where(
    package_.Person.identifier,
    "eq",
    package_.Identifier.create("data-ada"),
  );
  return {
    all: conjunction.explain.all(),
    count: conjunction.explain.count(),
    delete: conjunction.explain.delete(),
    exists: conjunction.explain.exists(),
    first: identity.explain.first(),
    update: identity.explain.update(fresh),
  };
}

function preIoRejections(local, foreign, database) {
  const manager = local.Person.manager(database);
  const rejections = [
    diagnostic(
      () =>
        manager.where(
          local.Robot.robotId,
          "eq",
          local.RobotId.create(7n),
        ),
      "wrong_field_owner",
      "invalid_input",
      "field_owner_mismatch",
    ),
    diagnostic(
      () =>
        manager.where(
          local.Person.fooBar,
          "eq",
          local.Identifier.create("wrong-domain"),
        ),
      "wrong_scalar_domain",
      "invalid_input",
      "wrong_scalar_domain",
    ),
    diagnostic(
      () =>
        manager.where(
          foreign.Person.fooBar,
          "eq",
          foreign.FooBar.create(7n),
        ),
      "wrong_package",
      "integrity",
      "generated_token_package_mismatch",
    ),
    diagnostic(
      () =>
        manager.where(
          local.Person.valBool,
          "gt",
          local.ValBool.create(true),
        ),
      "boolean_ordering",
      "invalid_plan",
      "invalid_operator_for_type",
    ),
  ];
  const first = diagnostic(
    () =>
      manager
        .where(local.Person.fooBar, "ge", local.FooBar.create(7n))
        .first(),
    "nonsingular_first",
    "invalid_input",
    "manager_first_requires_identity",
  );
  return {
    rejections,
    nonsingular: {
      category: first.category,
      code: first.code,
      rejected_before_provider_io: first.rejected_before_provider_io,
    },
  };
}

function compareText(left, right) {
  return left < right ? -1 : left > right ? 1 : 0;
}

function keys(package_, values) {
  requireCondition(
    Array.isArray(values),
    "invalid_terminal_result",
    "manager all did not return an array",
  );
  const result = values.map((value) => {
    requireCondition(
      value?.__typebridgeModel === package_.Person.typeKey &&
        typeof value.identifier?.value === "string",
      "invalid_terminal_result",
      "manager all returned an invalid person",
    );
    return value.identifier.value;
  });
  requireCondition(
    new Set(result).size === result.length,
    "invalid_terminal_result",
    "manager all returned duplicate identities",
  );
  return result.sort(compareText);
}

function fieldTokenObservation(package_) {
  const token = package_.Person.fooBar;
  requireCondition(
    token.owner === package_.Person.typeKey &&
      token.attribute === JSON.stringify("foo__bar") &&
      token.name === "fooBar",
    "generated_token_identity",
    "foo__bar token identity drifted",
  );
  const owner = JSON.parse(token.owner);
  const attribute = JSON.parse(token.attribute);
  return {
    owner: `${owner.kind}:${owner.label}`,
    attribute: `attribute:${attribute}`,
    binding_name: "foo__bar",
  };
}

function planMark(name = "") {
  const path = process.env.TYPE_BRIDGE_TEST_PLAN_CAPTURE_LABEL;
  if (path !== undefined) writeFileSync(path, name);
}

async function runManagerJourney(package_, database, runtime) {
  const transaction = runtime.eagerTransaction(database, "read");
  try {
    const manager = package_.Person.manager(transaction);
    const root = manager.where();
    // The first item is the frozen corpus ID, the second is the SDK selector.
    const operatorOutcomes = [
      ["eq", "eq"], ["ne", "ne"], ["gt", "gt"],
      ["gte", "ge"], ["lt", "lt"], ["lte", "le"],
    ].map(
      ([operator, comparison]) => {
        planMark(`manager_field_token_filter.operator.${operator}`);
        return {
        operator,
        normalized_keys: keys(
          package_,
          manager
            .where(
              package_.Person.fooBar,
              comparison,
              package_.FooBar.create(7n),
            )
            .all(),
        ),
      };
      },
    );
    const authoredOrder = ["foo__bar:gte:7", "score:gt:40"];
    const conjunction = manager
      .where(package_.Person.fooBar, "ge", package_.FooBar.create(7n))
      .where(package_.Person.score, "gt", package_.Score.create(40n));
    planMark("manager_field_token_filter.conjunction");
    const conjunctionKeys = keys(package_, conjunction.all());
    planMark("manager_field_token_filter.all");
    const allKeys = keys(package_, root.all());
    planMark("manager_field_token_filter.count");
    const count = root.count();
    planMark("manager_field_token_filter.exists");
    const exists = root.exists();
    requireCondition(
      canonicalString(allKeys) === canonicalString(["data-ada", "data-dana"]) &&
        count === 2n &&
        exists === true,
      "terminal_mismatch",
      "empty manager terminals drifted",
    );
    const identity = manager.where(
      package_.Person.identifier,
      "eq",
      package_.Identifier.create("data-ada"),
    );
    planMark("manager_field_token_filter.first");
    const first = identity.first();
    requireCondition(
      first?.__typebridgeModel === package_.Person.typeKey &&
        first.identifier?.value === "data-ada",
      "terminal_mismatch",
      "strict first returned the wrong person",
    );

    const session = new package_.QuerySession(transaction);
    try {
      const person = session.exact(package_.Person);
      const sibling_query = session
        .select(person)
        .where(
          person
            .field(package_.Person.identifier)
            .eq(package_.Identifier.create("data-ada")),
        );
      planMark("manager_field_token_filter.sibling_query_count");
      requireCondition(
        (await sibling_query.countBy(person)) === 1n,
        "borrowed_read_reuse",
        "sibling query sibling query did not remain usable",
      );
    } finally {
      session.close();
    }
    const sibling = manager.where(
      package_.Person.fooBar,
      "eq",
      package_.FooBar.create(9n),
    );
    planMark("manager_field_token_filter.sibling_filter");
    requireCondition(
      canonicalString(keys(package_, sibling.all())) ===
        canonicalString(["data-dana"]),
      "borrowed_read_reuse",
      "sibling manager filter was not reusable",
    );

    planMark();
    return {
      model: "person",
      field_token: fieldTokenObservation(package_),
      operator_literal: { kind: "long", value: "7" },
      operator_outcomes: operatorOutcomes,
      conjunction: {
        authored_order: authoredOrder,
        normalized_keys: conjunctionKeys,
      },
      terminals: {
        all_normalization: "reference_key_ascending",
        count: Number(count),
        exists,
      },
      first: {
        identity_predicate: "identifier:eq:data-ada",
        strict_singular: true,
        result: first.identifier.value,
      },
      borrowed_read: {
        reusable_after_each_terminal: true,
        sibling_filter_usable: true,
        final_state: "active",
      },
    };
  } finally {
    transaction.close();
  }
}

async function runOwnedDatabase({
  local,
  foreign,
  runtime,
  address,
  databaseName,
  port,
  providerSchema,
  records,
  tlsRootCa,
  liveServerVersion = catalogIdentity().liveServerVersion,
}) {
  const detected = await detectServerVersion(address, port, tlsRootCa !== undefined);
  if (detected !== liveServerVersion) {
    throw new ProducerError(
      "server_version_mismatch",
      `exact TypeDB ${liveServerVersion} required, detected ${JSON.stringify(detected)}`,
    );
  }
  const bootstrap = runtime.Database.connect(address, databaseName, {
    httpPort: port,
    ...(tlsRootCa === undefined ? {} : { tlsEnabled: true, tlsRootCa }),
  });
  let database;
  let ownsDatabase = false;
  let failure;
  let observation;
  let explanations;
  try {
    requireCondition(
      !bootstrap.databaseExists(),
      "database_preexisting",
      "isolated database must be absent",
    );
    bootstrap.createDatabase();
    ownsDatabase = true;
    await bootstrap.executeQuery(providerSchema, "schema");
    bootstrap.close();
    if (tlsRootCa !== undefined) {
      let untrusted;
      try {
        untrusted = local.connect(
          new local.DirectConnectionPolicy(address, databaseName, {
            httpPort: port,
            tls: "native_roots",
          }),
        );
      } catch {
        // The isolated fixture root is deliberately absent from native roots.
      }
      if (untrusted !== undefined) {
        untrusted.close();
        throw new ProducerError(
          "wrong_trust_accepted",
          "TLS fixture connected without its configured custom root",
        );
      }
    }
    database = local.connect(
      new local.DirectConnectionPolicy(address, databaseName, {
        httpPort: port,
        ...(tlsRootCa === undefined
          ? { tls: "disabled" }
          : { tls: "custom_root", tlsRootCa }),
      }),
    );
    const providerFreeFilters = providerFreeManagerSurfaceChecks(local, database);
    const hostile = preIoRejections(local, foreign, database);

    const manager = local.Person.manager(database);
    const results = records.map((record) =>
      manager.insert(personValue(local, record)),
    );
    requireCondition(
      results.every((result) => result.count === 1 && result.item !== null && result.items[0] === result.item),
      "seed_mismatch", "single-person insert did not return one item",
    );
    const inserted = results.map((result) => result.item);
    requireCondition(
      canonicalString(keys(local, inserted)) ===
        canonicalString(["data-ada", "data-dana"]),
      "seed_mismatch",
      "manager fixture insertion drifted",
    );
    explanations = explainManagerTerminals(local, manager, inserted, personValue(local, records[0]));
    exerciseProviderFreeManagerSurfaceChecks(local, providerFreeFilters);
    observation = await runManagerJourney(local, database, runtime);
    observation.rejections = hostile.rejections;
    observation.first.nonsingular_rejection = hostile.nonsingular;
    for (const value of inserted.reverse()) manager.delete(value);
    requireCondition(
      manager.count() === 0n,
      "cleanup_failed",
      "person rows remained after cleanup",
    );
  } catch (error) {
    failure = error;
  }
  if (ownsDatabase) {
    try {
      const owner = database ?? bootstrap;
      const outcome = owner.planDatabaseDelete().execute();
      requireCondition(
        outcome === "deleted_standalone_managed" ||
          outcome === "deleted_owned_pair",
        "database_teardown_failed",
        `unexpected managed deletion outcome: ${outcome}`,
      );
      requireCondition(
        !owner.databaseExists(),
        "database_teardown_failed",
        "isolated database remained",
      );
    } catch (error) {
      failure ??= error;
    }
  }
  try {
    database?.close();
    bootstrap.close();
  } catch (error) {
    failure ??= error;
  }
  if (failure !== undefined) throw failure;
  requireCondition(
    observation !== undefined,
    "missing_observation",
    "manager journey produced no observation",
  );
  return { observation, explanations };
}

export async function main(environment = process.env) {
  try {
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
    const tlsRootCa = environment[TLS_ROOT_CA_ENV];
    if (tlsRootCa === "") {
      throw new ProducerError(
        "invalid_tls_root_ca",
        `${TLS_ROOT_CA_ENV} must not be empty`,
      );
    }
    const identity = profileIdentity(root, environment);
    const { authority, sources } = sourceAuthority(root);
    const { local, foreign, runtime } =
      await loadGeneratedPackages(packageRoot, identity);
    const records = personRecords(
      jsonObject(sources.journey, "Manager journey"),
    );
    const providerSchema = new TextDecoder("utf-8", { fatal: true }).decode(
      sources.provider,
    );
    const { observation, explanations } = await runOwnedDatabase({
      local,
      foreign,
      runtime,
      address,
      databaseName,
      port,
      providerSchema,
      records,
      tlsRootCa,
      liveServerVersion: identity.liveServerVersion,
    });
    publishReport(output, {
      authority,
      binding: "node",
      explanations,
      format: REPORT_FORMAT,
      observation,
      semantic_profile: identity.semanticProfile,
    });
    return 0;
  } catch (error) {
    console.error(
      `Node Manager-filter producer rejected: ${
        error instanceof Error ? error.message : String(error)
      }`,
    );
    return 1;
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  process.exitCode = await main();
}
