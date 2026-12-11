from collections.abc import Callable
from datetime import UTC, date, datetime, timedelta
from decimal import Decimal

import type_bridge_core
from generated_package import models as inputs
from generated_package._legacy import (
    Actor,
    BoundVar,
    Container,
    Employment,
    Event,
    EventRef,
    FooBar,
    FunctionCall,
    Identifier,
    Membership,
    Person,
    PersonRef,
    ProjectedManagerComparison,
    ProjectedModelManager,
    Robot,
    RobotId,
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
    count,
    mean,
    qualifying_score,
    sum_,
)
from generated_package._legacy._adapters import Database
from generated_package._legacy._adapters import Transaction as StagedTransaction
from type_bridge_core import DynamicExpr

import type_bridge
from type_bridge import Iid


def person(identifier: Identifier) -> Person:
    return Person(
        identifier=identifier,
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


type PersonRoleBinding = (
    BoundVar[Actor] | BoundVar[Person] | SubtypeBoundVar[Actor] | SubtypeBoundVar[Person]
)


def accepts_employment_role(
    role: RoleToken[Employment, Person, PersonRoleBinding],
) -> None:
    del role


Event()  # E: missing_event_subject:reportCallIssue
Employment()  # E: missing_required:reportCallIssue
Employment(
    employee=PersonRef(  # E: reference_as_complete:reportArgumentType
        Iid("0xa1"), identifier=Identifier("person-1")
    )
)
Employment(
    employee=person(Identifier("person-1")),
    member=person(Identifier("person-2")),  # E: specialized_keyword:reportCallIssue
)
accepts_employment_role(Membership.member)  # E: wrong_owner:reportArgumentType
Container(item=EventRef(Iid("0xe1")))  # E: scalar_for_sequence:reportArgumentType
Employment(
    employee=[  # E: sequence_for_scalar:reportArgumentType
        person(Identifier("person-1"))
    ]
)
person(7)  # E: wrong_scalar:reportArgumentType

person_manager = Person.manager(Database(address="localhost:1729", database="generated-manager"))
person_manager.add_hook(0)  # E: hook:reportUnknownMemberType,reportAttributeAccessIssue
person_manager.remove_hook(0)  # E: hook:reportUnknownMemberType,reportAttributeAccessIssue
person_manager.update_with = None  # E: removed_update_with:reportAttributeAccessIssue
person_manager.where(
    Robot.robot_id,  # E: wrong_manager_field_owner:reportArgumentType
    ProjectedManagerComparison.EQ,
    RobotId(7),
)
person_manager.where(
    Person.score,  # E: wrong_manager_field_value:reportArgumentType
    ProjectedManagerComparison.EQ,
    Identifier("wrong"),
)


def requires_mutating_manager(value: ProjectedModelManager[Person]) -> None:
    del value


requires_mutating_manager(
    person_manager.where()  # E: canonical_filter_has_no_mutations:reportArgumentType
)

query_session = Person.query(Database(address="localhost:1729", database="generated-query"))
person_var = query_session.exact(Person)
person_var.field(Person.score).asc(missing="first")  # E: removed_missing_order:reportCallIssue
employment_var = query_session.exact(Employment)
exact_robot_var = query_session.exact(Robot)
subtype_robot_var = query_session.subtypes(Robot)
query_session.reachable(
    exact_robot_var,
    person_var,
    Event,
    Event.subject,  # E: unrelated_reachable_player:reportArgumentType
    Event.subject,
    min_depth=0,
    max_depth=3,
)
person_var.field(Employment.employee)  # E: wrong_query_owner:reportArgumentType
# fmt: off
person_var.field(Person.score).ge(Identifier("wrong"))  # E: wrong_query_value:reportCallIssue,reportArgumentType
# fmt: on
employment_var.role(Employment.employee).links(
    query_session.exact(Event)  # E: wrong_query_player:reportArgumentType
)
query_session.exact(Event).role(Event.subject).links(
    exact_robot_var  # E: unrelated_exact_query_player:reportArgumentType
)
query_session.exact(Event).role(Event.subject).links(
    subtype_robot_var  # E: unrelated_subtype_root:reportArgumentType
)
query_session.select(  # E: too_many_query_slots:reportCallIssue
    person_var,
    person_var,
    person_var,
    person_var,
    person_var,
    person_var,
    person_var,
    person_var,
    person_var,
    person_var,
    person_var,
    person_var,
    person_var,
    person_var,
    person_var,
    person_var,
    person_var,
)
mean(person_var.field(Person.identifier))  # E: non_numeric_aggregate:reportArgumentType


def wrong_function_call_domain(call: FunctionCall[bool]) -> None:
    qualifying_score(
        query_session,
        person_var,
        call,  # E: wrong_function_call_domain:reportArgumentType
    )


query_session.select(person_var).reduce()  # E: empty_aggregate:reportCallIssue
query_session.select(person_var).reduce(  # E: too_many_aggregate_terms:reportCallIssue
    count(person_var),
    count(person_var),
    count(person_var),
    count(person_var),
    count(person_var),
    count(person_var),
    count(person_var),
    count(person_var),
    count(person_var),
    count(person_var),
    count(person_var),
    count(person_var),
    count(person_var),
    count(person_var),
    count(person_var),
    count(person_var),
    count(person_var),
)


async def terminal_shapes_are_static() -> None:
    people = query_session.select(person_var)
    wrong_total: tuple[str] = await people.reduce(  # E: wrong_aggregate_value:reportAssignmentType
        sum_(person_var.score)
    )
    people.sort(exact_robot_var.robot_id.asc())  # E: foreign_sort_binding:reportArgumentType
    query_session.select(person_var, employment_var).sort(
        exact_robot_var.robot_id.asc()  # E: foreign_sort_binding_tuple:reportArgumentType
    )
    pair = query_session.select(person_var, employment_var)
    pair.reduce(count(person_var))  # E: one_root:reportAttributeAccessIssue,reportUnknownMemberType
    await people.first(sort=())  # E: first_takes_no_order:reportCallIssue
    del wrong_total


async def staged_pending_requires_resolution(tx: StagedTransaction) -> None:
    session = Person.query(tx)
    root = session.exact(Person)
    pending = await session.select(root).one()
    direct: Person = pending  # E: staged_pending_is_not_model:reportAssignmentType
    _ = direct
    # fmt: off
    session.select(root).where(
        root.field(Person.score).eq(pending)  # E: staged_pending_is_not_scalar:reportArgumentType,reportCallIssue,reportUnknownArgumentType
    )
    # fmt: on


person_var.iid("0x1")  # E: string_iid:reportArgumentType
person_var.iid_in(["0x1"])  # E: string_iid_list:reportArgumentType

PersonRef("0xa1", identifier=Identifier("person-1"))  # E: reference_string_iid:reportArgumentType
person_manager.get_by_iid("0xa1")  # E: manager_string_iid:reportArgumentType


def accepts_string_delete(delete: Callable[[str], None]) -> None:
    del delete


accepts_string_delete(person_manager.delete)  # E: delete_string_iid:reportArgumentType
person(Identifier("person-1")).attach_runtime_iid("0xa1")  # E: attach_string_iid:reportArgumentType

person_manager.filter(iid="0xa1")  # E: keyword_string_iid:reportArgumentType
person_manager.filter(iid__in=["0xa1"])  # E: keyword_string_iids:reportArgumentType
person_manager.filter(_iid="0xa1")  # E: keyword_alias_string_iid:reportArgumentType
person_manager.filter(iid__eq="0xa1")  # E: keyword_eq_string_iid:reportArgumentType
person_manager.filter(_iid__eq="0xa1")  # E: keyword_alias_eq_string_iid:reportArgumentType
person_manager.filter(_iid__in=["0xa1"])  # E: keyword_alias_string_iids:reportArgumentType

DynamicExpr.iid("0xa1")  # E: dynamic_string_iid:reportArgumentType

type_bridge_core.typo_in_public_name  # E: native_module_typo:reportUnknownMemberType,reportAttributeAccessIssue
type_bridge.PlanBuilder  # E: root_plan_builder:reportUnknownMemberType,reportAttributeAccessIssue
type_bridge.TypeDB  # E: root_driver:reportUnknownMemberType,reportAttributeAccessIssue
type_bridge.Credentials  # E: root_credentials:reportUnknownMemberType,reportAttributeAccessIssue
employment_var.role(Employment.employee).links(
    query_session.exact(Robot)  # E: inline_wrong_role:reportArgumentType
)
type_bridge.TransactionType  # E: root_transaction_type:reportUnknownMemberType,reportAttributeAccessIssue
type_bridge.create_driver_options  # E: root_driver_options:reportUnknownMemberType,reportAttributeAccessIssue
ProjectedManagerComparison.GTE  # E: retired_manager_comparison:reportUnknownMemberType,reportAttributeAccessIssue
ProjectedManagerComparison.LTE  # E: retired_manager_le_comparison:reportUnknownMemberType,reportAttributeAccessIssue

Person.val_bool.__lt__  # E: boolean_dunder_lt:reportUnknownMemberType,reportAttributeAccessIssue


Person(
    aliases="ab",  # E: bare_text_sequence:reportArgumentType
    identifier=3,  # E: raw_identifier:reportArgumentType
    score="3",  # E: raw_score:reportArgumentType
    foo__bar=FooBar(7),
    val_bool="true",  # E: raw_val_bool:reportArgumentType
    val_constrained=ValConstrained(20),
    val_date=3,  # E: raw_val_date:reportArgumentType
    val_datetime=3,  # E: raw_val_datetime:reportArgumentType
    val_datetime_tz=3,  # E: raw_val_datetime_tz:reportArgumentType
    val_decimal=3,  # E: raw_val_decimal:reportArgumentType
    val_double="3.5",  # E: raw_val_double:reportArgumentType
    val_duration=3,  # E: raw_val_duration:reportArgumentType
)


def reject_abstract_and_null() -> None:
    query_session.exact(Actor)  # E: abstract_exact:reportArgumentType
    _ = person_var.score == None  # noqa: E711  # E: absence_uses_is_missing:reportDeprecated
    _ = person_var.score != None  # noqa: E711  # E: presence_uses_is_present:reportDeprecated
    query_session.select(person_var).where(
        person_var.score == None  # noqa: E711  # E: absence_in_where:reportDeprecated,reportArgumentType
    )


def reject_model_inputs(robot: inputs.Robot) -> None:
    inputs.Counter(counter_value="7")  # E: pydantic_wrong_scalar:reportArgumentType
    inputs.Counter()  # E: pydantic_missing_field:reportCallIssue
    inputs.Employment(employee=robot)  # E: pydantic_wrong_player:reportArgumentType
    inputs.Container(item=[robot])  # E: pydantic_wrong_list_element:reportArgumentType


def reject_step_operands() -> None:
    c, r, p, e = inputs.Counter, inputs.Robot, inputs.Person, inputs.Employment
    c.where(c.counter_value > "x")  # E: step_value:reportOperatorIssue,reportUnknownArgumentType
    e.where(e.employee == r.all())  # E: step_role_player:reportArgumentType
    # A robot is an actor but plays no employee, so TypeDB refuses to write
    # an actor binding as one (INF4); a condition may match it (positive.py).
    e.insert(employee=inputs.Actor.all())  # E: step_abstract_role_player:reportArgumentType
    p.get(42)  # E: step_wrong_key:reportArgumentType
    inputs.Actor.exact()  # E: step_abstract_exact:reportUnknownMemberType,reportAttributeAccessIssue
    d = p.val_duration
    p.where(d < d)  # E: step_duration:reportOperatorIssue,reportUnknownArgumentType
    stamp, zone = p.val_datetime, p.val_datetime_tz
    p.where(stamp < zone)  # E: step_temporal_domain:reportOperatorIssue,reportUnknownArgumentType
    p.all().is_(r)  # E: step_unrelated_type:reportArgumentType
