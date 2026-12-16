/// <reference types="node" preserve="true" />
/** The connection policy and the proxy connection of generated packages. */
export type { TimeoutMilliseconds } from "./timeouts.js";
import { type Kind as StepKind, type Plan as StepPlan, type Results as StepResults, type Staged as StepStaged, type Tx as StepTx } from "./steps.js";
import { type TimeoutMilliseconds } from "./timeouts.js";
import { RawTransaction, type RawValue } from "./raw-query.js";
import type { PlanAuthority } from "./index.js";
import type { NativeQueryCancellation, NativeQueryExecutionResources, NativeQueryLimits } from "./internal/native.js";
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
export declare class QueryExecutionResourceLimits {
    #private;
    constructor(options?: QueryExecutionResourceLimitOptions);
    get collectPhaseTimestamps(): boolean;
    get timeoutMilliseconds(): bigint;
    get items(): bigint;
    get bytes(): bigint;
    get graphNodes(): bigint;
    get attributeValues(): bigint;
    get collectionMembers(): bigint;
    get rolePlayers(): bigint;
    get statements(): bigint | undefined;
    /** @internal Exact native policy owner. */
    nativeHandle(): NativeQueryExecutionResources;
}
/** Stable names of the query limits a session can override. */
export type QueryLimitName = "canonical_bytes" | "canonical_depth" | "canonical_collection_len" | "canonical_string_bytes" | "selected_slots" | "bindings" | "predicate_nodes" | "predicate_depth" | "boolean_terms" | "allowed_cross_joins" | "order_terms" | "collection_order_terms" | "input_rows" | "input_bytes" | "output_name_bytes" | "semantic_id_bytes" | "diagnostic_bytes" | "remote_request_bytes";
/** Overrides of the canonical query limits, keyed by stable limit name. */
export type QueryLimitOverrides = Readonly<Partial<Record<QueryLimitName, bigint>>>;
/**
 * Query limits one generated session validates, encodes, and executes under.
 *
 * Rust admits the overrides: an unknown name or an unsupported value throws
 * here, before any session exists. A limit left out keeps its default.
 */
export declare class QueryLimits {
    #private;
    constructor(overrides?: QueryLimitOverrides);
    /** Stable names of every query limit. */
    names(): readonly string[];
    /** Effective value of one named limit. */
    get(name: QueryLimitName): bigint;
    /** @internal Exact native limits owner. */
    nativeHandle(): NativeQueryLimits;
}
/** Caller-owned cooperative cancellation for one or more query sessions. */
export declare class QueryCancellation {
    #private;
    constructor();
    cancel(): void;
    get isCancelled(): boolean;
    /** @internal Exact native cancellation owner. */
    nativeHandle(): NativeQueryCancellation;
    /** @internal Resolve when caller-owned cancellation is first requested. */
    cancelled(): Promise<void>;
    /** @internal Attach an abort side effect without exposing mutable native state. */
    onCancelled(listener: () => void): () => void;
}
/**
 * @internal A token cancelled when either `first` or `second` is; `second`
 * itself when there is no `first`.
 */
export declare function joinCancellation(first: QueryCancellation | undefined, second: QueryCancellation): QueryCancellation;
/** One caller-owned request/response exchange. No retry is performed. */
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
export declare class ProxyConnection {
    #private;
    /** Open a raw context that accepts one query, committed on the proxy host. */
    rawTransaction(kind?: import("./index.js").TransactionType): Promise<RawTransaction>;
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
    executeQuery(query: string, kind?: import("./index.js").TransactionType): Promise<RawValue>;
    private constructor();
    /** Configured delivery window, before the server ceiling is applied. */
    get admissionWindowMilliseconds(): bigint;
    /** Open `endpoint` under `authority`, fetch or pin its advertisement, and verify it. */
    static connect(authority: PlanAuthority, endpoint: string, options?: ProxyConnectionOptions): Promise<ProxyConnection>;
    /**
     * A handle over the same proxy connection whose `read` and `write` run
     * under `limits`. Limits only tighten: a dimension looser than this
     * handle's own (the connection's `answerLimits`) is clamped to it.
     */
    withLimits(limits: QueryExecutionResourceLimits): ProxyConnection;
    /**
     * A handle over the same proxy connection whose `read` and `write` answer
     * to `token`: cancelling it interrupts their statements and commits. A
     * handle derived again answers to every token on its way.
     */
    withCancellation(token: QueryCancellation): ProxyConnection;
    /** Fire a read plan in its own read transaction. */
    read<T>(plan: StepPlan<T, "read">): Promise<T>;
    /** Stage read plans in one read transaction; resolves to the results the block returns. */
    read<const S extends readonly StepStaged<unknown>[]>(block: (tx: StepTx<"read">) => S): Promise<StepResults<S>>;
    /** Fire a plan in its own write transaction and commit it. */
    write<T>(plan: StepPlan<T, StepKind>): Promise<T>;
    /** Stage plans in one write transaction and commit; resolves to the results the block returns. */
    write<const S extends readonly StepStaged<unknown>[]>(block: (tx: StepTx<StepKind>) => S): Promise<StepResults<S>>;
    /**
     * Fetch the server's schema-authority fingerprint (64 lowercase hex
     * characters) from `GET /v3/authority/fingerprint`, on demand. Compare it
     * with `PlanAuthority.authorityFingerprint` to ask whether a held copy is
     * current. No query path calls this: queries run and fail when the
     * schema changed (fail-then-catch).
     */
    authorityFingerprint(options?: {
        readonly cancellation?: QueryCancellation;
    }): Promise<string>;
    /**
     * Download the server's exact canonical schema-authority bytes from
     * `GET /v3/authority`, on demand and unverified: build with
     * `PlanAuthority.fromSchemaAuthority(bytes, fingerprint)` to verify them.
     * No query path calls this.
     */
    schemaAuthority(options?: {
        readonly cancellation?: QueryCancellation;
    }): Promise<Uint8Array>;
    /** Query policy tightened by the currently pinned staged server ceiling. */
    get queryLimits(): QueryLimits;
    /** The ceiling every terminal on this connection is constrained by. */
    get answerLimits(): QueryExecutionResourceLimits;
}
