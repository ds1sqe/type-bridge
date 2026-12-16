"""Shared typed multi-type query construction for correctness and perf."""

from __future__ import annotations

from complex_models._legacy import (
    Assignment,
    Blocked,
    Company,
    CompanyOffice,
    Department,
    Done,
    Employment,
    Identifier,
    Located,
    Membership,
    Note,
    Office,
    Party,
    Person,
    Priority,
    Project,
    ProjectTask,
    Score,
    Site,
    Tag,
    Task,
)

from type_bridge import Database


def queries(db: Database, width: int, *, separate_tags: bool = False):
    """Shared workload; legacy adapters can separate independent tag witnesses."""
    session = Party.query(db)
    p = session.subtypes(Person)
    c = session.exact(Company)
    d = session.exact(Department)
    j = session.exact(Project)
    t = session.exact(Task)
    o = session.exact(Office)
    tag_owner = session.subtypes(Person) if separate_tags else p
    e = session.exact(Employment)
    m = session.exact(Membership)
    a = session.exact(Assignment)
    x = session.exact(ProjectTask)
    location = session.exact(Located)
    z = session.exact(CompanyOffice)
    query = session.select(p, e)
    if separate_tags:
        query = query.match(tag_owner).where(
            p.field(Person.identifier).eq_field(tag_owner.field(Person.identifier))
        )
    query = query.where(
        e.role(Employment.worker).links(p),
        p.field(Person.tag).eq(Tag("a")),
        tag_owner.field(Person.tag).eq(Tag("z")),
        p.field(Person.score).ge(Score(20)),
        e.field(Employment.note).is_present(),
    )
    query = query.where(~e.field(Employment.note).starts_with(Note("cross-")))
    query = query.where(
        p.field(Person.identifier).starts_with(Identifier("P"))
        | p.field(Person.identifier).starts_with(Identifier("W"))
    )
    if width >= 4:
        query = query.match(c, m).where(
            e.role(Employment.employer).links(c),
            m.role(Membership.member).links(p),
            c.field(Company.identifier).starts_with(Identifier("C")),
        )
    if width >= 6:
        query = query.match(d, location).where(
            m.role(Membership.department).links(d),
            location.role(Located.department).links(d),
            ~d.field(Department.blocked).eq(Blocked(True)),
        )
    if width >= 8:
        query = query.match(o, z).where(
            location.role(Located.office).links(o),
            z.role(CompanyOffice.company).links(c),
            z.role(CompanyOffice.office).links(o),
            o.field(Office.site).contains(Site("north")),
        )
    if width >= 10:
        query = query.match(a, j).where(
            a.role(Assignment.worker).links(p),
            a.role(Assignment.project).links(j),
            j.field(Project.priority).ge(Priority(1)),
            p.field(Person.score).ge_field(j.field(Project.priority)),
        )
    if width >= 12:
        query = query.match(x, t).where(
            x.role(ProjectTask.project).links(j),
            x.role(ProjectTask.task).links(t),
            t.field(Task.done).eq(Done(False))
            | t.field(Task.identifier).starts_with(Identifier("T0008")),
        )
    root_query = session.select(p).match(e)
    if separate_tags:
        root_query = root_query.match(tag_owner).where(
            p.field(Person.identifier).eq_field(tag_owner.field(Person.identifier))
        )
    root_query = root_query.where(
        e.role(Employment.worker).links(p),
        p.field(Person.tag).eq(Tag("a")),
        tag_owner.field(Person.tag).eq(Tag("z")),
        p.field(Person.score).ge(Score(20)),
        e.field(Employment.note).is_present(),
    )
    root_query = root_query.where(~e.field(Employment.note).starts_with(Note("cross-")))
    root_query = root_query.where(
        p.field(Person.identifier).starts_with(Identifier("P"))
        | p.field(Person.identifier).starts_with(Identifier("W"))
    )
    if width >= 4:
        root_query = root_query.match(c, m).where(
            e.role(Employment.employer).links(c),
            m.role(Membership.member).links(p),
            c.field(Company.identifier).starts_with(Identifier("C")),
        )
    if width >= 6:
        root_query = root_query.match(d, location).where(
            m.role(Membership.department).links(d),
            location.role(Located.department).links(d),
            ~d.field(Department.blocked).eq(Blocked(True)),
        )
    if width >= 8:
        root_query = root_query.match(o, z).where(
            location.role(Located.office).links(o),
            z.role(CompanyOffice.company).links(c),
            z.role(CompanyOffice.office).links(o),
            o.field(Office.site).contains(Site("north")),
        )
    if width >= 10:
        root_query = root_query.match(a, j).where(
            a.role(Assignment.worker).links(p),
            a.role(Assignment.project).links(j),
            j.field(Project.priority).ge(Priority(1)),
            p.field(Person.score).ge_field(j.field(Project.priority)),
        )
    if width >= 12:
        root_query = root_query.match(x, t).where(
            x.role(ProjectTask.project).links(j),
            x.role(ProjectTask.task).links(t),
            t.field(Task.done).eq(Done(False))
            | t.field(Task.identifier).starts_with(Identifier("T0008")),
        )
    return session, p, e, query, root_query
