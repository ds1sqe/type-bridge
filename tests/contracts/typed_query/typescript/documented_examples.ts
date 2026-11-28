import { Container, Event, Person, cross, plan, select } from "./generated_package/src/index.js";
import { Database } from "@type-bridge/node";

const db = Database.connect("localhost:1729", "typed_query_example");
// Model values build plans; nothing is sent until db.read fires one.
const person = Person.all();
const event = Event.where(Event.subject.eq(person));
const container = Container.where(Container.item.eq(event));

const scalar: Person = await db.read(Person.all().one());
const scalarRows: Person[] = await db.read(Person.all().limit(20));
const pairRows: [Person, Event][] = await db.read(select(person, event).limit(20));

const colleague = Person.all();
const otherEvent = Event.where(Event.subject.eq(colleague));
const linked = Container.where(Container.item.eq(event), Container.item.eq(otherEvent));
const fiveSlots: [Person, Event, Container, Event, Person][] = await db.read(
  select(person, event, linked, otherEvent, colleague).limit(20),
);

// A binding that only connects the selected ones is matched by an earlier step.
const personPair: [Person, Person][] = await db.read(
  plan(linked, select(person, colleague)).limit(20),
);

void scalar;
void scalarRows;
void pairRows;
void fiveSlots;
void personPair;

const adults = Person.where(
  Person.score.ge(18n),
  Person.identifier.startsWith("Al"),
  Person.identifier.contains("Research"),
  Person.identifier.endsWith("Labs"),
  Person.identifier.like(String.raw`^A[[:alpha:]]+$`),
);

// Literals are plain values; `%` and `_` are not wildcards in contains.
const literalPercent = Person.where(Person.identifier.contains("50%"));

// Two bindings nothing connects: cross makes the product explicit.
const independentPairs: [Person, Container][] = await db.read(
  cross(Person.all(), Container.all()).limit(20),
);

void adults;
void literalPercent;
void independentPairs;

const orderedPeople: Person[] = await db.read(
  Person.all().sort(Person.identifier).offset(0).limit(50),
);

const personCount: bigint = await db.read(select(person, event).count());
const anyPerson: boolean = await db.read(select(person, event).exists());

// A page and its total on one snapshot.
const ordered = Person.where(Person.identifier.startsWith("A")).sort(Person.identifier);
const [page, total] = await db.read((tx) => [
  tx.stage(ordered.offset(0).limit(50)),
  tx.stage(Person.where(Person.identifier.startsWith("A")).count()),
]);

void orderedPeople;
void personCount;
void anyPerson;
void page;
void total;

// A plan fired alone opens and closes its own read transaction.
const ownedRows: Person[] = await db.read(Person.all().limit(10));

// A block stages plans in one read transaction, closed when the call resolves.
const [firstPage, secondPage] = await db.read((tx) => [
  tx.stage(Person.all().sort(Person.identifier).limit(10)),
  tx.stage(Person.all().sort(Person.identifier).offset(10).limit(10)),
]);

void ownedRows;
void firstPage;
void secondPage;
void container;
