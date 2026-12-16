import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";
import { createRequire } from "node:module";
import { pathToFileURL } from "node:url";

const config = JSON.parse(fs.readFileSync(process.argv[2], "utf8"));
const require = createRequire(path.join(config.nodeModels, "package.json"));
const mod = require("@type-bridge/node");
// 3.0 keeps the query session behind the generated package's legacy entry.
const legacyEntry = path.join(config.nodeModels, "dist/legacy.js");
const m = await import(pathToFileURL(fs.existsSync(legacyEntry) ? legacyEntry : path.join(config.nodeModels, "dist/index.js")).href);
const { queries } = await import(pathToFileURL(path.join(config.nodeModels, "dist/queries.js")).href);
// The root-rows read as step values instead of the query session (head only).
const steps = config.version === "head-steps" || (process.env.TYPE_BRIDGE_PERF_SURFACE === "steps" && config.version !== "2.3.3")
  ? await import(pathToFileURL(path.join(config.nodeModels, "dist/step_queries.js")).href) : null;
if (steps !== null && (config.selection !== "root" || config.terminal !== "rows")) {
  throw new Error("the step surface runs the root-rows read only");
}
const Database = mod.Database ?? mod.RustDatabase;
const db = Database.connect(config.address, config.database, { httpPort: config.http_port });
const connection = config.mode === "proxy" ? await m.connectProxy(`http://127.0.0.1:${config.proxy_port}`) : db;
const session = new m.QuerySession(connection);
const { p, e, query, rootQuery } = queries(session, config.size, config.version === "2.3.3");
const selected = config.selection === "root" ? rootQuery : query;
const personSnapshot = person => ({ key: person.identifier.value, iid: String(person.iid),
  kind: person.__typebridgeModel === m.Employee.typeKey ? "employee" : person.__typebridgeModel === m.Person.typeKey ? "person" : "unknown",
  score: person.score?.value == null ? null : Number(person.score.value), tags: person.tag.map(tag => tag.value).sort(),
  nickname: person.nickname?.value ?? null, seen: person.seen?.value ?? null });

const sort = [p.field(m.Person.identifier).asc()];
if (config.selection !== "root") sort.push(e.field(m.Employment.note).asc());
try {
  for await (const line of readline.createInterface({ input: process.stdin })) {
    if (JSON.parse(line).kind === "close") break;
    const started = process.hrtime.bigint();
    try {
      let result;
      if (config.terminal === "group") {
        result = config.version === "2.3.3"
          ? await rootQuery.groupBy(p, p.field(m.Person.identifier)).aggregate([m.aggregate.count()])
          : await rootQuery.groupBy(p.field(m.Person.identifier)).reduce(m.count(p));
      }
      else if (config.terminal === "count") result = await rootQuery.countBy(p);
      else if (steps !== null) result = await connection.read(steps.stepRead(config.size, config.result_limit));
      else result = config.version === "2.3.3"
        ? await selected.rows({ limit: BigInt(config.result_limit), orderBy: sort })
        : await selected.sort(...sort).rows({ limit: BigInt(config.result_limit) });
      const finished = process.hrtime.bigint();
      const normalized = config.terminal === "count" ? Number(result)
        : config.terminal === "group" ? result.map(([key, values]) => [key.value, Number(values[0])])
        : config.selection === "root" ? result.map(person => [person.identifier.value, Number(person.score.value), person.tag.map(tag => tag.value).sort(), person.nickname?.value ?? null])
        : result.map(([person, employment]) => [person.identifier.value, employment.note.value]);
      const identities = !config.identity_check || config.terminal !== "rows" ? undefined
        : config.selection === "root" ? result.map(person => ({ key: person.identifier.value, iid: String(person.iid), kind: personSnapshot(person).kind }))
        : result.map(([person, employment]) => [personSnapshot(person), { iid: String(employment.iid),
            kind: employment.__typebridgeModel === m.Employment.typeKey ? "employment" : "unknown", note: employment.note?.value ?? null,
            worker: personSnapshot(employment.worker), employer: { iid: String(employment.employer.iid), key: employment.employer.identifier.value,
              kind: employment.employer.__typebridgeModel === m.Company.typeKey ? "company" : "unknown" } }]);
      process.stdout.write(JSON.stringify({ capture: [Number(started), Number(finished)], elapsed_ns: Number(finished - started), normalized, identities }) + "\n");
    } catch (error) {
      process.stdout.write(JSON.stringify({ error: error.message, code: error.code }) + "\n");
    }
  }
} finally {
  db.close();
  process.stdin.destroy();
}
