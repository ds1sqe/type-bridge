import { readSync, writeSync } from "node:fs";
import { TypeBridgeError } from "@type-bridge/node";
import { connect, connectProxy, DirectConnectionPolicy } from "./index.js";
import type { CompleteFacet } from "./runtime.js";
import * as statements from "./statements.js";

// One loss per competing commit. With at most 20 open orders, a 21st conflict has no winner.
const MAX_ATTEMPTS = 21;

function modelSnapshot(model: CompleteFacet<string>) {
  const fields: Record<string, unknown> = {};
  const roles: Record<string, unknown> = {};
  for (const [name, member] of Object.entries(model)) {
    if (!member || typeof member !== "object" || !("__typebridgeModel" in member)) continue;
    const { kind, label } = JSON.parse(member.__typebridgeModel);
    if (kind === "attribute") {
      fields[label] = member.canonical ?? (typeof member.value === "bigint" ? Number(member.value) : member.value);
    } else {
      roles[name] = member.iid;
    }
  }
  return { type: JSON.parse(model.__typebridgeModel).label, iid: model.iid,
    deleted: model.deleted, fields, roles };
}

const [name, buyer, route, mode, refusal] = process.argv.slice(2);
if (!Object.hasOwn(statements, name!)) throw new Error(`Missing statement ${name}`);
const action = statements[name as keyof typeof statements](buyer!);
const { before, answer: statement } = "before" in action ? action : { before: [], answer: action };
// Every plan the statements stage, in order, from the plan bytes accessor.
// A live run prints them before each attempt, so the lines count the attempts.
function printPlans() {
  const plans = [...before, statement].flatMap((step) => step.planBytes())
    .map((bytes) => Buffer.from(bytes).toString("hex"));
  writeSync(1, JSON.stringify(["plans", plans]) + "\n");
}
if (route === "plans") {
  // Offline: the plans alone, without a connection.
  printPlans();
  process.exit(0);
}
const repeats = mode === "race-until-empty";
if (route !== "direct" && route !== "proxy") throw new Error("Expected direct, proxy or plans");
const env = process.env;
const database = route === "proxy"
  ? await connectProxy(env.TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT!)
  : connect(new DirectConnectionPolicy(
      env.TYPEDB_ADDRESS!, env.TYPE_BRIDGE_SDK_WRITES_DIRECT_DATABASE!,
      { username: env.TYPEDB_USERNAME!, password: env.TYPEDB_PASSWORD!, httpPort: Number(env.TYPEDB_HTTP_PORT) },
    ));
const racing = mode === "race" || repeats;
try {
  async function race(wait: boolean) {
    for (let attempt = 1; ; attempt++) {
      printPlans();
      try {
        const [models] = await database.write(tx => {
          for (const step of before) tx.stage<unknown>(step);
          const bought = tx.stage<CompleteFacet<string>[]>(statement);
          if (wait && attempt === 1) {
            writeSync(1, "ready\n");
            const line = new Uint8Array(1);
            if (readSync(0, line, 0, 1, null) !== 1 || line[0] !== 10) throw Error("race release missing");
          }
          return [bought] as const;
        });
        return models;
      } catch (error) {
        if (!racing || !(error instanceof TypeBridgeError && error.failure?.reason === "conflict" && error.retrySafe) || attempt === MAX_ATTEMPTS) throw error;
        console.error(`conflict ${error.failure.code} ${attempt}`);
      }
    }
  }
  let wait = racing;
  for (;;) {
    if (!racing && !before.length) printPlans();
    const models = racing || before.length ? await race(wait) : await database.write<CompleteFacet<string>[]>(statement);
    console.log(JSON.stringify(["models", models.map(modelSnapshot)]));
    if (!repeats || !models.length) break;
    wait = false;
  }
} catch (error) {
  if (error instanceof TypeBridgeError && (!racing || error.code === refusal)) {
    console.log(JSON.stringify(["failure", { code: error.code }]));
  } else {
    if (!(error instanceof Error && "code" in error)) throw error;
    console.error(error.code, error.message);
    process.exitCode = 1;
  }
}
