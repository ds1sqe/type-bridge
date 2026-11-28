import { Iid } from "@type-bridge/node";
import {
  type BatchWriteResult,
  Actor,
  Aliases,
  Container,
  Counter,
  CounterValue,
  Employment,
  Event,
  Identifier,
  Interaction,
  Membership,
  Nickname,
  Party,
  Person,
  PlainActivity,
  PlayerStats,
  Robot,
  RobotId,
  Score,
  ValBool,
  ValConstrained,
  ValDate,
  ValDatetime,
  ValDatetimeTz,
  ValDecimal,
  ValDouble,
  ValDuration,
  count,
  findEvents,
  integerInput,
  max,
  mean,
  sum,
  qualifyingScore,
  type EventRef,
  type FunctionToken,
  type IntegerCall,
  type IntegerInput,
  type OrderedProjectedModelManager,
  type Page,
  type Predicate,
  type PersonRef,
  type Query,
  QuerySession,
  query as openQuery,
  ExchangeConnection,
  type ProxyConnection,
  type QueryConnection,
  QueryExecutionResourceLimits,
  connectProxy,
  schemaAuthority,
  SEMANTIC_SCHEMA_FINGERPRINT,
  PROJECTION_FINGERPRINT,
} from "./generated_package/src/legacy.js";
import { type ExecutionProgramExplanation, type Database } from "@type-bridge/node";
import { Plan, stagedTransaction as openStaged, type Pending, type StagedTransaction } from "@type-bridge/node/internal";

type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
type SemanticFingerprintAlgorithm = Assert<Equal<typeof SEMANTIC_SCHEMA_FINGERPRINT.algorithm, "sha256">>;
type ProjectionFingerprintDomain = Assert<Equal<typeof PROJECTION_FINGERPRINT.domain, "typebridge.binding.projection">>;
type PersonManager = OrderedProjectedModelManager<Person, '{"kind":"entity","label":"person"}'>;

const identifier = Identifier.create("person-1");
const identifierBytes = Identifier.encodeAttribute(identifier);
type _identifierBytes = Assert<Equal<typeof identifierBytes, Uint8Array>>;
const decodedIdentifier = Identifier.decodeAttribute(identifierBytes);
type _decodedIdentifier = Assert<Equal<typeof decodedIdentifier, Identifier>>;
const score = Score.create(3n);
const person = Person.create({
  identifier,
  aliases: ["first", Aliases.create("second")],
  score,
  valBool: ValBool.create(true),
  valConstrained: ValConstrained.create(20n),
  valDate: ValDate.create(new Date("2026-07-29T00:00:00Z")),
  valDatetime: ValDatetime.create(new Date("2026-07-29T12:34:56Z")),
  valDatetimeTz: ValDatetimeTz.create(new Date("2026-07-29T12:34:56Z")),
  valDecimal: ValDecimal.create("3.5"),
  valDouble: ValDouble.create(3.5),
  valDuration: ValDuration.create("PT3S"),
});
const rawPerson = Person.create({
  identifier: "person-1",
  aliases: ["first", Aliases.create("second")],
  score: 3n,
  valBool: true,
  valConstrained: 20n,
  valDate: new Date("2026-07-29T00:00:00Z"),
  valDatetime: new Date("2026-07-29T12:34:56Z"),
  valDatetimeTz: new Date("2026-07-29T12:34:56Z"),
  valDecimal: "3.5",
  valDouble: 3.5,
  valDuration: "PT3S",
});
type _rawPerson = Assert<Equal<typeof rawPerson, Person>>;
type _person = Assert<Equal<typeof person, Person>>;
const event = Event.create({ subject: person });
type _event = Assert<Equal<typeof event, Event>>;
const counter = Counter.create({ counterValue: CounterValue.create(1n) });
type _counter = Assert<Equal<typeof counter, Counter>>;
const robot = Robot.create({
  nickname: Nickname.create("actor-robot"),
  robotId: RobotId.create(1n),
  valConstrained: ValConstrained.create(20n),
});
type _robot = Assert<Equal<typeof robot, Robot>>;
const interaction = Interaction.create({
  actor: robot,
  identifier: Identifier.create("interaction-1"),
  target: person,
});
type _interaction = Assert<Equal<typeof interaction, Interaction>>;
const plainActivity = PlainActivity.create({ participant: person });
type _plainActivity = Assert<Equal<typeof plainActivity, PlainActivity>>;
const reference = Person.reference(new Iid("0xa1"), { identifier });
type _reference = Assert<Equal<typeof reference, PersonRef>>;
const eventReference = Event.reference(new Iid("0xe1"), {});
type _eventReference = Assert<Equal<typeof eventReference, EventRef>>;

