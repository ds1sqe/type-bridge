import assert from "node:assert/strict";
import * as fs from "node:fs";
import { test } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";
import { CommitOutcomeUnknown, purchase, purchasePackage } from "./common/index.js";

// The live fixture is `sdk_deadline_fixture_serves_until_stopped` in
// crates/server/tests/support/deadline_live.rs; it writes `fixture.json`
// into TB_DEADLINE_FIXTURE_DIR and delays one call once its arm file holds
// a delay.
const fixtureDir = process.env["TB_DEADLINE_FIXTURE_DIR"];
const httpPort = Number(process.env["TYPEDB_HTTP_PORT"] ?? "8000");

for (const transport of ["direct", "proxy"] as const) {
  test(`deadline none and typed timeout: ${transport}`, {
    skip: !fixtureDir && "requires the SDK deadline live fixture",
    timeout: 300_000,
  }, async (t) => {
    const live = JSON.parse(fs.readFileSync(`${fixtureDir}/fixture.json`, "utf8"));
    const entry = live.entries[`node-${transport}`];
    const pkg = await purchasePackage(entry.scope, live.profile);
    for (const [timeout, delay] of [[1_000n, 2_000], [0n, 61_000]] as const) {
      // A handle's `withLimits` only tightens the connection's ceiling, 60 s
      // by default: no deadline is the connection's own.
      const answerLimits = new pkg.QueryExecutionResourceLimits({ timeoutMilliseconds: timeout, collectPhaseTimestamps: true });
      const connection = transport === "direct"
        ? pkg.connect(new pkg.DirectConnectionPolicy(entry.address, entry.database, { httpPort, answerLimits }))
        : await pkg.connectProxy(entry.endpoint, { answerLimits });
      try {
        fs.writeFileSync(entry.arm, String(delay));
        const started = performance.now();
        const bought = connection.write(purchase(pkg, "O1"));
        const settled = bought.then(() => "committed", (error: any) => String(error.code));
        void settled.then((outcome: string) => t.diagnostic(`${timeout} ms: ${outcome} after ${Math.round(performance.now() - started)} ms`));
        if (timeout !== 0n) {
          await assert.rejects(bought, (error: any) => {
            // The proxy's signed deadline refusal races the client's own
            // deadline; a dispatched write whose reply did not arrive has an
            // unknown outcome.
            if (transport === "proxy" && error.code === "commit_outcome_unknown") {
              assert.ok(error instanceof CommitOutcomeUnknown, String(error));
              return true;
            }
            assert.equal(error.code, "transaction_deadline_exceeded", String(error));
            const stamps = error.details.execution_timeline.value.stamps;
            assert.equal(stamps[0].phase, "fired");
            assert.equal(stamps.at(-1).phase, "failed");
            assert.equal(stamps.at(-1).failing_phase, transport === "direct" ? "fired" : "accepted");
            assert.equal(stamps.some((stamp: any) => stamp.phase === "db_write"), false);
            return true;
          });
          // Let the deliberately held send settle before the next call.
          await sleep(2100);
        } else {
          // The timed-out purchase changed nothing: this one buys.
          assert.equal((await bought).length, 1);
          assert.ok(performance.now() - started > 60_000);
        }
        assert.equal(fs.existsSync(entry.arm), false, "the relay must actually delay the call");
      } finally {
        fs.rmSync(entry.arm, { force: true });
        connection.close?.();
      }
    }
  });
}
