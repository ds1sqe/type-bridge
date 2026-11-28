/// <reference types="node" preserve="true" />
export type { TimeoutMilliseconds } from "./timeouts.js";
import { fireSteps, type Kind as StepKind, type Plan as StepPlan, type Results as StepResults, type Staged as StepStaged, type Tx as StepTx } from "./steps.js";
import { normalizeTimeoutMilliseconds, type TimeoutMilliseconds } from "./timeouts.js";
import { RawTransaction, type RawValue } from "./raw-query.js";
import {
  createRustDatabaseFromNative,
  PlanAuthority,
  type NativeDatabase,
  type NativeTransactionContext,
  type Database,
  type TransactionContext,
  type MigrationTransaction,
} from "./index.js";
import { loadNative } from "./native.js";
import type { ExecutionProgramExplanation } from "./plan.js";
import type {
  NativeMatchExplainTarget,
  NativePlan,
  NativePendingPlanAnswer,
  NativeStagedTransaction,
  NativeProxyConnection,
  NativeQueryCancellation,
  NativeQueryExecutionResources,
  NativeQueryLimits,
} from "./native.js";
import { ownedByteSnapshot } from "./owned-bytes.js";
import {
  StagedTransaction,
  type StagedTransactionKind,
} from "./staged-transaction.js";
import {
  planAuthorityHandle,
  planNativeCall,
  planNativePromise,
  registerPlanAuthorityHandle,
} from "./plan-internals.js";
import {
  isRegisteredConnection,
  rustDatabaseHandle,
  rustTransactionHandle,
} from "./runtime-handles.js";

type NativeModule = ReturnType<typeof loadNative>;
type NativeRuntimeProjection = InstanceType<NativeModule["NodeRuntimeProjection"]>;
export type RuntimeProjectionMatchSession = ReturnType<
  NativeRuntimeProjection["matchSessionWithResources"]
>;
export type RuntimeProjectionMatchBinding = ReturnType<RuntimeProjectionMatchSession["exact"]>;
export type RuntimeProjectionMatchFunction = ReturnType<RuntimeProjectionMatchSession["functionById"]>;
export type RuntimeProjectionMatchFunctionValue = ReturnType<RuntimeProjectionMatchSession["functionValueJson"]>;
export type RuntimeProjectionMatchFunctionArgument = ReturnType<RuntimeProjectionMatchBinding["functionArgument"]>;
export type RuntimeProjectionMatchFunctionCall = ReturnType<RuntimeProjectionMatchFunction["call"]>;
export type RuntimeProjectionMatchField = ReturnType<RuntimeProjectionMatchBinding["field"]>;
export type RuntimeProjectionMatchPredicate = ReturnType<RuntimeProjectionMatchField["compareValueJson"]>;
export type RuntimeProjectionMatchOrder = ReturnType<RuntimeProjectionMatchField["order"]>;
export type RuntimeProjectionMatchSelection = ReturnType<RuntimeProjectionMatchBinding["one"]>;
export type RuntimeProjectionMatchShape = ReturnType<RuntimeProjectionMatchSession["positional"]>;
export type RuntimeProjectionMatchQuery = ReturnType<RuntimeProjectionMatchSession["query"]>;
export type RuntimeProjectionMatchResult = Awaited<
  ReturnType<RuntimeProjectionMatchQuery["executeFetchRowsOwned"]>
>;
export type RuntimeProjectionMatchThing = ReturnType<RuntimeProjectionMatchResult["slotThing"]>;
export type RuntimeProjectionReduction =
  | "count"
  | "sum"
  | "min"
  | "max"
  | "mean"
  | "median"
  | "std";
type RuntimeProjectionRemoteContext = ReturnType<NativeModule["planRemoteModelContextWithResources"]>;
type RuntimeProjectionRemotePending = ReturnType<NativeModule["planPrepareRemoteModelRows"]>;

export type RuntimeProjectionConnection = Database | TransactionContext | MigrationTransaction | ProxyConnection;

const proxyConnectionHandles = new WeakMap<ProxyConnection, NativeProxyConnection>();

export interface RuntimeProjectionBinding {
  readonly typeKey: string;
  readonly targetName: string;
  readonly create: boolean;
  readonly reference: boolean;
}

export interface RuntimeProjectionInstall {
  readonly schemaAuthorityJson?: string;
  readonly projectionJson: string;
  readonly semanticFingerprintJson: string;
  readonly projectionFingerprintJson: string;
  readonly bindings: readonly RuntimeProjectionBinding[];
  /**
   * @internal Generated-package-only authority installed exactly once.
   * Manual callbacks, global or prototype mutation, and provider re-entry are
   * unsupported and outside the runtime projection contract.
   */
  readonly projectedBatchMaterializer?: NativeProjectedBatchMaterializer;
  /** @internal Restrict an ordinary package's batch mapper to plan results. */
  readonly planResultsOnly?: boolean;
}

export interface GeneratedSchemaAuthorityInstall {
  readonly schemaAuthorityJson: string;
  readonly semanticFingerprintJson: string;
}

/**
 * The answer policy shared by direct and remote queries. An omitted
 * dimension takes the core default; a given one may tighten or raise it.
 */
export interface QueryExecutionResourceLimitOptions {
  /** Collect a diagnostic timeline without a tracing subscriber. Defaults to false. */
  readonly collectPhaseTimestamps?: boolean;
  readonly timeoutMilliseconds?: TimeoutMilliseconds;
  readonly items?: bigint;
  readonly bytes?: bigint;
  readonly graphNodes?: bigint;
  readonly attributeValues?: bigint;
  readonly collectionMembers?: bigint;
  readonly rolePlayers?: bigint;
  readonly statements?: bigint;
}

/** The answer policy, validated by the Rust semantic engine: a value past a supported maximum is refused. */
export class QueryExecutionResourceLimits {
  readonly #native: NativeQueryExecutionResources;

