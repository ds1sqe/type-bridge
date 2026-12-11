from collections.abc import Iterator
from dataclasses import dataclass
from datetime import UTC, date, datetime, timedelta
from decimal import Decimal
from typing import assert_type

import generated_package as inputs
from generated_package._legacy import (
    Actor,
    Aliases,
    BatchWriteResult,
    BoundField,
    BoundVar,
    Container,
    Counter,
    CounterValue,
    Employment,
    Event,
    EventRef,
    ExchangeConnection,
    FieldToken,
    FooBar,
    FunctionRef,
    Identifier,
    IntegerCall,
    IntegerInput,
    Interaction,
    Membership,
    NamedQuery,
    Nickname,
    Page,
    Party,
    Person,
    PersonRef,
    PlainActivity,
    PlayerStats,
    Predicate,
    ProjectedManagerComparison,
    ProjectedModelFilter,
    ProjectedModelManager,
    ProjectedModelNotFoundError,
    ProxyConnection,
    Query,
    QueryExecutionResourceLimits,
    QuerySession,
    Robot,
    RoleToken,
    Score,
    SubtypeBoundVar,
    ValBool,
    ValConstrained,
    ValDate,
    ValDatetime,
    ValDatetimeTz,
    ValDecimal,
    ValDouble,
    ValDuration,
    WriteResult,
    connect_proxy,
    count,
    find_events,
    integer_input,
    max_,
    mean,
    qualifying_score,
    sum_,
)
from generated_package._legacy import (
    query as open_query,
)
from generated_package._legacy._adapters import Database, Pending
from generated_package._legacy._adapters import Transaction as StagedTransaction
from type_bridge_core import DynamicExpr

from type_bridge import Iid, steps
from type_bridge import model_values as mv


def proxy_managers(proxy: ProxyConnection) -> None:
    assert_type(Person.manager(proxy), ProjectedModelManager[Person])
    assert_type(Employment.manager(proxy), ProjectedModelManager[Employment])


@dataclass(frozen=True, slots=True)
class EmploymentRow:
    person: Person
    employment: Employment


type PersonRoleBinding = BoundVar[Person] | SubtypeBoundVar[Actor] | SubtypeBoundVar[Person]
type EventRoleBinding = BoundVar[Event] | SubtypeBoundVar[Event]
type MembershipRoleBinding = (
    BoundVar[Actor]
    | BoundVar[Person]
    | BoundVar[Robot]
    | SubtypeBoundVar[Actor]
    | SubtypeBoundVar[Person]
    | SubtypeBoundVar[Robot]
)

assert_type(
    Employment.employee,
    RoleToken[Employment, Person, PersonRoleBinding],
)
assert_type(Container.item, RoleToken[Container, Event, EventRoleBinding])
assert_type(Event.subject, RoleToken[Event, Person, PersonRoleBinding])
assert_type(
    Membership.member,
    RoleToken[Membership, Person | Robot, MembershipRoleBinding],
)


def person_field[AttributeT: Identifier | Nickname | Aliases](
    field: FieldToken[Person, AttributeT],
) -> FieldToken[Person, AttributeT]:
    return field


assert_type(person_field(Person.identifier), FieldToken[Person, Identifier])
assert_type(person_field(Person.nickname), FieldToken[Person, Nickname])
assert_type(person_field(Person.aliases), FieldToken[Person, Aliases])

