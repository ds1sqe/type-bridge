"""Select employees and their employment using a role comparison."""

import asyncio

from app_models import DirectConnectionPolicy, Employment, Person, connect_async, select


async def main() -> None:
    policy = DirectConnectionPolicy("localhost:1729", "typebridge-examples")
    db = await connect_async(policy)
    try:
        adults = Person.where(Person.age >= 18).sort(Person.person_id).limit(100)
        jobs = Employment.where(Employment.employee == adults)
        for person, job in await db.read(select(adults, jobs)):
            print(person.person_id.value, job.position.value)
    finally:
        await db.close()


if __name__ == "__main__":
    asyncio.run(main())
