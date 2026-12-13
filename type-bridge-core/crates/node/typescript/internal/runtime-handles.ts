import type {
  NativeDatabase,
  NativeTransactionContext,
  Database,
  MigrationTransaction,
} from "../index.js";
import type { TransactionContext } from "./eager.js";
import type { QueryCancellation } from "../runtime-projection.js";

const databaseHandles = new WeakMap<object, NativeDatabase>();
const transactionHandles = new WeakMap<object, NativeTransactionContext>();

/** @internal Reject structurally forged execution connections. */
export function isRegisteredConnection(
  connection: unknown,
): connection is Database | TransactionContext | MigrationTransaction {
  if (
    connection === null ||
    (typeof connection !== "object" && typeof connection !== "function")
  ) {
    return false;
  }
  return databaseHandles.has(connection) || transactionHandles.has(connection);
}

/** @internal Retain an opaque native database handle. */
export function registerDatabaseHandle(
  database: Database,
  native: NativeDatabase,
): void {
  databaseHandles.set(database, native);
}

/** @internal Retain an opaque borrowed transaction handle. */
export function registerTransactionHandle(
  transaction: TransactionContext | MigrationTransaction,
  native: NativeTransactionContext,
): void {
  transactionHandles.set(transaction, native);
}

/** @internal Resolve database ownership for generated execution. */
export function rustDatabaseHandle(
  connection: Database | TransactionContext | MigrationTransaction,
): NativeDatabase | undefined {
  return databaseHandles.get(connection);
}

/** @internal Resolve borrowed transaction ownership for generated execution. */
export function rustTransactionHandle(
  connection: Database | TransactionContext | MigrationTransaction,
): NativeTransactionContext | undefined {
  return transactionHandles.get(connection);
}

const proxyHandles = new WeakMap<object, import("./native.js").NativeProxyConnection>();

/** @internal Retain a proxy connection's native handle. */
export function registerProxyHandle(proxy: object, native: import("./native.js").NativeProxyConnection): void {
  proxyHandles.set(proxy, native);
}

/** @internal A proxy connection's native handle, if `proxy` is one. */
export function proxyHandle(proxy: unknown): import("./native.js").NativeProxyConnection | undefined {
  return typeof proxy === "object" && proxy !== null ? proxyHandles.get(proxy) : undefined;
}

const cancellations = new WeakMap<object, QueryCancellation>();

/** @internal Make a derived handle's statements answer to `token`. */
export function registerCancellation(handle: object, token: QueryCancellation | undefined): void {
  if (token !== undefined) cancellations.set(handle, token);
}

/** @internal The token a handle's statements answer to, if any. */
export function handleCancellation(handle: object): QueryCancellation | undefined {
  return cancellations.get(handle);
}
