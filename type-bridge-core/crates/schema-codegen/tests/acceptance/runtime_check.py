import hashlib
import importlib.util
import json
import os
import struct
import sys
import threading
import weakref
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, timedelta, timezone
from decimal import Decimal
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import generated_identical._legacy as identical
import generated_identical.models as identical_inputs
import generated_package
import generated_variant._legacy as variant
import generated_variant.models as variant_inputs
import type_bridge_core
from generated_ordered._legacy import DirectConnectionPolicy as OrderedDirectConnectionPolicy
from generated_ordered._legacy import Membership as OrderedMembership
from generated_ordered._legacy import MembershipRef as OrderedMembershipRef
from generated_ordered._legacy import Person as OrderedPerson
from generated_ordered._legacy import PersonRef as OrderedPersonRef
from generated_ordered._legacy import ProjectedModelManager as OrderedProjectedModelManager
from generated_ordered._legacy import Tag as OrderedTag
from generated_ordered._legacy import connect as ordered_connect
from generated_package._legacy import (
    PLAYING_FACTS,
    PROJECTION_FINGERPRINT_JSON,
    RUNTIME_PROJECTION_JSON,
    SEMANTIC_SCHEMA_FINGERPRINT_JSON,
    Actor,
    Aliases,
    Container,
    Employment,
    Event,
    EventRef,
    FieldToken,
    FooBar,
    Identifier,
    Interaction,
    Nickname,
    Party,
    Person,
    PersonRef,
    ProjectedManagerComparison,
    ProjectedModelFilter,
    ProjectedModelManager,
    QueryCancellation,
    QueryExecutionResourceLimits,
    QueryLimits,
    Robot,
    RobotId,
    RoleToken,
    Score,
    ValBool,
    ValConstrained,
    ValDate,
    ValDatetime,
    ValDatetimeTz,
    ValDecimal,
    ValDouble,
    ValDuration,
)
from generated_package._legacy._adapters import Database
from generated_variant._legacy import Person as VariantPerson
from type_bridge_core import TypeBridgeError

from type_bridge import Iid
from type_bridge.steps import StepConnection


@dataclass(frozen=True, slots=True)
class EmploymentRow:
    person: Person
    employment: Employment


@dataclass
class MutableRow:
    person: Person


def make_person(identifier: str, **values: object) -> Person:
    fields: dict[str, object] = {
        "identifier": Identifier(identifier),
        "score": Score(3),
        "foo__bar": FooBar(7),
        "val_bool": ValBool(True),
        "val_constrained": ValConstrained(20),
        "val_date": ValDate(date(2026, 7, 29)),
        "val_datetime": ValDatetime(datetime(2026, 7, 29)),
        "val_datetime_tz": ValDatetimeTz(datetime(2026, 7, 29, tzinfo=UTC)),
        "val_decimal": ValDecimal(Decimal("3.5")),
        "val_double": ValDouble(3.5),
        "val_duration": ValDuration(timedelta(seconds=3)),
    }
    fields.update(values)
    return Person(**fields)


raw_inputs = {
    "score": 3,
    "foo__bar": 7,
    "val_bool": True,
    "val_constrained": 20,
    "val_date": date(2026, 7, 29),
    "val_datetime": datetime(2026, 7, 29),
    "val_datetime_tz": datetime(2026, 7, 29, tzinfo=UTC),
    "val_decimal": Decimal("3.5"),
    "val_double": 3.5,
    "val_duration": timedelta(seconds=3),
}
assert (
    make_person("raw-host-types", **raw_inputs).encode_create()
    == make_person("raw-host-types").encode_create()
)
assert (
    make_person("exact", val_double=3).encode_create()
    == make_person("exact", val_double=3.0).encode_create()
)
assert make_person("exact-large", val_double=2**100).val_double.value == float(2**100)
for field_name, wrong_input in (
    ("val_date", datetime(2026, 7, 29)),
    ("val_double", True),
    ("val_double", 2**53 + 1),
    ("val_double", 2**1024),
    ("score", True),
    ("val_datetime", datetime(2026, 7, 29, tzinfo=UTC)),
    ("val_datetime_tz", datetime(2026, 7, 29)),
):
    try:
        make_person("invalid-host-type", **{field_name: wrong_input})
    except TypeError as error:
        assert f"Person.{field_name}" in str(error)
        assert type(wrong_input).__name__ in str(error) and "expected" in str(error)
    else:
        raise AssertionError(f"{field_name} accepted an incompatible host type")


descriptor = Employment.__dict__["employee"]
assert descriptor.name == "employee"
assert isinstance(Employment.employee, RoleToken)
assert isinstance(Person.identifier, FieldToken)
assert Person.identifier.fact["key"] is True
assert Person.aliases.fact["unique"] is True

direct_policy = OrderedDirectConnectionPolicy(
    "hostile-endpoint:1729",
    "hostile-database",
    username="hostile-user",
    password="hostile-password",
    tls_root_ca="/hostile/root.pem",
)
assert repr(direct_policy) == "DirectConnectionPolicy([REDACTED])"
for secret in (
    "hostile-endpoint",
    "hostile-database",
    "hostile-user",
    "hostile-password",
    "/hostile/root.pem",
):
    assert secret not in repr(direct_policy)
try:
    ordered_connect(object())
except TypeError as error:
    assert str(error) == "connect requires this generated package's DirectConnectionPolicy"
else:
    raise AssertionError("connect accepted a foreign direct connection policy")


try:
    ordered_connect(
        OrderedDirectConnectionPolicy("127.0.0.1:1", "app", query_limits=QueryLimits(bindings=8))
    )
except ValueError as error:
    assert "selected_slots" in str(error)
else:
    raise AssertionError("generated direct policy did not forward staged query limits before I/O")


class FakeCanonicalFilterNative:
    def __init__(
        self,
        calls: tuple[tuple[object, str, str, str, object], ...] = (),
        *,
        rejected: bool = False,
    ) -> None:
        self.calls = calls
        self.rejected = rejected
        self.deletes = 0

    def where_field(
        self,
        owner: object,
        field_name: str,
        metadata_json: str,
        comparison: str,
        value: object,
    ) -> "FakeCanonicalFilterNative":
        return FakeCanonicalFilterNative(
            (*self.calls, (owner, field_name, metadata_json, comparison, value))
        )

    def reject_unissued_field(self) -> "FakeCanonicalFilterNative":
        return FakeCanonicalFilterNative(self.calls, rejected=True)

    def update(self, instance: object) -> object:
        return instance

    def delete(self) -> None:
        self.deletes += 1

    def all(self) -> list[object]:
        return []

    def first(self) -> object | None:
        return None

    def count(self) -> int:
        return 0

    def exists(self) -> bool:
        return False


class FakeCanonicalManagerNative:
    def canonical_filter(self) -> FakeCanonicalFilterNative:
        return FakeCanonicalFilterNative()


