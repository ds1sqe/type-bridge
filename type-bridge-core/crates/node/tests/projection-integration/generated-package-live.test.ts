import assert from "node:assert/strict";
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { copyFile, cp, link, lstat, mkdtemp, mkdir, open, readFile, rm, symlink } from "node:fs/promises";
import { tmpdir } from "node:os";
import { delimiter, dirname, isAbsolute, join, resolve } from "node:path";
import net from "node:net";
import test from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { TextDecoder } from "node:util";

import type { Iid as IidValue, Staged, Tx, TypeBridgeError } from "../../typescript/public.js";

import {
  connectIntegration,
  defineSchema,
  INTG_DATABASE,
  TYPEDB_ADDRESS,
  TYPEDB_HTTP_PORT,
  TYPEDB_PASSWORD,
  TYPEDB_USERNAME,
} from "../integration/common/index.js";

function modelIid(model: { iid: IidValue | null }): IidValue | null {
  return model.iid;
}

const NODE_SOURCE_PACKAGE = process.cwd();
const NODE_RUNTIME_PACKAGE = process.env.TYPE_BRIDGE_NODE_PACKAGE_ROOT ?? NODE_SOURCE_PACKAGE;
const { Iid } = await import(pathToFileURL(resolve(NODE_RUNTIME_PACKAGE, "dist/public.js")).href);
const CORE = resolve(NODE_SOURCE_PACKAGE, "../..");
const ROOT = resolve(CORE, "..");
const ACCEPTANCE = resolve(CORE, "crates/schema-codegen/tests/acceptance");
// Generated live fixtures follow `TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE`;
// new workspaces and the default TypeDB image use TypeDB 3.16.0-rc1.
const DEFAULT_ACCEPTANCE_PROFILE = "typedb-3.13.6/v1";
const TYPEDB_VERSION = process.env.TYPEDB_VERSION ?? "3.16.0-rc1";
const PROVIDER_SCHEMA = resolve(
  ACCEPTANCE,
  "provider.tql",
);
const REMOTE_PROFILE = process.env.TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE ?? DEFAULT_ACCEPTANCE_PROFILE;
const SDK_MANIFEST_RELATIVE = "tests/contracts/sdk_conformance/manifest.json";
const SDK_QUERIES_CATALOG_RELATIVE =
  "tests/contracts/sdk_conformance/queries/catalog.json";
const SDK_QUERIES_JOURNEY_RELATIVE =
  "tests/contracts/sdk_conformance/queries/journey.json";
const SDK_MODELS_JOURNEY = resolve(
  ROOT,
  "tests/contracts/sdk_conformance/models/journey.json",
);
const SDK_MODELS_PROVIDER_SCHEMA = resolve(
  ROOT,
  "tests/contracts/sdk_conformance/models/provider.tql",
);
const SDK_MANIFEST = resolve(ROOT, SDK_MANIFEST_RELATIVE);
const SDK_QUERIES_CATALOG = resolve(ROOT, SDK_QUERIES_CATALOG_RELATIVE);
const SDK_QUERIES_JOURNEY = resolve(ROOT, SDK_QUERIES_JOURNEY_RELATIVE);
const SDK_QUERIES_PROOF_VALIDATOR = resolve(
  ROOT,
  "scripts/ci/proof_fragments.py",
);

const SEMANTIC_PROFILE_ENV = "TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE";

/** One `sdk-vN/profiles-vN.json` entry: the identity a report carries on a profile. */
interface SdkProfileIdentity {
  readonly suite: string;
  readonly semanticProfile: string;
  readonly liveServerVersion: string;
  /** Semantic and per-binding projection fingerprints; queries and models only. */
  readonly expectedFingerprints: any;
}

const sdkPathsResult = spawnSync("python3", [resolve(ROOT, "scripts/ci/sdk_profile_matrix.py")], { encoding: "utf8" });
assert.equal(sdkPathsResult.status, 0, sdkPathsResult.stderr);
const SDK_CONTRACT_PATHS = JSON.parse(sdkPathsResult.stdout) as Record<string, Record<string, string>>;
const SDK_SUITES = Object.keys(SDK_CONTRACT_PATHS);

function sdkContractRelative(suite: string, name: string): string {
  return SDK_CONTRACT_PATHS[suite][name === "profiles" ? "matrix" : name];
}

function sdkProfileMatrix(suite: string): Record<string, any> {
  const matrix = JSON.parse(
    readFileSync(resolve(ROOT, sdkContractRelative(suite, "profiles")), "utf8"),
  );
  if (
    matrix?.format !== "typebridge.sdk-profile-matrix/v1"
    || matrix.catalog_path !== sdkContractRelative(suite, "catalog")
    || matrix.profiles === null
    || typeof matrix.profiles !== "object"
  ) {
    throw new Error(`${suite} profile matrix is not the committed shape`);
  }
  return matrix.profiles;
}

/**
 * Select the `sdk-vN` profile-matrix entry a report producer targets: the
 * explicit `profile`, else `TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE`, else the
 * catalog's own profile (mirrors `scripts/ci/sdk_profile_matrix.py` `requested`).
 */
function sdkProfileIdentity(
  suite: string,
  profile?: string,
  environment: Readonly<Record<string, string | undefined>> = process.env,
): SdkProfileIdentity {
  const selected = profile
    ?? (environment[SEMANTIC_PROFILE_ENV] || JSON.parse(
      readFileSync(resolve(ROOT, sdkContractRelative(suite, "catalog")), "utf8"),
    ).fixture.semantic_profile);
  const profiles = sdkProfileMatrix(suite);
  const entry = Object.hasOwn(profiles, selected) ? profiles[selected] : undefined;
  if (typeof entry?.live_server_version !== "string") {
    throw new Error(`${suite} has no profile-matrix entry for ${JSON.stringify(selected)}`);
  }
  const fingerprints = entry.expected_fingerprints;
  if (
    fingerprints !== undefined
    && [fingerprints.semantic, ...Object.values(fingerprints.projections ?? {})]
      .some((value: any) => value?.semantic_profile !== selected)
  ) {
    throw new Error(`${suite} entry ${selected} fingerprints name another profile`);
  }
  const server = environment.TYPE_BRIDGE_EXPECTED_SERVER_VERSION ?? environment.TYPEDB_VERSION;
  if (server !== undefined) {
    const checked = spawnSync("python3", [resolve(ROOT, "scripts/ci/sdk_profile_matrix.py"),
      "--check-server-profile", selected, "--expected-server", server], { encoding: "utf8" });
    if (checked.status !== 0) throw new Error(checked.stderr);
  }
  return {
    suite: SDK_CONTRACT_PATHS[suite].suite,
    semanticProfile: selected,
    liveServerVersion: server ?? entry.live_server_version,
    expectedFingerprints: fingerprints,
  };
}

/** The sdk-vN identity reports carry; the generated package must target it. */
function sdkReportIdentity(suite: string): SdkProfileIdentity {
  const identity = sdkProfileIdentity(suite);
  if (identity.semanticProfile !== REMOTE_PROFILE) {
    throw new Error(
      `${identity.suite} reports target ${identity.semanticProfile} `
      + `but the generated package targets ${REMOTE_PROFILE}`,
    );
  }
  return identity;
}

/** Require the generated package's fingerprints to be the matrix entry's. */
function requireSdkFingerprints(
  identity: SdkProfileIdentity,
  semanticFingerprint: Record<string, unknown>,
  projectionFingerprint: Record<string, unknown>,
): void {
  assert.deepEqual(
    semanticFingerprint,
    identity.expectedFingerprints.semantic,
    `${identity.suite} semantic fingerprint differs from its ${identity.semanticProfile} entry`,
  );
  assert.deepEqual(
    projectionFingerprint,
    identity.expectedFingerprints.projections.node,
    `${identity.suite} node projection fingerprint differs from its ${identity.semanticProfile} entry`,
  );
}

function sourceIdentity(path: string, raw: Uint8Array): Record<string, string> {
  return { path, sha256: createHash("sha256").update(raw).digest("hex") };
}

function observationKey(reference: string, proofKind: string): string {
  return `${reference}\u0000${proofKind}`;
}

function compareText(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0;
}

function sdkResults(
  catalog: any,
  expected: Record<string, unknown>,
  observed: ReadonlyMap<string, Record<string, unknown>>,
): Record<string, unknown>[] {
  const capabilityByCase = new Map<string, string>(
    catalog.cases.map((entry: any) => [entry.id, entry.capability_id]),
  );
  const results = catalog.selected_proofs.map((proof: any) => {
    const actual = observed.get(observationKey(proof.observation_ref, proof.proof_kind));
    assert.notEqual(actual, undefined);
    const committed = expected[proof.observation_ref];
    assert.deepEqual(actual, committed);
    const capabilityId = capabilityByCase.get(proof.case_id);
    assert.notEqual(capabilityId, undefined);
    return {
      case_id: proof.case_id,
      capability_id: capabilityId,
      proof_kind: proof.proof_kind,
      outcome: "passed",
      observation: actual,
    };
  });
  return results.sort((left: any, right: any) =>
    compareText(left.case_id, right.case_id) || compareText(left.proof_kind, right.proof_kind)
  );
}

async function sdkModelsSupplementObservations(generated: any, db: ModelsDatabase) {
  const { Person, Robot } = generated;
  assert.equal("close" in Person.all(), false);
  const entityInsertPut = await sdkModelsEntityBatch(generated, db);
  const [relationInsertPut, relationUpdateDelete] = await sdkModelsRelationBatch(generated, db);
  const entityUpdateDelete = await sdkModelsCounterBatch(generated, db);
  const counter = await sdkModelsUnkeyedCounter(generated, db);
  await db.write(Robot.insert({ robotId: 7n, valConstrained: 7n }));
  const membership = await sdkModelsUnkeyedMembership(generated, db);
  const blocks = await sdkModelsStepBlocks(generated, db);
  await db.write((tx) => [
    tx.stage(Robot.get(7n).delete()),
    tx.stage(Person.get("data-dana").delete()),
    tx.stage(Person.get("data-ada").delete()),
  ]);

  return new Map<string, Record<string, unknown>>([
    [observationKey("entity_batch_insert_put", "direct_runtime"), entityInsertPut],
    [observationKey("entity_batch_update_delete_atomic", "direct_runtime"), entityUpdateDelete],
    [observationKey("relation_batch_insert_put", "direct_runtime"), relationInsertPut],
    [observationKey("relation_batch_update_delete_atomic", "direct_runtime"), relationUpdateDelete],
    [observationKey("unkeyed_entity_iid_lifecycle", "direct_runtime"), counter],
    [observationKey("unkeyed_relation_iid_lifecycle", "direct_runtime"), membership],
    [observationKey("borrowed_transaction_lifecycle", "lifecycle"), blocks],
  ]);
}

function loadSdkQueriesProofObservations(): ReadonlyMap<string, Record<string, unknown>> {
  const rawPaths = process.env.TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENTS;
  const runNonce = process.env.TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE;
  const python = process.env.TYPE_BRIDGE_SDK_QUERIES_VALIDATOR_PYTHON;
  if (rawPaths === undefined || runNonce === undefined || python === undefined) {
    throw new Error(
      "queries reports require proof fragment paths, the same-run nonce, "
      + "and an explicit validator Python executable",
    );
  }
  if (!isAbsolute(python)) {
    throw new TypeError(
      "TYPE_BRIDGE_SDK_QUERIES_VALIDATOR_PYTHON must be an absolute path",
    );
  }
  const paths = rawPaths.split(delimiter);
  if (paths.length === 0 || paths.some((value) => value.length === 0)) {
    throw new Error("queries proof fragment paths must be a nonempty path list");
  }
  const validation = spawnSync(
    python,
    [
      SDK_QUERIES_PROOF_VALIDATOR,
      "--suite",
      "queries",
      "--binding",
      "node",
      "--run-nonce",
      runNonce,
      "--observations-json",
      ...paths,
    ],
    {
      cwd: ROOT,
      encoding: "utf8",
      maxBuffer: 128 * 1024,
      stdio: "pipe",
    },
  );
  if (validation.error !== undefined) throw validation.error;
  if (validation.status !== 0) {
    throw new Error(
      `queries proof fragments were rejected (${validation.status ?? "unknown"}): `
      + validation.stderr,
    );
  }
  if (validation.stderr !== "") {
    throw new Error(`queries proof validator wrote stderr: ${validation.stderr}`);
  }
  const rows: unknown = JSON.parse(validation.stdout);
  if (!Array.isArray(rows)) {
    throw new TypeError("queries proof validator returned a non-array payload");
  }
  const observations = new Map<string, Record<string, unknown>>();
  for (const row of rows) {
    if (
      row === null
      || typeof row !== "object"
      || Array.isArray(row)
      || Object.keys(row).sort().join("\0") !== "observation\0observation_ref\0proof_kind"
    ) {
      throw new TypeError("queries proof validator returned a malformed row");
    }
    const value = row as Record<string, unknown>;
    if (
      typeof value.observation_ref !== "string"
      || typeof value.proof_kind !== "string"
      || value.observation === null
      || typeof value.observation !== "object"
      || Array.isArray(value.observation)
    ) {
      throw new TypeError("queries proof validator returned an invalid observation");
    }
    const key = observationKey(value.observation_ref, value.proof_kind);
    assert.equal(observations.has(key), false);
    observations.set(key, value.observation as Record<string, unknown>);
  }
  assert.equal(observations.size, 3);
  return observations;
}

async function sdkQueriesReport(
  identity: SdkProfileIdentity,
  catalogRaw: Buffer,
  catalog: any,
  journeyRaw: Buffer,
  semanticFingerprint: Record<string, unknown>,
  projectionFingerprint: Record<string, unknown>,
  results: readonly Record<string, unknown>[],
): Promise<Record<string, unknown>> {
  requireSdkFingerprints(identity, semanticFingerprint, projectionFingerprint);
  const fixture = catalog.fixture;
  const schemaRaw = await readFile(resolve(ROOT, fixture.schema_path));
  const providerSchemaRaw = await readFile(resolve(ROOT, fixture.provider_schema_path));
  const manifestRaw = await readFile(SDK_MANIFEST);
  assert.equal(catalog.journey_path, SDK_QUERIES_JOURNEY_RELATIVE);
  return {
    format: "typebridge.sdk-queries-report/v1",
    binding: "node",
    manifest: sourceIdentity(SDK_MANIFEST_RELATIVE, manifestRaw),
    catalog: sourceIdentity(SDK_QUERIES_CATALOG_RELATIVE, catalogRaw),
    fixture: {
      id: fixture.id,
      version: fixture.version,
      semantic_profile: identity.semanticProfile,
      schema: sourceIdentity(fixture.schema_path, schemaRaw),
      provider_schema: sourceIdentity(fixture.provider_schema_path, providerSchemaRaw),
      journey: sourceIdentity(catalog.journey_path, journeyRaw),
      semantic_fingerprint: identity.expectedFingerprints.semantic,
      projection_target: catalog.projection_targets.node,
      projection_fingerprint: identity.expectedFingerprints.projections.node,
    },
    results,
  };
}

function sortJson(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(sortJson);
  if (value !== null && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value)
        .sort(([left], [right]) => compareText(left, right))
        .map(([key, member]) => [key, sortJson(member)]),
    );
  }
  return value;
}

async function metadataIfPresent(path: string): Promise<Awaited<ReturnType<typeof lstat>> | undefined> {
  try {
    return await lstat(path);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    throw error;
  }
}

async function validateSdkReportPath(rawPath: string): Promise<string> {
  const encodedPath = Buffer.from(rawPath, "utf8");
  if (encodedPath.toString("utf8") !== rawPath) {
    throw new TypeError("SDK report must be a UTF-8 path");
  }
  if (encodedPath.length === 0 || encodedPath.length > 4096) {
    throw new RangeError("SDK report must contain 1 to 4096 UTF-8 bytes");
  }
  if (!isAbsolute(rawPath)) {
    throw new TypeError("SDK report must be an absolute path");
  }
  const parent = dirname(rawPath);
  const parentMetadata = await metadataIfPresent(parent);
  if (
    parentMetadata === undefined
    || parentMetadata.isSymbolicLink()
    || !parentMetadata.isDirectory()
  ) {
    throw new TypeError(
      "SDK report parent must be an existing non-symlink directory",
    );
  }
  if (await metadataIfPresent(rawPath) !== undefined) {
    throw new Error("SDK report destination must not exist");
  }
  return parent;
}

function requireProfileServerVersion(profile: string, detected: string | null,
  environment: Readonly<Record<string, string | undefined>> = process.env): void {
  requireSdkServerVersion(sdkProfileIdentity("queries", profile, environment), detected);
}

function requireSdkServerVersion(identity: SdkProfileIdentity, detected: string | null): void {
  if (detected !== identity.liveServerVersion) {
    throw new Error(
      `${identity.suite} reports on ${identity.semanticProfile} require the actual detected `
      + `TypeDB server version ${identity.liveServerVersion}; detected ${JSON.stringify(detected)}`,
    );
  }
}

function typeDBVersionEndpoint(address: string, httpPort: number, tls: boolean): string {
  if (!Number.isInteger(httpPort) || httpPort < 1 || httpPort > 65_535) {
    throw new RangeError("TypeDB HTTP version probe port is invalid");
  }
  let parsed: URL;
  try {
    parsed = new URL(address.includes("://") ? address : `http://${address}`);
  } catch (error) {
    throw new TypeError("TypeDB address cannot be used for the HTTP version probe", {
      cause: error,
    });
  }
  if (parsed.hostname.length === 0) {
    throw new TypeError("TypeDB address has no host for the HTTP version probe");
  }
  const host = parsed.hostname.includes(":") && !parsed.hostname.startsWith("[")
    ? `[${parsed.hostname}]`
    : parsed.hostname;
  return `${tls ? "https" : "http"}://${host}:${httpPort}/v1/version`;
}

async function detectTypeDBServerVersion(address: string, httpPort: number): Promise<string> {
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), 30_000);
  try {
    const response = await fetch(
      typeDBVersionEndpoint(
        address,
        httpPort,
        process.env.TYPEDB_TLS_ROOT_CA !== undefined,
      ),
      { redirect: "error", signal: controller.signal },
    );
    if (response.status !== 200) {
      throw new Error(`TypeDB HTTP version probe returned status ${response.status}`);
    }
    if (response.body === null) {
      throw new Error("TypeDB HTTP version probe returned an invalid bounded body");
    }
    const reader = response.body.getReader();
    const chunks: Buffer[] = [];
    let bodyLength = 0;
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      bodyLength += value.byteLength;
      if (bodyLength > 4096) {
        await reader.cancel();
        throw new Error("TypeDB HTTP version probe returned an invalid bounded body");
      }
      chunks.push(Buffer.from(value));
    }
    if (bodyLength === 0) {
      throw new Error("TypeDB HTTP version probe returned an invalid bounded body");
    }
    let bodyText: string;
    try {
      bodyText = new TextDecoder("utf-8", { fatal: true }).decode(
        Buffer.concat(chunks, bodyLength),
      );
    } catch (error) {
      throw new Error("TypeDB HTTP version probe returned invalid UTF-8", { cause: error });
    }
    let document: unknown;
    try {
      document = JSON.parse(bodyText);
    } catch (error) {
      throw new Error("TypeDB HTTP version probe returned malformed JSON", { cause: error });
    }
    if (
      document === null
      || typeof document !== "object"
      || !("version" in document)
      || typeof document.version !== "string"
      || !/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(document.version)
    ) {
      throw new Error("TypeDB HTTP version probe returned an invalid version field");
    }
    return document.version;
  } finally {
    clearTimeout(timeout);
  }
}

async function publishSdkReport(
  rawPath: string,
  report: Record<string, unknown>,
): Promise<void> {
  const parent = await validateSdkReportPath(rawPath);

  const payload = `${JSON.stringify(sortJson(report))}\n`;
  const temporary = join(parent, `.typebridge-sdk-${randomUUID()}.tmp`);
  let published = false;
  try {
    const output = await open(temporary, "wx", 0o600);
    try {
      await output.writeFile(payload, "utf8");
      await output.sync();
    } finally {
      await output.close();
    }
    try {
      await link(temporary, rawPath);
      published = true;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "EEXIST") {
        throw new Error(
          "SDK report destination appeared during publication",
          { cause: error },
        );
      }
      throw error;
    }
  } finally {
    await rm(temporary, { force: true });
  }
  assert.equal(published, true);
}

function sdkQueriesKey(value: any): string {
  assert.equal(typeof value.identifier?.value, "string");
  return value.identifier.value;
}

/** A step row's TypeDB type label: `person`, `employee`, `network-link`, ... */
function sdkQueriesModel(value: any): string {
  return JSON.parse(value.__typebridgeModel).label;
}

function sdkQueriesModelKey(value: any): Record<string, string> {
  return { model: sdkQueriesModel(value), key: sdkQueriesKey(value) };
}

function sdkQueriesKeys(values: readonly any[]): string[] {
  return values.map(sdkQueriesKey);
}

/** The journey's observations less the fields `binding` records as gaps. */
function sdkJourneyExpected(journey: any, binding: string): Record<string, any> {
  const expected = structuredClone(journey.expected_observations);
  for (const gap of journey.binding_gaps) {
    if (!gap.bindings.includes(binding)) continue;
    if (gap.path === "") {
      expected[gap.observation_ref] = {};
      continue;
    }
    const tokens = gap.path.split("/").slice(1);
    const field = tokens.pop();
    let owner = expected[gap.observation_ref];
    for (const token of tokens) owner = owner[token];
    delete owner[field];
  }
  return expected;
}

function sdkQueriesCardinalityDiagnostic(error: any): Record<string, unknown> {
  assert.ok(error instanceof Error);
  assert.equal(error.name, "TypeBridgeError");
  const diagnostic = error as TypeBridgeError;
  assert.ok(Array.isArray(diagnostic.path));
  assert.equal(typeof diagnostic.details, "object");
  assert.match(String(diagnostic.details.actual.value), /^(?:0|[1-9][0-9]*)$/);
  const serialized = JSON.stringify({
    message: diagnostic.message,
    path: diagnostic.path,
    details: diagnostic.details,
  });
  return {
    category: diagnostic.category,
    code: diagnostic.code,
    message: diagnostic.message,
    path: diagnostic.path,
    details: {
      actual: { kind: diagnostic.details.actual.kind, value: String(diagnostic.details.actual.value) },
    },
    redacted: ["query-ada", "query-dana", "localhost", "password"].every(
      (secret) => !serialized.includes(secret),
    ),
  };
}

