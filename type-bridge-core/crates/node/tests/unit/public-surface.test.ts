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
    "RawQueryError", "RawTransaction", "TypeBridgeError",
    "boolean", "count", "cross", "date", "datetime", "datetimetz", "debug", "decimal", "double64",
    "duration", "ensureDatabase", "integer64", "integer64FromNumberUnsafe", "max", "mean", "median",
    "min", "openMigrationCatalog", "optional", "plan", "select", "setDebugListener", "std", "string",
    "sum",
  ]);
});
