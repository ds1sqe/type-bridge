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

import type { Iid as IidValue, TypeBridgeError } from "../../typescript/index.js";

import {
  connectIntegration,
  defineSchema,
  eagerTransaction,
  stagedTransaction,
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
// new workspaces and the default TypeDB image use TypeDB 3.16.0-rc0.
const DEFAULT_ACCEPTANCE_PROFILE = "typedb-3.13.6/v1";
const TYPEDB_VERSION = process.env.TYPEDB_VERSION ?? "3.16.0-rc0";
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
  journey: any,
  observed: ReadonlyMap<string, Record<string, unknown>>,
  semanticProfile?: string,
): Record<string, unknown>[] {
  // Explanations are pinned per semantic profile.
  const pinned = semanticProfile === undefined
    ? {}
    : journey.profile_observations[semanticProfile];
  assert.notEqual(pinned, undefined, `journey pins no explanations for ${semanticProfile}`);
  const expected = { ...journey.expected_observations, ...pinned };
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

function sdkModelsSupplementObservations(): ReadonlyMap<string, Record<string, unknown>> {
  const duplicateTarget = {
    category: "invalid_input",
    code: "duplicate_batch_target",
    path: [
      { kind: "argument", value: "rows" },
      { kind: "index", value: 1 },
      { kind: "argument", value: "iid" },
    ],
    details: { first_conflicting_index: { kind: "count", value: "0" } },
    rejected_before_provider_io: true,
  };
  return new Map([
    [observationKey("entity_batch_insert_put", "direct_runtime"), {
      empty: { result_count: 0, transaction_opened: false, provider_calls: 0 },
      insert: { input_order: ["data-ada", "data-dana"], result_order: ["data-ada", "data-dana"], persisted_keys: ["data-ada", "data-dana"] },
      duplicate_key: { key: "data-ada", category: "invalid_input", code: "duplicate_batch_key", path: [{ kind: "argument", value: "rows" }, { kind: "index", value: 1 }, { kind: "field", value: "person:identifier" }], details: { first_conflicting_index: { kind: "count", value: "0" } }, rejected_before_provider_io: true },
      put: { input_order: ["data-ada", "data-dana"], result_order: ["data-ada", "data-dana"], replaced_keys: ["data-ada"], inserted_keys: ["data-dana"] },
      late_failure: { rollback_completed: true, committed_prefix: false, persisted_keys: [], published_results: 0 },
    }],
    [observationKey("entity_batch_update_delete_atomic", "direct_runtime"), {
      update: { identity_kind: "iid", input_order: ["counter-left", "counter-right"], result_order: ["counter-left", "counter-right"], identity_preserved: [true, true], replacement_complete: true },
      duplicate_target: duplicateTarget,
      delete_failure: { requested: ["counter-left", "counter-right"], outcome_published: false, all_targets_remain: true, rollback_completed: true, committed_prefix: false },
      delete_success: { requested: ["counter-left", "counter-right"], outcome: "unit", affected_count_exposed: false, all_targets_absent: true, missing_identity_noop: true },
    }],
    [observationKey("relation_batch_insert_put", "direct_runtime"), {
      empty: { result_count: 0, transaction_opened: false, provider_calls: 0 },
      insert: { input_order: ["link-forward", "link-return"], result_order: ["link-forward", "link-return"], persisted_keys: ["data-link-forward", "data-link-return"] },
      duplicate_key: { key: "data-link-forward", category: "invalid_input", code: "duplicate_batch_key", path: [{ kind: "argument", value: "rows" }, { kind: "index", value: 1 }, { kind: "field", value: "network-link:identifier" }], details: { first_conflicting_index: { kind: "count", value: "0" } }, rejected_before_provider_io: true },
      put: { input_order: ["link-forward", "link-return"], result_order: ["link-forward", "link-return"], replaced_keys: ["data-link-forward"], inserted_keys: ["data-link-return"], roles_preserved: true },
      late_failure: { rollback_completed: true, committed_prefix: false, persisted_keys: [], published_results: 0 },
    }],
    [observationKey("relation_batch_update_delete_atomic", "direct_runtime"), {
      update: { identity_kind: "iid", input_order: ["membership-ada", "membership-robot"], result_order: ["membership-ada", "membership-robot"], identity_preserved: [true, true], roles_preserved: true, replacement_complete: true },
      duplicate_target: duplicateTarget,
      delete_failure: { requested: ["membership-ada", "membership-robot"], outcome_published: false, all_targets_remain: true, rollback_completed: true, committed_prefix: false },
      delete_success: { requested: ["membership-ada", "membership-robot"], outcome: "unit", affected_count_exposed: false, all_targets_absent: true, missing_identity_noop: true },
    }],
    [observationKey("unkeyed_entity_iid_lifecycle", "direct_runtime"), {
      model: "counter", identity_kind: "iid", surface: { key_present: false, put_present: false },
      insert: { refs: ["counter-left", "counter-right"], count_after: 2, canonical_identity_retained: true },
      get_by_identity: { ref: "counter-left", found: true, value: "1" },
      update_by_identity: { ref: "counter-left", value_before: "1", value_after: "11", identity_preserved: true, count_after: 2 },
      delete_by_identity: { ref: "counter-left", deleted: true, read_after_delete: false, count_after: 1, missing_identity_noop: true },
      count_after_cleanup: 0,
    }],
    [observationKey("unkeyed_relation_iid_lifecycle", "direct_runtime"), {
      model: "membership", identity_kind: "iid", surface: { key_present: false, put_present: false },
      insert: { refs: ["membership-ada", "membership-robot"], count_after: 2, canonical_identity_retained: true },
      get_by_identity: { ref: "membership-ada", found: true, roles: { member: ["data-ada"] } },
      update_by_identity: { ref: "membership-ada", roles_before: { member: ["data-ada"] }, roles_after: { member: ["data-dana"] }, identity_preserved: true, count_after: 2 },
      delete_by_identity: { ref: "membership-ada", deleted: true, read_after_delete: false, count_after: 1, missing_identity_noop: true },
      count_after_cleanup: 0,
    }],
    [observationKey("data_resource_lifecycle", "lifecycle"), {
      resources: ["database", "read_transaction", "write_transaction", "cancellation", "batch_builder", "batch_input", "filter", "result", "projected_value", "projected_thing", "diagnostic"],
      close_contract: { idempotent: true, post_close_rejected: true, post_close_provider_calls: 0 },
      parent_child: { runtime_close_with_database: "in_use", database_close_with_transaction: "in_use", parent_handle_retained_on_rejection: true, child_remains_usable: true, parent_closes_after_children: true },
      session_rules: { borrowed_read_not_consumed: true, sibling_filter_usable: true, write_recovery_after_cancellation: true },
      result_survival: { result_survives_filter_close: true, result_survives_transaction_close: true, owned_thing_survives_result_close: true },
      cancellation_close_idempotent: true, projected_value_close_idempotent: true, projected_thing_close_idempotent: true,
    }],
    [observationKey("borrowed_transaction_lifecycle", "lifecycle"), {
      read: { reusable_after_success: true, sibling_filter_usable: true, terminal_sequence: ["all", "count", "exists", "first"], state_after_terminals: "active", close_idempotent: true },
      commit_visibility: { before_commit: { same_transaction_visible: true, outside_transaction_visible: false }, after_commit: { outside_transaction_visible: true, state: "committed" } },
      rollback_visibility: { before_rollback: { same_transaction_visible: true, outside_transaction_visible: false }, after_rollback: { outside_transaction_visible: false, state: "rolled_back" } },
      poison: { state: "rollback_only", first_cause: { category: "provider", code: "provider_operation_failed" }, later_cause: { category: "resource_limit", code: "batch_item_limit" }, retained_cause: { category: "provider", code: "provider_operation_failed" }, commit_rejection: { category: "transaction", code: "transaction_rollback_only", provider_commit_calls: 0 } },
      post_rollback: { state: "rolled_back", rollback_idempotent: true, commit_rejected: false, mutation_rejected: false, close_state: "committed", close_idempotent: true },
    }],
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

function sdkQueriesModel(generated: any, value: any): string {
  for (const [model, name] of [
    [generated.Person, "person"],
    [generated.Employee, "employee"],
    [generated.Manager, "manager"],
    [generated.Membership, "membership"],
    [generated.NetworkLink, "network-link"],
  ] as const) {
    if (value.__typebridgeModel === model.typeKey) return name;
  }
  throw new TypeError(`unexpected queries projected model ${value.__typebridgeModel}`);
}

function sdkQueriesModelKey(
  generated: any,
  value: any,
): Record<string, string> {
  return { model: sdkQueriesModel(generated, value), key: sdkQueriesKey(value) };
}

function sdkQueriesKeys(values: readonly any[]): string[] {
  return values.map(sdkQueriesKey);
}

function sdkQueriesPersonValues(
  generated: any,
  person: any,
  membership: any,
): Record<string, unknown> {
  const scalarFields: readonly [string, any][] = [
    ["boolean", person.valBool],
    ["date", person.valDate],
    ["datetime", person.valDatetime],
    ["datetime_tz", person.valDatetimeTz],
    ["decimal", person.valDecimal],
    ["double", person.valDouble],
    ["duration", person.valDuration],
    ["long", person.score],
    ["string", person.identifier],
  ];
  assert.ok(scalarFields.every(([, field]) => field.value !== undefined));
  return {
    aliases: person.aliases.map((alias: any) => alias.value),
    key: sdkQueriesKey(person),
    model: sdkQueriesModel(generated, person),
    nickname: person.nickname.value,
    reference: sdkQueriesModelKey(generated, membership.member),
    scalar_domains: scalarFields.map(([domain]) => domain),
  };
}

function sdkQueriesRoleObservation(
  generated: any,
  membership: any,
  network: any,
): Record<string, unknown> {
  return {
    membership: {
      relation: sdkQueriesModel(generated, membership),
      role: "member",
      players: [sdkQueriesModelKey(generated, membership.member)],
    },
    network_link: {
      relation: sdkQueriesModel(generated, network),
      origin: sdkQueriesKey(network.origin),
      destination: sdkQueriesKey(network.destination),
      participants: sdkQueriesKeys(network.participant).sort(compareText),
    },
  };
}

function sdkQueriesHydratedResult(
  generated: any,
  membership: any,
): Record<string, unknown> {
  return {
    rows: [{
      model: sdkQueriesModel(generated, membership),
      roles: { member: [sdkQueriesModelKey(generated, membership.member)] },
    }],
  };
}

/** The core's one enum parser refuses `operation` with `unknown_enum_value`. */
function assertUnknownEnumValue(operation: () => unknown, kind: string): void {
  assert.throws(operation, (error: unknown) => {
    assert.ok(error instanceof Error);
    assert.equal(error.name, "TypeBridgeError");
    const diagnostic = error as TypeBridgeError;
    assert.equal(diagnostic.category, "invalid_input");
    assert.equal(diagnostic.code, "unknown_enum_value");
    assert.deepEqual(diagnostic.details.kind, { kind: "query_identity", value: kind });
    return true;
  });
}

function sdkQueriesCardinalityDiagnostic(error: any): Record<string, unknown> {
  assert.ok(error instanceof Error);
  assert.equal(error.name, "TypeBridgeError");
  const diagnostic = error as TypeBridgeError;
  assert.ok(Array.isArray(diagnostic.path));
  assert.equal(typeof diagnostic.details, "object");
  assert.equal(diagnostic.details.actual.kind, "count");
  assert.match(diagnostic.details.actual.value as string, /^(?:0|[1-9][0-9]*)$/);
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
    details: { actual: diagnostic.details.actual },
    redacted: ["query-ada", "query-dana", "localhost", "password"].every(
      (secret) => !serialized.includes(secret),
    ),
  };
}

// Historical-policy replay: 07.0 changed the default timeout from 30 s to 60 s.
function historicalQueryResources(generated: any, overrides: Record<string, bigint> = {}): any {
  return new generated.QueryExecutionResourceLimits({
    timeoutMilliseconds: 30_000n, items: 65_536n, bytes: 33_554_432n,
    graphNodes: 65_536n, attributeValues: 65_536n, collectionMembers: 65_536n,
    // Omitted statement ceilings admit the complete static typed-read stack.
    rolePlayers: 65_536n, ...overrides,
  });
}

async function sdkQueriesResourceLimits(
  generated: any,
  database: any,
  advertisement: Uint8Array,
  exchange: (request: Uint8Array, signal?: AbortSignal) => Promise<Uint8Array>,
  membershipIid: IidValue,
): Promise<Record<string, unknown>> {
  assert.equal(new generated.QueryExecutionResourceLimits().timeoutMilliseconds, 60_000n);
  const historical = historicalQueryResources(generated, { statements: 3n });
  const defaults = {
    timeout_milliseconds: Number(historical.timeoutMilliseconds),
    items: Number(historical.items),
    bytes: Number(historical.bytes),
    graph_nodes: Number(historical.graphNodes),
    attribute_values: Number(historical.attributeValues),
    collection_members: Number(historical.collectionMembers),
    role_players: Number(historical.rolePlayers),
    statements: Number(historical.statements),
  };
  // Every dimension but the statement count may be raised past its default
  // and is kept as given.
  const raised = (offset: number): Record<string, bigint> => ({
    timeoutMilliseconds: BigInt(defaults.timeout_milliseconds + offset),
    items: BigInt(defaults.items + offset),
    bytes: BigInt(defaults.bytes + offset),
    graphNodes: BigInt(defaults.graph_nodes + offset),
    attributeValues: BigInt(defaults.attribute_values + offset),
    collectionMembers: BigInt(defaults.collection_members + offset),
    rolePlayers: BigInt(defaults.role_players + offset),
    statements: BigInt(defaults.statements),
  });
  const plus = new generated.QueryExecutionResourceLimits(raised(1));
  const aboveDay = new generated.QueryExecutionResourceLimits({ timeoutMilliseconds: 86_400_001n });
  assert.equal(aboveDay.timeoutMilliseconds, 86_400_001n);
  // Past a supported maximum a value is refused by name, never clamped.
  const refusedByName = (options: Record<string, bigint>, name: string): boolean => {
    try {
      new generated.QueryExecutionResourceLimits(options);
      return false;
    } catch (error) {
      return String((error as Error).message).includes(name);
    }
  };
  const pastMaximumRefused = refusedByName({ statements: 4097n }, "statements");
  const zero = new generated.QueryExecutionResourceLimits({
    timeoutMilliseconds: 0n,
    items: 0n,
    bytes: 0n,
    graphNodes: 0n,
    attributeValues: 0n,
    collectionMembers: 0n,
    rolePlayers: 0n,
    statements: 0n,
  });
  const values = (limits: any): number[] => [
    Number(limits.timeoutMilliseconds),
    Number(limits.items),
    Number(limits.bytes),
    Number(limits.graphNodes),
    Number(limits.attributeValues),
    Number(limits.collectionMembers),
    Number(limits.rolePlayers),
    Number(limits.statements),
  ];
  const expectedPlus = Object.values(defaults).map((value, index) => (index === 7 ? value : value + 1));
  const plusOneKeptAll = values(plus).every((value, index) => value === expectedPlus[index]);
  const zeroTighteningAll = values(zero).every((value) => value === 0);
  const errors: readonly [string, string][] = await Promise.all(
    [false, true].map(async (remote) => {
      const limits = historicalQueryResources(generated, { rolePlayers: 0n });
      const connection = remote
        ? new generated.ExchangeConnection(advertisement, exchange)
        : database;
      const session = new generated.QuerySession(connection, { resources: limits });
      const relation = session.exact(generated.Membership);
      const query = session.select(relation).where(relation.iid(membershipIid));
      try {
        await query.one();
      } catch (error) {
        const diagnostic = error as any;
        return [diagnostic.category, diagnostic.code] as const;
      } finally {
        session.close();
      }
      throw new Error("zero role-player budget accepted a hydrated relation");
    }),
  );
  assert.deepEqual(errors[1], errors[0]);
  // A session asking for more than its connection's answer ceiling runs
  // under the ceiling: the same zero role-player budget, set only on the
  // connection, refuses the hydrated relation the same way.
  const ceilinged = generated.connect(
    new generated.DirectConnectionPolicy(TYPEDB_ADDRESS, INTG_DATABASE, {
      username: TYPEDB_USERNAME,
      password: TYPEDB_PASSWORD,
      httpPort: TYPEDB_HTTP_PORT,
      ...(process.env.TYPEDB_TLS_ROOT_CA === undefined
        ? {}
        : { tls: "custom_root", tlsRootCa: process.env.TYPEDB_TLS_ROOT_CA }),
      answerLimits: new generated.QueryExecutionResourceLimits({ rolePlayers: 0n }),
    }),
  );
  try {
    const ceilingedExchange = new generated.ExchangeConnection(advertisement, exchange, {
      answerLimits: new generated.QueryExecutionResourceLimits({ rolePlayers: 0n }),
    });
    for (const connection of [ceilinged, ceilingedExchange]) {
      const session = new generated.QuerySession(connection, { resources: plus });
      const relation = session.exact(generated.Membership);
      await assert.rejects(
        session.select(relation).where(relation.iid(membershipIid)).one(),
        (error: any) => error.category === errors[0][0] && error.code === errors[0][1],
        "a session must not exceed its connection's answer ceiling",
      );
      session.close();
    }
  } finally {
    ceilinged.close();
  }
  return {
    defaults,
    plus_one_kept_all: plusOneKeptAll,
    past_maximum_refused: pastMaximumRefused,
    zero_tightening_all: zeroTighteningAll,
    enforced: {
      dimension: "role_players",
      category: errors[0][0],
      code: errors[0][1],
      no_partial_result: true,
    },
  };
}

async function sdkQueriesLifecycle(
  generated: any,
  database: any,
  advertisement: Uint8Array,
  exchange: (request: Uint8Array, signal?: AbortSignal) => Promise<Uint8Array>,
  requests: readonly Uint8Array[],
): Promise<Record<string, unknown>> {
  // One lifecycle program, run on a direct and an exchange connection.
  const lane = async (session: any): Promise<[Record<string, unknown>, any]> => {
    const person = session.exact(generated.Person);
    const identifier = person.field(generated.Person.identifier);
    const scope = identifier.eq(generated.Identifier.create("query-ada"));
    const ancestor = session.select(person).where(scope);
    const sibling = ancestor.clone();
    const closedDescendant = ancestor.where(
      person.field(generated.Person.score).ge(generated.Score.create(1n)),
    );
    closedDescendant.close();
    closedDescendant.close();
    const ancestorUsable = sdkQueriesKey(await ancestor.one()) === "query-ada";
    const descendant = ancestor.where(
      person.field(generated.Person.score).ge(generated.Score.create(1n)),
    );
    const result = await descendant.one();
    ancestor.close();
    ancestor.close();
    const requestsBeforeRejection = requests.length;
    let rejected = false;
    try {
      await ancestor.one();
    } catch (error) {
      rejected = (error as any).code === "query_resource_closed";
    }
    const postCloseIoCount = requests.length - requestsBeforeRejection;
    const observation = {
      ancestor_usable_after_descendant_close: ancestorUsable,
      close_idempotent: ancestor.isClosed && closedDescendant.isClosed,
      descendant_usable_after_ancestor_close:
        sdkQueriesKey(await descendant.one()) === "query-ada",
      handle_invalidated: ancestor.isClosed,
      post_close_io_count: postCloseIoCount,
      post_close_rejected: rejected,
      session_usable_after_query_close:
        sdkQueriesKey(await session.select(person).where(scope).one()) === "query-ada",
      sibling_usable: sdkQueriesKey(await sibling.one()) === "query-ada",
    };
    descendant.close();
    sibling.close();
    session.close();
    return [observation, result];
  };
  const [direct, directResult] = await lane(new generated.QuerySession(database, {
    resources: historicalQueryResources(generated),
  }));
  const [remote, remoteResult] = await lane(
    new generated.QuerySession(new generated.ExchangeConnection(advertisement, exchange), {
      resources: historicalQueryResources(generated),
    }),
  );
  assert.deepEqual(remote, direct);
  return {
    lanes: ["direct", "remote"],
    query: direct,
    result_usable_after_query_close:
      sdkQueriesKey(directResult) === "query-ada"
      && sdkQueriesKey(remoteResult) === "query-ada",
  };
}

function sdkQueriesReducers(
    values: readonly unknown[],
    binding: readonly any[],
    field: readonly any[],
    tuple: readonly any[],
  ): Record<string, unknown> {
    const bits = (value: unknown): string => {
      assert.equal(typeof value, "number");
      const bytes = Buffer.alloc(8);
      bytes.writeDoubleBE(value as number);
      return bytes.toString("hex");
    };
    return {
      reducers: {
        count: Number(values[0]),
        sum: Number(values[1]),
        min: Number(values[2]),
        max: Number(values[3]),
        mean_bits: bits(values[4]),
        median_bits: bits(values[5]),
        std_bits: bits(values[6]),
      },
      groups: {
        binding: binding.map(([group, result]) => ({
          model: "person",
          key: group.identifier.value,
          count: Number(result[0]),
        })),
        field: field.map(([group, result]) => ({
          key: Number(group.value),
          count: Number(result[0]),
        })),
        field_tuple: tuple.map(([[score, scoreGte], result]) => ({
          key: [Number(score.value), Number(scoreGte.value)],
          count: Number(result[0]),
        })),
      },
    };
}

/**
 * The queries query program, run once per connection. Every lane observation
 * comes from this one program, so the direct and remote lanes differ only in
 * the connection the session was opened on.
 */
function modelPlanMark(name = ""): void {
  const path = process.env.TYPE_BRIDGE_TEST_PLAN_CAPTURE_LABEL;
  if (path !== undefined) writeFileSync(path, name.includes(".") ? name : name ? `unkeyed_entity_iid_lifecycle.${name}` : "");
}

function modelPlanIdentity(name: string, iid: IidValue): void {
  const path = process.env.TYPE_BRIDGE_TEST_PLAN_CAPTURE_RECORDS;
  if (path !== undefined) appendFileSync(path, `${JSON.stringify([name, iid])}\n`);
}

async function sdkModelsCounterPlanLifecycle(generated: any, database: any): Promise<void> {
  const manager = generated.Counter.manager(database);
  const before = manager.count();
  modelPlanMark("insert");
  const values = manager.insertMany([1n, 2n].map((value) => generated.Counter.create({
    counterValue: generated.CounterValue.create(value),
  }))).items;
  modelPlanMark();
  assert.equal(values.length, 2);
  values.forEach((value: any, index: number) => {
    assertIid(value.iid);
    modelPlanIdentity(index === 0 ? "counter-left" : "counter-right", value.iid);
  });
  modelPlanMark("unkeyed_entity_iid_lifecycle.count");
  assert.equal(manager.count(), before + 2n);
  modelPlanMark();
  const transaction = stagedTransaction(database, "read");
  const session = new generated.QuerySession(transaction);
  const root = session.exact(generated.Counter);
  const pending = await session.select(root).countBy(root);
  assert.throws(() => pending.result(), { name: "TypeBridgeError", code: "transaction_not_committed" });
  session.close();
  modelPlanMark("borrowed_transaction_lifecycle.staged_count");
  await transaction.commit();
  modelPlanMark();
  assert.equal(pending.result(), before + 2n);
  transaction.close();
  modelPlanMark("update");
  const updated = oneWritten(manager.update(values[0].iid, generated.Counter.create({
    counterValue: generated.CounterValue.create(11n),
  })));
  modelPlanMark();
  assertIidsEqual(updated.iid, values[0].iid);
  assert.equal(updated.counterValue.value, 11n);
  modelPlanMark("unkeyed_entity_iid_lifecycle.get_by_iid");
  assertIidsEqual(manager.getByIid(values[0].iid)?.counterValue.value, 11n);
  modelPlanMark();
  modelPlanMark("entity_batch_update_delete_atomic.update");
  const updatedMany = manager.updateMany(values.map((value: any, index: number) => [value.iid, generated.Counter.create({ counterValue: generated.CounterValue.create(index === 0 ? 11n : 2n) })])).items;
  modelPlanMark();
  assertIidsEqual(updatedMany.map((value: any) => value.iid), values.map((value: any) => value.iid));
  modelPlanMark("delete");
  manager.deleteMany(values.map((value: any) => value.iid));
  modelPlanMark();
  assert.equal(manager.count(), before);
  const returnedInputs = manager.insertMany([1n,2n].map((value) => generated.Counter.create({ counterValue: generated.CounterValue.create(value) }))).items;
  returnedInputs.forEach((value: any,index: number) => modelPlanIdentity(index === 0 ? "counter-left" : "counter-right",value.iid));
  modelPlanMark("manager_returning_delete.entity");
  const snapshot = oneWritten(manager.deleteReturning(returnedInputs[0].iid));
  modelPlanMark();
  assert.equal(snapshot.counterValue.value,1n);
  modelPlanMark("manager_returning_delete.entity_many");
  const snapshots = manager.deleteManyReturning(returnedInputs.map((value: any) => value.iid)).items;
  modelPlanMark();
  assert.deepEqual(snapshots.map((value: any) => value.counterValue.value),[2n]);
  assert.equal(manager.count(),before);

}

function sdkModelsEmptyOrderedLifecycle(g: any, database: any): void {
  const person = (nonempty = false, identifier = "data-ada") => g.Person.create({
    identifier: g.Identifier.create(identifier),
    aliases: nonempty ? [g.Aliases.create("unsupported")] : [],
    score: g.Score.create(30n), valBool: g.ValBool.create(true),
    valConstrained: g.ValConstrained.create(30n),
    valDate: g.ValDate.create(new Date("2026-08-14T00:00:00Z")),
    valDatetime: g.ValDatetime.create(new Date("2026-08-14T09:30:00Z")),
    valDatetimeTz: g.ValDatetimeTz.create(new Date("2026-08-14T09:30:00Z")),
    valDecimal: g.ValDecimal.create("30.5"), valDouble: g.ValDouble.create(30.5),
    valDuration: g.ValDuration.create("PT30S"),
  });
  const people = g.Person.manager(database);
  modelPlanMark("ordered_distinct_collections.entity_insert");
  const ada = oneWritten(people.insert(person()));
  modelPlanMark();
  modelPlanIdentity("data-ada", ada.iid);
  assert.deepEqual(ada.aliases, []);
  modelPlanMark("ordered_distinct_collections.entity_put");
  assertIidsEqual(oneWritten(people.put(person())).iid, ada.iid);
  modelPlanMark();
  modelPlanMark("ordered_distinct_collections.entity_count");
  assert.equal(people.count(), 1n);
  modelPlanMark();
  modelPlanMark("ordered_distinct_collections.entity_update");
  oneWritten(people.update(ada.iid, person()));
  modelPlanMark();
  modelPlanMark("ordered_distinct_collections.entity_read");
  assertIidsEqual(people.getByIid(ada.iid).aliases, []);
  modelPlanMark();
  const links = g.NetworkLink.manager(database);
  const linkInput = (nonempty = false) => g.NetworkLink.create({
    identifier: g.Identifier.create("data-link-forward"), origin: ada, destination: ada,
    participant: nonempty ? [ada] : [],
  });
  modelPlanMark("ordered_distinct_collections.role_insert");
  const link = oneWritten(links.insert(linkInput()));
  modelPlanMark();
  modelPlanIdentity("link-forward", link.iid);
  assert.deepEqual(link.participant, []);
  modelPlanMark("ordered_distinct_collections.role_put");
  assertIidsEqual(oneWritten(links.put(linkInput())).iid, link.iid);
  modelPlanMark();
  modelPlanMark("ordered_distinct_collections.role_count");
  assert.equal(links.count(), 1n);
  modelPlanMark();
  modelPlanMark("ordered_distinct_collections.role_update");
  oneWritten(links.update(link.iid, linkInput()));
  modelPlanMark();
  modelPlanMark("ordered_distinct_collections.role_read");
  assertIidsEqual(links.getByIid(link.iid).participant, []);
  modelPlanMark();
  for (const [manager, value] of [[people, person(true)], [links, linkInput(true)]]) {
    modelPlanMark("ordered_distinct_collections.refused_nonempty");
    assert.throws(() => oneWritten(manager.insert(value)), (error: unknown) => {
      assert.ok(error instanceof Error);
      assert.equal(error.name, "TypeBridgeError");
      const diagnostic = error as TypeBridgeError;
      assert.equal(diagnostic.code, "query_plan_ordered_collection_unsupported");
      assert.equal(diagnostic.category, "unsupported_capability");
      return true;
    });
    modelPlanMark();
  }
  modelPlanMark("ordered_distinct_collections.role_delete");
  links.delete(link.iid);
  modelPlanMark();
  assert.equal(links.count(), 0n);
  modelPlanMark("entity_batch_insert_put.put");
  const putPeople = people.putMany([person(), person(false, "data-dana")]).items;
  modelPlanMark();
  assertIidsEqual(putPeople[0].iid, ada.iid);
  modelPlanIdentity("data-dana", putPeople[1].iid);
  people.delete(putPeople[1].iid);
  const inputs = ["data-link-forward", "data-link-return"].map((identifier) => g.NetworkLink.create({ identifier: g.Identifier.create(identifier), origin: ada, destination: ada }));
  modelPlanMark("relation_batch_insert_put.put");
  const putLinks = links.putMany(inputs).items;
  modelPlanMark();
  putLinks.forEach((value: any,index: number) => modelPlanIdentity(index === 0 ? "link-forward" : "link-return", value.iid));
  links.deleteMany(putLinks.map((value: any) => value.iid));
  modelPlanMark("relation_batch_insert_put.insert");
  const batchLinks = links.insertMany(inputs).items;
  modelPlanMark();
  batchLinks.forEach((value: any,index: number) => modelPlanIdentity(index === 0 ? "link-forward" : "link-return", value.iid));
  modelPlanMark("relation_batch_update_delete_atomic.update");
  const updatedLinks = links.updateMany(batchLinks.map((value: any,index: number) => [value.iid,inputs[index]])).items;
  modelPlanMark();
  assertIidsEqual(updatedLinks.map((value: any) => value.iid), batchLinks.map((value: any) => value.iid));
  modelPlanMark("relation_batch_update_delete_atomic.delete");
  links.deleteMany(batchLinks.map((value: any) => value.iid));
  modelPlanMark();
  const returnedInputs = links.insertMany(inputs).items;
  returnedInputs.forEach((value: any,index: number) => modelPlanIdentity(index === 0 ? "link-forward" : "link-return",value.iid));
  modelPlanMark("manager_returning_delete.relation");
  const snapshot = oneWritten(links.deleteReturning(returnedInputs[0].iid));
  modelPlanMark();
  assert.equal(snapshot.identifier.value,"data-link-forward");
  assertIidsEqual(snapshot.origin.iid,ada.iid);
  modelPlanMark("manager_returning_delete.relation_many");
  const snapshots = links.deleteManyReturning(returnedInputs.map((value: any) => value.iid)).items;
  modelPlanMark();
  assert.equal(snapshots.length,1);
  assert.equal(snapshots[0].identifier.value,"data-link-return");
  assertIidsEqual(snapshots[0].origin.iid,ada.iid);
  modelPlanMark("ordered_distinct_collections.entity_delete");
  people.delete(ada.iid);
  modelPlanMark();
  assert.equal(people.count(), 0n);
}

class FixturePlanWitness {
  readonly value: any;
  active: string | undefined;
  constructor(readonly advertisement: Uint8Array, readonly caller: any, readonly defaults: any) {
    this.value = {
      format: "typebridge.sdk-plan-witness/v1", suite: "queries", binding: "node",
      semantic_profile: REMOTE_PROFILE, records: {}, calls: {},
    };
  }
  record(name: string, iid: IidValue): void {
    assertIid(iid);
    this.value.records[name] ??= [];
    if (!this.value.records[name].includes(iid.toString())) this.value.records[name].push(iid.toString());
  }
  mark(name: string): void {
    assert.equal(this.value.calls[name], undefined);
    this.active = name;
    this.value.calls[name] = { source: "exchange", requests: [] };
  }
  exchange(request: Uint8Array): void {
    if (this.active === undefined) return;
    const requests = this.value.calls[this.active].requests;
    assert.equal(requests.length, 0, "a selected typed terminal sent an extra exchange");
    requests.push({
      request_hex: Buffer.from(request).toString("hex"),
      advertisement_hex: Buffer.from(this.advertisement).toString("hex"),
      caller: this.caller, session: this.defaults, proxy_defaults: this.defaults,
      caller_deadline_ms: Math.min(this.caller.timeout_milliseconds, this.defaults.timeout_milliseconds),
    });
  }
  stop(): void { this.active = undefined; }
  finish(): void {
    this.stop();
    writeFileSync(process.env.TYPE_BRIDGE_SDK_PLAN_WITNESS as string, JSON.stringify(this.value), { flag: "wx" });
  }
}

function witnessResourcePolicy(resources: any): Record<string, number | null> {
  const dimensions = {
    timeout_milliseconds: "timeoutMilliseconds", items: "items", bytes: "bytes",
    graph_nodes: "graphNodes", attribute_values: "attributeValues",
    collection_members: "collectionMembers", role_players: "rolePlayers", statements: "statements",
  };
  return Object.fromEntries(Object.entries(dimensions).map(([name, property]) =>
    [name, resources[property] === undefined ? null : Number(resources[property])]));
}

async function sdkQueriesQueryLane(
  generated: any,
  session: any,
  requests: readonly Uint8Array[],
  personIids: readonly IidValue[],
  membershipIid: IidValue,
  networkIid: IidValue,
  capture?: FixturePlanWitness,
): Promise<{
  observations: Record<string, Record<string, unknown>>;
  oneExchange: number;
  explanations: Record<string, Record<string, unknown>>;
}> {
  const {
    Employee,
    Identifier,
    Membership,
    NetworkLink,
    Person,
    Score,
    ValBool,
    count,
    integerInput,
    max,
    mean,
    median,
    min,
    qualifyingScore,
    std,
    sum,
  } = generated;
  const person = session.exact(Person);
  const identifier = person.field(Person.identifier);
  const scope = identifier.eq(Identifier.create("query-ada"))
    .or(identifier.eq(Identifier.create("query-dana")));
  const query = session.select(person).where(scope);
  assertUnknownEnumValue(() => session.var(Person, "subtype" as never), "match_mode");
  // The core checks a create member's count at construction, with its code.
  assert.throws(
    () => Person.create({ identifier: Identifier.create("query-cardinality") }),
    (error: unknown) => {
      assert.ok(error instanceof Error);
      assert.equal(error.name, "TypeBridgeError");
      const diagnostic = error as TypeBridgeError;
      assert.equal(diagnostic.category, "invalid_input");
      assert.equal(diagnostic.code, "missing_required_field");
      return true;
    },
  );
  capture?.mark("terminals.rows");
  const keys = (await query.sort(identifier.asc()).rows({
    limit: 2n,
  })).map((person: any) => person.identifier.value);
  capture?.mark("model_values_and_references.person");
  const ada = await session
    .select(person)
    .where(identifier.eq(Identifier.create("query-ada")))
    .one();
  const membershipVar = session.exact(Membership);
  const member = session.exact(Person);
  capture?.mark("roles.membership");
  const membership = await session
    .select(membershipVar)
    .match(member)
    .where(
      membershipVar.iid(membershipIid),
      membershipVar.role(Membership.member).links(member),
      member.field(Person.identifier).eq(Identifier.create("query-ada")),
    )
    .one();
  const networkVar = session.exact(NetworkLink);
  const origin = session.exact(Person);
  const destination = session.exact(Person);
  capture?.mark("roles.network");
  const network = await session
    .select(networkVar)
    .match(origin, destination)
    .where(
      networkVar.iid(networkIid),
      networkVar.role(NetworkLink.origin).links(origin),
      networkVar.role(NetworkLink.destination).links(destination),
      origin.field(Person.identifier).eq(Identifier.create("query-ada")),
      destination.field(Person.identifier).eq(Identifier.create("query-dana")),
    )
    .one();

  capture?.mark("owner_iid_set.owner_keys");
  const ownerKeys = sdkQueriesKeys(
    await session
      .select(person)
      .where(person.field(Person.score).isPresent(), scope)
      .sort(identifier.asc())
      .rows({ limit: 2n }),
  );
  capture?.mark("owner_iid_set.optional_present_keys");
  const optionalKeys = sdkQueriesKeys(
    await session
      .select(person)
      .where(person.field(Person.nickname).isPresent(), scope)
      .sort(identifier.asc())
      .rows({ limit: 2n }),
  );
  capture?.mark("owner_iid_set.iid_set_keys");
  const iidKeys = sdkQueriesKeys(
    await session
      .select(person)
      .where(person.iidIn(personIids))
      .sort(identifier.asc())
      .rows({ limit: 2n }),
  );

  const employeeExact = session.exact(Employee);
  const employeeExactId = employeeExact.field(Employee.identifier);
  capture?.mark("exact_subtypes.exact");
  const exactValues = await session
    .select(employeeExact)
    .where(
      employeeExactId.eq(Identifier.create("query-employee"))
        .or(employeeExactId.eq(Identifier.create("query-manager"))),
    )
    .sort(employeeExactId.asc())
    .rows({ limit: 2n });
  const employeeSubtypes = session.subtypes(Employee);
  const employeeSubtypesId = employeeSubtypes.field(Employee.identifier);
  capture?.mark("exact_subtypes.subtypes");
  const subtypeValues = await session
    .select(employeeSubtypes)
    .where(
      employeeSubtypesId.eq(Identifier.create("query-employee"))
        .or(employeeSubtypesId.eq(Identifier.create("query-manager"))),
    )
    .sort(employeeSubtypesId.asc())
    .rows({ limit: 2n });

  const score = person.field(Person.score);
  const scoreGte = person.field(Person.scoreGte);
  const boolean = person.field(Person.valBool);
  capture?.mark("scalar_boolean.and");
  const andKeys = sdkQueriesKeys(
    await session
      .select(person)
      .where(
        scope,
        score.ge(Score.create(40n)).and(boolean.eq(ValBool.create(true))),
      )
      .sort(identifier.asc())
      .rows({ limit: 2n }),
  );
  capture?.mark("scalar_boolean.or");
  const orKeys = sdkQueriesKeys(
    await session
      .select(person)
      .where(scope)
      .sort(identifier.asc())
      .rows({ limit: 2n }),
  );
  capture?.mark("scalar_boolean.not");
  const notKeys = sdkQueriesKeys(
    await session
      .select(person)
      .where(scope, boolean.eq(ValBool.create(true)).not())
      .sort(identifier.asc())
      .rows({ limit: 2n }),
  );
  capture?.mark("scalar_boolean.field_comparison");
  const fieldComparisonKeys = sdkQueriesKeys(
    await session
      .select(person)
      .where(scope, score.geField(scoreGte))
      .sort(identifier.asc())
      .rows({ limit: 2n }),
  );

  const source = session.exact(Person);
  const target = session.exact(Person);
  const reachable = session.reachable(
    source,
    target,
    NetworkLink,
    NetworkLink.origin,
    NetworkLink.destination,
    { minDepth: 1, maxDepth: 1 },
  );
  capture?.mark("topology.reachable");
  const reachablePair = await session
    .select(source, target)
    .where(
      reachable,
      source.field(Person.identifier).eq(Identifier.create("query-ada")),
      target.field(Person.identifier).eq(Identifier.create("query-dana")),
    )
    .one();
  const crossLeft = session.exact(Person);
  const crossRight = session.exact(Person);
  const crossLeftId = crossLeft.field(Person.identifier);
  const crossRightId = crossRight.field(Person.identifier);
  const crossScope = crossLeftId.eq(Identifier.create("query-ada"))
    .or(crossLeftId.eq(Identifier.create("query-dana")))
    .and(
      crossRightId.eq(Identifier.create("query-ada"))
        .or(crossRightId.eq(Identifier.create("query-dana"))),
    );
  capture?.mark("topology.cross_join");
  const crossPairs = (await session
    .select(crossLeft, crossRight)
    .allowCrossJoin(crossLeft, crossRight)
    .where(crossScope)
    .sort(crossLeftId.asc(), crossRightId.asc())
    .rows({
      limit: 4n,
    }))
    .map(([left, right]: readonly any[]) => [sdkQueriesKey(left), sdkQueriesKey(right)]);

  const selectionLink = session.exact(NetworkLink);
  const selectionOrigin = session.exact(Person);
  const selectionParticipant = session.exact(Person);
  const selectionPredicates = [
    selectionLink.iid(networkIid),
    selectionLink.role(NetworkLink.origin).links(selectionOrigin),
    selectionLink.role(NetworkLink.participant).links(selectionParticipant),
  ] as const;
  const selectionParticipants = selectionParticipant
    .collect()
    .distinct()
    .sort(selectionParticipant.field(Person.identifier).asc());
  capture?.mark("selection_shapes.positional");
  const positionalPage = await session
    .select(selectionOrigin, selectionParticipants)
    .match(selectionLink)
    .where(...selectionPredicates)
    .sort(selectionOrigin.field(Person.identifier).asc())
    .pageBy(selectionOrigin, {
      limit: 1n,
      includeTotal: true,
    });
  assert.equal(Number(positionalPage.total), 1);
  assert.equal(positionalPage.items.length, 1);
  const [positionalOrigin, positionalParticipants] =
    positionalPage.items[0];
  capture?.mark("selection_shapes.named");
  const namedPage = await session
    .queryNamed({ origin: selectionOrigin, participants: selectionParticipants })
    .match(selectionLink)
    .where(...selectionPredicates)
    .sort(selectionOrigin.field(Person.identifier).asc())
    .pageBy(selectionOrigin, {
      limit: 1n,
      includeTotal: true,
    });
  assert.equal(Number(namedPage.total), 1);
  assert.equal(namedPage.items.length, 1);
  const named = namedPage.items[0];
  const selection = {
    positional: [
      sdkQueriesKey(positionalOrigin),
      sdkQueriesKeys(positionalParticipants),
    ],
    named: {
      origin: sdkQueriesKey(named.origin),
      participants: sdkQueriesKeys(named.participants),
    },
    collected_distinct:
      new Set(positionalParticipants.map((value: any) => value.iid.toString())).size
      === positionalParticipants.length,
    collection_order: "identifier_asc",
  };

  const requestsBeforeOne = requests.length;
  capture?.mark("terminals.one");
  const dana = await session
    .select(person)
    .where(identifier.eq(Identifier.create("query-dana")))
    .one();
  const oneExchange = requests.length - requestsBeforeOne;
  capture?.mark("terminals.first");
  const first = await query.sort(identifier.asc()).first();
  capture?.mark("terminals.page");
  const page = await query.sort(identifier.asc()).pageBy(person, {
    limit: 1n,
    includeTotal: true,
  });
  capture?.mark("terminals.count");
  const counted = Number(await query.countBy(person));
  capture?.mark("terminals.exists");
  const exists = await query.existsBy(person);
  const terminals = {
    one: sdkQueriesKey(dana),
    first: sdkQueriesKey(first),
    rows: keys,
    page: {
      items: sdkQueriesKeys(page.items),
      offset: Number(page.offset),
      limit: Number(page.limit),
      total: Number(page.total),
    },
    count: counted,
    exists,
  };
  capture?.mark("scalar_domain.rows");
  const scalarDomainKeys = sdkQueriesKeys(
    await session
      .select(person)
      .where(scope, score.ge(Score.create(40n)))
      .sort(identifier.asc())
      .rows({ limit: 2n }),
  );
  capture?.mark("grouped_reducer.global");
  const values = await query.reduce(count(person), sum(score), min(score), max(score), mean(score), median(score), std(score));
  const groupPerson = session.exact(Person);
  const groupIdentifier = groupPerson.field(Person.identifier);
  const grouped = query
    .match(groupPerson)
    .where(identifier.eqField(groupIdentifier))
    .groupBy(groupPerson);
  capture?.mark("grouped_reducer.binding");
  const binding = await grouped.reduce(count(person));
  const sorted = query.sort(identifier.asc());
  const explanations = {
    terminal_explanations: {
      one: session.select(person).where(identifier.eq(Identifier.create("query-dana"))).explain.one(),
      first: sorted.explain.first(),
      rows: sorted.explain.rows({ limit: 2n }),
      page_by: sorted.explain.pageBy(person, { limit: 1n, includeTotal: true }),
      count_by: query.explain.countBy(person),
      exists_by: query.explain.existsBy(person),
      count: query.explain.count(),
      exists: query.explain.exists(),
    },
    reducer_explanations: {
      reduce: query.explain.reduce(count(person), sum(score), min(score), max(score), mean(score), median(score), std(score)),
      grouped_reduce: grouped.explain.reduce(count(person)),
    },
  };
  capture?.mark("grouped_reducer.field");
  const field = await query
    .groupBy(score)
    .reduce(count(person));
  capture?.mark("grouped_reducer.field_tuple");
  const tuple = await query
    .groupBy(score, person.field(Person.scoreGte))
    .reduce(count(person));
  const reducers = sdkQueriesReducers(
    values,
    binding,
    field,
    tuple,
  );

  const minimum = integerInput(session, Score.create(30n));
  const call = qualifyingScore(session, person, minimum);
  capture?.mark("schema_function.simple");
  const functionValues = (await query
    .where(call.geField(score))
    .sort(identifier.asc())
    .rows({ limit: 2n }))
    .map((person: any) => Number(person.score.value));
  const nested = qualifyingScore(session, person, call);
  capture?.mark("schema_function.nested");
  const nestedFunctionValues = (await query
    .where(nested.geField(score))
    .sort(identifier.asc())
    .rows({ limit: 2n }))
    .map((person: any) => Number(person.score.value));
  capture?.mark("structured_query_diagnostic.one");
  let diagnostic: Record<string, unknown> | undefined;
  try {
    await query.one();
  } catch (error) {
    diagnostic = sdkQueriesCardinalityDiagnostic(error);
  }
  assert.notEqual(diagnostic, undefined, "one() over two rows must fail");
  capture?.stop();
  return {
    oneExchange,
    explanations,
    observations: {
      model_values_and_references: sdkQueriesPersonValues(generated, ada, membership),
      owner_iid_set: {
        owner_field: "score",
        owner_keys: ownerKeys,
        optional_field: "nickname",
        optional_present_keys: optionalKeys,
        iid_set_keys: iidKeys,
      },
      exact_subtypes: {
        declared_model: "employee",
        exact: exactValues.map((value: any) => sdkQueriesModelKey(generated, value)),
        subtypes: subtypeValues.map((value: any) => sdkQueriesModelKey(generated, value)),
      },
      scalar_boolean: {
        and_keys: andKeys,
        or_keys: orKeys,
        not_keys: notKeys,
        field_comparison_keys: fieldComparisonKeys,
      },
      roles: sdkQueriesRoleObservation(generated, membership, network),
      topology: {
        reachable: [{
          from: sdkQueriesKey(reachablePair[0]),
          to: sdkQueriesKey(reachablePair[1]),
          max_hops: 1,
        }],
        cross_join_pairs: crossPairs,
      },
      selection_shapes: selection,
      terminals,
      grouped_reducer: reducers,
      hydrated_result: sdkQueriesHydratedResult(generated, membership),
      scalar_domain: {
        domain: "long",
        operator: "gte",
        operand: 40,
        keys: scalarDomainKeys,
      },
      schema_function: {
        minimum: 30,
        values: functionValues,
        nested_values: nestedFunctionValues,
      },
      structured_query_diagnostic: diagnostic as Record<string, unknown>,
    },
  };
}


async function runSdkQueriesJourney(
  generated: any,
  database: any,
  remoteSession: any,
  requests: Buffer[],
  advertisement: Uint8Array,
  exchange: (request: Uint8Array, signal?: AbortSignal) => Promise<Uint8Array>,
  catalog: any,
  journey: any,
  proofObservations: ReadonlyMap<string, Record<string, unknown>>,
): Promise<Record<string, unknown>[]> {
  const {
    Aliases,
    Employee,
    Identifier,
    Manager,
    ManagerNote,
    Membership,
    NetworkLink,
    Nickname,
    PartyName,
    Person,
    Rank,
    Score,
    ScoreGte,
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
  } = generated;
  const expected = journey.expected_observations;
  const personFromRecord = (record: any): any => {
    const fields = record.fields;
    const doubleBytes = Buffer.from(fields.val_double.bits, "hex");
    assert.equal(doubleBytes.length, 8);
    return Person.create({
      aliases: fields.aliases.map((alias: any) => Aliases.create(alias.value)),
      identifier: Identifier.create(fields.identifier.value),
      ...(fields.nickname === undefined
        ? {}
        : { nickname: Nickname.create(fields.nickname.value) }),
      score: Score.create(BigInt(fields.score.value)),
      scoreGte: ScoreGte.create(BigInt(fields.score__gte.value)),
      valBool: ValBool.create(fields.val_bool.value),
      valConstrained: ValConstrained.create(BigInt(fields.val_constrained.value)),
      valDate: ValDate.create(new Date(`${fields.val_date.value}T00:00:00Z`)),
      valDatetime: ValDatetime.create(new Date(`${fields.val_datetime.value}Z`)),
      valDatetimeTz: ValDatetimeTz.create(new Date(fields.val_datetime_tz.value)),
      valDecimal: ValDecimal.create(fields.val_decimal.value),
      valDouble: ValDouble.create(doubleBytes.readDoubleBE()),
      valDuration: ValDuration.create(fields.val_duration.value),
    });
  };
  const personInputs = journey.records.people.map(personFromRecord);
  const employeeFields = journey.records.employee.fields;
  const managerFields = journey.records.manager.fields;
  const employeeInput = Employee.create({
    identifier: Identifier.create(employeeFields.identifier.value),
    partyName: PartyName.create(employeeFields.party_name.value),
    rank: Rank.create(BigInt(employeeFields.rank.value)),
  });
  const managerInput = Manager.create({
    identifier: Identifier.create(managerFields.identifier.value),
    managerNote: ManagerNote.create(managerFields.manager_note.value),
    partyName: PartyName.create(managerFields.party_name.value),
    rank: Rank.create(BigInt(managerFields.rank.value)),
  });
  const networkFields = journey.records.network_link.fields;
  const personManager = Person.manager(database);
  const employeeManager = Employee.manager(database);
  const managerManager = Manager.manager(database);
  const membershipManager = Membership.manager(database);
  const networkManager = NetworkLink.manager(database);
  const inserted: [any, any][] = [];
  let people: readonly any[] = [];
  let employee: any;
  let manager: any;
  let membership: any;
  let network: any;
  let insertedCount = 0;
  try {
    people = personManager.insertMany(personInputs).items;
    assert.equal(people.length, personInputs.length);
    for (let index = 0; index < people.length; index += 1) {
      assert.equal(sdkQueriesKey(people[index]), sdkQueriesKey(personInputs[index]));
      inserted.push([personManager, people[index]]);
    }
    insertedCount = inserted.length;

    employee = oneWritten(employeeManager.insert(employeeInput));
    assert.equal(sdkQueriesKey(employee), sdkQueriesKey(employeeInput));
    inserted.push([employeeManager, employee]);
    insertedCount = inserted.length;

    manager = oneWritten(managerManager.insert(managerInput));
    assert.equal(sdkQueriesKey(manager), sdkQueriesKey(managerInput));
    inserted.push([managerManager, manager]);
    insertedCount = inserted.length;

    membership = oneWritten(membershipManager.insert(Membership.create({ member: people[0] })));
    inserted.push([membershipManager, membership]);
    insertedCount = inserted.length;

    network = oneWritten(networkManager.insert(NetworkLink.create({
      destination: people[1],
      identifier: Identifier.create(networkFields.identifier.value),
      nickname: Nickname.create(networkFields.nickname.value),
      origin: people[0],
      participant: people,
    })));
    assert.equal(sdkQueriesKey(network), networkFields.identifier.value);
    inserted.push([networkManager, network]);
    insertedCount = inserted.length;

    for (const [, value] of inserted) assertIid(value.iid);
    const personIids = people.map((value: any) => value.iid as IidValue);
    const membershipIid = membership.iid as IidValue;
    const networkIid = network.iid as IidValue;
    const entityReadAfterCreate = personManager.getByIid(personIids[0]) !== null;
    const relationReadAfterCreate = membershipManager.getByIid(membershipIid) !== null;

    const lane = (session: any) => sdkQueriesQueryLane(
      generated,
      session,
      requests,
      personIids,
      membershipIid,
      networkIid,
    );
    const directSession = new generated.QuerySession(database, {
      resources: historicalQueryResources(generated),
    });
    const direct = await lane(directSession).finally(() => directSession.close());
    const capture = (exchange as any).planWitness as FixturePlanWitness | undefined;
    if (capture !== undefined) {
      journey.create_order.forEach((name: string, index: number) => capture.record(name, inserted[index][1].iid));
    }
    const remote = await sdkQueriesQueryLane(generated, remoteSession, requests, personIids, membershipIid, networkIid, capture);
    capture?.finish();
    // One program, two connections: the lanes must agree observation for
    // observation before either is reported.
    assert.deepEqual(remote.observations, direct.observations);
    assert.deepEqual(direct.observations.grouped_reducer, expected.grouped_reducer);
    assert.deepEqual(
      direct.observations.schema_function,
      {
        minimum: 30,
        values: expected.schema_function.values,
        nested_values: expected.schema_function.nested_values,
      },
    );
    assert.equal(direct.oneExchange, 0);
    assert.equal(remote.oneExchange, 1);
    const resourceLimits = await sdkQueriesResourceLimits(
      generated,
      database,
      advertisement,
      exchange,
      membershipIid,
    );
    const queryResourceLifecycle = await sdkQueriesLifecycle(
      generated,
      database,
      advertisement,
      exchange,
      requests,
    );

    const observed = new Map<string, Record<string, unknown>>();
    const { structured_query_diagnostic: diagnostic, ...laneObservations } =
      direct.observations;
    for (const [name, observation] of Object.entries(laneObservations)) {
      observed.set(observationKey(name, "direct_runtime"), observation);
      observed.set(
        observationKey(name, "remote_runtime"),
        remote.observations[name] as Record<string, unknown>,
      );
    }
    observed.set(observationKey("remote_one_exchange", "remote_runtime"), {
      exchange_count: remote.oneExchange,
      terminal: "one",
    });
    observed.set(observationKey("structured_query_diagnostic", "diagnostic"), diagnostic);
    for (const [name, observation] of Object.entries(direct.explanations)) {
      observed.set(observationKey(name, "diagnostic"), observation as Record<string, unknown>);
    }
    observed.set(observationKey("resource_limits", "direct_runtime"), resourceLimits);
    observed.set(observationKey("resource_limits", "remote_runtime"), resourceLimits);
    observed.set(
      observationKey("query_resource_lifecycle", "lifecycle"),
      queryResourceLifecycle,
    );
    assert.equal(observed.size, 31, "queries must measure 31 pre-cleanup live lanes");
    assert.equal(proofObservations.size, 3);
    for (const [key, observation] of proofObservations) {
      assert.equal(observed.has(key), false, `proof fragment duplicated live lane ${key}`);
      observed.set(key, observation);
    }
    assert.equal(observed.size, 34);
    let entityDeleted = false;
    let relationDeleted = false;
    for (const [owner, value] of [...inserted].slice(0, insertedCount).reverse()) {
      owner.delete(value);
      insertedCount -= 1;
      if (value === people[0]) entityDeleted = owner.getByIid(value.iid) === null;
      if (value === membership) relationDeleted = owner.getByIid(value.iid) === null;
    }
    observed.set(observationKey("entity_lifecycle", "direct_runtime"), {
      created: true,
      deleted: entityDeleted,
      key: sdkQueriesKey(people[0]),
      model: sdkQueriesModel(generated, people[0]),
      read_after_create: entityReadAfterCreate,
    });
    observed.set(observationKey("relation_lifecycle", "direct_runtime"), {
      created: true,
      deleted: relationDeleted,
      model: sdkQueriesModel(generated, membership),
      player_key: sdkQueriesKey(people[0]),
      role: "member",
    });
    assert.equal(observed.size, 36, "queries requires 33 live and 3 proof lanes");
    assert.equal(relationReadAfterCreate, true);
    return sdkResults(
      catalog,
      journey,
      observed,
      JSON.parse(generated.SEMANTIC_SCHEMA_FINGERPRINT_JSON).semantic_profile,
    );
  } finally {
    const cleanupFailures: unknown[] = [];
    for (const [owner, value] of [...inserted].slice(0, insertedCount).reverse()) {
      try {
        owner.delete(value);
      } catch (error) {
        cleanupFailures.push(error);
      }
    }
    if (cleanupFailures.length > 0) throw cleanupFailures[0];
  }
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
  assert.doesNotThrow(() => requireProfileServerVersion("typedb-3.13.6/v1", "3.16.0-rc0", {}));
  assert.doesNotThrow(() => requireProfileServerVersion("typedb-3.13.6/v1", "3.16.0-rc0", { TYPE_BRIDGE_EXPECTED_SERVER_VERSION: "3.16.0-rc0" }));
  for (const detected of [null, "3.12.3", "3.13.6", "3.14.0"] as const) {
    assert.throws(
      () => requireProfileServerVersion("typedb-3.13.6/v1", detected, {}),
      /actual detected TypeDB server version 3\.16\.0-rc0/,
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

/** A staged smoke server over the integration database; `stop` kills it. */
async function smokeServer(authority: string): Promise<{ port: number; stop(): Promise<void>; stderr(): string }> {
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
      SMOKE_PORT: String(port), SMOKE_ALLOW_STAGED_WRITES: "true",
      ...(process.env.TYPEDB_TLS_ROOT_CA === undefined ? {} : {
        SMOKE_TYPEDB_TLS: "true", SMOKE_TYPEDB_TLS_ROOT_CA: process.env.TYPEDB_TLS_ROOT_CA,
      }),
      SMOKE_TLS_CERT: undefined, SMOKE_TLS_KEY: undefined, SMOKE_TRACE_FILE: undefined,
    },
    stdio: ["ignore", "ignore", "pipe"],
  });
  server.stderr?.on("data", (chunk: Buffer) => { stderr += chunk.toString(); });
  const stop = async () => {
    if (server.exitCode === null) {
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
      const [[raised, other, raisedScore]] = await target.write(
        plan(actor.set({ score: 99n }), select(actor, Person.get(second), actor.score)),
      );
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
      QueryExecutionResourceLimits, connectProxy, count, max, mean, median, min, select, std, sum,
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

test(`generated package round-trips exact models on TypeDB ${TYPEDB_VERSION}`, { timeout: 360_000 }, async (t) => {
  const sdkQueriesReportPath = process.env.TYPE_BRIDGE_SDK_QUERIES_REPORT;
  if (sdkQueriesReportPath === undefined) {
    t.skip("the queries journey runs when the queries conformance suite asks for its report");
    return;
  }
  let fixture: Awaited<ReturnType<typeof generatedFixture>> | undefined;
  let database;
  let failure: unknown;
  let preparedSdkQueriesReport: Record<string, unknown> | undefined;
  const sdkQueriesIdentity = sdkReportIdentity("queries");

  try {
    fixture = await generatedFixture("type-bridge-node-projection-");
    const { stage } = fixture;
    const generated = await import(pathToFileURL(resolve(fixture.generatedDirectory, "dist/legacy.js")).href);
    const {
      ExchangeConnection,
      Person,
      PROJECTION_FINGERPRINT_JSON,
      QueryExecutionResourceLimits,
      QuerySession,
      RUNTIME_PROJECTION_JSON,
      SEMANTIC_SCHEMA_FINGERPRINT_JSON,
    } = generated;

    const semanticFingerprint = JSON.parse(SEMANTIC_SCHEMA_FINGERPRINT_JSON);
    const projectionFingerprint = JSON.parse(PROJECTION_FINGERPRINT_JSON);
    const runtimeProjection = JSON.parse(RUNTIME_PROJECTION_JSON);
    assert.equal(semanticFingerprint.semantic_profile, REMOTE_PROFILE);
    assert.deepEqual(runtimeProjection.semantic_fingerprint, semanticFingerprint);
    assert.deepEqual(runtimeProjection.projection_fingerprint, projectionFingerprint);
    requireProfileServerVersion(
      REMOTE_PROFILE,
      await detectTypeDBServerVersion(TYPEDB_ADDRESS, TYPEDB_HTTP_PORT),
    );
    await validateSdkReportPath(sdkQueriesReportPath);
    requireSdkServerVersion(
      sdkQueriesIdentity,
      await detectTypeDBServerVersion(TYPEDB_ADDRESS, TYPEDB_HTTP_PORT),
    );
    const sdkQueriesCatalogRaw = await readFile(SDK_QUERIES_CATALOG);
    const sdkQueriesCatalog = JSON.parse(sdkQueriesCatalogRaw.toString("utf8"));
    const sdkQueriesJourneyRaw = await readFile(SDK_QUERIES_JOURNEY);
    const sdkQueriesJourney = JSON.parse(sdkQueriesJourneyRaw.toString("utf8"));
    const sdkQueriesProofObservations = loadSdkQueriesProofObservations();
    assert.equal(sdkQueriesJourney.format, "typebridge.sdk-queries-journey/v1");
    assert.equal(sdkQueriesJourney.fixture_id, sdkQueriesCatalog.fixture.id);
    assert.equal(sdkQueriesJourney.version, sdkQueriesCatalog.fixture.version);
    database = connectIntegration();
    database.resetDatabase();
    await defineSchema(database, await readFile(PROVIDER_SCHEMA, "utf8"));

    // A rejected terminal must settle only after its owned provider is gone.
    for (let attempt = 0; attempt < 20; attempt++) {
      const probe = connectIntegration();
      const session = new QuerySession(probe);
      const person = session.exact(Person);
      try {
        await assert.rejects(session.select(person).one(), (error: any) => error.code === "no_result");
      } finally {
        probe.close();
        session.close();
      }
    }

    const authority = await readFile(resolve(stage, "schema-authority.json"));
    const port = await freePort();
    const suppliedServer = process.env.TYPE_BRIDGE_SMOKE_SERVER;
    const server = spawn(
      suppliedServer ?? "cargo",
      suppliedServer === undefined
        ? [
            "run",
            "--quiet",
            "-p",
            "type-bridge-server",
            "--example",
            "staged_smoke_server",
          ]
        : [],
      {
        cwd: CORE,
        env: {
          ...process.env,
          SMOKE_TYPEDB_ADDRESS: TYPEDB_ADDRESS,
          SMOKE_TYPEDB_USERNAME: TYPEDB_USERNAME,
          SMOKE_TYPEDB_PASSWORD: TYPEDB_PASSWORD,
          SMOKE_TYPEDB_HTTP_PORT: String(TYPEDB_HTTP_PORT),
          ...(process.env.TYPEDB_TLS_ROOT_CA === undefined
            ? {}
            : {
                SMOKE_TYPEDB_TLS: "true",
                SMOKE_TYPEDB_TLS_ROOT_CA: process.env.TYPEDB_TLS_ROOT_CA,
              }),
          // The remote query client below uses HTTP, independently of TypeDB TLS.
          SMOKE_TLS_CERT: undefined,
          SMOKE_TLS_KEY: undefined,
          SMOKE_DATABASE: INTG_DATABASE,
          SMOKE_AUTHORITY_B64: authority.toString("base64"),
          SMOKE_PORT: String(port),
          SMOKE_ALLOW_STAGED_WRITES: "true",
        },
        stdio: ["ignore", "ignore", "pipe"],
      },
    );
    let serverStderr = "";
    server.stderr?.on("data", (chunk: Buffer) => { serverStderr += chunk.toString(); });
    try {
      await waitForPort(port, server, 300_000);
      const advertisementResponse = await fetch(`http://127.0.0.1:${port}/v3/capabilities`);
      assert.equal(advertisementResponse.status, 200);
      const advertisement = Buffer.from(await advertisementResponse.arrayBuffer());
      const requests: Buffer[] = [];
      async function exchange(request: Uint8Array): Promise<Buffer> {
        requests.push(Buffer.from(request));
        (exchange as any).planWitness?.exchange(request);
        const response = await fetch(`http://127.0.0.1:${port}/v3/staged`, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: new Uint8Array(request),
        });
        assert.equal(response.status, 200);
        return Buffer.from(await response.arrayBuffer());
      }

      const remoteSession = new QuerySession(
        new ExchangeConnection(advertisement, exchange),
        {
          resources: new QueryExecutionResourceLimits({
            timeoutMilliseconds: 30_000n,
            items: 100n,
            bytes: 1n << 20n,
            collectionMembers: 100n,
            graphNodes: 1_000n,
            attributeValues: 1_000n,
            rolePlayers: 1_000n,
          }),
        },
      );
      if (process.env.TYPE_BRIDGE_SDK_PLAN_WITNESS !== undefined) {
        (exchange as any).planWitness = new FixturePlanWitness(
          advertisement,
          witnessResourcePolicy(new QueryExecutionResourceLimits({
            timeoutMilliseconds: 30_000n, items: 100n, bytes: 1n << 20n,
            collectionMembers: 100n, graphNodes: 1_000n, attributeValues: 1_000n, rolePlayers: 1_000n,
          })),
          witnessResourcePolicy(new QueryExecutionResourceLimits()),
        );
      }
      const results = await runSdkQueriesJourney(
        generated,
        database,
        remoteSession,
        requests,
        advertisement,
        exchange,
        sdkQueriesCatalog,
        sdkQueriesJourney,
        sdkQueriesProofObservations,
      );
      if (sdkQueriesIdentity === undefined) {
        throw new Error("queries profile was not selected after report preflight");
      }
      preparedSdkQueriesReport = await sdkQueriesReport(
        sdkQueriesIdentity,
        sdkQueriesCatalogRaw,
        sdkQueriesCatalog,
        sdkQueriesJourneyRaw,
        semanticFingerprint,
        projectionFingerprint,
        results,
      );
      preparedSdkQueriesReport = await sdkQueriesReport(
        sdkQueriesIdentity,
        sdkQueriesCatalogRaw,
        sdkQueriesCatalog,
        sdkQueriesJourneyRaw,
        semanticFingerprint,
        projectionFingerprint,
        results,
      );
    } catch (error) {
      process.stderr.write(serverStderr);
      throw error;
    } finally {
      if (server.exitCode === null) {
        const exited = new Promise((resolveExit) => server.once("exit", resolveExit));
        server.kill("SIGKILL");
        await exited;
      }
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
    await fixture?.remove();
  } catch (error) {
    failure ??= error;
  }
  if (failure !== undefined) {
    throw failure;
  }
  assert.equal(sdkQueriesIdentity.semanticProfile, REMOTE_PROFILE);
  if (preparedSdkQueriesReport === undefined) {
    throw new Error("queries report was not prepared after the successful journey");
  }
  await publishSdkReport(sdkQueriesReportPath, preparedSdkQueriesReport);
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

      const generated = await import(
        pathToFileURL(resolve(generatedDirectory, "dist/legacy.js")).href
      );
      const {
        Counter,
        CounterValue,
        Identifier,
        Membership,
        NetworkLink,
        Person,
        Score,
        ValBool,
        ValConstrained,
        ValDate,
        ValDatetime,
        ValDatetimeTz,
        ValDecimal,
        ValDouble,
        ValDuration,
      } = generated;

      database = connectIntegration();
      database.resetDatabase();
      await defineSchema(database, await readFile(SDK_MODELS_PROVIDER_SCHEMA, "utf8"));
      await sdkModelsCounterPlanLifecycle(generated, database);
      sdkModelsEmptyOrderedLifecycle(generated, database);

      const personInput = (identifierValue: string, scoreValue: bigint) => Person.create({
        identifier: Identifier.create(identifierValue),
        score: Score.create(scoreValue),
        valBool: ValBool.create(true),
        valConstrained: ValConstrained.create(20n),
        valDate: ValDate.create(new Date("2026-08-14T00:00:00.000Z")),
        valDatetime: ValDatetime.create(new Date("2026-08-14T12:34:56.000Z")),
        valDatetimeTz: ValDatetimeTz.create(new Date("2026-08-14T12:34:56.000Z")),
        valDecimal: ValDecimal.create("3.5"),
        valDouble: ValDouble.create(3.5),
        valDuration: ValDuration.create("PT3S"),
      });
      const frozenBatch = (value: unknown): void => {
        assert.equal(Array.isArray(value), true);
        assert.equal(Object.isFrozen(value), true);
      };
      const nonce = randomUUID();
      const personKeys = [
        `ordered-person-a-${nonce}`,
        `ordered-person-b-${nonce}`,
      ] as const;
      const networkKeys = [
        `ordered-network-a-${nonce}`,
        `ordered-network-b-${nonce}`,
      ] as const;

      const personManager = Person.manager(database);
      for (const empty of [
        personManager.insertMany([]).items,
        personManager.putMany([]).items,
        personManager.updateMany([]).items,
      ]) {
        assert.deepEqual(empty, []);
        frozenBatch(empty);
      }
      assert.equal(personManager.deleteMany([]), undefined);
      assert.equal(typeof personManager.updateMany, "function");
      assert.equal(typeof personManager.deleteMany, "function");

      const insertedPeople = personManager.insertMany([
        personInput(personKeys[0], 1n),
        personInput(personKeys[1], 2n),
      ]).items;
      frozenBatch(insertedPeople);
      assert.deepEqual(
        insertedPeople.map((person: { identifier: { value: string } }) => person.identifier.value),
        personKeys,
      );
      assert.ok(insertedPeople.every((person: unknown) => Object.isFrozen(person)));
      const personIids = insertedPeople.map((person: { iid: IidValue | null }) => {
        assertIid(person.iid);
        return person.iid;
      });

      assert.throws(
        () => personManager.insertMany([
          personInput(`duplicate-person-${nonce}`, 3n),
          personInput(`duplicate-person-${nonce}`, 4n),
        ]).items,
      );
      assert.equal(
        personManager.filter({ identifier: Identifier.create(`duplicate-person-${nonce}`) }).count(),
        0n,
      );
      personManager.deleteMany([personIids[1]]);
      const putPeople = personManager.putMany(insertedPeople).items;
      frozenBatch(putPeople);
      assertIidsEqual(putPeople[0].iid, personIids[0]);
      assertIid(putPeople[1].iid);
      assert.notEqual(putPeople[1].iid.toString(), personIids[1].toString());
      personIids[1] = putPeople[1].iid;
      const updatedPeople = personManager.updateMany([
        [personIids[1], personInput(personKeys[1], 12n)],
        [personIids[0], personInput(personKeys[0], 11n)],
      ]).items;
      frozenBatch(updatedPeople);
      assert.deepEqual(
        updatedPeople.map((person: { identifier: { value: string } }) => person.identifier.value),
        [personKeys[1], personKeys[0]],
      );
      assert.deepEqual(
        updatedPeople.map((person: { score: { value: bigint } }) => person.score.value),
        [12n, 11n],
      );
      const personB = updatedPeople[0];
      const personA = updatedPeople[1];

      assert.throws(
        () => personManager.updateMany([
          [personIids[0], personInput(personKeys[0], 31n)],
          [personIids[0], personInput(personKeys[0], 32n)],
        ]).items,
      );

      const counterManager = Counter.manager(database);
      const insertedCounters = counterManager.insertMany([
        Counter.create({ counterValue: CounterValue.create(1n) }),
        Counter.create({ counterValue: CounterValue.create(2n) }),
      ]).items;
      const counterIids = insertedCounters.map((counter: { iid: IidValue | null }) => {
        assertIid(counter.iid);
        return counter.iid;
      });
      assertIidsEqual(counterManager.getByIid(counterIids[0])?.counterValue.value, 1n);
      const updatedCounters = counterManager.updateMany([
        [counterIids[0], Counter.create({ counterValue: CounterValue.create(11n) })],
        [counterIids[1], Counter.create({ counterValue: CounterValue.create(12n) })],
      ]).items;
      assertIidsEqual(updatedCounters.map(modelIid), counterIids);
      assert.throws(() => counterManager.updateMany([
        [counterIids[0], Counter.create({ counterValue: CounterValue.create(13n) })],
        [counterIids[0], Counter.create({ counterValue: CounterValue.create(14n) })],
      ]).items);

      const membershipManager = Membership.manager(database);
      const insertedMemberships = membershipManager.insertMany([
        Membership.create({ member: personA }),
        Membership.create({ member: personB }),
      ]).items;
      const membershipIids = insertedMemberships.map((membership: { iid: IidValue | null }) => {
        assertIid(membership.iid);
        return membership.iid;
      });
      assertIidsEqual(membershipManager.getByIid(membershipIids[0])?.member.iid, personA.iid);
      const updatedMemberships = membershipManager.updateMany([
        [membershipIids[0], Membership.create({ member: personB })],
        [membershipIids[1], Membership.create({ member: personA })],
      ]).items;
      assertIidsEqual(updatedMemberships.map(modelIid), membershipIids);
      assertIidsEqual(membershipManager.getByIid(membershipIids[0])?.member.iid, personB.iid);
      assert.throws(() => membershipManager.updateMany([
        [membershipIids[0], Membership.create({ member: personA })],
        [membershipIids[0], Membership.create({ member: personB })],
      ]).items);

      const networkManager = NetworkLink.manager(database);
      for (const empty of [
        networkManager.insertMany([]).items,
        networkManager.putMany([]).items,
        networkManager.updateMany([]).items,
      ]) {
        assert.deepEqual(empty, []);
        frozenBatch(empty);
      }
      assert.equal(networkManager.deleteMany([]), undefined);
      const insertedNetworks = networkManager.insertMany([
        NetworkLink.create({
          destination: personB,
          identifier: Identifier.create(networkKeys[0]),
          origin: personA,
        }),
        NetworkLink.create({
          destination: personA,
          identifier: Identifier.create(networkKeys[1]),
          origin: personB,
        }),
      ]).items;
      frozenBatch(insertedNetworks);
      assert.deepEqual(
        insertedNetworks.map((network: { identifier: { value: string } }) => network.identifier.value),
        networkKeys,
      );
      const networkIids = insertedNetworks.map((network: { iid: IidValue | null }) => {
        assertIid(network.iid);
        return network.iid;
      });
      assert.throws(() => networkManager.insertMany([
        NetworkLink.create({ destination: personB, identifier: Identifier.create(`duplicate-network-${nonce}`), origin: personA }),
        NetworkLink.create({ destination: personA, identifier: Identifier.create(`duplicate-network-${nonce}`), origin: personB }),
      ]).items);
      networkManager.deleteMany([networkIids[1]]);
      const putNetworks = networkManager.putMany(insertedNetworks).items;
      frozenBatch(putNetworks);
      assertIidsEqual(putNetworks[0].iid, networkIids[0]);
      assertIid(putNetworks[1].iid);
      assert.notEqual(putNetworks[1].iid.toString(), networkIids[1].toString());
      networkIids[1] = putNetworks[1].iid;
      const updatedNetworks = networkManager.updateMany([
        [networkIids[1], NetworkLink.create({
          destination: personB,
          identifier: Identifier.create(networkKeys[1]),
          origin: personA,
        })],
        [networkIids[0], NetworkLink.create({
          destination: personA,
          identifier: Identifier.create(networkKeys[0]),
          origin: personB,
        })],
      ]).items;
      frozenBatch(updatedNetworks);
      assert.deepEqual(
        updatedNetworks.map((network: { identifier: { value: string } }) => network.identifier.value),
        [networkKeys[1], networkKeys[0]],
      );
      assertIidsEqual(
        networkManager.getByIid(networkIids[1])?.origin.identifier.value,
        personKeys[0],
      );
      assertIidsEqual(networkManager.deleteMany(networkIids), undefined);
      assert.ok(networkIids.every((iid: IidValue) => networkManager.getByIid(iid) === null));
      assertIidsEqual(membershipManager.deleteMany(membershipIids), undefined);
      assert.ok(membershipIids.every((iid: IidValue) => membershipManager.getByIid(iid) === null));
      assertIidsEqual(counterManager.deleteMany(counterIids), undefined);
      assert.ok(counterIids.every((iid: IidValue) => counterManager.getByIid(iid) === null));
      assertIidsEqual(personManager.deleteMany(personIids), undefined);
      assert.ok(personIids.every((iid: IidValue) => personManager.getByIid(iid) === null));

      const transactionPersonKeys = [
        `ordered-transaction-person-a-${nonce}`,
        `ordered-transaction-person-b-${nonce}`,
      ] as const;
      const transactionNetworkKey = `ordered-transaction-network-${nonce}`;
      const transaction = eagerTransaction(database, "write");
      let transactionPeople: readonly any[] = [];
      let transactionNetworks: readonly any[] = [];
      try {
        const transactionPersonManager = Person.manager(transaction);
        transactionPeople = transactionPersonManager.insertMany([
          personInput(transactionPersonKeys[0], 21n),
          personInput(transactionPersonKeys[1], 22n),
        ]).items;
        frozenBatch(transactionPeople);
        const transactionNetworkManager = NetworkLink.manager(transaction);
        transactionNetworks = transactionNetworkManager.insertMany([
          NetworkLink.create({
            destination: transactionPeople[1],
            identifier: Identifier.create(transactionNetworkKey),
            origin: transactionPeople[0],
          }),
        ]).items;
        frozenBatch(transactionNetworks);
        assertIidsEqual(
          transactionNetworkManager.putMany(transactionNetworks).items.map(
            modelIid,
          ),
          transactionNetworks.map((network) => network.iid),
        );
        transaction.commit();
      } catch (error) {
        try {
          transaction.rollback();
        } catch {
          // Preserve the operation or commit failure.
        }
        throw error;
      }

      const transactionPersonIids = transactionPeople.map((person) => {
        assertIid(person.iid);
        assertIidsEqual(personManager.getByIid(person.iid)?.iid, person.iid);
        return person.iid;
      });
      const transactionNetworkIids = transactionNetworks.map((network) => {
        assertIid(network.iid);
        assertIidsEqual(networkManager.getByIid(network.iid)?.iid, network.iid);
        return network.iid;
      });
      assert.equal(networkManager.deleteMany(transactionNetworkIids), undefined);
      assert.equal(personManager.deleteMany(transactionPersonIids), undefined);
      assert.equal(networkManager.count(), 0n);
      assert.equal(personManager.count(), 0n);

      const supplementPath = process.env.TYPE_BRIDGE_SDK_MODELS_NODE_SUPPLEMENT;
      if (supplementPath !== undefined) {
        const identity = sdkReportIdentity("models");
        requireSdkServerVersion(
          identity,
          await detectTypeDBServerVersion(TYPEDB_ADDRESS, TYPEDB_HTTP_PORT),
        );
        requireSdkFingerprints(
          identity,
          JSON.parse(generated.SEMANTIC_SCHEMA_FINGERPRINT_JSON),
          JSON.parse(generated.PROJECTION_FINGERPRINT_JSON),
        );
        const observations = sdkModelsSupplementObservations();
        const journey = JSON.parse(await readFile(SDK_MODELS_JOURNEY, "utf8"));
        const results = [...observations.entries()].map(([key, observation]) => {
          const [observationRef, proofKind] = key.split("\u0000");
          assert.deepEqual(observation, journey.expected_observations[observationRef]);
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
        assert.equal(results.length, 8);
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
    let server: ChildProcess | undefined;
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
      const generated = await import(
        pathToFileURL(resolve(generatedDirectory, "dist/legacy.js")).href
      );
      const {
        Employment, ExchangeConnection, Identifier, Person, QueryExecutionResourceLimits, QuerySession,
      } = generated;

      database = connectIntegration();
      database.resetDatabase();
      // The v5 assembler stamps the lane's `server_version`; this gate keeps the
      // evidence on that exact server.
      requireSdkServerVersion(
        sdkReportIdentity("serialization"),
        await detectTypeDBServerVersion(TYPEDB_ADDRESS, TYPEDB_HTTP_PORT),
      );
      await defineSchema(database, await readFile(SDK_MODELS_PROVIDER_SCHEMA, "utf8"));
      const steps = await import(pathToFileURL(resolve(generatedDirectory, "dist/index.js")).href);
      const [employment] = await (database as any).write(steps.plan(
        steps.Person.insert({
          identifier: "v5-live-person", score: 70n, valBool: true, valConstrained: 55n,
          valDate: new Date("2026-08-03T00:00:00.000Z"), valDatetime: new Date("2026-08-03T03:55:00.000Z"),
          valDatetimeTz: new Date("2026-08-03T03:55:00.000Z"), valDecimal: "128.45", valDouble: 8.14,
          valDuration: "P6D",
        }),
        steps.Employment.insert({ employee: steps.Person.get("v5-live-person") }),
      ));
      const personManager = Person.manager(database);
      const employmentManager = Employment.manager(database);

      // One employment query, run on the direct and the exchange connection.
      const employmentPair = async (session: any): Promise<[any, any]> => {
        const employmentVar = session.var(Employment);
        const personVar = session.var(Person);
        try {
          return await session
            .select(employmentVar, personVar)
            .where(
              employmentVar.role(Employment.employee).links(personVar),
              personVar.field(Person.identifier).eq(Identifier.create("v5-live-person")),
            )
            .one();
        } finally {
          session.close();
        }
      };
      const [directEmployment, directPerson] = await employmentPair(new QuerySession(database));
      const entitySnapshot = Person.encodeSnapshot(directPerson);
      const relationSnapshot = Employment.encodeSnapshot(directEmployment);

      const port = await freePort();
      const authority = await readFile(resolve(stage, "schema-authority-ordered.json"));
      const suppliedServer = process.env.TYPE_BRIDGE_SMOKE_SERVER;
      server = spawn(
        suppliedServer ?? "cargo",
        suppliedServer === undefined
          ? ["run", "--quiet", "-p", "type-bridge-server", "--example", "staged_smoke_server"]
          : [],
        {
          cwd: CORE,
          env: {
            ...process.env,
            SMOKE_TYPEDB_ADDRESS: TYPEDB_ADDRESS,
            SMOKE_TYPEDB_USERNAME: TYPEDB_USERNAME,
            SMOKE_TYPEDB_PASSWORD: TYPEDB_PASSWORD,
            SMOKE_TYPEDB_HTTP_PORT: String(TYPEDB_HTTP_PORT),
            SMOKE_DATABASE: INTG_DATABASE,
            SMOKE_AUTHORITY_B64: authority.toString("base64"),
            SMOKE_PORT: String(port),
          SMOKE_ALLOW_STAGED_WRITES: "true",
          },
          stdio: "ignore",
        },
      );
      await waitForPort(port, server, 300_000);
      const advertisementResponse = await fetch(`http://127.0.0.1:${port}/v3/capabilities`);
      assert.equal(advertisementResponse.status, 200);
      const advertisement = Buffer.from(await advertisementResponse.arrayBuffer());
      const requests: Buffer[] = [];
      const exchange = new ExchangeConnection(
        advertisement,
        async (request: Uint8Array): Promise<Buffer> => {
          requests.push(Buffer.from(request));
          const response = await fetch(`http://127.0.0.1:${port}/v3/staged`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: new Uint8Array(request),
          });
          assert.equal(response.status, 200);
          return Buffer.from(await response.arrayBuffer());
        },
      );
      const [remoteEmployment, remotePerson] = await employmentPair(new QuerySession(exchange, {
        resources: new QueryExecutionResourceLimits({
          timeoutMilliseconds: 30_000n,
          items: 10n,
          bytes: 1n << 20n,
          collectionMembers: 100n,
          graphNodes: 30n,
          attributeValues: 1_000n,
          rolePlayers: 30n,
        }),
      }));
      assert.equal(requests.length, 1);
      assert.deepEqual(Person.encodeSnapshot(remotePerson), entitySnapshot);
      assert.deepEqual(Employment.encodeSnapshot(remoteEmployment), relationSnapshot);

      const detached = Person.decodeSnapshot(entitySnapshot);
      let detachedCode: string | undefined;
      try {
        oneWritten(employmentManager.insert(Employment.create({ employee: detached })));
      } catch (error) {
        assert.ok(error instanceof Error);
        assert.equal(error.name, "TypeBridgeError");
        detachedCode = (error as TypeBridgeError).code;
      }
      assert.equal(detachedCode, "projected_snapshot_detached");
      const rebound = personManager
        .filter({ identifier: Identifier.create("v5-live-person") })
        .first();
      assert.notEqual(rebound, null);
      oneWritten(employmentManager.update(
        employment.iid,
        Employment.create({ employee: rebound }),
      ));
      assertIidsEqual(employmentManager.getByIid(employment.iid)?.iid, employment.iid);

      await publishSdkReport(evidencePath!, {
        binding: "node",
        detached_mutation_code: detachedCode,
        direct_remote_equal: true,
        entity_snapshot_b64: Buffer.from(entitySnapshot).toString("base64"),
        format: "typebridge.sdk-serialization-live-codec-evidence/v1",
        rebound_mutation: true,
        relation_snapshot_b64: Buffer.from(relationSnapshot).toString("base64"),
        remote_exchange_count: requests.length,
      });
    } catch (error) {
      failure ??= error;
    }
    try {
      if (server !== undefined && server.exitCode === null) server.kill("SIGTERM");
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
  let server: ChildProcess | undefined;
  let serverStderr = "";
  const runtime = await import(pathToFileURL(resolve(NODE_RUNTIME_PACKAGE, "dist/public.js")).href);
  const normalize = (value: any): any => typeof value === "bigint" ? value.toString()
    : Array.isArray(value) ? value.map(normalize)
    : value !== null && typeof value === "object" ? Object.fromEntries(Object.entries(value).map(([key, item]) => [key, normalize(item)])) : value;
  const driverDocuments = (query: string, kind: "read" | "write"): any => {
    const script = `import json, os
from typedb.driver import TypeDB, Credentials, DriverOptions, DriverTlsConfig, TransactionType
with TypeDB.driver(os.environ["RAW_ADDRESS"], Credentials(os.environ["RAW_USER"], os.environ["RAW_PASSWORD"]), DriverOptions(DriverTlsConfig.disabled())) as driver:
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
  const stop = async (): Promise<void> => {
    if (server !== undefined && server.exitCode === null) {
      const exited = new Promise((done) => server!.once("exit", done));
      server.kill("SIGKILL"); await exited;
    }
    server = undefined;
  };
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
    const authority = await readFile(resolve(stage, "schema-authority.json"));
    for (const enabled of [true, false]) {
      const trace = resolve(stage, `raw-${enabled}.jsonl`);
      const port = await freePort();
      const suppliedServer = process.env.TYPE_BRIDGE_SMOKE_SERVER;
      server = spawn(suppliedServer ?? "cargo", suppliedServer === undefined ? ["run", "--quiet", "-p", "type-bridge-server", "--example", "staged_smoke_server"] : [], {
        cwd: CORE, env: { ...process.env,
          SMOKE_TYPEDB_ADDRESS: TYPEDB_ADDRESS, SMOKE_TYPEDB_HTTP_PORT: String(TYPEDB_HTTP_PORT),
          SMOKE_TYPEDB_USERNAME: TYPEDB_USERNAME, SMOKE_TYPEDB_PASSWORD: TYPEDB_PASSWORD,
          SMOKE_DATABASE: INTG_DATABASE, SMOKE_AUTHORITY_B64: authority.toString("base64"),
          SMOKE_PORT: String(port), SMOKE_ALLOW_STAGED_WRITES: "true", SMOKE_ALLOW_RAW: String(enabled), SMOKE_TRACE_FILE: trace,
          SMOKE_TLS_CERT: undefined, SMOKE_TLS_KEY: undefined,
        }, stdio: ["ignore", "ignore", "pipe"],
      });
      server.stderr?.on("data", (chunk: Buffer) => { serverStderr += chunk.toString(); });
      await waitForPort(port, server, 300_000);
      const proxy = await generated.connectProxy(`http://127.0.0.1:${port}`);
      if (!enabled) {
        for (const kind of ["read", "write", "schema"] as const) {
          await assert.rejects(proxy.executeQuery("unchecked text", kind), isCode("raw_disabled"));
          const transaction = await proxy.rawTransaction(kind);
          await assert.rejects(transaction.executeQuery("unchecked text"), isCode("raw_disabled"));
          await assert.rejects(transaction.executeQuery("second"), isCode("raw_transaction_single_query"));
          await transaction.close();
        }
        await stop();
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
      await stop();
    }
  } catch (error) {
    process.stderr.write(serverStderr); throw error;
  } finally {
    await stop();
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
