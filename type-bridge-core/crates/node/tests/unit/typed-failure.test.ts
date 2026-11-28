import assert = require("node:assert/strict");
import test = require("node:test");
import { CommitConflict, CommitRejected, TypeBridgeError } from "../../typescript/errors.js";
import { planNativeCall } from "../../typescript/internal/plan-internals.js";

test("a native commit conflict is a CommitConflict with an immutable typed failure", () => {
  const failure = { phase: "commit", reason: "conflict", lock_kind: "exclusive",
    annotation: null, op_index: null, code: "STC2" };
  try {
    planNativeCall(() => { throw new Error(JSON.stringify({
      category: "transaction", code: "commit_definitely_aborted",
      message: "The provider proves that the transaction did not commit",
      path: [], details: {}, failure, commit_failure: "conflict", retry_safe: true })); });
    assert.fail("native error must propagate");
  } catch (error) {
    assert.ok(error instanceof CommitConflict);
    assert.ok(error instanceof CommitRejected);
    assert.ok(error instanceof TypeBridgeError);
    assert.equal(error.code, "commit_definitely_aborted");
    assert.equal(error.retrySafe, true);
    assert.deepEqual(error.failure, {
      phase: "commit", reason: "conflict", lockKind: "exclusive",
      annotation: null, opIndex: null, code: "STC2",
    });
    assert.ok(Object.isFrozen(error.failure));
  }
});
