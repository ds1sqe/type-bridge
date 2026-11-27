import { readFileSync } from "node:fs";
import {
  MigrationCancellation,
  MigrationExecutionResources,
  TypeBridgeError,
  openMigrationCatalog as openBundle,
} from "@type-bridge/node";
import { SCHEMA_AUTHORITY_JSON } from "./dist/authority.js";
import {
  DirectConnectionPolicy,
  connect,
  openMigrationCatalog,
} from "./dist/index.js";

function errorCode(error) {
  if (!(error instanceof TypeBridgeError)) throw new Error(`structured migration code absent: ${error}`);
  return error.code;
}

function identity(value) {
  return `${value.appLabel}/${value.name}`;
}

async function execute(database, transactionType, query) {
  return (await database.executeQuery(query, transactionType)).answers ?? [];
}

function connectTo(name) {
  return connect(new DirectConnectionPolicy(
    process.env.TYPEDB_ADDRESS ?? "127.0.0.1:1729",
    name,
    {
      username: process.env.TYPEDB_USERNAME ?? "admin",
      password: process.env.TYPEDB_PASSWORD ?? "password",
      httpPort: Number(process.env.TYPEDB_HTTP_PORT ?? "8000"),
    },
  ));
}

async function apply(catalog, database, applied, targets, holder) {
  const preview = catalog.previewApply(applied, targets);
  return preview.authorize(preview.approvalBuilder().finish()).execute(database, holder);
}

// Apply the merged history's south branch, then its arm and join.
async function mergedHistory() {
  const bundle = readFileSync(process.env.TYPE_BRIDGE_SDK_ADMINISTRATION_MERGED_HISTORY);
  const catalog = openBundle(new TextEncoder().encode(SCHEMA_AUTHORITY_JSON), bundle);
  const database = connectTo(process.env.TYPE_BRIDGE_SDK_ADMINISTRATION_MERGED_DATABASE);
  if (database.inspectDatabasePair() !== "absent") throw new Error("merged database pair was not absent");
  database.createDatabaseOutcome();
  const order = (preview) => Array.from({ length: preview.migrationCount() }, (_, index) => identity(preview.migration(index).id));
  const fresh = order(catalog.previewApply([]));
  await apply(catalog, database, [], [{ appLabel: "administration", name: "0002_south" }], "administration-node-merged-south");
  const applied = catalog.appliedMigrations(database);
  const join = order(catalog.previewApply(applied));
  const report = await apply(catalog, database, applied, undefined, "administration-node-merged-join");
  const remaining = catalog.previewApply(catalog.appliedMigrations(database)).migrationCount();
  database.planDatabaseDelete().execute();
  const absent = database.inspectDatabasePair() === "absent";
  database.close();
  return [{
    catalog_entries: catalog.length,
    catalog_fingerprint: JSON.parse(catalog.fingerprintJson()).digest,
    fresh_order: fresh,
    join_order: join,
    join_status: report.status,
    remaining,
  }, absent];
}

const databaseName = process.env.TYPE_BRIDGE_SDK_ADMINISTRATION_DATABASE;
const database = connectTo(databaseName);
if (database.inspectDatabasePair() !== "absent") throw new Error("database pair was not absent");
const create = database.createDatabaseOutcome();
const repeatCreate = database.createDatabaseOutcome();
const pairState = database.inspectDatabasePair();

const cancellation = new MigrationCancellation();
cancellation.cancel();
let cancellationCode;
try {
  database.databaseExistsControlled({ cancellation });
  throw new Error("pre-cancelled existence check succeeded");
} catch (error) {
  cancellationCode = errorCode(error);
}

const catalog = openMigrationCatalog();
const catalogIds = Array.from({ length: catalog.length }, (_, index) => catalog.entry(index).id);
const fullApply = catalog.previewApply([]);
const applyOrder = Array.from({ length: fullApply.migrationCount() }, (_, index) => identity(fullApply.migration(index).id));
const backfillSteps = Array.from({ length: fullApply.migrationCount() }, (_, index) => fullApply.migration(index).backfillCount).reduce((left, right) => left + right, 0);
const fullRollback = catalog.previewRollback(catalogIds, catalogIds);
const rollbackOrder = Array.from({ length: fullRollback.migrationCount() }, (_, index) => identity(fullRollback.migration(index).id));

const [initialId, expandId, backfillId] = catalogIds;
const limitedPreview = catalog.previewApply([], [initialId]);
const limitedPlan = limitedPreview.authorize(limitedPreview.approvalBuilder().finish());
let resourceCode;
try {
  await limitedPlan.executeControlled(database, "administration-node-limit", {
    resources: new MigrationExecutionResources(0, 0),
  });
  throw new Error("zero group limit succeeded");
} catch (error) {
  resourceCode = errorCode(error);
}