person = Person(
    identifier=Identifier("person-1"),
    nickname=Nickname("alice"),
    aliases=[Aliases("a"), Aliases("b")],
    score=Score(3),
    foo__bar=FooBar(7),
    val_bool=ValBool(True),
    val_constrained=ValConstrained(20),
    val_date=ValDate(date(2026, 7, 29)),
    val_datetime=ValDatetime(datetime(2026, 7, 29)),
    val_datetime_tz=ValDatetimeTz(datetime(2026, 7, 29, tzinfo=UTC)),
    val_decimal=ValDecimal(Decimal("3.5")),
    val_double=ValDouble(3.5),
    val_duration=ValDuration(timedelta(seconds=3)),
)
raw_person = Person(
    identifier="person-1",
    nickname=Nickname("alice"),
    aliases=[Aliases("a"), Aliases("b")],
    score=3,
    foo__bar=FooBar(7),
    val_bool=True,
    val_constrained=ValConstrained(20),
    val_date=date(2026, 7, 29),
    val_datetime=datetime(2026, 7, 29),
    val_datetime_tz=datetime(2026, 7, 29, tzinfo=UTC),
    val_decimal=Decimal("3.5"),
    val_double=3.5,
    val_duration=timedelta(seconds=3),
)
assert_type(raw_person.identifier, Identifier)
counter = Counter(counter_value=CounterValue(1))
assert_type(counter.counter_value, CounterValue)
assert_type(person.identifier, Identifier)
assert_type(person.nickname, Nickname | None)
assert_type(person.aliases, tuple[Aliases, ...])

person_manager = Person.manager(Database(address="localhost:1729", database="generated-manager"))
assert_type(person_manager.insert(person), WriteResult[Person])
assert_type(person_manager.put(person), WriteResult[Person])
assert_type(person_manager.insert_many([person]), BatchWriteResult[Person])
assert_type(person_manager.put_many([person]), BatchWriteResult[Person])
assert_type(person_manager.update(person), WriteResult[Person])
assert_type(person_manager.delete_returning(person), WriteResult[Person])
assert_type(person_manager.update_many([person]), BatchWriteResult[Person])
assert_type(person_manager.delete(person), Person)
assert_type(person_manager.delete(Iid("0x1")), None)
assert_type(person_manager.delete_many([person]), list[Person])
plain_activity = PlainActivity(participant=person)
assert_type(
    PlainActivity.manager(Database(address="localhost:1729", database="generated-manager")).put(
        plain_activity
    ),
    WriteResult[PlainActivity],
)


def generated_owner_lookup_types(database: Database) -> None:
    entity_owners = Identifier.owners(
        database,
        "person-",
        kind="entity",
        lookup="startswith",
    )
    narrowed_owners = Party.has(database, Identifier, lookup="present")
    relation_owners = Identifier.owners(
        database,
        [Identifier("network-1"), Identifier("network-2")],
        kind="relation",
        lookup="in",
    )
    for owner in (*entity_owners, *narrowed_owners, *relation_owners):
        assert_type(owner.iid, Iid | None)


filtered_person_manager = person_manager.filter(score__gte=Score(3))
canonical_person_filter = person_manager.where().where(
    Person.foo__bar,
    ProjectedManagerComparison.GE,
    FooBar(7),
)
canonical_person_filter = canonical_person_filter.where(
    Person.identifier,
    ProjectedManagerComparison.EQ,
    Identifier("person-1"),
)
assert_type(canonical_person_filter, ProjectedModelFilter[Person])
assert_type(
    person_manager.where(Person.score, ProjectedManagerComparison.EQ, Score(3)),
    ProjectedModelFilter[Person],
)
assert_type(canonical_person_filter.all(), list[Person])
assert_type(canonical_person_filter.first(), Person | None)
assert_type(canonical_person_filter.count(), int)
assert_type(canonical_person_filter.exists(), bool)
assert_type(person_manager.filter(score__in=[Score(3), Score(4)]), ProjectedModelManager[Person])
assert_type(person_manager.filter(aliases__isnull=True), ProjectedModelManager[Person])
assert_type(person_manager.filter(iid__in=[Iid("0x1"), Iid("0x2")]), ProjectedModelManager[Person])
assert_type(filtered_person_manager.all(), list[Person])
assert_type(filtered_person_manager.first(), Person | None)
assert_type(filtered_person_manager.count(), int)
assert_type(filtered_person_manager.exists(), bool)
assert_type(filtered_person_manager.delete(), None)
assert_type(filtered_person_manager.update(person), WriteResult[Person])
assert_type(person_manager.filter(iid=Iid("0xa1")).first(), Person | None)
assert_type(person_manager.filter(iid__in=(Iid(text) for text in ["0xa1"])).all(), list[Person])
assert_type(ProjectedModelNotFoundError("missing"), ProjectedModelNotFoundError)


