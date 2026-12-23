// The step surface over the acceptance package: each result type as an exact
// equality, and every wrong call rejected (`@ts-expect-error`). Type-checked
// only; the live suite runs the same shapes.
import type { Binding, Database, Grouped, Many as ManyValues, MigrationTransaction, Model } from "@type-bridge/node";
import { Many } from "./generated_plan_idioms/src/index.js";
import { Named } from "./generated_plan_names/src/index.js";
import { Association, Person as Participant } from "./generated_query_complex/src/index.js";
import { Chief, Observation, Roster, Staff, staffWeight } from "./generated_subtypes/src/index.js";
import { Actor, Employee, Employment, Interaction, Manager, Membership, NetworkLink, Party, Person, Robot, Score, collect, count, cross, max, mean, min, optional, plan, qualifyingScore, reachable, select, sum } from "./generated_package/src/index.js";
// The package root names every row type, attribute wrappers included.
import type * as Models from "./generated_package/src/index.js";

type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
declare function is<A, B>(ok: Equal<A, B>): void;
declare const db: Database;
declare const repeated: Binding<Models.Person, {
  flags: ManyValues<Models.ValBool, boolean>;
  spans: ManyValues<Models.ValDuration, string>;
}, Models.Person>;

// The design's purchase, in this schema: take a point from one person and
// record that it acted on another.
const actor = Person.get("P1").where(Person.score.gt(0n));
const target = Person.get("P2").where(Person.score.ge(actor.score));
const purchase = plan(
  actor.set({ score: actor.score.sub(1n) }),
  target.set({ nickname: "seen" }),
  Interaction.insert({ identifier: "X1", nickname: "first", actor, target }),
).first();

export async function callback(tx: MigrationTransaction): Promise<void> {
  const people = await tx.read(Person.all());
  is<typeof people, Models.Person[]>(true);
  const mixed = await tx.write(block => [block.stage(actor.set({ score: 2n }).count()), block.stage(actor.first())]);
  is<typeof mixed, [bigint, Models.Person | null]>(true);
  // @ts-expect-error a callback read cannot run a write plan
  await tx.read(purchase);
  // @ts-expect-error a callback read block cannot stage writes
  await tx.read(block => [block.stage(purchase)]);
}

