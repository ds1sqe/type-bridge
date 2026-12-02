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
const repeats = mode === "race-until-empty";
if (route === "plans") {
  const plans = [...before, statement].flatMap(step => {
    const recorder = step as unknown as { program(): { planBytes(): Uint8Array[] } };
    return recorder.program().planBytes();
  });
  console.log(JSON.stringify(plans.map(bytes => Buffer.from(bytes).toString("hex"))));
} else {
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
        try {
          const [models] = await database.write(tx => {
            for (const step of before) tx.stage<unknown>(step);
            const bought = tx.stage(statement);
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
      const models = racing || before.length ? await race(wait) : await database.write(statement);
      console.log(JSON.stringify(["models", models.map(modelSnapshot)]));
      if (!repeats || !models.length) break;
      wait = false;
    }
  } catch (error) {
    if (error instanceof TypeBridgeError && refusal && error.code === refusal) {
      console.log(JSON.stringify(repeats ? { error: error.code } : ["failure", { code: error.code }]));
    } else {
      if (!(error instanceof Error && "code" in error)) throw error;
      console.error(error.code, error.message);
      process.exitCode = 1;
    }
  }
}
