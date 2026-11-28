// Escaped binding members read the schema member their label names.
import assert from "node:assert/strict";
import crypto from "node:crypto";
import { TypeBridgeError } from "@type-bridge/node";

import { ExchangeConnection, QuerySession, Sample, Shared } from "./generated_reserved/dist/legacy.js";

const capabilities = [
  "query.execution.batch-identity-rebind",
  "query.execution.same-snapshot-hydration",
  "query.operation.distinct-count",
  "query.operation.distinct-exists",
  "query.operation.exactly-one",
  "query.operation.page",
  "query.order.stable-collection",
  "query.order.stable-root",
  "query.order.stable-selected",
  "query.output.collect",
  "query.output.collect-distinct",
  "query.output.hydrated",
  "query.output.named",
  "query.output.rows",
  "query.pattern.has",
  "query.pattern.iid",
  "query.pattern.isa",
  "query.pattern.isa-subtypes",
  "query.plan",
  "query.plan.v2",
  "query.remote.envelope-v2",
  "query.remote.structured-diagnostic",
  "query.stage.distinct",
  "query.stage.limit",
  "query.stage.offset",
  "query.stage.require",
  "query.stage.select",
  "query.stage.sort",
  "query.fetch.thing",
  "query.let",
  "query.expr.iid",
  "query.pipeline.rematch",
  "query.plan.v3",
  "query.remote.envelope-v3",
  "query.remote.answer-dimensions",
  "query.input.columns",
  "query.input.given-rows",
  "query.pattern.links",
  "query.pattern.value",
  "query.stage.reduce",
].sort();
// Public key of the Ed25519 seed 0x42 repeated; replies are never verified here.
const replyKey = Buffer.from(
  "2152f8d19b791d24453242e15f2eab6cb7cffa7b6a5ed30097960e069881db12",
  "hex",
);
const advertisement = Buffer.from(
  JSON.stringify({
    capabilities,
    executor: { epoch: "reserved-epoch-0001", identity: "reserved-executor" },
    format: "typebridge.query-remote-capabilities/v1",
    reply_key: replyKey.toString("hex"),
    reply_key_id: crypto
      .createHash("sha256")
      .update(Buffer.from("typebridge.query.remote-reply-key-id/v1\0"))
      .update(replyKey)
      .digest("hex"),
  }),
);

const requests = [];
const session = new QuerySession(
  new ExchangeConnection(advertisement, async (request) => {
    requests.push(JSON.parse(Buffer.from(request).toString("utf8")));
    return new TextEncoder().encode("{}");
  }),
);
const shared = session.exact(Shared);
const sample = session.exact(Sample);

// Dispatches one read and returns the match patterns of the plan it sent.
async function sentPatterns(query) {
  const before = requests.length;
  await assert.rejects(query.rows({ limit: 1n }), (error) => error instanceof TypeBridgeError);
  assert.equal(requests.length, before + 1);
  const [plan] = requests.at(-1).plans;
  const decoded = JSON.parse(Buffer.from(plan.plan_bytes, "hex").toString("utf8"));
  return decoded.pipeline.find((stage) => stage.kind === "match").patterns;
}

// The field keeps the plain name; the role with the same label is numbered.
const fieldPatterns = await sentPatterns(
  session.select(shared).where(shared.select_.eq("s"), shared.x.ge(1n)),
);
assert.deepEqual(
  fieldPatterns.filter((pattern) => pattern.kind === "has").map((pattern) => pattern.attribute_id),
  ["select", "x"],
);
const rolePatterns = await sentPatterns(
  session.select(shared, sample).where(shared.select__2.links(sample), shared.x_2.links(sample)),
);
assert.deepEqual(
  rolePatterns
    .filter((pattern) => pattern.kind === "links")
    .flatMap((pattern) => pattern.players.map((player) => player.role.label)),
  ["select", "x"],
);
assert.throws(() => shared.select_.eq(1n), /select/);
assert.throws(() => shared.x.eq("1"), /\bx\b/);
session.close();
console.log("reserved member runtime check passed");
