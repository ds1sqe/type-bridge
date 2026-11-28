"use strict";

const assert = require("node:assert/strict");
const { execSync } = require("node:child_process");
const packageJson = require("../package.json");
const typeBridge = require("../");

const retainedFunctions = [
  "Iid",
  "PlanAuthority",
  "TypeBridgeError",
  "CommitRejected",
  "CommitConflict",
  "CommitOutcomeUnknown",
  "RawQueryError",
  "Database",
  "boolean",
  "count",
  "cross",
  "date",
  "datetime",
  "datetimetz",
  "decimal",
  "double64",
  "duration",
  "ensureDatabase",
  "integer64",
  "integer64FromNumberUnsafe",
  "max",
  "mean",
  "median",
  "min",
  "optional",
  "plan",
  "select",
  "std",
  "string",
  "sum",
];
for (const name of retainedFunctions) {
  assert.equal(typeof typeBridge[name], "function", `${name} must remain public`);
}

assert.deepEqual(typeBridge.integer64(9223372036854775807n), {
  value_type: "long",
  value: "9223372036854775807",
});
assert.throws(() => typeBridge.integer64(1), /bigint/);
for (const name of ["double", "long", "longFromNumberUnsafe"]) {
  assert.equal(Object.hasOwn(typeBridge, name), false, `${name} was renamed`);
}
// 3.0 plans are step values; recording and staged transactions stay
// behind the non-public internal entry.
for (const name of [
  "Condition", "Expr", "Handle", "Matched", "Pending", "Plan", "PlanBuilder", "PlanCondition",
  "PlanExpr", "PlanInput", "PlanRecording", "PlanTemplate", "PlanValue", "StagedTransaction",
  "TransactionContext", "Value", "planFieldToken", "planInsert", "planInsertMany", "planMatch",
]) {
  assert.equal(Object.hasOwn(typeBridge, name), false, `${name} must be absent from the package root`);
}
for (const name of ["stagedTransaction", "transaction"]) {
  assert.equal(Object.hasOwn(typeBridge.Database.prototype, name), false, `Database.${name} was removed`);
}

const removedAuthoringNames = [
  "AggregateSpec",
  "BooleanExpr",
  "ComparisonExpr",
  "NotExpr",
  "QueryExpr",
  "SortExpr",
  "TypedGroupByQuery",
  "TypedQuery",
  "TypedQueryError",
  "PlanError",
  "agg",
  "queryV2ExecuteLocal",
  "queryV2PrepareRemote",
  "queryV2RemoteCapabilities",

  "Attribute",
  "AttributeFlags",
  "Card",
  "DescriptorRegistry",
  "Doc",
  "Entity",
  "Flag",
  "Key",
  "Marshalling",
  "Meta",
  "Relation",
  "RustDynamicEntityManager",
  "RustDynamicRelationManager",
  "TypeFlags",
  "TypeNameCase",
  "Unique",
  "attr",
  "buildRolePlayers",
  "entityManagerFor",
  "field",
  "formatTypeName",
  "generateDefineBlock",
  "generateModels",
  "generateModelsForTarget",
  "loadNative",
  "parseSchema",
  "relationManagerFor",
  "resolveFlags",
  "role",
];
for (const name of removedAuthoringNames) {
  assert.equal(
    Object.hasOwn(typeBridge, name),
    false,
    `${name} must be absent from the generated-only package root`,
  );
}

const native = require("../dist/internal/native.js").loadNative();
for (const name of [
  "NodeDescriptorRegistry",
  "NodeDynamicEntityManager",
  "NodeDynamicRelationManager",
  "NodeProjectedFacadeProof",
  "__ProjectionRecordingFixture",
  "__newProjectionRecordingAuthority",
  "__roundTripContractFoundation",
  "generateDefineBlockJson",
  "generatedDeclaredDescriptorsJson",
  "normalizeAggregatesJson",
  "normalizeAttributeValueJson",
  "normalizeEntityAttributesJson",
  "normalizeFiltersJson",
  "normalizeRelationAttributesJson",
  "normalizeRelationFiltersJson",
  "normalizeRelationWriteBatchJson",
  "normalizeRolePlayersJson",
  "parseSchemaJson",
  "queryV2RemoteModelContext",
  "renderModelsJson",
  "revalidateMatchDiagnostic",
  "validateMatchOrderTermCount",
]) {
  assert.equal(
    Object.hasOwn(native, name),
    false,
    `${name} must be absent from the native addon`,
  );
}
for (const name of [
  "NodeRuntimeProjection",
  "connectRustDatabase",
  "ensureRustDatabase",
  "planAuthority",
  "planRemoteModelContextWithResources",
]) {
  assert.equal(typeof native[name], "function", `${name} must remain native`);
}
// Every match session carries execution resources; the resource-free entry
// point is gone so no caller can bypass the connection's answer limits.
assert.equal(
  Object.hasOwn(native.NodeRuntimeProjection.prototype, "matchSession"),
  false,
  "matchSession must be absent; sessions come from matchSessionWithResources",
);
assert.equal(
  typeof native.NodeRuntimeProjection.prototype.matchSessionWithResources,
  "function",
  "matchSessionWithResources must remain native",
);
assert.throws(
  () => new native.NodeMatchSessionHandle(),
  /contains no `constructor`|not a constructor/i,
  "match sessions must come from a verified runtime projection",
);
assert.equal(
  Object.hasOwn(native.NodeDatabase.prototype, "entityManagerJson"),
  false,
);
assert.equal(
  Object.hasOwn(native.NodeDatabase.prototype, "relationManagerJson"),
  false,
);
assert.equal(
  Object.hasOwn(native.NodeRustTransactionContext.prototype, "entityManagerJson"),
  false,
);
assert.equal(
  Object.hasOwn(native.NodeRustTransactionContext.prototype, "relationManagerJson"),
  false,
);

