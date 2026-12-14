import assert from "node:assert/strict";
import test from "node:test";
import * as sdk from "../../typescript/public.js";

// @ts-expect-error Removed 2.x filter DTO.
import type { FilterInput } from "../../typescript/public.js";
// @ts-expect-error Removed 2.x aggregate DTO.
import type { AggregateInput } from "../../typescript/public.js";
// @ts-expect-error Removed 2.x attribute DTO.
import type { AttributeInput } from "../../typescript/public.js";
// @ts-expect-error Removed 2.x runtime-row DTO.
import type { RuntimeAttributeValue } from "../../typescript/public.js";

// @ts-expect-error Removed 3.0 recording builder; plans are step values.
import type { PlanBuilder } from "../../typescript/public.js";
// @ts-expect-error Removed 3.0 staged transaction; stage in a read or write block.
import type { StagedTransaction } from "../../typescript/public.js";

test("the Node package root has an exact generated-only runtime surface", () => {
  assert.deepEqual(Object.keys(sdk).filter(key => key !== "default").sort(), [
    "CommitConflict", "CommitOutcomeUnknown", "CommitRejected",
    "Database", "Iid", "MigrationApprovalBuilder",
    "MigrationApprovalSet", "MigrationCancellation", "MigrationCatalog", "MigrationExecutionResources",
    "MigrationPlan", "MigrationPreview", "MigrationTransaction", "PlanAuthority",
    "ProxyConnection", "QueryCancellation", "QueryExecutionResourceLimits", "QueryLimits",
    "RawQueryError", "RawTransaction", "TypeBridgeError",
    "collect", "count", "cross", "debug", "ensureDatabase", "max", "mean", "median", "min",
    "openMigrationCatalog", "optional", "plan", "reachable", "select", "setDebugListener", "std", "sum",
  ]);
});

test("public modules and the step and connection natives raise coded errors", async () => {
  const fs = await import("node:fs");
  const path = await import("node:path");
  // A refusal is a TypeBridgeError with a table code, or a TypeError for an
  // ill-typed argument; the internal entry serves generated packages only.
  const builtin = /new (Error|RangeError|SyntaxError|ReferenceError|EvalError|URIError)\(/;
  const typescript = path.join(process.cwd(), "typescript");
  for (const name of fs.readdirSync(typescript).filter((file) => file.endsWith(".ts"))) {
    const lines = fs.readFileSync(path.join(typescript, name), "utf8").split("\n");
    const found = lines.flatMap((line, index) => builtin.test(line) ? [`${name}:${index + 1}`] : []);
    assert.deepEqual(found, [], "public modules throw only TypeError or a table code");
  }
  // Native errors on these paths go through the error-form helpers.
  const native = /from_reason\(|Error::new\(/;
  for (const name of ["step_runtime.rs", "proxy_connection_runtime.rs", "staged_transaction_runtime.rs"]) {
    const lines = fs.readFileSync(path.join(process.cwd(), "src", name), "utf8").split("\n");
    const found = lines.flatMap((line, index) => native.test(line) ? [`${name}:${index + 1}`] : []);
    assert.deepEqual(found, [], "native step and connection paths raise error forms");
  }
});
