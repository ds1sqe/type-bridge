import type { NativeQueryLimits } from "./native.js";
/** Shared, package-private machinery for plan facades. */
declare const nativePlanAuthorityKind: unique symbol;
/** Opaque N-API authority. Public callers use the stable PlanAuthority class. */
export interface NativePlanAuthority {
    readonly [nativePlanAuthorityKind]: "plan-authority";
    withQueryLimits(queryLimits: NativeQueryLimits): NativePlanAuthority;
    readonly authorityFingerprint: string | null | undefined;
}
export declare function registerPlanAuthorityHandle(authority: object, native: NativePlanAuthority): void;
export declare function planAuthorityHandle(authority: object): NativePlanAuthority | undefined;
/** Run a synchronous native call; a native refusal throws its `TypeBridgeError`. */
export declare function planNativeCall<Result>(operation: () => Result): Result;
/** Await a native promise; a native refusal rejects with its `TypeBridgeError`. */
export declare function planNativePromise<Result>(promise: Promise<Result>): Promise<Result>;
/** Decode staged data integer tokens as bigint; count envelopes remain number. */
export declare function decodePlanAnswer(json: string): unknown;
export {};
