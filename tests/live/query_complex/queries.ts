import { Assignment, Blocked, Company, CompanyOffice, Department, Done, Employment,
  Identifier, Note, Located, Membership, Office, Person, Priority, Project,
  ProjectTask, QuerySession, Score, Site, Tag, Task } from "./legacy.js";

// Shared by the live correctness fixture and the scaling runner.
export function queries(s: QuerySession, width: number, separateTags = false) {
  const p = s.subtypes(Person), c = s.exact(Company), d = s.exact(Department);
  const j = s.exact(Project), t = s.exact(Task), o = s.exact(Office);
  const tagOwner = separateTags ? s.subtypes(Person) : p;
  const e = s.exact(Employment), m = s.exact(Membership), a = s.exact(Assignment);
  const x = s.exact(ProjectTask), l = s.exact(Located), z = s.exact(CompanyOffice);
  let query = s.select(p, e);
  if (separateTags) query = query.match(tagOwner).where(p.field(Person.identifier).eqField(tagOwner.field(Person.identifier)));
  query = query.where(
    e.role(Employment.worker).links(p), p.field(Person.tag).eq(Tag.create("a")),
    tagOwner.field(Person.tag).eq(Tag.create("z")), p.field(Person.score).ge(Score.create(20n)),
    e.field(Employment.note).isPresent(),
  );
  query = query.where(e.field(Employment.note).startsWith(Note.create("cross-")).not());
  query = query.where(p.field(Person.identifier).startsWith(Identifier.create("P")).or(p.field(Person.identifier).startsWith(Identifier.create("W"))));
  if (width >= 4) query = query.match(c, m).where(e.role(Employment.employer).links(c), m.role(Membership.member).links(p), c.field(Company.identifier).startsWith(Identifier.create("C")));
  if (width >= 6) query = query.match(d, l).where(m.role(Membership.department).links(d), l.role(Located.department).links(d), d.field(Department.blocked).eq(Blocked.create(true)).not());
  if (width >= 8) query = query.match(o, z).where(l.role(Located.office).links(o), z.role(CompanyOffice.company).links(c), z.role(CompanyOffice.office).links(o), o.field(Office.site).contains(Site.create("north")));
  if (width >= 10) query = query.match(a, j).where(a.role(Assignment.worker).links(p), a.role(Assignment.project).links(j), j.field(Project.priority).ge(Priority.create(1n)), p.field(Person.score).geField(j.field(Project.priority)));
  if (width >= 12) query = query.match(x, t).where(x.role(ProjectTask.project).links(j), x.role(ProjectTask.task).links(t), t.field(Task.done).eq(Done.create(false)).or(t.field(Task.identifier).startsWith(Identifier.create("T0008"))));
  let rootQuery = s.select(p).match(e);
  if (separateTags) rootQuery = rootQuery.match(tagOwner).where(p.field(Person.identifier).eqField(tagOwner.field(Person.identifier)));
  rootQuery = rootQuery.where(
    e.role(Employment.worker).links(p), p.field(Person.tag).eq(Tag.create("a")),
    tagOwner.field(Person.tag).eq(Tag.create("z")), p.field(Person.score).ge(Score.create(20n)),
    e.field(Employment.note).isPresent(),
  );
  rootQuery = rootQuery.where(e.field(Employment.note).startsWith(Note.create("cross-")).not());
  rootQuery = rootQuery.where(p.field(Person.identifier).startsWith(Identifier.create("P")).or(p.field(Person.identifier).startsWith(Identifier.create("W"))));
  if (width >= 4) rootQuery = rootQuery.match(c, m).where(e.role(Employment.employer).links(c), m.role(Membership.member).links(p), c.field(Company.identifier).startsWith(Identifier.create("C")));
  if (width >= 6) rootQuery = rootQuery.match(d, l).where(m.role(Membership.department).links(d), l.role(Located.department).links(d), d.field(Department.blocked).eq(Blocked.create(true)).not());
  if (width >= 8) rootQuery = rootQuery.match(o, z).where(l.role(Located.office).links(o), z.role(CompanyOffice.company).links(c), z.role(CompanyOffice.office).links(o), o.field(Office.site).contains(Site.create("north")));
  if (width >= 10) rootQuery = rootQuery.match(a, j).where(a.role(Assignment.worker).links(p), a.role(Assignment.project).links(j), j.field(Project.priority).ge(Priority.create(1n)), p.field(Person.score).geField(j.field(Project.priority)));
  if (width >= 12) rootQuery = rootQuery.match(x, t).where(x.role(ProjectTask.project).links(j), x.role(ProjectTask.task).links(t), t.field(Task.done).eq(Done.create(false)).or(t.field(Task.identifier).startsWith(Identifier.create("T0008"))));
  return { p, e, query, rootQuery };
}
