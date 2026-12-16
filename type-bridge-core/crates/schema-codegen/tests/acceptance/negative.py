import type_bridge_core
from generated_package import models as inputs
from type_bridge_core import DynamicExpr

import type_bridge

DynamicExpr.iid("0xa1")  # E: dynamic_string_iid:reportArgumentType

type_bridge_core.typo_in_public_name  # E: native_module_typo:reportUnknownMemberType,reportAttributeAccessIssue
type_bridge.PlanBuilder  # E: root_plan_builder:reportUnknownMemberType,reportAttributeAccessIssue
type_bridge.TypeDB  # E: root_driver:reportUnknownMemberType,reportAttributeAccessIssue
type_bridge.Credentials  # E: root_credentials:reportUnknownMemberType,reportAttributeAccessIssue
type_bridge.TransactionType  # E: root_transaction_type:reportUnknownMemberType,reportAttributeAccessIssue
type_bridge.create_driver_options  # E: root_driver_options:reportUnknownMemberType,reportAttributeAccessIssue


def reject_model_inputs(person: inputs.Person, robot: inputs.Robot) -> None:
    inputs.Counter(counter_value="7")  # E: pydantic_wrong_scalar:reportArgumentType
    inputs.Counter()  # E: pydantic_missing_field:reportCallIssue
    inputs.Employment(employee=robot)  # E: pydantic_wrong_player:reportArgumentType
    inputs.Container(item=[robot])  # E: pydantic_wrong_list_element:reportArgumentType
    event = inputs.Event(subject=person)
    inputs.Container(item=event)  # E: scalar_for_sequence:reportArgumentType
    inputs.Employment(employee=[person])  # E: sequence_for_scalar:reportArgumentType
    reference = inputs.PersonRef(identifier="person-1")
    inputs.Employment(employee=reference)  # E: reference_as_complete:reportArgumentType
    inputs.Employment(employee=person, member=person)  # E: specialized_keyword:reportCallIssue
    inputs.Person(
        aliases="ab",  # E: bare_text_sequence:reportArgumentType
        identifier=3,  # E: raw_identifier:reportArgumentType
        score="3",  # E: raw_score:reportArgumentType
        val_bool="true",  # E: raw_val_bool:reportArgumentType
        val_constrained=20,
        val_date=3,  # E: raw_val_date:reportArgumentType
        val_datetime=3,  # E: raw_val_datetime:reportArgumentType
        val_datetime_tz=3,  # E: raw_val_datetime_tz:reportArgumentType
        val_decimal=3.5,  # E: raw_val_decimal:reportArgumentType
        val_double="3.5",  # E: raw_val_double:reportArgumentType
        val_duration=3,  # E: raw_val_duration:reportArgumentType
    )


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
