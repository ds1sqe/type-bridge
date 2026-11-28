import assert from "node:assert/strict";
import * as fs from "node:fs";
import * as path from "node:path";
import { test } from "node:test";
import { PlanAuthority, Database, proxyTransaction as openProxyTransaction, stagedTransaction } from "./common/index.js";
import type { PlanAnswer, StagedTransaction } from "../../typescript/internal/index.js";
import { createRequire } from "node:module";

// Load the built package like the shared helpers do, so classes are shared.
const packageRoot = process.env["TYPE_BRIDGE_NODE_PACKAGE_ROOT"] ?? process.cwd();
const requirePackage = createRequire(import.meta.url);
const { ProxyConnection } = requirePackage(
  path.join(packageRoot, "dist/runtime-projection.js"),
) as typeof import("../../typescript/runtime-projection.js");
const { loadNative } = requirePackage(
  path.join(packageRoot, "dist/internal/native.js"),
) as typeof import("../../typescript/internal/native.js");

// The live fixture is `sdk_staged_fixture_serves_until_stopped` in
// crates/server/tests/staged_integration_tests.rs; it writes
// `fixture.json` into TB_STAGED_FIXTURE_DIR.
interface Fixture {
  readonly direct_database: string;
  readonly profile: string;
  readonly declared_hex: string;
  readonly plans_hex: Record<"purchase" | "count" | "exists", string>;
  readonly proxies: Record<"purchase" | "lost_reply" | "refused", {
    readonly database: string;
    readonly endpoint: string;
    readonly scope: string;
  }>;
}

const fixtureDir = process.env["TB_STAGED_FIXTURE_DIR"];
const skip = !fixtureDir && "requires the staged proxy live fixture (TB_STAGED_FIXTURE_DIR)";

function fixture(): Fixture {
  return JSON.parse(
    fs.readFileSync(path.join(fixtureDir as string, "fixture.json"), "utf8"),
  ) as Fixture;
}

function bytes(hex: string): Uint8Array {
  return Buffer.from(hex, "hex");
}

async function proxyTransaction(
  live: Fixture,
  role: "purchase" | "lost_reply" | "refused",
  headers: [string, string][] = [],
): Promise<StagedTransaction> {
  const proxy = live.proxies[role];
  const authority = new PlanAuthority(bytes(live.declared_hex), proxy.scope, live.profile);
  const connection = await ProxyConnection.connect(authority, proxy.endpoint, { headers });
  return openProxyTransaction(connection);
}

function stagePurchaseProgram(live: Fixture, tx: StagedTransaction): (() => PlanAnswer)[] {
  const declared = bytes(live.declared_hex);
  return (["purchase", "count", "exists"] as const).map((name) => {
    const pending = tx.stagePlan(bytes(live.plans_hex[name]), declared);
    return () => pending.result();
  });
}

async function failure(commit: Promise<void>): Promise<{ code: string; message: string }> {
  try {
    await commit;
  } catch (error) {
    return error as { code: string; message: string };
  }
  assert.fail("commit unexpectedly succeeded");
}

async function failureCode(commit: Promise<void>): Promise<string> {
  return (await failure(commit)).code;
}

test("a staged purchase over the proxy answers exactly as direct", { skip }, async () => {
  const live = fixture();
  const db = Database.connect(process.env["TYPEDB_ADDRESS"] ?? "localhost:1730", live.direct_database, {
    httpPort: Number(process.env["TYPEDB_HTTP_PORT"] ?? "8000"),
  });
  const direct = stagedTransaction(db);
  const directAnswers = stagePurchaseProgram(live, direct);
  await direct.commit();
  const remote = await proxyTransaction(live, "purchase");
  const remoteAnswers = stagePurchaseProgram(live, remote);
  assert.throws(() => remoteAnswers[0]?.(), /transaction_not_committed/);
  await remote.commit();
  assert.deepEqual(remoteAnswers.map((get) => get()), directAnswers.map((get) => get()));
  assert.deepEqual(remoteAnswers[0]?.(), { kind: "matched", value: 1 });
  db.close();
});

test("a lost reply is unknown and the database tells", { skip }, async () => {
  const live = fixture();
  const tx = await proxyTransaction(live, "lost_reply", [["x-tb-drop-reply", "1"]]);
  stagePurchaseProgram(live, tx);
  assert.equal(await failureCode(tx.commit()), "commit_outcome_unknown");
  // The purchase is conditional on stock, so running it again is safe: it
  // matches nothing because the lost commit applied.
  const again = await proxyTransaction(live, "lost_reply");
  const [purchase] = stagePurchaseProgram(live, again);
  await again.commit();
  assert.deepEqual(purchase?.(), { kind: "matched", value: 0 });
});

test("an unauthenticated staged write is refused with the typed failure", { skip }, async () => {
  const live = fixture();
  const tx = await proxyTransaction(live, "refused");
  const [purchase] = stagePurchaseProgram(live, tx);
  const refused = await failure(tx.commit());
  assert.equal(refused.code, "staged_write_not_authorized");
  assert.throws(() => purchase?.());
});

test("the native staged transaction takes Uint8Array bytes and refuses shared storage", { skip }, () => {
  const live = fixture();
  // The raw handle bypasses the facade's owned snapshot: the addon itself
  // must accept plain views and refuse storage another Worker can mutate.
  const db = loadNative().connectRustDatabase(
    process.env["TYPEDB_ADDRESS"] ?? "localhost:1730",
    live.direct_database,
    null,
    null,
    Number(process.env["TYPEDB_HTTP_PORT"] ?? "8000"),
  );
  const tx = db.stagedTransaction();
  const plan = Buffer.from(live.plans_hex.count, "hex");
  const declared = Buffer.from(live.declared_hex, "hex");
  tx.stagePlan(new Uint8Array(plan), new Uint8Array(declared));
  const shared = new Uint8Array(new SharedArrayBuffer(plan.byteLength));
  shared.set(plan);
  assert.throws(
    () => tx.stagePlan(shared, new Uint8Array(declared)),
    /query_shared_buffer_unsupported/,
  );
  tx.close();
  db.close();
});

test("the schema authority is fetched only on demand and verifies without a package", { skip }, async () => {
  const live = fixture();
  const proxy = live.proxies.purchase;
  const declared = new PlanAuthority(bytes(live.declared_hex), proxy.scope, live.profile);
  const connection = await ProxyConnection.connect(declared, proxy.endpoint);
  const fingerprint = await connection.authorityFingerprint();
  assert.match(fingerprint, /^[0-9a-f]{64}$/);
  const downloaded = PlanAuthority.fromSchemaAuthority(await connection.schemaAuthority(), fingerprint);
  assert.equal(downloaded.authorityFingerprint, fingerprint);
  assert.equal(declared.authorityFingerprint, undefined);

  // The same plan answers alike under the declared and the downloaded authority.
  const count = async (authority: InstanceType<typeof PlanAuthority>): Promise<PlanAnswer> => {
    const tx = await openProxyTransaction(await ProxyConnection.connect(authority, proxy.endpoint));
    const pending = tx.stagePlan(bytes(live.plans_hex.count), bytes(live.declared_hex));
    await tx.commit();
    return pending.result();
  };
  assert.deepEqual(await count(downloaded), await count(declared));
});
