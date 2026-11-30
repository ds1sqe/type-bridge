"""Comparing a field with None is rejected by where() in standard Pyright mode."""

from generated_package._legacy import Person
from generated_package._legacy._adapters import Database

query_session = Person.query(Database(address="localhost:1729", database="generated-query"))
person_var = query_session.exact(Person)
query_session.select(person_var).where(
    person_var.score == None  # noqa: E711  # E: absence_in_where:reportArgumentType
)
query_session.select(person_var).where(
    person_var.score != None  # noqa: E711  # E: presence_in_where:reportArgumentType
)
query_session.select(person_var).where(person_var.score.is_missing(), person_var.score.is_present())