async def check_direct() -> None:
    query_session = open_query(Database(address="localhost:1729", database="generated-query"))
    assert_type(query_session, QuerySession)
    person_var = query_session.exact(Person)
    other_person_var = query_session.exact(Person)
    employment_var = query_session.exact(Employment)
    membership_var = query_session.exact(Membership)
    party_var = query_session.subtypes(Party)
    actor_var = query_session.subtypes(Actor)
    assert_type(
        query_session.exact(Event).role(Event.subject).links(query_session.subtypes(Actor)),
        Predicate,
    )
    assert_type(
        membership_var.role(Membership.member).links(query_session.subtypes(Actor)), Predicate
    )
    interaction_var = query_session.exact(Interaction)
    assert_type(person_var.score, BoundField[Score, Person])
    assert_type(person_var.score >= 18, Predicate)
    assert_type(employment_var.employee.links(person_var), Predicate)
    assert_type(
        await query_session.select(person_var, party_var).rows(limit=2), list[tuple[Person, Party]]
    )
    assert_type(await query_session.select(party_var).rows(limit=10), list[Party])
    score_field = person_var.field(Person.score)
    assert_type(score_field.ge_field(other_person_var.field(Person.foo__bar)), Predicate)
    assert_type(score_field.eq_field(other_person_var.field(Person.score)), Predicate)
    minimum_score = integer_input(query_session, Score(18))
    assert_type(minimum_score, IntegerInput)
    qualifying_call = qualifying_score(query_session, person_var, minimum_score)
    assert_type(qualifying_call, IntegerCall)
    qualifying_predicate = qualifying_call.ge_field(score_field)
    nested_call = qualifying_score(query_session, person_var, qualifying_call)
    nested_predicate = qualifying_call.ge_call(nested_call)
    bool_field = person_var.field(Person.val_bool)
    adult = score_field.ge(Score(18))
    assert_type(adult, Predicate)
    assert_type(score_field.is_present(), Predicate)
    assert_type(score_field.is_missing(), Predicate)
    assert_type(person_var.iid(Iid("0x1")), Predicate)
    assert_type(person_var.iid_in((Iid("0x1"), Iid("0x2"))), Predicate)
    people_query = query_session.select(person_var).where(
        adult,
        qualifying_predicate,
        nested_predicate,
    )
    assert_type(people_query, Query[Person])
    assert_type(people_query.is_closed, bool)
    assert_type(people_query.clone(), Query[Person])
    assert_type(people_query.close(), None)
    assert_type(query_session.is_closed, bool)
    assert_type(query_session.close(), None)
    assert_type(await people_query.one(), Person)
    assert_type(await people_query.first(), Person | None)
    assert_type(await people_query.rows(limit=10), list[Person])
    assert_type(await people_query.count_by(person_var), int)
    assert_type(await people_query.exists_by(person_var), bool)
    assert_type(await people_query.count(), int)
    assert_type(await people_query.exists(), bool)
    sorted_people = people_query.sort(person_var.identifier.asc()).sort(score_field.desc())
    assert_type(sorted_people, Query[Person])
    assert_type(await sorted_people.rows(limit=10, offset=1), list[Person])
    assert_type(await sorted_people.first(), Person | None)
    assert_type(
        await people_query.reduce(
            count(person_var),
            sum_(score_field),
            mean(score_field),
        ),
        tuple[int, int, float | None],
    )
    assert_type(
        await people_query.group_by(bool_field).reduce(count(person_var)),
        tuple[tuple[ValBool, tuple[int]], ...],
    )
    assert_type(
        await people_query.group_by(bool_field, score_field).reduce(count(person_var)),
        tuple[tuple[tuple[ValBool, Score], tuple[int]], ...],
    )

    abstract_actor = query_session.subtypes(Actor)
    assert_type(
        query_session.reachable(
            abstract_actor,
            abstract_actor,
            Event,
            Event.subject,
            Event.subject,
            min_depth=0,
            max_depth=3,
        ),
        Predicate,
    )
    employee = employment_var.role(Employment.employee).links(person_var)
    membership_member = membership_var.role(Membership.member).links(person_var)
    interaction_actor = interaction_var.role(Interaction.actor).links(actor_var)
    assert_type(
        query_session.select(interaction_var).match(actor_var).where(interaction_actor),
        Query[Interaction],
    )
    assert_type(membership_member, Predicate)
    reachable = query_session.reachable(
        person_var,
        other_person_var,
        Event,
        Event.subject,
        Event.subject,
        min_depth=0,
        max_depth=3,
    )
    joined = (
        query_session.select(person_var, employment_var)
        .match(other_person_var)
        .where(
            employee,
            reachable,
        )
    )
    assert_type(await joined.one(), tuple[Person, Employment])
    assert_type(
        joined.sort(person_var.identifier.asc(), person_var.score.desc()),
        Query[Person, Employment],
    )
    assert_type(
        await query_session.select(person_var)
        .match(employment_var, other_person_var)
        .where(employee, reachable)
        .group_by(employment_var)
        .reduce(count(person_var), max_(score_field)),
        tuple[tuple[Employment, tuple[int, int | None]], ...],
    )
    named = query_session.query_as(
        EmploymentRow,
        person=person_var,
        employment=employment_var,
    ).where(employee)
    assert_type(await named.one(), EmploymentRow)
    assert_type(await named.sort(person_var.identifier.asc()).first(), EmploymentRow | None)
    annotated: NamedQuery[EmploymentRow] = query_session.query_as(
        EmploymentRow,
        person=person_var,
        employment=employment_var,
    )
    assert_type(
        await annotated.where(employee).sort(person_var.identifier.asc()).rows(limit=5),
        list[EmploymentRow],
    )
    collected = query_session.select(
        person_var,
        employment_var.collect(),
    ).where(employee)
    page = await collected.sort(person_var.field(Person.identifier).asc()).page_by(
        person_var,
        limit=10,
        include_total=True,
    )
    assert_type(page.items, tuple[tuple[Person, tuple[Employment, ...]], ...])
    assert_type(page.total, int | None)

    sixteen = query_session.select(
        person_var,
        other_person_var,
        employment_var,
        person_var,
        other_person_var,
        employment_var,
        person_var,
        other_person_var,
        employment_var,
        person_var,
        other_person_var,
        employment_var,
        person_var,
        other_person_var,
        employment_var,
        person_var,
    )
    assert_type(
        await sixteen.one(),
        tuple[
            Person,
            Person,
            Employment,
            Person,
            Person,
            Employment,
            Person,
            Person,
            Employment,
            Person,
            Person,
            Employment,
            Person,
            Person,
            Employment,
            Person,
        ],
    )

    membership_session = Membership.query(
        Database(address="localhost:1729", database="generated-query")
    )
    membership_var = membership_session.exact(Membership)
    assert_type(await membership_session.select(membership_var).one(), Membership)


