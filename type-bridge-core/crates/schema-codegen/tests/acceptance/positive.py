from datetime import UTC, date, datetime, timedelta
from decimal import Decimal
from typing import assert_type

import generated_package as inputs
from type_bridge_core import DynamicExpr

from type_bridge import Iid, steps
from type_bridge import model_values as mv


def constructors() -> None:
    # Each field takes its generated attribute or the plain host value.
    person = inputs.Person(
        identifier=inputs.Identifier("person-1"),
        nickname=inputs.Nickname("alice"),
        aliases=[inputs.Aliases("a"), "b"],
        score=inputs.Score(3),
        foo__bar=inputs.FooBar(7),
        val_bool=inputs.ValBool(True),
        val_constrained=inputs.ValConstrained(20),
        val_date=inputs.ValDate(date(2026, 7, 29)),
        val_datetime=inputs.ValDatetime(datetime(2026, 7, 29)),
        val_datetime_tz=inputs.ValDatetimeTz(datetime(2026, 7, 29, tzinfo=UTC)),
        val_decimal=inputs.ValDecimal(Decimal("3.5")),
        val_double=inputs.ValDouble(3.5),
        val_duration=inputs.ValDuration(timedelta(seconds=3)),
    )
    raw = inputs.Person(
        identifier="person-1",
        score=3,
        val_bool=True,
        val_constrained=20,
        val_date=date(2026, 7, 29),
        val_datetime=datetime(2026, 7, 29),
        val_datetime_tz=datetime(2026, 7, 29, tzinfo=UTC),
        val_decimal=Decimal("3.5"),
        val_double=3.5,
        val_duration=timedelta(seconds=3),
    )
    # A field reads back as its generated attribute, whichever form wrote it.
    assert_type(raw.identifier, inputs.Identifier)
    assert_type(person.nickname, inputs.Nickname | None)
    assert_type(person.aliases, list[inputs.Aliases])
    assert_type(inputs.Event(subject=person).subject, inputs.Person)
    assert_type(inputs.PlayerStats(wins=3, nickname=None), inputs.PlayerStats)
    assert_type(inputs.Counter.counter_value, inputs.CounterValue)
    assert_type(inputs.Employment(employee=person).employee, inputs.Person)
    assert_type(
        inputs.Container(item=[inputs.Event(subject=person)]).item,
        list[inputs.Event | inputs.EventRef],
    )


assert_type(DynamicExpr.iid(Iid("0xa1")), DynamicExpr)


def model_bindings(iid: Iid) -> None:
    person = inputs.Person.get(inputs.Identifier("P1"))
    assert_type(inputs.Person.nickname, mv.Scalar[inputs.Nickname, None])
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