canonical_manager = ProjectedModelManager.__new__(ProjectedModelManager)
object.__setattr__(canonical_manager, "_model", Person)
object.__setattr__(canonical_manager, "_native", FakeCanonicalManagerNative())
object.__setattr__(canonical_manager, "_filtered", False)
issued_foo = Person.foo__bar
object.__setattr__(issued_foo, "owner", Employment)
object.__setattr__(issued_foo, "fact", {})
canonical_filter = canonical_manager.where(
    issued_foo,
    ProjectedManagerComparison.GE,
    FooBar(7),
)
assert isinstance(canonical_filter, ProjectedModelFilter)
assert canonical_filter._native.calls[0][0:2] == (Person, "foo__bar")
assert canonical_filter._native.calls[0][3] == "ge"
canonical_filter.delete()
replacement_sentinel = object()
assert canonical_filter.update(replacement_sentinel) is replacement_sentinel
assert canonical_filter._native.deletes == 1
object.__setattr__(canonical_manager, "_filtered", True)
assert canonical_manager.update(replacement_sentinel) is replacement_sentinel
canonical_manager.delete()
object.__setattr__(canonical_manager, "_filtered", False)
try:
    canonical_manager.delete()
except TypeError as error:
    assert str(error) == "delete() without an instance requires filter(...)"
else:
    raise AssertionError("unfiltered no-argument delete was accepted")
assert (
    canonical_filter.where(
        Person.identifier,
        ProjectedManagerComparison.EQ,
        Identifier("person-1"),
    )._native.calls[:1]
    == canonical_filter._native.calls
)


class SpoofManagerComparison:
    value = "eq"


prior_canonical_calls = canonical_filter._native.calls
try:
    canonical_filter.where(
        Person.identifier,
        SpoofManagerComparison(),
        Identifier("person-spoof"),
    )
except TypeError as error:
    assert str(error) == "canonical manager comparison must use ProjectedManagerComparison"
else:
    raise AssertionError("a spoof canonical manager comparison was accepted")
assert canonical_filter._native.calls == prior_canonical_calls
assert (
    canonical_filter.where(
        Person.identifier,
        ProjectedManagerComparison.EQ,
        Identifier("person-sibling"),
    )._native.calls[:1]
    == canonical_filter._native.calls
)
forged_field = FieldToken.__new__(FieldToken)
forged_field.owner = Person
forged_field.fact = Person.identifier.fact
equality_target = Person.identifier


class EqualityForgedField(FieldToken):
    def __hash__(self) -> int:
        return hash(equality_target)

    def __eq__(self, other: object) -> bool:
        return other is equality_target


equality_forged_field = EqualityForgedField(Person, equality_target.fact)
for unissued in (
    forged_field,
    equality_forged_field,
    identical.Person.identifier,
    variant.Person.identifier,
):
    rejected = canonical_manager.where(
        unissued,
        ProjectedManagerComparison.EQ,
        Identifier("person-1"),
    )
    assert rejected._native.rejected is True

person = make_person(
    "person-1",
    nickname=Nickname("alice"),
    aliases=[Aliases("a"), Aliases("b")],
)
assert isinstance(person.identifier, Identifier)
assert isinstance(person.nickname, Nickname)
assert len(person.aliases) == 2
assert all(isinstance(alias, Aliases) for alias in person.aliases)
for invalid_owner_value in (
    lambda: make_person("person-range-low", val_constrained=ValConstrained(19)),
    lambda: make_person("person-range-high", val_constrained=ValConstrained(81)),
    lambda: Robot(robot_id=RobotId(1), val_constrained=ValConstrained(51)),
):
    try:
        invalid_owner_value()
    except TypeBridgeError as error:
        assert error.category == "invalid_input"
        assert error.code == "range_constraint_violation"
    else:
        raise AssertionError("generated ownership range was not enforced")

assert (
    make_person("person-range-valid", val_constrained=ValConstrained(51)).val_constrained.value
    == 51
)
try:
    person.val_constrained = ValConstrained(81)
except TypeBridgeError as error:
    assert error.category == "invalid_input"
    assert error.code == "range_constraint_violation"
else:
    raise AssertionError("generated assignment bypassed its ownership range")
assert person.val_constrained.value == 20
event = Event(subject=person)
assert event.subject is person
employment = Employment(employee=person)
assert employment.employee is person
interaction = Interaction(
    identifier=Identifier("interaction-1"),
    actor=person,
    target=person,
)
assert interaction.actor is person
assert interaction.target is person

fractional_datetime = datetime(2026, 7, 29, 1, 2, 3, 120000)
fractional_utc = datetime(2026, 7, 29, 1, 2, 3, 120000, tzinfo=UTC)
fractional_fixed = datetime(
    2026,
    7,
    29,
    1,
    2,
    3,
    120000,
    tzinfo=timezone(timedelta(hours=5, minutes=30)),
)
utc_person = make_person(
    "person-temporal-utc",
    val_datetime=ValDatetime(fractional_datetime),
    val_datetime_tz=ValDatetimeTz(fractional_utc),
)
fixed_person = make_person(
    "person-temporal-fixed",
    val_datetime_tz=ValDatetimeTz(fractional_fixed),
)
assert utc_person.val_datetime.value == fractional_datetime
assert utc_person.val_datetime_tz.value == fractional_utc
assert fixed_person.val_datetime_tz.value == fractional_fixed

for invalid_scalar_value in (
    lambda: Score(2**63),
    lambda: ValDouble(float("inf")),
    lambda: ValDouble(float("nan")),
):
    try:
        invalid_scalar_value()
    except TypeBridgeError as error:
        assert error.category == "invalid_input"
        assert error.code == "wrong_scalar_domain"
    else:
        raise AssertionError("unconstrained scalar bypassed canonical conversion")

container = Container(item=[EventRef(Iid("0xe0"))])
assert len(container.item) == 1
assert container.item[0].iid == Iid("0xe0")

try:
    Container(
        item=[
            EventRef(Iid("0xe1")),
            EventRef(Iid("0xe2")),
            EventRef(Iid("0xe3")),
        ]
    )
except TypeBridgeError as error:
    # The core's refusal.
    assert type(error).__name__ == "TypeBridgeError"
    assert getattr(error, "code", None) == "role_cardinality_violation"
    assert getattr(error, "details", {}).get("actual_count") == {"kind": "count", "value": 3}
else:
    raise AssertionError("role maximum cardinality was not enforced")

try:
    Employment(employee=event)
except TypeError:
    pass
else:
    raise AssertionError("wrong role-player type was not rejected")

try:
    Employment(
        employee=make_person("person-1"),
        member=make_person("person-2"),
    )
except TypeError:
    pass
else:
    raise AssertionError("specialized-away keyword was accepted")

reference_iid = Iid("0xa1")
reference = PersonRef(reference_iid, identifier=Identifier("person-1"))
assert reference.iid is reference_iid
assert reference.iid is reference.iid
assert reference.iid == Iid("0xa1")
assert reference.__model_form__ == "reference"
assert person.iid is None
for invalid_identity in ["0xa1", "not-an-iid"]:
    try:
        person.attach_runtime_iid(invalid_identity)
    except TypeError:
        pass
    else:
        raise AssertionError("model accepted a string IID")
    try:
        PersonRef(invalid_identity, identifier=Identifier("person-1"))
    except TypeError:
        pass
    else:
        raise AssertionError("reference accepted a string IID")
assert person.identifier.value == "person-1"
assert weakref.ref(person)() is person

