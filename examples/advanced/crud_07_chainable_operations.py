"""Update matching adults and delete matching minors."""

from contextlib import closing

from app_models import DirectConnectionPolicy, Person, connect


def main() -> None:
    policy = DirectConnectionPolicy("localhost:1729", "typebridge-examples")
    with closing(connect(policy)) as db:
        adults = Person.where(Person.age >= 18)
        updated = db.write(adults.set(age=Person.age + 1))
        deleted = db.write(Person.where(Person.age < 18).delete())
        print("updated:", len(updated), "deleted:", len(deleted))


if __name__ == "__main__":
    main()
