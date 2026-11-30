"""Delete a person by key."""

from contextlib import closing

from app_models import DirectConnectionPolicy, Person, connect


def main() -> None:
    policy = DirectConnectionPolicy("localhost:1729", "typebridge-examples")
    with closing(connect(policy)) as db:
        deleted = db.write(Person.get("alan").delete())
        print("deleted:", deleted)


if __name__ == "__main__":
    main()
