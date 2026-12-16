from typing import assert_type

from generated_package import (
    Container,
    DirectConnectionPolicy,
    Event,
    Person,
    collect,
    connect,
    cross,
    plan,
    select,
)

db = connect(DirectConnectionPolicy(endpoint="localhost:1729", database="typed_query_example"))
# Model values build plans; nothing is sent until db.read fires one.
person = Person.all()
event = Event.where(Event.subject == person)
container = Container.where(Container.item == event)

assert_type(db.read(Person.all().one()), Person)
assert_type(db.read(Person.all().limit(20)), list[Person])
assert_type(db.read(select(person, event)), list[tuple[Person, Event]])

colleague = Person.all()
other_event = Event.where(Event.subject == colleague)
linked = Container.where(Container.item == event, Container.item == other_event)
assert_type(
    db.read(select(person, event, linked, other_event, colleague)),
    list[tuple[Person, Event, Container, Event, Person]],
)

# A binding that only connects the selected ones is matched by an earlier step.
assert_type(db.read(plan(linked, select(person, colleague))), list[tuple[Person, Person]])

adults = Person.where(
    Person.score >= 18,
    Person.identifier.starts_with("Al"),
    Person.identifier.contains("Research"),
    Person.identifier.ends_with("Labs"),
    Person.identifier.like(r"^A[[:alpha:]]+$"),
)

# Percent is literal input here; it has no SQL wildcard meaning.
literal_percent = Person.where(Person.identifier.contains("50%"))

# Two bindings nothing connects: cross makes the product explicit.
assert_type(
    db.read(cross(Person.all(), Container.all()).limit(20)),
    list[tuple[Person, Container]],
)

assert_type(
    db.read(Person.all().sort(Person.identifier).offset(0).limit(50)),
    list[Person],
)
assert_type(db.read(event.count()), int)
assert_type(db.read(event.exists()), bool)
assert_type(db.read(select(person, collect(event))), list[tuple[Person, list[Event]]])

# A page and its total on one snapshot.
ordered = Person.where(Person.identifier.starts_with("A")).sort(Person.identifier)
with db.read() as tx:
    page = tx.stage(ordered.offset(0).limit(50))
    total = tx.stage(Person.where(Person.identifier.starts_with("A")).count())
assert_type(page.result(), list[Person])
assert_type(total.result(), int)

# A plan fired alone opens and closes its own read transaction.
assert_type(db.read(Person.all().limit(10)), list[Person])

# A block stages plans in one read transaction, closed when the block exits.
with db.read() as tx:
    first_page = tx.stage(Person.all().sort(Person.identifier).limit(10))
    second_page = tx.stage(Person.all().sort(Person.identifier).offset(10).limit(10))
assert_type(first_page.result() + second_page.result(), list[Person])