export async function steps(): Promise<void> {
  const a = await db.write(purchase);
  is<typeof a, Models.Interaction | null>(true);
  const [b, c] = await db.write((tx) => [tx.stage(purchase), tx.stage(Interaction.insert({ identifier: "X2", target }))]);
  is<typeof b, Models.Interaction | null>(true);
  is<typeof c, Models.Interaction[]>(true);
  const people = Person.where(Person.score.gt(0n), Person.aliases.eq("x"));
  // An Integer and a Double field compare with each other, as in TypeDB; a text field compares with neither.
  Person.where(Person.valDouble.ne(Person.score), Person.score.ge(Person.valDouble));
  // @ts-expect-error an Integer field does not compare with a String field
  Person.where(Person.score.eq(Person.identifier));
  const d = await db.read(people.where(people.aliases.isPresent(), people.aliases.startsWith("x")).sort(people.identifier).limit(10));
  is<typeof d, Models.Person[]>(true);
  const e = await db.read(Person.all().count());
  is<typeof e, bigint>(true);
  const f = await db.read(Person.get("P3").first());
  is<typeof f, Models.Person | null>(true);
  Robot.get(1n);
  // @ts-expect-error Actor has no key of its own, although Person and Robot each have one
  Actor.get;
  const family = await db.read(Party.get("M1"));
  is<typeof family, Models.Party[]>(true);
  for (const row of family) {
    switch (row.__typebridgeModel) {
      case '{"kind":"entity","label":"employee"}':
      case '{"kind":"entity","label":"manager"}':
      case '{"kind":"entity","label":"contractor"}': break;
      default: row satisfies never;
    }
  }
  const relation = await db.read(Association.all().one());
  switch (relation.__typebridgeModel) {
    case '{"kind":"relation","label":"friendship"}': break;
    // TypeScript does not narrow a non-union object to never.
    default: relation.__typebridgeModel satisfies never;
  }
  const [employee] = await db.read(Employee.all());
  const copy = Employee.decodeSnapshot(Employee.encodeSnapshot(employee!));
  is<typeof copy, Models.Employee>(true);
  Party.encodeSnapshot(copy);
  if (employee?.__typebridgeModel === '{"kind":"entity","label":"manager"}') {
    is<typeof employee, Models.Manager>(true);
    is<typeof employee.managerNote.value, string>(true);
  }
  Employee.where(Employee.identifier.eq("M1"));
  Manager.where(Manager.identifier.eq("M1"));
  const employeeBinding = Employee.all();
  employeeBinding.where(employeeBinding.is(Employee), employeeBinding.isExact(Manager));
  // @ts-expect-error an abstract type cannot be matched exactly
  Party.all().isExact(Party);
  // @ts-expect-error a key cannot name an exact abstract model
  Party.getExact("E1");
  // @ts-expect-error an abstract type cannot be inserted on a missed put
  Party.putExact({});

  type UnionBinding = Binding<Models.Employee, Models.EmployeeFields, Models.Employee>;
  // @ts-expect-error the Employee row union cannot replace the binding's exact field owner
  const wide: UnionBinding = employeeBinding;
  // @ts-expect-error selecting just the reducer cannot widen its field owner either
  const wideReducer: UnionBinding["reduce"] = employeeBinding.reduce;
  // @ts-expect-error the model's where also requires its exact field owner
  const wideModel: Model<Models.Employee, Models.EmployeeFields, "identifier", Models.Employee, true> = Employee;
  // @ts-expect-error grouped reducers can only use fields of the original binding
  const wideGroup: Grouped<Models.Rank, Models.Employee> = employeeBinding.groupBy(Employee.rank);
  // @ts-expect-error Manager.rank belongs to Manager even though Employee declares rank
  employeeBinding.where(Manager.rank.gt(1n));
  // @ts-expect-error a parent binding cannot sort by a subtype's rank
  employeeBinding.sort(Manager.rank);
  // @ts-expect-error a parent binding cannot sum a subtype's rank
  employeeBinding.reduce(sum(Manager.rank));
  // @ts-expect-error a parent binding cannot group by a subtype's rank
  employeeBinding.groupBy(Manager.rank);
  // @ts-expect-error even an inherited field belongs to the model it is spelled on
  Employee.where(Manager.identifier.eq("M1"));
  // @ts-expect-error a subtype-only predicate cannot filter the parent binding
  Party.all().where(Employee.rank.gt(0n));
  // @ts-expect-error a parent binding cannot sort by a subtype's field
  Party.all().sort(Employee.rank);
  // @ts-expect-error a parent reduction cannot sum a subtype's field
  Party.all().reduce(count(), sum(Employee.rank));
  // @ts-expect-error a parent binding cannot group by a subtype's field
  Party.all().groupBy(Employee.rank);
  // @ts-expect-error an update cannot read a subtype's field on the receiving binding
  employeeBinding.set({ partyName: Manager.managerNote });
  // @ts-expect-error a Party condition can also match outside Manager
  Manager.where(Party.identifier.eq("M1"));
  const parent = Party.where(Party.identifier.eq("M1"));
  const updated = await db.write(parent.set({ partyName: "renamed" }));
  const deleted = await db.write(parent.delete());
  is<typeof updated, Models.Party[]>(true);
  is<typeof deleted, Models.Party[]>(true);
  const exact = await db.read(Employee.exact());
  is<typeof exact, ExactEmployee[]>(true);
  Membership.exact();
  // @ts-expect-error an abstract model has no exact scan
  Party.exact;
  const party = { identifier: "P1", partyName: "Pat" };
  // @ts-expect-error an abstract entity has no insert
  Party.insert(party);
  // @ts-expect-error an abstract entity has no put
  Party.put(party);
  // @ts-expect-error an abstract entity has no list insert
  Party.insert([party]);
  // @ts-expect-error an abstract entity has no list put
  Party.put([party]);
  const association = { identifier: "A1", participant: Participant.get("P1"), peer: Participant.get("P2") };
  // @ts-expect-error an abstract relation has no insert
  Association.insert(association);
  // @ts-expect-error an abstract relation has no put
  Association.put(association);
  // @ts-expect-error an abstract relation has no list insert
  Association.insert([association]);
  // @ts-expect-error an abstract relation has no list put
  Association.put([association]);
  // @ts-expect-error scans already include subtypes
  Employee.subtypes;
  // @ts-expect-error relation scans also include subtypes
  Membership.subtypes;
  Manager.get("M1"); // Inherits Party's key through Employee.
  // A literal insert answers its rows, as TypeDB does; one() narrows.
  const rows = await db.write(Employee.insert({ identifier: "E1", partyName: "Eve", rank: 1n }));
  is<typeof rows, Models.Employee[]>(true);
  const g = await db.write(Employee.insert({ identifier: "E1", partyName: "Eve", rank: 1n }).one());
  is<typeof g, Models.Employee>(true);
  if (g.iid !== null) {
    const byIid = await db.read(Party.where(Party.iid.eq(g.iid)).first());
    is<typeof byIid, Models.Party | null>(true);
    // @ts-expect-error an IID lookup takes a validated Iid
    Party.iid.eq(g.iid.toString());
    // @ts-expect-error IID lookup supports equality only
    Party.iid.ne(g.iid);
  }
  const employees = await db.write(Employee.put({ identifier: "E1", partyName: "Eve", rank: 1n }));
  is<typeof employees, Models.Employee[]>(true);
  const input = [{ identifier: "E1", partyName: "Eve", rank: 1n }] as const;
  const inserted = await db.write(Employee.insert(input));
  const put = await db.write(Employee.put(input));
  is<typeof inserted, Models.Employee[]>(true);
  is<typeof put, Models.Employee[]>(true);
  const exactKey = await db.read(Employee.getExact("E1"));
  type ExactEmployee = Exclude<Models.Employee, Models.Manager>;
  is<typeof exactKey, ExactEmployee[]>(true);
  const exactPut = await db.write(Employee.putExact(input[0]));
  const exactBulk = await db.write(Employee.putExact(input));
  is<typeof exactPut, ExactEmployee[]>(true);
  is<typeof exactBulk, ExactEmployee[]>(true);
  const hired = await db.write(Employee.insert(input).count());
  is<typeof hired, bigint>(true);
  // @ts-expect-error Person owns the multi-valued aliases field
  Person.insert([]);
  Many.put({});
  // @ts-expect-error every input row needs the required fields
  Employee.insert([{ identifier: "E1", partyName: "Eve" }]);
  // @ts-expect-error input rows accept literal values only
  Employee.put([{ ...input[0], rank: actor.score }]);
  // A relation's rows take bindings, keyed models and keyed references.
  Interaction.insert([{ identifier: "X1", target }]).count();
  const readPlayer = await db.read(target.one());
  const withPlayer = Interaction.insert({ identifier: "X1", target: readPlayer });
  const targetRef = Person.reference(readPlayer.iid, { identifier: readPlayer.identifier });
  Interaction.put({ identifier: "X1", target: targetRef });
  // @ts-expect-error a reference is a write input, not a match
  Interaction.target.eq(targetRef);
  const writtenRelation = await db.write(withPlayer.one());
  Interaction.put([writtenRelation]);
  Interaction.insert([{ identifier: "X1", actor: readPlayer, target: readPlayer }]);
  const record = Interaction.fromJson(Interaction.toJson(writtenRelation));
  Interaction.putExact(record);
  Interaction.insert([record]);
  // @ts-expect-error a key object omits the full player fields
  record.target.score;
  // @ts-expect-error wrong record type
  Person.insert(record);
  // @ts-expect-error link requires a binding
  Interaction.all().link({ target: readPlayer });
  // @ts-expect-error role conditions require a binding
  Interaction.target.eq(readPlayer);
  // @ts-expect-error a relation cannot play the target role
  Interaction.insert({ identifier: "X1", target: writtenRelation });
  // @ts-expect-error a list write is a standalone plan
  plan(Employee.insert(input), actor);
  // @ts-expect-error a list write has no window
  Employee.put(input).first();
  const g2 = await db.write(plan(actor.set({ score: 0n }), Employee.insert({ identifier: "E2", partyName: "Ed", rank: 2n })));
  is<typeof g2, Models.Employee[]>(true);
  const lines = Interaction.where(Interaction.target.eq(target), Interaction.nickname.startsWith("f"));
  const groupedLines = await db.read(select(target, collect(lines)));
  is<typeof groupedLines, [Models.Person, Models.Interaction[]][]>(true);
  // @ts-expect-error collect takes a model binding
  collect(lines.nickname);
  const recorded = Interaction.get("X1").where(Interaction.actor.eq(actor));
  // Every concrete actor (person, robot) is a member, so an actor binding
  // plays the role in a match and in an insert. A robot plays no employee:
  // TypeDB narrows the binding to the persons in a match, and refuses to
  // write it as one (INF4).
  const actors = Actor.all();
  Membership.where(Membership.member.eq(actors));
  Membership.insert({ member: actors });
  Employment.where(Employment.employee.eq(actors));
  // @ts-expect-error not every actor plays employee, so no write takes the binding
  Employment.insert({ employee: actors });
  // @ts-expect-error no robot plays employee
  Employment.where(Employment.employee.eq(Robot.all()));
  const update = plan(actor.set({ score: 1n }), recorded.set({ nickname: "updated" }), select(recorded, actor));
  const h = await db.write(update);
  is<typeof h, [Models.Interaction, Models.Person][]>(true);
  // @ts-expect-error a final select still requires a write transaction after set
  await db.read(update);
  const i = await db.read(select(target, optional(lines), target.score, lines.nickname, target.valDatetime).limit(10));
  is<typeof i, [Models.Person, Models.Interaction | null, bigint | null, string | null, Date | null][]>(true);
  const call = qualifyingScore(target, 1n);
  const chief = Chief.get("C1");
  Staff.encodeSnapshot(await db.read(chief.one()));
  Roster.where(Roster.member.eq(chief));
  staffWeight(chief);
  // @ts-expect-error Observation is outside the Staff subtree
  staffWeight(Observation.all());
  const qualified = await db.read(select(call, qualifyingScore(target, call)));
  is<typeof qualified, [bigint | null, bigint | null][]>(true);
  const individual = await db.read(select(target.nickname));
  is<typeof individual, [string | null][]>(true);
  const fields = await db.read(select(target, target.identifier, target.nickname, call, target.score.add(1n), target.score.add(call), call.sub(1n)));
  is<typeof fields, [Models.Person, string, string | null, bigint | null, bigint, bigint | null, bigint | null][]>(true);
  for (const [, identifier, nickname, score] of fields) {
    identifier.toUpperCase();
    if (nickname !== null) nickname.toUpperCase();
    if (score !== null) score + 1n;
    // @ts-expect-error a nickname may be absent
    nickname.toUpperCase();
    // @ts-expect-error a function may return no answer
    score + 1n;
  }
  // @ts-expect-error the function's first argument is a Person binding
  qualifyingScore(Robot.get(1n), 1n);
  // @ts-expect-error a loaded Person is not a binding
  qualifyingScore(d[0]!, 1n);
  // @ts-expect-error the minimum is an integer
  qualifyingScore(target, "1");
  // @ts-expect-error a stream-returning schema function has no step callable
  type StreamFunction = typeof import("./generated_package/src/index.js").findEvents;
  const values = await db.read(select(target.score, target.score.add(1n), target.valDate, target.valDatetime, target.valDatetimeTz));
  is<typeof values, [bigint, bigint, Date, Date, Date][]>(true);
  const numeric = await db.read(select(target.score.div(2n).add(0.25), target.valDecimal.mod("2"), target.score.mod(2n)));
  is<typeof numeric, [number, number, bigint][]>(true);
  // An Integer and a Double mix in arithmetic as they do in comparisons; TypeDB answers a Double.
  const mixed = await db.read(select(target.valDouble.mul(target.score), target.score.add(target.valDouble), target.score.mod(target.score)));
  is<typeof mixed, [number, number, bigint][]>(true);
  // @ts-expect-error an object with an optional property is not an optional column
  select({ optional: target });
  const times = await db.read(target.reduce(min(Person.valDatetime), max(Person.valDatetime)));
  is<typeof times, [Date | null, Date | null]>(true);
  target.where(Person.valDatetime.eq("2026-07-29T12:34:56"), Person.valDatetime.le(new Date()));
  target.where(Person.valBool.eq(true), target.valDuration.ne("P1D"), Person.identifier.lt("Z"), target.aliases.ge("A"));
  repeated.where(repeated.flags.ne(false), repeated.spans.eq("P1D"));
  // @ts-expect-error boolean fields have no ordering
  Person.valBool.gt(false);
  // @ts-expect-error a duration's string representation does not give it string ordering
  target.valDuration.lt("P2D");
  // @ts-expect-error the element domain also determines the comparisons of a many-valued field
  repeated.flags.le(true);
  // @ts-expect-error a many-valued duration field has no ordering
  repeated.spans.ge("P1D");
  target.set({ valDatetime: "2026-07-29T12:34:56", valDate: new Date() });
  target.set({ valDatetime: target.valDatetime });
  const j = await db.read(cross(Person.all(), Interaction.all()).limit(10));
  is<typeof j, [Models.Person, Models.Interaction][]>(true);
  const k = await db.write(plan(cross(actor, target), Interaction.insert({ identifier: "X4", actor, target })));
  is<typeof k, Models.Interaction[]>(true);
  const page = Person.all().sort(Person.nickname).limit(1);
  const l = await db.read(page.reduce(count(), sum(Person.score), max(Person.score)));
  is<typeof l, [bigint, bigint, bigint | null]>(true);
  const decimals = await db.read(page.reduce(sum(Person.valDecimal), mean(Person.valDecimal)));
  is<typeof decimals, [string, number | null]>(true);
  // @ts-expect-error a text field has no numeric sum
  sum(Person.identifier);
  // @ts-expect-error duration is also a string, but has no numeric mean
  mean(Person.valDuration);
  const m = await db.read(page.groupBy(Person.score).reduce(count()));
  is<typeof m, [Models.Score, [bigint]][]>(true);
  // Dana within one network-link hop of Ada; roles of another relation do not type.
  const [ada, dana] = [Person.get("ada"), Person.all()];
  const hop = reachable(ada, dana, NetworkLink, NetworkLink.origin, NetworkLink.destination, { minimum: 1, maximum: 1 });
  const reached = await db.read(select(ada, dana.where(hop)));
  is<typeof reached, [Models.Person, Models.Person][]>(true);
  // A role takes several players, linked in one insert.
  const linked = await db.write(NetworkLink.insert({ identifier: "L1", origin: ada, destination: ada, participant: [ada, dana] }));
  is<typeof linked, Models.NetworkLink[]>(true);
  // @ts-expect-error a role of Membership is not a role of NetworkLink
  reachable(ada, dana, NetworkLink, Membership.member, NetworkLink.destination, { minimum: 1, maximum: 1 });
  // A binding key groups by its things, TypeQL's `groupby $p`: the key is the model.
  const everyone = Person.all();
  const byPerson = await db.read(everyone.groupBy(everyone).reduce(count()));
  is<typeof byPerson, [Models.Person, [bigint]][]>(true);
  const byPersonScore = await db.read(everyone.groupBy(everyone, Person.score).reduce(count()));
  is<typeof byPersonScore, [[Models.Person, Models.Score], [bigint]][]>(true);
  const n = await db.write(lines.delete().count());
  is<typeof n, bigint>(true);
  const o = await db.write(Interaction.all().sort(Interaction.identifier.desc()).limit(1).set({ nickname: "last" }));
  is<typeof o, Models.Interaction[]>(true);
  const p = await db.read((tx) => [tx.stage(Person.all().sort(Person.identifier).offset(20).limit(10)), tx.stage(Person.all().count())]);
  is<typeof p, [Models.Person[], bigint]>(true);
  const q = d[0]?.score.value;
  is<typeof q, bigint | undefined>(true);
  // Step models carry the canonical codecs and factories of their tokens.
  const bytes: Uint8Array = Person.encodeSnapshot(d[0]!);
  // @ts-expect-error a snapshot needs a loaded person
  Person.encodeSnapshot(actor);
  // @ts-expect-error the binding and the loaded model have different types
  void (actor === d[0]!);
  // @ts-expect-error a plan field has no loaded scalar value
  actor.score.value;
  is<ReturnType<typeof Person.decodeSnapshot>, Models.Person>(true);
  void bytes;
  const score = Score.create(3n);
  is<typeof score, Models.Score>(true);
  is<ReturnType<typeof Score.decodeAttribute>, Models.Score>(true);
  const named = Person.nickname.isPresent().and(Person.identifier.startsWith("P").or(Person.score.lt(3n)));
  const r = await db.read(Person.where(named, Person.score.le(actor.score)).limit(5));
  is<typeof r, Models.Person[]>(true);
  const s = await db.write(lines.link({ actor }));
  is<typeof s, Models.Interaction[]>(true);
  const t: string = String(purchase.explain());
  void t;

  // @ts-expect-error a write plan on a read
  await db.read(purchase);
  // @ts-expect-error a write staged in a read transaction
  await db.read((tx) => [tx.stage(purchase)]);
  // @ts-expect-error a selection that includes a write is a write plan
  await db.read(select(Interaction.insert({ identifier: "X5", target }), target));
  // @ts-expect-error 3 is not a stage
  plan(actor.set({ score: 0n }), 3, lines);
  // @ts-expect-error the last stage has no rows
  plan(lines, actor.score);
  // @ts-expect-error first() narrows only the last step
  plan(actor.first(), lines);
  // @ts-expect-error a count is only a result
  plan(Person.all().count(), lines);
  // @ts-expect-error wrong value type
  actor.set({ score: "x" });
  actor.set({ nickname: null, score: 1n });
  // @ts-expect-error a required field cannot be cleared
  actor.set({ score: null });
  // @ts-expect-error a key cannot be cleared
  actor.set({ identifier: null });
  // @ts-expect-error the key cannot be set
  actor.set({ identifier: "x" });
  // @ts-expect-error a many-valued field is not set
  actor.set({ aliases: "x" });
  // @ts-expect-error a scalar write requires one value per model
  actor.set({ nickname: Person.aliases });
  // @ts-expect-error binding a model by key does not make its aliases scalar
  actor.set({ nickname: actor.aliases });
  // @ts-expect-error a class field used as a sort key must be scalar
  people.sort(Person.aliases);
  // @ts-expect-error a bound sort key must also be scalar
  people.sort(people.aliases);
  // @ts-expect-error a multi-valued class field has no descending sort
  people.sort(Person.aliases.desc());
  // @ts-expect-error a multi-valued bound field has no descending sort
  people.sort(people.aliases.desc());
  // @ts-expect-error a multi-valued field is not a scalar selection column
  select(actor.aliases);
  // @ts-expect-error a role player of the wrong model
  Interaction.insert({ identifier: "X6", target: lines });
  // @ts-expect-error a required player is missing
  Interaction.insert({ identifier: "X7" });
  // @ts-expect-error another model's class field inside where
  Interaction.where(Person.score.gt(0n));
  // @ts-expect-error a stored condition on Person's fields inside Interaction.where
  Interaction.where(named);
  // @ts-expect-error a class field in a selection has no receiving binding
  select(target, Person.score);
  // @ts-expect-error a class field in a reducer needs a binding's rows
  select(target, lines).reduce(sum(Person.score));
  // @ts-expect-error a model without a key has no get
  Membership.get("x");
  // @ts-expect-error exists() reads; a write has none
  actor.set({ score: 0n }).exists();
  // @ts-expect-error startsWith compares strings
  Person.score.startsWith("1");
  // @ts-expect-error arithmetic takes a value of its own domain
  Person.score.sub("wrong");
  // @ts-expect-error arithmetic is numeric, as in TypeDB
  Person.identifier.add("x");
  // @ts-expect-error arithmetic is numeric, as in TypeDB
  Person.valDate.sub(new Date("2026-07-29"));
  void [Person.valDecimal.add("1.5"), Person.valDouble.mul(2.5)];
}

// A field named as a step model's member is spelled with a trailing underscore.
export function escapedFieldNames(): void {
  const named = Named.get("key").where(Named.set_.eq("old").and(Named.thing_.isPresent()));
  void [named.set({ set_: "new" }), Named.recording_, Named.field_, Named.open_, Named.modelType_, Named.byIid_];
}

// The package carries no 2.x surface (managers, the query session,
// recording, host exchanges).
// @ts-expect-error the query session is not public
import type { QuerySession } from "./generated_package/src/index.js";
// @ts-expect-error host-exchange connections are removed; use connectProxy
import type { ExchangeConnection } from "./generated_package/src/index.js";
// @ts-expect-error recording handles are not public
import type { PersonHandle } from "./generated_package/src/index.js";
export function rootHasNoManagers(): void {
  // @ts-expect-error a step model has no manager
  Person.manager;
}
