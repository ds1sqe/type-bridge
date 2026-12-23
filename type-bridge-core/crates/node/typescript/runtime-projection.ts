/// <reference types="node" preserve="true" />
/** The connection policy and the proxy connection of generated packages. */
export type { TimeoutMilliseconds } from "./timeouts.js";
import { bindStepPackage, connectionPackages, fireSteps, type Kind as StepKind, type Plan as StepPlan, type Results as StepResults, type Staged as StepStaged, type Tx as StepTx } from "./steps.js";
import { normalizeTimeoutMilliseconds, type TimeoutMilliseconds } from "./timeouts.js";
import { RawTransaction, type RawValue } from "./raw-query.js";
import type { PlanAuthority } from "./index.js";
import { loadNative } from "./internal/native.js";
import type {
  NativeProxyConnection,
  NativeQueryCancellation,
  NativeQueryExecutionResources,
  NativeQueryLimits,
} from "./internal/native.js";
import { ownedByteSnapshot } from "./owned-bytes.js";
import { planAuthorityHandle, planNativeCall, planNativePromise } from "./internal/plan-internals.js";
import { handleCancellation, registerCancellation, registerProxyHandle } from "./internal/runtime-handles.js";
import { proxyTransaction } from "./internal/staging.js";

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

/**
 * @internal A token cancelled when either `first` or `second` is; `second`
 * itself when there is no `first`.
 */
export function joinCancellation(first: QueryCancellation | undefined, second: QueryCancellation): QueryCancellation {
  if (first === undefined) return second;
  const joined = new QueryCancellation();
  first.onCancelled(() => joined.cancel());
  second.onCancelled(() => joined.cancel());
  return joined;
}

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
export class ProxyConnection {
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
    registerProxyHandle(this, native);
    Object.freeze(this);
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
   * A handle over the same proxy connection whose `read` and `write` run
   * under `limits`. Limits only tighten: a dimension looser than this
   * handle's own (the connection's `answerLimits`) is clamped to it.
   */
  withLimits(limits: QueryExecutionResourceLimits): ProxyConnection {
    const derived = new ProxyConnection(planNativeCall(() => this.#native.withAnswerLimits(limits.nativeHandle())));
    registerCancellation(derived, handleCancellation(this));
    return bindStepPackage(derived, connectionPackages.get(this));
  }

  /**
   * A handle over the same proxy connection whose `read` and `write` answer
   * to `token`: cancelling it interrupts their statements and commits. A
   * handle derived again answers to every token on its way.
   */
  withCancellation(token: QueryCancellation): ProxyConnection {
    const derived = new ProxyConnection(this.#native);
    registerCancellation(derived, joinCancellation(handleCancellation(this), token));
    return bindStepPackage(derived, connectionPackages.get(this));
  }

  /** Fire a read plan in its own read transaction. */
  read<T>(plan: StepPlan<T, "read">): Promise<T>;
  /** Stage read plans in one read transaction; resolves to the results the block returns. */
  read<const S extends readonly StepStaged<unknown>[]>(block: (tx: StepTx<"read">) => S): Promise<StepResults<S>>;
  read(target: unknown): Promise<unknown> {
    return fireSteps((kind) => proxyTransaction(this, kind), "read", target, connectionPackages.get(this), this.#native.givenQueryLimits);
  }

  /** Fire a plan in its own write transaction and commit it. */
  write<T>(plan: StepPlan<T, StepKind>): Promise<T>;
  /** Stage plans in one write transaction and commit; resolves to the results the block returns. */
  write<const S extends readonly StepStaged<unknown>[]>(block: (tx: StepTx<StepKind>) => S): Promise<StepResults<S>>;
  write(target: unknown): Promise<unknown> {
    return fireSteps((kind) => proxyTransaction(this, kind), "write", target, connectionPackages.get(this), this.#native.givenQueryLimits);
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


}