Employment.create({ employee: person });
Container.create({ item: [eventReference] });
Membership.create({
  member: Robot.create({
    robotId: RobotId.create(1n),
    valConstrained: ValConstrained.create(20n),
  }),
});

const stats = PlayerStats({ wins: 3n, nickname: null });
type _stats = Assert<Equal<typeof stats, PlayerStats>>;
const identifierValue = identifier.value;
type _identifierValue = Assert<Equal<typeof identifierValue, string>>;
const scoreValue = score.value;
type _scoreValue = Assert<Equal<typeof scoreValue, bigint>>;
const completeIid = person.iid;
type _completeIid = Assert<Equal<typeof completeIid, Iid | null>>;
declare const database: Database;
const personManager = Person.manager(database);
type _personManager = Assert<Equal<typeof personManager, PersonManager>>;
personManager.insert(person);
personManager.put(person);
const insertedPeople = personManager.insertMany([person]);
type _insertedPeople = Assert<Equal<typeof insertedPeople, BatchWriteResult<Person>>>;
const putPeople = personManager.putMany([person]);
type _putPeople = Assert<Equal<typeof putPeople, BatchWriteResult<Person>>>;
const nativePersonManager = Person.manager(database);
const updatedPeople = nativePersonManager.updateMany([[new Iid("0xa1"), person]]);
type _updatedPeople = Assert<Equal<typeof updatedPeople, BatchWriteResult<Person>>>;
nativePersonManager.deleteMany([new Iid("0xa1")]);
const ordinaryCanonicalFilter = nativePersonManager.where();
void ordinaryCanonicalFilter;
void updatedPeople;
personManager.update(new Iid("0x1"), person);
personManager.delete(person);
personManager.delete(new Iid("0x1"));
const filteredPersonManager = personManager.filter({ score__gte: Score.create(3n) });
const inPersonManager = personManager.filter({
  score__in: [Score.create(3n), Score.create(4n)],
});
type _inPersonManager = Assert<Equal<typeof inPersonManager, PersonManager>>;
const missingPersonManager = personManager.filter({
  aliases__isnull: true,
});
type _missingPersonManager = Assert<Equal<typeof missingPersonManager, PersonManager>>;
const iidPersonManager = personManager.filter({
  iid__in: [new Iid("0x1"), new Iid("0x2")],
});
type _iidPersonManager = Assert<Equal<typeof iidPersonManager, PersonManager>>;
const filteredPeople = filteredPersonManager.all();
type _filteredPeople = Assert<Equal<typeof filteredPeople, readonly Person[]>>;
const firstFilteredPerson = filteredPersonManager.first();
type _firstFilteredPerson = Assert<Equal<typeof firstFilteredPerson, Person | null>>;
const filteredPersonCount = filteredPersonManager.count();
type _filteredPersonCount = Assert<Equal<typeof filteredPersonCount, bigint>>;
const filteredPersonExists = filteredPersonManager.exists();
type _filteredPersonExists = Assert<Equal<typeof filteredPersonExists, boolean>>;
const functionToken = findEvents;
type _functionToken = Assert<Equal<typeof functionToken, FunctionToken<
  "find-events",
  readonly [event: Event],
  AsyncIterable<Event>
