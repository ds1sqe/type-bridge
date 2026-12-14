/// <reference types="node" preserve="true" />
/** @internal Generated-package plumbing: projection install, codecs and connections. */
import type { TimeoutMilliseconds } from "../timeouts.js";
import { normalizeTimeoutMilliseconds } from "../timeouts.js";
import {
  createRustDatabaseFromNative,
  PlanAuthority,
  type NativeDatabase,
  type Database,
} from "../index.js";
import type { QueryCancellation, QueryExecutionResourceLimits, QueryLimits } from "../runtime-projection.js";
import { loadNative } from "./native.js";
import type {
  NativeQueryCancellation,
  NativeQueryExecutionResources,
  NativeQueryLimits,
} from "./native.js";
import { ownedByteSnapshot } from "../owned-bytes.js";
import { planNativeCall, registerPlanAuthorityHandle } from "./plan-internals.js";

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
}

export interface GeneratedSchemaAuthorityInstall {
  readonly schemaAuthorityJson: string;
  readonly semanticFingerprintJson: string;
}

/** @internal The error for a table code, for generated packages to throw. */
export { tableError } from "../errors.js";

/** @internal Preserve structured SDK diagnostics from a generated package's N-API calls. */
export function nativeCall<Result>(operation: () => Result): Result {
  return planNativeCall(operation);
}

function recordCodecCall<Result>(operation: () => Result): Result {
  try {
    return planNativeCall(operation);
  } catch (error) {
    if (error instanceof Error && "code" in error && error.code === "InvalidArg") {
      throw new TypeError(error.message, { cause: error });
    }
    throw error;
  }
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
  validateAttributeValueJson(typeKey: string, valueJson: string, owns?: string | null, check?: "domain" | "attribute" | "field"): string;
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
  createFromJson(typeKey: string, json: string): string;
  snapshotToJson(typeKey: string, valueJson: string): string;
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

  /** @internal Validate one generated attribute scalar against projected constraints. */
  validateAttributeValueJson(
    typeKey: string, valueJson: string, owns: string | null = null, check: "domain" | "attribute" | "field" = "attribute",
  ): string {
    return planNativeCall(() => this.#native.validateAttributeValueJson(typeKey, valueJson, owns, check));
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

  /** @internal Load one create wire from label-keyed fetch JSON through the core loader. */
  createFromJson(typeKey: string, json: string): string {
    return planNativeCall(() => this.#native.createFromJson(typeKey, json));
  }

  /** @internal Print one hydrated model wire as the JSON `fetch { $x.* }` prints. */
  snapshotToJson(typeKey: string, valueJson: string): string {
    return planNativeCall(() => this.#native.snapshotToJson(typeKey, valueJson));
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
    return recordCodecCall(() => this.#native.encodeRecordJsonControlled(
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
    return recordCodecCall(() => this.#native.decodeRecordJsonControlled(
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

}

/** Verify and install one generated package's exact projection evidence. */
export function installRuntimeProjection(input: RuntimeProjectionInstall): InstalledRuntimeProjection {
  const native = loadNative();
  return new InstalledRuntimeProjection(planNativeCall(() => new native.NodeRuntimeProjection(
    input.projectionJson,
    input.semanticFingerprintJson,
    input.projectionFingerprintJson,
    JSON.stringify(input.bindings),
    input.schemaAuthorityJson,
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