assert.equal(
  Object.hasOwn(typeBridge.Database.prototype, "entityManager"),
  false,
  "Database must not construct descriptor-driven entity managers",
);
assert.equal(
  Object.hasOwn(typeBridge.Database.prototype, "relationManager"),
  false,
  "Database must not construct descriptor-driven relation managers",
);

assert.equal(packageJson.main, "dist/public.js");
assert.equal(packageJson.types, "dist/public.d.ts");
assert.equal(packageJson.exports["."].default, "./dist/public.js");
assert.equal(packageJson.exports["."].types, "./dist/public.d.ts");
assert.deepEqual(packageJson.exports["./runtime-projection"], {
  types: "./dist/runtime-projection.d.ts",
  require: "./dist/runtime-projection.js",
  default: "./dist/runtime-projection.js",
});
assert.deepEqual(packageJson.exports["./internal"], {
  types: "./dist/internal/index.d.ts",
  require: "./dist/internal/index.js",
  default: "./dist/internal/index.js",
});
assert.deepEqual(Object.keys(packageJson.exports).sort(), [".", "./internal", "./runtime-projection"]);
for (const forbiddenSubpath of [
  "./attribute",
  "./flags",
  "./generator",
  "./index",
  "./manager",
  "./model",
  "./native",
  "./parser",
  "./typed",
  "./query-v2",
  "./steps",
]) {
  assert.equal(
    Object.hasOwn(packageJson.exports, forbiddenSubpath),
    false,
    `${forbiddenSubpath} must not be a package export`,
  );
}

const runtimeProjection = require("@type-bridge/node/runtime-projection");
assert.deepEqual(Object.keys(runtimeProjection).sort(), [
  "ProxyConnection",
  "QueryCancellation",
  "QueryExecutionResourceLimits",
  "QueryLimits",
]);
for (const name of ["explainer", "rows", "transaction"]) {
  assert.equal(
    Object.hasOwn(runtimeProjection.ProxyConnection.prototype, name),
    false,
    `ProxyConnection.${name} was removed`,
  );
}
const internal = require("@type-bridge/node/internal");
assert.equal(internal.ProxyConnection, runtimeProjection.ProxyConnection);
// Query execution enters through one connection-bound executor per kind.
for (const name of ["direct", "remote"]) {
  assert.equal(
    typeof internal.InstalledRuntimeProjection.prototype[name],
    "function",
    `InstalledRuntimeProjection.${name} must exist`,
  );
}
for (const name of [
  "executeCount",
  "executeExists",
  "executePage",
  "executeReduce",
  "executeReduceByField",
  "executeReduceByFields",
  "executeRows",
]) {
  assert.equal(
    Object.hasOwn(internal.InstalledRuntimeProjection.prototype, name),
    false,
    `InstalledRuntimeProjection.${name} must be absent; use direct(connection)`,
  );
}

const packed = JSON.parse(execSync("npm pack --dry-run --json", { encoding: "utf8" }));
const packInfo = Array.isArray(packed) ? packed[0] : Object.values(packed)[0];
assert.ok(packInfo && Array.isArray(packInfo.files), "npm pack must return a file manifest");
const packedFiles = packInfo.files.map((file) => file.path);
for (const required of [
  "dist/public.js",
  "dist/public.d.ts",
  "dist/runtime-projection.js",
  "dist/runtime-projection.d.ts",
  "dist/internal/index.js",
  "dist/internal/index.d.ts",
  "THIRD_PARTY_NOTICES.md",
]) {
  assert.ok(packedFiles.includes(required), `tarball must include ${required}`);
}
assert.ok(packedFiles.some((file) => file.endsWith(".node")), "tarball must include native code");
assert.ok(
  !packedFiles.some((file) => file.startsWith("dist/typescript/")),
  "tarball must not include stale duplicate TypeScript outputs",
);
for (const removedModule of [
  "attribute",
  "codec",
  "flags",
  "generator",
  "iid",
  "manager",
  "model",
  "parser",
  "typed",
]) {
  assert.ok(
    !packedFiles.some((file) =>
      file === `dist/${removedModule}.js` ||
      file === `dist/${removedModule}.d.ts` ||
      file.startsWith(`dist/${removedModule}/`)
    ),
    `tarball must not contain removed authoring module ${removedModule}`,
  );
}
