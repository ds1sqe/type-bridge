"""The read of `queries.py` written as step values (the peer of `step_queries.ts`)."""

# pyright: strict
from __future__ import annotations

from complex_models import (
    Assignment,
    AssignmentQuery,
    Company,
    CompanyOffice,
    CompanyOfficeQuery,
    Department,
    Employment,
    EmploymentQuery,
    Located,
    LocatedQuery,
    Membership,
    MembershipQuery,
    Office,
    Person,
    PersonQuery,
    Project,
    ProjectTask,
    ProjectTaskQuery,
    Task,
)

type Joined = (
    LocatedQuery[list[Located]]
    | CompanyOfficeQuery[list[CompanyOffice]]
    | MembershipQuery[list[Membership]]
    | AssignmentQuery[list[Assignment]]
    | ProjectTaskQuery[list[ProjectTask]]
)


def step_join(
    width: int, identifier: str | None = None
) -> tuple[PersonQuery[list[Person]], EmploymentQuery[list[Employment]], list[Joined]]:
    """The same persons and employments, joined through the same relations at each width.

    `identifier`, when given, narrows the persons to that one."""
    person = Person.where(
        Person.tag == "a",
        Person.tag == "z",
        Person.score >= 20,
        Person.identifier.starts_with("P") | Person.identifier.starts_with("W"),
    )
    if identifier is not None:
        person = person.where(Person.identifier == identifier)
    employment = Employment.where(
        Employment.worker == person,
        Employment.note.present(),
        ~Employment.note.starts_with("cross-"),
    )
    joined: list[Joined] = []
    if width >= 4:
        company = Company.where(Company.identifier.starts_with("C"))
        employment = employment.where(Employment.employer == company)
        membership = Membership.where(Membership.member == person)
        if width >= 6:
            department = Department.where(~(Department.blocked == True))  # noqa: E712
            membership = membership.where(Membership.department == department)
            located = Located.where(Located.department == department)
            joined.append(located)
            if width >= 8:
                office = Office.where(Office.site.contains("north"))
                joined.append(located.where(Located.office == office))
                joined.append(
                    CompanyOffice.where(
                        CompanyOffice.company == company, CompanyOffice.office == office
                    )
                )
        joined.append(membership)
    if width >= 10:
        project = Project.where(Project.priority >= 1)
        joined.append(Assignment.where(Assignment.worker == person, Assignment.project == project))
        person = person.where(Person.score >= project.priority)
        if width >= 12:
            task = Task.where((Task.done == False) | Task.identifier.starts_with("T0008"))  # noqa: E712
            joined.append(
                ProjectTask.where(ProjectTask.project == project, ProjectTask.task == task)
            )
    return person, employment, joined