>>>;
const querySession = openQuery(database);
const selectedPerson = querySession.exact(Person);
void querySession.select(selectedPerson).where(selectedPerson.score.ge(18n));
const personVar = querySession.exact(Person);
const minimum = integerInput(querySession, Score.create(2n));
type _minimum = Assert<Equal<typeof minimum, IntegerInput>>;
const qualifying = qualifyingScore(querySession, personVar, minimum);
type _qualifying = Assert<Equal<typeof qualifying, IntegerCall>>;
const qualifyingPredicate = qualifying.geField(personVar.field(Person.score));
type _qualifyingPredicate = Assert<Equal<typeof qualifyingPredicate, Predicate>>;
const nestedQualifying = qualifyingScore(querySession, personVar, qualifying);
type _nestedQualifying = Assert<Equal<typeof nestedQualifying, IntegerCall>>;
const nestedPredicate = qualifying.geCall(nestedQualifying);
type _nestedPredicate = Assert<Equal<typeof nestedPredicate, Predicate>>;
const eventVar = querySession.var(Event);
const employmentVar = querySession.var(Employment);
const partyVar = querySession.subtypes(Party);
const actorVar = querySession.subtypes(Actor);
void eventVar.role(Event.subject).links(querySession.subtypes(Actor));
const interactionVar = querySession.exact(Interaction);
const identifierPredicate = personVar.field(Person.identifier).eq(identifier);
const presentPredicate = personVar.field(Person.score).isPresent();
type _presentPredicate = Assert<Equal<typeof presentPredicate, Predicate>>;
const missingPredicate = personVar.field(Person.score).isMissing();
type _missingPredicate = Assert<Equal<typeof missingPredicate, Predicate>>;
const iidPredicate = personVar.iid(new Iid("0x1"));
type _iidPredicate = Assert<Equal<typeof iidPredicate, Predicate>>;
const iidSetPredicate = personVar.iidIn([new Iid("0x1"), new Iid("0x2")]);
type _iidSetPredicate = Assert<Equal<typeof iidSetPredicate, Predicate>>;
const employeePredicate = employmentVar.role(Employment.employee).links(personVar);
const actorPredicate = interactionVar.role(Interaction.actor).links(actorVar);
const actorInteractionQuery = querySession
  .select(interactionVar)
  .match(actorVar)
  .where(
    actorPredicate,
    actorVar.field(Actor.nickname).contains(Nickname.create("actor")),
  );
type _actorInteractionQuery = Assert<Equal<typeof actorInteractionQuery, Query<Interaction, Database>>>;
const personQuery = querySession
  .select(personVar)
  .where(identifierPredicate, qualifyingPredicate, nestedPredicate);
type _personQuery = Assert<Equal<typeof personQuery, Query<Person, Database>>>;
const clonedPersonQuery = personQuery.clone();
type _clonedPersonQuery = Assert<Equal<typeof clonedPersonQuery, Query<Person, Database>>>;
const personQueryClosed = personQuery.isClosed;
type _personQueryClosed = Assert<Equal<typeof personQueryClosed, boolean>>;
personQuery.close();
const querySessionClosed = querySession.isClosed;
type _querySessionClosed = Assert<Equal<typeof querySessionClosed, boolean>>;
querySession.close();
const tupleQuery = querySession.select(personVar, eventVar);
type _tupleQuery = Assert<Equal<typeof tupleQuery, Query<readonly [Person, Event], Database>>>;
const collectedQuery = querySession.select(
  personVar.collect().distinct(),
);
type _collectedQuery = Assert<Equal<typeof collectedQuery, Query<readonly Person[], Database>>>;
const namedQuery =
  querySession.queryNamed({
    person: personVar,
    events: eventVar.collect(),
  });
