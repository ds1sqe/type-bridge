import assert = require("node:assert/strict");
import test = require("node:test");

type NativeCall = (...args: unknown[]) => unknown;

const validError = Object.freeze({
  category: "invalid_plan",
  code: "query_plan_match_not_first",
  message: "fixture diagnostic",
  path: [
    { kind: "field", value: "patterns" },
    { kind: "index", value: 2 },
    { kind: "identifier", value: "person" },
  ],
  details: {
    boolean: { kind: "boolean", value: true },
    long: { kind: "long", value: "-9223372036854775808" },
    text: { kind: "text", value: "context" },
    text_list: { kind: "text_list", value: ["a", "b"] },
  },
  failure: null,
  commit_failure: null,
  retry_safe: true,
});

test("TypeBridgeError takes the core's error form as given", async (context) => {
  const nativePath = process.env["TYPE_BRIDGE_NODE_NATIVE_PATH"];
  assert.ok(nativePath, "native test path");

  // Each unit file runs in its own process. Patch before importing the public
  // facade so this test can exercise its native-error projection directly.
  // eslint-disable-next-line @typescript-eslint/no-require-imports
  const raw = require(nativePath) as Record<string, NativeCall>;
  const original = raw["planAuthority"];
  assert.ok(original, "raw planAuthority");
  let payload: unknown = validError;
  raw["planAuthority"] = (): never => {
    throw new Error(JSON.stringify(payload));
  };
  context.after(() => {
    raw["planAuthority"] = original;
  });

  const { PlanAuthority, TypeBridgeError } = await import("../../typescript/index.js");
  const invoke = () => new PlanAuthority(Buffer.from([0]), "scope", "profile");

  assert.throws(invoke, (error: unknown) => {
    assert.ok(error instanceof TypeBridgeError);
    assert.equal(error.name, "TypeBridgeError");
    assert.equal(error.category, validError.category);
    assert.equal(error.code, validError.code);
    assert.equal(error.message, validError.message);
    assert.deepEqual(error.path, validError.path);
    assert.deepEqual(error.details, validError.details);
    assert.equal(error.failure, null);
    assert.equal(error.retrySafe, true);
    return true;
  });

  // Messages that are not an error form stay plain errors.
  for (const unformed of [{ message: "not a diagnostic" }, ["category", "code"]]) {
    payload = unformed;
    assert.throws(invoke, (error: unknown) => {
      assert.ok(error instanceof Error);
      assert.ok(!(error instanceof TypeBridgeError));
      assert.equal(error.message, JSON.stringify(unformed));
      return true;
    });
  }
});
