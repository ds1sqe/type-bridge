import { ownedByteSnapshot } from "./owned-bytes.js";
export type { TimeoutMilliseconds } from "./timeouts.js";
import { normalizeTimeoutMilliseconds, type TimeoutMilliseconds } from "./timeouts.js";
import { RawTransaction, type NativeRawTransaction, type RawValue } from "./raw-query.js";
export { RawTransaction, type RawValue } from "./raw-query.js";
import { loadNative } from "./native.js";
import type { QueryLimits } from "./runtime-projection.js";
import type { NativeStagedTransaction, NativeQueryLimits } from "./native.js";
import { fireSteps, type Kind as StepKind, type Plan as StepPlan, type Results as StepResults, type Staged as StepStaged, type Tx as StepTx } from "./steps.js";
import {
  StagedTransaction,
  type StagedTransactionKind,
  type StagedTransactionOptions,
} from "./staged-transaction.js";
import {
  planAuthorityHandle,
  planNativeCall,
  planNativePromise,
  registerPlanAuthorityHandle,
  type NativePlanAuthority,
} from "./plan-internals.js";
import {
  registerDatabaseHandle,
  registerTransactionHandle,
  rustDatabaseHandle,
} from "./runtime-handles.js";

export {
  CommitConflict,
  CommitOutcomeUnknown,
  CommitRejected,
  RawQueryError,
  TypeBridgeError,
} from "./errors.js";
export type {
  ErrorCategory,
  ErrorCode,
  ErrorDetail,
  ErrorPathSegment,
  Failure,
} from "./errors.js";

export type ValueType =
  | "string"
  | "long"
  | "double"
  | "boolean"
  | "date"
  | "datetime"
  | "datetime-tz"
  | "decimal"
  | "duration";

export type TransactionType = "read" | "write" | "schema";

export type AttributeValue =
  | { value_type: "string"; value: string }
  | { value_type: "long"; value: string }
  | { value_type: "double"; value: number }
  | { value_type: "boolean"; value: boolean }
  | { value_type: "date"; value: string }
  | { value_type: "datetime"; value: string }
  | { value_type: "datetime-tz"; value: string }
  | { value_type: "decimal"; value: string }
  | { value_type: "duration"; value: string };

export function string(value: string): AttributeValue {
  return { value_type: "string", value };
}

export function integer64(value: bigint): AttributeValue {
  if (typeof value !== "bigint") {
    throw new TypeError(
      "integer64 requires a bigint; use integer64FromNumberUnsafe for explicit number conversion",
    );
  }
  return { value_type: "long", value: value.toString() };
}

export function integer64FromNumberUnsafe(value: number): AttributeValue {
  if (!Number.isFinite(value) || !Number.isInteger(value)) {
    throw new TypeError("integer64FromNumberUnsafe requires a finite integer number");
  }
  return { value_type: "long", value: value.toString() };
}

export function double64(value: number): AttributeValue {
  if (!Number.isFinite(value)) {
    throw new TypeError("double64 requires a finite number");
  }
  return { value_type: "double", value };
}

export function boolean(value: boolean): AttributeValue {
  return { value_type: "boolean", value };
}

export function date(value: string): AttributeValue {
  return { value_type: "date", value };
}

export function datetime(value: string): AttributeValue {
  return { value_type: "datetime", value };
}

export function datetimetz(value: string): AttributeValue {
  return { value_type: "datetime-tz", value };
}

export function decimal(value: string): AttributeValue {
  return { value_type: "decimal", value };
}

export function duration(value: string): AttributeValue {
  return { value_type: "duration", value };
}

export interface NativeDatabase {
  rawTransaction(kind: TransactionType): Promise<NativeRawTransaction>;
  executeQuery(query: string, kind: TransactionType): Promise<RawValue>;
  isConnected(): boolean;
  close(): void;
  databaseName(): string;
  databaseExists(): boolean;
  databaseExistsControlled(timeoutMilliseconds?: bigint | null, cancellation?: NativeMigrationCancellation | null): boolean;
  createDatabase(): void;
  createDatabaseControlled(timeoutMilliseconds?: bigint | null, cancellation?: NativeMigrationCancellation | null): void;
  createDatabaseOutcome(): DatabaseCreateOutcome;
  createDatabaseOutcomeControlled(timeoutMilliseconds?: bigint | null, cancellation?: NativeMigrationCancellation | null): DatabaseCreateOutcome;
  deleteDatabase(): void;
  deleteDatabaseOutcome(): DatabaseDeleteOutcome;
  inspectDatabasePair(): ManagedDatabasePairState;
  inspectDatabasePairControlled(timeoutMilliseconds?: bigint | null, cancellation?: NativeMigrationCancellation | null): ManagedDatabasePairState;
  planDatabaseDelete(): NativeManagedDatabaseDeletionPlan;
  planDatabaseDeleteControlled(timeoutMilliseconds?: bigint | null, cancellation?: NativeMigrationCancellation | null): NativeManagedDatabaseDeletionPlan;
  resetDatabase(): void;
  transaction(transactionType?: TransactionType): NativeTransactionContext;
  stagedTransaction(kind?: string, timeoutMilliseconds?: bigint, collectPhaseTimestamps?: boolean): NativeStagedTransaction;
}

