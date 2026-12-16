"""Update a generated entity by key."""

from contextlib import closing

from app_models import DirectConnectionPolicy, Person, connect


def main() -> None:
    policy = DirectConnectionPolicy("localhost:1729", "typebridge-examples")
    with closing(connect(policy)) as db:
        for person in db.write(Person.get("ada").set(age=37)):
            print(person.age.value if person.age is not None else None)


if __name__ == "__main__":
    main()