async def check_proxy(session: QuerySession) -> None:
    assert_type(session.is_closed, bool)
    assert_type(session.close(), None)
    remote_person = session.exact(Person)
    remote_party = session.subtypes(Party)
    remote_employment = session.exact(Employment)
    remote_minimum_score = integer_input(session, Score(18))
    assert_type(remote_minimum_score, IntegerInput)
    remote_qualifying_call = qualifying_score(session, remote_person, remote_minimum_score)
    assert_type(remote_qualifying_call, IntegerCall)
    remote_nested_call = qualifying_score(session, remote_person, remote_qualifying_call)
    assert_type(remote_nested_call, IntegerCall)
    remote_employee = remote_employment.role(Employment.employee).links(remote_person)
    remote = session.select(remote_person, remote_employment).where(
        remote_employee,
        remote_qualifying_call.ge_call(remote_nested_call),
    )
    assert_type(remote, Query[Person, Employment])
    assert_type(remote.is_closed, bool)
    assert_type(remote.clone(), Query[Person, Employment])
    assert_type(remote.close(), None)
    assert_type(await remote.one(), tuple[Person, Employment])
    assert_type(await remote.first(), tuple[Person, Employment] | None)
    assert_type(await remote.rows(limit=10), list[tuple[Person, Employment]])
    assert_type(await remote.count_by(remote_person), int)
    assert_type(await remote.exists_by(remote_person), bool)
    assert_type(await session.select(remote_party).rows(limit=10), list[Party])
    remote_score = remote_person.field(Person.score)
    remote_people = session.select(remote_person).match(remote_employment).where(remote_employee)
    assert_type(
        await remote_people.reduce(count(remote_person), sum_(remote_score)),
        tuple[int, int],
    )
    assert_type(
        await remote_people.group_by(remote_employment).reduce(mean(remote_score)),
        tuple[tuple[Employment, tuple[float | None]], ...],
    )
    remote_named = session.query_as(
        EmploymentRow,
        person=remote_person,
        employment=remote_employment,
    ).where(remote_employee)
    assert_type(await remote_named.one(), EmploymentRow)
    remote_page = session.select(
        remote_person,
        remote_employment.collect(),
    ).where(remote_employee)
    assert_type(
        (
            await remote_page.sort(remote_person.field(Person.identifier).asc()).page_by(
                remote_person,
                limit=10,
            )
        ).items,
        tuple[tuple[Person, tuple[Employment, ...]], ...],
    )


