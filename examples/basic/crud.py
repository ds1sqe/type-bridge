"""Create entities and a relation, then read the matching people."""

from contextlib import closing

from app_models import Company, DirectConnectionPolicy, Employment, Person, connect


def main() -> None:
    policy = DirectConnectionPolicy("localhost:1729", "typebridge-examples")
    with closing(connect(policy)) as db:
        db.write(
            Person.put(
                person_id="ada", display_name="Ada Lovelace", age=36, aliases=["A. A. Lovelace"]
            )
        )
        db.write(
            Company.put(
                company_id="analytical-engines",
                display_name="Analytical Engines",
                industry=["computing"],
            )
        )
        db.write(
            Employment.insert(
                employee=Person.get("ada"),
                employer=Company.get("analytical-engines"),
                position="programmer",
                salary=100_000,
            )
        )
        for person in db.read(Person.where(Person.age >= 18)):
            print(person.person_id.value, person.display_name.value)


if __name__ == "__main__":
    main()
