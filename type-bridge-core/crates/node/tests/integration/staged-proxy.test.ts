import assert from "node:assert/strict";
import * as fs from "node:fs";
import * as path from "node:path";
import { test } from "node:test";
import { createRequire } from "node:module";
import { Database, PlanAuthority, purchase, purchasePackage } from "./common/index.js";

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

/** The fixture proxy `role`, connected through its own generated package. */
async function proxy(live: Fixture, role: "purchase" | "lost_reply" | "refused", headers: [string, string][] = []) {
  const pkg = await purchasePackage(live.proxies[role].scope, live.profile);
  return { pkg, connection: await pkg.connectProxy(live.proxies[role].endpoint, { headers }) };
}

/** The purchase and the stock it leaves, in one write transaction. */
function purchaseProgram(pkg: any) {
  const stocked = pkg.Item.all().where(pkg.Item.stock.isPresent());
  return (tx: any) => [tx.stage(purchase(pkg, "O1")), tx.stage(stocked.count()), tx.stage(stocked.exists())];
}

test("a purchase over the proxy answers exactly as direct", { skip }, async () => {
  const live = fixture();
  const { pkg, connection } = await proxy(live, "purchase");
  const db = Database.connect(process.env["TYPEDB_ADDRESS"] ?? "localhost:1730", live.direct_database, {
    httpPort: Number(process.env["TYPEDB_HTTP_PORT"] ?? "8000"),
  });
  try {
    const direct = await db.write(purchaseProgram(pkg));
    const remote = await connection.write(purchaseProgram(pkg));
    const shape = ([bought, stock, stocked]: any[]) => [bought.map((order: any) => order.orderId.value), stock, stocked];
    assert.deepEqual(shape(remote), shape(direct));
    assert.deepEqual(shape(remote), [["O1"], 1n, true]);
  } finally {
    db.close();
  }
});

test("a lost reply is unknown and the database tells", { skip }, async () => {
  const live = fixture();
  const lost = await proxy(live, "lost_reply", [["x-tb-drop-reply", "1"]]);
  await assert.rejects(lost.connection.write(purchase(lost.pkg, "O1")), { code: "commit_outcome_unknown" });
  // The purchase is conditional on stock, so running it again is safe: it
  // buys nothing because the lost commit applied.
  const again = await lost.pkg.connectProxy(live.proxies.lost_reply.endpoint);
  assert.deepEqual(await again.write(purchase(lost.pkg, "O1")), []);
});

test("an unauthenticated write is refused with the typed failure", { skip }, async () => {
  const live = fixture();
  const { pkg, connection } = await proxy(live, "refused");
  await assert.rejects(connection.write(purchase(pkg, "O1")), { code: "staged_write_not_authorized" });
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
  const { pkg, connection } = await proxy(live, "purchase");
  const fingerprint = await connection.authorityFingerprint();
  assert.match(fingerprint, /^[0-9a-f]{64}$/);
  const downloaded = PlanAuthority.fromSchemaAuthority(await connection.schemaAuthority(), fingerprint);
  assert.equal(downloaded.authorityFingerprint, fingerprint);
  assert.equal(new PlanAuthority(bytes(live.declared_hex), live.proxies.purchase.scope, live.profile).authorityFingerprint, undefined);

  // The same statement answers alike over the package's connection and one
  // under the downloaded authority.
  const stock = pkg.Item.all().where(pkg.Item.stock.isPresent()).count();
  const unpackaged = await ProxyConnection.connect(downloaded, live.proxies.purchase.endpoint);
  assert.equal(await unpackaged.read(stock), await connection.read(stock));
});