async function sdkQueriesResourceLimits(
  generated: any,
  db: any,
  membership: IidValue,
): Promise<Record<string, unknown>> {
  const { Membership, QueryExecutionResourceLimits } = generated;
  assert.equal(new QueryExecutionResourceLimits().timeoutMilliseconds, 60_000n);
  // Historical-policy replay: 07.0 changed the default timeout from 30 s to 60 s.
  const historical = new QueryExecutionResourceLimits({
    timeoutMilliseconds: 30_000n, items: 65_536n, bytes: 33_554_432n,
    graphNodes: 65_536n, attributeValues: 65_536n, collectionMembers: 65_536n,
    rolePlayers: 65_536n, statements: 3n,
  });
  const dimensions = {
    timeout_milliseconds: "timeoutMilliseconds", items: "items", bytes: "bytes",
    graph_nodes: "graphNodes", attribute_values: "attributeValues",
    collection_members: "collectionMembers", role_players: "rolePlayers", statements: "statements",
  } as const;
  const policy = (limits: any): Record<string, number> => Object.fromEntries(
    Object.entries(dimensions).map(([name, property]) => [name, Number(limits[property])]),
  );
  const defaults = policy(historical);
  // Every dimension but the statement count may be raised past its default
  // and is kept as given.
  const raisable = Object.entries(dimensions).filter(([name]) => name !== "statements");
  const plus = new QueryExecutionResourceLimits(Object.fromEntries(
    raisable.map(([name, property]) => [property, BigInt(defaults[name] + 1)]),
  ));
  const zero = new QueryExecutionResourceLimits(Object.fromEntries(
    Object.values(dimensions).map((property) => [property, 0n]),
  ));
  // Past a supported maximum a value is refused by name, never clamped.
  let pastMaximumRefused = false;
  try {
    new QueryExecutionResourceLimits({ statements: 4097n });
  } catch (error) {
    pastMaximumRefused = String((error as Error).message).includes("statements");
  }
  // A membership answers its member: a budget of no role players refuses it.
  const noPlayers = db.withLimits(new QueryExecutionResourceLimits({ rolePlayers: 0n }));
  let refused: any;
  await assert.rejects(
    noPlayers.read(Membership.where(Membership.iid.eq(membership)).one()),
    (error) => { refused = error; return true; },
  );
  return {
    defaults,
    plus_one_kept_all: raisable.every(([name, property]) => Number(plus[property]) === defaults[name] + 1)
      && plus.statements === undefined,
    past_maximum_refused: pastMaximumRefused,
    zero_tightening_all: Object.values(policy(zero)).every((value) => value === 0),
    enforced: {
      dimension: "role_players",
      category: refused.category,
      code: refused.code,
      no_partial_result: true,
    },
  };
}

/**
 * Every queries lane both connections answer, read with step statements on
 * `db`. `requests` counts the proxy's exchanges; it is absent on the direct
 * connection, where the capture build records each labelled read's plans as
 * that twin call.
 */
async function sdkQueriesObserve(
  generated: any,
  db: any,
  iids: ReadonlyMap<string, IidValue>,
  requests?: () => number,
): Promise<Record<string, Record<string, unknown>>> {
  const {
    Employee, Membership, NetworkLink, Person,
    collect, count, cross, max, mean, median, min, plan, qualifyingScore, reachable, select, std, sum,
  } = generated;
  const iid = (name: string): IidValue => iids.get(name)!;
  const adaOrDana = Person.identifier.eq("query-ada").or(Person.identifier.eq("query-dana"));
  const people = Person.where(adaOrDana);
  const read = async (call: string | undefined, query: unknown): Promise<any> => {
    const traced = call !== undefined && requests === undefined;
    if (traced) modelPlanMark(call);
    try {
      return await db.read(query);
    } finally {
      if (traced) modelPlanMark();
    }
  };
  const keys = async (call: string, query: any): Promise<string[]> =>
    sdkQueriesKeys(await read(call, query.sort(Person.identifier)));
  const observed: Record<string, Record<string, unknown>> = {};

  const ada = await read("model_values_and_references.person", Person.get("query-ada").one());
  const membership = await read(
    "roles.membership",
    Membership.where(Membership.iid.eq(iid("query-membership"))).one(),
  );
  const link = await read("roles.network", NetworkLink.get("query-link").one());
  const scalars: Record<string, any> = {
    boolean: ada.valBool,
    date: ada.valDate,
    datetime: ada.valDatetime,
    datetime_tz: ada.valDatetimeTz,
    decimal: ada.valDecimal,
    double: ada.valDouble,
    duration: ada.valDuration,
    long: ada.score,
    string: ada.identifier,
  };
  observed.model_values_and_references = {
    aliases: ada.aliases.map((alias: any) => alias.value),
    key: sdkQueriesKey(ada),
    model: sdkQueriesModel(ada),
    nickname: ada.nickname.value,
    reference: sdkQueriesModelKey(membership.member),
    scalar_domains: Object.keys(scalars).filter((domain) => scalars[domain]?.value != null),
  };

  observed.owner_iid_set = {
    owner_field: "score",
    owner_keys: await keys("owner_iid_set.owner_keys", people.where(Person.score.isPresent())),
    optional_field: "nickname",
    optional_present_keys: await keys(
      "owner_iid_set.optional_present_keys",
      people.where(Person.nickname.isPresent()),
    ),
    iid_set_keys: await keys(
      "owner_iid_set.iid_set_keys",
      Person.where(Person.iid.in([iid("query-ada"), iid("query-dana")])),
    ),
  };

  const staff = Employee.identifier.eq("query-employee").or(Employee.identifier.eq("query-manager"));
  observed.exact_subtypes = {
    declared_model: "employee",
    exact: (await read("exact_subtypes.exact", Employee.exact().where(staff).sort(Employee.identifier)))
      .map(sdkQueriesModelKey),
    subtypes: (await read("exact_subtypes.subtypes", Employee.where(staff).sort(Employee.identifier)))
      .map(sdkQueriesModelKey),
  };

  // foo__bar and score__gte become fooBar and scoreGte in this package.
  const filtered = people.where(Person.fooBar.eq(138n).and(Person.scoreGte.eq(40n)));
  const [number, conflict] = await read("single_type_filter.staged", (tx: Tx<"read">) => [
    tx.stage(filtered.count()), tx.stage(people.where(Person.fooBar.eq(145n).and(Person.scoreGte.eq(45n))).exists()),
  ]);
  observed.single_type_filter = {
    eq: await keys("single_type_filter.eq", people.where(Person.fooBar.eq(138n))),
    ne: await keys("single_type_filter.ne", people.where(Person.fooBar.ne(138n))),
    lt: await keys("single_type_filter.lt", people.where(Person.fooBar.lt(138n))),
    le: await keys("single_type_filter.le", people.where(Person.fooBar.le(138n))),
    gt: await keys("single_type_filter.gt", people.where(Person.fooBar.gt(138n))),
    ge: await keys("single_type_filter.ge", people.where(Person.fooBar.ge(138n))),
    first: sdkQueriesKey(await read("single_type_filter.first", filtered.sort(Person.identifier).first())),
    count: Number(number),
    exists_conflict: conflict,
  };
  observed.scalar_boolean = {
    and_keys: await keys("scalar_boolean.and", people.where(Person.score.ge(40n).and(Person.valBool.eq(true)))),
    or_keys: await keys("scalar_boolean.or", people),
    not_keys: await keys("scalar_boolean.not", people.where(Person.valBool.eq(true).not())),
    field_comparison_keys: await keys(
      "scalar_boolean.field_comparison",
      people.where(Person.score.ge(Person.scoreGte)),
    ),
  };

  observed.roles = {
    membership: {
      relation: sdkQueriesModel(membership),
      role: "member",
      players: [sdkQueriesModelKey(membership.member)],
    },
    network_link: {
      relation: sdkQueriesModel(link),
      origin: sdkQueriesKey(link.origin),
      destination: sdkQueriesKey(link.destination),
      participants: sdkQueriesKeys(link.participant).sort(compareText),
    },
  };

  // Dana is one network-link hop from Ada, origin to destination.
  const [source, target] = [Person.get("query-ada"), Person.where(Person.identifier.eq("query-dana"))];
  const oneHop = reachable(source, target, NetworkLink, NetworkLink.origin, NetworkLink.destination, { minimum: 1, maximum: 1 });
  const [[start, end]] = await read(undefined, select(source, target.where(oneHop)));

  // Inside `not` and an `or` branch, as raw TypeQL answers on 3.16: Ada
  // reaches Dana in one hop and herself in none; no person is the
  // employee, so that branch adds nobody.
  const fromAda = async (condition: (ada: any, someone: any) => any): Promise<string[]> => {
    const [ada, someone] = [Person.get("query-ada"), Person.all()];
    const rows = await read(undefined, select(ada, someone.where(condition(ada, someone))));
    return rows.map(([, other]: readonly any[]) => sdkQueriesKey(other)).sort(compareText);
  };
  const hops = (ada: any, someone: any, minimum: number, maximum: number) =>
    reachable(ada, someone, NetworkLink, NetworkLink.origin, NetworkLink.destination, { minimum, maximum });
  const employee = Person.identifier.eq("query-employee");
  assert.deepEqual(await fromAda((ada, someone) => hops(ada, someone, 1, 1).not()), ["query-ada"]);
  assert.deepEqual(await fromAda((ada, someone) => hops(ada, someone, 0, 2).not()), []);
  assert.deepEqual(await fromAda((ada, someone) => hops(ada, someone, 1, 1).or(employee)), ["query-dana"]);
  assert.deepEqual(
    await fromAda((ada, someone) => hops(ada, someone, 0, 2).or(employee)),
    ["query-ada", "query-dana"],
  );
  const [left, right] = [Person.where(adaOrDana), Person.where(adaOrDana)];
  observed.topology = {
    reachable: [{ from: sdkQueriesKey(start), to: sdkQueriesKey(end), max_hops: 1 }],
    cross_join_pairs: (await read(
      "topology.cross_join",
      cross(left, right).sort(left.identifier, right.identifier),
    )).map(([a, b]: readonly any[]) => [sdkQueriesKey(a), sdkQueriesKey(b)]),
  };

  // The link's origin with its participants collected: TypeDB orders no
  // collected list, so the members compare as a set.
  const [origin, participant] = [Person.all(), Person.all()];
  const linked = NetworkLink.where(NetworkLink.iid.eq(iid("query-link")), NetworkLink.origin.eq(origin));
  const [[firstOrigin, members]] = await read(
    "selection_shapes.positional",
    plan(linked, select(origin, collect(participant.where(linked.participant.eq(participant))))),
  );
  observed.selection_shapes = {
    positional: [sdkQueriesKey(firstOrigin), sdkQueriesKeys(members).sort(compareText)],
    collected_distinct: new Set(members.map((member: any) => member.iid.toString())).size === members.length,
  };

  const before = requests?.() ?? 0;
  const one = sdkQueriesKey(await read("terminals.one", Person.where(Person.identifier.eq("query-dana")).one()));
  if (requests !== undefined) {
    observed.remote_one_exchange = { exchange_count: requests() - before, terminal: "one" };
  }
  const [offset, limit] = [0, 1];
  observed.terminals = {
    one,
    first: sdkQueriesKey(await read("terminals.first", people.sort(Person.identifier).first())),
    rows: sdkQueriesKeys(await read("terminals.rows", people.sort(Person.identifier).limit(2))),
    page: {
      items: sdkQueriesKeys(await read("terminals.page", people.sort(Person.identifier).offset(offset).limit(limit))),
      offset,
      limit,
    },
    count: Number(await read("terminals.count", people.count())),
    exists: await read("terminals.exists", people.exists()),
  };

  const [counted, total, low, high, average, middle, spread] = await read(
    "grouped_reducer.global",
    people.reduce(
      count(),
      sum(people.score),
      min(people.score),
      max(people.score),
      mean(people.score),
      median(people.score),
      std(people.score),
    ),
  );
  // A binding key groups by the person, TypeDB's `groupby $p`.
  const byPerson = await read("grouped_reducer.binding", people.groupBy(people).reduce(count()));
  const byScore = await read("grouped_reducer.field", people.groupBy(people.score).reduce(count()));
  const byPair = await read(
    "grouped_reducer.field_tuple",
    people.groupBy(people.score, people.scoreGte).reduce(count()),
  );
  const bits = (value: number): string => {
    const bytes = Buffer.alloc(8);
    bytes.writeDoubleBE(value);
    return bytes.toString("hex");
  };
  const byKey = (a: { key: number | number[] }, b: { key: number | number[] }): number => {
    const [x, y] = [[a.key].flat(), [b.key].flat()];
    const index = x.findIndex((value, at) => value !== y[at]);
    return index < 0 ? 0 : x[index] - y[index];
  };
  observed.grouped_reducer = {
    reducers: {
      count: Number(counted),
      sum: Number(total),
      min: Number(low),
      max: Number(high),
      mean_bits: bits(average),
      median_bits: bits(middle),
      std_bits: bits(spread),
    },
    groups: {
      binding: byPerson
        .map(([person, [n]]: any) => ({ ...sdkQueriesModelKey(person), count: Number(n) }))
        .sort((a: { key: string }, b: { key: string }) => compareText(a.key, b.key)),
      field: byScore
        .map(([score, [n]]: any) => ({ key: Number(score.value), count: Number(n) }))
        .sort(byKey),
      field_tuple: byPair
        .map(([[score, floor], [n]]: any) => ({ key: [Number(score.value), Number(floor.value)], count: Number(n) }))
        .sort(byKey),
    },
  };

  observed.hydrated_result = {
    rows: (await read(undefined, Membership.where(Membership.iid.eq(iid("query-membership")))))
      .map((row: any) => ({ model: sdkQueriesModel(row), roles: { member: [sdkQueriesModelKey(row.member)] } })),
  };

  const operand = 40;
  observed.scalar_domain = {
    domain: "long",
    operator: "gte",
    operand,
    keys: await keys("scalar_domain.rows", people.where(Person.score.ge(BigInt(operand)))),
  };

  const minimum = 30;
  observed.schema_function = {
    minimum,
    values: (await read(
      "schema_function.simple",
      people.where(qualifyingScore(people, BigInt(minimum)).ge(people.score)).sort(Person.identifier),
    )).map((row: any) => Number(row.score.value)),
    nested_values: (await read(
      "schema_function.nested",
      people.where(qualifyingScore(people, qualifyingScore(people, BigInt(minimum))).ge(people.score))
        .sort(Person.identifier),
    )).map((row: any) => Number(row.score.value)),
  };

  observed.resource_limits = await sdkQueriesResourceLimits(generated, db, iid("query-membership"));
  return observed;
}
/** Name the twin call whose plans the capture build records next; "" ends it. */
function modelPlanMark(name = ""): void {
  const path = process.env.TYPE_BRIDGE_TEST_PLAN_CAPTURE_LABEL;
  if (path !== undefined) writeFileSync(path, name.includes(".") ? name : name ? `unkeyed_entity_iid_lifecycle.${name}` : "");
}

function modelPlanIdentity(name: string, iid: IidValue): void {
  const path = process.env.TYPE_BRIDGE_TEST_PLAN_CAPTURE_RECORDS;
  if (path !== undefined) appendFileSync(path, `${JSON.stringify([name, iid])}\n`);
}

type StoredRow = { readonly iid: IidValue };
type ModelsDatabase = ReturnType<typeof connectIntegration>;

function sameIdentities(stored: StoredRow[], inserted: StoredRow[]): boolean {
  const iids = new Set(stored.map(({ iid }) => iid.toString()));
  return stored.length === inserted.length && inserted.every(({ iid }) => iids.delete(iid.toString()));
}

async function sdkModelsDeleteByIid(db: ModelsDatabase, model: any, ref: string, first: StoredRow, second: StoredRow) {
  const target = model.where(model.iid.eq(first.iid));
  const deleted = await db.write<StoredRow[]>(target.delete());
  const deletion = {
    ref,
    deleted: sameIdentities(deleted, [first]),
    read_after_delete: (await db.read(target.first())) !== null,
    count_after: Number(await db.read(model.all().count())),
    missing_identity_noop: (await db.write<StoredRow[]>(target.delete())).length === 0,
  };
  await db.write(model.where(model.iid.eq(second.iid)).delete());
  return { delete_by_identity: deletion, count_after_cleanup: Number(await db.read(model.all().count())) };
}

async function sdkModelsUnkeyedCounter({ Counter }: any, db: ModelsDatabase) {
  type CounterRow = StoredRow & { readonly counterValue: { readonly value: bigint } };
  assert.equal(Counter.get, undefined);
  assert.equal(typeof Counter.put, "function");
  const refs = ["counter-left", "counter-right"];
  const counters = await db.write<CounterRow[]>(Counter.insert([{ counterValue: 1n }, { counterValue: 2n }]));
  assert.equal(counters.length, refs.length);
  const [left, right] = counters;
  modelPlanIdentity(refs[0], left.iid);
  modelPlanIdentity(refs[1], right.iid);
  const stored = await db.read<CounterRow[]>(Counter.where(Counter.iid.in([left.iid, right.iid])));
  modelPlanMark("count");
  const count = await db.read<bigint>(Counter.all().count());
  modelPlanMark();

  const target = Counter.where(Counter.iid.eq(left.iid));
  const found = await db.read<CounterRow | null>(target.first());
  assert.ok(found);
  modelPlanMark("update");
  const updated = await db.write<CounterRow[]>(target.set({ counterValue: 11n }));
  modelPlanMark();
  modelPlanMark("get_by_iid");
  const after = await db.read<CounterRow | null>(target.first());
  modelPlanMark();
  assert.ok(after);

  // A read block stages a count, but exposes no reusable borrowed session.
  let read!: Tx<"read">;
  modelPlanMark("borrowed_transaction_lifecycle.staged_count");
  const [countAfter] = await db.read((tx) => {
    read = tx;
    return [tx.stage<bigint>(Counter.all().count())];
  });
  modelPlanMark();
  assert.equal("close" in read, false);
  assert.equal("state" in read, false);
  assert.throws(() => read.stage(Counter.all()), { category: "transaction", code: "transaction_closed" });

  return {
    model: "counter", identity_kind: "iid",
    insert: { refs, count_after: Number(count), canonical_identity_retained: sameIdentities(stored, counters) },
    get_by_identity: { ref: refs[0], found: found !== null, value: String(found.counterValue.value) },
    update_by_identity: {
      ref: refs[0], value_before: String(found.counterValue.value), value_after: String(after.counterValue.value),
      identity_preserved: sameIdentities(updated, [left]) && after.iid.equals(left.iid),
      count_after: Number(countAfter),
    },
    ...await sdkModelsDeleteByIid(db, Counter, refs[0], left, right),
  };
}

async function sdkModelsUnkeyedMembership({ Person, Robot, Membership }: any, db: ModelsDatabase) {
  type MembershipRow = StoredRow & { readonly member: { readonly identifier: { readonly value: string } } };
  assert.equal(Membership.get, undefined);
  assert.equal(typeof Membership.put, "function");
  const ada = Person.get("data-ada");
  const dana = Person.get("data-dana");
  const refs = ["membership-ada", "membership-robot"];
  const memberships = await db.write<MembershipRow[]>(Membership.insert([{ member: ada }, { member: Robot.get(7n) }]));
  assert.equal(memberships.length, refs.length);
  const [first, second] = memberships;
  const stored = await db.read<MembershipRow[]>(Membership.all());
  const count = () => db.read<bigint>(Membership.all().count());
  const inserted = { refs, count_after: Number(await count()), canonical_identity_retained: sameIdentities(stored, memberships) };
  const byIid = Membership.where(Membership.iid.eq(first.iid));
  const found = await db.read<MembershipRow | null>(byIid.first());
  assert.ok(found);
  const before = { member: [found.member.identifier.value] };
  // TypeDB refuses member on a polymorphic match because employment specialises it as employee.
  const target = Membership.exact().where(Membership.iid.eq(first.iid));
  const [relinked] = await db.write((tx) => {
    tx.stage(target.unlink({ member: ada }));
    return [tx.stage<MembershipRow[]>(target.link({ member: dana }))];
  });
  const after = await db.read<MembershipRow>(byIid.one());
  return {
    model: "membership", identity_kind: "iid", insert: inserted,
    get_by_identity: { ref: refs[0], found: found !== null, roles: before },
    update_by_identity: {
      ref: refs[0], roles_before: before, roles_after: { member: [after.member.identifier.value] },
      identity_preserved: sameIdentities(relinked, [first]) && after.iid.equals(first.iid),
      count_after: Number(await count()),
    },
    ...await sdkModelsDeleteByIid(db, Membership, refs[0], first, second),
  };
}

function sdkModelsPersonFields(identifier: string) {
  return {
    identifier, score: 30n, valBool: true, valConstrained: 20n,
    valDate: new Date("2026-08-14T00:00:00Z"), valDatetime: new Date("2026-08-14T12:34:56Z"),
    valDatetimeTz: new Date("2026-08-14T12:34:56Z"), valDecimal: "3.5", valDouble: 3.5, valDuration: "PT3S",
  };
}

function sdkModelsPerson(Person: any, identifier: string, verb: "insert" | "put" = "insert") {
  return Person[verb](sdkModelsPersonFields(identifier));
}

/** Run one write and count the provider records it emits. */
async function sdkModelsProviderCalls<T>(send: () => Promise<T>): Promise<[T, number]> {
  const { debug, setDebugListener } = await import(pathToFileURL(resolve(NODE_RUNTIME_PACKAGE, "dist/public.js")).href);
  let calls = 0;
  setDebugListener((event: { name: string }) => {
    if (event.name === "type_bridge.io.provider") calls += 1;
  });
  try {
    const result = await send();
    await debug.flush();
    return [result, calls];
  } finally {
    setDebugListener(null);
  }
}

async function sdkModelsCause(write: Promise<unknown>): Promise<Record<string, unknown>> {
  let cause: Record<string, unknown> | undefined;
  await assert.rejects(write, (error: any) => {
    cause = { category: error.category, code: error.code };
    return true;
  });
  return cause!;
}