type _namedQuery = Assert<Equal<typeof namedQuery, Query<Readonly<{ person: Person; events: readonly Event[] }>, Database>>>;
const sixteenQuery = querySession.select(
  personVar, personVar, personVar, personVar, personVar, personVar, personVar, personVar,
  personVar, personVar, personVar, personVar, personVar, personVar, personVar, personVar,
);
const personOne = await personQuery.one();
type _personOne = Assert<Equal<typeof personOne, Person>>;
const personFirst = await personQuery.first();
type _personFirst = Assert<Equal<typeof personFirst, Person | null>>;
const personRows = await personQuery.rows({ limit: 10n });
type _personRows = Assert<Equal<typeof personRows, readonly Person[]>>;
// Sort is a modifier; limits accept a number or a bigint.
const sortedPersonQuery = personQuery
  .sort(personVar.identifier.asc())
  .sort(personVar.score.desc(), personVar.valBool.asc());
type _sortedPersonQuery = Assert<Equal<typeof sortedPersonQuery, Query<Person, Database>>>;
const sortedPersonRows = await sortedPersonQuery.rows({ limit: 10, offset: 0 });
type _sortedPersonRows = Assert<Equal<typeof sortedPersonRows, readonly Person[]>>;
const sortedPersonFirst = await sortedPersonQuery.first();
type _sortedPersonFirst = Assert<Equal<typeof sortedPersonFirst, Person | null>>;
const sortedPersonPage = await sortedPersonQuery.pageBy(personVar, { limit: 10, includeTotal: true });
type _sortedPersonPage = Assert<Equal<typeof sortedPersonPage, Page<Person>>>;
const sortedTupleRows = await tupleQuery
  .sort(personVar.identifier.asc())
  .rows({ limit: 10n });
type _sortedTupleRows = Assert<Equal<typeof sortedTupleRows, readonly (readonly [Person, Event])[]>>;
const sortedNamedRows = await namedQuery.sort(personVar.identifier.asc()).pageBy(personVar, { limit: 5 });
type _sortedNamedRows = Assert<Equal<typeof sortedNamedRows, Page<Readonly<{ person: Person; events: readonly Event[] }>>>>;
const sortedPartyRows = await querySession.select(partyVar).sort(partyVar.partyName.asc()).rows({ limit: 10 });
type _sortedPartyRows = Assert<Equal<typeof sortedPartyRows, readonly Party[]>>;
const partyRows = await querySession.select(partyVar).rows({ limit: 10n });
type _partyRows = Assert<Equal<typeof partyRows, readonly Party[]>>;
const personPage = await personQuery.pageBy(personVar, { limit: 10n });
type _personPage = Assert<Equal<typeof personPage, Page<Person>>>;
const personCount = await personQuery.countBy(personVar);
type _personCount = Assert<Equal<typeof personCount, bigint>>;
const personExists = await personQuery.existsBy(personVar);
type _personExists = Assert<Equal<typeof personExists, boolean>>;
const rootCount = await personQuery.count();
type _rootCount = Assert<Equal<typeof rootCount, bigint>>;
const rootExists = await personQuery.exists();
type _rootExists = Assert<Equal<typeof rootExists, boolean>>;
const scoreField = personVar.field(Person.score);
const boolField = personVar.field(Person.valBool);
const personAggregate = await personQuery.reduce(
  count(personVar),
  sum(scoreField),
  mean(scoreField),
);
type _personAggregate = Assert<Equal<typeof personAggregate, readonly [bigint, bigint, number | null]>>;
const groupedAggregate = await personQuery
  .match(employmentVar)
  .where(employeePredicate)
  .groupBy(employmentVar)
  .reduce(count(personVar), max(scoreField));
type _groupedAggregate = Assert<Equal<typeof groupedAggregate, readonly (
  readonly [Employment, readonly [bigint, bigint | null]]
)[]>>;
const fieldGroupedAggregate = await personQuery
  .groupBy(boolField)
  .reduce(count(personVar), sum(scoreField));
