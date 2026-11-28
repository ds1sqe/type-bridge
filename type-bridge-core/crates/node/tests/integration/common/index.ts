/** Shared connection and raw-TypeQL helpers for retained and generated tests. */

import { createRequire } from "node:module";
import * as path from "node:path";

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

// Staged and eager transactions left the public surface; tests open them
// through the built internal entry, whose handle registries match the
// package's.
export const { eagerTransaction, proxyTransaction, stagedTransaction } = requirePackage(
  path.join(packageRoot, "dist/internal/index.js"),
) as typeof import("../../../typescript/internal/index.js");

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
