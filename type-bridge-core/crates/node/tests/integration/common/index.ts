/** Shared connection and raw-TypeQL helpers for retained and generated tests. */

import { spawnSync } from "node:child_process";
import * as fs from "node:fs";
import { createRequire } from "node:module";
import * as os from "node:os";
import * as path from "node:path";
import { pathToFileURL } from "node:url";

const packageRoot = process.env.TYPE_BRIDGE_NODE_PACKAGE_ROOT ?? process.cwd();
const requirePackage = createRequire(import.meta.url);
const packageFacade = requirePackage(packageRoot) as typeof import(
  "../../../typescript/public.js"
);

export const {
  PlanAuthority,
  TypeBridgeError,
  RawQueryError,
  CommitRejected,
  CommitOutcomeUnknown,
  Database,
  ensureDatabase,
} = packageFacade;

// Staged and eager transactions left the public surface; the generated
// package's live test still opens them through the built internal entry,
// whose handle registries match the package's.
export const { eagerTransaction, proxyTransaction, stagedTransaction } = requirePackage(
  path.join(packageRoot, "dist/internal/index.js"),
) as typeof import("../../../typescript/internal/index.js");

/**
 * The purchase schema's generated package, its authority under `scope` and
 * `profile`: the race schema of the shared live fixtures, keyed by item-id
 * and account-id so its steps find their players by key, as Rust's
 * `keyed_source` is.
 */
export async function purchasePackage(scope: string, profile: string): Promise<any> {
  const root = path.resolve(packageRoot, "../../..");
  const run = (command: string, args: readonly string[], cwd: string) => {
    const result = spawnSync(command, args, { cwd, encoding: "utf8" });
    if (result.status !== 0) throw new Error(`${command} ${args.join(" ")}: ${result.stdout}${result.stderr}`);
  };
  const stage = fs.mkdtempSync(path.join(os.tmpdir(), "type-bridge-node-purchase-"));
  try {
    fs.cpSync(path.join(root, "tests/contracts/sdk_conformance/writes/purchase/schema"), path.join(stage, "schema"), { recursive: true });
    const fragments = path.join(stage, "schema/fragments");
    for (const name of fs.readdirSync(fragments)) {
      const file = path.join(fragments, name);
      fs.writeFileSync(file, fs.readFileSync(file, "utf8")
        .replace("item-id: {}", "item-id: { key: true }")
        .replace("account-id: {}", "account-id: { key: true }"));
    }
    fs.writeFileSync(path.join(stage, "typebridge.yaml"), [
      "format: typebridge.workspace/v1",
      "schema:", "  root: schema/schema.yaml", "  ownership: exclusive", `  managed-scope: ${scope}`,
      "compatibility:", `  semantic-profile: ${profile}`,
      "migrations:", "  directory: migrations/v2", "  app-label: purchase",
      "bindings:", "  typescript:", "    output: generated/typescript", "",
    ].join("\n"));
    run("cargo", [
      "run", "--quiet", "--locked", "--manifest-path", path.join(root, "type-bridge-core/Cargo.toml"), "-p", "type-bridge-cli",
      "--bin", "type-bridge", "--", "--manifest", path.join(stage, "typebridge.yaml"), "schema", "generate",
    ], stage);
    const generated = path.join(stage, "generated/typescript");
    fs.mkdirSync(path.join(generated, "node_modules/@type-bridge"), { recursive: true });
    fs.symlinkSync(packageRoot, path.join(generated, "node_modules/@type-bridge/node"), "dir");
    run(process.execPath, [path.join(packageRoot, "node_modules/typescript/bin/tsc"), "-p", "tsconfig.json"], generated);
    return await import(pathToFileURL(path.join(generated, "dist/index.js")).href);
  } finally {
    fs.rmSync(stage, { recursive: true, force: true });
  }
}

/**
 * The design's purchase in `pkg`: take the item, charge the buyer who can
 * pay its price, record the order. It answers the purchases it wrote.
 */
export function purchase(pkg: any, order: string): unknown {
  const { Account, Item, Purchase, plan } = pkg;
  const item = Item.get("I1").where(Item.stock.gt(0n));
  const buyer = Account.get("A1").where(Account.balance.ge(item.price));
  return plan(
    buyer,
    item.set({ stock: item.stock.sub(1n) }),
    buyer.set({ balance: buyer.balance.sub(item.price) }),
    Purchase.insert({ orderId: order, buyer, item }),
  );
}

export const TYPEDB_ADDRESS =
  process.env.TYPEDB_ADDRESS ?? "localhost:1730";
export const INTG_DATABASE =
  process.env.TYPE_BRIDGE_NODE_INTG_DATABASE ?? "type_bridge_test";
export const TYPEDB_USERNAME = process.env.TYPEDB_USERNAME ?? "admin";
export const TYPEDB_PASSWORD = process.env.TYPEDB_PASSWORD ?? "password";
export const TYPEDB_HTTP_PORT = Number(
  process.env.TYPEDB_HTTP_PORT ?? "8000",
);
const TYPEDB_TLS_ROOT_CA = process.env.TYPEDB_TLS_ROOT_CA;

function connectionOptions() {
  return {
    username: TYPEDB_USERNAME,
    password: TYPEDB_PASSWORD,
    httpPort: TYPEDB_HTTP_PORT,
    ...(TYPEDB_TLS_ROOT_CA === undefined
      ? {}
      : { tlsEnabled: true, tlsRootCa: TYPEDB_TLS_ROOT_CA }),
  };
}

export function connectIntegration() {
  const options = connectionOptions();
  ensureDatabase(TYPEDB_ADDRESS, INTG_DATABASE, options);
  return Database.connect(TYPEDB_ADDRESS, INTG_DATABASE, options);
}

export async function defineSchema(
  database: ReturnType<typeof connectIntegration>,
  typeql: string,
): Promise<void> {
  await database.executeQuery(typeql, "schema");
}
