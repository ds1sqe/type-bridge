"""Strict and runtime probes for scalar-returning functions on step operands."""

from typing import assert_type

from generated_package import Identifier, Nickname, Person, select
from generated_package import functions as people
from input_models import Item, Sample, functions
from rv import Company, Employee, SpecialDeal
from rv import functions as sales
from type_bridge_core import TypeBridgeError

from type_bridge import model_values as mv
from type_bridge.steps import StepConnection

item = Item.all()
assert_type(functions.increment(Item.stock), mv.Scalar[mv.Integer, None])
assert_type(functions.increment(item.stock), mv.Scalar[mv.Integer, None])
item.where(item.stock < functions.increment(1))
one = Person.get("A")
many = Person.all()
assert_type(people.qualifying_score(one, 1), mv.Scalar[mv.Integer, None])
assert_type(people.qualifying_score(many, 1), mv.Scalar[mv.Integer, None])
assert_type(people.qualifying_score(one, many.score), mv.Scalar[mv.Integer, None])
assert_type(
    sales.seller_total(SpecialDeal.all(), Employee.get("E"), 1), mv.Scalar[mv.Integer, None]
)


def selected_values(db: StepConnection) -> None:
    score = people.qualifying_score(many, 100)
    assert_type(db.read(select(one.nickname)), list[tuple[Nickname | None]])
    assert_type(db.read(select(score)), list[tuple[mv.Integer | None]])
    assert_type(db.read(select(score + 1)), list[tuple[mv.Integer | None]])
    assert_type(db.read(select(many.nickname.length())), list[tuple[mv.Integer | None]])
    rows = db.read(select(many, many.identifier, many.nickname, score))
    assert_type(rows, list[tuple[Person, Identifier, Nickname | None, mv.Integer | None]])
    for _, identifier, nick, value in rows:
        identifier.value.upper()
        if nick is not None:
            nick.value.upper()
        if value is not None:
            print(value.value + 1)
        nick.value.upper()  # E: unchecked_optional_field:reportOptionalMemberAccess
        print(value.value + 1)  # E: unchecked_function:reportOptionalMemberAccess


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
    functions.increment("x")  # E: step_function_domain:reportArgumentType
    people.qualifying_score(Item.get("A"), 1)  # E: wrong_model:reportArgumentType
    total(sale, Company.get("C"), 1)  # E: wrong_seller:reportArgumentType
    total(sale, loaded, 1)  # E: loaded_seller:reportArgumentType


try:
    Sample.where(functions.increment(Item.stock) > 0)
except TypeBridgeError as error:
    assert error.code == "step_class_field_owner_mismatch"
else:
    raise AssertionError("scalar function accepted a field from another model")
