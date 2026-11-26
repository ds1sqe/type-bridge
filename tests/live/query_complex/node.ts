import { queries } from "./queries.js";
import assert from "node:assert/strict";
import { Database, Plan, PlanError, setDebugListener } from "@type-bridge/node";
import {
  Association, Friendship, Relay, Employment, Identifier, Party, Person,
  QueryExecutionResourceLimits, query as openQuery, Tag, schemaAuthority, count,
} from "./index.js";

// Debug records arrive asynchronously, in emission order. A read with a
// window no other read uses marks the point every earlier record has passed.
const TRACE_BARRIER_LIMIT = 912_873n;
const programs: unknown[] = [];
const providerStatements: string[] = [];
let barrierSeen: (() => void) | undefined;
setDebugListener((event) => {
  if (event.name === "type_bridge.plan.program" && typeof event.fields.program === "string") {
    programs.push(JSON.parse(event.fields.program));
  }
  if (event.name === "type_bridge.io.provider.statement") {
    const statement = String(event.fields.statement);
    if (statement.includes(`limit ${TRACE_BARRIER_LIMIT};`)) barrierSeen?.();
    else providerStatements.push(statement);
  }
});

async function settleTrace(s: ReturnType<typeof openQuery>): Promise<void> {
  const party = s.subtypes(Party);
  const seen = new Promise<void>((resolve) => { barrierSeen = resolve; });
  const absent = s.select(party).where(party.identifier.eq(Identifier.create("absent-trace-barrier")));
  assert.deepEqual(await absent.rows({ limit: TRACE_BARRIER_LIMIT }), []);
  const timeout = setTimeout(() => { throw new Error("debug records did not reach the listener"); }, 20_000);
  await seen;
  clearTimeout(timeout);
  programs.pop(); // the barrier read's own program
}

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
  assert.equal(hydrations.length, 2);
  hydrations.forEach((step, column) => {
    assert.equal(step.kind, "deferred_program");
    assert.equal(step.template.kind, "iid_hydration");
    assert.deepEqual([step.template.source_plan, step.template.source_column], [0, column]);
    const statement: string = step.template.typeql;
    const chunks = providerStatements.filter((value) => value === statement).length;
    assert.equal(chunks > 0, hasRows);
    statements.push(...Array<string>(chunks).fill(statement));
  });
  assert.deepEqual(statements, providerStatements);
  programs.length = 0; providerStatements.length = 0;
}

