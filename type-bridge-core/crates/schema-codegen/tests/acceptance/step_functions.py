"""Strict and runtime probes for the Python-only scalar function fixture."""

from typing import assert_type

from generated_package.models import Person
from input_models.models import Item, Sample, functions
from type_bridge_core import TypeBridgeError

from type_bridge import steps

item = Item.all()
assert_type(functions.increment(Item.stock), steps.IntegerExpr[Item])
assert_type(functions.increment(item.stock), steps.IntegerExpr[object])
item.where(item.stock < functions.increment(1))

try:
    Person.where(functions.increment(1) > 0)
except TypeBridgeError as error:
    assert error.code == "generated_token_package_mismatch"
else:
    raise AssertionError("scalar function accepted a receiver from another registry")


def reject_function_operands() -> None:
    functions.increment("x")  # E: step_function_domain:reportArgumentType
    condition = functions.increment(Item.stock) > 0
    Sample.where(condition)  # E: step_function_receiver:reportArgumentType
