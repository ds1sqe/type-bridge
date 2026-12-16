"""Filter people by age or a name prefix."""

from contextlib import closing

from app_models import DirectConnectionPolicy, Person, connect


def main() -> None:
    policy = DirectConnectionPolicy("localhost:1729", "typebridge-examples")
    with closing(connect(policy)) as db:
        adults = db.read(Person.where(Person.age >= 18))
        named_a = db.read(Person.where(Person.display_name.starts_with("A")))
        print("adults:", len(adults), "names starting A:", len(named_a))


if __name__ == "__main__":
    main()