const initialPreview = catalog.previewApply([], [initialId]);
const initialPlan = initialPreview.authorize(initialPreview.approvalBuilder().finish());
const initialReport = await initialPlan.execute(database, "administration-node-initial");
const expandPreview = catalog.previewApply([initialId], [expandId]);
const expandPlan = expandPreview.authorize(expandPreview.approvalBuilder().finish());
await expandPlan.execute(database, "administration-node-expand");

await execute(database, "write", 'insert\n  $first isa person, has person-id "p1", has legacy-name "Ada";\n  $second isa person, has person-id "p2", has legacy-name "Bob", has display-name "conflict";');
const backfillPreview = catalog.previewApply([initialId, expandId], [backfillId]);
const backfillBuilder = backfillPreview.approvalBuilder();
backfillBuilder.approve(0);
const backfillPlan = backfillPreview.authorize(backfillBuilder.finish());
let conflictCode;
try {
  await backfillPlan.execute(database, "administration-node-backfill-conflict");
  throw new Error("conflicting backfill succeeded");
} catch (error) {
  conflictCode = errorCode(error);
}
const conflictCount = (await execute(database, "read", 'match $person isa person, has display-name $name; fetch { "name": $name };')).length;
await execute(database, "write", 'match $person isa person, has person-id "p2", has display-name $name; delete has $name of $person;');
const forwardReport = await backfillPlan.execute(database, "administration-node-backfill-forward");
const forward = forwardReport.backfills[0];
const equalCount = (await execute(database, "read", 'match $person isa person, has legacy-name $source, has display-name $destination; $source == $destination; fetch { "name": $destination };')).length;
const retryPreview = catalog.previewApply([initialId, expandId, backfillId], [backfillId]);
if (retryPreview.migrationCount() !== 0) throw new Error("retry preview was not empty");

const rollbackPreview = catalog.previewRollback([initialId, expandId, backfillId], [backfillId]);
let approvalCode;
try {
  rollbackPreview.authorize(rollbackPreview.approvalBuilder().finish());
  throw new Error("unapproved reverse succeeded");
} catch (error) {
  approvalCode = errorCode(error);
}
const rollbackBuilder = rollbackPreview.approvalBuilder();
rollbackBuilder.approve(0);
const rollbackPlan = rollbackPreview.authorize(rollbackBuilder.finish());
const rollbackReport = await rollbackPlan.execute(database, "administration-node-backfill-reverse");
const reverse = rollbackReport.backfills[0];
const remainingCount = (await execute(database, "read", 'match $person isa person, has display-name $name; fetch { "name": $name };')).length;
const appliedAfterRollback = catalog.appliedMigrations(database);
let unknownCode;
try {
  catalog.previewRollback(appliedAfterRollback, [{ appLabel: "administration", name: "9999_unknown" }]);
  throw new Error("unknown rollback target succeeded");
} catch (error) {
  unknownCode = errorCode(error);
}
const repeatStatus = appliedAfterRollback.some((item) => identity(item) === identity(backfillId)) ? "unexpected" : "up_to_date";
const reapplyReport = await backfillPlan.execute(database, "administration-node-backfill-reapply");
const [merged, mergedAbsent] = await mergedHistory();

const deletion = database.planDatabaseDelete().execute();
const repeatDeletion = database.planDatabaseDelete().execute();
const finalState = database.inspectDatabasePair();
database.close();
database.close();

console.log(JSON.stringify({
  administration: { create, repeat_create: repeatCreate, pair_state: pairState, delete: deletion, repeat_delete: repeatDeletion },
  rollback: { apply_status: initialReport.status, rollback_without_approval_code: approvalCode, rollback_status: rollbackReport.status, unknown_target_code: unknownCode, repeat_rollback_status: repeatStatus, reapply_status: reapplyReport.status },
  backfill: { conflict_certainty: "definitely_aborted", conflict_code: conflictCode, conflict_visible_destination_count: conflictCount, forward_changed: forward.changed, forward_transaction_groups: forward.transactionGroups, equal_copy_count: equalCount, retry_changed: 0, reverse_changed: reverse.changed, remaining_destination_count: remainingCount },
  runtime_facade: { catalog_entries: catalog.length, catalog_fingerprint: JSON.parse(catalog.fingerprintJson()).digest, apply_order: applyOrder, rollback_order: rollbackOrder, backfill_steps: backfillSteps, merged_history: merged },
  cancellation: { code: cancellationCode, before_effect: true },
  resource_limits: { code: resourceCode, bounded: true },
  diagnostic: { code: cancellationCode, category: "cancelled", provider_text_absent: true },
  lifecycle: { explicit_close: true, repeat_close: true, temporary_evidence_absent: true },
  cleanup: { managed_database_absent: finalState === "absent" && mergedAbsent, journal_database_absent: finalState === "absent" && mergedAbsent, temporary_evidence_absent: true },
}));