function sdkModelsAnswered(rows: readonly StoredRow[], refs: ReadonlyMap<string, IidValue>): string[] {
  return rows.map(({ iid }) => [...refs].find(([, value]) => value.equals(iid))?.[0] ?? "unrequested").sort(compareText);
}

/** Ada and Dana written in one write. Person owns an ordered list, so every SDK writes its rows one statement each. */
async function sdkModelsEntityBatch({ Person }: any, db: ModelsDatabase) {
  type PersonRow = StoredRow & { readonly identifier: { readonly value: string } };
  const refs = ["data-ada", "data-dana"];
  const rows = async (verb: "insert" | "put", keys: readonly string[]) =>
    ((await db.write((tx) => keys.map((key) => tx.stage<PersonRow[]>(sdkModelsPerson(Person, key, verb))))) as PersonRow[][]).flat();
  const stored = async (keys: readonly string[]) => {
    const present = [];
    for (const key of keys) if (await db.read<boolean>(Person.get(key).exists())) present.push(key);
    return present;
  };
  const [empty, emptyCalls] = await sdkModelsProviderCalls(() => rows("insert", []));
  // Two rows with one key: TypeDB refuses the commit and keeps neither.
  const duplicate = await sdkModelsCause(rows("insert", ["data-ada", "data-ada"]));
  const duplicateKept = await stored(["data-ada"]);
  const [inserted, insertCalls] = await sdkModelsProviderCalls(() => rows("insert", refs));
  assert.ok(insertCalls > 0, "the records count a write that sends");
  const [ada, dana] = inserted;
  await db.write(Person.where(Person.iid.eq(dana.iid)).delete());
  // Put matches Ada as stored and inserts Dana.
  const put = await rows("put", refs);
  await sdkModelsCause(rows("insert", ["data-prefix", "data-ada"]));
  return {
    empty: { result_count: empty.length, provider_calls: emptyCalls },
    insert: { input_order: refs, result_order: inserted.map((row) => row.identifier.value), persisted_keys: await stored(refs) },
    duplicate_key: { key: "data-ada", ...duplicate, persisted_keys: duplicateKept },
    put: {
      input_order: refs, result_order: put.map((row) => row.identifier.value),
      stored_keys: await stored(refs), existing_iid_kept: put[0].iid.equals(ada.iid),
    },
    late_failure: { persisted_keys: await stored(["data-prefix"]) },
  };
}

/** Every link's key with its origin's and destination's keys, read through player columns. */
async function sdkModelsLinkPlayers({ Person, NetworkLink, select }: any, db: ModelsDatabase): Promise<string[][]> {
  type Keyed = { readonly identifier: { readonly value: string } };
  const origin = Person.all();
  const destination = Person.all();
  const linked = NetworkLink.where(NetworkLink.origin.eq(origin), NetworkLink.destination.eq(destination));
  const rows = await db.read<[Keyed, Keyed, Keyed][]>(select(linked, origin, destination));
  return rows.map((row) => row.map((value) => value.identifier.value)).sort((left, right) => compareText(left[0], right[0]));
}

/** Two links between Ada and Dana in one statement, then updated and deleted by IID. */
async function sdkModelsRelationBatch(generated: any, db: ModelsDatabase) {
  type LinkRow = StoredRow & { readonly identifier: { readonly value: string }; readonly nickname: { readonly value: string } | null };
  const { Person, NetworkLink } = generated;
  const ada = Person.get("data-ada");
  const dana = Person.get("data-dana");
  const refs = ["link-forward", "link-return"];
  const keys = ["data-link-forward", "data-link-return"];
  const links = (verb: "insert" | "put", ...rows: [string, unknown, unknown][]) =>
    db.write<LinkRow[]>(NetworkLink[verb](rows.map(([identifier, origin, destination]) => ({ identifier, origin, destination }))));
  const stored = async (wanted: readonly string[]) => {
    const present = [];
    for (const key of wanted) if (await db.read<boolean>(NetworkLink.get(key).exists())) present.push(key);
    return present;
  };
  const ref = (row: LinkRow) => refs[keys.indexOf(row.identifier.value)];
  const forward: [string, unknown, unknown] = ["data-link-forward", ada, dana];
  const back: [string, unknown, unknown] = ["data-link-return", dana, ada];
  const [empty, emptyCalls] = await sdkModelsProviderCalls(() => links("insert"));
  const duplicate = await sdkModelsCause(links("insert", forward, ["data-link-forward", dana, ada]));
  const duplicateKept = await stored(["data-link-forward"]);
  modelPlanMark("relation_batch_insert_put.insert");
  const [inserted, insertCalls] = await sdkModelsProviderCalls(() => links("insert", forward, back));
  modelPlanMark();
  assert.ok(insertCalls > 0, "the records count a write that sends");
  inserted.forEach((row, index) => modelPlanIdentity(refs[index], row.iid));
  const persisted = await stored(keys);
  await db.write(NetworkLink.where(NetworkLink.iid.eq(inserted[1].iid)).delete());
  // Put matches the forward link as stored and inserts the return link.
  modelPlanMark("relation_batch_insert_put.put");
  const put = await links("put", forward, back);
  modelPlanMark();
  put.forEach((row, index) => modelPlanIdentity(refs[index], row.iid));
  const players = await sdkModelsLinkPlayers(generated, db);
  await sdkModelsCause(links("insert", ["data-link-prefix", ada, dana], ["data-link-forward", dana, ada]));
  const insertPut = {
    empty: { result_count: empty.length, provider_calls: emptyCalls },
    insert: { input_order: refs, result_order: inserted.map(ref), persisted_keys: persisted },
    duplicate_key: { key: "data-link-forward", ...duplicate, persisted_keys: duplicateKept },
    put: {
      input_order: refs, result_order: put.map(ref), stored_keys: await stored(keys),
      existing_iid_kept: put[0].iid.equals(inserted[0].iid),
      roles_preserved: JSON.stringify(players) === JSON.stringify([
        ["data-link-forward", "data-ada", "data-dana"], ["data-link-return", "data-dana", "data-ada"],
      ]),
    },
    late_failure: { persisted_keys: await stored(["data-link-prefix"]) },
  };

  const iids = new Map(put.map((row, index) => [refs[index], row.iid]));
  const targets = NetworkLink.where(NetworkLink.iid.in([...iids.values()]));
  modelPlanMark("relation_batch_update_delete_atomic.update");
  const updated = await db.write<LinkRow[]>(targets.set({ nickname: "Ada" }));
  modelPlanMark();
  const after = await db.read<LinkRow[]>(targets);
  const update = {
    identity_kind: "iid", requested: refs, answered: sdkModelsAnswered(updated, iids),
    replacement_complete: after.length === 2 && after.every((row) => row.nickname?.value === "Ada"),
    roles_preserved: JSON.stringify(await sdkModelsLinkPlayers(generated, db)) === JSON.stringify(players),
  };
  modelPlanMark("relation_batch_update_delete_atomic.delete");
  const deleted = await db.write<LinkRow[]>(targets.delete());
  modelPlanMark();
  const deletion = {
    requested: refs, answered: sdkModelsAnswered(deleted, iids),
    all_targets_absent: (await db.read<LinkRow[]>(targets)).length === 0,
    missing_identity_noop: (await db.write<LinkRow[]>(targets.delete())).length === 0,
  };
  return [insertPut, { update, delete_success: deletion }] as const;
}

/** Two counters updated and deleted by IID, each in one statement. */
async function sdkModelsCounterBatch({ Counter }: any, db: ModelsDatabase) {
  type CounterRow = StoredRow & { readonly counterValue: { readonly value: bigint } };
  const refs = ["counter-left", "counter-right"];
  modelPlanMark("insert");
  const counters = await db.write<CounterRow[]>(Counter.insert([{ counterValue: 1n }, { counterValue: 2n }]));
  modelPlanMark();
  const iids = new Map(counters.map((row, index) => [refs[index], row.iid]));
  for (const [name, iid] of iids) modelPlanIdentity(name, iid);
  const targets = Counter.where(Counter.iid.in([...iids.values()]));
  modelPlanMark("entity_batch_update_delete_atomic.update");
  const updated = await db.write<CounterRow[]>(targets.set({ counterValue: 22n }));
  modelPlanMark();
  const after = await db.read<CounterRow[]>(targets);
  const update = {
    identity_kind: "iid", requested: refs, answered: sdkModelsAnswered(updated, iids),
    replacement_complete: after.length === 2 && after.every((row) => row.counterValue.value === 22n),
  };
  modelPlanMark("delete");
  const deleted = await db.write<CounterRow[]>(targets.delete());
  modelPlanMark();
  const deletion = {
    requested: refs, answered: sdkModelsAnswered(deleted, iids),
    all_targets_absent: (await db.read<CounterRow[]>(targets)).length === 0,
    missing_identity_noop: (await db.write<CounterRow[]>(targets.delete())).length === 0,
  };
  return { update, delete_success: deletion };
}


async function sdkModelsStepBlocks({ Person }: any, db: ModelsDatabase) {
  const visible = (key: string) => db.read<boolean>(Person.get(key).exists());
  // The callback is synchronous. Nothing is sent until it returns, so take
  // the outside reads immediately before and after each block.
  const beforeCommit = await visible("data-commit");
  const [inside] = await db.write((tx) => {
    tx.stage(sdkModelsPerson(Person, "data-commit"));
    return [tx.stage<boolean>(Person.get("data-commit").exists())];
  });
  const afterCommit = await visible("data-commit");
  await db.write(Person.get("data-commit").delete());

  const beforeRollback = await visible("data-rollback");
  const sentinel = new Error("rollback sentinel");
  let pending!: Staged<boolean>;
  await assert.rejects(db.write((tx) => {
    tx.stage(sdkModelsPerson(Person, "data-rollback"));
    pending = tx.stage<boolean>(Person.get("data-rollback").exists());
    throw sentinel;
  }), (error) => error === sentinel);
  const afterRollback = await visible("data-rollback");
  // Results come only from a successful block: a staged token has no
  // result accessor, so the staged result after a rollback is a Node gap.
  assert.equal("result" in pending, false);

  // A second data-ada breaks its key: the commit rejects with that failure,
  // and the statement after it is not sent.
  let later!: Staged<unknown>;
  let firstCause: unknown;
  await assert.rejects(db.write((tx) => {
    tx.stage(sdkModelsPerson(Person, "data-ada"));
    later = tx.stage(sdkModelsPerson(Person, "data-poison"));
    return [later];
  }), (error: any) => {
    firstCause = { category: error.category, code: error.code };
    return true;
  });
  assert.equal("result" in later, false);
  return {
    commit_visibility: {
      before_commit: { same_transaction_visible: inside, outside_transaction_visible: beforeCommit },
      after_commit: { outside_transaction_visible: afterCommit },
    },
    rollback_visibility: {
      before_rollback: { outside_transaction_visible: beforeRollback },
      after_rollback: { outside_transaction_visible: afterRollback },
    },
    poison: { first_cause: firstCause, later_persisted: await visible("data-poison") },
  };
}

/** Plan twins of a person and a link whose ordered list and role stay empty. */
async function sdkModelsEmptyOrderedPlans({ Person, NetworkLink }: any, db: ModelsDatabase): Promise<void> {
  type Row = StoredRow & { readonly aliases?: readonly unknown[]; readonly participant?: readonly unknown[] };
  const traced = async <T>(call: string, send: () => Promise<T>): Promise<T> => {
    modelPlanMark(`ordered_distinct_collections.${call}`);
    try {
      return await send();
    } finally {
      modelPlanMark();
    }
  };
  const [ada] = await traced("entity_insert", () => db.write<Row[]>(sdkModelsPerson(Person, "data-ada")));
  modelPlanIdentity("data-ada", ada.iid);
  const person = Person.where(Person.iid.eq(ada.iid));
  const [putPerson] = await traced("entity_put", () => db.write<Row[]>(sdkModelsPerson(Person, "data-ada", "put")));
  assert.ok(putPerson.iid.equals(ada.iid));
  assert.equal(await traced("entity_count", () => db.read<bigint>(Person.all().count())), 1n);
  await traced("entity_update", () => db.write(person.set({ score: 30n })));
  assert.deepEqual((await traced("entity_read", () => db.read<Row>(person.one()))).aliases, []);
  // One holder plays both roles, as Rust spells it, so the twins agree.
  const holder = Person.get("data-ada");
  const linkRow = { identifier: "data-link-forward", origin: holder, destination: holder };
  const [link] = await traced("role_insert", () => db.write<Row[]>(NetworkLink.insert(linkRow)));
  modelPlanIdentity("link-forward", link.iid);
  const linked = NetworkLink.where(NetworkLink.iid.eq(link.iid));
  const [putLink] = await traced("role_put", () => db.write<Row[]>(NetworkLink.put(linkRow)));
  assert.ok(putLink.iid.equals(link.iid));
  assert.equal(await traced("role_count", () => db.read<bigint>(NetworkLink.all().count())), 1n);
  await traced("role_update", () => db.write(linked.set({ nickname: "Ada" })));
  assert.deepEqual((await traced("role_read", () => db.read<Row>(linked.one()))).participant, []);
  // Steps refuse a non-empty ordered list or role.
  for (const refused of [
    () => db.write(Person.insert({ ...sdkModelsPersonFields("data-ordered"), aliases: ["unsupported"] })),
    () => db.write(NetworkLink.insert({ ...linkRow, identifier: "data-link-ordered", participant: holder })),
  ]) {
    const cause = await traced("refused_nonempty", () => sdkModelsCause(refused()));
    assert.deepEqual(cause, { category: "unsupported_capability", code: "query_plan_ordered_collection_unsupported" });
  }
  await traced("role_delete", () => db.write(linked.delete()));
  await traced("entity_delete", () => db.write(person.delete()));
  assert.equal(await db.read<bigint>(Person.all().count()), 0n);
}

function run(command: string, args: readonly string[], cwd: string): void {
  const result = spawnSync(command, args, {
    cwd,
    env: {
      ...process.env,
      TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE: REMOTE_PROFILE,
    },
    stdio: "inherit",
  });
  if (result.error !== undefined) {
    throw result.error;
  }
  if (result.status !== 0) {
    throw new Error(`${command} exited with status ${result.status ?? "unknown"}`);
  }
}

function oneWritten(result: {
  readonly count: number;
  readonly items: readonly any[];
  readonly item: any;
}): any {
  assert.equal(result.count, 1);
  assert.equal(result.items.length, 1);
  assert.equal(result.item, result.items[0]);
  assert.notEqual(result.item, null);
  return result.item;
}

function assertIid(value: unknown): asserts value is IidValue {
  assert.ok(value instanceof Iid);
  assert.match((value as IidValue).toString(), /^0x[0-9a-fA-F]+$/);
}

// Iid stores private state, so deepStrictEqual alone cannot compare its value.
function iidValues(value: any): any {
  if (value instanceof Iid) return value.toString();
  if (Array.isArray(value)) return value.map(iidValues);
  if (value instanceof Set) return new Set([...value].map(iidValues));
  if (value !== null && typeof value === "object" && Object.getPrototypeOf(value) === Object.prototype) {
    return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, iidValues(item)]));
  }
  return value;
}

function assertIidsEqual(actual: unknown, expected: unknown): void {
  assert.deepEqual(iidValues(actual), iidValues(expected));
}

async function freePort(): Promise<number> {
  if (process.env.SMOKE_PORT !== undefined) return Number(process.env.SMOKE_PORT);
  return new Promise((resolvePort, reject) => {
    const server = net.createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      if (address === null || typeof address === "string") {
        server.close(() => reject(new TypeError("failed to reserve a remote query port")));
        return;
      }
      server.close((error) => error === undefined ? resolvePort(address.port) : reject(error));
    });
  });
}

async function waitForPort(port: number, child: ChildProcess, timeoutMs: number): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) {
      throw new Error(`generated remote query server exited with code ${child.exitCode}`);
    }
    const connected = await new Promise<boolean>((resolveConnection) => {
      const socket = net.createConnection({ host: "127.0.0.1", port });
      socket.once("connect", () => {
        socket.destroy();
        resolveConnection(true);
      });
      socket.once("error", () => resolveConnection(false));
    });
    if (connected) return;
    await new Promise((resolveWait) => setTimeout(resolveWait, 100));
  }
  throw new Error("timed out waiting for generated remote query server");
}

test("sdk report identity follows the profile matrix", () => {
  for (const suite of SDK_SUITES) {
    const profiles = Object.keys(sdkProfileMatrix(suite));
    const catalogProfile = JSON.parse(
      readFileSync(resolve(ROOT, sdkContractRelative(suite, "catalog")), "utf8"),
    ).fixture.semantic_profile;
    assert.ok(profiles.includes(catalogProfile));
    assert.equal(sdkProfileIdentity(suite, undefined, {}).semanticProfile, catalogProfile);
    assert.equal(
      sdkProfileIdentity(suite, undefined, { [SEMANTIC_PROFILE_ENV]: "" }).semanticProfile,
      catalogProfile,
    );
    const servers = profiles.map((profile) => sdkProfileIdentity(suite, profile, {}).liveServerVersion);
    for (const profile of profiles) {
      const identity = sdkProfileIdentity(suite, undefined, { [SEMANTIC_PROFILE_ENV]: profile });
      assert.equal(identity.semanticProfile, profile);
      assert.equal(identity.expectedFingerprints === undefined, !["queries", "models"].includes(suite));
      assert.doesNotThrow(() => requireSdkServerVersion(identity, identity.liveServerVersion));
      for (const detected of [null, ...servers.filter((server) => server !== identity.liveServerVersion)]) {
        assert.throws(
          () => requireSdkServerVersion(identity, detected),
          /actual detected TypeDB server version/,
        );
      }
    }
    assert.throws(
      () => sdkProfileIdentity(suite, "typedb-0.0.0/v1"),
      /has no profile-matrix entry/,
    );
  }
});

test("generated profile server gate follows the package profile", () => {
  assert.doesNotThrow(() => requireProfileServerVersion("typedb-3.13.6/v1", "3.16.0-rc1", {}));
  assert.doesNotThrow(() => requireProfileServerVersion("typedb-3.13.6/v1", "3.16.0-rc1", { TYPE_BRIDGE_EXPECTED_SERVER_VERSION: "3.16.0-rc1" }));
  for (const detected of [null, "3.12.3", "3.13.6", "3.14.0"] as const) {
    assert.throws(
      () => requireProfileServerVersion("typedb-3.13.6/v1", detected, {}),
      /actual detected TypeDB server version 3\.16\.0-rc1/,
    );
  }
  for (const [retired, server] of [[`typedb-3.${12 - 1}.5/v1`, `3.${12 - 1}.5`], ["typedb-3.12.1/v1", "3.12.3"]]) {
    assert.throws(
      () => requireProfileServerVersion(retired, server, {}),
      /has no profile-matrix entry/,
    );
  }
  assert.throws(() => requireProfileServerVersion("typedb-3.13.6/v1", "3.14.0",
    { TYPE_BRIDGE_EXPECTED_SERVER_VERSION: "3.14.0" }), /server_profile_mismatch/);
});

/** The staged smoke server over `INTG_DATABASE`; `stop` kills it. With `trace`, it logs each request there as a JSON line. */
async function smokeServer(authority: string, trace?: string, allowRaw = false, queryLimits?: string): Promise<{ port: number; stop(): Promise<void>; stderr(): string }> {
  const port = await freePort();
  const suppliedServer = process.env.TYPE_BRIDGE_SMOKE_SERVER;
  let stderr = "";
  const server = spawn(suppliedServer ?? "cargo", suppliedServer === undefined
    ? ["run", "--quiet", "-p", "type-bridge-server", "--example", "staged_smoke_server"] : [], {
    cwd: CORE,
    env: {
      ...process.env,
      SMOKE_TYPEDB_ADDRESS: TYPEDB_ADDRESS, SMOKE_TYPEDB_HTTP_PORT: String(TYPEDB_HTTP_PORT),
      SMOKE_TYPEDB_USERNAME: TYPEDB_USERNAME, SMOKE_TYPEDB_PASSWORD: TYPEDB_PASSWORD,
      SMOKE_DATABASE: INTG_DATABASE, SMOKE_AUTHORITY_B64: Buffer.from(authority).toString("base64"),
      SMOKE_PORT: String(port), SMOKE_ALLOW_STAGED_WRITES: "true", SMOKE_ALLOW_RAW: String(allowRaw),
      ...(process.env.TYPEDB_TLS_ROOT_CA === undefined ? {} : {
        SMOKE_TYPEDB_TLS: "true", SMOKE_TYPEDB_TLS_ROOT_CA: process.env.TYPEDB_TLS_ROOT_CA,
      }),
      SMOKE_TLS_CERT: undefined, SMOKE_TLS_KEY: undefined, SMOKE_TRACE_FILE: trace,
      SMOKE_QUERY_LIMITS: queryLimits,
    },
    stdio: ["ignore", "ignore", "pipe"],
  });
  server.stderr?.on("data", (chunk: Buffer) => { stderr += chunk.toString(); });
  const stop = async () => {
    // A server killed by an earlier `stop` has a signal, not an exit code.
    if (server.exitCode === null && server.signalCode === null) {
      const exited = new Promise((resolveExit) => server.once("exit", resolveExit));
      server.kill("SIGKILL");
      await exited;
    }
  };
  try {
    await waitForPort(port, server, 300_000);
  } catch (error) {
    await stop();
    process.stderr.write(stderr);
    throw error;
  }
  return { port, stop, stderr: () => stderr };
}

