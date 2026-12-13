/**
 * Staged transactions behind `read`/`write` and the legacy surfaces: not
 * public, since a plan's block form is the one way to stage.
 */
import { tableError } from "../errors.js";
import type { Database } from "../index.js";
import type { QueryCancellation } from "../runtime-projection.js";
import { normalizeTimeoutMilliseconds } from "../timeouts.js";
import { planNativeCall, planNativePromise } from "./plan-internals.js";
import { handleCancellation, proxyHandle, rustDatabaseHandle } from "./runtime-handles.js";
import { StagedTransaction, type StagedTransactionKind, type StagedTransactionOptions } from "./staged-transaction.js";

/** A deferred staged transaction on a direct database; nothing opens until commit. */
export function stagedTransaction(
  database: Database,
  kind?: StagedTransactionKind,
  options: StagedTransactionOptions = {},
): StagedTransaction {
  const native = rustDatabaseHandle(database);
  if (native === undefined) throw new TypeError("a staged transaction needs a type-bridge Database");
  if (!database.isConnected()) throw tableError("query_resource_closed");
  return new StagedTransaction(planNativeCall(() =>
    native.stagedTransaction(
      kind,
      normalizeTimeoutMilliseconds(options.timeoutMilliseconds),
      options.collectPhaseTimestamps,
      handleCancellation(database)?.nativeHandle(),
    )));
}

/** A staged transaction over a proxy; its commit is one signed `query-remote/v3` exchange. */
export async function proxyTransaction(
  proxy: object,
  kind?: StagedTransactionKind,
  options: { readonly cancellation?: QueryCancellation } = {},
): Promise<StagedTransaction> {
  const native = proxyHandle(proxy);
  if (native === undefined) throw new TypeError("a proxy transaction needs a type-bridge ProxyConnection");
  return new StagedTransaction(await planNativePromise(planNativeCall(() =>
    native.transaction(kind, (options.cancellation ?? handleCancellation(proxy))?.nativeHandle()))));
}