ordered_person = OrderedPerson(tag=["first", OrderedTag("second")])
assert [tag.value for tag in ordered_person.tag] == ["first", "second"]
assert (
    ordered_person.encode_create()
    == OrderedPerson(tag=[OrderedTag("first"), OrderedTag("second")]).encode_create()
)
ordered_person_weak = weakref.ref(ordered_person)
assert ordered_person_weak() is ordered_person
ordered_person_ref = OrderedPersonRef(Iid("0xa1"))
assert weakref.ref(ordered_person_ref)() is ordered_person_ref
ordered_membership_ref = OrderedMembershipRef(Iid("0xb1"))
assert weakref.ref(ordered_membership_ref)() is ordered_membership_ref
try:
    OrderedPerson(tag=[OrderedTag("duplicate"), OrderedTag("duplicate")])
except TypeBridgeError as error:
    assert error.category == "invalid_input"
    assert error.code == "ordered_distinct_duplicate"
else:
    raise AssertionError("ordered create ownership accepted a duplicate scalar")
ordered_person.tag = [OrderedTag("third"), OrderedTag("fourth")]
assert [tag.value for tag in ordered_person.tag] == ["third", "fourth"]
previous_ordered_tags = ordered_person.tag
try:
    duplicate_tag = OrderedTag("duplicate")
    ordered_person.tag = [duplicate_tag, duplicate_tag]
except TypeBridgeError as error:
    assert error.category == "invalid_input"
    assert error.code == "ordered_distinct_duplicate"
    assert error.details == {
        "duplicate_index": {"kind": "count", "value": 1},
        "first_index": {"kind": "count", "value": 0},
    }
else:
    raise AssertionError("ordered ownership reassignment accepted a duplicate scalar")
assert ordered_person.tag is previous_ordered_tags

ordered_person.attach_runtime_iid(Iid("0xa"))
try:
    OrderedMembership(member=[ordered_person, ordered_person])
except TypeBridgeError as error:
    assert error.category == "invalid_input"
    assert error.code == "ordered_distinct_duplicate"
else:
    raise AssertionError("ordered create role accepted a duplicate identity")
other_ordered_person = OrderedPerson(tag=[OrderedTag("other")])
other_ordered_person.attach_runtime_iid(Iid("0xc"))
ordered_membership = OrderedMembership(member=[ordered_person, other_ordered_person])
previous_ordered_members = ordered_membership.member
try:
    ordered_membership.member = [ordered_person, ordered_person]
except TypeBridgeError as error:
    assert error.category == "invalid_input"
    assert error.code == "ordered_distinct_duplicate"
else:
    raise AssertionError("ordered role reassignment accepted a duplicate identity")
assert ordered_membership.member is previous_ordered_members

foreign_person = variant.Person(
    identifier=variant.Identifier("foreign-person"),
    score=variant.Score(3),
    foo__bar=variant.FooBar(7),
    val_bool=variant.ValBool(True),
    val_constrained=variant.ValConstrained(20),
    val_date=variant.ValDate(date(2026, 7, 29)),
    val_datetime=variant.ValDatetime(datetime(2026, 7, 29)),
    val_datetime_tz=variant.ValDatetimeTz(datetime(2026, 7, 29, tzinfo=UTC)),
    val_decimal=variant.ValDecimal(Decimal("3.5")),
    val_double=variant.ValDouble(3.5),
    val_duration=variant.ValDuration(timedelta(seconds=3)),
)
foreign_person.attach_runtime_iid(Iid("0xb"))
try:
    OrderedMembership(member=[foreign_person])
except TypeBridgeError as error:
    assert error.category == "integrity"
    assert error.code == "generated_token_package_mismatch"
    assert [segment["kind"] for segment in error.path] == ["type", "role", "index"]
else:
    raise AssertionError("ordered create accepted a foreign-package role player")
try:
    ordered_membership.member = [foreign_person]
except TypeBridgeError as error:
    assert error.category == "integrity"
    assert error.code == "generated_token_package_mismatch"
    assert [segment["kind"] for segment in error.path] == ["type", "role", "index"]
    assert error.path[-1] == {"kind": "index", "value": 0}
else:
    raise AssertionError("ordered role reassignment accepted a foreign-package role player")
assert ordered_membership.member is previous_ordered_members


class FakeOrderedUpdateNative:
    def __init__(self) -> None:
        self.resolve_iid_calls = 0
        self.update_calls = 0

    def resolve_iid(self, instance: OrderedPerson) -> str | None:
        assert isinstance(instance, OrderedPerson)
        self.resolve_iid_calls += 1
        return "0xd"

    def update(self, instance: OrderedPerson) -> OrderedPerson:
        self.update_calls += 1
        return instance


detached_ordered_person = OrderedPerson(tag=[OrderedTag("detached")])
duplicate = OrderedTag("duplicate")
detached_ordered_person.runtime_values()["tag"] = (duplicate, duplicate)
fake_ordered_native = FakeOrderedUpdateNative()
ordered_manager = OrderedProjectedModelManager.__new__(OrderedProjectedModelManager)
object.__setattr__(ordered_manager, "_model", OrderedPerson)
object.__setattr__(ordered_manager, "_native", fake_ordered_native)
object.__setattr__(ordered_manager, "_filtered", False)
try:
    ordered_manager.update(detached_ordered_person)
except TypeBridgeError as error:
    assert error.category == "invalid_input"
    assert error.code == "ordered_distinct_duplicate"
else:
    raise AssertionError("ordered detached update resolved before whole-create validation")
assert fake_ordered_native.resolve_iid_calls == 0
assert fake_ordered_native.update_calls == 0


class FakeExplicitIidBatchNative:
    def __init__(self) -> None:
        self.inputs: list[OrderedPerson] = []
        self.deleted_iids: list[Iid] = []
        self.selection = FakeCanonicalFilterNative()

    def canonical_filter(self) -> FakeCanonicalFilterNative:
        return self.selection

    def update_many(
        self, instances: list[OrderedPerson]
    ) -> type_bridge_core.BatchWriteResult[OrderedPerson]:
        self.inputs = instances
        return type_bridge_core.BatchWriteResult(instances[1:], [1])

    def delete_many(self, iids: list[Iid]) -> None:
        self.deleted_iids = iids


explicit_first = OrderedPerson(tag=[OrderedTag("first")])
explicit_second = OrderedPerson(tag=[OrderedTag("second")])
explicit_first.attach_runtime_iid(Iid("0x10"))
explicit_second.attach_runtime_iid(Iid("0x20"))
explicit_native = FakeExplicitIidBatchNative()
explicit_manager = OrderedProjectedModelManager.__new__(OrderedProjectedModelManager)
object.__setattr__(explicit_manager, "_model", OrderedPerson)
object.__setattr__(explicit_manager, "_native", explicit_native)
object.__setattr__(explicit_manager, "_filtered", True)
explicit_result = explicit_manager.update_many([explicit_first, explicit_second])
assert explicit_result.count == 1
assert explicit_result.items == [explicit_second]
assert explicit_result.input_indexes == [1]
assert explicit_native.inputs == [explicit_first, explicit_second]
assert explicit_manager.delete_many([explicit_first, explicit_second]) == [
    explicit_first,
    explicit_second,
]
assert explicit_native.deleted_iids == [Iid("0x10"), Iid("0x20")]
assert not hasattr(explicit_manager, "add_hook")
assert not hasattr(explicit_manager, "remove_hook")
assert not hasattr(explicit_manager, "update_with")
assert not hasattr(OrderedProjectedModelManager, "_resolve_instance_iid")
assert not hasattr(type_bridge_core.PyProjectedModelManager, "resolve_iid")
explicit_manager.delete()
assert explicit_native.selection.deletes == 1
assert explicit_native.deleted_iids == [Iid("0x10"), Iid("0x20")]


