"""Comparing a field with None is refused in standard Pyright mode; presence is spelled."""

from generated_package import Person

Person.where(Person.score == None)  # noqa: E711  # E: absence_in_where:reportArgumentType
Person.where(Person.score != None)  # noqa: E711  # E: presence_in_where:reportArgumentType
Person.where(Person.score.absent(), Person.score.present())
