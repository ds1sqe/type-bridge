"""Strict and runtime probes for the Python-only scalar function fixture."""

from typing import assert_type

from generated_package.models import Person
from input_models.models import Item, Sample, functions
from type_bridge_core import TypeBridgeError

from type_bridge import model_values as mv

item = Item.all()
assert_type(functions.increment(Item.stock), mv.Integer)
assert_type(functions.increment(item.stock), mv.Integer[mv.Many])
item.where(item.stock < functions.increment(1))

try:
    Person.where(functions.increment(1) > 0)
except TypeBridgeError as error:
    assert error.code == "generated_token_package_mismatch"
else:
    raise AssertionError("scalar function accepted a receiver from another registry")


def reject_function_operands() -> None:
    functions.increment("x")  # E: step_function_domain:reportCallIssue,reportArgumentType


try:
    Sample.where(functions.increment(Item.stock) > 0)
except TypeBridgeError as error:
    assert error.code == "step_class_field_owner_mismatch"
else:
    raise AssertionError("scalar function accepted a field from another model")
