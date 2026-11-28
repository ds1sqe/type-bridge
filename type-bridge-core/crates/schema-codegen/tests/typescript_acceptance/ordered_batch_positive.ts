import { Iid, type ExecutionProgramExplanation } from "@type-bridge/node";
import {
  type BatchWriteResult,
  Identifier,
  Membership,
  Person,
  Score,
  Tag,
  type PersonFieldTokens,
  type OrderedModelToken,
  type OrderedProjectedModelManager,
  type ProjectedBatchUpdate,
  type ProjectedManagerComparison,
  type ProjectedModelFilter,
  type ProjectedModelManager,
} from "./generated_ordered/src/legacy.js";
import type { Database } from "@type-bridge/node";

declare const database: Database;

const first = Person.create({
  identifier: Identifier.create("first"),
  score: Score.create(1n),
  tag: [Tag.create("one"), Tag.create("two")],
});
const second = Person.create({
  identifier: Identifier.create("second"),
  score: Score.create(2n),
  tag: [],
});
const membership = Membership.create({ member: [first, second] });

const personToken: OrderedModelToken<
  typeof Person.typeKey,
  Person,
  typeof Person.create,
  typeof Person.reference,
  PersonFieldTokens,
  typeof Person.roles
> = Person;
const personManager: OrderedProjectedModelManager<Person, typeof Person.typeKey> =
  personToken.manager(database);
const legacyPersonManager: ProjectedModelManager<Person> = personManager;

const insertedPeople: BatchWriteResult<Person> = personManager.insertMany([
  first,
  second,
] as const);
const putPeople: BatchWriteResult<Person> = personManager.putMany([
  first,
  second,
] as const);
const personUpdates = [
  [new Iid("0xa1"), first],
  [new Iid("0xa2"), second],
] as const satisfies readonly ProjectedBatchUpdate<Person>[];
const updatedPeople: BatchWriteResult<Person> = personManager.updateMany(personUpdates);
personManager.deleteMany([new Iid("0xa1"), new Iid("0xa2")] as const);

const filtered: OrderedProjectedModelManager<Person> = personManager.filter({
  score__gte: Score.create(1n),
});
const filteredUpdates: BatchWriteResult<Person> = filtered.updateMany(personUpdates);
filtered.deleteMany([new Iid("0xa1")] as const);

const comparison: ProjectedManagerComparison = "ge";
const canonicalFilter: ProjectedModelFilter<Person, typeof Person.typeKey> =
  personManager
    .where(Person.score, comparison, Score.create(1n))
    .where(Person.tag, "eq", Tag.create("one"));
const canonicalRoot = personManager.where();
const canonicalPeople: readonly Person[] = canonicalFilter.all();
const canonicalFirst: Person | null = personManager
  .where(Person.identifier, "eq", Identifier.create("first"))
  .first();
const canonicalCount: bigint = canonicalFilter.count();
const canonicalExists: boolean = canonicalRoot.exists();
const explainedInsert: ExecutionProgramExplanation = personManager.explain.insert(first);
const explainedUpdateMany: ExecutionProgramExplanation = personManager.explain.updateMany(personUpdates);
const explainedDeleteMany: ExecutionProgramExplanation = filtered.explain.deleteMany([new Iid("0xa1")] as const);
const explainedFilterUpdate: ExecutionProgramExplanation = canonicalFilter.explain.update(first);
const explainedFilterCount: ExecutionProgramExplanation = canonicalFilter.explain.count();
const explainedGet: ExecutionProgramExplanation = personManager.explain.getByIid(new Iid("0xa1"));

const membershipManager: OrderedProjectedModelManager<
  Membership,
  typeof Membership.typeKey
> =
  Membership.manager(database);
const insertedMemberships: BatchWriteResult<Membership> =
  membershipManager.insertMany([membership] as const);
const putMemberships: BatchWriteResult<Membership> =
  membershipManager.putMany([membership] as const);
const membershipUpdates = [
  [new Iid("0xb1"), membership],
] as const satisfies readonly ProjectedBatchUpdate<Membership>[];
const updatedMemberships: BatchWriteResult<Membership> =
  membershipManager.updateMany(membershipUpdates);
membershipManager.deleteMany([new Iid("0xb1")] as const);

const emptyPeople: BatchWriteResult<Person> = personManager.insertMany([]);
const emptyPuts: BatchWriteResult<Person> = personManager.putMany([]);
const emptyUpdates: BatchWriteResult<Person> = personManager.updateMany([]);
personManager.deleteMany([]);

void legacyPersonManager;
void insertedPeople;
void putPeople;
void updatedPeople;
void filteredUpdates;
void canonicalPeople;
void canonicalFirst;
void canonicalCount;
void canonicalExists;
void insertedMemberships;
void putMemberships;
void updatedMemberships;
void emptyPeople;
void emptyPuts;
void emptyUpdates;

const batchCount: number = insertedPeople.count;
const batchIndexes: readonly number[] = insertedPeople.inputIndexes;
const batchItems: readonly Person[] = insertedPeople.items;
void batchCount;
void batchIndexes;
void batchItems;
