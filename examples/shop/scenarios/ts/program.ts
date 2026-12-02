import { connect, connectProxy, DirectConnectionPolicy, type OrderLine } from "./index.js";
import * as statements from "./statements.js";

function snapshot(order: OrderLine) {
  return {
    type: "order-line", iid: order.iid, deleted: order.deleted,
    fields: {
      "order-id": order.orderId.value,
      "placed-at": order.placedAt.canonical,
      quantity: Number(order.quantity.value),
    },
    roles: { buyer: order.buyer.iid, product: order.product.iid, seller: order.seller.iid },
  };
}

const [scenario, route] = process.argv.slice(2);
if (!Object.hasOwn(statements, scenario!)) throw new Error(`Missing scenario ${scenario}`);
const statement = statements[scenario as keyof typeof statements]();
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
  console.log(JSON.stringify(["models", (await database.write(statement)).map(snapshot)]));
}
