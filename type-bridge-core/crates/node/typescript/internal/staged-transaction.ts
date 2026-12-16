import type { TimeoutMilliseconds } from "../timeouts.js";
import type { NativeStagedTransaction } from "./native.js";
import { planNativeCall, planNativePromise } from "./plan-internals.js";

/** Provider transaction kind; an omitted kind is inferred from staged writes. */
export type StagedTransactionKind = "read" | "write" | "schema";

/** Per-commit configuration. Omission keeps the 60000 ms default and collection off. */
export interface StagedTransactionOptions {
  /** Zero disables the execution deadline; negative values are rejected. */
  readonly timeoutMilliseconds?: TimeoutMilliseconds;
  readonly collectPhaseTimestamps?: boolean;
}

/**
 * The transaction `read` and `write` fire their step programs in, direct or
 * over the proxy. Nothing opens until `commit`; each commit is one atomic
 * provider transaction, and over the proxy one signed `query-remote/v3`
 * exchange. A lost proxy reply rejects with `commit_outcome_unknown`.
 */
export class StagedTransaction {
  readonly #native: NativeStagedTransaction;

  /** @internal */
  constructor(native: NativeStagedTransaction) {
    this.#native = native;
    Object.freeze(this);
  }

  /** @internal The native transaction step programs stage on. */
  nativeHandle(): NativeStagedTransaction { return this.#native; }

  /** Fire the staged stack; answers become visible only on success. */
  commit(): Promise<void> {
    return planNativePromise(planNativeCall(() => this.#native.commit()));
  }

  /** Discard staged work and make the transaction terminal. */
  close(): void {
    planNativeCall(() => this.#native.close());
  }
}