test("generated step values read, write and stage directly and over the proxy", { timeout: 360_000 }, async (t) => {
  // The fired program is a TRACE record, and subscriber filters are fixed at
  // native initialization: run in a child with TRACE enabled.
  if (process.env.TYPE_BRIDGE_STEP_VALUES_TEST_CHILD !== "1") {
    const environment: NodeJS.ProcessEnv = { ...process.env, RUST_LOG: "type_bridge=trace", TYPE_BRIDGE_STEP_VALUES_TEST_CHILD: "1" };
    delete environment.NODE_TEST_CONTEXT;
    const child = spawnSync(process.execPath, ["--test", "--test-name-pattern=^generated step values", fileURLToPath(import.meta.url)], {
      cwd: NODE_SOURCE_PACKAGE, encoding: "utf8", timeout: 330_000, env: environment,
    });
    assert.equal(child.status, 0, child.stdout + child.stderr);
    assert.match(child.stdout, /generated step values read, write and stage/);
    return;
  }
  const stage = await mkdtemp(join(tmpdir(), "type-bridge-node-step-values-"));
  const generatedDirectory = resolve(stage, "generated_package");
  let database;
  let server: Awaited<ReturnType<typeof smokeServer>> | undefined;
  const { debug, setDebugListener } = await import(pathToFileURL(resolve(NODE_RUNTIME_PACKAGE, "dist/public.js")).href);
  const programs: unknown[] = [];
  try {
    run(resolve(ROOT, "scripts/ci/prepare_generated_live_fixture.sh"), ["node", stage], ROOT);
    const packageScope = resolve(stage, "node_modules/@type-bridge");
    await mkdir(packageScope, { recursive: true });
    await symlink(NODE_RUNTIME_PACKAGE, resolve(packageScope, "node"), process.platform === "win32" ? "junction" : "dir");
    run(resolve(NODE_SOURCE_PACKAGE, "node_modules/.bin/tsc"), ["--project", resolve(generatedDirectory, "tsconfig.json")], generatedDirectory);
    const generated = await import(pathToFileURL(resolve(generatedDirectory, "dist/index.js")).href);
    const { Actor, Person, Interaction, plan, cross, select, optional, collect, count, min, max, sum, mean } = generated;
    assert.equal(Object.hasOwn(Actor, "get"), false);
    requireProfileServerVersion(REMOTE_PROFILE, await detectTypeDBServerVersion(TYPEDB_ADDRESS, TYPEDB_HTTP_PORT));
    database = connectIntegration();
    database.resetDatabase();
    await defineSchema(database, await readFile(PROVIDER_SCHEMA, "utf8"));
    server = await smokeServer(await readFile(resolve(stage, "schema-authority.json"), "utf8"));
    const proxy = await generated.connectProxy(`http://127.0.0.1:${server.port}`);
    setDebugListener((event: { name: string; fields: Record<string, unknown> }) => {
      if (event.name === "type_bridge.plan.program" && typeof event.fields.program === "string") {
        programs.push(JSON.parse(event.fields.program));
      }
    });

    const plain = database;
    await t.test("foreign step values and plans", async (t) => {
      const foreignDir = resolve(stage, "step-foreign");
      run("cargo", ["run", "--quiet", "--locked", "-p", "type-bridge-schema-codegen", "--example", "emit_typescript_acceptance",
        "--", resolve(CORE, "crates/schema-codegen/tests/typescript_acceptance/schema-ordered.yaml"), foreignDir], CORE);
      run(resolve(NODE_SOURCE_PACKAGE, "node_modules/.bin/tsc"), ["-p", "tsconfig.json"], foreignDir);
      const foreign = await import(pathToFileURL(resolve(foreignDir, "dist/index.js")).href);
      const other = foreign.Person.get("other");
      const mismatch = { code: "generated_token_package_mismatch", category: "integrity" };
      assert.throws(() => Interaction.insert({ identifier: "x", actor: other, target: Person.get("p") }), mismatch);
      assert.throws(() => Person.where(foreign.Person.identifier.eq("p")), mismatch);
      assert.throws(() => Person.where(foreign.Person.tag.eq("foreign-only")), mismatch);
      assert.throws(() => select(Person.all(), other), mismatch);

      const direct = generated.connect(new generated.DirectConnectionPolicy(TYPEDB_ADDRESS, INTG_DATABASE, {
        username: TYPEDB_USERNAME, password: TYPEDB_PASSWORD, httpPort: TYPEDB_HTTP_PORT,
        ...(process.env.TYPEDB_TLS_ROOT_CA === undefined ? {} : { tls: "custom_root", tlsRootCa: process.env.TYPEDB_TLS_ROOT_CA }),
      }));
      try {
        const write = other.set({ score: 1n });
        for (const connection of [direct, proxy]) {
          await assert.rejects(connection.write(write), mismatch);
          const limited = connection.withLimits(new generated.QueryExecutionResourceLimits({ items: 1n }));
          await assert.rejects(limited.read((tx: any) => [tx.stage(Person.all().count()), tx.stage(other)]), mismatch);
        }
        await debug.flush();
        assert.deepEqual(programs, []);
      } finally {
        direct.close();
      }

      await t.test("Database.connect accepts a foreign plan when its schema fits", async () => {
        // Only the foreign schema lets Person own tag.
        await defineSchema(plain, "define attribute tag, value string;");
        assert.equal(await plain.read(foreign.Person.all().count()), 0n);
        await assert.rejects(plain.read(foreign.Person.where(foreign.Person.tag.eq("missing")).count()), {
          code: "provider_operation_failed", details: { operation: { kind: "text", value: "read" } },
        });
      });
    });

    const person = (identifier: string) => Person.insert({
      identifier, nickname: `n-${identifier}`, score: 7n, aliases: [`${identifier}-b`, `${identifier}-a`], valBool: true, valConstrained: 20n,
      valDate: new Date("2026-07-29T00:00:00Z"), valDatetime: new Date("2026-07-29T12:34:56Z"),
      valDatetimeTz: new Date("2026-07-29T12:34:56Z"), valDecimal: "3.5", valDouble: 3.5, valDuration: "PT3S",
    });
    for (const [target, suffix] of [[database, "d"], [proxy, "p"]] as const) {
      const [first, second] = [`P1${suffix}`, `P2${suffix}`];
      await t.test(`${target === database ? "direct" : "proxy"} rejects an async write block once`, async (t) => {
        const unhandled: unknown[] = [];
        const record = (reason: unknown) => unhandled.push(reason);
        process.on("unhandledRejection", record);
        t.after(() => { process.off("unhandledRejection", record); });
        await assert.rejects(target.write(async (tx: any) => {
          await Promise.resolve();
          return [tx.stage(person(first))];
        }), { name: "TypeError", message: "a transaction block returns an array of the plans it staged" });
        const cause = new Error("user boom");
        await assert.rejects(target.write(async (tx: any) => {
          tx.stage(person(first));
          await new Promise<void>(resolve => setImmediate(resolve));
          throw cause;
        }), error => error instanceof TypeError && error.cause === cause);
        await new Promise<void>(resolve => setImmediate(resolve));
        assert.deepEqual(unhandled, []);
        assert.equal(await target.read(Person.get(first).count()), 0n);
      });
      await t.test(`${target === database ? "direct" : "proxy"} read transaction refuses a write statement`, async () => {
        await assert.rejects(target.read(person(first) as any), { code: "transaction_read_only" });
        assert.equal(await target.read(Person.get(first).count()), 0n);
      });
      await t.test(`${target === database ? "direct" : "proxy"} statements answer to their handle's cancellation`, async () => {
        const token = new generated.QueryCancellation();
        const handle = target.withCancellation(token);
        assert.equal(await handle.read(Person.get(first).count()), 0n);
        // Cancelled after the call and before its commit, the write does not land.
        const write = handle.write(person(first));
        token.cancel();
        await assert.rejects(write, { code: "provider_cancelled" });
        await assert.rejects(handle.read(Person.get(first).count()), { code: "provider_cancelled" });
        assert.equal(await target.read(Person.get(first).count()), 0n);
        // A handle derived again answers to every token on its way, and a derived limit keeps it.
        const parent = new generated.QueryCancellation();
        const nested = target.withCancellation(parent).withCancellation(new generated.QueryCancellation())
          .withLimits(new generated.QueryExecutionResourceLimits({ items: 100n }));
        assert.equal(await nested.read(Person.get(first).count()), 0n);
        parent.cancel();
        await assert.rejects(nested.read(Person.get(first).count()), { code: "provider_cancelled" });
      });
      // One write block: both inserts in one transaction, each narrowed to its model with `.one()`.
      const [p1, p2] = await target.write((tx: any) => [tx.stage(person(first).one()), tx.stage(person(second).one())]);
      for (const [model, identifier] of [[p1, first], [p2, second]]) {
        assert.equal(model.__typebridgeModel, JSON.stringify({ kind: "entity", label: "person" }));
        assert.equal(model.identifier.value, identifier);
        assert.equal(model.score.value, 7n);
        assert.deepEqual(model.aliases.map((alias: any) => alias.value).sort(), [`${identifier}-a`, `${identifier}-b`]);
        assert.equal(model.valDouble.value, 3.5);
        assert.equal(model.valDatetimeTz.canonical, "2026-07-29T12:34:56Z");
        assert.ok(model.valDate.value instanceof Date);
        assert.ok(model.iid instanceof Iid);
        assert.equal(model.deleted, false);
      }

      const scored = Person.get(first);
      const qualified = generated.qualifyingScore(scored, 1n);
      const scores = select(qualified, generated.qualifyingScore(scored, qualified));
      assert.match(String(scores.explain()), /qualifying-score\(/);
      const raw: any = await database.executeQuery(
        `match $p isa person, has identifier "${first}"; let $minimum = 1; let $score = qualifying-score($p, $minimum); fetch {"score": $score};`,
      );
      assert.equal(raw.answers.length, 1);
      const expected = BigInt(raw.answers[0].score);
      assert.deepEqual(await target.read(scores), [[expected, expected]]);
      assert.deepEqual(await target.read(select(generated.qualifyingScore(scored, scored.score))), [[expected]]);

      {
        const mixed = select(scored, scored.identifier, scored.nickname, qualified);
        const [[present, id, nickname, value]] = await target.read(mixed);
        assert.equal(present.iid.toString(), p1.iid.toString());
        assert.deepEqual([id, nickname, value], [first, `n-${first}`, expected]);
        assert.equal(await target.write(scored.set({ nickname: null }).count()), 1n);
        const unanswered = generated.qualifyingScore(scored, expected + 1n);
        const [[kept, key, absent, missing]] = await target.read(select(scored, scored.identifier, scored.nickname, unanswered));
        assert.equal(kept.iid.toString(), p1.iid.toString());
        assert.deepEqual([key, absent, missing], [first, null, null]);
        assert.deepEqual(await target.read(select(scored.nickname)), [[null]]);
        assert.deepEqual(await target.read(select(unanswered)), [[null]]);
        assert.deepEqual(await target.read(select(unanswered.add(1n))), [[null]]);
        assert.equal(await target.write(scored.set({ nickname }).count()), 1n);
      }

      // The purchase: take a point from the first person and record that it acted on the second.
      const actor = Person.get(first).where(Person.score.gt(0n));
      const purchase = plan(
        actor.set({ score: actor.score.sub(1n) }),
        Interaction.insert({ identifier: `X${suffix}`, actor, target: Person.get(second) }),
      ).first();
      programs.length = 0;
      const line = await target.write(purchase);
      await debug.flush();
      assert.deepEqual(programs, [purchase.explain()], "the fired program is the explained one");
      assert.equal(line.identifier.value, `X${suffix}`);
      assert.equal(line.actor.identifier.value, first);
      assert.equal(line.actor.score.value, 6n, "the written models are read back after the write");
      assert.equal(line.target.identifier.value, second);
      const fields = { identifier: "X" + suffix, actor: Person.get(first), target: Person.get(second) };
      const named = Interaction.insert(fields).planBytes();
      // p1 still has seven points. Its key matches the current six-point player.
      assert.deepEqual(Interaction.insert({ ...fields, actor: p1, target: p2 }).planBytes(), named);
      assert.deepEqual(Interaction.insert(line).planBytes(), named);
      const recordText = Interaction.toJson(line);
      assert.deepEqual(JSON.parse(recordText), {
        identifier: fields.identifier, actor: { identifier: first }, target: { identifier: second },
      });
      const record = Interaction.fromJson(recordText);
      assert.deepEqual(Interaction.insert(record).planBytes(), named);
      assert.deepEqual(Interaction.put([record]).planBytes(), Interaction.put([line]).planBytes());
      const [again] = await target.write(Interaction.put([record]));
      assert.ok(again.iid.equals(line.iid));
      assert.ok(again.actor.iid.equals(p1.iid));
      const absent = Interaction.fromJson(JSON.stringify({
        identifier: "Z" + suffix, actor: { identifier: first }, target: { identifier: "gone" },
      }));
      assert.deepEqual(await target.write(Interaction.insert(absent)), []);
      assert.equal(await target.read(Person.get("gone").count()), 0n);
      assert.throws(() => Interaction.fromJson('{"identifier":"x","target":{"identifier":"a","identifier":"b"}}'),
        { code: "record_json_malformed" });

      // A string key that looks like the double wire's negative zero stays a string.
      const key = "-0";
      const stale = await target.write(person(key).one());
      const reusedKey = Interaction.insert({ identifier: "Y" + suffix, actor: stale, target: p2 });
      const ref = Person.reference(stale.iid, { identifier: stale.identifier });
      assert.deepEqual(
        Interaction.insert({ identifier: "Y" + suffix, actor: ref, target: p2 }).planBytes(),
        reusedKey.planBytes(),
      );
      await target.write(Person.get(key).delete());
      assert.deepEqual(await target.write(reusedKey), []);
      const replacement = await target.write(person(key).one());
      assert.ok(!replacement.iid.equals(stale.iid));
      const bought = await target.write(reusedKey.one());
      assert.ok(bought.actor.iid.equals(replacement.iid));
      await target.write(Interaction.get("Y" + suffix).delete());
      await target.write(Person.get(key).delete());
      const writeText = String(purchase.explain());
      assert.equal(writeText, purchase.program().explainText());
      assert.match(writeText, /insert/);
      assert.ok(!writeText.includes(first), "the matched key is redacted");

      const ours = Person.where(Person.identifier.endsWith(suffix));
      const decimals = [sum(Person.valDecimal), mean(Person.valDecimal)] as const;
      assert.deepEqual(await target.read(ours.reduce(...decimals)), ["7", 3.5]);
      assert.deepEqual(await target.read(Person.get("absent").reduce(...decimals)), ["0", null]);
      const activity = Interaction.where(Interaction.actor.eq(ours));
      const maybeActivity = select(ours.identifier, optional(activity), activity.nickname).sort(ours.identifier);
      const optionalRows = await target.read(maybeActivity);
      assert.equal(optionalRows.length, 2);
      const [[who, present, nickname], missing] = optionalRows;
      assert.equal(who, first);
      assert.ok(present.iid.equals(line.iid));
      assert.equal(nickname, null);
      assert.deepEqual(missing, [second, null, null]);
      const right = Person.get(second);

      const recorded = Interaction.get(`X${suffix}`).where(Interaction.actor.eq(actor));
      const updated = await target.write(plan(
        actor.set({ score: actor.score.sub(1n) }),
        recorded.set({ nickname: "updated" }),
        select(recorded, actor),
      ));
      assert.equal(updated.length, 1);
      const [[interaction, updatedActor]] = updated;
      assert.ok(interaction.iid.equals(line.iid));
      assert.ok(updatedActor.iid.equals(p1.iid));
      assert.equal(interaction.nickname.value, "updated");
      assert.equal((await target.read(maybeActivity))[0][2], "updated");
      assert.equal(updatedActor.score.value, 5n);
      const [extra] = await target.write(Interaction.insert({ identifier: `A${suffix}`, actor, target: right }));
      const grouped = select(ours, collect(activity)).sort(ours.identifier);
      const members = [interaction, extra].sort((a, b) => a.iid.toString().localeCompare(b.iid.toString()));
      const groupedRows = await target.read(grouped.limit(2));
      assert.deepEqual(groupedRows, [[updatedActor, members], [p2, []]]);
      assert.deepEqual(groupedRows[0][1].map((m: typeof interaction) => m.iid.toString()), members.map(m => m.iid.toString()));
      assert.deepEqual(await target.read(grouped.limit(1)), groupedRows.slice(0, 1));
      // Beside the identifiers alone, each row carries its own members.
      const byIdentifier = await target.read(select(ours.identifier, collect(activity)).sort(ours.identifier));
      assert.deepEqual(byIdentifier, [[first, members], [second, []]]);
      // A write answers what its rows bind, as TypeDB does: the second
      // person, matched after the write, and the actor's score read by a new
      // handle after it.
      const eventsByActor = Interaction.where(Interaction.actor.eq(actor));
      const [[raised, other, events, raisedScore]] = await target.write(
        plan(actor.set({ score: 99n }), select(actor, Person.get(second), collect(eventsByActor), actor.score)),
      );
      assert.deepEqual(events.map((event: typeof interaction) => event.iid.toString()), members.map(m => m.iid.toString()));
      assert.ok(raised.iid.equals(p1.iid));
      assert.equal(other.identifier.value, second);
      assert.equal(raisedScore, 99n);
      await target.write(actor.set({ score: 5n }));

      // A page and its total in one read transaction.
      const [page, total] = await target.read((tx: any) => [
        tx.stage(ours.sort(Person.identifier.desc()).offset(1).limit(1)),
        tx.stage(ours.count()),
      ]);
      assert.deepEqual(page.map((model: any) => model.identifier.value), [first]);
      assert.equal(total, 2n);

      // Two things nothing connects.
      const pairs = await target.read(cross(Person.get(second), Interaction.where(Interaction.identifier.eq(`X${suffix}`))).limit(5));
      assert.deepEqual(pairs.map(([who, what]: any[]) => [who.identifier.value, what.identifier.value]), [[second, `X${suffix}`]]);

      // A write's count reads nothing back.
      assert.equal(await target.write(ours.set({ nickname: "seen" }).count()), 2n);
      const sorted = ours.sort(Person.identifier);
      const renamed = await target.read(sorted);
      assert.deepEqual(renamed.map((model: any) => model.nickname.value), ["seen", "seen"]);
      const readText = String(sorted.explain());
      assert.equal(readText, sorted.program().explainText());
      assert.match(readText, /\n\n\{hydration_iids\}\n/);
      assert.ok(renamed.every((row: any) => !readText.includes(row.iid.toString())));
      // A read row round-trips through its model's canonical snapshot codec.
      const copy = Person.decodeSnapshot(Person.encodeSnapshot(renamed[0]));
      assert.equal(copy.identifier.value, renamed[0].identifier.value);
      assert.equal(copy.iid.toString(), renamed[0].iid.toString());
      assert.equal(copy.valDatetimeTz.canonical, renamed[0].valDatetimeTz.canonical);

      // Refusals carry table codes: a selected class field needs a binding.
      assert.throws(() => select(Person.get(first), Person.score), (error: any) => error?.code === "query_plan_step_value_unbound");

      // A derived handle runs under limits tighter than the parent's, plan
      // and block alike; a looser value is clamped, so it never widens.
      const narrow = target.withLimits(new generated.QueryExecutionResourceLimits({ items: 1n }));
      const itemLimit = (error: any) => error?.code === "processed_item_limit";
      await assert.rejects(narrow.read(ours), itemLimit);
      await assert.rejects(narrow.read((tx: any) => [tx.stage(ours)]), itemLimit);
      await assert.rejects(narrow.read(ours.groupBy(Person.identifier).reduce(count())), itemLimit);
      const none = target.withLimits(new generated.QueryExecutionResourceLimits({ items: 0n }));
      await assert.rejects(none.read(ours.count()), { code: "query_remote_limits" });
      await assert.rejects(none.write(ours.set({ nickname: "unseen" }).count()), { code: "query_remote_limits" });
      const loose = narrow.withLimits(new generated.QueryExecutionResourceLimits({ items: 1_000_000n }));
      await assert.rejects(loose.read(ours), itemLimit);
      assert.equal((await target.read(ours)).length, 2, "the parent keeps its own limits");

      const oneCall = target.withLimits(new generated.QueryExecutionResourceLimits({ statements: 1n }));
      const twoCalls = target.withLimits(new generated.QueryExecutionResourceLimits({ statements: 2n }));
      const missingPerson = Person.where(Person.identifier.eq(`absent-${suffix}`));
      const overBudget = { code: "statement_count_limit" };
      assert.deepEqual(await oneCall.read(missingPerson), []);
      await assert.rejects(oneCall.read(ours), overBudget);
      await assert.rejects(oneCall.read((tx: any) => [tx.stage(ours.count()), tx.stage(ours.count())]), overBudget);
      await twoCalls.read((tx: any) => [tx.stage(ours.count()), tx.stage(missingPerson)]);
      await assert.rejects(twoCalls.write((tx: any) => [
        tx.stage(ours.set({ nickname: "refused" }).count()), tx.stage(ours),
      ]), overBudget);
      assert.deepEqual((await target.read(ours)).map((model: any) => model.nickname.value), ["seen", "seen"]);

      const large = 9_007_199_254_740_993n;
      assert.deepEqual(await target.read(select(right.score.div(2n).add(0.25), right.valDecimal.mod("2"), right.score.mod(2n))),
        [[3.75, 1.5, 1n]]);
      await target.write(right.set({ score: large }));
      const instant = new Date("2026-07-29T12:34:56Z");
      assert.deepEqual(await target.read(select(right.score, right.score.add(1n), right.valDate, right.valDatetime, right.valDatetimeTz)),
        [[large, large + 1n, new Date("2026-07-29T00:00:00Z"), instant, instant]]);
      assert.deepEqual(await target.read(right.reduce(min(Person.valDatetime), max(Person.valDatetime))), [instant, instant]);
      const [[groupKey, [totalInGroup]]] = await target.read(right.groupBy(Person.score).reduce(count()));
      assert.equal(groupKey.value, large);
      assert.equal(totalInGroup, 1n);
      const precise = "2026-07-29T12:34:56.123456789";
      await target.write(right.set({ valDatetime: precise }));
      assert.equal((await target.read(right.one())).valDatetime.canonical, precise);
      await assert.rejects(target.read(select(right.valDatetime)), { code: "temporal_native_view_unrepresentable" });
      await assert.rejects(target.read(right.reduce(max(Person.valDatetime))), { code: "temporal_native_view_unrepresentable" });
    }

    await t.test("the last Database handle over a connection closes it", async () => {
      const read = Person.all().count();
      const write = Person.get("closed").set({ score: 1n }).count();
      const parent = connectIntegration();
      const limited = parent.withLimits(new generated.QueryExecutionResourceLimits({ items: 1n }));
      const cancellable = parent.withCancellation(new generated.QueryCancellation());
      const rows = await parent.read(read);
      // A derived handle and then the parent close; the handles left still read.
      limited.close();
      assert.equal(await parent.read(read), rows);
      parent.close();
      assert.equal(await cancellable.read(read), rows);
      assert.equal(cancellable.isConnected(), true);
      cancellable.close();
      for (const handle of [limited, parent, cancellable]) {
        assert.equal(handle.isConnected(), false);
        await assert.rejects(handle.read(read), { code: "query_resource_closed" });
        await assert.rejects(handle.write(write), { code: "query_resource_closed" });
        await assert.rejects(handle.executeQuery('match $p isa person; fetch { "id": $p.identifier };'), { code: "query_resource_closed" });
      }
    });
  } catch (error) {
    process.stderr.write(server?.stderr() ?? "");
    throw error;
  } finally {
    setDebugListener(null);
    await server?.stop();
    try {
      database?.deleteDatabase();
    } finally {
      await rm(stage, { recursive: true, force: true });
    }
  }
});

test("generated step models hydrate concrete subtypes and role players directly and over the proxy", { timeout: 360_000 }, async (t) => {
  const fixture = resolve(NODE_SOURCE_PACKAGE, "tests/fixtures/step-subtypes");
  const stage = await mkdtemp(join(tmpdir(), "type-bridge-node-step-subtypes-"));
  let database: ReturnType<typeof connectIntegration> | undefined;
  let server: Awaited<ReturnType<typeof smokeServer>> | undefined;
  try {
    run("cargo", ["run", "--quiet", "--locked", "-p", "type-bridge-schema-codegen", "--example",
      "emit_typescript_acceptance", "--", resolve(fixture, "schema.yaml"), stage], CORE);
    const scope = resolve(stage, "node_modules/@type-bridge");
    await mkdir(scope, { recursive: true });
    await symlink(NODE_RUNTIME_PACKAGE, resolve(scope, "node"), process.platform === "win32" ? "junction" : "dir");
    await copyFile(resolve(fixture, "check.ts"), resolve(stage, "src/check.ts"));
    run(resolve(NODE_SOURCE_PACKAGE, "node_modules/.bin/tsc"), ["-p", "tsconfig.json"], stage);
    const { Party, Staff, Chief, Vendor, Robot, Memo, Observation, Roster, connectProxy, count, plan, select, staffWeight } = await import(pathToFileURL(resolve(stage, "dist/index.js")).href);
    await cp(resolve(stage, "dist"), resolve(stage, "foreign"), { recursive: true });
    const foreign = await import(pathToFileURL(resolve(stage, "foreign/index.js")).href);

    for (const method of ["exact", "insert", "put"]) {
      assert.equal(Object.hasOwn(Party, method), false);
      assert.equal(Object.hasOwn(Staff, method), true);
    }
    assert.equal(Object.hasOwn(Observation, "get"), false);
    for (const model of [Party, Staff, Chief, Roster]) {
      assert.equal(Object.hasOwn(model, "subtypes"), false);
    }
    const { fields } = Chief.all().model.spec;
    for (const [owner, attributes] of [["party", ["code", "title", "nick", "tag"]], ["staff", ["weight", "at"]]] as const) {
      for (const attribute of attributes) {
        assert.deepEqual(JSON.parse(fields[attribute].owns), { owner: { kind: "entity", label: owner }, attribute });
      }
    }
    requireProfileServerVersion(REMOTE_PROFILE, await detectTypeDBServerVersion(TYPEDB_ADDRESS, TYPEDB_HTTP_PORT));
    database = connectIntegration();
    database.resetDatabase();
    await defineSchema(database, await readFile(resolve(fixture, "provider.tql"), "utf8"));
    server = await smokeServer(await readFile(resolve(stage, "typebridge/authority.json"), "utf8"));
    const proxy = await connectProxy(`http://127.0.0.1:${server.port}`);
    await assert.rejects(database.write(Vendor.insert([])), { code: "plan_builder_bulk_scalar_ownerships" });
    for (const [target, route] of [[database, "direct"], [proxy, "proxy"]] as const) {
      const code = `${route}-chief`;
      const at = new Date("2026-01-02T00:00:00Z");
      // A literal insert answers TypeDB's rows, a list of one vendor; `.one()` answers the chief.
      const chief = await target.write(Chief.insert({ code, title: "old", nick: "C", tag: ["x", "y"], weight: 42n, at, badge: "boss" }).one());
      const vendors = await target.write(Vendor.insert({ code: `${route}-vendor`, title: "supplier" }));
      assert.equal(vendors.length, 1);
      const [vendor] = vendors;
      await t.test(`${route} a parent binding checks the owner of an inherited class field`, async () => {
        const error = { constructor: TypeError, message: "chief.code cannot be used on a party binding. Bind chief instead." };
        assert.throws(() => Party.where(Chief.code.eq(vendor.code.value)), error);
        await assert.rejects(target.read(Party.all().sort(Chief.code)), error);
        assert.throws(() => Party.where(Chief.iid.eq(chief.iid)), {
          constructor: TypeError, message: "chief.iid cannot be used on a party binding. Bind chief instead.",
        });
        assert.throws(() => Party.where(Roster.member.eq(Chief.get(code))), {
          constructor: TypeError, message: "roster.member cannot be used on a party binding. Bind roster instead.",
        });
        const staff = Staff.all();
        assert.deepEqual(await target.read(staff.where(Staff.code.eq(code)).sort(staff.code)), [chief]);
      });
      assert.throws(() => Party.iid.eq(chief.iid.toString()), /IID arguments require Iid values/);
      for (const lookup of [Party.where(Party.iid.eq(chief.iid)), Chief.exact().where(Chief.iid.eq(chief.iid))]) {
        assert.ok(String(lookup.explain()).includes(` iid ${chief.iid}`));
        const hits = await target.read(lookup);
        assert.equal(hits.length, 1);
        assert.equal(hits[0].constructor, chief.constructor);
        assert.ok(hits[0].iid.equals(chief.iid));
      }
      assert.equal(await target.read(Staff.exact().where(Staff.iid.eq(chief.iid)).first()), null);
      await t.test(`${route} plain put reuses the child with its own attributes`, async () => {
        const input = { code, title: "old", weight: 42n, at };
        const staff = Staff.get(code);
        assert.deepEqual(await target.read(staff.where(staff.is(Staff))), [chief]);
        assert.deepEqual(await target.read(staff.where(staff.isExact(Staff))), []);
        assert.deepEqual(await target.read(staff.where(staff.isExact(Chief))), [chief]);
        assert.equal(await target.read(Staff.getExact(code).first()), null);
        const matched = await target.write(Staff.put(input).one());
        assert.equal(matched.constructor, chief.constructor);
        assert.equal(matched.badge.value, "boss");
        assert.ok(matched.iid.equals(chief.iid));
        await assert.rejects(target.write(Staff.putExact(input)), { code: "provider_operation_failed" });
        assert.deepEqual(await target.read(Chief.getExact(code)), [chief]);
      });
      // The chief and the vendor by IID, the chief named twice: raw
      // `{ $p iid CHIEF; } or { $p iid VENDOR; } or { $p iid CHIEF; }` answers
      // two parties. An empty set matches nothing and is not sent.
      const chosen = Party.where(Party.iid.in([chief.iid, vendor.iid, chief.iid]));
      assert.equal(String(chosen.explain()).split("} or {").length - 1, 2);
      assert.equal((await target.read(chosen)).length, 2);
      assert.equal(await target.read(chosen.count()), 2n);
      const nobody = Party.where(Party.iid.in([]));
      assert.deepEqual(nobody.explain().steps, []);
      assert.deepEqual(await target.read(nobody), []);
      assert.equal(await target.read(nobody.count()), 0n);
      const binding = Chief.get(code);
      await t.test(`${route} schema function accepts a subtype binding`, async () => {
        assert.deepEqual(await target.read(select(staffWeight(binding))), [[42n]]);
      });
      for (const [value, description] of [
        [binding, "<binding chief>"], [binding.title, "<plan field party.title>"], [Chief.title, "<plan field party.title>"],
      ] as const) {
        assert.equal(value.toString(), description);
        assert.equal(String(value), description);
        assert.equal(`${value}`, description);
        assert.equal("" + value, description);
        const refusal = { name: "TypeBridgeError", code: "step_binding_requires_loaded_model" };
        assert.throws(() => Number(value), refusal);
        assert.throws(() => JSON.stringify({ value }), refusal);
      }
      assert.ok(binding);
      assert.notEqual(binding, Chief.get(code));
      assert.equal(JSON.parse(JSON.stringify(vendor)).title.value, "supplier");
      assert.ok(await target.read(binding.where(Chief.tag.eq("y"), binding.tag.isPresent()).exists()));
      assert.equal(await target.read(Vendor.get(`${route}-vendor`).where(Vendor.tag.isPresent()).exists()), false);
      // Each tag is a row, as TypeDB's `has tag $t` binds them: the set runs
      // once per tag, answers the chief twice and leaves one tag as the title.
      assert.equal((await target.write(binding.set({ title: binding.tag }))).length, 2);
      const retitled = await target.read(binding.one());
      assert.ok(["x", "y"].includes(retitled.title.value));
      // A set of no fields answers the chief as it now is.
      for (const values of [{}, { nick: undefined }]) {
        const emptySet = binding.set(values);
        assert.deepEqual(await target.write(emptySet), [retitled]);
        // A clear then another write run in that order, as TypeDB runs them.
        assert.doesNotThrow(() => plan(binding.set({ nick: null }), emptySet).explain());
      }
      const [written] = await target.write(binding.set({ title: "new", nick: undefined }));
      const parties = Party.where(Party.code.startsWith(route));
      const family = await target.read(parties.sort(parties.code));
      assert.equal(family.length, 2);
      const [leaf, sibling] = family;
      assert.equal(leaf.constructor, chief.constructor);
      assert.notEqual(leaf.constructor, sibling.constructor);
      assert.ok(leaf.iid.equals(chief.iid));
      assert.equal(JSON.parse(leaf.__typebridgeModel).label, "chief");
      assert.deepEqual([leaf.code.value, leaf.title.value, leaf.nick.value, leaf.weight.value, leaf.at.value, leaf.badge.value],
        [code, "new", "C", 42n, at, "boss"]);
      assert.deepEqual(leaf.tag.map((tag: { value: string }) => tag.value).sort(), ["x", "y"]);
      const byKey = await target.read(Party.get(code));
      assert.equal(byKey.length, 1);
      assert.ok((await target.read(Party.get(code).one())).iid.equals(chief.iid));
      assert.deepEqual(await target.read(Party.get("missing")), []);
      assert.equal(await target.read(Party.get("missing").first()), null);
      assert.equal(await target.read(Party.get(code).count()), 1n);
      assert.deepEqual(await target.read(Vendor.get(code)), []);
      const throughStaff = await target.read(Staff.where(Staff.code.eq(code)).one());
      const directLeaf = await target.read(Chief.exact().where(Chief.code.eq(code)).one());
      const bytes = Chief.encodeSnapshot(directLeaf);
      for (const [parentModel, row] of [[Party, leaf], [Staff, throughStaff]]) {
        const encoded = parentModel.encodeSnapshot(row);
        assert.deepEqual(encoded, bytes);
        const copy = parentModel.decodeSnapshot(encoded);
        assert.equal(copy.__typebridgeModel, chief.__typebridgeModel);
        assert.ok(copy.iid.equals(chief.iid));
        assert.equal(copy.badge.value, "boss");
        assert.deepEqual(Chief.encodeSnapshot(copy), bytes);
      }
      assert.throws(() => foreign.Chief.encodeSnapshot(leaf), TypeError);
      const outsideSubtree = { constructor: TypeError, message: /subtree/ };
      assert.throws(() => Vendor.encodeSnapshot(leaf), outsideSubtree);
      assert.throws(() => Vendor.decodeSnapshot(bytes), outsideSubtree);
      for (const model of [written, throughStaff, byKey[0], await target.read(Staff.get(code).first()), directLeaf]) {
        assert.equal(model.constructor, leaf.constructor);
        assert.ok(model.iid.equals(leaf.iid));
        assert.equal(model.title.value, "new");
        assert.equal(model.badge.value, "boss");
      }
      assert.deepEqual(sibling, vendor);
      assert.equal(sibling.nick, null);
      assert.deepEqual(sibling.tag, []);

      await t.test(`${route} sorts by a multi-valued key one row per value`, async () => {
        const chiefs = Chief.where(Chief.code.startsWith(route));
        const tags = (await target.read(chiefs)).reduce((n: number, c: any) => n + c.tag.length, 0);
        assert.equal((await target.read(chiefs.sort(chiefs.tag))).length, tags);
      });
      // A sort binds its key as TypeQL's `has`: the sibling has no nick.
      for (const [order, key] of [["asc", parties.nick], ["desc", parties.nick.desc()]] as const) {
        await t.test(`${route} sort ${order} drops the party without a nick`, async () => {
          assert.deepEqual(await target.read(parties.sort(key)), [leaf]);
        });
      }
      for (const [size, matches] of [["zero", Party.get("missing")], ["two", parties]] as const) {
        await t.test(`${route} one() over ${size} rows`, async () => {
          await assert.rejects(target.read(matches.one()), { code: "query_model_exactly_one" });
        });
      }

      // The native type predicate has no generated TypeScript method.
      const isChief = parties.thing.is(binding.model.spec.type, false);
      const chiefs = parties.model.binding(parties.thing.and(isChief));
      const others = parties.model.binding(parties.thing.and(isChief.not()));
      assert.equal(await target.read(chiefs.count()), 1n);
      await t.test(`${route} positive type test returns the leaf`, async () => {
        assert.deepEqual(await target.read(chiefs), [leaf]);
      });
      await t.test(`${route} negated type test returns the sibling`, async () => {
        assert.deepEqual(await target.read(others), [vendor]);
      });
      assert.equal(await target.write(Vendor.get(vendor.code.value).delete().count()), 1n);
      assert.equal(await target.read(Party.where(Party.iid.eq(vendor.iid)).first()), null);

      await target.write(Staff.insert({ code: `${route}-staff`, title: "staff", nick: "S", weight: 1n, at }));
      const firstStaff = Staff.where(Staff.code.startsWith(route)).sort(Staff.code).limit(1);
      assert.equal(await target.read(firstStaff.count()), 1n);
      assert.deepEqual(await target.read(firstStaff.reduce(count())), [1n]);
      assert.deepEqual(await target.read(firstStaff.groupBy(Staff.weight).reduce(count())), [[chief.weight, [1n]]]);
      const updated = await target.write(firstStaff.set({ nick: null, title: "promoted" }));
      assert.equal(updated.length, 1);
      assert.ok(updated[0].iid.equals(chief.iid));
      assert.equal(updated[0].title.value, "promoted");
      assert.equal(updated[0].nick, null);
      assert.equal((await target.read(binding.one())).nick, null);
      assert.equal(await target.write(binding.set({ nick: null }).count()), 1n);
      assert.doesNotThrow(() => plan(binding.set({ nick: null }), binding.set({ title: "later" })).explain());
      const exactStaff = await target.read(Staff.exact().where(Staff.code.startsWith(route)));
      assert.equal(exactStaff.length, 1);
      assert.equal(exactStaff[0].code.value, `${route}-staff`);
      assert.equal(exactStaff[0].nick.value, "S");
      assert.ok((await target.read(Party.all())).some((model: { iid: IidValue }) => model.iid.equals(chief.iid)));

      const recordedAt = route === "direct" ? "2026-01-01T08:00:00Z" : "2026-01-02T08:00:00Z";
      await target.write(Observation.insert({ recordedAt, exact_: route }));
      const observed = await target.read(Observation.where(Observation.recordedAt.eq(recordedAt)).one());
      assert.equal(observed.exact_.value, route);
      assert.deepEqual(await target.write(Observation.insert([])), []);
      assert.deepEqual(await target.write(Observation.put([])), []);
      const date = route === "direct" ? "2026-03-01" : "2026-03-02";
      const inserted = await target.write(Observation.insert([
        { recordedAt: `${date}T12:00:00Z`, exact_: "z" },
        { recordedAt: `${date}T09:00:00Z` },
        { recordedAt: `${date}T10:00:00Z`, exact_: "a" },
      ]));
      assert.deepEqual(inserted.map((row: typeof observed) => row.exact_?.value ?? null), ["z", null, "a"]);
      // Counted, rows of two field shapes are two statements, each ending in
      // `reduce $n = count;`; their counts add up to the rows written.
      const counted = Observation.insert([
        { recordedAt: `${date}T13:00:00Z`, exact_: "c" },
        { recordedAt: `${date}T14:00:00Z` },
      ]).count();
      assert.equal(counted.planBytes().length, 2);
      assert.equal(await target.write(counted), 2n);
      assert.equal(await target.write(Observation.insert([]).count()), 0n);
      // A write runs once per row of its match. Behind a match of the one
      // observation recorded at `recordedAt` the literal insert runs once:
      // a list of one, and one stored.
      const late = `${date}T15:00:00Z`;
      const behind = await target.write(plan(
        Observation.where(Observation.recordedAt.eq(recordedAt)),
        Observation.insert({ recordedAt: late, exact_: "late" }),
      ));
      assert.deepEqual(behind.map((row: typeof observed) => row.exact_?.value), ["late"]);
      assert.equal(await target.read(Observation.where(Observation.recordedAt.eq(late)).count()), 1n);
      const [robot] = await target.write(Robot.insert([{ badge: route }]));
      assert.equal(robot.badge.value, route);
      const fresh = { badge: `fresh-${route}` };
      // Each row's put runs on its own, as TypeDB runs given rows: a new
      // badge put twice inserts twice, and its key refuses the second.
      await assert.rejects(target.write(Robot.put([fresh, fresh])));
      const put = await target.write(Robot.put([fresh, { badge: route }]));
      const [again] = await target.write(Robot.put([fresh]));
      const iids = (rows: { iid: IidValue }[]) => rows.map(row => row.iid.toString()).sort();
      assert.equal(again.badge.value, fresh.badge);
      assert.deepEqual(iids(put), iids([robot, again]));
      // Rosters naming their member by badge: one statement, and TypeDB
      // writes a roster for each member its match finds, two of three.
      const spare = `spare-${route}`;
      await target.write(Robot.insert({ badge: spare }));
      const rosters = () => Roster.insert([
        { member: Robot.get(fresh.badge) },
        { member: Robot.get(`nobody-${route}`) },
        { member: Robot.get(spare) },
      ]);
      assert.equal(rosters().count().planBytes().length, 1);
      assert.equal(await target.write(rosters().count()), 2n);
      assert.equal((await target.write(rosters())).length, 2);
      await t.test(`${route} put answers each matching memo once`, async () => {
        const row = { nick: route };
        await target.write(Memo.insert([row, row]));
        const matches = await target.write(Memo.put(row));
        assert.equal(matches.length, 2);
        assert.ok(!matches[0].iid.equals(matches[1].iid));
        assert.deepEqual(iids(await target.write(Memo.put([row]))), iids(matches));
        const nick = `new-${route}`;
        const mixed = await target.write(Memo.put([{ nick }, row]));
        const created = await target.read(Memo.where(Memo.nick.eq(nick)).one());
        assert.deepEqual(iids(mixed), iids([...matches, created]));
      });
      for (const [player, expected] of [[Chief.get(code), chief], [Robot.get(route), robot]]) {
        await target.write(Roster.insert({ member: player }));
        const { member } = await target.read(Roster.exact().where(Roster.member.eq(player)).one());
        assert.equal(member.__typebridgeModel, expected.__typebridgeModel);
        assert.ok(member.iid.equals(expected.iid));
      }
      await t.test(`${route} a write over a live and a deleted IID changes the live one`, async () => {
        const badges = ["live", "gone", "other"].map(name => `${name}-${route}`);
        const [live, gone, other] = await target.write(Robot.insert(badges.map(badge => ({ badge }))));
        await target.write(Robot.get(gone.badge.value).delete());
        // Raw `{ $r iid LIVE; } or { $r iid GONE; }` matches the live robot alone.
        const both = Robot.where(Robot.iid.in([live.iid, gone.iid]));
        // A robot named by its IID takes a new key as any other value; a key
        // another robot holds is refused, and nothing changes.
        const [rekeyed, ...rest] = await target.write(both.set({ badge: `new-${route}` }));
        assert.deepEqual(rest, []);
        assert.ok(rekeyed.iid.equals(live.iid));
        assert.equal(rekeyed.badge.value, `new-${route}`);
        await assert.rejects(target.write(both.set({ badge: other.badge.value })),
          (error: any) => error.code === "provider_operation_failed" && error.failure.code === "CNT9");
        assert.deepEqual(await target.read(Robot.where(Robot.iid.in([live.iid, gone.iid, other.iid])).sort(Robot.badge)),
          [rekeyed, other]);
        const deleted = await target.write(both.delete());
        assert.equal(deleted.length, 1);
        assert.ok(deleted[0].deleted && deleted[0].iid.equals(live.iid));
        assert.equal(await target.write(both.set({ badge: "again" }).count()), 0n);
        assert.deepEqual(await target.write(both.delete()), []);
        assert.deepEqual(await target.read(Robot.get(other.badge.value)), [other]);
      });
      const unlinkedChief = await target.write(Chief.insert({
        code: `${route}-unlinked`, title: "old", badge: "boss", weight: 42n, at,
      }).one());
      const parent = Party.where(Party.code.eq(unlinkedChief.code.value));
      for (const operation of ["set", "delete"] as const) {
        await t.test(`${route} abstract-parent ${operation} returns the written chief`, async () => {
          const rows = await target.write(operation === "set" ? parent.set({ title: "changed" }) : parent.delete());
          assert.equal(rows.length, 1);
          const [row] = rows;
          assert.equal(row.constructor, unlinkedChief.constructor);
          assert.ok(row.iid.equals(unlinkedChief.iid));
          assert.equal(row.title.value, "changed");
          assert.equal(row.deleted, operation === "delete");
        });
      }
    }
  } finally {
    await server?.stop();
    try {
      database?.deleteDatabase();
    } finally {
      database?.close();
      await rm(stage, { recursive: true, force: true });
    }
  }
});

test("the shop's Coke embedding is written, replaced and cleared directly and over the proxy", { timeout: 360_000 }, async () => {
  // TypeDB 3.16: an embedding is a `readonly number[]` field, written and read
  // as any value, compared by equality; a length-3 one is a value of another
  // type and an empty one no vector: both are refused before sending.
  const stage = await mkdtemp(join(tmpdir(), "type-bridge-node-embedding-"));
  let database: ReturnType<typeof connectIntegration> | undefined;
  let server: Awaited<ReturnType<typeof smokeServer>> | undefined;
  const float32Bits = (values: readonly number[]) => [...new Uint32Array(Float32Array.from(values).buffer)];
  try {
    run("cargo", ["run", "--quiet", "--locked", "-p", "type-bridge-schema-codegen", "--example",
      "emit_typescript_acceptance", "--", resolve(ACCEPTANCE, "schema-shop-embedding.yaml"), stage], CORE);
    const scope = resolve(stage, "node_modules/@type-bridge");
    await mkdir(scope, { recursive: true });
    await symlink(NODE_RUNTIME_PACKAGE, resolve(scope, "node"), process.platform === "win32" ? "junction" : "dir");
    run(resolve(NODE_SOURCE_PACKAGE, "node_modules/.bin/tsc"), ["-p", "tsconfig.json"], stage);
    const { Item, Embedding, connectProxy } = await import(pathToFileURL(resolve(stage, "dist/index.js")).href);
    database = connectIntegration();
    database.resetDatabase();
    await defineSchema(database, await readFile(resolve(ACCEPTANCE, "schema-shop-embedding.tql"), "utf8"));
    server = await smokeServer(await readFile(resolve(stage, "typebridge/authority.json"), "utf8"));
    const proxy = await connectProxy(`http://127.0.0.1:${server.port}`);
    for (const target of [database, proxy]) {
      const coke = [0.9, 0.1, 0.0, 0.0];
      await target.write(Item.insert({ name_: "Coke", embedding: coke }));
      await target.write(Item.insert({ name_: "Pen" }));
      assert.deepEqual(float32Bits((await target.read(Item.get("Coke").one())).embedding.value), float32Bits(coke));

      // TypeDB takes no vector in a `let`: the value is written as it is.
      const drink = [0.0, 1.0, 0.0, 0.0];
      const replace = Item.get("Coke").set({ embedding: drink });
      assert.ok(String(replace.explain()).includes("update $item has embedding == $embedding;"));
      await target.write(replace);
      const read = await target.read(Item.get("Coke").one());
      assert.deepEqual(read.embedding.value, drink);
      // A vector compares by equality: only Coke has this one.
      assert.deepEqual(await target.read(Item.where(Item.embedding.eq(drink))), [read]);
      // Pen has none, so it neither equals nor differs.
      const bound = Item.get("Coke");
      assert.deepEqual(await target.read(bound.where(bound.embedding.eq(drink))), [read]);
      assert.deepEqual(await target.read(bound.where(bound.embedding.ne(drink))), []);
      assert.deepEqual(await target.read(Item.where(Item.embedding.ne(drink))), []);

      const item = { kind: "entity", label: "item" };
      const field = [{ kind: "type", value: item }, { kind: "field", value: { owner: item, attribute: "embedding" } }];
      const attribute = [{ kind: "type", value: { kind: "attribute", label: "embedding" } }];
      for (const [embedding, code] of [
        [[1, 0, 0], "wrong_scalar_domain"],
        [[], "invalid_canonical_scalar"],
        [[NaN, 0, 0, 0], "invalid_canonical_scalar"],
        [Array<number>(65536).fill(0), "invalid_canonical_scalar"],
        [[null, 0, 0, 0], "wrong_scalar_domain"],
      ] as const) {
        assert.throws(() => Embedding.create(embedding), { code, path: attribute });
        assert.throws(() => Item.create({ name_: "Pepsi", embedding }), { code, path: field });
        assert.throws(() => Item.insert({ name_: "Pepsi", embedding }), { code, path: field });
        assert.throws(() => Item.get("Coke").set({ embedding }), { code, path: field });
        // A filter checks its literal as a value, not as the field's: a
        // length-3 vector is well formed and the plan refuses the
        // comparison; a malformed one names the compared field, on the
        // model and on a bound item alike.
        for (const filter of [
          () => Item.where(Item.embedding.eq(embedding)),
          () => Item.where(Item.embedding.ne(embedding)),
          () => bound.where(bound.embedding.eq(embedding)),
          () => bound.where(bound.embedding.ne(embedding)),
        ]) {
          assert.throws(() => filter().explain(),
            embedding.length === 3 ? { code: "query_plan_value_type_mismatch" } : { code, path: field });
        }
      }
      // A literal outside its field's domain names the compared field, with
      // its own code and message. A key is checked when `get` builds its
      // operand, so its refusal never reaches a comparison and names no field.
      const long = "x".repeat(1_048_577);
      const limit = { code: "canonical_string_limit_exceeded", message: "canonical string exceeds the UTF-8 byte ceiling" };
      const name = [{ kind: "type", value: item }, { kind: "field", value: { owner: item, attribute: "name" } }];
      assert.throws(() => Item.where(Item.name_.eq(long)), { ...limit, path: name });
      assert.throws(() => bound.where(bound.name_.ne(long)), { ...limit, path: name });
      assert.throws(() => Item.where(Item.name_.eq("\ud800")), { name: "TypeBridgeError", code: "query_builder_scalar_unicode", path: name });
      assert.throws(() => Item.get("Coke").set({ name_: "\ud800" }), { name: "TypeBridgeError", code: "wrong_scalar_domain", path: name });
      assert.throws(() => Item.get(long), { ...limit, path: [] });
      assert.deepEqual(await target.read(Item.get("Coke")), [read]);

      await target.write(Item.get("Coke").set({ embedding: null }));
      assert.equal((await target.read(Item.get("Coke").one())).embedding, null);
      await target.write(Item.all().delete());
    }
  } finally {
    await server?.stop();
    try {
      database?.deleteDatabase();
    } finally {
      database?.close();
      await rm(stage, { recursive: true, force: true });
    }
  }
});

test("a connection's query limits bound its plans, directly and over the proxy", { timeout: 360_000 }, async () => {
  const stage = await mkdtemp(join(tmpdir(), "type-bridge-node-limits-"));
  const servers: Awaited<ReturnType<typeof smokeServer>>[] = [];
  let database: ReturnType<typeof connectIntegration> | undefined;
  try {
    run("cargo", ["run", "--quiet", "--locked", "-p", "type-bridge-schema-codegen", "--example",
      "emit_typescript_acceptance", "--", resolve(ACCEPTANCE, "schema-shop-embedding.yaml"), stage], CORE);
    const scope = resolve(stage, "node_modules/@type-bridge");
    await mkdir(scope, { recursive: true });
    await symlink(NODE_RUNTIME_PACKAGE, resolve(scope, "node"), process.platform === "win32" ? "junction" : "dir");
    run(resolve(NODE_SOURCE_PACKAGE, "node_modules/.bin/tsc"), ["-p", "tsconfig.json"], stage);
    const { Item, connect, connectProxy, DirectConnectionPolicy } = await import(pathToFileURL(resolve(stage, "dist/index.js")).href);
    const { QueryLimits } = await import(pathToFileURL(resolve(NODE_RUNTIME_PACKAGE, "dist/public.js")).href);
    database = connectIntegration();
    database.resetDatabase();
    await defineSchema(database, await readFile(resolve(ACCEPTANCE, "schema-shop-embedding.tql"), "utf8"));
    const authority = await readFile(resolve(stage, "typebridge/authority.json"), "utf8");
    servers.push(await smokeServer(authority), await smokeServer(authority, undefined, false, '{"boolean_terms":512}'));
    const url = (index: number) => `http://127.0.0.1:${servers[index]!.port}`;
    const terms = (count: bigint) => ({ queryLimits: new QueryLimits({ boolean_terms: count }) });
    // 130 conditions pass the default 256 Boolean terms, 10 pass eight. The
    // same plan fires on every connection: none keeps another's limits.
    const plans = [10, 130].map((count) =>
      Item.where(...Array.from({ length: count }, (_, n) => Item.name_.ne(`i${n}`))));
    const refused = "query_plan_write_term_limit";
    const codes = (db: any) => Promise.all(plans.map((plan) =>
      db.read(plan).then(() => null, (error: { code: string }) => error.code)));
    const direct = async (options: object) => {
      const db = connect(new DirectConnectionPolicy(TYPEDB_ADDRESS, INTG_DATABASE, {
        username: TYPEDB_USERNAME, password: TYPEDB_PASSWORD, httpPort: TYPEDB_HTTP_PORT,
        ...(process.env.TYPEDB_TLS_ROOT_CA === undefined ? {} : { tls: "custom_root", tlsRootCa: process.env.TYPEDB_TLS_ROOT_CA }),
        ...options,
      }));
      try { return await codes(db); } finally { db.close(); }
    };
    const proxy = async (options: object, index = 1) => codes(await connectProxy(url(index), options));
    for (const run of [direct, proxy]) {
      for (const [options, expected] of [
        [{}, [null, refused]], [terms(512n), [null, null]], [{}, [null, refused]], [terms(8n), [refused, refused]],
      ] as const) assert.deepEqual(await run(options), expected);
    }
    // The server keeps its own ceiling whatever the client asks.
    assert.deepEqual(await proxy(terms(512n), 0), [null, refused]);
  } finally {
    for (const server of servers) await server.stop();
    try {
      database?.deleteDatabase();
    } finally {
      database?.close();
      await rm(stage, { recursive: true, force: true });
    }
  }
});

/**
 * A supplier feed's JSON for the shop's Coke loads as a model, is put,
 * read back, printed as the same JSON, and loads again. When Coke is
 * removed, putting the read model back restores every field it held. A
 * feed that breaks the name regex is refused while loading, with the
 * core's code.
 */
test("a supplier feed's JSON for the shop's Coke is stored and printed back", { timeout: 360_000 }, async () => {
  // What TypeDB's `fetch { $i.* }` prints for the stored Coke: keys sorted, tags in TypeDB's order.
  const FEED = '{"in-stock":true,"made-on":"2026-12-09","name":"Coke","price":"1.25dec","shelf-life":"P1Y2M3DT4H5M6.789000000S","size":"small","sold-at":"2026-12-09T10:15:30.123456789+09:00","stock":19,"stocked-at":"2026-12-09T10:15:30.123456789","tag":["cold","fizzy"],"weight":0.5}';
  const fixture = resolve(NODE_SOURCE_PACKAGE, "tests/fixtures/json-shop");
  const stage = await mkdtemp(join(tmpdir(), "type-bridge-node-json-shop-"));
  let database: ReturnType<typeof connectIntegration> | undefined;
  try {
    run("cargo", ["run", "--quiet", "--locked", "-p", "type-bridge-schema-codegen", "--example",
      "emit_typescript_acceptance", "--", resolve(fixture, "schema.yaml"), stage], CORE);
    const scope = resolve(stage, "node_modules/@type-bridge");
    await mkdir(scope, { recursive: true });
    await symlink(NODE_RUNTIME_PACKAGE, resolve(scope, "node"), process.platform === "win32" ? "junction" : "dir");
    await copyFile(resolve(fixture, "check.ts"), resolve(stage, "src/check.ts"));
    run(resolve(NODE_SOURCE_PACKAGE, "node_modules/.bin/tsc"), ["-p", "tsconfig.json"], stage);
    const { Item } = await import(pathToFileURL(resolve(stage, "dist/index.js")).href);
    type StoredItem = { readonly iid: IidValue; readonly stock: { readonly value: bigint } };
    database = connectIntegration();
    database.resetDatabase();
    await defineSchema(database, await readFile(resolve(fixture, "provider.tql"), "utf8"));

    // The feed becomes a model, is put, and is read back.
    const coke = Item.fromJson(FEED);
    await database.write(Item.put(coke));
    const stored = await database.read<StoredItem>(Item.get("Coke").one());
    assert.equal(stored.stock.value, 19n);

    // Printed, it is the feed again, and it loads again.
    const printed = Item.toJson(stored);
    assert.equal(printed, FEED);
    Item.fromJson(printed);

    // Coke is taken off the shelf; the read model is put back without naming
    // a field, and the new Coke prints as the feed: the put wrote every field.
    await database.write(Item.get("Coke").delete());
    const [restored]: StoredItem[] = await database.write(Item.put(stored));
    assert.notEqual(restored.iid.toString(), stored.iid.toString());
    assert.equal(Item.toJson(await database.read<StoredItem>(Item.get("Coke").one())), FEED);

    // A feed that writes the name in lowercase breaks the schema's regex:
    // it is refused while loading, with the core's code.
    assert.throws(() => Item.fromJson(FEED.replace("Coke", "coke")), { code: "regex_constraint_violation" });
  } finally {
    try {
      database?.deleteDatabase();
    } finally {
      database?.close();
      await rm(stage, { recursive: true, force: true });
    }
  }
});

/**
 * The acceptance fixture's generated package, staged with this runtime: the
 * one a release supplies in TYPE_BRIDGE_GENERATED_NODE_STAGE, or one
 * generated now. `remove` leaves a supplied stage as it found it.
 */
async function generatedFixture(prefix: string): Promise<{ stage: string; generatedDirectory: string; remove(): Promise<void> }> {
  const supplied = process.env.TYPE_BRIDGE_GENERATED_NODE_STAGE;
  const stage = supplied === undefined ? await mkdtemp(join(tmpdir(), prefix)) : resolve(supplied);
  const generatedDirectory = resolve(stage, "generated_package");
  const runtimeLink = resolve(stage, "node_modules/@type-bridge/node");
  const remove = () => rm(supplied === undefined ? stage : runtimeLink, { recursive: true, force: true });
  try {
    if (supplied === undefined) {
      run(resolve(ROOT, "scripts/ci/prepare_generated_live_fixture.sh"), ["node", stage], ROOT);
    }
    await mkdir(dirname(runtimeLink), { recursive: true });
    await rm(runtimeLink, { recursive: true, force: true });
    await symlink(NODE_RUNTIME_PACKAGE, runtimeLink, process.platform === "win32" ? "junction" : "dir");
    if (supplied === undefined) {
      run(resolve(NODE_SOURCE_PACKAGE, "node_modules/.bin/tsc"), ["--project", resolve(generatedDirectory, "tsconfig.json")], generatedDirectory);
    }
  } catch (error) {
    await remove();
    throw error;
  }
  return { stage, generatedDirectory, remove };
}

/**
 * Ada, Grace and Linus, four robots and the relations between them are
 * written, read and deleted with step statements on the acceptance
 * fixture, directly and over the proxy. Each route names its people with
 * its own suffix; the robots, whose keys are integers, leave before the
 * next route starts.
 */
test("the acceptance fixture's people, robots and relations round-trip on step statements", { timeout: 360_000 }, async (t) => {
  let fixture: Awaited<ReturnType<typeof generatedFixture>> | undefined;
  let database: ReturnType<typeof connectIntegration> | undefined;
  let server: Awaited<ReturnType<typeof smokeServer>> | undefined;
  try {
    fixture = await generatedFixture("type-bridge-node-step-fixture-");
    const generated = await import(pathToFileURL(resolve(fixture.generatedDirectory, "dist/index.js")).href);
    const {
      Actor, Container, Counter, Employment, Event, Interaction, Membership, NetworkLink, Person, PlainActivity, Robot,
      QueryExecutionResourceLimits, collect, connectProxy, count, max, mean, median, min, optional, plan, select, std, sum,
    } = generated;
    requireProfileServerVersion(REMOTE_PROFILE, await detectTypeDBServerVersion(TYPEDB_ADDRESS, TYPEDB_HTTP_PORT));
    database = connectIntegration();
    database.resetDatabase();
    await defineSchema(database, await readFile(PROVIDER_SCHEMA, "utf8"));
    server = await smokeServer(await readFile(resolve(fixture.stage, "schema-authority.json"), "utf8"));
    const proxy = await connectProxy(`http://127.0.0.1:${server.port}`);

    const typeOf = (model: { __typebridgeModel: string }) => JSON.parse(model.__typebridgeModel).label;
    const refusals: Record<string, unknown>[] = [];
    for (const [target, route] of [[database, "direct"], [proxy, "proxy"]] as const) {
      const key = (name: string) => `${name}-${route}`;
      const earlier = { valDate: new Date("2026-07-28T00:00:00Z"), valDatetime: new Date("2026-07-28T12:34:56Z") };
      const later = { valDate: new Date("2026-07-29T00:00:00Z"), valDatetime: new Date("2026-07-29T12:34:56Z") };
      const person = (name: string, score: bigint, values: Record<string, unknown> = {}) => Person.insert({
        identifier: key(name), score, valBool: false, valConstrained: 20n, valDouble: 1.5, valDecimal: "1.5", valDuration: "PT1S",
        ...earlier, valDatetimeTz: earlier.valDatetime, ...values,
      }).one();
      // Ada holds the later or larger value of every scalar domain, the only
      // aliases (one with characters TypeQL escapes) and the only `score__gte`.
      const special = "quote'\"\\line\nunicode-λ";
      const [ada, grace, linus] = await target.write((tx: any) => [
        tx.stage(person("ada", 3n, {
          nickname: "ada", aliases: [key("alpha"), key(special)], fooBar: 7n, scoreGte: 8n,
          valBool: true, valDouble: 3.5, valDecimal: "3.5", valDuration: "PT3S", ...later, valDatetimeTz: later.valDatetime,
        })),
        tx.stage(person("grace", 5n)),
        tx.stage(person("linus", 7n)),
      ]);
      const [adaKey, graceKey] = [Person.get(key("ada")), Person.get(key("grace"))];

      await t.test(`${route} each condition finds the people it names`, async () => {
        const stored = await target.read(adaKey.one());
        assert.ok(stored.iid.equals(ada.iid));
        assert.deepEqual(stored.aliases.map((alias: { value: string }) => alias.value).sort(), [key("alpha"), key(special)].sort());
        const team = Person.where(Person.identifier.endsWith(`-${route}`));
        for (const [conditions, names] of [
          [[Person.score.ge(5n)], ["grace", "linus"]],
          [[Person.score.eq(3n).or(Person.score.eq(5n))], ["ada", "grace"]],
          // Each alias is a row, as TypeQL's `has aliases $a` binds them.
          [[Person.aliases.isPresent()], ["ada", "ada"]],
          [[Person.aliases.isPresent().not()], ["grace", "linus"]],
          [[Person.aliases.eq(key(special))], ["ada"]],
          [[Person.iid.in([ada.iid, linus.iid])], ["ada", "linus"]],
          [[Person.fooBar.eq(7n), Person.scoreGte.eq(8n)], ["ada"]],
          // A person without `score__gte` has no value to compare, as in TypeQL's `has`.
          [[Person.score.lt(Person.scoreGte)], ["ada"]],
          [[Person.identifier.startsWith("ada-").and(Person.identifier.contains("a-")), Person.nickname.like("^a.a$")], ["ada"]],
          [[Person.identifier.ne(key("grace")).not().or(Person.score.eq(7n))], ["grace", "linus"]],
          [[
            Person.valBool.eq(true), Person.valDouble.ge(3.5), Person.valDecimal.ge("3.5"), Person.valDuration.eq("PT3S"),
            Person.valDate.ge(later.valDate), Person.valDatetime.ge(later.valDatetime), Person.valDatetimeTz.ge(later.valDatetime),
          ], ["ada"]],
        ] as const) {
          const found = await target.read(team.where(...conditions).sort(team.identifier));
          assert.deepEqual(found.map((row: any) => row.identifier.value), names.map(key));
        }
        // TypeDB has no negative duration: explained or read, one is refused.
        const negative = team.where(Person.valDuration.eq("-P1D"));
        const outOfRange = { name: "TypeBridgeError", code: "provider_duration_out_of_range" };
        assert.throws(() => negative.explain(), outOfRange);
        await assert.rejects(target.read(negative), outOfRange);
        assert.deepEqual(
          await target.read(team.reduce(count(), sum(Person.score), min(Person.score), max(Person.score),
            mean(Person.score), median(Person.score), std(Person.score))),
          [3n, 15n, 3n, 7n, 5, 5, 2],
        );
        const byBool = await target.read(team.groupBy(Person.valBool).reduce(count(), sum(Person.score)));
        assert.deepEqual(byBool.map(([group, values]: any) => [group.value, values]).sort(), [[false, [2n, 12n]], [true, [1n, 3n]]]);
      });

      await t.test(`${route} relations hydrate the players they link`, async () => {
        // An employment is a membership whose member is its employee.
        const membership = await target.write(Membership.insert({ member: adaKey }).one());
        const employment = await target.write(Employment.insert({ employee: adaKey }).one());
        const memberships = await target.read(Membership.where(Membership.member.eq(adaKey)));
        assert.deepEqual(memberships.map(typeOf).sort(), ["employment", "membership"]);
        const [base] = memberships.filter((row: any) => row.iid.equals(membership.iid));
        const [subtype] = memberships.filter((row: any) => row.iid.equals(employment.iid));
        assert.ok(base.member.iid.equals(ada.iid));
        assert.ok(subtype.employee.iid.equals(ada.iid));
        assert.equal(Object.hasOwn(subtype, "member"), false);

        const event = await target.write(Event.insert({ subject: adaKey }).one());
        const [[who, what]] = await target.read(select(adaKey, Event.where(Event.subject.eq(adaKey))));
        assert.ok(who.iid.equals(ada.iid));
        assert.ok(what.iid.equals(event.iid));
        assert.ok(what.subject.iid.equals(ada.iid));
        const container = await target.write(Container.insert({ item: Event.where(Event.iid.eq(event.iid)) }).one());
        const [item] = (await target.read(Container.where(Container.iid.eq(container.iid)).one())).item;
        assert.equal(typeOf(item), "event");
        assert.ok(item.iid.equals(event.iid));

        // A keyed link from Ada to Grace: a put of it finds it, set renames it, link adds a participant.
        const link = NetworkLink.get(key("link"));
        const values = { identifier: key("link"), nickname: "primary", origin: adaKey, destination: graceKey, participant: adaKey };
        const inserted = await target.write(NetworkLink.insert(values).one());
        const [existing] = await target.write(NetworkLink.put([values]));
        assert.ok(existing.iid.equals(inserted.iid));
        await target.write(link.set({ nickname: "updated" }));
        await target.write(link.link({ participant: graceKey }));
        const stored = await target.read(link.where(NetworkLink.nickname.isPresent()).one());
        assert.equal(stored.nickname.value, "updated");
        assert.ok(stored.origin.iid.equals(ada.iid));
        assert.ok(stored.destination.iid.equals(grace.iid));
        assert.deepEqual(stored.participant.map(typeOf), ["person", "person"]);
        const [deleted] = await target.write(link.delete());
        assert.equal(deleted.deleted, true);
        assert.equal(await target.read(link.count()), 0n);

        // A plain activity's participant role is inherited from an abstract one.
        const activity = await target.write(PlainActivity.insert({ participant: adaKey }).one());
        const joined = PlainActivity.where(PlainActivity.participant.eq(adaKey));
        const found = await target.read(joined.one());
        assert.ok(found.iid.equals(activity.iid));
        assert.ok(found.participant.iid.equals(ada.iid));
        await target.write(joined.delete());
        assert.equal(await target.read(joined.count()), 0n);

        // A role-player budget of zero refuses a hydrated relation.
        const limited = target.withLimits(new QueryExecutionResourceLimits({ rolePlayers: 0n }));
        await assert.rejects(limited.read(Membership.where(Membership.iid.eq(membership.iid)).one()), (error: any) => {
          const { category, code, path, details: { actual, maximum } } = error;
          refusals.push({ category, code, path, actual, maximum });
          return error.category === "resource_limit";
        });
      });

      await t.test(`${route} a selection counts the rows it answers`, async () => {
        // Ada holds two aliases, a nickname and two links, Grace and Linus
        // none: a multi-valued field and an optional column add rows, a
        // collected one none. A window bounds the rows, count and exists
        // answer them, and distinct only merges equal rows.
        const team = Person.where(Person.identifier.endsWith(`-${route}`));
        const links = NetworkLink.where(NetworkLink.origin.eq(team));
        for (const name of ["count-a", "count-b"]) {
          await target.write(NetworkLink.insert({ identifier: key(name), origin: adaKey, destination: graceKey }));
        }
        const cell = (value: any): string => value === null || value === undefined ? "null"
          : Array.isArray(value) ? `[${value.map(cell).sort().join(",")}]`
          : value.iid !== undefined ? String(value.iid)
          : String(value.value ?? value);
        const tuple = (row: any[]) => row.map(cell).join("|");
        const scope = (error: any) => error.code === "query_plan_step_collect_scope";
        // Rows, count and exists are refused alike.
        const refuses = async (selection: any) => {
          for (const step of [selection, selection.count(), selection.exists()]) {
            await assert.rejects(async () => target.read(step), scope);
          }
        };
        // (selection, its rows, whether `distinct` is refused: its members
        // join a person no column shows)
        const cases: [any, number, boolean][] = [
          [select(team, team.aliases), 4, false],
          [select(team.identifier, team.aliases), 4, false],
          [select(team, team.nickname), 3, false],
          [select(team.nickname, team.aliases), 4, false],
          [select(team, optional(links)), 4, false],
          [select(team.score, optional(links)), 4, false],
          [select(team, collect(links)), 3, false],
          [select(team.identifier, team.aliases, collect(links)), 4, true],
        ];
        for (const [selection, plain, refused] of cases) {
          const everything = (await target.read(selection)).map(tuple);
          assert.equal(everything.length, plain);
          const variants: [any, number][] = [
            [selection, plain],
            [selection.limit(1), 1],
            [selection.offset(1), plain - 1],
            [selection.sort(team.identifier).limit(2), 2],
          ];
          if (!refused) variants.push([selection.distinct(), new Set(everything).size]);
          for (const [variant, bound] of variants) {
            const rows = await target.read(variant);
            assert.equal(rows.length, bound);
            assert.equal(await target.read(variant.count()), BigInt(rows.length));
            assert.equal(await target.read(variant.exists()), rows.length > 0);
            for (const row of rows) assert.ok(everything.includes(tuple(row)), tuple(row));
          }
          if (refused) {
            await refuses(selection.distinct());
            continue;
          }
          const unique = new Set((await target.read(selection.distinct())).map(tuple));
          assert.deepEqual([...unique].sort(), [...new Set(everything)].sort());
        }
        // By the selection rule (docs/reference/query-plan.md): members
        // join their row's own person, though all three share
        // valConstrained 20. `distinct` merges rows equal on the columns,
        // so it needs the person as a column, and then keeps three rows.
        for (const selection of [select(team.valConstrained, collect(links)),
          select(team, team.valConstrained, collect(links)).distinct()]) {
          const sizes = (await target.read(selection)).map((row: any[]) => row[row.length - 1].length).sort();
          assert.deepEqual(sizes, [0, 0, 2]);
          assert.equal(await target.read(selection.count()), 3n);
        }
        await refuses(select(team.valConstrained, collect(links)).distinct());
        // A sort by a column orders its cells, an absent one first
        // ascending and last descending, and keeps every row; a key that
        // is not a column reads, under distinct, only a person a column shows.
        const sorted = async (selection: any) => {
          const rows = (await target.read(selection)).map(tuple);
          assert.equal(await target.read(selection.count()), BigInt(rows.length));
          return rows;
        };
        const nick = await sorted(select(team.identifier, team.nickname).sort(team.nickname));
        assert.deepEqual(nick.map((row: string) => row.endsWith("|null")), [true, true, false]);
        const nickDesc = await sorted(select(team.identifier, team.nickname).sort(team.nickname.desc()));
        assert.equal(nickDesc[0], `${key("ada")}|ada`);
        const alias = await sorted(select(team.identifier, team.aliases).sort(team.aliases));
        assert.deepEqual(alias.slice(2), [`${key("ada")}|${key("alpha")}`, `${key("ada")}|${key(special)}`]);
        const aliasDesc = await sorted(select(team.identifier, team.aliases, collect(links)).sort(team.aliases.desc()).limit(2));
        assert.deepEqual(aliasDesc.map((row: string) => row.split("|")[1]), [key(special), key("alpha")]);
        await refuses(select(team.nickname).sort(team.identifier).distinct());
        assert.equal((await sorted(select(team).sort(team.aliases).distinct())).length, 1);
        // A window after an earlier select bounds the rows, members whole.
        const windowed = plan(select(team).distinct(), select(team.identifier, team.aliases, collect(links)).limit(1));
        const [first, ...rest] = await target.read(windowed);
        assert.equal(rest.length, 0);
        assert.equal(first[2].length, cell(first[0]) === key("ada") ? 2 : 0);
        assert.equal(await target.read(windowed.count()), 1n);
        // An intermediate select keeps its meaning: its value is required.
        const named = plan(select(team, team.nickname), team);
        assert.deepEqual((await target.read(named)).map((row: any) => String(row.iid)), [String(ada.iid)]);
        assert.equal(await target.read(named.count()), 1n);
        // A collected column alone has no row to hold its members.
        await assert.rejects(async () => target.read(select(collect(links))), scope);
        await target.write(links.delete());
      });

      await t.test(`${route} a counter without a key is found and deleted by its IID`, async () => {
        const counter = await target.write(Counter.insert({ counterValue: 42n }).one());
        const byIid = Counter.where(Counter.iid.eq(counter.iid));
        assert.ok((await target.read(byIid.one())).iid.equals(counter.iid));
        const byValue = await target.read(Counter.where(Counter.counterValue.eq(42n)).limit(2));
        assert.deepEqual(byValue.map((row: any) => row.counterValue.value), [42n]);
        const [deleted] = await target.write(byIid.delete());
        assert.equal(deleted.deleted, true);
        assert.equal(await target.read(Counter.all().count()), 0n);
      });

      await t.test(`${route} robots keyed by integers act on people`, async () => {
        const robotIds = [-42n, 1n, 100n, 9999n];
        const robots = await target.write(Robot.insert(robotIds.map((robotId, index) => ({
          robotId, valConstrained: BigInt(index + 1), ...(robotId === -42n ? { nickname: "actor-robot" } : {}),
        }))));
        for (const robotId of robotIds) {
          assert.equal((await target.read(Robot.get(robotId).one())).robotId.value, robotId);
        }
        const ends = await target.read(Robot.where(Robot.robotId.eq(-42n).or(Robot.robotId.eq(9999n))).sort(Robot.robotId));
        assert.deepEqual(ends.map((robot: any) => robot.robotId.value), [-42n, 9999n]);

        const helper = Robot.get(-42n);
        const { member } = await target.write(Membership.insert({ member: helper }).one());
        assert.equal(typeOf(member), "robot");
        assert.ok(member.iid.equals(robots[0].iid));
        // The robot assists Ada and Ada reads for Grace: both actors are in
        // the abstract actor family, each hydrated as its own type.
        await target.write((tx: any) => [
          tx.stage(Interaction.insert({ identifier: key("assist"), nickname: "assist", actor: helper, target: adaKey })),
          tx.stage(Interaction.insert({ identifier: key("read"), nickname: "read", actor: adaKey, target: graceKey })),
        ]);
        const named = Actor.where(Actor.nickname.contains("a"));
        const acted = await target.read(Interaction.where(Interaction.actor.eq(named), Interaction.identifier.endsWith(`-${route}`))
          .sort(Interaction.identifier));
        assert.deepEqual(acted.map((row: any) => [row.identifier.value, typeOf(row.actor)]), [[key("assist"), "robot"], [key("read"), "person"]]);

        // The robot cannot leave while its membership needs it as the one
        // member; once the membership goes, the interaction keeps its target,
        // as TypeDB keeps a relation with a player left.
        await assert.rejects(target.write(helper.delete()), { code: "commit_definitely_aborted" });
        await target.write(Membership.exact().where(Membership.member.eq(helper)).delete());
        await target.write(helper.delete());
        const survivor = await target.read(Interaction.get(key("assist")).one());
        assert.equal(survivor.actor, null);
        assert.ok(survivor.target.iid.equals(ada.iid));
        await target.write(Robot.all().delete());
        assert.equal(await target.read(Robot.all().count()), 0n);
      });

      await t.test(`${route} a write block reads the robot it inserted`, async () => {
        const robot = Robot.get(27004601n);
        const [inserted, read, counted, grouped] = await target.write((tx: any) => [
          tx.stage(Robot.insert({ robotId: 27004601n, valConstrained: 7n }).one()),
          tx.stage(robot.one()),
          tx.stage(robot.count()),
          tx.stage(robot.groupBy(Robot.robotId).reduce(count())),
        ]);
        assert.ok(read.iid.equals(inserted.iid));
        assert.equal(counted, 1n);
        assert.deepEqual(grouped.map(([group, values]: any) => [group.value, values]), [[27004601n, [1n]]]);
        await target.write(robot.delete());
      });

      // Bounded reachability has no step spelling in Node, so its depth refusals are not run here.
      await t.test(`${route} a read past the core's output caps is refused with its code`, async () => {
        const people = Person.all();
        // Each reducer is an output column; a reduce of none is refused by the term limit's code.
        for (const [build, code, limit, maximum] of [
          [() => select(...Array.from({ length: 17 }, () => Person.all())), "query_plan_output_limit", "selected_slots", "16"],
          [() => people.reduce(...Array.from({ length: 17 }, () => count())), "query_plan_output_limit", "selected_slots", "16"],
          [() => people.reduce(), "query_plan_reduce_term_limit", "boolean_terms", "256"],
        ] as const) {
          await assert.rejects(async () => target.read(build()), (error: any) => {
            assert.deepEqual([error.category, error.code, error.details.limit.value, error.details.maximum.value],
              ["resource_limit", code, limit, maximum]);
            return true;
          });
        }
      });
    }
    assert.equal(refusals.length, 2);
    // The proxy refuses with the same code and counts; it also names the limit it applied and its scope.
    assert.deepEqual(refusals[1], refusals[0]);
  } catch (error) {
    process.stderr.write(server?.stderr() ?? "");
    throw error;
  } finally {
    await server?.stop();
    try {
      database?.deleteDatabase();
    } finally {
      database?.close();
      await fixture?.remove();
    }
  }
});

/**
 * The queries journey on step statements, direct and over the proxy. Each
 * connection reads the journey's records with steps; both must answer what
 * the journey expects, less the fields Node records as gaps. With
 * `TYPE_BRIDGE_SDK_QUERIES_REPORT` set, the answers and the proof fragments
 * become Node's conformance report.
 */
test("the queries journey reads its records with step statements, directly and over the proxy", { timeout: 360_000 }, async () => {
  const reportPath = process.env.TYPE_BRIDGE_SDK_QUERIES_REPORT;
  const identity = sdkReportIdentity("queries");
  let fixture: Awaited<ReturnType<typeof generatedFixture>> | undefined;
  let database: ReturnType<typeof connectIntegration> | undefined;
  let server: Awaited<ReturnType<typeof smokeServer>> | undefined;
  let report: Record<string, unknown> | undefined;
  try {
    fixture = await generatedFixture("type-bridge-node-queries-");
    const generated = await import(pathToFileURL(resolve(fixture.generatedDirectory, "dist/index.js")).href);
    const { Employee, Manager, Membership, NetworkLink, Person, connectProxy } = generated;
    const semanticFingerprint = JSON.parse(generated.SEMANTIC_SCHEMA_FINGERPRINT_JSON);
    const projectionFingerprint = JSON.parse(generated.PROJECTION_FINGERPRINT_JSON);
    assert.equal(semanticFingerprint.semantic_profile, REMOTE_PROFILE);
    const serverVersion = await detectTypeDBServerVersion(TYPEDB_ADDRESS, TYPEDB_HTTP_PORT);
    requireProfileServerVersion(REMOTE_PROFILE, serverVersion);
    if (reportPath !== undefined) {
      await validateSdkReportPath(reportPath);
      requireSdkServerVersion(identity, serverVersion);
    }
    const catalogRaw = await readFile(SDK_QUERIES_CATALOG);
    const catalog = JSON.parse(catalogRaw.toString("utf8"));
    const journeyRaw = await readFile(SDK_QUERIES_JOURNEY);
    const journey = JSON.parse(journeyRaw.toString("utf8"));
    assert.equal(journey.format, "typebridge.sdk-queries-journey/v1");
    assert.equal(journey.fixture_id, catalog.fixture.id);
    assert.equal(journey.version, catalog.fixture.version);
    const expected = sdkJourneyExpected(journey, "node");

    database = connectIntegration();
    database.resetDatabase();
    await defineSchema(database, await readFile(PROVIDER_SCHEMA, "utf8"));
    const db = generated.connect(new generated.DirectConnectionPolicy(TYPEDB_ADDRESS, INTG_DATABASE, {
      username: TYPEDB_USERNAME, password: TYPEDB_PASSWORD, httpPort: TYPEDB_HTTP_PORT,
      ...(process.env.TYPEDB_TLS_ROOT_CA === undefined ? {} : { tls: "custom_root", tlsRootCa: process.env.TYPEDB_TLS_ROOT_CA }),
    }));
    try {
      // The journey's records, written with step inserts; a relation names
      // its players by key.
      const models: Record<string, any> = {
        person: Person, employee: Employee, manager: Manager, membership: Membership, "network-link": NetworkLink,
      };
      const value = (field: any): unknown => {
        switch (field.kind) {
          case "long": return BigInt(field.value);
          case "double": return Buffer.from(field.bits, "hex").readDoubleBE();
          case "date": return new Date(`${field.value}T00:00:00Z`);
          case "datetime": return new Date(`${field.value}Z`);
          case "datetime_tz": return new Date(field.value);
          default: return field.value;
        }
      };
      const records = journey.records;
      const inserts = new Map<string, any>(journey.create_order.map((name: string, index: number) => [
        name,
        [...records.people, records.employee, records.manager, records.membership, records.network_link][index],
      ]));
      const iids = new Map<string, IidValue>();
      for (const [name, record] of inserts) {
        const row: Record<string, unknown> = {};
        for (const [field, given] of Object.entries<any>(record.fields ?? {})) {
          row[field.replace(/_+([a-z])/g, (_, letter: string) => letter.toUpperCase())] =
            Array.isArray(given) ? given.map(value) : value(given);
        }
        // A role given several players links each in one insert, as
        // TypeQL's `links (participant: $a, participant: $d)`.
        for (const [role, players] of Object.entries<any>(record.roles ?? {})) {
          const things = players.map((player: any) => models[player.model].get(player.key));
          row[role] = things.length === 1 ? things[0] : things;
        }
        const model = models[record.model];
        const inserted = await db.write(model.insert(row).one());
        iids.set(name, inserted.iid);
        modelPlanIdentity(name, inserted.iid);
      }
      const ada = Person.where(Person.iid.eq(iids.get("query-ada")));
      const membership = Membership.where(Membership.iid.eq(iids.get("query-membership")));
      const readAfterCreate = [await db.read(ada.exists()), (await db.read(membership.one())).member] as const;

      const direct = await sdkQueriesObserve(generated, db, iids);
      const trace = join(fixture.stage, "requests.jsonl");
      server = await smokeServer(await readFile(resolve(fixture.stage, "schema-authority.json"), "utf8"), trace);
      const requests = () => readFileSync(trace, "utf8").split("\n")
        .filter((line) => line !== "" && JSON.parse(line).event === "request").length;
      const remote = await sdkQueriesObserve(generated, await connectProxy(`http://127.0.0.1:${server.port}`), iids, requests);
      const exchange = remote.remote_one_exchange;
      delete remote.remote_one_exchange;
      // One program, two connections: they must agree before either is reported.
      assert.deepEqual(remote, direct);

      // A step one() over Ada and Dana answers two rows; the capture build
      // records its plan for the twin.
      let diagnostic: Record<string, unknown> | undefined;
      modelPlanMark("structured_query_diagnostic.one");
      try {
        await db.read(Person.where(Person.iid.in([iids.get("query-ada"), iids.get("query-dana")])).one());
      } catch (error) {
        diagnostic = sdkQueriesCardinalityDiagnostic(error);
      } finally {
        modelPlanMark();
      }
      assert.notEqual(diagnostic, undefined, "a step one() over two rows must fail");

      for (const name of journey.cleanup_order) {
        const model = models[inserts.get(name).model];
        assert.equal(await db.write(model.where(model.iid.eq(iids.get(name))).delete().count()), 1n);
      }
      const deleted = [await db.read(ada.exists()), await db.read(membership.exists())];

      const observed = new Map<string, Record<string, unknown>>();
      for (const [name, observation] of Object.entries(direct)) {
        observed.set(observationKey(name, "direct_runtime"), observation);
        observed.set(observationKey(name, "remote_runtime"), observation);
      }
      observed.set(observationKey("remote_one_exchange", "remote_runtime"), exchange);
      observed.set(observationKey("structured_query_diagnostic", "diagnostic"), diagnostic!);
      const adaRecord = inserts.get("query-ada");
      observed.set(observationKey("entity_lifecycle", "direct_runtime"), {
        created: iids.get("query-ada") instanceof Iid,
        deleted: deleted[0] === false,
        key: adaRecord.fields.identifier.value,
        model: adaRecord.model,
        read_after_create: readAfterCreate[0],
      });
      observed.set(observationKey("relation_lifecycle", "direct_runtime"), {
        created: iids.get("query-membership") instanceof Iid,
        deleted: deleted[1] === false,
        model: inserts.get("query-membership").model,
        player_key: sdkQueriesKey(readAfterCreate[1]),
        role: "member",
      });
      for (const [key, observation] of observed) {
        assert.deepEqual(observation, expected[key.split("\u0000")[0]], key);
      }
      assert.equal(observed.size, 32, "queries measures 32 live lanes");

      if (reportPath !== undefined) {
        for (const [key, observation] of loadSdkQueriesProofObservations()) {
          assert.equal(observed.has(key), false, `proof fragment duplicated live lane ${key}`);
          observed.set(key, observation);
        }
        assert.equal(observed.size, 35, "queries reports 32 live and 3 proof lanes");
        report = await sdkQueriesReport(
          identity, catalogRaw, catalog, journeyRaw, semanticFingerprint, projectionFingerprint,
          sdkResults(catalog, expected, observed),
        );
      }
    } finally {
      db.close();
    }
  } finally {
    await server?.stop();
    database?.deleteDatabase();
    await fixture?.remove();
  }
  if (report !== undefined) await publishSdkReport(reportPath!, report);
});
test(
  "node.sdk_models_data_model_runtime_live",
  { skip: !Object.hasOwn(sdkProfileMatrix("models"), REMOTE_PROFILE), timeout: 360_000 },
  async () => {
    const suppliedStage = process.env.TYPE_BRIDGE_GENERATED_NODE_STAGE;
    const stage = suppliedStage === undefined
      ? await mkdtemp(join(tmpdir(), "type-bridge-node-ordered-projection-"))
      : resolve(suppliedStage);
    const ownsStage = suppliedStage === undefined;
    const generatedDirectory = resolve(stage, "generated_ordered");
    let database: ReturnType<typeof connectIntegration> | undefined;
    let failure: unknown;

    try {
      if (ownsStage) {
        run(
          resolve(ROOT, "scripts/ci/prepare_generated_live_fixture.sh"),
          ["node", stage],
          ROOT,
        );
      }

      const packageScope = resolve(stage, "node_modules/@type-bridge");
      await mkdir(packageScope, { recursive: true });
      await rm(resolve(packageScope, "node"), { recursive: true, force: true });
      await symlink(
        NODE_RUNTIME_PACKAGE,
        resolve(packageScope, "node"),
        process.platform === "win32" ? "junction" : "dir",
      );
      if (ownsStage) {
        run(
          resolve(NODE_SOURCE_PACKAGE, "node_modules/.bin/tsc"),
          ["--project", resolve(generatedDirectory, "tsconfig.json")],
          generatedDirectory,
        );
      }

      database = connectIntegration();
      database.resetDatabase();
      await defineSchema(database, await readFile(SDK_MODELS_PROVIDER_SCHEMA, "utf8"));
      const steps = await import(pathToFileURL(resolve(generatedDirectory, "dist/index.js")).href);
      const observations = await sdkModelsSupplementObservations(steps, database);
      const journey = JSON.parse(await readFile(SDK_MODELS_JOURNEY, "utf8"));
      const expected = sdkJourneyExpected(journey, "node");
      for (const [key, observation] of observations) {
        assert.deepEqual(observation, expected[key.split("\u0000")[0]], key);
      }

      await sdkModelsEmptyOrderedPlans(steps, database);

      const supplementPath = process.env.TYPE_BRIDGE_SDK_MODELS_NODE_SUPPLEMENT;
      if (supplementPath !== undefined) {
        const identity = sdkReportIdentity("models");
        requireSdkServerVersion(
          identity,
          await detectTypeDBServerVersion(TYPEDB_ADDRESS, TYPEDB_HTTP_PORT),
        );
        requireSdkFingerprints(
          identity,
          JSON.parse(steps.SEMANTIC_SCHEMA_FINGERPRINT_JSON),
          JSON.parse(steps.PROJECTION_FINGERPRINT_JSON),
        );
        const results = [...observations.entries()].map(([key, observation]) => {
          const [observationRef, proofKind] = key.split("\u0000");
          return {
            observation_ref: observationRef,
            proof_kind: proofKind,
            outcome: "passed",
            observation,
          };
        }).sort((left, right) =>
          compareText(left.observation_ref, right.observation_ref)
          || compareText(left.proof_kind, right.proof_kind)
        );
        assert.equal(results.length, 7);
        await publishSdkReport(supplementPath, {
          format: "typebridge.sdk-models-live-supplement/v1",
          binding: "node",
          semantic_profile: identity.semanticProfile,
          producer: "node.sdk-models-data-model-runtime-live",
          semantic_fingerprint: identity.expectedFingerprints.semantic,
          projection_fingerprint: identity.expectedFingerprints.projections.node,
          results,
        });
      }
    } catch (error) {
      failure = error;
    }

    try {
      database?.deleteDatabase();
    } catch (error) {
      failure ??= error;
    }
    try {
      await rm(
        ownsStage ? stage : resolve(stage, "node_modules", "@type-bridge", "node"),
        { recursive: true, force: true },
      );
    } catch (error) {
      failure ??= error;
    }
    if (failure !== undefined) throw failure;
  },
);

test(
  "node.sdk_serialization_live",
  {
    skip: !Object.hasOwn(sdkProfileMatrix("serialization"), REMOTE_PROFILE)
      || process.env.TYPE_BRIDGE_SDK_SERIALIZATION_NODE_EVIDENCE === undefined,
    timeout: 360_000,
  },
  async () => {
    const evidencePath = process.env.TYPE_BRIDGE_SDK_SERIALIZATION_NODE_EVIDENCE;
    assert.notEqual(evidencePath, undefined);
    const suppliedStage = process.env.TYPE_BRIDGE_GENERATED_NODE_STAGE;
    const stage = suppliedStage === undefined
      ? await mkdtemp(join(tmpdir(), "type-bridge-node-serialization-live-"))
      : resolve(suppliedStage);
    const ownsStage = suppliedStage === undefined;
    const generatedDirectory = resolve(stage, "generated_ordered");
    let database: ReturnType<typeof connectIntegration> | undefined;
    const trace = join(stage, `serialization-${randomUUID()}.jsonl`);
    let server: Awaited<ReturnType<typeof smokeServer>> | undefined;
    let failure: unknown;

    try {
      if (ownsStage) {
        run(resolve(ROOT, "scripts/ci/prepare_generated_live_fixture.sh"), ["node", stage], ROOT);
      }
      const packageScope = resolve(stage, "node_modules/@type-bridge");
      await mkdir(packageScope, { recursive: true });
      await rm(resolve(packageScope, "node"), { recursive: true, force: true });
      await symlink(
        NODE_RUNTIME_PACKAGE,
        resolve(packageScope, "node"),
        process.platform === "win32" ? "junction" : "dir",
      );
      if (ownsStage) {
        run(
          resolve(NODE_SOURCE_PACKAGE, "node_modules/.bin/tsc"),
          ["--project", resolve(generatedDirectory, "tsconfig.json")],
          generatedDirectory,
        );
      }
      const { Employment, Person, connectProxy, plan, select } = await import(
        pathToFileURL(resolve(generatedDirectory, "dist/index.js")).href
      );

      database = connectIntegration();
      database.resetDatabase();
      // The v5 assembler stamps the lane's `server_version`; this gate keeps the
      // evidence on that exact server.
      requireSdkServerVersion(
        sdkReportIdentity("serialization"),
        await detectTypeDBServerVersion(TYPEDB_ADDRESS, TYPEDB_HTTP_PORT),
      );
      await defineSchema(database, await readFile(SDK_MODELS_PROVIDER_SCHEMA, "utf8"));
      const employee = Person.get("v5-live-person");
      await database.write(plan(
        Person.insert({
          identifier: "v5-live-person", score: 70n, valBool: true, valConstrained: 55n,
          valDate: new Date("2026-08-03T00:00:00.000Z"), valDatetime: new Date("2026-08-03T03:55:00.000Z"),
          valDatetimeTz: new Date("2026-08-03T03:55:00.000Z"), valDecimal: "128.45", valDouble: 8.14,
          valDuration: "P6D",
        }),
        Employment.insert({ employee }),
      ));

      const pair = select(Employment.where(Employment.employee.eq(employee)), employee).one();
      const [directEmployment, directPerson] = await database.read<[unknown, unknown]>(pair);
      const entitySnapshot = Person.encodeSnapshot(directPerson);
      const relationSnapshot = Employment.encodeSnapshot(directEmployment);

      server = await smokeServer(await readFile(resolve(stage, "schema-authority-ordered.json"), "utf8"), trace);
      const proxy = await connectProxy(`http://127.0.0.1:${server.port}`);
      const [remoteEmployment, remotePerson] = await proxy.read(pair);
      const remoteExchangeCount = (await readFile(trace, "utf8")).split("\n")
        .filter((line) => line !== "" && JSON.parse(line).event === "request").length;
      assert.equal(remoteExchangeCount, 1);
      assert.deepEqual(Person.encodeSnapshot(remotePerson), entitySnapshot);
      assert.deepEqual(Employment.encodeSnapshot(remoteEmployment), relationSnapshot);

      await publishSdkReport(evidencePath!, {
        binding: "node",
        direct_remote_equal: true,
        entity_snapshot_b64: Buffer.from(entitySnapshot).toString("base64"),
        format: "typebridge.sdk-serialization-live-codec-evidence/v1",
        relation_snapshot_b64: Buffer.from(relationSnapshot).toString("base64"),
        remote_exchange_count: remoteExchangeCount,
      });
    } catch (error) {
      failure ??= error;
    }
    try {
      await server?.stop();
    } catch (error) {
      failure ??= error;
    }
    try {
      database?.deleteDatabase();
    } catch (error) {
      failure ??= error;
    }
    try {
      database?.close();
    } catch (error) {
      failure ??= error;
    }
    try {
      if (!ownsStage) await rm(trace, { force: true });
      await rm(
        ownsStage ? stage : resolve(stage, "node_modules", "@type-bridge", "node"),
        { recursive: true, force: true },
      );
    } catch (error) {
      failure ??= error;
    }
    if (failure !== undefined) throw failure;
  },
);

test("generated raw pair preserves driver values and transaction outcomes", { timeout: 360_000 }, async () => {
  const stage = await mkdtemp(join(tmpdir(), "type-bridge-node-raw-"));
  let database: ReturnType<typeof connectIntegration> | undefined;
  let server: Awaited<ReturnType<typeof smokeServer>> | undefined;
  const runtime = await import(pathToFileURL(resolve(NODE_RUNTIME_PACKAGE, "dist/public.js")).href);
  const normalize = (value: any): any => typeof value === "bigint" ? value.toString()
    : Array.isArray(value) ? value.map(normalize)
    : value !== null && typeof value === "object" ? Object.fromEntries(Object.entries(value).map(([key, item]) => [key, normalize(item)])) : value;
  const driverDocuments = (query: string, kind: "read" | "write"): any => {
    const script = `import json, os
from typedb.driver import TypeDB, Credentials, DriverOptions, DriverTlsConfig, TransactionType
root_ca = os.environ.get("TYPEDB_TLS_ROOT_CA")
tls = DriverTlsConfig.disabled() if root_ca is None else DriverTlsConfig.enabled_with_root_ca(root_ca)
with TypeDB.driver(os.environ["RAW_ADDRESS"], Credentials(os.environ["RAW_USER"], os.environ["RAW_PASSWORD"]), DriverOptions(tls)) as driver:
    with driver.transaction(os.environ["RAW_DATABASE"], TransactionType.WRITE if os.environ["RAW_KIND"] == "write" else TransactionType.READ) as tx:
        docs = list(tx.query(os.environ["RAW_QUERY"]).resolve().as_concept_documents())
        if os.environ["RAW_KIND"] == "write": tx.commit()
def normalize(value):
    if type(value) is int and abs(value) > 9007199254740991: return str(value)
    if isinstance(value, list): return [normalize(item) for item in value]
    if isinstance(value, dict): return {key: normalize(item) for key, item in value.items()}
    return value
print(json.dumps(normalize(docs)))`;
    // The oracle needs a Python with the official TypeDB driver: the interpreter
    // CI names in TYPE_BRIDGE_RAW_ORACLE_PYTHON, else UV_PROJECT_ENVIRONMENT (the
    // environment `uv run` uses), an active VIRTUAL_ENV, then the source-tree .venv.
    const environment = process.env["UV_PROJECT_ENVIRONMENT"] ?? process.env["VIRTUAL_ENV"] ?? ".venv";
    const python = process.env["TYPE_BRIDGE_RAW_ORACLE_PYTHON"] ?? resolve(ROOT, environment, "bin/python");
    const result = spawnSync(python, ["-c", script], {
      encoding: "utf8", env: { ...process.env, RAW_ADDRESS: TYPEDB_ADDRESS, RAW_USER: TYPEDB_USERNAME,
        RAW_PASSWORD: TYPEDB_PASSWORD, RAW_DATABASE: INTG_DATABASE, RAW_KIND: kind, RAW_QUERY: query },
    });
    assert.equal(result.status, 0, result.error?.message ?? result.stderr);
    return JSON.parse(result.stdout);
  };
  const integerValues = (answer: any): void => {
    const row = answer.answers[0];
    assert.equal(row.min, -9223372036854775808n);
    assert.equal(row.max, 9223372036854775807n);
    assert.equal(row.unsafe, 9007199254740993n);
    assert.equal(row.safe, 7);
    assert.equal(row.double, 1.25);
    assert.equal(Object.hasOwn(row, "__proto__"), true);
    assert.equal(row.__proto__, 1);
    assert.equal(Object.getPrototypeOf(row), Object.prototype);
  };
  const isCode = (code: string) => (error: unknown): boolean => error instanceof runtime.RawQueryError && (error as any).code === code;
  try {
    run(resolve(ROOT, "scripts/ci/prepare_generated_live_fixture.sh"), ["node", stage], ROOT);
    const packageScope = resolve(stage, "node_modules/@type-bridge");
    await mkdir(packageScope, { recursive: true });
    await symlink(NODE_RUNTIME_PACKAGE, resolve(packageScope, "node"), process.platform === "win32" ? "junction" : "dir");
    const generatedDirectory = resolve(stage, "generated_package");
    run(resolve(NODE_SOURCE_PACKAGE, "node_modules/.bin/tsc"), ["--project", resolve(generatedDirectory, "tsconfig.json")], generatedDirectory);
    const generated = await import(pathToFileURL(resolve(generatedDirectory, "dist/index.js")).href);
    database = connectIntegration();
    database.resetDatabase();
    await defineSchema(database, await readFile(PROVIDER_SCHEMA, "utf8"));
    const schema: any = await database.executeQuery("define entity raw-oracle; entity raw-atomic;", "schema");
    assert.equal(schema.queryType, "schema");
    const fields = "'min': -9223372036854775808, 'max': 9223372036854775807, 'unsafe': 9007199254740993, 'safe': 7, 'double': 1.25, '__proto__': 1";
    const insert = `insert $x isa raw-oracle; fetch { ${fields} };`;
    const fetch = `match $x isa raw-oracle; fetch { ${fields} };`;
    const oracleInsert = driverDocuments(insert, "write");
    const inserted: any = await database.executeQuery(insert, "write");
    integerValues(inserted);
    assert.deepEqual(normalize(inserted.answers), oracleInsert);
    const oracleFetch = driverDocuments(fetch, "read");
    const fetched: any = await database.executeQuery(fetch);
    integerValues(fetched);
    assert.deepEqual(normalize(fetched.answers), oracleFetch);
    const direct = await database.rawTransaction("write");
    await direct.executeQuery("insert $x isa raw-atomic;");
    await direct.executeQuery("insert $x isa raw-atomic;");
    const atomicFetch = "match $x isa raw-atomic; fetch { 'value': 1 };";
    assert.equal(((await direct.executeQuery(atomicFetch)) as any).answers.length, 2);
    await direct.rollback();
    assert.deepEqual(((await database.executeQuery(atomicFetch)) as any).answers, []);
    const authority = await readFile(resolve(stage, "schema-authority.json"), "utf8");
    for (const enabled of [true, false]) {
      const trace = resolve(stage, `raw-${enabled}.jsonl`);
      server = await smokeServer(authority, trace, enabled);
      const proxy = await generated.connectProxy(`http://127.0.0.1:${server.port}`);
      if (!enabled) {
        for (const kind of ["read", "write", "schema"] as const) {
          await assert.rejects(proxy.executeQuery("unchecked text", kind), isCode("raw_disabled"));
          const transaction = await proxy.rawTransaction(kind);
          await assert.rejects(transaction.executeQuery("unchecked text"), isCode("raw_disabled"));
          await assert.rejects(transaction.executeQuery("second"), isCode("raw_transaction_single_query"));
          await transaction.close();
        }
        await server.stop();
        continue;
      }
      const fetched = await proxy.executeQuery(fetch);
      integerValues(fetched);
      assert.deepEqual(normalize(fetched.answers), oracleFetch);
      const inserted = await proxy.executeQuery(insert, "write");
      integerValues(inserted);
      assert.deepEqual(normalize(inserted.answers), oracleInsert);
      assert.equal((await proxy.executeQuery("define entity raw-proxy-schema;", "schema")).queryType, "schema");
      const requests = (): number => readFileSync(trace, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line)).filter((event) => event.event === "raw_request").length;
      const before = requests();
      const transaction = await proxy.rawTransaction("write");
      await transaction.executeQuery("insert $x isa raw-atomic;");
      await assert.rejects(transaction.executeQuery("insert $x isa raw-atomic;"), isCode("raw_transaction_single_query"));
      await transaction.commit();
      await assert.rejects(transaction.rollback(), isCode("raw_transaction_already_committed"));
      await transaction.close();
      assert.equal(requests(), before + 1);
      assert.equal(((await database.executeQuery(atomicFetch)) as any).answers.length, 1);
      const read = await proxy.rawTransaction("read");
      await read.executeQuery(atomicFetch); await read.commit(); await read.rollback(); await read.close();
      await server.stop();
    }
  } catch (error) {
    process.stderr.write(server?.stderr() ?? ""); throw error;
  } finally {
    await server?.stop();
    try { database?.deleteDatabase(); database?.close(); }
    finally { await rm(stage, { recursive: true, force: true }); }
  }
});


