// Run in the generated fixture so imports resolve exactly as they do for consumers.
import { readFileSync, readdirSync } from "node:fs";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";

export function checkPublicTypes(stage, nodePackage, packages) {
  const ts = createRequire(join(nodePackage, "package.json"))("typescript");
  let reviewedAny = 0;
  for (const directory of [nodePackage, ...packages]) {
    const dist = join(directory, "dist");
    const entries = directory === nodePackage ? [] : [
      ["schema.d.ts:SEMANTIC_SCHEMA_FINGERPRINT", "11.1"],
      ["schema.d.ts:PROJECTION_FINGERPRINT", "11.1"],
    ];
    const allowed = new Map(entries);
    for (const [symbol, owner] of allowed) {
      if (!/^11\.\d+$/.test(owner)) throw new Error(`missing owner minor for ${symbol}`);
    }
    reviewedAny += allowed.size;
    for (const filename of readdirSync(dist, { recursive: true }).filter(name => name.endsWith(".d.ts"))) {
      const file = ts.createSourceFile(filename, readFileSync(join(dist, filename), "utf8"), ts.ScriptTarget.Latest, true);
      function visit(node) {
        if (node.kind === ts.SyntaxKind.AnyKeyword) {
          const key = filename + ":" + node.parent.name?.getText(file);
          if (!allowed.delete(key)) throw new Error(`unexpected public any in ${directory}/${filename}: ${node.parent.getText(file)}`);
        }
        ts.forEachChild(node, visit);
      }
      visit(file);
    }
    if (allowed.size) throw new Error(`stale public any allowlist: ${[...allowed]}`);
  }

  const config = ts.readConfigFile(join(stage, "tsconfig.json"), ts.sys.readFile);
  const { options } = ts.parseJsonConfigFileContent(config.config, ts.sys, stage);
  const negative = resolve(stage, "negative.ts");
  const host = ts.createCompilerHost(options);
  const read = host.readFile;
  host.readFile = path => path === negative ? read(path)?.replaceAll("@ts-expect-error", "expected diagnostic") : read(path);
  const expected = [];
  const lines = read(negative).split("\n");
  lines.forEach((line, index) => {
    if (line.includes("@ts-expect-error")) {
      const code = /@ts-expect-error TS(\d+)/.exec(line);
      if (!code) throw new Error(`missing diagnostic code on negative.ts:${index + 1}`);
      expected.push(`${index + 2}:TS${code[1]}`);
    }
  });
  const program = ts.createProgram([negative], options, host);
  const actual = ts.getPreEmitDiagnostics(program).map(d => {
    if (d.file?.fileName !== negative) throw new Error(ts.flattenDiagnosticMessageText(d.messageText, "\n"));
    return `${d.file.getLineAndCharacterOfPosition(d.start).line + 1}:TS${d.code}`;
  });
  if (actual.sort().join("\n") !== expected.sort().join("\n")) {
    throw new Error(`When fixing a TS known-gap, remove its probe entry in scripts/ci/public_any_allowlist.json and pin the expected diagnostic in negative.ts.\nnegative.ts diagnostic mismatch\nexpected ${expected}\nreceived ${actual}`);
  }
  console.log(`Public declarations: ${reviewedAny} reviewed any occurrences (generated declarations); ${expected.length} pinned negative diagnostics`);
}
