import { connect, connectProxy, DirectConnectionPolicy } from "./index.js";
import type { CompleteFacet } from "./runtime.js";
import * as statements from "./statements.js";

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

const [name, buyer, route] = process.argv.slice(2);
if (!Object.hasOwn(statements, name!)) throw new Error(`Missing statement ${name}`);
const statement = statements[name as keyof typeof statements](buyer!);
if (route === "plans") {
  const recorder = statement as unknown as { program(): { planBytes(): Uint8Array[] } };
  const plans = recorder.program().planBytes();
  console.log(JSON.stringify(plans.map(bytes => Buffer.from(bytes).toString("hex"))));
} else {
  const env = process.env;
  const database = route === "proxy"
    ? await connectProxy(env.TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT!)
    : connect(new DirectConnectionPolicy(
        env.TYPEDB_ADDRESS!, env.TYPE_BRIDGE_SDK_WRITES_DIRECT_DATABASE!,
        { username: env.TYPEDB_USERNAME!, password: env.TYPEDB_PASSWORD!, httpPort: Number(env.TYPEDB_HTTP_PORT) },
      ));
  try {
    console.log(JSON.stringify(["models", (await database.write(statement)).map(modelSnapshot)]));
  } catch (error) {
    if (!(error instanceof Error && "code" in error)) throw error;
    console.error(error.code, error.message);
    process.exitCode = 1;
  }
}
