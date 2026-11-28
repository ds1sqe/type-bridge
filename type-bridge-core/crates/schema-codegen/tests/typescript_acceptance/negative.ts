import { Iid } from "@type-bridge/node";
import {
  Actor,
  Container,
  Employment,
  Event,
  FunctionCall,
  Identifier,
  Membership,
  Person,
  Robot,
  Score,
  ValBool,
  ValConstrained,
  ValDate,
  ValDatetime,
  ValDatetimeTz,
  ValDecimal,
  ValDouble,
  ValDuration,
  ExchangeConnection,
  QuerySession,
  count,
  mean,
  qualifyingScore,
  sum,
} from "./generated_package/src/legacy.js";
import { Person as ForeignPerson } from "./generated_foreign/src/legacy.js";
import { type Database } from "@type-bridge/node";
import { type StagedTransaction, Plan } from "@type-bridge/node/internal";

const identifier = Identifier.create("person-1");
const person = (value: Identifier): Person => Person.create({
  identifier: value,
  score: Score.create(3n),
  valBool: ValBool.create(true),
  valConstrained: ValConstrained.create(20n),
  valDate: ValDate.create(new Date("2026-07-29T00:00:00Z")),
  valDatetime: ValDatetime.create(new Date("2026-07-29T12:34:56Z")),
  valDatetimeTz: ValDatetimeTz.create(new Date("2026-07-29T12:34:56Z")),
  valDecimal: ValDecimal.create("3.5"),
  valDouble: ValDouble.create(3.5),
  valDuration: ValDuration.create("PT3S"),
});
const personReference = Person.reference(new Iid("0xa1"), { identifier });
const eventReference = Event.reference(new Iid("0xe1"), {});
declare const exactPersonManager: ReturnType<typeof Person.manager>;
declare const maybeIdentifier: string | undefined;
declare const database: Database;
const querySession = new QuerySession(database);
const personVar = querySession.var(Person);
// @ts-expect-error TS2554 missing-value ordering was removed; filter to present fields
personVar.field(Person.identifier).asc("first");
const eventVar = querySession.var(Event);
const employmentVar = querySession.var(Employment);
// @ts-expect-error TS2379 An abstract actor has no direct instances.
querySession.exact(Actor);
const exactRobotVar = querySession.exact(Robot);
const subtypeRobotVar = querySession.subtypes(Robot);
declare const booleanCall: FunctionCall<boolean>;