type _fieldGroupedAggregate = Assert<Equal<typeof fieldGroupedAggregate, readonly (
  readonly [ValBool, readonly [bigint, bigint]]
)[]>>;
const tupleFieldGroupedAggregate = await personQuery
  .groupBy(boolField, scoreField)
  .reduce(count(personVar));
type _tupleFieldGroupedAggregate = Assert<Equal<typeof tupleFieldGroupedAggregate, readonly (
  readonly [readonly [ValBool, Score], readonly [bigint]]
)[]>>;
const explainedRows = personQuery.explain.rows({ limit: 10 });
type _explainedRows = Assert<Equal<typeof explainedRows, ExecutionProgramExplanation>>;
const explainedCount = personQuery.explain.count();
type _explainedCount = Assert<Equal<typeof explainedCount, ExecutionProgramExplanation>>;
const explainedReduce = personQuery.explain.reduce(count(personVar), sum(scoreField));
type _explainedReduce = Assert<Equal<typeof explainedReduce, ExecutionProgramExplanation>>;
const explainedGrouped = personQuery.groupBy(boolField).explain.reduce(count(personVar));
type _explainedGrouped = Assert<Equal<typeof explainedGrouped, ExecutionProgramExplanation>>;
const explainedPage = personQuery.explain.pageBy(personVar, { limit: 10n });
type _explainedPage = Assert<Equal<typeof explainedPage, ExecutionProgramExplanation>>;
declare const advertisement: Uint8Array;
declare const exchange: (
  request: Uint8Array,
  signal?: AbortSignal,
) => Promise<Uint8Array>;
const exchangeConnection = new ExchangeConnection(advertisement, exchange, {
  answerLimits: new QueryExecutionResourceLimits({ items: 100n }),
});
const exchangeAdvertisement = exchangeConnection.advertisement;
type _exchangeAdvertisement = Assert<Equal<typeof exchangeAdvertisement, Uint8Array>>;
const proxy = await connectProxy("http://127.0.0.1:8080", {
  answerLimits: new QueryExecutionResourceLimits({ items: 100n }),
});
type _proxy = Assert<Equal<typeof proxy, ProxyConnection>>;
const connections = [database, proxy, exchangeConnection] as const satisfies readonly QueryConnection[];
type _connections = Assert<Equal<typeof connections, readonly [Database, ProxyConnection, ExchangeConnection]>>;
const proxySession = new QuerySession(proxy);
const proxyRows = await proxySession
  .select(proxySession.exact(Person))
  .rows({ limit: 10n });
type _proxyRows = Assert<Equal<typeof proxyRows, readonly Person[]>>;
const remoteSession = new QuerySession(exchangeConnection, {
  resources: new QueryExecutionResourceLimits({ items: 100n }),
});
const remotePersonVar = remoteSession.var(Person);
const remotePartyVar = remoteSession.subtypes(Party);
const remoteMinimum = integerInput(remoteSession, Score.create(2n));
type _remoteMinimum = Assert<Equal<typeof remoteMinimum, IntegerInput>>;
const remoteQualifying = qualifyingScore(
  remoteSession,
  remotePersonVar,
  remoteMinimum,
);
type _remoteQualifying = Assert<Equal<typeof remoteQualifying, IntegerCall>>;
const remoteNestedQualifying = qualifyingScore(
  remoteSession,
  remotePersonVar,
  remoteQualifying,
);
type _remoteNestedQualifying = Assert<Equal<typeof remoteNestedQualifying, IntegerCall>>;
const remotePersonQuery = remoteSession.select(remotePersonVar);
type _remotePersonQuery = Assert<Equal<typeof remotePersonQuery, Query<Person, ExchangeConnection>>>;
const clonedRemotePersonQuery = remotePersonQuery.clone();
type _clonedRemotePersonQuery = Assert<Equal<typeof clonedRemotePersonQuery, Query<Person, ExchangeConnection>>>;
const remotePersonQueryClosed = remotePersonQuery.isClosed;
type _remotePersonQueryClosed = Assert<Equal<typeof remotePersonQueryClosed, boolean>>;
remotePersonQuery.close();
const remoteSessionClosed = remoteSession.isClosed;
type _remoteSessionClosed = Assert<Equal<typeof remoteSessionClosed, boolean>>;
remoteSession.close();
const remoteNamedQuery =
  remoteSession.queryNamed({ person: remotePersonVar });
