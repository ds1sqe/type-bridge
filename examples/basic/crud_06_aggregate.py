"""Aggregate through the generated immutable query facade."""

import asyncio

from app_models import Person, count, mean

from type_bridge import Database


async def main() -> None:
    db = Database(address="localhost:1729", database="typebridge-examples")
    db.connect()
    session = Person.query(db)
    person = session.exact(Person)
    age = person.field(Person.age)
    people, mean_age = await session.select(person).reduce(count(person), mean(age))
    print("people:", people, "mean age:", mean_age)


if __name__ == "__main__":
    asyncio.run(main())