test("generated temporal values and staged integers remain exact", { timeout: 360_000 }, async () => {
  const suppliedStage = process.env.TYPE_BRIDGE_GENERATED_NODE_STAGE;
  const stage = suppliedStage === undefined
    ? await mkdtemp(join(tmpdir(), "type-bridge-node-temporal-"))
    : resolve(suppliedStage);
  const generatedDirectory = resolve(stage, "generated_package");
  let database: ReturnType<typeof connectIntegration> | undefined;
  try {
    if (suppliedStage === undefined) run(resolve(ROOT, "scripts/ci/prepare_generated_live_fixture.sh"), ["node", stage], ROOT);
    const packageScope = resolve(stage, "node_modules/@type-bridge");
    await mkdir(packageScope, { recursive: true });
    await rm(resolve(packageScope, "node"), { recursive: true, force: true });
    await symlink(NODE_RUNTIME_PACKAGE, resolve(packageScope, "node"), process.platform === "win32" ? "junction" : "dir");
    run(resolve(NODE_SOURCE_PACKAGE, "node_modules/.bin/tsc"), ["--project", resolve(generatedDirectory, "tsconfig.json")], generatedDirectory);
    const { Person, select } = await import(pathToFileURL(resolve(generatedDirectory, "dist/index.js")).href);
    database = connectIntegration();
    database.resetDatabase();
    await defineSchema(database, await readFile(PROVIDER_SCHEMA, "utf8"));
    const db: any = database;
    const person = (identifier: string, fields: Record<string, unknown> = {}) => ({
      identifier, score: 1n, valBool: true, valConstrained: 20n,
      valDate: new Date("2024-01-02T00:00:00.000Z"), valDatetime: new Date("2024-01-02T03:04:05.123Z"),
      valDatetimeTz: new Date("2024-01-02T03:04:05.123Z"), valDecimal: "0.0000001", valDouble: 3.5,
      valDuration: "PT123S", ...fields,
    });
    const iids = (rows: any[]) => rows.map(modelIid);
    const fetchTemporal = (identifier: string) => database!.executeQuery(
      `match $p isa person, has identifier "${identifier}", has val_datetime $d, has val_datetime_tz $z, has val_date $day, has val_duration $duration; fetch {"d": $d, "z": $z, "day": $day, "duration": $duration};`,
      "read",
    );

    // A write keeps temporal text no Date can show, and an Integer past 2^53.
    const [fidelity] = await db.write(Person.insert(person("temporal-fidelity", {
      score: 9007199254740995n, valDate: "-0001-01-01", valDatetime: "2024-01-01T00:00:00.123456789",
      valDatetimeTz: "2024-01-01T00:00:00.123456789+09:00[Asia/Seoul]", valDuration: "P1M",
    })));
    const before = await fetchTemporal("temporal-fidelity");
    assert.equal(fidelity.valDatetime.canonical, "2024-01-01T00:00:00.123456789");
    assert.equal(fidelity.valDatetimeTz.canonical, "2024-01-01T00:00:00.123456789+09:00[Asia/Seoul]");
    assert.throws(() => fidelity.valDatetime.value, /canonical/);
    assert.throws(() => fidelity.valDatetimeTz.value, /canonical/);
    assert.equal(fidelity.score.value, 9007199254740995n);
    assert.deepEqual(await db.read(select(Person.get("temporal-fidelity").score)), [[9007199254740995n]]);
    // Each stored value, as read, finds its person.
    for (const name of ["valDate", "valDatetime", "valDatetimeTz", "valDuration"]) {
      assertIidsEqual(iids(await db.read(Person.where(Person[name].eq(fidelity[name].canonical)))), [fidelity.iid]);
    }
    assertIidsEqual(iids(await db.read(Person.where(Person.valDecimal.eq(fidelity.valDecimal.value)))), [fidelity.iid]);
    // A named zone matches as the same literal does in raw TypeQL.
    const raw: any = await database.executeQuery(
      'match $p isa person, has val_datetime_tz 2024-01-01T00:00:00.123456789 Asia/Seoul; fetch {"iid": iid($p)};', "read");
    assert.equal(raw.answers.length, 1);
    // A set and a put leave the stored temporal values as they were.
    const [updated] = await db.write(Person.get("temporal-fidelity").set({ valBool: false }));
    assert.equal(updated.valBool.value, false);
    assertIidsEqual(iids(await db.write(Person.put(updated))), [fidelity.iid]);
    assert.deepEqual(await fetchTemporal("temporal-fidelity"), before);

    // Each temporal field filters and writes by its read Date, its canonical
    // text and the authored value alike.
    for (const form of ["read", "canonical", "authored"] as const) {
      const authored = person(`temporal-${form}`);
      const [stored] = await db.write(Person.insert(authored));
      const values: Record<string, unknown> = {};
      for (const name of ["valDate", "valDatetime", "valDatetimeTz", "valDuration"] as const) {
        values[name] = form === "read" ? stored[name].value : form === "canonical" ? stored[name].canonical : authored[name];
        assertIidsEqual(iids(await db.read(Person.where(Person[name].eq(values[name])))), [stored.iid]);
      }
      const [scored] = await db.write(Person.where(Person.valDate.eq(values.valDate)).set({ score: 2n, ...values }));
      assert.equal(scored.score.value, 2n);
      assertIidsEqual(iids(await db.write(Person.put({ ...authored, ...values, score: 2n }))), [stored.iid]);
      await db.write(Person.where(Person.valDatetime.eq(values.valDatetime)).delete());
      assert.equal(await db.read(Person.get(`temporal-${form}`).count()), 0n);
    }

    // Years past the Date's four digits keep their canonical text and filter by it.
    const [expanded] = await db.write(Person.insert(person("expanded-native-years", {
      valDate: new Date("+010000-01-02T00:00:00.000Z"), valDatetime: new Date("-009999-01-02T03:04:05.000Z"),
      valDatetimeTz: new Date("-000001-01-02T03:04:05.000Z"),
    })));
    assert.equal(expanded.valDate.canonical, "+10000-01-02");
    assert.equal(expanded.valDatetime.canonical, "-9999-01-02T03:04:05");
    assert.equal(expanded.valDatetimeTz.canonical, "-0001-01-02T03:04:05Z");
    const expandedBefore = await fetchTemporal("expanded-native-years");
    assertIidsEqual(iids(await db.read(Person.where(Person.valDate.eq("+10000-01-02")))), [expanded.iid]);
    await db.write(Person.put(expanded));
    await db.write(Person.get("expanded-native-years").set({ score: 3n }));
    assert.deepEqual(await fetchTemporal("expanded-native-years"), expandedBefore);

    // A stored or computed Double stays a number, an Integer a bigint.
    for (const storedDouble of [5.0, -0.0, 1e21]) {
      const stored = Person.get(`double-${storedDouble}`);
      await db.write(Person.insert(person(`double-${storedDouble}`, { score: 5n, valDouble: storedDouble })));
      const [[score, double, computedDouble, computedInteger]] = await db.read(
        select(stored.score, stored.valDouble, stored.valDouble.add(0), stored.score.add(1n)));
      assert.deepEqual([score, computedInteger], [5n, 6n]);
      assert.ok(double === storedDouble && computedDouble === storedDouble, `double token lost for ${storedDouble}`);
    }
    const literals: any = await database.executeQuery('match $p isa person; limit 1; fetch {"integer": 5, "float": 5.0, "unsafe": 9007199254740995};', "read");
    assert.equal(typeof literals.answers[0].integer, "number");
    assert.equal(typeof literals.answers[0].float, "number");
    assert.equal(literals.answers[0].unsafe, 9007199254740995n);
  } finally {
    try { database?.deleteDatabase(); } finally { database?.close(); }
    if (suppliedStage === undefined) await rm(stage, { recursive: true, force: true });
  }
});
