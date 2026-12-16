import assert = require("node:assert/strict");
import fs = require("node:fs");
import path = require("node:path");
import test = require("node:test");

// TypeScript half of tests/contracts/error-codes.json: typescript/error-codes.ts
// is rendered from the core code table's JSON. Run with
// TYPE_BRIDGE_UPDATE_ERROR_CODES=1 to rewrite it.
type Corpus = Readonly<{ categories: readonly string[]; codes: readonly Readonly<{ code: string }>[] }>;

const packageRoot = process.cwd();
const repositoryRoot = path.resolve(packageRoot, "../../..");
const corpus = JSON.parse(
  fs.readFileSync(path.join(repositoryRoot, "tests/contracts/error-codes.json"), "utf8"),
) as Corpus;
const modulePath = path.join(packageRoot, "typescript/error-codes.ts");

function union(name: string, values: readonly string[]): string {
  return `export type ${name} =\n${values.map((value) => `  | "${value}"`).join("\n")};\n`;
}

function rendered(): string {
  return (
    "// The TypeBridge error categories and codes. Rendered from\n" +
    "// tests/contracts/error-codes.json by tests/unit/error-codes.test.ts; do not edit.\n\n" +
    union("ErrorCategory", corpus.categories) +
    "\n" +
    union("ErrorCode", corpus.codes.map((entry) => entry.code))
  );
}

test("error-codes.ts is rendered from the core code table", () => {
  if (process.env.TYPE_BRIDGE_UPDATE_ERROR_CODES) {
    fs.writeFileSync(modulePath, rendered());
    return;
  }
  assert.equal(
    fs.readFileSync(modulePath, "utf8"),
    rendered(),
    "typescript/error-codes.ts is stale; rerun with TYPE_BRIDGE_UPDATE_ERROR_CODES=1",
  );
});
