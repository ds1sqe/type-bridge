"""Generated constructors and reads preserve concrete model types."""

from typing import TYPE_CHECKING, assert_type

from app_models import DirectConnectionPolicy, Person, connect

if TYPE_CHECKING:
    db = connect(DirectConnectionPolicy("localhost:1729", "typebridge-examples"))
    assert_type(Person(person_id="ada", display_name="Ada", age=36), Person)
    assert_type(db.read(Person.get("ada")), Person | None)
    assert_type(db.read(Person.where(Person.age >= 18)), list[Person])
