export type { TimeoutMilliseconds } from "./timeouts.js";
import { type TimeoutMilliseconds } from "./timeouts.js";
import { RawTransaction, type NativeRawTransaction, type RawValue } from "./raw-query.js";
export { RawTransaction, type RawValue } from "./raw-query.js";
import type { QueryLimits } from "./runtime-projection.js";
import type { NativeStagedTransaction, NativeQueryLimits } from "./native.js";
import { type Kind as StepKind, type Plan as StepPlan, type Results as StepResults, type Staged as StepStaged, type Tx as StepTx } from "./steps.js";
import { StagedTransaction, type StagedTransactionKind } from "./staged-transaction.js";
import { type NativePlanAuthority } from "./plan-internals.js";
export { CommitConflict, CommitOutcomeUnknown, CommitRejected, RawQueryError, TypeBridgeError, } from "./errors.js";
export type { ErrorCategory, ErrorCode, ErrorDetail, ErrorPathSegment, Failure, } from "./errors.js";
export type ValueType = "string" | "long" | "double" | "boolean" | "date" | "datetime" | "datetime-tz" | "decimal" | "duration";
export type TransactionType = "read" | "write" | "schema";
export type AttributeValue = {
    value_type: "string";
    value: string;
} | {
    value_type: "long";
    value: string;
} | {
    value_type: "double";
    value: number;
} | {
    value_type: "boolean";
    value: boolean;
} | {
    value_type: "date";
    value: string;
} | {
    value_type: "datetime";
    value: string;
} | {
    value_type: "datetime-tz";
    value: string;
} | {
    value_type: "decimal";
    value: string;
} | {
    value_type: "duration";
    value: string;
};
export declare function string(value: string): AttributeValue;
export declare function integer64(value: bigint): AttributeValue;
export declare function integer64FromNumberUnsafe(value: number): AttributeValue;
export declare function double64(value: number): AttributeValue;
export declare function boolean(value: boolean): AttributeValue;
export declare function date(value: string): AttributeValue;
export declare function datetime(value: string): AttributeValue;
export declare function datetimetz(value: string): AttributeValue;
export declare function decimal(value: string): AttributeValue;
export declare function duration(value: string): AttributeValue;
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
export type ManagedDatabasePairState = "absent" | "standalone_managed" | "owned_pair" | "owned_journal_orphan" | "import_pending";
export type ManagedDatabaseDeleteOutcome = "already_absent" | "deleted_standalone_managed" | "deleted_owned_pair" | "deleted_owned_journal_orphan";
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
    readonly kind: "applied_ledger" | "live_semantics" | "desired_divergence" | "pending_migrations" | "capabilities";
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
    executeControlled(database: NativeDatabase, holder: string, timeoutMilliseconds?: bigint | null, resources?: NativeMigrationExecutionResources | null, cancellation?: NativeMigrationCancellation | null): Promise<MigrationExecutionReport>;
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
    previewApply(applied: MigrationIdentity[], targets?: MigrationIdentity[] | null): NativeMigrationPreview;
    previewRollback(applied: MigrationIdentity[], removals: MigrationIdentity[]): NativeMigrationPreview;
}
export type MigrationExecutionStatus = "applied" | "rolled_back" | "retry_safe" | "requires_explicit_recovery";
export interface MigrationExecutionReport {
    readonly direction: "apply" | "rollback";
    readonly status: MigrationExecutionStatus;
    readonly migrationId?: MigrationIdentity | null;
    readonly positionKind?: "transaction_group" | "backfill_step" | "manifest_checkpoint" | "rollback_step" | null;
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
    planAuthority(declaredSchema: Uint8Array, scope: string, profile: string): NativePlanAuthority;
    planAuthorityFromSchemaAuthority(schemaAuthorityJson: string, semanticFingerprintJson: string): NativePlanAuthority;
    planAuthorityFromAuthorityBytes(schemaAuthority: Uint8Array, fingerprint: string): NativePlanAuthority;
}
export interface NativeRuntime {
    NodeMigrationCancellation: new () => NativeMigrationCancellation;
    NodeMigrationExecutionResources: new (transactionGroups: number, backfillObservations: number) => NativeMigrationExecutionResources;
    openMigrationCatalog(schemaAuthority: Uint8Array, historyBundle: Uint8Array): NativeMigrationCatalog;
    ensureRustDatabase(address: string, database: string, username?: string | null, password?: string | null, httpPort?: number | null, serverVersion?: string | null, tlsEnabled?: boolean | null, tlsRootCa?: string | null): void;
    connectRustDatabase(address: string, database: string, username?: string | null, password?: string | null, httpPort?: number | null, serverVersion?: string | null, tlsEnabled?: boolean | null, tlsRootCa?: string | null, queryLimits?: NativeQueryLimits | null): NativeDatabase;
}
/** Package-private native contract used by retained runtime entry points. */
export interface NativeModule extends NativeRuntime, NativePlanAuthorityRuntime {
    validateIid(value: string): string;
}
/** A validated provider Thing IID; a plain string is not an Iid. */
export declare class Iid {
    #private;
    constructor(value: string);
    toString(): string;
    toJSON(): string;
    equals(other: unknown): boolean;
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
export interface EnsureDatabaseOptions extends DatabaseConnectOptions {
}
export declare class MigrationApprovalSet {
    #private;
    /** @internal */
    constructor(native: NativeMigrationApprovalSet);
    get length(): number;
    /** @internal */
    nativeHandle(): NativeMigrationApprovalSet;
}
export declare class MigrationApprovalBuilder {
    #private;
    /** @internal */
    constructor(native: NativeMigrationApprovalBuilder);
    approve(index: number): void;
    finish(): MigrationApprovalSet;
}
export declare class MigrationPlan {
    #private;
    /** @internal */
    constructor(native: NativeMigrationPlan);
    get executionAuthorized(): boolean;
    execute(database: Database, holder: string): Promise<MigrationExecutionReport>;
    executeControlled(database: Database, holder: string, options?: {
        timeoutMilliseconds?: TimeoutMilliseconds;
        resources?: MigrationExecutionResources;
        cancellation?: MigrationCancellation;
    }): Promise<MigrationExecutionReport>;
}
export declare class MigrationCancellation {
    #private;
    constructor();
    cancel(): void;
    get cancelled(): boolean;
    /** @internal */
    nativeHandle(): NativeMigrationCancellation;
}
export declare class MigrationExecutionResources {
    #private;
    constructor(transactionGroups: number, backfillObservations: number);
    get transactionGroups(): number;
    get backfillObservations(): number;
    /** @internal */
    nativeHandle(): NativeMigrationExecutionResources;
}
export declare class MigrationPreview {
    #private;
    /** @internal */
    constructor(native: NativeMigrationPreview);
    get direction(): "apply" | "rollback";
    get executionAuthorized(): boolean;
    migrationCount(): number;
    migration(index: number): MigrationPreviewEntry | null;
    approvalBuilder(): MigrationApprovalBuilder;
    authorize(approvals: MigrationApprovalSet): MigrationPlan;
}
export declare class MigrationCatalog {
    #private;
    /** @internal */
    constructor(native: NativeMigrationCatalog);
    /** Register async user code before creating a migration preview. */
    register(stepId: string, forward: (tx: MigrationTransaction) => Promise<void>, reverse?: (tx: MigrationTransaction) => Promise<void>): void;
    get length(): number;
    fingerprintJson(): string;
    isEmpty(): boolean;
    heads(): MigrationIdentity[];
    entry(index: number): MigrationHistoryEntry | null;
    verify(database: Database): MigrationVerificationReport;
    appliedMigrations(database: Database): MigrationIdentity[];
    previewApply(applied: MigrationIdentity[], targets?: MigrationIdentity[]): MigrationPreview;
    previewRollback(applied: MigrationIdentity[], removals: MigrationIdentity[]): MigrationPreview;
}
export declare function openMigrationCatalog(schemaAuthority: Uint8Array, historyBundle: Uint8Array): MigrationCatalog;
export declare function ensureDatabase(address: string, database: string, options?: EnsureDatabaseOptions): void;
/** Opaque declared-schema authority for staged plan execution. */
export declare class PlanAuthority {
    #private;
    constructor(declaredSchema: Uint8Array, scope: string, profile: string);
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
    static fromSchemaAuthority(schemaAuthority: Uint8Array, fingerprint: string): PlanAuthority;
    /**
     * The 64-hex authority fingerprint embedded in the schema-authority
     * bytes this authority was verified from (a generated package's or downloaded ones), comparable
     * with `ProxyConnection.authorityFingerprint()`; `undefined` for an
     * authority built from declared-schema bytes alone.
     */
    get authorityFingerprint(): string | undefined;
    /**
     * Derive an authority over the same schema whose plans are authored,
     * decoded, and validated under `queryLimits`.
     */
    withQueryLimits(queryLimits: QueryLimits): PlanAuthority;
}
export declare class Database {
    #private;
    /** Open an eager raw transaction. The caller commits, rolls back or closes it. */
    rawTransaction(kind?: TransactionType): Promise<RawTransaction>;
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
    executeQuery(query: string, kind?: TransactionType): Promise<RawValue>;
    private constructor();
    static connect(address: string, databaseName: string, options?: DatabaseConnectOptions): Database;
    isConnected(): boolean;
    close(): void;
    databaseName(): string;
    databaseExists(): boolean;
    databaseExistsControlled(options?: AdministrationExecutionOptions): boolean;
    createDatabase(): void;
    createDatabaseControlled(options?: AdministrationExecutionOptions): void;
    createDatabaseOutcome(): DatabaseCreateOutcome;
    createDatabaseOutcomeControlled(options?: AdministrationExecutionOptions): DatabaseCreateOutcome;
    deleteDatabase(): void;
    deleteDatabaseOutcome(): DatabaseDeleteOutcome;
    inspectDatabasePair(): ManagedDatabasePairState;
    inspectDatabasePairControlled(options?: AdministrationExecutionOptions): ManagedDatabasePairState;
    planDatabaseDelete(): ManagedDatabaseDeletionPlan;
    planDatabaseDeleteControlled(options?: AdministrationExecutionOptions): ManagedDatabaseDeletionPlan;
    resetDatabase(): void;
    transaction(transactionType?: TransactionType): TransactionContext;
    /** Fire a read plan in its own read transaction. */
    read<T>(plan: StepPlan<T, "read">): Promise<T>;
    /** Stage read plans in one read transaction; resolves to the results the block returns. */
    read<const S extends readonly StepStaged<unknown>[]>(block: (tx: StepTx<"read">) => S): Promise<StepResults<S>>;
    /** Fire a plan in its own write transaction and commit it. */
    write<T>(plan: StepPlan<T, StepKind>): Promise<T>;
    /** Stage plans in one write transaction and commit; resolves to the results the block returns. */
    write<const S extends readonly StepStaged<unknown>[]>(block: (tx: StepTx<StepKind>) => S): Promise<StepResults<S>>;
    /**
     * Create a deferred staged transaction; nothing opens until commit. An
     * omitted kind is inferred from the staged writes. Stage plans from
     * `PlanBuilder`; TypeScript never commits implicitly.
     */
    stagedTransaction(kind?: StagedTransactionKind, options?: import("./staged-transaction.js").StagedTransactionOptions): StagedTransaction;
}
export declare class ManagedDatabaseDeletionPlan {
    #private;
    /** @internal */
    constructor(native: NativeManagedDatabaseDeletionPlan);
    inspectedState(): ManagedDatabasePairState;
    execute(): ManagedDatabaseDeleteOutcome;
    executeControlled(options?: AdministrationExecutionOptions): ManagedDatabaseDeleteOutcome;
    close(): void;
}
/** @internal Wrap a generated-package-owned native database handle. */
export declare function createRustDatabaseFromNative(native: NativeDatabase): Database;
/** Callback-scoped managers, typed queries and raw TypeQL on the engine transaction. */
export declare class MigrationTransaction {
    #private;
    private constructor();
    executeQuery(query: string): Promise<RawValue>;
}
export declare class TransactionContext {
    #private;
    private constructor();
    commit(): void;
    /** Roll back writes and keep this transaction usable. */
    rollback(): void;
    close(): void;
    transactionType(): TransactionType;
}
export { Pending, StagedTransaction, type PlanAnswer, type StagedTransactionKind, type StagedTransactionOptions, } from "./staged-transaction.js";
export { Plan, PlanBuilder, PlanCondition, PlanCondition as Condition, PlanExpr, PlanInput, PlanInputValue, PlanNewThing, PlanRecording, PlanTemplate, Handle, planFieldToken, planMatch, planInsert, planInsertMany, PlanThing, PlanValue, type PlanExplanation, type ExecutionProgramExplanation, type ExplainedJson, type ExplainedStep, type StatementCountRange, type PlanFieldToken, type PlanLiteral, type PlanModelToken, type PlanOperand, type PlanRoleToken, type PlanValueType, Matched, type FieldToken, type PlanModelAuthoring, type PlanOptions, StagedPlan, type StagedResultRef, } from "./plan.js";
/** Metadata from Rust plan execution; transported input values are omitted. */
export interface DebugEvent {
    readonly name: string;
    readonly target: string;
    readonly level: string;
    readonly fields: Readonly<Record<string, string | number | boolean>>;
}
/** Forward Rust debug records to the host logger; null disables forwarding. */
export declare function setDebugListener(listener: ((event: DebugEvent) => void) | null): void;
/** Delivery control for the records {@link setDebugListener} receives. */
export declare const debug: {
    /**
     * Resolve once every debug record emitted before the call has reached the
     * current listener, in emission order; at once without a listener.
     *
     * Records reach the listener only when the event loop turns, so they can
     * arrive after the operation that emitted them settles. Records queued for a
     * listener that has since been replaced or cleared are not awaited: flush
     * before replacing it.
     */
    flush(): Promise<void>;
};
export { Expr, Value } from "./plan-values.js";
export type { BatchWriteResult, WriteResult } from "./runtime-projection.js";