  constructor(options: QueryExecutionResourceLimitOptions = {}) {
    const native = loadNative();
    this.#native = planNativeCall(() => new native.NodeQueryExecutionResources(
      normalizeTimeoutMilliseconds(options.timeoutMilliseconds),
      options.items,
      options.bytes,
      options.graphNodes,
      options.attributeValues,
      options.collectionMembers,
      options.rolePlayers,
      options.statements,
      options.collectPhaseTimestamps,
    ));
    Object.freeze(this);
  }

  get collectPhaseTimestamps(): boolean { return this.#native.collectPhaseTimestamps; }
  get timeoutMilliseconds(): bigint { return this.#native.timeoutMilliseconds; }
  get items(): bigint { return this.#native.items; }
  get bytes(): bigint { return this.#native.bytes; }
  get graphNodes(): bigint { return this.#native.graphNodes; }
  get attributeValues(): bigint { return this.#native.attributeValues; }
  get collectionMembers(): bigint { return this.#native.collectionMembers; }
  get rolePlayers(): bigint { return this.#native.rolePlayers; }
  get statements(): bigint | undefined { return this.#native.statements ?? undefined; }

  /** @internal Exact native policy owner. */
  nativeHandle(): NativeQueryExecutionResources { return this.#native; }
}

/** Stable names of the query limits a session can override. */
export type QueryLimitName =
  | "canonical_bytes"
  | "canonical_depth"
  | "canonical_collection_len"
  | "canonical_string_bytes"
  | "selected_slots"
  | "bindings"
  | "predicate_nodes"
  | "predicate_depth"
  | "boolean_terms"
  | "allowed_cross_joins"
  | "order_terms"
  | "collection_order_terms"
  | "input_rows"
  | "input_bytes"
  | "output_name_bytes"
  | "semantic_id_bytes"
  | "diagnostic_bytes"
  | "remote_request_bytes";

/** Overrides of the canonical query limits, keyed by stable limit name. */
export type QueryLimitOverrides = Readonly<Partial<Record<QueryLimitName, bigint>>>;

/**
 * Query limits one generated session validates, encodes, and executes under.
 *
 * Rust admits the overrides: an unknown name or an unsupported value throws
 * here, before any session exists. A limit left out keeps its default.
 */
export class QueryLimits {
  readonly #native: NativeQueryLimits;

  constructor(overrides: QueryLimitOverrides = {}) {
    const entries = Object.entries(overrides) as [string, bigint][];
    this.#native = new (loadNative().NodeQueryLimits)(
      entries.map(([name]) => name),
      entries.map(([, value]) => value),
    );
    Object.freeze(this);
  }

  /** Stable names of every query limit. */
  names(): readonly string[] { return this.#native.names(); }

  /** Effective value of one named limit. */
  get(name: QueryLimitName): bigint { return planNativeCall(() => this.#native.get(name)); }

  /** @internal Exact native limits owner. */
  nativeHandle(): NativeQueryLimits { return this.#native; }
}

/** Caller-owned cooperative cancellation for one or more query sessions. */
export class QueryCancellation {
  readonly #native: NativeQueryCancellation;
  readonly #cancelled: Promise<void>;
  readonly #listeners = new Set<() => void>();
  readonly #resolveCancelled: () => void;

  constructor() {
    this.#native = new (loadNative().NodeQueryCancellation)();
    let resolveCancelled: (() => void) | undefined;
    this.#cancelled = new Promise((resolve) => {
      resolveCancelled = resolve;
    });
    this.#resolveCancelled = () => resolveCancelled?.();
    Object.freeze(this);
  }

  cancel(): void {
    const notify = !this.#native.isCancelled;
    this.#native.cancel();
    if (!notify) {
      return;
    }
    this.#resolveCancelled();
    for (const listener of this.#listeners) {
      listener();
    }
    this.#listeners.clear();
  }
  get isCancelled(): boolean { return this.#native.isCancelled; }

  /** @internal Exact native cancellation owner. */
  nativeHandle(): NativeQueryCancellation { return this.#native; }

  /** @internal Resolve when caller-owned cancellation is first requested. */
  cancelled(): Promise<void> {
    return this.isCancelled ? Promise.resolve() : this.#cancelled;
  }

  /** @internal Attach an abort side effect without exposing mutable native state. */
  onCancelled(listener: () => void): () => void {
    if (this.isCancelled) {
      listener();
      return () => {};
    }
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }
}

/** One caller-owned request/response exchange. No retry is performed. */
export type RuntimeProjectionRemoteExchange = (
  request: Uint8Array,
  signal?: AbortSignal,
) => Promise<Uint8Array>;

/** Opaque verified remote terminal executor for one generated package. */
export type RuntimeProjectionQueryResult = RuntimeProjectionMatchResult | NativePendingPlanAnswer;

export interface RuntimeProjectionRemote<Result = RuntimeProjectionMatchResult> {
  rows(
    query: RuntimeProjectionMatchQuery,
    orders: RuntimeProjectionMatchOrder[],
    offset: bigint,
    limit: bigint,
    cardinality: "exactly_one" | "bounded_many",
  ): Promise<Result>;
  page(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    orders: RuntimeProjectionMatchOrder[],
    offset: bigint,
    limit: bigint,
    includeTotal: boolean,
  ): Promise<Result>;
  count(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
  ): Promise<Result>;
  exists(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
  ): Promise<Result>;
  reduce(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    group: RuntimeProjectionMatchBinding | null,
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<Result>;
  reduceByField(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    group: RuntimeProjectionMatchField,
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<Result>;
  reduceByFields(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    groups: RuntimeProjectionMatchField[],
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<Result>;
  /** @internal The same terminals, explained on this executor's target. */
  explainer(): RuntimeProjectionExplainer;
}

/**
 * @internal The terminals of {@link RuntimeProjectionRemote}, explained on
 * the target that executor runs them on. Synchronous; no provider I/O.
 */
class RuntimeProjectionExplainer {
  readonly #native: NativeModule;
  readonly #target: NativeMatchExplainTarget;

  constructor(native: NativeModule, target: NativeMatchExplainTarget) {
    this.#native = native;
    this.#target = target;
    Object.freeze(this);
  }

  rows(
    query: RuntimeProjectionMatchQuery,
    orders: RuntimeProjectionMatchOrder[],
    offset: bigint,
    limit: bigint,
    cardinality: "exactly_one" | "bounded_many",
  ): ExecutionProgramExplanation {
    return this.#explain(() =>
      this.#native.planExplainModelRows(query, this.#target, orders, offset, limit, cardinality),
    );
  }
  page(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    orders: RuntimeProjectionMatchOrder[],
    offset: bigint,
    limit: bigint,
    includeTotal: boolean,
  ): ExecutionProgramExplanation {
    return this.#explain(() =>
      this.#native.planExplainModelPage(query, this.#target, root, orders, offset, limit, includeTotal),
    );
  }
  count(query: RuntimeProjectionMatchQuery, root: RuntimeProjectionMatchBinding): ExecutionProgramExplanation {
    return this.#explain(() => this.#native.planExplainModelCount(query, this.#target, root));
  }
  exists(query: RuntimeProjectionMatchQuery, root: RuntimeProjectionMatchBinding): ExecutionProgramExplanation {
    return this.#explain(() => this.#native.planExplainModelExists(query, this.#target, root));
  }
  reduce(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    group: RuntimeProjectionMatchBinding | null,
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): ExecutionProgramExplanation {
    return this.#explain(() =>
      this.#native.planExplainModelReduce(query, this.#target, root, group, reducers, inputs),
    );
  }
  reduceByField(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    group: RuntimeProjectionMatchField,
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): ExecutionProgramExplanation {
    return this.#explain(() =>
      this.#native.planExplainModelReduceByField(query, this.#target, root, group, reducers, inputs),
    );
  }
  reduceByFields(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    groups: RuntimeProjectionMatchField[],
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): ExecutionProgramExplanation {
    return this.#explain(() =>
      this.#native.planExplainModelReduceByFields(query, this.#target, root, groups, reducers, inputs),
    );
  }

  #explain(call: () => string): ExecutionProgramExplanation {
    return planNativeCall(() => JSON.parse(call()) as ExecutionProgramExplanation);
  }
}

// Type-only: generated runtimes obtain explainers from their executor.
export type { RuntimeProjectionExplainer };

declare const nativeProjectedFacadeProof: unique symbol;

/** @internal Opaque non-serializable proof retained only by generated successor facades. */
export interface NativeProjectedFacadeProof {
  readonly [nativeProjectedFacadeProof]: never;
}

/** @internal Private wire plus exact root and role-player proofs. */
export interface NativeProjectedValueEnvelope {
  readonly deleted: boolean;
  readonly json: string;
  rootProof(): NativeProjectedFacadeProof;
  roleProof(roleName: string, playerIndex: number): NativeProjectedFacadeProof;
}

/** @internal Cells and row order issued by the core authored-result proof. */
export interface NativeAuthoredPlanCell {
  readonly model?: NativeProjectedValueEnvelope | null;
  readonly scalar?: string | null;
}
/** @internal Exactly one committed authored projection shape. */
export interface NativeAuthoredPlanResult {
  readonly models?: readonly NativeProjectedValueEnvelope[] | null;
  readonly rows?: readonly (readonly NativeAuthoredPlanCell[])[] | null;
}

type NativeProjectedBatchMaterializer = (
  typeKey: string,
  ordinal: number,
  json: string,
  authority: NativeProjectedBatchAuthority,
) => object;

declare const nativeProjectedBatchAuthority: unique symbol;

/** @internal One opaque pending/active authority shared by a projected batch. */
interface NativeProjectedBatchAuthority {
  readonly [nativeProjectedBatchAuthority]: never;
}

/** @internal Read the core snapshot flag while the generated mapper publishes a row. */
export function projectedBatchDeleted(authority: NativeProjectedBatchAuthority, ordinal: number, roleName?: string, playerIndex?: number): boolean {
  return planNativeCall(() => loadNative().projectedBatchDeleted(authority, ordinal, roleName, playerIndex));
}

/** @internal Exact root selector backed by one batch publication authority. */
interface NativeProjectedBatchRootProof {
  readonly kind: "root";
  readonly authority: NativeProjectedBatchAuthority;
  readonly row: number;
}

/** @internal Exact role-player selector backed by one batch publication authority. */
interface NativeProjectedBatchRoleProof {
  readonly kind: "role";
  readonly authority: NativeProjectedBatchAuthority;
  readonly row: number;
  readonly roleName: string;
  readonly playerIndex: number;
}

/** @internal Proof input accepted from a single envelope or a batch selector. */
type NativeProjectedInputProof =
  | NativeProjectedFacadeProof
  | NativeProjectedBatchRootProof
  | NativeProjectedBatchRoleProof;

interface NativeProjectedCreateBatchRow {
  readonly instanceJson: string;
  readonly proofs: readonly (NativeProjectedInputProof | null)[];
}

interface NativeProjectedUpdateBatchRow extends NativeProjectedCreateBatchRow {
  readonly iid: string;
}

/** Complete hydrated roots from a single-input manager write, in answer order. */
export interface WriteResult<T> {
  readonly count: number;
  readonly items: readonly T[];
  readonly item: T | null;
}

/** Complete batch roots with their original input row indexes. */
export interface BatchWriteResult<T> {
  readonly count: number;
  readonly items: readonly T[];
  readonly inputIndexes: readonly number[];
}

/** Build the public write result from all roots already returned by the engine. */
export function writeResult<T>(items: readonly T[]): WriteResult<T> {
  const retained = Object.freeze(items);
  return Object.freeze({ count: retained.length, items: retained, item: retained.length === 1 ? retained[0]! : null });
}

export interface NativeProjectedManager {
  insertProjected<Complete>(
    instanceJson: string,
    proofs: (NativeProjectedInputProof | null)[],
  ): WriteResult<Complete>;
  insertManyProjected<Complete>(
    rowCount: number,
    rowAt: (ordinal: number) => NativeProjectedCreateBatchRow,
  ): BatchWriteResult<Complete>;
  putProjected<Complete>(
    instanceJson: string,
    proofs: (NativeProjectedInputProof | null)[],
  ): WriteResult<Complete>;
  putManyProjected<Complete>(
    rowCount: number,
    rowAt: (ordinal: number) => NativeProjectedCreateBatchRow,
  ): BatchWriteResult<Complete>;
  updateProjected<Complete>(
    iid: string,
    instanceJson: string,
    proofs: (NativeProjectedInputProof | null)[],
  ): WriteResult<Complete>;
  updateManyProjected<Complete>(
    rowCount: number,
    rowAt: (ordinal: number) => NativeProjectedUpdateBatchRow,
  ): BatchWriteResult<Complete>;
  deleteByIid(iid: string): void;
  deleteByIidReturning<Complete>(iid: string): WriteResult<Complete>;
  deleteManyReturning<Complete>(iids: string[]): BatchWriteResult<Complete>;
  deleteManyProjected(
    rowCount: number,
    rowAt: (ordinal: number) => string,
  ): void;
  managerFilter(): NativeProjectedManagerFilter;
  filterEntriesJson(filtersJson: string): NativeProjectedManager;
  getByIidProjected(iid: string): NativeProjectedValueEnvelope | null;
  allProjected(): readonly NativeProjectedValueEnvelope[];
  firstProjected(): NativeProjectedValueEnvelope | null;
  allJson(): string;
  firstJson(): string;
  count(): bigint;
  exists(): boolean;
  explainSingleWriteProjected(
    operation: "insert" | "put",
    instanceJson: string,
    proofs: (NativeProjectedInputProof | null)[],
  ): string;
  explainUpdateProjected(
    iid: string,
    instanceJson: string,
    proofs: (NativeProjectedInputProof | null)[],
  ): string;
  explainWriteManyProjected(
    operation: "insert" | "put",
    rowCount: number,
    rowAt: (ordinal: number) => NativeProjectedCreateBatchRow,
  ): string;
  explainWriteManyProjected(
    operation: "update",
    rowCount: number,
    rowAt: (ordinal: number) => NativeProjectedUpdateBatchRow,
  ): string;
  explainDeleteManyProjected(rowCount: number, rowAt: (ordinal: number) => string): string;
  explainDeleteReturning(iids: string[]): string;
  explainDeleteByIid(iid: string): string;
  explainGetByIid(iid: string): string;
  explainRead(terminal: "all" | "first" | "count" | "exists"): string;
}

/** @internal Immutable common field-token filter for ordered generated managers. */
export interface NativeProjectedManagerFilter {
  andProjected(
    fieldOwnerTypeKey: string,
    fieldAttributeKey: string,
    comparison: "eq" | "ne" | "lt" | "le" | "gt" | "ge",
    valueJson: string,
  ): NativeProjectedManagerFilter;
  rejectForeignFieldToken(): never;
  allProjected(): readonly NativeProjectedValueEnvelope[];
  firstProjected(): NativeProjectedValueEnvelope | null;
  count(): bigint;
  exists(): boolean;
  delete(): void;
  updateProjected<Complete>(
    instanceJson: string,
    proofs: (NativeProjectedInputProof | null)[],
  ): WriteResult<Complete>;
  explainRead(terminal: "all" | "first" | "count" | "exists"): string;
  explainDelete(): string;
  explainUpdateProjected(
    instanceJson: string,
    proofs: (NativeProjectedInputProof | null)[],
  ): string;
}

/** @internal The error for a table code, for generated packages to throw. */
export { tableError } from "./errors.js";

/** @internal Preserve structured SDK diagnostics from generated-manager N-API calls. */
export function projectedManagerNativeCall<Result>(operation: () => Result): Result {
  return planNativeCall(operation);
}

export interface NativeProjectionHandle {
  connectDirect(
    endpoint: string,
    database: string,
    username: string,
    password: string,
    httpPort: number,
    tlsMode: string,
    tlsRootCa?: string,
    connectionLimits?: NativeQueryExecutionResources,
    answerLimits?: NativeQueryExecutionResources,
    cancellation?: NativeQueryCancellation,
    queryLimits?: NativeQueryLimits,
  ): NativeDatabase;
  managerForProxy(typeKey: string, connection: NativeProxyConnection): NativeProjectedManager;
  managerForDatabase(typeKey: string, database: NativeDatabase): NativeProjectedManager;
  managerForTransaction(typeKey: string, transaction: NativeTransactionContext): NativeProjectedManager;
  matchSessionWithResources(
    resources: NativeQueryExecutionResources,
    cancellation: NativeQueryCancellation,
    queryLimits?: NativeQueryLimits | null,
  ): RuntimeProjectionMatchSession;
  matchModelType(typeKey: string): string;
  validateAttributeValueJson(typeKey: string, valueJson: string): string;
  validateHydratedAttributeValueJson(typeKey: string, valueJson: string): void;
  validateFieldValueJson(typeKey: string, fieldName: string, valueJson: string): void;
  validateMemberCardinality(typeKey: string, memberName: string, count: number): void;
  validateCreateJson(typeKey: string, valueJson: string): void;
  encodeAttributeJson(typeKey: string, valueJson: string): Uint8Array;
  decodeAttributeJson(typeKey: string, bytes: Uint8Array): string;
  encodeCreateJson(typeKey: string, valueJson: string): Uint8Array;
  decodeCreateJson(typeKey: string, bytes: Uint8Array): string;
  encodeReferenceJson(typeKey: string, valueJson: string): Uint8Array;
  decodeReferenceJson(typeKey: string, bytes: Uint8Array): string;
  encodeSnapshotJson(typeKey: string, valueJson: string): Uint8Array;
  decodeSnapshotJson(typeKey: string, bytes: Uint8Array): string;
  detachedSnapshotProof(): NativeProjectedFacadeProof;
  encodeStructJson(typeKey: string, valueJson: string): Uint8Array;
  decodeStructJson(typeKey: string, bytes: Uint8Array): string;
  encodeArchive(records: readonly Uint8Array[]): Uint8Array;
  decodeArchive(bytes: Uint8Array): Uint8Array[];
  encodeArchiveControlled(
    records: readonly Uint8Array[],
    cancellation?: NativeQueryCancellation,
    timeoutMilliseconds?: bigint,
    maxInputBytes?: number,
    maxOutputBytes?: number,
    maxDepth?: number,
    maxRecords?: number,
    maxMembers?: number,
  ): Uint8Array;
  decodeArchiveControlled(
    bytes: Uint8Array,
    cancellation?: NativeQueryCancellation,
    timeoutMilliseconds?: bigint,
    maxInputBytes?: number,
    maxOutputBytes?: number,
    maxDepth?: number,
    maxRecords?: number,
    maxMembers?: number,
  ): Uint8Array[];
  encodeRecordJsonControlled(
    recordKind: string,
    typeKey: string,
    valueJson: string,
    cancellation?: NativeQueryCancellation,
    timeoutMilliseconds?: bigint,
    maxInputBytes?: number,
    maxOutputBytes?: number,
    maxDepth?: number,
    maxMembers?: number,
  ): Uint8Array;
  decodeRecordJsonControlled(
    recordKind: string,
    typeKey: string,
    bytes: Uint8Array,
    cancellation?: NativeQueryCancellation,
    timeoutMilliseconds?: bigint,
    maxInputBytes?: number,
    maxOutputBytes?: number,
    maxDepth?: number,
    maxMembers?: number,
  ): string;
  validateThingJson(typeKey: string, valueJson: string): void;
  rejectGeneratedTokenPackageMismatch(pathJson: string): void;
  revalidateMatchDiagnostic(diagnostic: string): string;
  materializeMatchThingJson(thing: RuntimeProjectionMatchThing): string;
  materializePlanDocuments(plan: NativePlan, answerJson: string, declaredId: string): unknown[];
  materializeMatchThingProjected(
    thing: RuntimeProjectionMatchThing,
  ): NativeProjectedValueEnvelope;
}

/** Tighten-only controls for canonical record/archive work. */
export interface CanonicalCodecOptions {
  readonly cancellation?: QueryCancellation;
  readonly timeoutMilliseconds?: TimeoutMilliseconds;
  readonly maxInputBytes?: number;
  readonly maxOutputBytes?: number;
  readonly maxDepth?: number;
  readonly maxRecords?: number;
  readonly maxMembers?: number;
}

/** A verified native projection scoped to one generated package instance. */
export class InstalledRuntimeProjection {
  readonly #native: NativeProjectionHandle;

  constructor(native: NativeProjectionHandle) {
    this.#native = native;
    Object.freeze(this);
  }

  /** @internal Retain this installed package while compiling an authored result. */
  nativeHandle(): NativeProjectionHandle { return this.#native; }

  /** @internal Open through this installed generated package's authority. */
  connectDirect(input: {
    endpoint: string;
    database: string;
    username: string;
    password: string;
    httpPort: number;
    tlsMode: "disabled" | "native_roots" | "custom_root";
    tlsRootCa?: string;
    connectionLimits?: QueryExecutionResourceLimits;
    answerLimits?: QueryExecutionResourceLimits;
    cancellation?: QueryCancellation;
    queryLimits?: QueryLimits;
  }): Database {
    return createRustDatabaseFromNative(planNativeCall(() => this.#native.connectDirect(
      input.endpoint,
      input.database,
      input.username,
      input.password,
      input.httpPort,
      input.tlsMode,
      input.tlsRootCa,
      input.connectionLimits?.nativeHandle(),
      input.answerLimits?.nativeHandle(),
      input.cancellation?.nativeHandle(),
      input.queryLimits?.nativeHandle(),
    )));
  }

  /** @internal Bind one generated token without exposing its native handle. */
  manager(typeKey: string, connection: RuntimeProjectionConnection): NativeProjectedManager {
    const proxy = proxyConnectionHandles.get(connection as ProxyConnection);
    if (proxy !== undefined) {
      return planNativeCall(() => this.#native.managerForProxy(typeKey, proxy));
    }
    if (!isRegisteredConnection(connection)) {
      throw new TypeError("projected manager requires a registered Database or TransactionContext");
    }
    const database = rustDatabaseHandle(connection);
    if (database !== undefined) {
      return planNativeCall(() => this.#native.managerForDatabase(typeKey, database));
    }
    const transaction = rustTransactionHandle(connection);
    if (transaction !== undefined) {
      return planNativeCall(() => this.#native.managerForTransaction(typeKey, transaction));
    }
    throw new TypeError("projected manager has no registered native execution handle");
  }

  /** @internal Create an opaque query session from verified projection evidence. */
  matchSession(
    resources?: QueryExecutionResourceLimits,
    cancellation?: QueryCancellation,
    queryLimits?: QueryLimits,
  ): RuntimeProjectionMatchSession {
    resources ??= new QueryExecutionResourceLimits();
    cancellation ??= new QueryCancellation();
    return planNativeCall(() => this.#native.matchSessionWithResources(
      resources.nativeHandle(),
      cancellation.nativeHandle(),
      queryLimits?.nativeHandle() ?? null,
    ));
  }

  /** @internal Resolve one exact generated model token to its provider label. */
  matchModelType(typeKey: string): string {
    return planNativeCall(() => this.#native.matchModelType(typeKey));
  }

  /** @internal Validate one generated attribute scalar against projected constraints. */
  validateAttributeValueJson(typeKey: string, valueJson: string): string {
    return planNativeCall(() => this.#native.validateAttributeValueJson(typeKey, valueJson));
  }

  /** @internal Validate one provider-hydrated attribute scalar. */
  validateHydratedAttributeValueJson(typeKey: string, valueJson: string): void {
    planNativeCall(() => this.#native.validateHydratedAttributeValueJson(typeKey, valueJson));
  }

  /** @internal Validate one generated owned-field scalar against projected constraints. */
  validateFieldValueJson(typeKey: string, fieldName: string, valueJson: string): void {
    planNativeCall(() => this.#native.validateFieldValueJson(typeKey, fieldName, valueJson));
  }

  /** @internal Check one generated create member's value count against its projected cardinality. */
  validateMemberCardinality(typeKey: string, memberName: string, count: number): void {
    planNativeCall(() => this.#native.validateMemberCardinality(typeKey, memberName, count));
  }

  /** @internal Validate one complete generated create payload. */
  validateCreateJson(typeKey: string, valueJson: string): void {
    planNativeCall(() => this.#native.validateCreateJson(typeKey, valueJson));
  }

  /** @internal Encode one exact generated attribute value to canonical bytes. */
  encodeAttributeJson(typeKey: string, valueJson: string): Uint8Array {
    return planNativeCall(() => this.#native.encodeAttributeJson(typeKey, valueJson));
  }

  /** @internal Decode canonical attribute bytes through exact package authority. */
  decodeAttributeJson(typeKey: string, bytes: Uint8Array): string {
    return planNativeCall(() => this.#native.decodeAttributeJson(typeKey, ownedByteSnapshot(bytes, loadNative().MAX_CANONICAL_BYTES)));
  }

  /** @internal Encode one exact generated create value to canonical bytes. */
  encodeCreateJson(typeKey: string, valueJson: string): Uint8Array {
    return planNativeCall(() => this.#native.encodeCreateJson(typeKey, valueJson));
  }

  /** @internal Decode canonical bytes through this package's exact authority. */
  decodeCreateJson(typeKey: string, bytes: Uint8Array): string {
    return planNativeCall(() => this.#native.decodeCreateJson(typeKey, ownedByteSnapshot(bytes, loadNative().MAX_CANONICAL_BYTES)));
  }

  /** @internal Encode one exact generated detached reference. */
  encodeReferenceJson(typeKey: string, valueJson: string): Uint8Array {
    return planNativeCall(() => this.#native.encodeReferenceJson(typeKey, valueJson));
  }

  /** @internal Decode one exact generated detached reference. */
  decodeReferenceJson(typeKey: string, bytes: Uint8Array): string {
    return planNativeCall(() => this.#native.decodeReferenceJson(typeKey, ownedByteSnapshot(bytes, loadNative().MAX_CANONICAL_BYTES)));
  }

  /** @internal Encode one exact generated detached snapshot. */
  encodeSnapshotJson(typeKey: string, valueJson: string): Uint8Array {
    return planNativeCall(() => this.#native.encodeSnapshotJson(typeKey, valueJson));
  }

  /** @internal Decode one exact generated detached snapshot. */
  decodeSnapshotJson(typeKey: string, bytes: Uint8Array): string {
    return planNativeCall(() => this.#native.decodeSnapshotJson(typeKey, ownedByteSnapshot(bytes, loadNative().MAX_CANONICAL_BYTES)));
  }

  /** @internal Return an opaque mutation fence for one decoded snapshot facade. */
  detachedSnapshotProof(): NativeProjectedFacadeProof {
    return planNativeCall(() => this.#native.detachedSnapshotProof());
  }

  /** @internal Encode one exact generated struct. */
  encodeStructJson(typeKey: string, valueJson: string): Uint8Array {
    return planNativeCall(() => this.#native.encodeStructJson(typeKey, valueJson));
  }

  /** @internal Decode one exact generated struct. */
  decodeStructJson(typeKey: string, bytes: Uint8Array): string {
    return planNativeCall(() => this.#native.decodeStructJson(typeKey, ownedByteSnapshot(bytes, loadNative().MAX_CANONICAL_BYTES)));
  }

  /** @internal Compose verified canonical records into one archive. */
  encodeArchive(records: readonly Uint8Array[]): Uint8Array {
    return planNativeCall(() => this.#native.encodeArchive(records.map(bytes => ownedByteSnapshot(bytes, loadNative().MAX_CANONICAL_BYTES))));
  }

  /** @internal Split and verify one canonical archive. */
  decodeArchive(bytes: Uint8Array): readonly Uint8Array[] {
    return Object.freeze(planNativeCall(() => this.#native.decodeArchive(ownedByteSnapshot(bytes, loadNative().MAX_REMOTE_ENVELOPE_BYTES))));
  }

  /** @internal Compose records with cancellation, deadline, and resource limits. */
  encodeArchiveControlled(
    records: readonly Uint8Array[],
    options: CanonicalCodecOptions = {},
  ): Uint8Array {
    return planNativeCall(() => this.#native.encodeArchiveControlled(
      records.map(bytes => ownedByteSnapshot(bytes, loadNative().MAX_CANONICAL_BYTES)),
      options.cancellation?.nativeHandle(),
      normalizeTimeoutMilliseconds(options.timeoutMilliseconds),
      options.maxInputBytes,
      options.maxOutputBytes,
      options.maxDepth,
      options.maxRecords,
      options.maxMembers,
    ));
  }

  /** @internal Split records with cancellation, deadline, and resource limits. */
  decodeArchiveControlled(
    bytes: Uint8Array,
    options: CanonicalCodecOptions = {},
  ): readonly Uint8Array[] {
    return Object.freeze(planNativeCall(() => this.#native.decodeArchiveControlled(
      ownedByteSnapshot(bytes, loadNative().MAX_REMOTE_ENVELOPE_BYTES),
      options.cancellation?.nativeHandle(),
      normalizeTimeoutMilliseconds(options.timeoutMilliseconds),
      options.maxInputBytes,
      options.maxOutputBytes,
      options.maxDepth,
      options.maxRecords,
      options.maxMembers,
    )));
  }

  /** @internal Encode one exact nominal record under managed controls. */
  encodeRecordJsonControlled(
    recordKind: "attribute" | "create" | "reference" | "snapshot" | "struct",
    typeKey: string,
    valueJson: string,
    options: CanonicalCodecOptions = {},
  ): Uint8Array {
    return planNativeCall(() => this.#native.encodeRecordJsonControlled(
      recordKind,
      typeKey,
      valueJson,
      options.cancellation?.nativeHandle(),
      normalizeTimeoutMilliseconds(options.timeoutMilliseconds),
      options.maxInputBytes,
      options.maxOutputBytes,
      options.maxDepth,
      options.maxMembers,
    ));
  }

  /** @internal Decode one exact nominal record under managed controls. */
  decodeRecordJsonControlled(
    recordKind: "attribute" | "create" | "reference" | "snapshot" | "struct",
    typeKey: string,
    bytes: Uint8Array,
    options: CanonicalCodecOptions = {},
  ): string {
    return planNativeCall(() => this.#native.decodeRecordJsonControlled(
      recordKind,
      typeKey,
      ownedByteSnapshot(bytes, loadNative().MAX_CANONICAL_BYTES),
      options.cancellation?.nativeHandle(),
      normalizeTimeoutMilliseconds(options.timeoutMilliseconds),
      options.maxInputBytes,
      options.maxOutputBytes,
      options.maxDepth,
      options.maxMembers,
    ));
  }

  /** @internal Validate one complete generated provider result. */
  validateThingJson(typeKey: string, valueJson: string): void {
    planNativeCall(() => this.#native.validateThingJson(typeKey, valueJson));
  }

  /** @internal Surface one exact foreign generated-member package boundary. */
  rejectGeneratedTokenPackageMismatch(pathJson: string): void {
    planNativeCall(() => this.#native.rejectGeneratedTokenPackageMismatch(pathJson));
  }

  /** @internal Reject structural or foreign connection lookalikes. */
  assertConnection(connection: RuntimeProjectionConnection): void {
    if (!proxyConnectionHandles.has(connection as ProxyConnection)
      && !isRegisteredConnection(connection)) {
      throw new TypeError("generated query requires a registered Database or TransactionContext");
    }
  }

  /** @internal Materialize one native-validated thing as projected private JSON. */
  materializeMatchThingJson(thing: RuntimeProjectionMatchThing): string {
    return planNativeCall(() => this.#native.materializeMatchThingJson(thing));
  }

  /** @internal Project validated plan documents through the installed model registry. */
  materializePlanDocuments<Model>(plan: NativePlan, answerJson: string, declaredId: string): Model[] {
    return planNativeCall(() => this.#native.materializePlanDocuments(plan, answerJson, declaredId)) as Model[];
  }

  /** @internal Materialize one successor query thing with its exact opaque proof. */
  materializeMatchThingProjected(
    thing: RuntimeProjectionMatchThing,
  ): NativeProjectedValueEnvelope {
    return planNativeCall(() => this.#native.materializeMatchThingProjected(thing));
  }

  /**
   * @internal Bind one registered `Database` (owned) or transaction
   * (borrowed) as a terminal executor. Terminals run on the provider runtime
   * and resolve without blocking the event loop.
   */
  direct(connection: RuntimeProjectionConnection): RuntimeProjectionRemote {
    if (proxyConnectionHandles.has(connection as ProxyConnection)) {
      return connection as ProxyConnection;
    }
    if (!isRegisteredConnection(connection)) {
      throw new TypeError("generated query requires a registered Rust connection");
    }
    const database = rustDatabaseHandle(connection);
    if (database !== undefined) {
      return new InstalledRuntimeProjectionDirect(this.#native, { kind: "owned", database });
    }
    const transaction = rustTransactionHandle(connection);
    if (transaction === undefined) {
      throw new TypeError("generated query has no registered native execution handle");
    }
    return new InstalledRuntimeProjectionDirect(this.#native, { kind: "borrowed", transaction });
  }

  /** @internal Bind generated typed reads to one deferred transaction. */
  staged(connection: StagedTransaction): RuntimeProjectionRemote<NativePendingPlanAnswer> {
    return new InstalledRuntimeProjectionStaged(connection.nativeHandle());
  }

  /**
   * @internal Bind remote authority, executor epoch, the session's resources
   * and cancellation, and one host exchange. `answerLimits` is the
   * connection's ceiling; left out, the session's resources are the ceiling.
   */
  remote(
    authority: PlanAuthority,
    advertisement: Uint8Array,
    exchange: RuntimeProjectionRemoteExchange,
    resources: QueryExecutionResourceLimits,
    cancellation: QueryCancellation,
    answerLimits?: QueryExecutionResourceLimits,
  ): RuntimeProjectionRemote {
    const nativeAuthority = planAuthorityHandle(authority);
    if (nativeAuthority === undefined) {
      throw new TypeError("generated remote query requires a type-bridge PlanAuthority");
    }
    if (!(advertisement instanceof Uint8Array)) {
      throw new TypeError("generated remote query advertisement must be a Uint8Array");
    }
    if (typeof exchange !== "function") {
      throw new TypeError("generated remote query exchange must be callable");
    }
    if (!(resources instanceof QueryExecutionResourceLimits)) {
      throw new TypeError("generated remote query resources must be QueryExecutionResourceLimits");
    }
    if (answerLimits !== undefined && !(answerLimits instanceof QueryExecutionResourceLimits)) {
      throw new TypeError("generated remote query answerLimits must be QueryExecutionResourceLimits");
    }
    const native = loadNative();
    const context = planNativeCall(() => native.planRemoteModelContextWithResources(
      nativeAuthority,
      advertisement,
      resources.nativeHandle(),
      cancellation.nativeHandle(),
      answerLimits?.nativeHandle(),
    ));
    return new InstalledRuntimeProjectionRemote(native, context, exchange, cancellation);
  }
}

type DirectTarget =
  | { readonly kind: "owned"; readonly database: NativeDatabase }
  | { readonly kind: "borrowed"; readonly transaction: NativeTransactionContext };

/** Verified direct execution bound to one registered Rust database or transaction. */
class InstalledRuntimeProjectionStaged implements RuntimeProjectionRemote<NativePendingPlanAnswer> {
  readonly #transaction: NativeStagedTransaction;
  constructor(transaction: NativeStagedTransaction) { this.#transaction = transaction; Object.freeze(this); }

  explainer(): RuntimeProjectionExplainer {
    const native = loadNative();
    return new RuntimeProjectionExplainer(native, planNativeCall(() => native.matchExplainStaged()));
  }

  async rows(
    query: RuntimeProjectionMatchQuery,
    orders: RuntimeProjectionMatchOrder[],
    offset: bigint,
    limit: bigint,
    cardinality: "exactly_one" | "bounded_many",
  ): Promise<NativePendingPlanAnswer> {
    return planNativeCall(() => query.stageFetchRows(this.#transaction, orders, offset, limit, cardinality));
  }
  async page(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    orders: RuntimeProjectionMatchOrder[],
    offset: bigint,
    limit: bigint,
    includeTotal: boolean,
  ): Promise<NativePendingPlanAnswer> {
    return planNativeCall(() => query.stagePageBy(this.#transaction, root, orders, offset, limit, includeTotal));
  }
  async count(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
  ): Promise<NativePendingPlanAnswer> {
    return planNativeCall(() => query.stageCountBy(this.#transaction, root));
  }
  async exists(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
  ): Promise<NativePendingPlanAnswer> {
    return planNativeCall(() => query.stageExistsBy(this.#transaction, root));
  }
  async reduce(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    group: RuntimeProjectionMatchBinding | null,
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<NativePendingPlanAnswer> {
    return planNativeCall(() => query.stageReduceBy(this.#transaction, root, group, reducers, inputs));
  }
  async reduceByField(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    group: RuntimeProjectionMatchField,
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<NativePendingPlanAnswer> {
    return planNativeCall(() => query.stageReduceByField(this.#transaction, root, group, reducers, inputs));
  }
  async reduceByFields(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    groups: RuntimeProjectionMatchField[],
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<NativePendingPlanAnswer> {
    return planNativeCall(() => query.stageReduceByFields(this.#transaction, root, groups, reducers, inputs));
  }
}

class InstalledRuntimeProjectionDirect implements RuntimeProjectionRemote {
  readonly #native: NativeRuntimeProjection;
  readonly #target: DirectTarget;

  constructor(native: NativeRuntimeProjection, target: DirectTarget) {
    this.#native = native;
    this.#target = target;
    Object.freeze(this);
  }

  explainer(): RuntimeProjectionExplainer {
    const native = loadNative();
    const target = this.#target;
    return new RuntimeProjectionExplainer(
      native,
      planNativeCall(() =>
        target.kind === "owned"
          ? native.matchExplainOwned(target.database)
          : native.matchExplainBorrowed(target.transaction)
      ),
    );
  }

  rows(
    query: RuntimeProjectionMatchQuery,
    orders: RuntimeProjectionMatchOrder[],
    offset: bigint,
    limit: bigint,
    cardinality: "exactly_one" | "bounded_many",
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#run(
      () => query.fetchRowsDiagnostic(orders, offset, limit, cardinality),
      (database) => query.executeFetchRowsOwned(database, orders, offset, limit, cardinality),
      (transaction) =>
        query.executeFetchRowsBorrowed(transaction, orders, offset, limit, cardinality),
    );
  }

  page(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    orders: RuntimeProjectionMatchOrder[],
    offset: bigint,
    limit: bigint,
    includeTotal: boolean,
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#run(
      () => query.pageByDiagnostic(root, orders, offset, limit, includeTotal),
      (database) =>
        query.executePageByOwned(database, root, orders, offset, limit, includeTotal),
      (transaction) =>
        query.executePageByBorrowed(transaction, root, orders, offset, limit, includeTotal),
    );
  }

  count(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#run(
      () => query.countByDiagnostic(root),
      (database) => query.executeCountByOwned(database, root),
      (transaction) => query.executeCountByBorrowed(transaction, root),
    );
  }

  exists(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#run(
      () => query.existsByDiagnostic(root),
      (database) => query.executeExistsByOwned(database, root),
      (transaction) => query.executeExistsByBorrowed(transaction, root),
    );
  }

  reduce(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    group: RuntimeProjectionMatchBinding | null,
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#run(
      () => query.reduceByDiagnostic(root, group, reducers, inputs),
      (database) => query.executeReduceByOwned(database, root, group, reducers, inputs),
      (transaction) =>
        query.executeReduceByBorrowed(transaction, root, group, reducers, inputs),
    );
  }

  reduceByField(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    group: RuntimeProjectionMatchField,
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#run(
      () => query.reduceByFieldDiagnostic(root, group, reducers, inputs),
      (database) => query.executeReduceByFieldOwned(database, root, group, reducers, inputs),
      (transaction) =>
        query.executeReduceByFieldBorrowed(transaction, root, group, reducers, inputs),
    );
  }

  reduceByFields(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    groups: RuntimeProjectionMatchField[],
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#run(
      () => query.reduceByFieldsDiagnostic(root, groups, reducers, inputs),
      (database) => query.executeReduceByFieldsOwned(database, root, groups, reducers, inputs),
      (transaction) =>
        query.executeReduceByFieldsBorrowed(transaction, root, groups, reducers, inputs),
    );
  }

  /** Revalidate the request, then run it on the owned or borrowed entry point. */
  async #run(
    diagnostic: () => string,
    owned: (database: NativeDatabase) => Promise<RuntimeProjectionMatchResult>,
    borrowed: (
      transaction: NativeTransactionContext,
    ) => Promise<RuntimeProjectionMatchResult>,
  ): Promise<RuntimeProjectionMatchResult> {
    const target = this.#target;
    return planNativePromise(planNativeCall(() => {
      this.#native.revalidateMatchDiagnostic(diagnostic());
      return target.kind === "owned" ? owned(target.database) : borrowed(target.transaction);
    }));
  }
}

/** Verified remote execution bound to one projection, authority, and executor epoch. */
class InstalledRuntimeProjectionRemote implements RuntimeProjectionRemote {
  readonly #native: NativeModule;
  readonly #context: RuntimeProjectionRemoteContext;
  readonly #exchange: RuntimeProjectionRemoteExchange;
  readonly #cancellation: QueryCancellation;

  constructor(
    native: NativeModule,
    context: RuntimeProjectionRemoteContext,
    exchange: RuntimeProjectionRemoteExchange,
    cancellation: QueryCancellation,
  ) {
    this.#native = native;
    this.#context = context;
    this.#exchange = exchange;
    this.#cancellation = cancellation;
    Object.freeze(this);
  }

  explainer(): RuntimeProjectionExplainer {
    return new RuntimeProjectionExplainer(
      this.#native,
      planNativeCall(() => this.#native.matchExplainRemote(this.#context)),
    );
  }

  rows(
    query: RuntimeProjectionMatchQuery,
    orders: RuntimeProjectionMatchOrder[],
    offset: bigint,
    limit: bigint,
    cardinality: "exactly_one" | "bounded_many",
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#execute(planNativeCall(() => this.#native.planPrepareRemoteModelRows(
      query,
      this.#context,
      orders,
      offset,
      limit,
      cardinality,
    )));
  }

  page(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    orders: RuntimeProjectionMatchOrder[],
    offset: bigint,
    limit: bigint,
    includeTotal: boolean,
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#execute(planNativeCall(() => this.#native.planPrepareRemoteModelPage(
      query,
      this.#context,
      root,
      orders,
      offset,
      limit,
      includeTotal,
    )));
  }

  count(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#execute(planNativeCall(() =>
      this.#native.planPrepareRemoteModelCount(query, this.#context, root)
    ));
  }

  exists(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#execute(planNativeCall(() =>
      this.#native.planPrepareRemoteModelExists(query, this.#context, root)
    ));
  }

  reduce(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    group: RuntimeProjectionMatchBinding | null,
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#execute(planNativeCall(() =>
      this.#native.planPrepareRemoteModelReduce(
        query,
        this.#context,
        root,
        group,
        reducers,
        inputs,
      )
    ));
  }

  reduceByField(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    group: RuntimeProjectionMatchField,
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#execute(planNativeCall(() =>
      this.#native.planPrepareRemoteModelReduceByField(
        query,
        this.#context,
        root,
        group,
        reducers,
        inputs,
      )
    ));
  }

  reduceByFields(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    groups: RuntimeProjectionMatchField[],
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#execute(planNativeCall(() =>
      this.#native.planPrepareRemoteModelReduceByFields(
        query,
        this.#context,
        root,
        groups,
        reducers,
        inputs,
      )
    ));
  }

  async #execute(pending: RuntimeProjectionRemotePending): Promise<RuntimeProjectionMatchResult> {
    const request = planNativeCall(() => new Uint8Array(pending.requestBytes()));
    const controller = new AbortController();
    const detach = this.#cancellation.onCancelled(() => controller.abort());
    const exchange = Promise.resolve()
      .then(() => this.#exchange(request, controller.signal))
      .then(
        (response) => ({ kind: "response" as const, response }),
        (error: unknown) => ({ kind: "error" as const, error }),
      );
    try {
      const outcome = await Promise.race([
        exchange,
        this.#cancellation.cancelled().then(() => ({ kind: "cancelled" as const })),
      ]);
      if (outcome.kind === "cancelled") {
        // Claim through the neutral one-shot authority after cancellation so
        // the pending request is consumed and the canonical diagnostic wins.
        return await planNativePromise(planNativeCall(() =>
          pending.decodeReply(new Uint8Array())
        ));
      }
      if (outcome.kind === "error") {
        throw outcome.error;
      }
      const response = outcome.response;
      if (!(response instanceof Uint8Array)) {
        throw new TypeError("generated remote query exchange must resolve to a Uint8Array");
      }
      return planNativePromise(planNativeCall(() => pending.decodeReply(response)));
    } finally {
      detach();
    }
  }
}

/** TLS for a proxy endpoint; `custom_root` trusts the `tlsRootCa` bundle only. */
export type ProxyTlsMode = "disabled" | "native_roots" | "custom_root";

/** How a {@link ProxyConnection} reaches its server and the policy it holds terminals to. */
export interface ProxyConnectionOptions {
  /** Defaults to `custom_root` when `tlsRootCa` is given, else `disabled`. */
  readonly tls?: ProxyTlsMode;
  /** Path of the PEM bundle a `custom_root` connection trusts. */
  readonly tlsRootCa?: string;
  /** Headers sent with every request, such as `Authorization`. */
  readonly headers?: readonly (readonly [string, string])[];
  /** Exact advertisement bytes provisioned out of band; fetched when omitted. */
  readonly advertisement?: Uint8Array;
  /**
   * Exact staged (`/v3/capabilities`) advertisement bytes provisioned out of
   * band; fetched on the first staged transaction when omitted. Either way
   * it must name the same executor and reply key as `advertisement`.
   */
  readonly stagedAdvertisement?: Uint8Array;
  /** Finite delivery window, default 60000 ms; independent of execution. */
  readonly admissionWindowMilliseconds?: bigint;
  /** Bounds connecting, which fetches the advertisement. */
  readonly connectionLimits?: QueryExecutionResourceLimits;
  /** The ceiling every terminal on this connection is constrained by. */
  readonly answerLimits?: QueryExecutionResourceLimits;
  /** Cancels connecting. */
  readonly cancellation?: QueryCancellation;
  /** Independent query policy, tightened by the staged server advertisement. */
  readonly queryLimits?: QueryLimits;
}

/**
 * A verified connection to a TypeBridge server over the built-in HTTP route.
 *
 * Each terminal is one exchange, run off the JavaScript thread under the
 * query session's policy constrained by this connection's `answerLimits`.
 */
export class ProxyConnection implements RuntimeProjectionRemote {
  /** Open a raw context that accepts one query, committed on the proxy host. */
  async rawTransaction(kind: import("./index.js").TransactionType = "read"): Promise<RawTransaction> {
    return new RawTransaction(planNativeCall(() => this.#native.rawTransaction(kind)));
  }

  /**
   * Raw, unchecked TypeQL: the escape hatch. The TypeQL text is sent
   * to TypeDB as written, and TypeDB's output comes back as it
   * answered, in this SDK's native data types. TypeBridge adds no
   * validation, rewriting, hydration, hooks, limits or extra
   * queries. It runs in read, write and schema transactions and
   * accepts any TypeQL, schema-breaking changes included. The caller
   * owns its correctness; TypeBridge makes no promise about its
   * effects. On a proxy connection it posts to the server's opt-in
   * `/v3/raw` endpoint, which is off by default.
   *
   * Integer tokens outside the JavaScript safe range become bigint; safe integers and doubles stay number.
   */
  executeQuery(query: string, kind: import("./index.js").TransactionType = "read"): Promise<RawValue> {
    return planNativePromise(planNativeCall(() => this.#native.executeQuery(query, kind)));
  }

  readonly #native: NativeProxyConnection;

  private constructor(native: NativeProxyConnection) {
    this.#native = native;
    proxyConnectionHandles.set(this, native);
    Object.freeze(this);
  }

  /** @internal Explain terminals on this connection from its cached policy. */
  explainer(): RuntimeProjectionExplainer {
    const native = loadNative();
    return new RuntimeProjectionExplainer(native, planNativeCall(() => native.matchExplainProxy(this.#native)));
  }

  /** Configured delivery window, before the server ceiling is applied. */
  get admissionWindowMilliseconds(): bigint {
    return this.#native.admissionWindowMilliseconds;
  }

  /** Open `endpoint` under `authority`, fetch or pin its advertisement, and verify it. */
  static async connect(
    authority: PlanAuthority,
    endpoint: string,
    options: ProxyConnectionOptions = {},
  ): Promise<ProxyConnection> {
    const nativeAuthority = planAuthorityHandle(authority);
    if (nativeAuthority === undefined) {
      throw new TypeError("proxy connection requires a type-bridge PlanAuthority");
    }
    if (typeof endpoint !== "string") {
      throw new TypeError("proxy endpoint must be a string");
    }
    const headers = options.headers ?? [];
    if (
      !Array.isArray(headers)
      || !headers.every((header) =>
        Array.isArray(header)
        && header.length === 2
        && typeof header[0] === "string"
        && typeof header[1] === "string"
      )
    ) {
      throw new TypeError("proxy headers must be [name, value] string pairs");
    }
    const advertisement = options.advertisement === undefined
      ? undefined
      : ownedByteSnapshot(options.advertisement, loadNative().MAX_REMOTE_ENVELOPE_BYTES);
    const stagedAdvertisement = options.stagedAdvertisement === undefined
      ? undefined
      : ownedByteSnapshot(options.stagedAdvertisement, loadNative().MAX_REMOTE_ENVELOPE_BYTES);
    const native = await planNativePromise(planNativeCall(() =>
      loadNative().NodeProxyConnection.connect(
        nativeAuthority,
        endpoint,
        options.tls ?? (options.tlsRootCa === undefined ? "disabled" : "custom_root"),
        options.tlsRootCa,
        headers.map(([name]) => name),
        headers.map(([, value]) => value),
        advertisement,
        options.connectionLimits?.nativeHandle(),
        options.answerLimits?.nativeHandle(),
        options.cancellation?.nativeHandle(),
        stagedAdvertisement,
        options.admissionWindowMilliseconds,
        options.queryLimits?.nativeHandle(),
      )
    ));
    return new ProxyConnection(native);
  }

  /**
   * Open a staged transaction whose commit is one signed `query-remote/v3`
   * exchange to `POST /v3/staged`. The staged advertisement is fetched from
   * `/v3/capabilities` now; nothing else is sent until commit. An omitted
   * kind is inferred from the staged writes.
   */
  /** Fire a read plan in its own read transaction. */
  read<T>(plan: StepPlan<T, "read">): Promise<T>;
  /** Stage read plans in one read transaction; resolves to the results the block returns. */
  read<const S extends readonly StepStaged<unknown>[]>(block: (tx: StepTx<"read">) => S): Promise<StepResults<S>>;
  read(target: unknown): Promise<unknown> {
    return fireSteps((kind) => this.transaction(kind), "read", target);
  }

  /** Fire a plan in its own write transaction and commit it. */
  write<T>(plan: StepPlan<T, StepKind>): Promise<T>;
  /** Stage plans in one write transaction and commit; resolves to the results the block returns. */
  write<const S extends readonly StepStaged<unknown>[]>(block: (tx: StepTx<StepKind>) => S): Promise<StepResults<S>>;
  write(target: unknown): Promise<unknown> {
    return fireSteps((kind) => this.transaction(kind), "write", target);
  }

  async transaction(
    kind?: StagedTransactionKind,
    options: { readonly cancellation?: QueryCancellation } = {},
  ): Promise<StagedTransaction> {
    const native = await planNativePromise(planNativeCall(() =>
      this.#native.transaction(kind, options.cancellation?.nativeHandle())
    ));
    return new StagedTransaction(native);
  }

  /**
   * Fetch the server's schema-authority fingerprint (64 lowercase hex
   * characters) from `GET /v3/authority/fingerprint`, on demand. Compare it
   * with `PlanAuthority.authorityFingerprint` to ask whether a held copy is
   * current. No query path calls this: queries run and fail when the
   * schema changed (fail-then-catch).
   */
  async authorityFingerprint(
    options: { readonly cancellation?: QueryCancellation } = {},
  ): Promise<string> {
    return planNativePromise(planNativeCall(() =>
      this.#native.authorityFingerprint(options.cancellation?.nativeHandle())
    ));
  }

  /**
   * Download the server's exact canonical schema-authority bytes from
   * `GET /v3/authority`, on demand and unverified: build with
   * `PlanAuthority.fromSchemaAuthority(bytes, fingerprint)` to verify them.
   * No query path calls this.
   */
  async schemaAuthority(
    options: { readonly cancellation?: QueryCancellation } = {},
  ): Promise<Uint8Array> {
    const bytes = await planNativePromise(planNativeCall(() =>
      this.#native.schemaAuthority(options.cancellation?.nativeHandle())
    ));
    return new Uint8Array(bytes);
  }

  /** Query policy tightened by the currently pinned staged server ceiling. */
  get queryLimits(): QueryLimits {
    const limits = this.#native.queryLimits;
    return new QueryLimits(Object.fromEntries(limits.names().map(name => [name, limits.get(name)])));
  }

  /** The ceiling every terminal on this connection is constrained by. */
  get answerLimits(): QueryExecutionResourceLimits {
    const limits = this.#native.answerLimits;
    return new QueryExecutionResourceLimits({
      timeoutMilliseconds: limits.timeoutMilliseconds,
      items: limits.items,
      bytes: limits.bytes,
      graphNodes: limits.graphNodes,
      attributeValues: limits.attributeValues,
      collectionMembers: limits.collectionMembers,
      rolePlayers: limits.rolePlayers,
      statements: limits.statements ?? undefined,
      collectPhaseTimestamps: limits.collectPhaseTimestamps,
    });
  }

  rows(
    query: RuntimeProjectionMatchQuery,
    orders: RuntimeProjectionMatchOrder[],
    offset: bigint,
    limit: bigint,
    cardinality: "exactly_one" | "bounded_many",
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#run(() => this.#native.rows(query, orders, offset, limit, cardinality));
  }

  page(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    orders: RuntimeProjectionMatchOrder[],
    offset: bigint,
    limit: bigint,
    includeTotal: boolean,
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#run(() =>
      this.#native.page(query, root, orders, offset, limit, includeTotal)
    );
  }

  count(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#run(() => this.#native.count(query, root));
  }

  exists(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#run(() => this.#native.exists(query, root));
  }

  reduce(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    group: RuntimeProjectionMatchBinding | null,
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#run(() => this.#native.reduce(query, root, group, reducers, inputs));
  }

  reduceByField(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    group: RuntimeProjectionMatchField,
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#run(() =>
      this.#native.reduceByField(query, root, group, reducers, inputs)
    );
  }

  reduceByFields(
    query: RuntimeProjectionMatchQuery,
    root: RuntimeProjectionMatchBinding,
    groups: RuntimeProjectionMatchField[],
    reducers: RuntimeProjectionReduction[],
    inputs: (RuntimeProjectionMatchField | null)[],
  ): Promise<RuntimeProjectionMatchResult> {
    return this.#run(() =>
      this.#native.reduceByFields(query, root, groups, reducers, inputs)
    );
  }

  async #run(
    terminal: () => Promise<RuntimeProjectionMatchResult>,
  ): Promise<RuntimeProjectionMatchResult> {
    return planNativePromise(planNativeCall(terminal));
  }
}

/** Verify and install one generated package's exact projection evidence. */
export function installRuntimeProjection(input: RuntimeProjectionInstall): InstalledRuntimeProjection {
  const native = loadNative();
  if (input.planResultsOnly === true) {
    if (input.schemaAuthorityJson === undefined || input.projectedBatchMaterializer === undefined) throw new TypeError("plan results require schema authority and a generated batch mapper");
    return new InstalledRuntimeProjection(planNativeCall(() => native.installPlanRuntimeProjection(
      input.projectionJson, input.semanticFingerprintJson, input.projectionFingerprintJson,
      JSON.stringify(input.bindings), input.schemaAuthorityJson!, input.projectedBatchMaterializer!,
    )));
  }
  return new InstalledRuntimeProjection(planNativeCall(() => new native.NodeRuntimeProjection(
    input.projectionJson,
    input.semanticFingerprintJson,
    input.projectionFingerprintJson,
    JSON.stringify(input.bindings),
    input.schemaAuthorityJson,
    input.projectedBatchMaterializer,
  )));
}

/** @internal Verify an embedded authority before a generated package installs. */
export function installGeneratedSchemaAuthority(
  input: GeneratedSchemaAuthorityInstall,
): PlanAuthority {
  const authority = Object.create(PlanAuthority.prototype) as PlanAuthority;
  registerPlanAuthorityHandle(
    authority,
    planNativeCall(() =>
      loadNative().planAuthorityFromSchemaAuthority(
        input.schemaAuthorityJson,
        input.semanticFingerprintJson,
      )
    ),
  );
  Object.freeze(authority);
  return authority;
}