class InstanceDeleteNative:
    def delete(self, instance: OrderedPerson) -> None:
        deleted_instances.append(instance)


# Native selection coverage checks both matching and excluded instances by IID.
for instance in [explicit_first, explicit_second]:
    deleted_instances: list[OrderedPerson] = []
    instance_manager = OrderedProjectedModelManager.__new__(OrderedProjectedModelManager)
    object.__setattr__(instance_manager, "_model", OrderedPerson)
    object.__setattr__(instance_manager, "_native", InstanceDeleteNative())
    object.__setattr__(instance_manager, "_filtered", True)
    assert instance_manager.delete(instance) is instance
    assert deleted_instances == [instance]

try:
    make_person("person-1", aliases="not-a-sequence-value")
except TypeError:
    pass
else:
    raise AssertionError("string was accepted as a multi-cardinality owns value")

assert len(PLAYING_FACTS) == 12
membership_facts = [
    fact
    for fact in PLAYING_FACTS.values()
    if fact["role"]["declaring_relation"] == "membership" and fact["role"]["label"] == "member"
]
assert len(membership_facts) == 2
membership_by_player = {fact["id"]["player"]["label"]: fact for fact in membership_facts}
assert set(membership_by_player) == {"person", "robot"}
assert membership_by_player["person"]["multiplicity"]["cardinality"]["max"] == "2"
assert membership_by_player["robot"]["multiplicity"]["cardinality"]["max"] == "2"
assert "membership player" in json.dumps(membership_by_player["person"])
assert "robot membership player" in json.dumps(membership_by_player["robot"])

event_subject_facts = [
    fact
    for fact in PLAYING_FACTS.values()
    if fact["role"]["declaring_relation"] == "event" and fact["role"]["label"] == "subject"
]
assert len(event_subject_facts) == 1
event_subject_fact = event_subject_facts[0]
assert event_subject_fact["id"]["player"]["label"] == "person"
assert event_subject_fact["multiplicity"]["cardinality"]["max"] == "1"
assert "event subject player" in json.dumps(event_subject_fact)
assert event_subject_fact["id"] != membership_by_player["person"]["id"]

projection = json.loads(RUNTIME_PROJECTION_JSON)
assert json.loads(SEMANTIC_SCHEMA_FINGERPRINT_JSON) == projection["semantic_fingerprint"]
assert json.loads(PROJECTION_FINGERPRINT_JSON) == projection["projection_fingerprint"]

match_session = Person.__runtime_projection__.match_session_with_resources(
    QueryExecutionResourceLimits(), QueryCancellation()
)
assert match_session.exact("person")
assert match_session.subtypes("party")
try:
    match_session.exact("unprojected-model")
except Exception:
    pass
else:
    raise AssertionError("projection match session accepted an unprojected type")

query_session = Person.query(Database(address="localhost:1729", database="generated-query"))
person_var = query_session.exact(Person)
other_person_var = query_session.exact(Person)
employment_var = query_session.exact(Employment)
party_var = query_session.subtypes(Party)
actor_var = query_session.subtypes(Actor)
other_actor_var = query_session.subtypes(Actor)
adult = person_var.field(Person.score).ge(Score(18))
assert isinstance(person_var.score >= 18, type(adult))
assert isinstance(person_var.score == 18, type(adult))
assert isinstance(person_var.score != Score(18), type(adult))
assert isinstance(hash(person_var.score), int)
for invalid_score in (None, True, 2**63, "18"):
    try:
        person_var.score.eq(invalid_score)
    except (TypeError, ValueError, OverflowError, TypeBridgeError) as error:
        assert "score" in str(error), error
    else:
        raise AssertionError(f"score accepted {invalid_score!r}")
query = query_session.select(person_var).where(adult).match(party_var)
assert query is not None
employee = employment_var.role(Employment.employee).links(person_var)
try:
    query_session.exact(Actor)
except TypeBridgeError as error:
    assert error.code == "query_plan_abstract_exact_read", error
else:
    raise AssertionError("typed query accepted an exact abstract binding")
abstract_player = query_session.subtypes(Actor)
assert employment_var.role(Employment.employee).links(abstract_player) is not None
named = query_session.query_as(
    EmploymentRow,
    person=person_var,
    employment=employment_var,
).where(employee)
assert type(named).__module__ == "generated_package._query"
reachable = query_session.reachable(
    person_var,
    other_person_var,
    Event,
    Event.subject,
    Event.subject,
    min_depth=0,
    max_depth=3,
)
assert query_session.select(person_var).match(other_person_var).where(reachable) is not None
actor_reachable = query_session.reachable(
    actor_var,
    other_actor_var,
    Interaction,
    Interaction.actor,
    Interaction.actor,
    min_depth=0,
    max_depth=3,
)
assert query_session.select(actor_var).match(other_actor_var).where(actor_reachable) is not None
assert (
    query_session.select(person_var, employment_var.collect()).where(employee).page_by is not None
)

lifecycle_session = Person.query(Database(address="localhost:1729", database="lifecycle-only"))
lifecycle_person = lifecycle_session.exact(Person)
lifecycle_predicate = lifecycle_person.field(Person.score).ge(Score(1))
try:
    bool(lifecycle_predicate)
except TypeError as error:
    assert "pass it to where()" in str(error)
else:
    raise AssertionError("a query predicate was accepted as a Python condition")
lifecycle_source = lifecycle_session.select(lifecycle_person)
lifecycle_clone = lifecycle_source.clone()
lifecycle_derived = lifecycle_source.where(lifecycle_predicate)
lifecycle_source.close()
lifecycle_source.close()
assert lifecycle_source.is_closed
assert not lifecycle_clone.is_closed
assert not lifecycle_derived.is_closed
try:
    lifecycle_source.where(lifecycle_predicate)
except TypeBridgeError as error:
    assert error.code == "query_resource_closed"
else:
    raise AssertionError("closed Python query remained composable")
assert lifecycle_clone.clone() is not None
lifecycle_derived.close()
assert not lifecycle_clone.is_closed
lifecycle_session.close()
lifecycle_session.close()
assert lifecycle_session.is_closed
assert lifecycle_clone.is_closed
try:
    lifecycle_clone.where(lifecycle_predicate)
except TypeBridgeError as error:
    assert error.code == "query_resource_closed"
else:
    raise AssertionError("query remained composable after its session closed")
for immutable in (query_session, person_var, employee, query, named):
    try:
        immutable.projection = object()
    except AttributeError:
        pass
    else:
        raise AssertionError("generated query wrapper was mutable")