async def _exchange(request: bytes) -> bytes:
    return request


def check_connections(advertisement: bytes) -> None:
    exchanged = QuerySession(
        ExchangeConnection(advertisement, _exchange),
        resources=QueryExecutionResourceLimits(items=10),
    )
    assert_type(exchanged, QuerySession)
    proxied = Person.query(connect_proxy("http://localhost:8080"))
    assert_type(proxied, QuerySession)
    assert_type(connect_proxy("http://localhost:8080"), ProxyConnection)


event = Event(subject=person)
assert_type(event.subject, Person)

employment = Employment(employee=person)
assert_type(employment.employee, Person)

container = Container(item=[EventRef(Iid("0xe1"))])
assert_type(container.item, tuple[EventRef, ...])

person_reference = PersonRef(Iid("0xa1"), identifier=Identifier("person-1"))
assert_type(person_reference, PersonRef)

stats = PlayerStats(wins=3, nickname=None)
assert_type(stats, PlayerStats)

assert_type(
    find_events,
    FunctionRef[[Event], Iterator[Event]],
)


async def staged_query_outputs(tx: StagedTransaction) -> None:
    session = Person.query(tx)
    person = session.exact(Person)
    query = session.select(person)
    one = await query.one()
    assert_type(one, Pending[Person])
    assert_type(one.result(), Person)
    first = await query.first()
    assert_type(first, Pending[Person | None])
    assert_type(first.result(), Person | None)
    rows = await query.rows(limit=10)
    assert_type(rows, Pending[list[Person]])
    assert_type(rows.result(), list[Person])
    page = await query.page_by(person, limit=10)
    assert_type(page, Pending[Page[Person]])
    assert_type(page.result(), Page[Person])
    counted_by = await query.count_by(person)
    assert_type(counted_by, Pending[int])
    assert_type(counted_by.result(), int)
    exists = await query.exists_by(person)
    assert_type(exists, Pending[bool])
    assert_type(exists.result(), bool)
    reduced = await query.reduce(count(person))
    assert_type(reduced, Pending[tuple[int]])
    assert_type(reduced.result(), tuple[int])
    groups = await query.group_by(person.field(Person.score)).reduce(count(person))
    counted = await query.count()
    assert_type(counted, Pending[int])
    assert_type((await query.sort(person.score.asc()).first()).result(), Person | None)
    assert_type(groups, Pending[tuple[tuple[Score, tuple[int]], ...]])
    assert_type(groups.result(), tuple[tuple[Score, tuple[int]], ...])
    explicit_session = QuerySession(tx)
    explicit_person = explicit_session.exact(Person)
    assert_type(await explicit_session.select(explicit_person).one(), Pending[Person])