type _remoteNamedQuery = Assert<Equal<typeof remoteNamedQuery, Query<Readonly<{ person: Person }>, ExchangeConnection>>>;
const remoteOne = remotePersonQuery.one();
type _remoteOne = Assert<Equal<typeof remoteOne, Promise<Person>>>;
const remoteRows = remotePersonQuery.rows({ limit: 10n });
type _remoteRows = Assert<Equal<typeof remoteRows, Promise<readonly Person[]>>>;
const remotePartyRows = remoteSession
  .select(remotePartyVar)
  .rows({ limit: 10n });
type _remotePartyRows = Assert<Equal<typeof remotePartyRows, Promise<readonly Party[]>>>;
const remotePage = remotePersonQuery.pageBy(remotePersonVar, {
  limit: 10n,
});
type _remotePage = Assert<Equal<typeof remotePage, Promise<Page<Person>>>>;
const remoteCount = remotePersonQuery.countBy(remotePersonVar);
type _remoteCount = Assert<Equal<typeof remoteCount, Promise<bigint>>>;
const remoteExists = remotePersonQuery.existsBy(remotePersonVar);
type _remoteExists = Assert<Equal<typeof remoteExists, Promise<boolean>>>;
const remoteFirst = remotePersonQuery.first();
type _remoteFirst = Assert<Equal<typeof remoteFirst, Promise<Person | null>>>;
const remoteScoreField = remotePersonVar.field(Person.score);
const remoteAggregate = remotePersonQuery.reduce(
  count(remotePersonVar),
  sum(remoteScoreField),
);
type _remoteAggregate = Assert<Equal<typeof remoteAggregate, Promise<readonly [bigint, bigint]>>>;
const remoteGroupedAggregate = remotePersonQuery
  .groupBy(remotePersonVar)
  .reduce(mean(remoteScoreField));
type _remoteGroupedAggregate = Assert<Equal<typeof remoteGroupedAggregate, Promise<readonly (
  readonly [Person, readonly [number | null]]
)[]>>>;

void reference;
void event;
void counter;
void interaction;
void plainActivity;
void stats;
void identifierValue;
void scoreValue;
void completeIid;
void personManager;
void functionToken;
void filteredPeople;
void employeePredicate;
void actorInteractionQuery;
void tupleQuery;
void collectedQuery;
void namedQuery;
void sixteenQuery;
void exchangeAdvertisement;
void connections;
void proxyRows;
void personOne;
void clonedPersonQuery;
void personQueryClosed;
void querySessionClosed;
void personFirst;
void personRows;
void partyRows;
void personPage;
void personCount;
void personExists;
void personAggregate;
void groupedAggregate;
void remoteNamedQuery;
void clonedRemotePersonQuery;
void remotePersonQueryClosed;
void remoteSessionClosed;
void remoteOne;
void remoteRows;
void remotePartyRows;
void remotePage;
void remoteCount;
void remoteExists;
void remoteFirst;
void remoteAggregate;
void remoteGroupedAggregate;
void Employment.employee;
void Event.subject;
void Person.identifier;