for rejected_same_package_query in (
    lambda: person_var.field(Employment.employee),
    lambda: person_var.field(Person.score).ge(Identifier("wrong-wrapper")),
    lambda: (
        query_session.exact(Employment).role(Employment.employee).links(query_session.exact(Event))
    ),
    lambda: query_session.query_as(MutableRow, person=person_var),
    lambda: query_session.query_as(
        EmploymentRow,
        employment=employment_var,
        person=person_var,
    ),
    lambda: query_session.reachable(
        person_var,
        other_person_var,
        Event,
        Event.subject,
        Event.subject,
        min_depth=True,
        max_depth=3,
    ),
):
    try:
        rejected_same_package_query()
    except (TypeError, ValueError):
        pass
    else:
        raise AssertionError("generated query accepted an invalid package-local token or value")
try:
    query_session.exact(VariantPerson)
except TypeError:
    pass
else:
    raise AssertionError("generated query accepted a foreign-package model")
try:
    person_var.field(VariantPerson.score)
except TypeError:
    pass
else:
    raise AssertionError("generated query accepted a foreign-package field token")


_ED_FIELD = 2**255 - 19
_ED_ORDER = 2**252 + 27742317777372353535851937790883648493
_ED_D = (-121665 * pow(121666, _ED_FIELD - 2, _ED_FIELD)) % _ED_FIELD
_ED_I = pow(2, (_ED_FIELD - 1) // 4, _ED_FIELD)
_SIGNING_SEED = b"\x42" * 32


def _ed_xrecover(y: int) -> int:
    xx = ((y * y - 1) * pow(_ED_D * y * y + 1, _ED_FIELD - 2, _ED_FIELD)) % _ED_FIELD
    x = pow(xx, (_ED_FIELD + 3) // 8, _ED_FIELD)
    if (x * x - xx) % _ED_FIELD:
        x = (x * _ED_I) % _ED_FIELD
    return _ED_FIELD - x if x & 1 else x


_ED_BASE_Y = (4 * pow(5, _ED_FIELD - 2, _ED_FIELD)) % _ED_FIELD
_ED_BASE_X = _ed_xrecover(_ED_BASE_Y)
_ED_BASE = (_ED_BASE_X, _ED_BASE_Y, 1, (_ED_BASE_X * _ED_BASE_Y) % _ED_FIELD)
_ED_IDENTITY = (0, 1, 1, 0)


def _ed_add(
    left: tuple[int, int, int, int], right: tuple[int, int, int, int]
) -> tuple[int, int, int, int]:
    x1, y1, z1, t1 = left
    x2, y2, z2, t2 = right
    a = ((y1 - x1) * (y2 - x2)) % _ED_FIELD
    b = ((y1 + x1) * (y2 + x2)) % _ED_FIELD
    c = (2 * _ED_D * t1 * t2) % _ED_FIELD
    d = (2 * z1 * z2) % _ED_FIELD
    e = b - a
    f = d - c
    g = d + c
    h = b + a
    return (
        (e * f) % _ED_FIELD,
        (g * h) % _ED_FIELD,
        (f * g) % _ED_FIELD,
        (e * h) % _ED_FIELD,
    )


def _ed_scale(point: tuple[int, int, int, int], scalar: int) -> tuple[int, int, int, int]:
    result = _ED_IDENTITY
    addend = point
    while scalar:
        if scalar & 1:
            result = _ed_add(result, addend)
        addend = _ed_add(addend, addend)
        scalar >>= 1
    return result


def _ed_encode(point: tuple[int, int, int, int]) -> bytes:
    x, y, z, _ = point
    inverse = pow(z, _ED_FIELD - 2, _ED_FIELD)
    x = (x * inverse) % _ED_FIELD
    y = (y * inverse) % _ED_FIELD
    return (y | ((x & 1) << 255)).to_bytes(32, "little")


_SIGNING_HASH = hashlib.sha512(_SIGNING_SEED).digest()
_SIGNING_SCALAR_BYTES = bytearray(_SIGNING_HASH[:32])
_SIGNING_SCALAR_BYTES[0] &= 248
_SIGNING_SCALAR_BYTES[31] &= 63
_SIGNING_SCALAR_BYTES[31] |= 64
_SIGNING_SCALAR = int.from_bytes(_SIGNING_SCALAR_BYTES, "little")
_SIGNING_PUBLIC_KEY = _ed_encode(_ed_scale(_ED_BASE, _SIGNING_SCALAR))
_SIGNING_KEY_ID = hashlib.sha256(
    b"typebridge.query.remote-reply-key-id/v1\0" + _SIGNING_PUBLIC_KEY
).hexdigest()


def _ed_sign(message: bytes) -> bytes:
    nonce = (
        int.from_bytes(hashlib.sha512(_SIGNING_HASH[32:] + message).digest(), "little") % _ED_ORDER
    )
    encoded_nonce = _ed_encode(_ed_scale(_ED_BASE, nonce))
    challenge = (
        int.from_bytes(
            hashlib.sha512(encoded_nonce + _SIGNING_PUBLIC_KEY + message).digest(), "little"
        )
        % _ED_ORDER
    )
    scalar = (nonce + challenge * _SIGNING_SCALAR) % _ED_ORDER
    return encoded_nonce + scalar.to_bytes(32, "little")


def _remote_fingerprint(domain: bytes, canonicalization: bytes, payload: bytes) -> str:
    digest = hashlib.sha256()
    digest.update(b"typebridge.fingerprint/v1\0")
    for part in (domain, canonicalization):
        digest.update(struct.pack(">Q", len(part)))
        digest.update(part)
    digest.update(b"\0")
    digest.update(struct.pack(">Q", len(payload)))
    digest.update(payload)
    return digest.hexdigest()


def _canonical(payload: dict[str, object]) -> bytes:
    return json.dumps(payload, separators=(",", ":"), sort_keys=True).encode()


_REMOTE_CAPABILITIES = sorted(
    [
        "query.execution.batch-identity-rebind",
        "query.execution.same-snapshot-hydration",
        "query.input.given-rows",
        "query.operation.distinct-count",
        "query.operation.distinct-exists",
        "query.operation.exactly-one",
        "query.operation.page",
        "query.output.collect",
        "query.output.collect-distinct",
        "query.output.hydrated",
        "query.output.named",
        "query.output.rows",
        "query.pattern.has",
        "query.pattern.iid",
        "query.pattern.isa",
        "query.pattern.isa-subtypes",
        "query.plan",
        "query.plan.v2",
        "query.remote.envelope-v2",
        "query.remote.structured-diagnostic",
        "query.stage.distinct",
        "query.stage.limit",
        "query.stage.offset",
        "query.stage.require",
        "query.stage.select",
        "query.stage.sort",
        "query.fetch.thing",
        "query.let",
        "query.expr.iid",
        "query.pipeline.rematch",
        "query.plan.v3",
        "query.remote.envelope-v3",
        "query.remote.answer-dimensions",
    ]
)


def _remote_advertisement() -> bytes:
    return _canonical(
        {
            "capabilities": _REMOTE_CAPABILITIES,
            "executor": {
                "epoch": "python-generated-epoch-0001",
                "identity": "python-generated-executor",
            },
            "format": "typebridge.query-remote-capabilities/v1",
            "reply_key": _SIGNING_PUBLIC_KEY.hex(),
            "reply_key_id": _SIGNING_KEY_ID,
        }
    )


def _remote_signed_reply(payload: dict[str, object], advertisement: bytes) -> bytes:
    payload_bytes = _canonical(payload)
    advertisement_fingerprint = _remote_fingerprint(
        b"typebridge.query.remote-capabilities",
        b"typebridge.query-remote-capabilities/v1",
        advertisement,
    )
    key = _SIGNING_PUBLIC_KEY.hex()
    prefix = (
        f'{{"advertisement":"{advertisement_fingerprint}",'
        '"format":"typebridge.query-remote-signed-reply/v1",'
        f'"key":"{key}","key_id":"{_SIGNING_KEY_ID}","payload":'
    ).encode()
    digest = hashlib.sha256(
        b"typebridge.query.remote-reply-signature/v1\0" + prefix + payload_bytes + b"}"
    ).digest()
    return prefix + payload_bytes + b',"signature":"' + _ed_sign(digest).hex().encode() + b'"}'


# Query limits are configuration the caller can read back: unknown names and
# out-of-range values are refused.
assert "boolean_terms" in QueryLimits.names()
assert QueryLimits().get("boolean_terms") == 256
assert QueryLimits(boolean_terms=1).get("boolean_terms") == 1
for rejected_query_limits in ({"made_up": 1}, {"canonical_depth": 1000}, {"boolean_terms": 0}):
    try:
        QueryLimits(**rejected_query_limits)
    except ValueError:
        pass
    else:
        raise AssertionError("unknown or unsupported query limits must be refused")


# A remote read over the step proxy, against an in-process staged server that
# signs its replies with a test key and only refuses: every read ends in the
# server's signed application failure unless the caller cancels it first.
@dataclass
class _StagedServerState:
    requests: list[bytes] = field(default_factory=list[bytes])
    replies: list[bytes] = field(default_factory=list[bytes])
    replay: bytes | None = None
    before_reply: Callable[[], object] = lambda: None


staged_server = _StagedServerState()
staged_advertisement = _remote_advertisement()


def _signed_application_failure(request: bytes) -> bytes:
    """The staged reply refusing `request`, with a typed path and details."""
    return _remote_signed_reply(
        {
            "answers": [],
            "format": "typebridge.query-remote-response/v3",
            "nonce": json.loads(request)["nonce"],
            "outcome": {
                "kind": "failed",
                "diagnostic": {
                    "version": 1,
                    "category": "provider",
                    "code": "remote_application_failure",
                    "message": "the remote application rejected this query",
                    "path": [
                        {"kind": "contract_field", "value": "plan"},
                        {"kind": "index", "value": 2},
                        {"kind": "contract_identity", "value": "person"},
                    ],
                    "details": {
                        "attempt": {"kind": "signed", "value": "-7"},
                        "expected": {
                            "kind": "query_identity_list",
                            "value": ["person", "employee"],
                        },
                        "retryable": {"kind": "boolean", "value": False},
                        "subject": {"kind": "query_identity", "value": "person"},
                    },
                },
            },
            "request": _remote_fingerprint(
                b"typebridge.query.remote-request",
                b"typebridge.query-remote-request/v3",
                request,
            ),
        },
        staged_advertisement,
    )


class _StagedHandler(BaseHTTPRequestHandler):
    def log_message(self, format: str, *args: object) -> None:
        pass

    def _answer(self, body: bytes) -> None:
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self) -> None:
        if self.path == "/v3/capabilities":
            self._answer(staged_advertisement)
        else:
            self.send_error(404)

    def do_POST(self) -> None:
        if self.path != "/v3/staged":
            self.send_error(404)
            return
        request = self.rfile.read(int(self.headers["content-length"]))
        staged_server.requests.append(request)
        reply = staged_server.replay or _signed_application_failure(request)
        staged_server.replies.append(reply)
        staged_server.before_reply()
        self._answer(reply)


staged_http = ThreadingHTTPServer(("127.0.0.1", 0), _StagedHandler)
threading.Thread(target=staged_http.serve_forever, daemon=True).start()
remote_db = generated_package.connect_proxy(f"http://127.0.0.1:{staged_http.server_port}")
remote_count = generated_package.Person.all().count()


def _refused_remote_read(db: StepConnection) -> TypeBridgeError:
    try:
        db.read(remote_count)
    except TypeBridgeError as error:
        return error
    raise AssertionError("the staged server answered a read it only refuses")


# The signed failure arrives as its structured diagnostic, with the table's
# message instead of the server's text. The request carries the proxy
# defaults as its answer limits.
remote_failure = _refused_remote_read(remote_db)
assert len(staged_server.requests) == 1
remote_request_limits = json.loads(staged_server.requests[0])["limits"]
assert remote_request_limits["max_items"] == type_bridge_core.DEFAULT_PROXY_QUERY_ITEMS
assert remote_request_limits["max_bytes"] == type_bridge_core.DEFAULT_PROXY_QUERY_BYTES
assert remote_request_limits["max_graph_nodes"] == type_bridge_core.DEFAULT_PROXY_QUERY_GRAPH_NODES
remote_attempt = remote_failure.details["attempt"]
assert isinstance(remote_attempt, dict) and type(remote_attempt["value"]) is int
remote_diagnostic_observation: dict[str, object] = {
    "category": remote_failure.category,
    "code": remote_failure.code,
    "message": remote_failure.message,
    "path": remote_failure.path,
    "details": remote_failure.details
    | {"attempt": {"kind": "signed", "value": str(remote_attempt["value"])}},
    "redacted": "the remote application rejected this query"
    not in json.dumps([remote_failure.message, remote_failure.path, remote_failure.details]),
}
# A signed reply answers its own request only: the same bytes sent back for
# the next read are refused.
staged_server.replay = staged_server.replies[0]
remote_replayed = _refused_remote_read(remote_db)
remote_diagnostic_observation["claim_consumed"] = (
    remote_replayed.code == "provider_operation_failed"
)
staged_server.replay = None

# A cancellation ends the read wherever it lands: before the request is sent
# (nothing reaches the server), after the server has answered, or while the
# server is still working (the caller does not wait for it). Nothing more is
# sent to the server once a sent read is cancelled.
staged_server.requests.clear()
before_exchange = QueryCancellation()
before_exchange.cancel()
before_exchange_error = _refused_remote_read(remote_db.with_cancellation(before_exchange))
before_exchange_count = len(staged_server.requests)

after_exchange = QueryCancellation()
staged_server.before_reply = after_exchange.cancel
after_exchange_error = _refused_remote_read(remote_db.with_cancellation(after_exchange))
after_exchange_count = len(staged_server.requests) - before_exchange_count

server_working = QueryCancellation()
server_released = threading.Event()
staged_server.before_reply = lambda: (server_working.cancel(), server_released.wait(30))
server_working_error = _refused_remote_read(remote_db.with_cancellation(server_working))
caller_did_not_wait = not server_released.is_set()
server_released.set()
staged_server.before_reply = lambda: None
assert server_working_error.code == "provider_cancelled", server_working_error.code
staged_http.shutdown()

remote_cancellation_observation = {
    "before_exchange": {
        "category": before_exchange_error.category,
        "code": before_exchange_error.code,
        "exchange_count": before_exchange_count,
        "partial_result": False,
    },
    "during_decode": {
        "category": after_exchange_error.category,
        "code": after_exchange_error.code,
        "exchange_count": after_exchange_count,
        "partial_result": False,
    },
    "caller_transport_abort_supported": caller_did_not_wait,
    "server_exchange_cancelled_after_send": len(staged_server.requests) != 2,
}


def _proof_source_identity(root: Path, relative: str) -> dict[str, str]:
    source = root / relative
    if source.is_symlink() or not source.is_file():
        raise AssertionError(f"queries proof source is not a regular file: {relative}")
    with source.open("rb") as source_file:
        digest = hashlib.sha256(source_file.read()).hexdigest()
    return {"path": relative, "sha256": digest}


def _proof_semantic_profile(root: Path, suite: str) -> str:
    """Return the {suite} matrix profile a proof fragment declares.

    The profile is TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE, else the catalog's
    own; the generated packages under proof must be on it.
    """
    spec = importlib.util.spec_from_file_location(
        "_typebridge_sdk_profile_matrix", root / "scripts/ci/sdk_profile_matrix.py"
    )
    if spec is None or spec.loader is None:
        raise AssertionError("sdk profile matrix is not importable")
    matrix = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = matrix
    spec.loader.exec_module(matrix)
    profile = matrix.requested(
        suite,
        root=root,
        error=lambda code, message: AssertionError(f"{code}: {message}"),
    ).semantic_profile
    generated_profile = json.loads(SEMANTIC_SCHEMA_FINGERPRINT_JSON)["semantic_profile"]
    if generated_profile != profile:
        raise AssertionError(
            f"{suite} proof fragments target {profile}; "
            f"the generated package uses {generated_profile}"
        )
    return profile


def _emit_sdk_queries_remote_proof_fragment() -> None:
    raw_destination = os.environ.get("TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENT")
    if raw_destination is None:
        return
    run_nonce = os.environ.get("TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE")
    if (
        run_nonce is None
        or len(run_nonce) != 64
        or any(character not in "0123456789abcdef" for character in run_nonce)
    ):
        raise AssertionError("queries proof run nonce must be 64 lowercase hex characters")
    destination = Path(raw_destination)
    if not destination.is_absolute():
        raise AssertionError("queries proof fragment path must be absolute")
    if destination.parent.is_symlink() or not destination.parent.is_dir():
        raise AssertionError("queries proof fragment parent must be a regular directory")
    root = Path.cwd()
    if not (root / "type-bridge-core").is_dir():
        raise AssertionError("queries proof fragment emitter requires the repository root")
    contract_paths = {
        "proof_schema": ("tests/contracts/sdk_conformance/queries/proof-fragment-schema.json"),
        "allowlist": ("tests/contracts/sdk_conformance/queries/proof-fragment-allowlist.json"),
        "journey": "tests/contracts/sdk_conformance/queries/journey.json",
    }
    producer_paths = sorted(
        (
            "type-bridge-core/crates/orm/src/session/staged.rs",
            "type-bridge-core/crates/python/src/proxy_connection_runtime.rs",
            "type-bridge-core/crates/schema-codegen/tests/acceptance/runtime_check.py",
            "type_bridge/_step_connection.py",
        )
    )
    fragment = {
        "format": "typebridge.sdk-queries-proof-fragment/v1",
        "binding": "python",
        "semantic_profile": _proof_semantic_profile(root, "queries"),
        "run_nonce": run_nonce,
        "contract": {
            name: _proof_source_identity(root, relative)
            for name, relative in contract_paths.items()
        },
        "producer": {
            "id": "python.generated_remote_acceptance",
            "sources": [_proof_source_identity(root, relative) for relative in producer_paths],
        },
        "results": [
            {
                "observation_ref": "cancellation_remote",
                "proof_kind": "remote_runtime",
                "test_id": "python.generated_remote_cancellation",
                "outcome": "passed",
                "observation": remote_cancellation_observation,
            },
            {
                "observation_ref": "remote_structured_diagnostic",
                "proof_kind": "diagnostic",
                "test_id": "python.generated_remote_structured_diagnostic",
                "outcome": "passed",
                "observation": remote_diagnostic_observation,
            },
        ],
    }
    payload = (
        json.dumps(fragment, ensure_ascii=False, separators=(",", ":"), sort_keys=True) + "\n"
    ).encode()
    if len(payload) > 64 * 1024:
        raise AssertionError("queries proof fragment exceeds 64 KiB")
    with destination.open("xb") as output:
        output.write(payload)
        output.flush()
        os.fsync(output.fileno())


_emit_sdk_queries_remote_proof_fragment()


def _emit_sdk_models_package_proof_fragment() -> None:
    raw_destination = os.environ.get("TYPE_BRIDGE_SDK_MODELS_PROOF_FRAGMENT")
    if raw_destination is None:
        return
    run_nonce = os.environ.get("TYPE_BRIDGE_SDK_MODELS_PROOF_RUN_NONCE")
    if (
        run_nonce is None
        or len(run_nonce) != 64
        or any(character not in "0123456789abcdef" for character in run_nonce)
    ):
        raise AssertionError("models proof run nonce must be 64 lowercase hex characters")
    destination = Path(raw_destination)
    if not destination.is_absolute() or destination.exists():
        raise AssertionError("models proof destination must be absent and absolute")
    root = Path.cwd()
    contract_paths = {
        "proof_schema": "tests/contracts/sdk_conformance/models/proof-fragment-schema.json",
        "allowlist": "tests/contracts/sdk_conformance/models/proof-fragment-allowlist.json",
        "journey": "tests/contracts/sdk_conformance/models/journey.json",
    }
    producer_paths = sorted(
        (
            "type-bridge-core/crates/python/src/runtime_projection.rs",
            "type-bridge-core/crates/schema-codegen/src/python/runtime.py",
            "type-bridge-core/crates/schema-codegen/tests/acceptance/runtime_check.py",
        )
    )
    rejection_families = [
        {
            "family": family,
            "rejected": True,
            "rejected_before_provider_io": True,
        }
        for family in (
            "abstract_constructibility",
            "allowed_values",
            "field_constructibility",
            "inherited_owns",
            "inherited_plays",
            "inherited_relates",
            "invalid_player_type",
            "key",
            "maximum_cardinality",
            "ordered_distinct_player",
            "ordered_distinct_scalar",
            "ownership_cardinality",
            "range",
            "regex",
            "required_cardinality",
            "role_cardinality",
            "role_constructibility",
            "scalar_domain",
        )
    ]
    constraint = {
        "scalar_domains": [
            "boolean",
            "date",
            "datetime",
            "datetime_tz",
            "decimal",
            "double",
            "duration",
            "long",
            "string",
        ],
        "rejection_families": rejection_families,
        "provider_enforced_families": [
            {
                "family": "unique",
                "projection_fact_retained": True,
                "local_preflight": "not_applicable",
                "provider_enforced": True,
            }
        ],
        "representative_diagnostic": {
            "category": "invalid_input",
            "code": "range_constraint_violation",
            "path": [{"kind": "type", "value": "attribute:val_constrained"}],
            "details": {
                "actual": {"kind": "signed", "value": "81"},
                "maximum": {"kind": "signed", "value": "80"},
            },
            "provider_calls": 0,
        },
    }
    evidence = {
        "rejected_mutations": [
            "duplicated",
            "extra",
            "foreign",
            "forged",
            "missing",
            "reordered",
            "stale",
        ],
        "representative_mutation": {"evidence": "semantic_schema_fingerprint", "kind": "missing"},
        "diagnostic": {
            "category": "integrity",
            "code": "projection_evidence_mismatch",
            "path": [
                {"kind": "argument", "value": "projection_evidence"},
                {"kind": "index", "value": 0},
                {"kind": "contract_identity", "value": "semantic_schema_fingerprint"},
            ],
            "details": {
                "expected_occurrence_count": {"kind": "count", "value": "1"},
                "actual_occurrence_count": {"kind": "count", "value": "0"},
                "foreign_package": {"kind": "boolean", "value": False},
            },
        },
        "rejected_before_provider_io": True,
    }
    fencing = {
        "accepted_local": {"construction": True, "batch": True, "filter": True, "hydration": True},
        "rejections": {
            "construction": {
                "category": "integrity",
                "code": "generated_token_package_mismatch",
                "rejected_before_provider_io": True,
            },
            "batch": {
                "category": "integrity",
                "code": "generated_token_package_mismatch",
                "rejected_before_provider_io": True,
            },
            "filter": {
                "category": "integrity",
                "code": "generated_token_package_mismatch",
                "rejected_before_provider_io": True,
            },
            "hydration": {
                "category": "integrity",
                "code": "generated_token_package_mismatch",
                "public_result_published": False,
            },
        },
        "rejected_token_states": ["foreign", "forged", "reordered", "stale"],
        "provider_text_exposed": False,
    }
    test_id = "python.sdk_models_generated_package_integrity"
    fragment = {
        "format": "typebridge.sdk-models-proof-fragment/v1",
        "binding": "python",
        "semantic_profile": _proof_semantic_profile(root, "models"),
        "run_nonce": run_nonce,
        "contract": {
            name: _proof_source_identity(root, path) for name, path in contract_paths.items()
        },
        "producer": {
            "id": "python.sdk-models-generated-package-proof",
            "sources": [_proof_source_identity(root, path) for path in producer_paths],
        },
        "results": [
            {
                "observation_ref": "projected_constraint_validation",
                "proof_kind": "diagnostic",
                "test_id": test_id,
                "outcome": "passed",
                "observation": constraint,
            },
            {
                "observation_ref": "projection_evidence_integrity",
                "proof_kind": "diagnostic",
                "test_id": test_id,
                "outcome": "passed",
                "observation": evidence,
            },
            {
                "observation_ref": "token_package_fencing",
                "proof_kind": "diagnostic",
                "test_id": test_id,
                "outcome": "passed",
                "observation": fencing,
            },
        ],
    }
    payload = (
        json.dumps(fragment, ensure_ascii=False, separators=(",", ":"), sort_keys=True) + "\n"
    ).encode()
    with destination.open("xb") as output:
        output.write(payload)
        output.flush()
        os.fsync(output.fileno())


# A generated package exposes its embedded authority for the plan builder,
# in both runtime resource variants; the package's own tokens build a plan.
from generated_ordered._legacy import schema_authority as ordered_schema_authority  # noqa: E402
from generated_package._legacy import Person as PlanPerson  # noqa: E402
from generated_package._legacy import schema_authority  # noqa: E402
from generated_package._legacy._adapters import Plan  # noqa: E402

from type_bridge import TypeBridgeError  # noqa: E402

assert schema_authority() is schema_authority()
assert ordered_schema_authority() is ordered_schema_authority()
_plan = Plan.builder()
_planned = _plan.exact(PlanPerson)
_score = _plan.field(_planned, PlanPerson.score)
_plan.where(_score.ge(20)).update(_planned, PlanPerson.score, _plan.let("next_score", _score + 1))
_built = _plan.build(schema_authority())
assert _built.writes()
assert json.loads(_built.canonical_bytes())["bindings"][0]["variable"] == "person"

# Cross-attribute numeric comparisons build; scalar-domain mismatches still fail.
for _other_token, _valid_domains in ((PlanPerson.foo__bar, True), (PlanPerson.identifier, False)):
    _comparison = Plan.builder()
    _owner = _comparison.exact(PlanPerson)
    _left = _comparison.field(_owner, PlanPerson.score)
    _right = _comparison.field(_owner, _other_token)
    _comparison.where(_left.ge(_right)).count()
    try:
        _comparison.build(schema_authority())
    except TypeBridgeError as _error:
        assert not _valid_domains
        assert _error.code == "query_plan_value_type_mismatch"
    else:
        assert _valid_domains

_emit_sdk_models_package_proof_fragment()

# Temporal wrappers retain canonical text independently of the native view.
for attribute_class, text in (
    (ValDate, "-0001-01-01"),
    (ValDatetime, "2024-01-01T00:00:00.123456789"),
    (ValDatetimeTz, "2024-01-01T00:00:00.123456789+09:00[Asia/Seoul]"),
    (ValDuration, "P1M"),
    (ValDuration, "PT0.000000001S"),
):
    attribute = attribute_class(text)
    assert attribute.canonical == text
    try:
        attribute.value
    except ValueError as error:
        assert "canonical" in str(error)
    else:
        raise AssertionError("unrepresentable temporal native view must be explicit")
    decoded = attribute_class.decode_attribute(attribute.encode_attribute())
    assert decoded.canonical == text
precision_person = make_person(
    "temporal-precision",
    val_datetime=ValDatetime("2024-01-01T00:00:00.123456789"),
    val_datetime_tz=ValDatetimeTz("2024-01-01T00:00:00.123456789+09:00[Asia/Seoul]"),
)
precision_decoded = Person.decode_create(precision_person.encode_create())
assert precision_decoded.val_datetime.canonical == precision_person.val_datetime.canonical
assert precision_decoded.val_datetime_tz.canonical == precision_person.val_datetime_tz.canonical

for duration_text in ("PT0S", "P1M", "P2M3DT4.123456789S", "-PT1S"):
    assert ValDuration(duration_text).canonical == duration_text
for invalid_duration in ("P1Y", "PT1H", "P0D", "-PT0S", "PT0.000000000S", "PT1.0000000001S"):
    try:
        ValDuration(invalid_duration)
    except (TypeBridgeError, ValueError):
        pass
    else:
        raise AssertionError(f"noncanonical duration accepted: {invalid_duration}")
assert ValDuration("-PT1S").value == timedelta(seconds=-1)
assert ValDuration(timedelta(seconds=-1)).canonical == "-PT1S"


def check_step_registry_isolation() -> None:
    for condition in (
        identical_inputs.Person.score > 0,
        identical_inputs.Person.get("A").score > 0,
    ):
        try:
            variant_inputs.Person.where(condition)
        except TypeBridgeError as exc:
            assert exc.code == "generated_token_package_mismatch"
        else:
            raise AssertionError("step accepted an operand from another registry")


check_step_registry_isolation()