export interface NativeManagedDatabaseDeletionPlan {
  inspectedState(): ManagedDatabasePairState;
  execute(): ManagedDatabaseDeleteOutcome;
  executeControlled(timeoutMilliseconds?: bigint | null, cancellation?: NativeMigrationCancellation | null): ManagedDatabaseDeleteOutcome;
  close(): void;
}

export interface AdministrationExecutionOptions {
  timeoutMilliseconds?: TimeoutMilliseconds;
  cancellation?: MigrationCancellation;
}

export type DatabaseCreateOutcome = "created" | "already_exists";
export type DatabaseDeleteOutcome = "deleted" | "already_absent";
export type ManagedDatabasePairState =
  | "absent"
  | "standalone_managed"
  | "owned_pair"
  | "owned_journal_orphan"
  | "import_pending";
export type ManagedDatabaseDeleteOutcome =
  | "already_absent"
  | "deleted_standalone_managed"
  | "deleted_owned_pair"
  | "deleted_owned_journal_orphan";

export interface MigrationIdentity {
  readonly appLabel: string;
  readonly name: string;
}

export interface MigrationHistoryEntry {
  readonly id: MigrationIdentity;
  readonly parents: MigrationIdentity[];
  readonly manifestDigest: string;
  readonly stepCount: number;
  readonly safety: string;
  readonly reversible: boolean;
}

export interface MigrationPreviewEntry {
  readonly id: MigrationIdentity;
  readonly safety: string;
  readonly stepCount: number;
  readonly transactionGroupCount: number;
  readonly backfillCount: number;
  readonly reversible: boolean;
}

export interface MigrationVerificationFinding {
  readonly kind:
    | "applied_ledger"
    | "live_semantics"
    | "desired_divergence"
    | "pending_migrations"
    | "capabilities";
  readonly pending: MigrationIdentity[];
  readonly diagnosticCode?: string | null;
}

export interface MigrationVerificationReport {
  readonly clean: boolean;
  readonly findings: MigrationVerificationFinding[];
  readonly appliedFrontier: MigrationIdentity[];
}

interface NativeMigrationApprovalBuilder {
  approve(index: number): void;
  finish(): NativeMigrationApprovalSet;
}

interface NativeMigrationApprovalSet {
  readonly length: number;
}

interface NativeMigrationPlan {
  readonly executionAuthorized: boolean;
  execute(database: NativeDatabase, holder: string): Promise<MigrationExecutionReport>;
  executeControlled(
    database: NativeDatabase,
    holder: string,
    timeoutMilliseconds?: bigint | null,
    resources?: NativeMigrationExecutionResources | null,
    cancellation?: NativeMigrationCancellation | null,
  ): Promise<MigrationExecutionReport>;
}

interface NativeMigrationCancellation {
  readonly cancelled: boolean;
  cancel(): void;
}

interface NativeMigrationExecutionResources {
  readonly transactionGroups: number;
  readonly backfillObservations: number;
}

interface NativeMigrationPreview {
  readonly direction: "apply" | "rollback";
  readonly executionAuthorized: boolean;
  migrationCount(): number;
  migration(index: number): MigrationPreviewEntry | null;
  approvalBuilder(): NativeMigrationApprovalBuilder;
  authorize(approvals: NativeMigrationApprovalSet): NativeMigrationPlan;
}