// Staged plans take generated model, field and role tokens.
async function stagedScore(db: Database): Promise<Pending> {
  const plan = Plan.builder();
  const planPerson = plan.exact(Person);
  const planEmployment = plan.subtypes(Employment);
  const planScore = plan.field(planPerson, Person.score);
  plan.links(planEmployment, Employment.employee, planPerson).where(planScore.lt(10n));
  plan.update(planPerson, Person.score, plan.let("next_score", planScore.add(1n)));
  const tx = openStaged(db);
  try {
    const answer = tx.stage(plan.build(schemaAuthority()));
    await tx.commit();
    return answer;
  } finally {
    tx.close();
  }
}
void stagedScore;

// The same authoring lineage selects pending outputs on a staged target.
declare const stagedTransaction: StagedTransaction;
const stagedSession = new QuerySession(stagedTransaction);
const stagedRoot = stagedSession.exact(Person);
const stagedQuery = stagedSession.select(stagedRoot).clone().where(stagedRoot.field(Person.score).ge(Score.create(0n)));
const stagedOne = stagedQuery.one();
type _stagedOne = Assert<Equal<typeof stagedOne, Promise<Pending<Person>>>>;
const stagedFirst = stagedQuery.first();
type _stagedFirst = Assert<Equal<typeof stagedFirst, Promise<Pending<Person | null>>>>;
const stagedRows = stagedQuery.rows({ limit: 2n });
type _stagedRows = Assert<Equal<typeof stagedRows, Promise<Pending<readonly Person[]>>>>;
const stagedPage = stagedQuery.pageBy(stagedRoot, { limit: 2n });
type _stagedPage = Assert<Equal<typeof stagedPage, Promise<Pending<Page<Person>>>>>;
const stagedCount = stagedQuery.countBy(stagedRoot);
type _stagedCount = Assert<Equal<typeof stagedCount, Promise<Pending<bigint>>>>;
const stagedExists = stagedQuery.existsBy(stagedRoot);
type _stagedExists = Assert<Equal<typeof stagedExists, Promise<Pending<boolean>>>>;
const stagedRootCount = stagedQuery.count();
type _stagedRootCount = Assert<Equal<typeof stagedRootCount, Promise<Pending<bigint>>>>;
const stagedAggregate = stagedQuery.reduce(count(stagedRoot));
type _stagedAggregate = Assert<Equal<typeof stagedAggregate, Promise<Pending<readonly [bigint]>>>>;
const stagedGrouped = stagedQuery.groupBy(stagedRoot.field(Person.score)).reduce(count(stagedRoot));
type _stagedGrouped = Assert<Equal<typeof stagedGrouped, Promise<Pending<readonly (readonly [Score, readonly [bigint]])[]>>>>;
const stagedMinimum = integerInput(stagedSession, Score.create(2n));
type _stagedMinimum = Assert<Equal<typeof stagedMinimum, IntegerInput>>;
const stagedFunction = qualifyingScore(stagedSession, stagedRoot, stagedMinimum);
type _stagedFunction = Assert<Equal<typeof stagedFunction, IntegerCall>>;
void [stagedRootCount, stagedOne, stagedFirst, stagedRows, stagedPage, stagedCount, stagedExists, stagedAggregate, stagedGrouped, stagedFunction];

const batchCount = insertedPeople.count;
type _batchCount = Assert<Equal<typeof batchCount, number>>;
const batchIndexes = insertedPeople.inputIndexes;
type _batchIndexes = Assert<Equal<typeof batchIndexes, readonly number[]>>;
const batchItems = insertedPeople.items;
type _batchItems = Assert<Equal<typeof batchItems, readonly Person[]>>;
void batchCount;
void batchIndexes;
void batchItems;

// Canonical and keyword filters expose mutation terminals.
nativePersonManager.filter({ iid: new Iid("0xa1") }).delete();
nativePersonManager.where(Person.identifier, "eq", Identifier.create("alice")).delete();

nativePersonManager.filter({ iid: new Iid("0xa1") }).update(person);
nativePersonManager.where(Person.identifier, "eq", identifier).update(person);
