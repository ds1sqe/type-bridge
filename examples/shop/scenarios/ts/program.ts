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

const [name, buyer, route, mode] = process.argv.slice(2);
if (!Object.hasOwn(statements, name!)) throw new Error(`Missing statement ${name}`);
const packing = name === "takes_the_oldest_open_order";
const action = packing ? statements.takes_the_oldest_open_order() : statements[name as keyof typeof statements](buyer!);
const [first, statement] = "length" in action
  ? [[action[0], action[1]], action[2]] as const
  : [[], action] as const;
if (route === "plans") {
  const plans = [...first, statement].flatMap(step => {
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
  const racing = mode === "race";
  try {
    async function race(wait: boolean) {
      for (let attempt = 1; ; attempt++) {
        if (racing) console.error(attempt === 1 ? "attempt" : "retry");
        try {
          const [models] = await database.write(tx => {
            for (const step of first) tx.stage<unknown>(step);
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
        }
      }
    }
    let wait = racing;
    for (;;) {
      const models = racing || first.length ? await race(wait) : await database.write(statement);
      console.log(JSON.stringify(["models", models.map(modelSnapshot)]));
      if (!racing || !packing || !models.length) break;
      wait = false;
    }
  } catch (error) {
    if (packing && racing && error instanceof TypeBridgeError && error.code === "internal_failure") {
      console.log(JSON.stringify({ error: error.code }));
    } else if ((racing || first.length) && error instanceof TypeBridgeError && error.failure?.reason === "unique") {
      console.log(JSON.stringify(["failure", { code: error.failure.code, op_index: error.failure.opIndex }]));
    } else {
      if (!(error instanceof Error && "code" in error)) throw error;
      console.error(error.code, error.message);
      process.exitCode = 1;
    }
  }
}