async function main(): Promise<void> {
  for (const comparison of ["eq", "ne", "lt", "le", "gt", "ge"] as const) {
    const unsafe = Plan.builder(), owner = unsafe.subtypes(Party);
    const value = unsafe.field(owner, Party.score);
    unsafe.where(value[comparison](value)).count();
    assert.throws(() => unsafe.build(schemaAuthority()),
      (error: unknown) => error instanceof PlanError && error.code === "query_plan_attribute_self_comparison");
  }
  const db = Database.connect(process.env.TYPEDB_ADDRESS!, process.env.TYPE_BRIDGE_COMPLEX_DATABASE!, {
    username: "admin", password: "password", httpPort: Number(process.env.TYPEDB_HTTP_PORT),
  });
  try {
    if (process.env.TYPE_BRIDGE_COMPLEX_RAW_QUERY) {
      console.log(JSON.stringify(await db.executeQuery(process.env.TYPE_BRIDGE_COMPLEX_RAW_QUERY)));
      return;
    }
    assert.throws(() => {
      const plan = Plan.builder();
      const item = plan.subtypes(Party);
      plan.where(plan.field(item, Party.score).gt(true)).count().build(schemaAuthority());
    }, /query_plan_value_type_mismatch/);
    const abstractExact = Plan.builder();
    abstractExact.exact(Party); abstractExact.count();
    assert.throws(() => abstractExact.build(schemaAuthority()), /query_plan_abstract_exact_read/);
    const abstractSubtypes = Plan.builder();
    abstractSubtypes.subtypes(Party); abstractSubtypes.count();
    const abstractTransaction = db.stagedTransaction("read");
    try {
      const pending = abstractTransaction.stage(abstractSubtypes.build(schemaAuthority()));
      await abstractTransaction.commit();
      const answer = pending.result();
      assert.equal(answer.kind, "count");
      assert(answer.kind === "count");
      assert.equal(answer.value, Number(Party.manager(db).count()));
    } finally { abstractTransaction.close(); }
    const size = BigInt(process.env.TYPE_BRIDGE_COMPLEX_SIZE!);
    const partyIds = process.env.TYPE_BRIDGE_COMPLEX_MODEL_IDS!.split(",");
    const modelCount = BigInt(process.env.TYPE_BRIDGE_COMPLEX_MODEL_COUNT!);
    const limit = modelCount + 1n;
    const s = openQuery(db);
    if (!process.env.TYPE_BRIDGE_COMPLEX_WIDTH) {
      const cases = [
        async () => {
          const model = Party, edge = s.exact(Friendship);
          {
            const root = s.subtypes(Party);
            const field = root.identifier, q = s.select(root);
            const expected = partyIds;
            assert.deepEqual((await q.sort(field.asc()).rows({ limit })).map(x => x.identifier.value), expected);
            assert.equal((await q.sort(field.asc()).first())!.identifier.value, expected[0]);
            assert.equal((await q.where(field.eq(Identifier.create(expected[0]!))).one()).identifier.value, expected[0]);
            assert.equal(await q.countBy(root), modelCount); assert(await q.existsBy(root));
            const page = await q.sort(field.asc()).pageBy(root, { limit, includeTotal: true });
            assert.equal(page.total, modelCount); assert.deepEqual(page.items.map(x => x.identifier.value), expected);
            assert.equal((await q.groupBy(field).reduce(count(root))).length, Number(modelCount));
            const link = edge.participant.links(root);
            assert.equal((await s.select(edge).match(root).where(link).groupBy(root).reduce(count(edge))).length, Number(modelCount));
            assert.equal(await s.select(root).match(edge).where(link).countBy(root), modelCount);
            const nested = await s.select(edge).match(root).where(link).rows({ limit });
            assert.equal(nested.length, Number(modelCount));
            assert(nested.every(x => expected.includes(x.participant.identifier.value)));
            const collected = await s.select(edge, root.collect()).where(link).pageBy(edge, { limit, includeTotal: true });
            assert.equal(collected.total, modelCount);
            assert.deepEqual(collected.items.flatMap(([,items]) => items.map(x => x.identifier.value)).sort(), expected);
          }
          assert.equal(model.manager(db).count(), modelCount); assert.equal(model.manager(db).all().length, Number(modelCount));
          const canonical = model.manager(db).where(Party.identifier, "eq", Identifier.create("P0001"));
          assert.equal(canonical.count(), 1n); assert(canonical.exists());
          assert.equal(canonical.all().length, 1); assert.equal(canonical.first()!.identifier.value, "P0001");
          const stored = model.manager(db).filter({ identifier: Identifier.create("P0001") }).first()!;
          assert.equal(model.manager(db).getByIid(stored.iid!)!.iid!.toString(), stored.iid!.toString());
        },
        async () => {
          const model = Association, edge = s.exact(Relay);
          {
            const root = s.subtypes(Association);
            const field = root.identifier, q = s.select(root);
            const expected = Array.from({ length: Number(modelCount) }, (_, i) => `F${String(i + 1).padStart(4, "0")}`).sort();
            assert.deepEqual((await q.sort(field.asc()).rows({ limit })).map(x => x.identifier.value), expected);
            assert.equal((await q.sort(field.asc()).first())!.identifier.value, expected[0]);
            assert.equal((await q.where(field.eq(Identifier.create(expected[0]!))).one()).identifier.value, expected[0]);
            assert.equal(await q.countBy(root), modelCount); assert(await q.existsBy(root));
            const page = await q.sort(field.asc()).pageBy(root, { limit, includeTotal: true });
            assert.equal(page.total, modelCount); assert.deepEqual(page.items.map(x => x.identifier.value), expected);
            assert.equal((await q.groupBy(field).reduce(count(root))).length, Number(modelCount));
            const link = edge.edge.links(root);
            assert.equal((await s.select(edge).match(root).where(link).groupBy(root).reduce(count(edge))).length, Number(modelCount));
            assert.equal(await s.select(root).match(edge).where(link).countBy(root), modelCount);
            const nested = await s.select(edge).match(root).where(link).rows({ limit });
            assert.equal(nested.length, Number(modelCount));
            assert(nested.every(x => expected.includes(x.edge.identifier.value)));
            const collected = await s.select(edge, root.collect()).where(link).pageBy(edge, { limit, includeTotal: true });
            assert.equal(collected.total, modelCount);
            assert.deepEqual(collected.items.flatMap(([,items]) => items.map(x => x.identifier.value)).sort(), expected);
          }
          assert.equal(model.manager(db).count(), modelCount); assert.equal(model.manager(db).all().length, Number(modelCount));
          const canonical = model.manager(db).where(Association.identifier, "eq", Identifier.create("F0001"));
          assert.equal(canonical.count(), 1n); assert(canonical.exists());
          assert.equal(canonical.all().length, 1); assert.equal(canonical.first()!.identifier.value, "F0001");
          const stored = model.manager(db).filter({ identifier: Identifier.create("F0001") }).first()!;
          assert.equal(model.manager(db).getByIid(stored.iid!)!.iid!.toString(), stored.iid!.toString());
        },
      ];
      for (const test of cases) await test();
    }
    const width = Number(process.env.TYPE_BRIDGE_COMPLEX_WIDTH ?? "12");
    if (width === 2 && size === 16n) {
      const limited = openQuery(db, { resources: new QueryExecutionResourceLimits({ statements: 1n }) });
      try {
        const { p, query } = queries(limited, width);
        await assert.rejects(query.sort(p.identifier.asc()).rows({ limit: 2n }),
          (error: unknown) => error instanceof PlanError && error.code === "statement_count_limit");
      } finally { limited.close(); }
    }
    const { p, e, query, rootQuery } = queries(s, width);
    const sort = [p.identifier.asc(), e.note.asc()] as const;
    if (width === 2 || width === 10) {
      await settleTrace(s);
      programs.length = 0; providerStatements.length = 0;
      const explained = query.sort(...sort).explain.rows({ limit });
      const traced = await query.sort(...sort).rows({ limit });
      await settleTrace(s);
      assertTupleReadTrace(explained, traced.length > 0);
      const empty = query.where(p.identifier.eq(Identifier.create("absent-from-fixture")));
      const emptyExplained = empty.sort(...sort).explain.rows({ limit });
      assert.deepEqual(await empty.sort(...sort).rows({ limit }), []);
      await settleTrace(s);
      assertTupleReadTrace(emptyExplained, false);
    }
    const rows = await query.sort(...sort).rows({ limit });
    const first = await query.sort(...sort).first();
    const encode = (pair: readonly [Person, Employment]) => [pair[0].identifier.value, pair[1].note!.value];
    const page = await rootQuery.sort(sort[0]!).pageBy(p, { limit: 1n, offset: 1n, includeTotal: true });
    assert.deepEqual(page.items.map((item) => item.identifier.value), rows.slice(1, 2).map((row) => row[0].identifier.value));
    assert.equal(page.total, BigInt(rows.length));
    assert.deepEqual((await query.sort(...sort).rows({ limit: 1n, offset: 1n })).map(encode), rows.slice(1, 2).map(encode));
    const grouped = await rootQuery.groupBy(p.identifier).reduce(count(p));
    assert.deepEqual(grouped.map(([key, values]) => [key.value, Number(values[0])]).sort(), rows.map((row) => [row[0].identifier.value, 1]).sort());
    const abstract = s.subtypes(Party);
    assert.equal((await s.select(abstract).rows({ limit })).length, Number(Party.manager(db).count()));
    const manager = Party.manager(db);
    const tagged = manager.where(Party.tag, "eq", Tag.create("a"))
      .where(Party.tag, "eq", Tag.create("z"));
    assert.equal((await tagged.all()).length, Number(await tagged.count()));
    assert.equal(await tagged.exists(), (await tagged.count()) > 0n);
    const firstTagged = await tagged.where(Party.identifier, "eq", Identifier.create("P0002")).first();
    assert.equal(firstTagged !== null, size >= 2n);
    console.log(JSON.stringify({
      page_id: page.items[0]?.identifier.value ?? null,
      groups: grouped.map(([key, values]) => [key.value, Number(values[0])]).sort(),
      rows: rows.map(encode), first: first ? encode(first) : null,
      count: Number(await query.countBy(p)), exists: await query.existsBy(p),
      abstract_count: (await manager.all()).length, tagged_count: Number(await tagged.count()),
    }));
  } finally { db.close(); }
}
main().catch((error) => { console.error(error); process.exitCode = 1; });