canonical_person_filter.delete()
assert_type(canonical_person_filter.update(person), WriteResult[Person])

assert_type(DynamicExpr.iid(Iid("0xa1")), DynamicExpr)


def pydantic_constructors(person: inputs.Person) -> None:
    assert_type(inputs.Counter(counter_value=7).counter_value, inputs.CounterValue)
    assert_type(inputs.Counter(counter_value=inputs.CounterValue(7)), inputs.Counter)
    assert_type(inputs.Counter.counter_value, inputs.CounterValue)
    assert_type(inputs.Employment(employee=person).employee, inputs.Person)
    assert_type(
        inputs.Container(item=[inputs.Event(subject=person)]).item,
        list[inputs.Event | inputs.EventRef],
    )


def model_bindings(iid: Iid) -> None:
    person = inputs.Person.get(inputs.Identifier("P1"))
    assert_type(inputs.Person.nickname, inputs.Nickname)
    counter = inputs.Counter.where(inputs.Counter.counter_value > person.score)
    assert_type(inputs.PersonRef(identifier="P1").identifier, inputs.Identifier | None)
    assert_type(person.score, inputs.Score)
    assert_type(1 - person.score, mv.Integer)
    assert_type(person.score + 1, mv.Integer)
    assert_type(person.score * person.val_decimal, mv.Decimal)
    assert_type(person.val_decimal % 2, mv.Double)
    assert_type(person.val_double.ceil(), mv.Integer)
    assert_type(person.identifier.length(), mv.Integer)
    assert_type(inputs.Counter.iid == iid, steps.Condition)
    assert_type(person.iid == iid, steps.Condition)
    counter.where((inputs.Counter.counter_value > 0) & ~(person.score == 1))
    inputs.Actor.where(inputs.Actor.nickname.present())
    assert_type(inputs.Employee.exact(), inputs.EmployeeQuery[list[inputs.Employee]])
    # A key lookup answers rows; its fields stay single (person.score above).
    lookup: inputs.PartyQuery[list[inputs.Party]] = inputs.Party.get("P1")
    assert_type(lookup.first(), steps.ReadPlan[inputs.Party | None])
    person.where(person.is_(inputs.Person), inputs.Person.aliases.absent())
    inputs.Employment.where(inputs.Employment.employee == person)
    # Every concrete actor (person, robot) is a member, so an abstract actor
    # binding plays the role, in a match and in an insert, as in TypeDB.
    actors = inputs.Actor.all()
    inputs.Membership.where(inputs.Membership.member == actors)
    inputs.Membership.insert(member=actors)
    # A robot plays no employee, yet TypeDB matches an actor binding as one,
    # narrowed to the persons; only a write refuses it (negative.py).
    inputs.Employment.where(inputs.Employment.employee == actors)
    incoming = inputs.Person.all()
    path = inputs.reachable(
        person,
        incoming,
        inputs.NetworkLink,
        inputs.NetworkLink.origin,
        inputs.NetworkLink.destination,
        minimum=1,
        maximum=3,
    )
    incoming.where(path)
