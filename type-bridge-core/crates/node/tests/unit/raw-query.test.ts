import assert from "node:assert/strict";
import test from "node:test";
import { CommitOutcomeUnknown, RawQueryError } from "../../typescript/errors.js";
import { planNativeCall, planNativePromise } from "../../typescript/internal/plan-internals.js";
import { RawTransaction } from "../../typescript/raw-query.js";

const unknownCommit = {
  category: "transaction", code: "commit_outcome_unknown", message: "exact provider message",
  path: [], details: {
    status: { kind: "count", value: "503" },
    provider_code: { kind: "text", value: "CONNECTION" },
  },
  failure: null, commit_failure: "outcome_unknown", retry_safe: false,
};
const providerRefusal = {
  ...unknownCommit, category: "provider", code: "provider_operation_failed",
  message: "provider text", details: { status: { kind: "count", value: "400" },
    provider_code: { kind: "text", value: "INF2" } },
  commit_failure: null, retry_safe: true,
};
const rawError = (form: object) => new Error(`typebridge.raw:${JSON.stringify(form)}`);

test("raw failures keep the provider's text and code; a raw commit is a commit failure", async () => {
  const unknown = (error: unknown): boolean => {
    assert.ok(error instanceof CommitOutcomeUnknown);
    assert.equal(error.code, "commit_outcome_unknown");
    assert.equal(error.message, "exact provider message");
    assert.equal(error.retrySafe, false);
    assert.deepEqual(error.details["provider_code"], { kind: "text", value: "CONNECTION" });
    return true;
  };
  assert.throws(() => planNativeCall(() => { throw rawError(unknownCommit); }), unknown);
  await assert.rejects(planNativePromise(Promise.reject(rawError(unknownCommit))), unknown);
  assert.throws(() => planNativeCall(() => { throw rawError(providerRefusal); }), (error: unknown) =>
    error instanceof RawQueryError && error.code === "provider_operation_failed" && error.message === "provider text");
  const ordinary = new TypeError("not a raw error");
  assert.throws(() => planNativeCall(() => { throw ordinary; }), (error: unknown) => error === ordinary);
});

test("raw facade preserves native answers and delegates explicit completion", async () => {
  const calls: string[] = [];
  const answer = { answers: [{ min: -9223372036854775808n, max: 9223372036854775807n, safe: 7, double: 1.25 }] };
  const transaction = new RawTransaction({
    async executeQuery(query) { calls.push(query); return answer; },
    async commit() { calls.push("commit"); },
    async rollback() { calls.push("rollback"); },
    async close() { calls.push("close"); },
  });
  assert.equal(await transaction.executeQuery("  exact TypeQL;\n"), answer);
  await transaction.commit();
  await transaction.rollback();
  await transaction.close();
  assert.deepEqual(calls, ["  exact TypeQL;\n", "commit", "rollback", "close"]);
});


test("legacy manager transaction exposes no raw query method", async () => {
  const { TransactionContext } = await import("../../typescript/internal/index.js");
  assert.equal("query" in TransactionContext.prototype, false);
  assert.equal(typeof RawTransaction.prototype.executeQuery, "function");
});


test("raw facades raise contract refusals as TypeBridgeError", async () => {
  const { TypeBridgeError } = await import("../../typescript/errors.js");
  const form = { category: "invalid_input", code: "transaction_type_mismatch", message: "invalid transaction kind",
    path: [], details: {}, failure: null, commit_failure: null, retry_safe: true };
  const refusal = () => Object.assign(new Error(JSON.stringify(form)), { code: "InvalidArg" });
  const check = (error: unknown) => error instanceof TypeBridgeError && error.code === "transaction_type_mismatch";
  assert.throws(() => planNativeCall(() => { throw refusal(); }), check);
  await assert.rejects(planNativePromise(Promise.reject(refusal())), check);
});
