import { nativeError } from "../errors.js";
import { loadNative } from "./native.js";
import type { NativeQueryLimits } from "./native.js";
/** Shared, package-private machinery for plan facades. */

declare const nativePlanAuthorityKind: unique symbol;

/** Opaque N-API authority. Public callers use the stable PlanAuthority class. */
export interface NativePlanAuthority {
  readonly [nativePlanAuthorityKind]: "plan-authority";
  withQueryLimits(queryLimits: NativeQueryLimits): NativePlanAuthority;
  readonly authorityFingerprint: string | null | undefined;
}


const planAuthorityHandles = new WeakMap<object, NativePlanAuthority>();

export function registerPlanAuthorityHandle(
  authority: object,
  native: NativePlanAuthority,
): void {
  planAuthorityHandles.set(authority, native);
}

export function planAuthorityHandle(
  authority: object,
): NativePlanAuthority | undefined {
  return planAuthorityHandles.get(authority);
}

/** Run a synchronous native call; a native refusal throws its `TypeBridgeError`. */
export function planNativeCall<Result>(operation: () => Result): Result {
  try {
    return operation();
  } catch (error) {
    throw nativeError(error);
  }
}

/** Await a native promise; a native refusal rejects with its `TypeBridgeError`. */
export async function planNativePromise<Result>(
  promise: Promise<Result>,
): Promise<Result> {
  try {
    return await promise;
  } catch (error) {
    throw nativeError(error);
  }
}

/** Decode staged data integer tokens as bigint; count envelopes remain number. */
export function decodePlanAnswer(json: string): unknown {
  return planNativeCall(() => loadNative().planAnswerValue(json));
}
