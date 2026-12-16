import {
  Assignment, Company, CompanyOffice, Department, Employment, Located, Membership,
  Office, Person, Project, ProjectTask, Task, plan,
} from "./steps.js";

// The read of `queries.ts` written as step values: the same persons and
// employments, joined through the same relations at each width.
// `identifier`, when given, narrows the persons to that one.
export function stepJoin(width: number, identifier?: string) {
  let person = Person.where(
    Person.tag.eq("a"), Person.tag.eq("z"), Person.score.ge(20n),
    Person.identifier.startsWith("P").or(Person.identifier.startsWith("W")),
  );
  if (identifier !== undefined) person = person.where(Person.identifier.eq(identifier));
  let employment = Employment.where(
    Employment.worker.eq(person), Employment.note.isPresent(), Employment.note.startsWith("cross-").not(),
  );
  const joined = [];
  if (width >= 4) {
    const company = Company.where(Company.identifier.startsWith("C"));
    employment = employment.where(Employment.employer.eq(company));
    let membership = Membership.where(Membership.member.eq(person));
    if (width >= 6) {
      const department = Department.where(Department.blocked.eq(true).not());
      membership = membership.where(Membership.department.eq(department));
      const located = Located.where(Located.department.eq(department));
      joined.push(located);
      if (width >= 8) {
        const office = Office.where(Office.site.contains("north"));
        joined.push(
          located.where(Located.office.eq(office)),
          CompanyOffice.where(CompanyOffice.company.eq(company), CompanyOffice.office.eq(office)),
        );
      }
    }
    joined.push(membership);
  }
  if (width >= 10) {
    const project = Project.where(Project.priority.ge(1n));
    joined.push(Assignment.where(Assignment.worker.eq(person), Assignment.project.eq(project)));
    person = person.where(Person.score.ge(project.priority));
    if (width >= 12) {
      const task = Task.where(Task.done.eq(false).or(Task.identifier.startsWith("T0008")));
      joined.push(ProjectTask.where(ProjectTask.project.eq(project), ProjectTask.task.eq(task)));
    }
  }
  return { person, employment, joined };
}

// The scaling read (root rows), for the perf harness.
export function stepRead(width: number, limit: number) {
  const { person, employment, joined } = stepJoin(width);
  return plan(employment, ...joined, person.sort(Person.identifier).limit(limit));
}