// @ts-expect-error TS2345 subject is required
Event.create({});
// @ts-expect-error TS2345 employee is required
Employment.create({});
// @ts-expect-error TS2740 a reference facet is not a complete player
Employment.create({ employee: personReference });
// @ts-expect-error TS2353 the specialized-away parent role is not a create member
Employment.create({ employee: person(identifier), member: person(identifier) });
// @ts-expect-error TS2322 owner and role brands differ
const wrongOwner: typeof Employment.employee = Membership.member;
// @ts-expect-error TS2740 a sequence role cannot receive a scalar reference
Container.create({ item: eventReference });
// @ts-expect-error TS2345 owns values use the projected attribute model
person(7);
// @ts-expect-error TS2345 string attributes take their canonical scalar directly
Identifier.create({});
// @ts-expect-error TS2345 long attributes require bigint rather than number
Score.create(7);
// @ts-expect-error TS2540 complete attribute values are readonly
identifier.value = "replacement";
// @ts-expect-error TS2540 complete IIDs are readonly
identifier.iid = "replacement-iid";
// @ts-expect-error TS2345 projected managers reject structurally forged connections
Person.manager({});
// @ts-expect-error TS2345 an exact person manager cannot insert an event
exactPersonManager.insert(Event.create({ subject: person(identifier) }));
// @ts-expect-error TS2322 undefined filter values would be omitted by JSON serialization
exactPersonManager.filter({ identifier: maybeIdentifier });
// @ts-expect-error TS2345 field tokens retain their exact generated owner
eventVar.field(Person.identifier);
// @ts-expect-error TS2345 comparisons retain the exact generated attribute wrapper
personVar.field(Person.identifier).eq(Score.create(3n));
// @ts-expect-error TS2345 prior function calls retain their exact scalar domain
qualifyingScore(querySession, personVar, booleanCall);
// @ts-expect-error TS2345 generated relation roles retain their accepted player union
employmentVar.role(Employment.employee).links(eventVar);
// @ts-expect-error TS2345 an unrelated concrete subtype remains rejected
eventVar.role(Event.subject).links(exactRobotVar);
// @ts-expect-error TS2345 a subtype root whose closure has no accepted player remains rejected
eventVar.role(Event.subject).links(subtypeRobotVar);
// @ts-expect-error TS2555 generated queries require at least one selection
querySession.select();
// @ts-expect-error TS2345 generated named queries require at least one selection
querySession.queryNamed({});
// @ts-expect-error TS2379 generated query tokens are nominal to one emitted package
querySession.var(ForeignPerson);
// @ts-expect-error TS2345 generated field tokens are nominal to one emitted package
personVar.field(ForeignPerson.identifier);
// @ts-expect-error TS2345 generated positional query typing is capped at sixteen selections
querySession.select(personVar, personVar, personVar, personVar, personVar, personVar, personVar, personVar, personVar, personVar, personVar, personVar, personVar, personVar, personVar, personVar, personVar);
// @ts-expect-error TS2345 aggregate fields must carry a generated long or double value
mean(personVar.field(Person.identifier));
// @ts-expect-error TS2345 aggregate fields must carry a generated long or double value
sum(personVar.identifier);
// @ts-expect-error TS2555 generated aggregate terms are non-empty
querySession.select(personVar).reduce();
// @ts-expect-error TS2345 generated aggregate typing is capped at sixteen terms
querySession.select(personVar).reduce(count(personVar),
  count(personVar), count(personVar), count(personVar),
  count(personVar), count(personVar), count(personVar), count(personVar),
  count(personVar), count(personVar), count(personVar), count(personVar),
  count(personVar), count(personVar), count(personVar), count(personVar),
  count(personVar),
);
// @ts-expect-error TS2322 a count reduces to bigint, not string
const wrongCountType: readonly [string] = await querySession.select(personVar).reduce(count(personVar));
// @ts-expect-error TS2322 an integer sum reduces to bigint, not number
const wrongSumType: readonly [number] = await querySession.select(personVar).reduce(sum(personVar.score));
// @ts-expect-error TS2345 sort keys come from a selected binding
querySession.select(personVar).sort(exactRobotVar.robotId.asc());
// @ts-expect-error TS2345 sort keys come from a selected binding of a tuple selection
querySession.select(personVar, eventVar).sort(exactRobotVar.robotId.asc());
// @ts-expect-error TS2345 a collected binding is not a sort scope
querySession.select(personVar.collect()).sort(personVar.identifier.asc());
// @ts-expect-error TS2345 a named selection sorts by its selected bindings only
querySession.queryNamed({ person: personVar }).sort(exactRobotVar.robotId.asc());
// @ts-expect-error TS2345 a collection orders by its own binding
personVar.collect().sort(exactRobotVar.robotId.asc());
// @ts-expect-error TS2554 first takes no order; use sort
querySession.select(personVar).first({ sort: [personVar.identifier.asc()] });
// @ts-expect-error TS2353 rows takes no order; use sort
querySession.select(personVar).rows({ limit: 1, sort: [personVar.identifier.asc()] });
// @ts-expect-error TS2684 rootless count needs a one-binding selection
querySession.select(personVar, eventVar).count();
// @ts-expect-error TS2684 explained rootless count needs a one-binding selection
querySession.select(personVar, eventVar).explain.count();
// @ts-expect-error TS2353 explained rows takes no order; use sort
querySession.select(personVar).explain.rows({ limit: 1, sort: [personVar.identifier.asc()] });
// @ts-expect-error TS2739 explain is synchronous and returns no rows
const explainedRowsAreNotRows: Promise<readonly Person[]> = querySession.select(personVar).explain.rows({ limit: 1 });
// @ts-expect-error TS2684 reduce needs a one-binding selection
querySession.queryNamed({ person: personVar }).reduce(count(personVar));
// @ts-expect-error TS2769 groupBy needs a one-binding selection
querySession.select(personVar.collect()).groupBy(personVar.score);
// @ts-expect-error TS2322 terminals return promises on every connection kind
const synchronousCount: bigint = querySession.select(personVar).countBy(personVar);
// @ts-expect-error TS2345 QuerySession requires a QueryConnection
new QuerySession({ advertisement: new Uint8Array() });
// @ts-expect-error TS2740 ExchangeConnection answer limits are QueryExecutionResourceLimits
new ExchangeConnection(new Uint8Array(), async () => new Uint8Array(), { answerLimits: {} });
const negativePlan = Plan.builder();
const negativePerson = negativePlan.exact(Person);
// @ts-expect-error TS2345 a plan field belongs to the thing's own model
negativePlan.field(negativePerson, Robot.robotId);
// @ts-expect-error TS2345 plan literals are typed: a number is not a long
negativePlan.field(negativePerson, Person.score).gt(1);

