"""Strict and runtime probes for scalar-returning functions on step operands."""

from typing import assert_type

from generated_package import Person
from generated_package import functions as people
from input_models import Item, Sample, functions
from rv import Company, Employee, SpecialDeal
from rv import functions as sales
from type_bridge_core import TypeBridgeError

from type_bridge import model_values as mv

item = Item.all()
assert_type(functions.increment(Item.stock), mv.Integer)
assert_type(functions.increment(item.stock), mv.Many[mv.Integer])
item.where(item.stock < functions.increment(1))
one = Person.get("A")
many = Person.all()
assert_type(people.qualifying_score(one, 1), mv.Integer)
assert_type(people.qualifying_score(many, 1), mv.Many[mv.Integer])
assert_type(people.qualifying_score(one, many.score), mv.Many[mv.Integer])
assert_type(sales.seller_total(SpecialDeal.all(), Employee.get("E"), 1), mv.Many[mv.Integer])

try:
    Person.where(functions.increment(1) > 0)
except TypeBridgeError as error:
    assert error.code == "generated_token_package_mismatch"
else:
    raise AssertionError("scalar function accepted a receiver from another registry")


def reject_function_operands() -> None:
    total = sales.seller_total
    sale = SpecialDeal.all()
    loaded = Employee(code="E")
    functions.increment("x")  # E: step_function_domain:reportCallIssue,reportArgumentType
    people.qualifying_score(Item.get("A"), 1)  # E: wrong_model:reportCallIssue,reportArgumentType
    total(sale, Company.get("C"), 1)  # E: wrong_seller:reportCallIssue,reportArgumentType
    total(sale, loaded, 1)  # E: loaded_seller:reportCallIssue,reportArgumentType


try:
    Sample.where(functions.increment(Item.stock) > 0)
except TypeBridgeError as error:
    assert error.code == "step_class_field_owner_mismatch"
else:
    raise AssertionError("scalar function accepted a field from another model")
