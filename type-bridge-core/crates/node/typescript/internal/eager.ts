import type { Database, NativeTransactionContext, TransactionType } from "../index.js";
import { planNativeCall } from "./plan-internals.js";
import { registerTransactionHandle, rustDatabaseHandle } from "./runtime-handles.js";

const TRANSACTION_CONSTRUCTOR = Symbol("TransactionContext");

/** An eager transaction borrowed by managers and the query session. */
export class TransactionContext {
  readonly #native: NativeTransactionContext;

  private constructor(
    native: NativeTransactionContext,
    token: typeof TRANSACTION_CONSTRUCTOR,
  ) {
    if (token !== TRANSACTION_CONSTRUCTOR) {
      throw new TypeError(
        "TransactionContext values are created by eagerTransaction()",
      );
    }
    this.#native = native;
    registerTransactionHandle(this, native);
  }

  commit(): void {
    planNativeCall(() => this.#native.commit());
  }

  /** Roll back writes and keep this transaction usable. */
  rollback(): void {
    planNativeCall(() => this.#native.rollback());
  }

  close(): void {
    planNativeCall(() => this.#native.close());
  }

  transactionType(): TransactionType {
    return planNativeCall(() => this.#native.transactionType());
  }
}

/** Open an eager transaction on `database` for managers and the query session. */
export function eagerTransaction(
  database: Database,
  transactionType: TransactionType = "read",
): TransactionContext {
  const native = rustDatabaseHandle(database);
  if (native === undefined) throw new TypeError("an eager transaction needs a type-bridge Database");
  return createRustTransactionContext(planNativeCall(() => native.transaction(transactionType)));
}

function createRustTransactionContext(
  native: NativeTransactionContext,
): TransactionContext {
  const Constructor = TransactionContext as unknown as new (
    native: NativeTransactionContext,
    token: typeof TRANSACTION_CONSTRUCTOR,
  ) => TransactionContext;
  return new Constructor(native, TRANSACTION_CONSTRUCTOR);
}
