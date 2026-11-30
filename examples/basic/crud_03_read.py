"""Count people and read a person by key."""

from contextlib import closing

from app_models import DirectConnectionPolicy, Person, connect


def main() -> None:
    policy = DirectConnectionPolicy("localhost:1729", "typebridge-examples")
    with closing(connect(policy)) as db:
        people = Person.all()
        print("count:", db.read(people.count()))
        print("first:", db.read(people.sort(Person.person_id).first()))
        print("by key:", db.read(Person.get("ada")))


if __name__ == "__main__":
    main()