declare const stagedTransaction: StagedTransaction;
const stagedSession = new QuerySession(stagedTransaction);
const stagedRoot = stagedSession.exact(Person);
const stagedPerson = await stagedSession.select(stagedRoot).one();
// @ts-expect-error TS2740 a pending model is not a committed model
const pendingAsModel: Person = stagedPerson;
// @ts-expect-error TS2345 a pending answer is not a scalar field input
stagedRoot.field(Person.score).eq(stagedPerson);

// @ts-expect-error TS2345 IID reference arguments are nominal.
Person.reference("0xa1", { identifier });
// @ts-expect-error TS2345 IID predicates reject strings.
personVar.iid("0xa1");
// @ts-expect-error TS2322 IID lists reject string members.
personVar.iidIn(["0xa1"]);
// @ts-expect-error TS2322 Manager IID keywords reject strings.
exactPersonManager.filter({ iid: "0xa1" });
// @ts-expect-error TS2322 Manager IID lists reject string members.
exactPersonManager.filter({ iid__in: ["0xa1"] });
// @ts-expect-error TS2345 By-IID reads reject strings.
exactPersonManager.getByIid("0xa1");

// @ts-expect-error TS2322 Model IIDs are nominal values, not strings.
const plainReferenceIid: string | null = personReference.iid;
const iidBuilder = Plan.builder();
const textColumn = iidBuilder.input("target", "string");
const iidTarget = iidBuilder.exact(Person);
// @ts-expect-error TS2345 IID input predicates require nominal IID columns.
iidBuilder.byIidInput(iidTarget, textColumn);
// @ts-expect-error TS2345 Authored by-IID helpers reject strings.
Plan.build(() => Person.byIid("0xa1"));

// Known gaps: these calls currently type-check. When the owner narrows the API,
// move them to the diagnostic matrix above with their expected compiler codes.
exactPersonManager.filter({ nonexistent_field: Score.create(1n) }); // known-gap: unknown-filter

declare const neverValue: never;
declare const unvalued: import("./generated_package/src/runtime.js").BoundField<never>;
// @ts-expect-error TS2684 An unvalued field has no range domain.
unvalued.lt(unvalued);
// @ts-expect-error TS2684 An unvalued field has no text domain.
unvalued.contains(neverValue);

Person.create({
  valConstrained: 20n,
  // @ts-expect-error TS2322 wrong raw identifier scalar
  identifier: 3,
  // @ts-expect-error TS2322 wrong raw score scalar
  score: 3,
  // @ts-expect-error TS2322 wrong raw valBool scalar
  valBool: "true",
  // @ts-expect-error TS2322 wrong raw valDate scalar
  valDate: 3,
  // @ts-expect-error TS2322 wrong raw valDatetime scalar
  valDatetime: 3,
  // @ts-expect-error TS2322 wrong raw valDatetimeTz scalar
  valDatetimeTz: 3,
  // @ts-expect-error TS2322 wrong raw valDecimal scalar
  valDecimal: 3,
  // @ts-expect-error TS2322 wrong raw valDouble scalar
  valDouble: "3.5",
  // @ts-expect-error TS2322 wrong raw valDuration scalar
  valDuration: 3,
});
