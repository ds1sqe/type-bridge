/** Generated-only package root for @type-bridge/node. */
/// <reference types="node" preserve="true" />
export { Iid, RawTransaction, RawQueryError, TypeBridgeError, CommitRejected, CommitConflict, CommitOutcomeUnknown, type RawValue, setDebugListener, debug, type DebugEvent, MigrationApprovalBuilder, MigrationApprovalSet, MigrationCancellation, MigrationCatalog, MigrationTransaction, MigrationExecutionResources, MigrationPlan, MigrationPreview, PlanAuthority, Database, ensureDatabase, openMigrationCatalog, type ExecutionProgramExplanation, type ExplainedJson, type ExplainedLint, type ExplainedStep, type PlanExplanation, type StatementCountRange, } from "./index.js";
export type { TimeoutMilliseconds, Failure, EnsureDatabaseOptions, ErrorCategory, ErrorCode, ErrorDetail, ErrorPathSegment, DatabaseConnectOptions, TransactionType, } from "./index.js";
export { collect, count, cross, max, mean, median, min, optional, plan, reachable, select, std, sum, } from "./steps.js";
export type { Agg, Binding, Collected, Explanation, Expr, Field, Grouped, InsertedRows, Key, Kind, Many, Model, One, Opt, Optional, Plan, Pred, ReadRows, Results, Role, RoleRef, Rows, SortKey, Stage, Staged, Thing, Tx, WriteRecord, } from "./steps.js";
export { ProxyConnection, QueryCancellation, QueryExecutionResourceLimits, QueryLimits, } from "./runtime-projection.js";
export type { ProxyConnectionOptions, ProxyTlsMode, QueryExecutionResourceLimitOptions, QueryLimitName, QueryLimitOverrides, } from "./runtime-projection.js";
