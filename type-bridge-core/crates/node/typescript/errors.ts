import type { ErrorCategory, ErrorCode } from "./error-codes.js";
import { loadNative } from "./internal/native.js";

export type { ErrorCategory, ErrorCode } from "./error-codes.js";

/** One typed location inside a refused operation. */
export type ErrorPathSegment =
  | Readonly<{
      kind:
        | "request"
        | "plan"
        | "operation"
        | "predicate"
        | "output"
        | "provider_evidence"
        | "result"
        | "unknown";
    }>
  | Readonly<{
      kind: "argument" | "identifier" | "type" | "contract_field" | "contract_identity";
      value: string | Readonly<Record<string, unknown>>;
    }>
  | Readonly<{ kind: "field" | "role"; value: string | Readonly<Record<string, unknown>> }>
  | Readonly<{ kind: "index" | "binding" | "role_edge" | "output_slot"; value: number }>
  | Readonly<{ kind: "output_name"; value: string }>;

/** Named execution boundary, recorded on one process clock. */
export type ExecutionPhase = "fired" | "accepted" | "execution_started" | "db_write" | "before_commit" | "committed" | "failed";

/** Diagnostic-only timestamps; server and client anchors remain separate. */
export interface ExecutionTimeline {
  readonly anchor_unix_milliseconds: number;
  readonly stamps: readonly Readonly<{
    phase: ExecutionPhase;
    offset_milliseconds: number;
    statement_index?: number;
    failing_phase?: ExecutionPhase;
  }>[];
}

/** One deterministic detail of a refusal. Integer details are decimal strings. */
export type ErrorDetail =
  | Readonly<{ kind: "execution_timeline"; value: ExecutionTimeline }>
  | Readonly<{
      kind: "text" | "long" | "signed" | "unsigned" | "count" | "byte_count" | "query_identity" | "code";
      value: string;
    }>
  | Readonly<{ kind: "boolean"; value: boolean }>
  | Readonly<{ kind: "text_list" | "query_identity_list"; value: readonly string[] }>;

/** A value-free provider outcome, classified once by the Rust runtime. */
export interface Failure {
  readonly phase: "query" | "commit";
  readonly reason: "conflict" | "cardinality" | "unique" | "constraint" | "other" | null;
  readonly lockKind: "exclusive" | "require_deleted_key" | "deleting_required_key" | "unknown" | null;
  readonly annotation: "abstract" | "regex" | "range" | "values" | "distinct" | "unknown" | null;
  readonly opIndex: number | null;
  /** TypeDB's code, such as `STC2`. */
  readonly code: string | null;
}

/**
 * A TypeBridge refusal or failure. `category` and `code` are stable;
 * `message` is diagnostic text. `retrySafe` is false only when a commit
 * outcome is unknown: safe to retry does not mean likely to succeed.
 */
export class TypeBridgeError extends Error {
  override readonly name: string = "TypeBridgeError";

  /** @internal */
  constructor(
    readonly category: ErrorCategory,
    readonly code: ErrorCode,
    message: string,
    readonly path: readonly ErrorPathSegment[],
    readonly details: Readonly<Record<string, ErrorDetail>>,
    readonly failure: Readonly<Failure> | null,
    readonly retrySafe: boolean,
  ) {
    super(message);
  }

  /** `Name: code: message`, as Python's `str(error)` gives `code: message`. */
  override toString(): string {
    return `${this.name}: ${this.code}: ${this.message}`;
  }
}

/** The provider proves the transaction did not commit; nothing was stored. */
export class CommitRejected extends TypeBridgeError {
  override readonly name: string = "CommitRejected";
}

/** A concurrent commit won; run the whole transaction again on a fresh snapshot. */
export class CommitConflict extends CommitRejected {
  override readonly name: string = "CommitConflict";
}

/** The commit may have applied; reconcile state before repeating it. */
export class CommitOutcomeUnknown extends TypeBridgeError {
  override readonly name: string = "CommitOutcomeUnknown";
}

/**
 * A raw TypeQL query failed. `message` is the provider's text, verbatim;
 * `details` hold `status` and, for a provider refusal, `provider_code`.
 */
export class RawQueryError extends TypeBridgeError {
  override readonly name: string = "RawQueryError";
}

interface ErrorJson {
  readonly category: ErrorCategory;
  readonly code: ErrorCode;
  readonly message: string;
  readonly path: readonly ErrorPathSegment[];
  readonly details: Readonly<Record<string, ErrorDetail>>;
  readonly failure: Readonly<{
    phase: Failure["phase"];
    reason: Failure["reason"];
    lock_kind: Failure["lockKind"];
    annotation: Failure["annotation"];
    op_index: number | null;
    code: string | null;
  }> | null;
  readonly commit_failure: "rejected" | "conflict" | "outcome_unknown" | null;
  readonly retry_safe: boolean;
}

const RAW_PREFIX = "typebridge.raw:";

function errorJson(text: string): ErrorJson | null {
  let payload: unknown;
  try {
    payload = JSON.parse(text);
  } catch {
    return null;
  }
  const candidate = payload as Partial<ErrorJson> | null;
  return candidate !== null &&
    typeof candidate === "object" &&
    typeof candidate.category === "string" &&
    typeof candidate.code === "string" &&
    typeof candidate.message === "string" &&
    typeof candidate.retry_safe === "boolean"
    ? (candidate as ErrorJson)
    : null;
}

/** @internal Build the error a native error form names. */
export function typeBridgeError(json: ErrorJson, raw = false): TypeBridgeError {
  const failure = json.failure === null
    ? null
    : Object.freeze({
        phase: json.failure.phase,
        reason: json.failure.reason,
        lockKind: json.failure.lock_kind,
        annotation: json.failure.annotation,
        opIndex: json.failure.op_index,
        code: json.failure.code,
      });
  const type = json.commit_failure === "conflict"
    ? CommitConflict
    : json.commit_failure === "rejected"
      ? CommitRejected
      : json.commit_failure === "outcome_unknown"
        ? CommitOutcomeUnknown
        : raw
          ? RawQueryError
          : TypeBridgeError;
  return new type(json.category, json.code, json.message, json.path, json.details, failure, json.retry_safe);
}

/** @internal A native error as the TypeBridge error it carries; other errors unchanged. */
export function nativeError(error: unknown): unknown {
  if (!(error instanceof Error)) return error;
  const raw = error.message.startsWith(RAW_PREFIX);
  const json = errorJson(raw ? error.message.slice(RAW_PREFIX.length) : error.message);
  return json === null ? error : typeBridgeError(json, raw);
}

/**
 * @internal The error for a table code, for host code to throw; `message`
 * replaces the table text when the site has a more specific one.
 */
export function tableError(code: ErrorCode, message?: string): TypeBridgeError {
  const json = errorJson(loadNative().errorJson(code, message ?? null));
  if (json === null) return tableError("internal_failure", `${code} is not a TypeBridge error code`);
  return typeBridgeError(json);
}