interface NativeMigrationCatalog {
  register(stepId: string, forward: (tx: NativeTransactionContext) => Promise<void>, reverse?: (tx: NativeTransactionContext) => Promise<void>): void;
  readonly length: number;
  fingerprintJson(): string;
  isEmpty(): boolean;
  heads(): MigrationIdentity[];
  entry(index: number): MigrationHistoryEntry | null;
  verify(database: NativeDatabase): MigrationVerificationReport;
  appliedMigrations(database: NativeDatabase): MigrationIdentity[];
  previewApply(
    applied: MigrationIdentity[],
    targets?: MigrationIdentity[] | null,
  ): NativeMigrationPreview;
  previewRollback(
    applied: MigrationIdentity[],
    removals: MigrationIdentity[],
  ): NativeMigrationPreview;
}

export type MigrationExecutionStatus =
  | "applied"
  | "rolled_back"
  | "retry_safe"
  | "requires_explicit_recovery";

export interface MigrationExecutionReport {
  readonly direction: "apply" | "rollback";
  readonly status: MigrationExecutionStatus;
  readonly migrationId?: MigrationIdentity | null;
  readonly positionKind?:
    | "transaction_group"
    | "backfill_step"
    | "manifest_checkpoint"
    | "rollback_step"
    | null;
  readonly positionOrdinal?: number | null;
  readonly diagnosticCategory?: string | null;
  readonly diagnosticCode?: string | null;
  readonly backfills: readonly MigrationBackfillObservation[];
}

export interface MigrationBackfillObservation {
  readonly migrationId: MigrationIdentity;
  readonly operationOrdinal: number;
  readonly manifestStepIndex: number;
  readonly planFingerprint: string;
  readonly direction: "forward" | "reverse";
  readonly matched: number;
  readonly changed: number;
  readonly skipped: number;
  readonly transactionGroups: number;
}

export interface NativeTransactionContext {
  executeQuery(query: string): Promise<RawValue>;
  commit(): void;
  rollback(): void;
  close(): void;
  transactionType(): TransactionType;
}

interface NativePlanAuthorityRuntime {
  planAuthority(
    declaredSchema: Uint8Array,
    scope: string,
    profile: string,
  ): NativePlanAuthority;
  planAuthorityFromSchemaAuthority(
    schemaAuthorityJson: string,
    semanticFingerprintJson: string,
  ): NativePlanAuthority;
  planAuthorityFromAuthorityBytes(
    schemaAuthority: Uint8Array,
    fingerprint: string,
  ): NativePlanAuthority;
}

export interface NativeRuntime {
  NodeMigrationCancellation: new () => NativeMigrationCancellation;
  NodeMigrationExecutionResources: new (
    transactionGroups: number,
    backfillObservations: number,
  ) => NativeMigrationExecutionResources;
  openMigrationCatalog(
    schemaAuthority: Uint8Array,
    historyBundle: Uint8Array,
  ): NativeMigrationCatalog;
  ensureRustDatabase(
    address: string,
    database: string,
    username?: string | null,
    password?: string | null,
    httpPort?: number | null,
    serverVersion?: string | null,
    tlsEnabled?: boolean | null,
    tlsRootCa?: string | null,
  ): void;
  connectRustDatabase(
    address: string,
    database: string,
    username?: string | null,
    password?: string | null,
    httpPort?: number | null,
    serverVersion?: string | null,
    tlsEnabled?: boolean | null,
    tlsRootCa?: string | null,
    queryLimits?: NativeQueryLimits | null,
  ): NativeDatabase;
}

/** Package-private native contract used by retained runtime entry points. */
export interface NativeModule
  extends NativeRuntime,
    NativePlanAuthorityRuntime {
  validateIid(value: string): string;
}

/** A validated provider Thing IID; a plain string is not an Iid. */
export class Iid {
  readonly #value: string;

  constructor(value: string) {
    this.#value = planNativeCall(() => loadNative().validateIid(value));
    Object.freeze(this);
  }

