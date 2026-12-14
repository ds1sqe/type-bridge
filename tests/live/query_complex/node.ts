import { stepJoin } from "./step_queries.js";
import assert from "node:assert/strict";
import { QueryExecutionResourceLimits, TypeBridgeError, debug, setDebugListener } from "@type-bridge/node";
import {
  Association, DirectConnectionPolicy, Friendship, Party, Relay, collect, connect, count, plan, select,
} from "./index.js";

// Debug records arrive asynchronously, in emission order; `debug.flush()`
// waits until every earlier record has reached this listener.
const programs: unknown[] = [];
const providerStatements: string[] = [];
setDebugListener((event) => {
  if (event.name === "type_bridge.plan.program" && typeof event.fields.program === "string") {
    programs.push(JSON.parse(event.fields.program));
  }
  if (event.name === "type_bridge.io.provider.statement") providerStatements.push(String(event.fields.statement));
});

// The executed program equals the explanation, and its statements equal the
// provider statements: the bound selection, then each hydration template once
// per dispatched chunk (statements carry placeholders for inlined inputs).
function assertTupleReadTrace(explained: unknown, hasRows: boolean): void {
  assert.equal(programs.length, 1);
  assert.deepEqual(explained, programs[0]);
  const program = programs[0] as { steps: Array<Record<string, any>> };
  const [selection, ...hydrations] = program.steps;
  assert.equal(selection!.kind, "bound");
  const statements: string[] = [...selection!.plan.statements];
  // Each of the two selected model columns is hydrated once.
  assert.deepEqual(hydrations.map((step) => [step.template.source_plan, step.template.source_column]).sort(), [[0, 0], [0, 1]]);
  hydrations.forEach((step) => {
    assert.equal(step.kind, "deferred_program");
    assert.equal(step.template.kind, "iid_hydration");
    const statement: string = step.template.typeql;
    const chunks = providerStatements.filter((value) => value === statement).length;
    assert.equal(chunks > 0, hasRows);
    statements.push(...Array<string>(chunks).fill(statement));
  });
  assert.deepEqual(statements, providerStatements);
  programs.length = 0; providerStatements.length = 0;
}

