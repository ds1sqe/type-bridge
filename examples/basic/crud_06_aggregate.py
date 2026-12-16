"""Count people and compute their mean age."""

import asyncio

from app_models import DirectConnectionPolicy, Person, connect_async, count, mean


async def main() -> None:
    policy = DirectConnectionPolicy("localhost:1729", "typebridge-examples")
    db = await connect_async(policy)
    try:
        people = Person.all()
        total, mean_age = await db.read(people.reduce(count(), mean(Person.age)))
        print("people:", total, "mean age:", mean_age.value if mean_age is not None else None)
    finally:
        await db.close()


if __name__ == "__main__":
    asyncio.run(main())
