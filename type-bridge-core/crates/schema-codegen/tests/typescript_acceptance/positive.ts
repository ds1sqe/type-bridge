import { Iid } from "@type-bridge/node";
import {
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
  Person,
  PlainActivity,
  PlayerStats,
  type ProxyConnection,
  QueryExecutionResourceLimits,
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
  connectProxy,
  SEMANTIC_SCHEMA_FINGERPRINT,
  PROJECTION_FINGERPRINT,
} from "./generated_package/src/index.js";
import {
  Identifier as OrderedIdentifier,
  Membership as OrderedMembership,
  Person as OrderedPerson,
  Score as OrderedScore,
  Tag as OrderedTag,
} from "./generated_ordered/src/index.js";

type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;
type Assert<T extends true> = T;
type SemanticFingerprintAlgorithm = Assert<Equal<typeof SEMANTIC_SCHEMA_FINGERPRINT.algorithm, "sha256">>;
type ProjectionFingerprintDomain = Assert<Equal<typeof PROJECTION_FINGERPRINT.domain, "typebridge.binding.projection">>;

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
const eventReference = Event.reference(new Iid("0xe1"), {});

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
// An ordered package takes a multi-valued field and a role's players as lists.
const first = OrderedPerson.create({
  identifier: OrderedIdentifier.create("first"),
  score: OrderedScore.create(1n),
  tag: [OrderedTag.create("one"), OrderedTag.create("two")],
});
const second = OrderedPerson.create({ identifier: OrderedIdentifier.create("second"), score: OrderedScore.create(2n), tag: [] });
const orderedMembership = OrderedMembership.create({ member: [first, second] });
type _orderedMembership = Assert<Equal<typeof orderedMembership, OrderedMembership>>;

// The package root's proxy connection reads the package's step statements.
const proxy = await connectProxy("http://127.0.0.1:8080", {
  answerLimits: new QueryExecutionResourceLimits({ items: 100n }),
});
type _proxy = Assert<Equal<typeof proxy, ProxyConnection>>;
const proxyRows = await proxy.read(Person.all().limit(10));
type _proxyRows = Assert<Equal<typeof proxyRows, Person[]>>;
void [reference, eventReference, event, counter, interaction, plainActivity, stats, identifierValue, scoreValue, completeIid];
