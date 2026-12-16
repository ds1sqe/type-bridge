"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");

function nativeLibraryName() {
  switch (process.platform) {
    case "linux":
      return "libtype_bridge_node.so";
    case "darwin":
      return "libtype_bridge_node.dylib";
    case "win32":
      return "type_bridge_node.dll";
    default:
      throw new Error(`unsupported native test platform: ${process.platform}`);
  }
}

let cachedNative = null;

function loadNative() {
  if (cachedNative !== null) {
    return cachedNative;
  }

  const source = path.resolve(
    __dirname,
    process.env.CARGO_TARGET_DIR ? path.resolve(process.env.CARGO_TARGET_DIR) : path.resolve(__dirname, "../../../target"),
    "debug",
    nativeLibraryName(),
  );
  assert.ok(
    fs.existsSync(source),
    `native artifact missing at ${source}; run cargo build -p type-bridge-node --features contract-test-adapter`,
  );
  const tempDir = path.resolve(__dirname, "../../../../tmp/node-native-contract");
  fs.mkdirSync(tempDir, { recursive: true });
  const loadable = path.join(tempDir, "type_bridge_node.node");
  fs.copyFileSync(source, loadable);
  cachedNative = require(loadable);
  return cachedNative;
}

function foundationBytes() {
  const fixture = fs.readFileSync(
    path.resolve(
      __dirname,
      "../../contract/tests/fixtures/foundation-probe-v1.json",
    ),
    "utf8",
  ).trimEnd();
  return Buffer.from(fixture, "utf8");
}

test("contract foundation bytes round-trip without JS numeric coercion", () => {
  const native = loadNative();
  const input = foundationBytes();
  const output = native.__roundTripContractFoundation(input);

  assert.ok(Buffer.isBuffer(output));
  assert.deepEqual(output, input);
  const decoded = JSON.parse(output.toString("utf8"));
  assert.equal(decoded.long.value, "9007199254740993");
  assert.equal(typeof decoded.long.value, "string");
  assert.deepEqual(decoded.cardinality, {
    kind: "cardinality",
    max: "unbounded",
    min: "0",
  });
  assert.deepEqual(decoded.capabilities, [
    "query.given-multi-row",
    "schema.annotations",
  ]);
  assert.deepEqual(decoded.type_id, { kind: "entity", label: "person" });
  assert.equal(decoded.fingerprint.algorithm, "sha256");
});

test("contract adapter rejects noncanonical and numeric-long inputs", () => {
  const native = loadNative();
  const canonical = foundationBytes().toString("utf8");

  assert.throws(
    () => native.__roundTripContractFoundation(Buffer.from(` ${canonical}`)),
    /non_canonical_json/,
  );
  assert.throws(
    () => native.__roundTripContractFoundation(Buffer.from(
      canonical.replace('"value":"9007199254740993"', '"value":9007199254740993'),
    )),
    /invalid_canonical_value/,
  );
});

test("projection recording adapter exposes real databases and exact counters", () => {
  const native = loadNative();
  const authority = native.__newProjectionRecordingAuthority();
  const fixture = new native.__ProjectionRecordingFixture("[]", authority);
  const database = fixture.takeDatabase();

  assert.equal(database.databaseName(), "projection-recording");
  assert.deepEqual(JSON.parse(fixture.countersJson()), {
    opens: [],
    queries: [],
    commits: 0,
    rollbacks: 0,
    closes: 0,
  });
  assert.throws(() => fixture.takeDatabase());
});


test("native context closes after rollback", () => {
  const native = loadNative();
  const fixture = new native.__ProjectionRecordingFixture('[{"Rows":[]},{"Rows":[]}]', native.__newProjectionRecordingAuthority());
  const database = fixture.takeDatabase();
  const transaction = database.transaction("write");
  transaction.rollback();
  transaction.close();
  const counters = JSON.parse(fixture.countersJson());
  assert.deepEqual(counters.opens, ["write"]);
  assert.equal(counters.queries.length, 0);
  assert.equal(counters.rollbacks, 1);
  assert.equal(counters.commits, 0);
  assert.equal(counters.closes, 1);
});


test("provider commit conflict retains typed data through the native Node transaction", () => {
  const native = loadNative();
  const fixture = new native.__ProjectionRecordingFixture("[]", native.__newProjectionRecordingAuthority(), "conflict");
  const transaction = fixture.takeDatabase().transaction("write");
  assert.throws(() => transaction.commit(), (error) => {
    const diagnostic = JSON.parse(error.message);
    assert.equal(diagnostic.failure.phase, "commit");
    assert.equal(diagnostic.failure.reason, "conflict");
    assert.equal(diagnostic.failure.lock_kind, "exclusive");
    // Retry safety is the error's, not the failure record's.
    assert.equal(diagnostic.commit_failure, "conflict");
    assert.equal(diagnostic.retry_safe, true);
    assert.equal("retry_safe" in diagnostic.failure, false);
    return true;
  });
  const counters = JSON.parse(fixture.countersJson());
  assert.equal(counters.commits, 1);
  assert.equal(counters.rollbacks, 0);
});