  toString(): string { return this.#value; }
  toJSON(): string { return this.#value; }
  equals(other: unknown): boolean {
    return other instanceof Iid && this.#value === other.#value;
  }
}

export interface DatabaseConnectOptions {
  username?: string | null;
  password?: string | null;
  httpPort?: number;
  serverVersion?: string | null;
  tlsEnabled?: boolean;
  tlsRootCa?: string;
  queryLimits?: QueryLimits;
}

export interface EnsureDatabaseOptions extends DatabaseConnectOptions {}

export class MigrationApprovalSet {
  readonly #native: NativeMigrationApprovalSet;

  /** @internal */
  constructor(native: NativeMigrationApprovalSet) {
    this.#native = native;
  }

  get length(): number {
    return planNativeCall(() => this.#native.length);
  }

  /** @internal */
  nativeHandle(): NativeMigrationApprovalSet {
    return this.#native;
  }
}

export class MigrationApprovalBuilder {
  readonly #native: NativeMigrationApprovalBuilder;

  /** @internal */
  constructor(native: NativeMigrationApprovalBuilder) {
    this.#native = native;
  }

  approve(index: number): void {
    planNativeCall(() => this.#native.approve(index));
  }

  finish(): MigrationApprovalSet {
    return new MigrationApprovalSet(planNativeCall(() => this.#native.finish()));
  }
}

export class MigrationPlan {
  readonly #native: NativeMigrationPlan;

  /** @internal */
  constructor(native: NativeMigrationPlan) {
    this.#native = native;
  }

  get executionAuthorized(): boolean {
    return planNativeCall(() => this.#native.executionAuthorized);
  }

  async execute(database: Database, holder: string): Promise<MigrationExecutionReport> {
    return planNativePromise(planNativeCall(() => this.#native.execute(planDatabaseHandle(database), holder)));
  }

  async executeControlled(
    database: Database,
    holder: string,
    options: {
      timeoutMilliseconds?: TimeoutMilliseconds;
      resources?: MigrationExecutionResources;
      cancellation?: MigrationCancellation;
    } = {},
  ): Promise<MigrationExecutionReport> {
    return planNativePromise(planNativeCall(() => this.#native.executeControlled(
      planDatabaseHandle(database),
      holder,
      normalizeTimeoutMilliseconds(options.timeoutMilliseconds),
      options.resources?.nativeHandle(),
      options.cancellation?.nativeHandle(),
    )));
  }
}

export class MigrationCancellation {
  readonly #native: NativeMigrationCancellation;

  constructor() {
    const Native = loadNative().NodeMigrationCancellation as new () => NativeMigrationCancellation;
    this.#native = planNativeCall(() => new Native());
  }

  cancel(): void {
    planNativeCall(() => this.#native.cancel());
  }

  get cancelled(): boolean {
    return planNativeCall(() => this.#native.cancelled);
  }

  /** @internal */
  nativeHandle(): NativeMigrationCancellation {
    return this.#native;
  }
}

export class MigrationExecutionResources {
  readonly #native: NativeMigrationExecutionResources;

  constructor(transactionGroups: number, backfillObservations: number) {
    const Native = loadNative().NodeMigrationExecutionResources as new (
      transactionGroups: number,
      backfillObservations: number,
    ) => NativeMigrationExecutionResources;
    this.#native = planNativeCall(() => new Native(transactionGroups, backfillObservations));
  }

  get transactionGroups(): number {
    return planNativeCall(() => this.#native.transactionGroups);
  }

  get backfillObservations(): number {
    return planNativeCall(() => this.#native.backfillObservations);
  }

  /** @internal */
  nativeHandle(): NativeMigrationExecutionResources {
    return this.#native;
  }
}

export class MigrationPreview {
  readonly #native: NativeMigrationPreview;

  /** @internal */
  constructor(native: NativeMigrationPreview) {
    this.#native = native;
  }

  get direction(): "apply" | "rollback" {
    return planNativeCall(() => this.#native.direction);
  }

  get executionAuthorized(): boolean {
    return planNativeCall(() => this.#native.executionAuthorized);
  }

  migrationCount(): number {
    return planNativeCall(() => this.#native.migrationCount());
  }

  migration(index: number): MigrationPreviewEntry | null {
    return planNativeCall(() => this.#native.migration(index));
  }

  approvalBuilder(): MigrationApprovalBuilder {
    return new MigrationApprovalBuilder(planNativeCall(() => this.#native.approvalBuilder()));
  }

  authorize(approvals: MigrationApprovalSet): MigrationPlan {
    return new MigrationPlan(planNativeCall(() => this.#native.authorize(approvals.nativeHandle())));
  }
}

export class MigrationCatalog {
  readonly #native: NativeMigrationCatalog;

  /** @internal */
  constructor(native: NativeMigrationCatalog) {
    this.#native = native;
  }

  /** Register async user code before creating a migration preview. */
  register(stepId: string, forward: (tx: MigrationTransaction) => Promise<void>, reverse?: (tx: MigrationTransaction) => Promise<void>): void {
    planNativeCall(() => this.#native.register(stepId,
      (tx) => forward(createMigrationTransaction(tx)),
      reverse ? (tx) => reverse(createMigrationTransaction(tx)) : undefined));
  }

  get length(): number {
    return planNativeCall(() => this.#native.length);
  }

  fingerprintJson(): string {
    return planNativeCall(() => this.#native.fingerprintJson());
  }

  isEmpty(): boolean {
    return planNativeCall(() => this.#native.isEmpty());
  }

  heads(): MigrationIdentity[] {
    return planNativeCall(() => this.#native.heads());
  }

  entry(index: number): MigrationHistoryEntry | null {
    return planNativeCall(() => this.#native.entry(index));
  }

  verify(database: Database): MigrationVerificationReport {
    return planNativeCall(() => this.#native.verify(planDatabaseHandle(database)));
  }

  appliedMigrations(database: Database): MigrationIdentity[] {
    return planNativeCall(() => this.#native.appliedMigrations(planDatabaseHandle(database)));
  }

  previewApply(
    applied: MigrationIdentity[],
    targets?: MigrationIdentity[],
  ): MigrationPreview {
    return new MigrationPreview(
      planNativeCall(() => this.#native.previewApply(applied, targets ?? null)),
    );
  }

  previewRollback(
    applied: MigrationIdentity[],
    removals: MigrationIdentity[],
  ): MigrationPreview {
    return new MigrationPreview(planNativeCall(() => this.#native.previewRollback(applied, removals)));
  }
}

export function openMigrationCatalog(
  schemaAuthority: Uint8Array,
  historyBundle: Uint8Array,
): MigrationCatalog {
  return planNativeCall(() => new MigrationCatalog(
    loadNative().openMigrationCatalog(
      ownedByteSnapshot(schemaAuthority, loadNative().MAX_CANONICAL_BYTES),
      ownedByteSnapshot(historyBundle, loadNative().MAX_REMOTE_ENVELOPE_BYTES),
    ),
  ));
}

export function ensureDatabase(
  address: string,
  database: string,
  options?: EnsureDatabaseOptions,
): void {
  validateConnectionTransport(options ?? {});
  planNativeCall(() => loadNative().ensureRustDatabase(
    address,
    database,
    options?.username ?? null,
    options?.password ?? null,
    options?.httpPort ?? null,
    options?.serverVersion ?? null,
    options?.tlsEnabled ?? null,
    options?.tlsRootCa ?? null,
  ));
}

/** Opaque declared-schema authority for staged plan execution. */
export class PlanAuthority {
  readonly #brand = undefined;

  constructor(declaredSchema: Uint8Array, scope: string, profile: string) {
    registerPlanAuthorityHandle(
      this,
      planNativeCall(() =>
        loadNative().planAuthority(declaredSchema, scope, profile),
      ),
    );
  }

  /**
   * Verify canonical schema-authority bytes, such as
   * `ProxyConnection.schemaAuthority()` downloads, against `fingerprint`
   * (64 lowercase hex characters) and build an authority over them without
   * a generated package. Plans built under it carry exactly the managed
   * semantics of plans built under the package embedding the same bytes.
   *
   * Throws `TypeBridgeError` with `schema_authority_fingerprint_invalid`,
   * `schema_authority_fingerprint_mismatch` or the authority decode code.
   */
  static fromSchemaAuthority(schemaAuthority: Uint8Array, fingerprint: string): PlanAuthority {
    if (typeof fingerprint !== "string") {
      throw new TypeError("schema authority fingerprint must be a string");
    }
    const authority = Object.create(PlanAuthority.prototype) as PlanAuthority;
    registerPlanAuthorityHandle(
      authority,
      planNativeCall(() =>
        loadNative().planAuthorityFromAuthorityBytes(schemaAuthority, fingerprint),
      ),
    );
    return authority;
  }

  /**
   * The 64-hex authority fingerprint embedded in the schema-authority
   * bytes this authority was verified from (a generated package's or downloaded ones), comparable
   * with `ProxyConnection.authorityFingerprint()`; `undefined` for an
   * authority built from declared-schema bytes alone.
   */
  get authorityFingerprint(): string | undefined {
    const native = planAuthorityHandle(this);
    if (native === undefined) {
      throw new TypeError("query authority is not installed by this package");
    }
    return native.authorityFingerprint ?? undefined;
  }

  /**
   * Derive an authority over the same schema whose plans are authored,
   * decoded, and validated under `queryLimits`.
   */
  withQueryLimits(queryLimits: QueryLimits): PlanAuthority {
    const native = planAuthorityHandle(this);
    if (native === undefined) {
      throw new TypeError("query authority is not installed by this package");
    }
    const authority = Object.create(
      PlanAuthority.prototype,
    ) as PlanAuthority;
    registerPlanAuthorityHandle(
      authority,
      planNativeCall(() => native.withQueryLimits(queryLimits.nativeHandle())),
    );
    return authority;
  }

}

function planDatabaseHandle(database: Database): NativeDatabase {
  const native = rustDatabaseHandle(database);
  if (native === undefined) {
    throw new TypeError(
      "plan authority requires a type-bridge Database",
    );
  }
  return native;
}

export class Database {
  /** Open an eager raw transaction. The caller commits, rolls back or closes it. */
  async rawTransaction(kind: TransactionType = "read"): Promise<RawTransaction> {
    return new RawTransaction(await planNativePromise(planNativeCall(() => this.#native.rawTransaction(kind))));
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
  executeQuery(query: string, kind: TransactionType = "read"): Promise<RawValue> {
    return planNativePromise(planNativeCall(() => this.#native.executeQuery(query, kind)));
  }

  readonly #native: NativeDatabase;

  private constructor(native: NativeDatabase) {
    this.#native = native;
    registerDatabaseHandle(this, native);
  }

  static connect(
    address: string,
    databaseName: string,
    options: DatabaseConnectOptions = {},
  ): Database {
    validateConnectionTransport(options);
    const native = planNativeCall(() => loadNative().connectRustDatabase(
      address,
      databaseName,
      options.username ?? null,
      options.password ?? null,
      options.httpPort ?? null,
      options.serverVersion ?? null,
      options.tlsEnabled ?? null,
      options.tlsRootCa ?? null,
      options.queryLimits?.nativeHandle(),
    ));
    return new Database(native);
  }

  isConnected(): boolean {
    return planNativeCall(() => this.#native.isConnected());
  }

  close(): void {
    planNativeCall(() => this.#native.close());
  }

  databaseName(): string {
    return planNativeCall(() => this.#native.databaseName());
  }

  databaseExists(): boolean {
    return planNativeCall(() => this.#native.databaseExists());
  }

  databaseExistsControlled(options: AdministrationExecutionOptions = {}): boolean {
    return planNativeCall(() => this.#native.databaseExistsControlled(normalizeTimeoutMilliseconds(options.timeoutMilliseconds), options.cancellation?.nativeHandle()));
  }

  createDatabase(): void {
    planNativeCall(() => this.#native.createDatabase());
  }

  createDatabaseControlled(options: AdministrationExecutionOptions = {}): void {
    planNativeCall(() => this.#native.createDatabaseControlled(normalizeTimeoutMilliseconds(options.timeoutMilliseconds), options.cancellation?.nativeHandle()));
  }

  createDatabaseOutcome(): DatabaseCreateOutcome {
    return planNativeCall(() => this.#native.createDatabaseOutcome());
  }

  createDatabaseOutcomeControlled(options: AdministrationExecutionOptions = {}): DatabaseCreateOutcome {
    return planNativeCall(() => this.#native.createDatabaseOutcomeControlled(normalizeTimeoutMilliseconds(options.timeoutMilliseconds), options.cancellation?.nativeHandle()));
  }

  deleteDatabase(): void {
    planNativeCall(() => this.#native.deleteDatabase());
  }

  deleteDatabaseOutcome(): DatabaseDeleteOutcome {
    return planNativeCall(() => this.#native.deleteDatabaseOutcome());
  }

  inspectDatabasePair(): ManagedDatabasePairState {
    return planNativeCall(() => this.#native.inspectDatabasePair());
  }

  inspectDatabasePairControlled(options: AdministrationExecutionOptions = {}): ManagedDatabasePairState {
    return planNativeCall(() => this.#native.inspectDatabasePairControlled(normalizeTimeoutMilliseconds(options.timeoutMilliseconds), options.cancellation?.nativeHandle()));
  }

  planDatabaseDelete(): ManagedDatabaseDeletionPlan {
    return new ManagedDatabaseDeletionPlan(planNativeCall(() => this.#native.planDatabaseDelete()));
  }

  planDatabaseDeleteControlled(options: AdministrationExecutionOptions = {}): ManagedDatabaseDeletionPlan {
    return new ManagedDatabaseDeletionPlan(planNativeCall(() => this.#native.planDatabaseDeleteControlled(normalizeTimeoutMilliseconds(options.timeoutMilliseconds), options.cancellation?.nativeHandle())));
  }

  resetDatabase(): void {
    planNativeCall(() => this.#native.resetDatabase());
  }

  transaction(
    transactionType: TransactionType = "read",
  ): TransactionContext {
    return createRustTransactionContext(
      planNativeCall(() => this.#native.transaction(transactionType)),
    );
  }

  /** Fire a read plan in its own read transaction. */
  read<T>(plan: StepPlan<T, "read">): Promise<T>;
  /** Stage read plans in one read transaction; resolves to the results the block returns. */
  read<const S extends readonly StepStaged<unknown>[]>(block: (tx: StepTx<"read">) => S): Promise<StepResults<S>>;
  read(target: unknown): Promise<unknown> {
    return fireSteps((kind) => this.stagedTransaction(kind), "read", target);
  }

  /** Fire a plan in its own write transaction and commit it. */
  write<T>(plan: StepPlan<T, StepKind>): Promise<T>;
  /** Stage plans in one write transaction and commit; resolves to the results the block returns. */
  write<const S extends readonly StepStaged<unknown>[]>(block: (tx: StepTx<StepKind>) => S): Promise<StepResults<S>>;
  write(target: unknown): Promise<unknown> {
    return fireSteps((kind) => this.stagedTransaction(kind), "write", target);
  }

  /**
   * Create a deferred staged transaction; nothing opens until commit. An
   * omitted kind is inferred from the staged writes. Stage plans from
   * `PlanBuilder`; TypeScript never commits implicitly.
   */
  stagedTransaction(kind?: StagedTransactionKind, options: import("./staged-transaction.js").StagedTransactionOptions = {}): StagedTransaction {
    return new StagedTransaction(
      planNativeCall(() => this.#native.stagedTransaction(kind, normalizeTimeoutMilliseconds(options.timeoutMilliseconds), options.collectPhaseTimestamps)),
    );
  }
}

export class ManagedDatabaseDeletionPlan {
  readonly #native: NativeManagedDatabaseDeletionPlan;

  /** @internal */
  constructor(native: NativeManagedDatabaseDeletionPlan) {
    this.#native = native;
  }

  inspectedState(): ManagedDatabasePairState {
    return planNativeCall(() => this.#native.inspectedState());
  }

  execute(): ManagedDatabaseDeleteOutcome {
    return planNativeCall(() => this.#native.execute());
  }

  executeControlled(options: AdministrationExecutionOptions = {}): ManagedDatabaseDeleteOutcome {
    return planNativeCall(() => this.#native.executeControlled(normalizeTimeoutMilliseconds(options.timeoutMilliseconds), options.cancellation?.nativeHandle()));
  }

  close(): void {
    planNativeCall(() => this.#native.close());
  }
}

/** @internal Wrap a generated-package-owned native database handle. */
export function createRustDatabaseFromNative(
  native: NativeDatabase,
): Database {
  const Constructor = Database as unknown as new (
    native: NativeDatabase,
  ) => Database;
  return new Constructor(native);
}

const MIGRATION_TRANSACTION_CONSTRUCTOR = Symbol("MigrationTransaction");

/** Callback-scoped managers, typed queries and raw TypeQL on the engine transaction. */
export class MigrationTransaction {
  readonly #native: NativeTransactionContext;

  private constructor(native: NativeTransactionContext, token: typeof MIGRATION_TRANSACTION_CONSTRUCTOR) {
    if (token !== MIGRATION_TRANSACTION_CONSTRUCTOR) {
      throw new TypeError("MigrationTransaction values are created by migration callbacks");
    }
    this.#native = native;
    registerTransactionHandle(this, native);
  }

  executeQuery(query: string): Promise<RawValue> {
    return planNativePromise(planNativeCall(() => this.#native.executeQuery(query)));
  }
}

function createMigrationTransaction(native: NativeTransactionContext): MigrationTransaction {
  const Constructor = MigrationTransaction as unknown as new (
    native: NativeTransactionContext,
    token: typeof MIGRATION_TRANSACTION_CONSTRUCTOR,
  ) => MigrationTransaction;
  return new Constructor(native, MIGRATION_TRANSACTION_CONSTRUCTOR);
}

const TRANSACTION_CONSTRUCTOR = Symbol("TransactionContext");

export class TransactionContext {
  readonly #native: NativeTransactionContext;

  private constructor(
    native: NativeTransactionContext,
    token: typeof TRANSACTION_CONSTRUCTOR,
  ) {
    if (token !== TRANSACTION_CONSTRUCTOR) {
      throw new TypeError(
        "TransactionContext values are created by Database.transaction()",
      );
    }
    this.#native = native;
    registerTransactionHandle(this, native);
  }

  commit(): void {
    planNativeCall(() => this.#native.commit());
  }

  /** Roll back writes and keep this transaction usable. */
  rollback(): void {
    planNativeCall(() => this.#native.rollback());
  }

  close(): void {
    planNativeCall(() => this.#native.close());
  }

  transactionType(): TransactionType {
    return planNativeCall(() => this.#native.transactionType());
  }
}

function createRustTransactionContext(
  native: NativeTransactionContext,
): TransactionContext {
  const Constructor = TransactionContext as unknown as new (
    native: NativeTransactionContext,
    token: typeof TRANSACTION_CONSTRUCTOR,
  ) => TransactionContext;
  return new Constructor(native, TRANSACTION_CONSTRUCTOR);
}

function parseJson<T>(value: string): T {
  return JSON.parse(value) as T;
}

function validateConnectionTransport(
  options: Pick<DatabaseConnectOptions, "tlsEnabled" | "tlsRootCa">,
): void {
  for (const key in options) {
    const normalized = key.replace(/[^a-zA-Z0-9]/g, "").toLowerCase();
    if (
      normalized.startsWith("tls") &&
      key !== "tlsEnabled" &&
      key !== "tlsRootCa"
    ) {
      throw new TypeError(`unknown TLS connection option ${JSON.stringify(key)}`);
    }
  }
  const tlsEnabled = options.tlsEnabled;
  const tlsRootCa = options.tlsRootCa;
  if (tlsEnabled !== undefined && typeof tlsEnabled !== "boolean") {
    throw new TypeError("tlsEnabled must be a boolean when provided");
  }
  if (tlsRootCa !== undefined && typeof tlsRootCa !== "string") {
    throw new TypeError("tlsRootCa must be a string path when provided");
  }
  if (tlsRootCa !== undefined) {
    if (tlsEnabled === undefined) {
      throw new TypeError("tlsRootCa requires explicit tlsEnabled=true");
    }
    if (!tlsEnabled) {
      throw new TypeError(
        "tlsRootCa contradicts explicit tlsEnabled=false",
      );
    }
    if (tlsRootCa.length === 0) {
      throw new TypeError("tlsRootCa must not be empty");
    }
  }
}

export {
  Pending,
  StagedTransaction,
  type PlanAnswer,
  type StagedTransactionKind,
  type StagedTransactionOptions,
} from "./staged-transaction.js";
export {
  Plan,
  PlanBuilder,
  PlanCondition,
  PlanCondition as Condition,
  PlanExpr,
  PlanInput,
  PlanInputValue,
  PlanNewThing,
  PlanRecording,
  PlanTemplate,
  Handle,
  planFieldToken,
  planMatch,
  planInsert,
  planInsertMany,
  PlanThing,
  PlanValue,
  type PlanExplanation,
  type ExecutionProgramExplanation,
  type ExplainedJson,
  type ExplainedStep,
  type StatementCountRange,
  type PlanFieldToken,
  type PlanLiteral,
  type PlanModelToken,
  type PlanOperand,
  type PlanRoleToken,
  type PlanValueType,
  Matched,
  type FieldToken,
  type PlanModelAuthoring,
  type PlanOptions,
  StagedPlan,
  type StagedResultRef,
} from "./plan.js";

/** Metadata from Rust plan execution; transported input values are omitted. */
export interface DebugEvent {
  readonly name: string;
  readonly target: string;
  readonly level: string;
  readonly fields: Readonly<Record<string, string | number | boolean>>;
}
/** Forward Rust debug records to the host logger; null disables forwarding. */
export function setDebugListener(listener: ((event: DebugEvent) => void) | null): void {
  loadNative().setDebugListener(listener === null ? null : (json) => {
    if (json !== null) listener(JSON.parse(json) as DebugEvent); // null marks a flush
  });
}
/** Delivery control for the records {@link setDebugListener} receives. */
export const debug = {
  /**
   * Resolve once every debug record emitted before the call has reached the
   * current listener, in emission order; at once without a listener.
   *
   * Records reach the listener only when the event loop turns, so they can
   * arrive after the operation that emitted them settles. Records queued for a
   * listener that has since been replaced or cleared are not awaited: flush
   * before replacing it.
   */
  flush(): Promise<void> {
    return loadNative().flushDebug();
  },
};
export { Expr, Value } from "./plan-values.js";

export type { BatchWriteResult, WriteResult } from "./runtime-projection.js";