async function main(): Promise<void> {
  const db = connect(new DirectConnectionPolicy(process.env.TYPEDB_ADDRESS!, process.env.TYPE_BRIDGE_COMPLEX_DATABASE!, {
    username: "admin", password: "password", httpPort: Number(process.env.TYPEDB_HTTP_PORT),
  }));
  try {
    if (process.env.TYPE_BRIDGE_COMPLEX_RAW_QUERY) {
      console.log(JSON.stringify(await db.executeQuery(process.env.TYPE_BRIDGE_COMPLEX_RAW_QUERY)));
      return;
    }
    // @ts-expect-error an abstract model has no exact read
    Party.exact;
    const size = BigInt(process.env.TYPE_BRIDGE_COMPLEX_SIZE!);
    const partyIds = process.env.TYPE_BRIDGE_COMPLEX_MODEL_IDS!.split(",");
    const modelCount = BigInt(process.env.TYPE_BRIDGE_COMPLEX_MODEL_COUNT!);
    const limit = Number(modelCount) + 1;
    if (!process.env.TYPE_BRIDGE_COMPLEX_WIDTH) {
      // An abstract entity and an abstract relation read their subtypes, as
      // roots, as role players and as group keys.
      {
        const expected = partyIds;
        const sorted = Party.all().sort(Party.identifier);
        assert.deepEqual((await db.read(sorted.limit(limit))).map(x => x.identifier.value), expected);
        assert.equal((await db.read(sorted.first()))!.identifier.value, expected[0]);
        const first = await db.read(Party.where(Party.identifier.eq(expected[0]!)).one());
        assert.equal(first.identifier.value, expected[0]);
        assert.equal((await db.read(Party.where(Party.iid.eq(first.iid!)).one())).identifier.value, expected[0]);
        assert.equal(await db.read(Party.all().count()), modelCount); assert(await db.read(Party.all().exists()));
        const [page, total] = await db.read(tx => [tx.stage(sorted.limit(limit)), tx.stage(Party.all().count())]);
        assert.equal(total, modelCount); assert.deepEqual(page.map(x => x.identifier.value), expected);
        assert.equal((await db.read(Party.all().groupBy(Party.identifier).reduce(count()))).length, Number(modelCount));
        const root = Party.all(), edge = Friendship.where(Friendship.participant.eq(root));
        assert.equal(await db.read(plan(edge, root).count()), modelCount);
        const nested = await db.read(edge.limit(limit));
        assert.equal(nested.length, Number(modelCount));
        assert(nested.every(x => expected.includes(x.participant.identifier.value)));
        // Each relation with its players collected: TypeDB orders no
        // collected list, so the players compare as a set.
        const relations = Friendship.all(), player = Party.all();
        const collected = select(relations, collect(player.where(relations.participant.eq(player))));
        const [items, relationCount] = await db.read(tx => [tx.stage(collected.limit(limit)), tx.stage(collected.count())]);
        assert.equal(relationCount, modelCount);
        assert.deepEqual(items.flatMap(([, players]) => players.map(x => x.identifier.value)).sort(), expected);
        // Gap (13.6): no step spelling groups by a model; `groupBy` takes fields.
        // @ts-expect-error a binding is not a group field
        edge.groupBy(root);
      }
      {
        const expected = Array.from({ length: Number(modelCount) }, (_, i) => `F${String(i + 1).padStart(4, "0")}`).sort();
        const sorted = Association.all().sort(Association.identifier);
        assert.deepEqual((await db.read(sorted.limit(limit))).map(x => x.identifier.value), expected);
        assert.equal((await db.read(sorted.first()))!.identifier.value, expected[0]);
        const first = await db.read(Association.where(Association.identifier.eq(expected[0]!)).one());
        assert.equal(first.identifier.value, expected[0]);
        assert.equal((await db.read(Association.where(Association.iid.eq(first.iid!)).one())).identifier.value, expected[0]);
        assert.equal(await db.read(Association.all().count()), modelCount); assert(await db.read(Association.all().exists()));
        const [page, total] = await db.read(tx => [tx.stage(sorted.limit(limit)), tx.stage(Association.all().count())]);
        assert.equal(total, modelCount); assert.deepEqual(page.map(x => x.identifier.value), expected);
        assert.equal((await db.read(Association.all().groupBy(Association.identifier).reduce(count()))).length, Number(modelCount));
        const root = Association.all(), edge = Relay.where(Relay.edge.eq(root));
        assert.equal(await db.read(plan(edge, root).count()), modelCount);
        const nested = await db.read(edge.limit(limit));
        assert.equal(nested.length, Number(modelCount));
        assert(nested.every(x => expected.includes(x.edge.identifier.value)));
        // Each relation with its players collected: TypeDB orders no
        // collected list, so the players compare as a set.
        const relations = Relay.all(), player = Association.all();
        const collected = select(relations, collect(player.where(relations.edge.eq(player))));
        const [items, relationCount] = await db.read(tx => [tx.stage(collected.limit(limit)), tx.stage(collected.count())]);
        assert.equal(relationCount, modelCount);
        assert.deepEqual(items.flatMap(([, players]) => players.map(x => x.identifier.value)).sort(), expected);
        // Gap (13.6): no step spelling groups by a model; `groupBy` takes fields.
        // @ts-expect-error a binding is not a group field
        edge.groupBy(root);
      }
    }
    const width = Number(process.env.TYPE_BRIDGE_COMPLEX_WIDTH ?? "12");
    const { person, employment, joined } = stepJoin(width);
    const tuples = plan(employment, ...joined, select(person, employment).sort(person.identifier, employment.note));
    const roots = plan(employment, ...joined, person);
    const rows = await db.read(tuples.limit(limit));
    const first = await db.read(tuples.first());
    const encode = ([who, job]: (typeof rows)[number]) => [who.identifier.value, job.note!.value];
    if (width === 2 && size === 16n) {
      // A tuple read of two models sends more than one statement, so a
      // statement limit of one refuses it.
      const limited = db.withLimits(new QueryExecutionResourceLimits({ statements: 1n }));
      try {
        await assert.rejects(limited.read(tuples.limit(2)),
          (error: unknown) => error instanceof TypeBridgeError && error.code === "statement_count_limit");
      } finally { limited.close(); }
    }
    if (width === 2 || width === 10) {
      // The executed program equals the explanation: the bound selection,
      // then each model column's hydration, sent only when rows came back.
      await debug.flush();
      programs.length = 0; providerStatements.length = 0;
      const explained = tuples.limit(limit).explain();
      const traced = await db.read(tuples.limit(limit));
      await debug.flush();
      assertTupleReadTrace(explained, traced.length > 0);
      const absent = stepJoin(width, "absent-from-fixture");
      const empty = plan(absent.employment, ...absent.joined,
        select(absent.person, absent.employment).sort(absent.person.identifier, absent.employment.note)).limit(limit);
      const emptyExplained = empty.explain();
      assert.deepEqual(await db.read(empty), []);
      await debug.flush();
      assertTupleReadTrace(emptyExplained, false);
    }
    const [page, total] = await db.read(tx => [
      tx.stage(plan(employment, ...joined, person.sort(person.identifier).offset(1).limit(1))),
      tx.stage(roots.count()),
    ]);
    assert.deepEqual(page.map((item) => item.identifier.value), rows.slice(1, 2).map(([who]) => who.identifier.value));
    assert.equal(total, BigInt(rows.length));
    assert.deepEqual((await db.read(tuples.offset(1).limit(1))).map(encode), rows.slice(1, 2).map(encode));
    const grouped = await db.read(roots.groupBy(person.identifier).reduce(count()));
    const groups = grouped.map(([key, [n]]) => [key.value, Number(n)]).sort();
    assert.deepEqual(groups, rows.map(([who]) => [who.identifier.value, 1]).sort());
    const abstract = await db.read(Party.all());
    assert.equal(abstract.length, Number(await db.read(Party.all().count())));
    const tagged = Party.where(Party.tag.eq("a"), Party.tag.eq("z"));
    const taggedCount = await db.read(tagged.count());
    assert.equal((await db.read(tagged)).length, Number(taggedCount));
    assert.equal(await db.read(tagged.exists()), taggedCount > 0n);
    const firstTagged = await db.read(tagged.where(Party.identifier.eq("P0002")).first());
    assert.equal(firstTagged !== null, size >= 2n);
    console.log(JSON.stringify({
      page_id: page[0]?.identifier.value ?? null,
      groups,
      rows: rows.map(encode), first: first ? encode(first) : null,
      // Each person answers one tuple row, so the root read counts the
      // distinct persons of the tuple read's first column.
      count: Number(await db.read(roots.count())), exists: await db.read(roots.exists()),
      abstract_count: abstract.length, tagged_count: Number(taggedCount),
    }));
  } finally { db.close(); }
}
main().catch((error) => { console.error(error); process.exitCode = 1; });
