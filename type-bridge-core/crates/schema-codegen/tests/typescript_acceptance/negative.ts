import { Iid } from "@type-bridge/node";
import {
  Container,
  Employment,
  Event,
  Identifier,
  Membership,
  Person,
  Score,
  ValBool,
  ValConstrained,
  ValDate,
  ValDatetime,
  ValDatetimeTz,
  ValDecimal,
  ValDouble,
  ValDuration,
} from "./generated_package/src/index.js";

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

// @ts-expect-error TS2345 IID reference arguments are nominal.
Person.reference("0xa1", { identifier });
// @ts-expect-error TS2322 Model IIDs are nominal values, not strings.
const plainReferenceIid: string | null = personReference.iid;
void plainReferenceIid;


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
