import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import * as fs from "node:fs";
import { randomUUID } from "node:crypto";
import { test } from "node:test";
import { CommitOutcomeUnknown, CommitRejected, Database, INTG_DATABASE, RawQueryError } from "./common/index.js";
import type { RawTransaction } from "../../typescript/raw-query.js";

const fixture = JSON.parse(fs.readFileSync("../../../tests/contracts/typed-failure-scenarios.json", "utf8")) as Record<"schema" | "seed" | "purchase" | "cnt5" | "cnt9" | "paused" | "stock_read", string>;

for (const scenario of ["stc2", "cnt5", "cnt9", "paused"] as const) {
  test(`raw provider failure through Node SDK: ${scenario}`, {
    skip: !process.env["TYPE_BRIDGE_FAILURE_CONTAINER"] && "requires the dedicated owned pause-container smoke",
  }, async () => {
    const address = process.env["TYPEDB_ADDRESS"];
    const container = process.env["TYPE_BRIDGE_FAILURE_CONTAINER"];
    assert.ok(address && container, "requires the isolated failure-smoke environment");
    assert.ok(container.startsWith("tb-failure-smoke-"), "only the owned server may be paused");
    await rawFailure(scenario, address, `tb_failure_node_${randomUUID().replaceAll("-", "")}`, container);
  });
}

for (const scenario of ["stc2", "cnt5", "cnt9"] as const) {
  test(`raw provider failure without pause: ${scenario}`, {
    skip: !process.env["TYPEDB_ADDRESS"] && "requires live TypeDB",
  }, async () => {
    await rawFailure(scenario, process.env["TYPEDB_ADDRESS"]!, `${INTG_DATABASE}_raw_${scenario}`);
  });
}

async function rawFailure(scenario: "stc2" | "cnt5" | "cnt9" | "paused", address: string, database: string, container?: string): Promise<void> {
    const db = Database.connect(address, database, {
      httpPort: Number(process.env["TYPEDB_HTTP_PORT"] ?? "8000"),
    });
    const contexts: RawTransaction[] = [];
    db.createDatabase();
    try {
      const schema = await db.rawTransaction("schema"); contexts.push(schema);
      await schema.executeQuery(fixture.schema);
      await schema.commit();
      const seed = await db.rawTransaction("write"); contexts.push(seed);
      await seed.executeQuery(fixture.seed); await seed.commit();
      const tx = await db.rawTransaction("write"); contexts.push(tx);
      let operation: () => Promise<unknown>;
      if (scenario === "stc2") {
        const other = await db.rawTransaction("write"); contexts.push(other);
        await tx.executeQuery(fixture.purchase);
        await other.executeQuery(fixture.purchase);
        await tx.commit(); operation = () => other.commit();
        const read = await db.rawTransaction("read"); contexts.push(read);
        assert.deepEqual((await read.executeQuery(fixture.stock_read) as { answers: unknown }).answers, [{ stock: 0 }]);
      } else if (scenario === "cnt5") {
        await tx.executeQuery(fixture.cnt5);
        operation = () => tx.commit();
      } else if (scenario === "cnt9") {
        operation = () => tx.executeQuery(fixture.cnt9);
      } else {
        await tx.executeQuery(fixture.paused);
        assert.ok(container);
        execFileSync("docker", ["pause", container]);
        operation = async () => { try { await tx.commit(); } finally { execFileSync("docker", ["unpause", container]); } };
      }
      await assert.rejects(operation, (error: unknown) => {
        // A raw commit failure is a typed commit outcome, coded
        // commit_definitely_aborted when TypeDB rejected it; a refused query
        // is a RawQueryError. TypeDB's own code is the provider_code detail.
        const expected = { stc2: CommitRejected, cnt5: CommitRejected, cnt9: RawQueryError, paused: CommitOutcomeUnknown }[scenario];
        assert.ok(error instanceof expected, String(error));
        const provider = error.details["provider_code"]?.value;
        if (scenario === "paused") {
          assert.equal(error.code, "commit_outcome_unknown");
          assert.ok(provider);
        } else {
          assert.equal(error.code, scenario === "cnt9" ? "provider_operation_failed" : "commit_definitely_aborted");
          assert.equal(provider, { stc2: "STC2", cnt5: "CNT5", cnt9: "CNT9" }[scenario]);
        }
        assert.equal(error.retrySafe, scenario !== "paused");
        console.log(scenario, error.name, error.code, provider);
        return true;
      });
    } finally {
      for (const context of contexts) { try { await context.close(); } catch { /* Already terminal. */ } }
      db.deleteDatabase(); db.close();
    }
}

test("caught raw query failure aborts earlier writes and refuses commit", {
  skip: !process.env["TYPEDB_ADDRESS"] && "requires live TypeDB",
}, async () => {
  const db = Database.connect(process.env["TYPEDB_ADDRESS"]!, `${INTG_DATABASE}_raw_query_failure`, {
    httpPort: Number(process.env["TYPEDB_HTTP_PORT"] ?? "8000"),
  });
  db.createDatabase();
  let transaction: RawTransaction | undefined;
  try {
    await db.executeQuery("define entity raw-failure-test;", "schema");
    transaction = await db.rawTransaction("write");
    await transaction.executeQuery("insert $x isa raw-failure-test;");
    await assert.rejects(transaction.executeQuery("insert $x isa no-such-type;"), RawQueryError);
    // Only the commit ends a commit; a later query is a plain refusal.
    await assert.rejects(transaction.executeQuery("match $x isa raw-failure-test;"), (error: unknown) => {
      assert.ok(error instanceof RawQueryError && !(error instanceof CommitRejected), String(error));
      assert.equal(error.code, "raw_transaction_failed");
      return true;
    });
    await assert.rejects(transaction.commit(), (error: unknown) => {
      assert.ok(error instanceof CommitRejected, String(error));
      assert.equal(error.code, "raw_transaction_failed");
      assert.equal(error.retrySafe, true);
      return true;
    });
    assert.deepEqual((await db.executeQuery("match $x isa raw-failure-test; fetch { 'iid': iid($x) };") as { answers: unknown }).answers, []);
  } finally {
    await transaction?.close();
    db.deleteDatabase();
    db.close();
  }
});
