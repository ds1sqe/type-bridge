"""Use a generated key for an idempotent put."""

from contextlib import closing

from app_models import DirectConnectionPolicy, Person, connect


def main() -> None:
    policy = DirectConnectionPolicy("localhost:1729", "typebridge-examples")
    with closing(connect(policy)) as db:
        ada = Person.put(person_id="ada", display_name="Ada Lovelace").one()
        first = db.write(ada)
        second = db.write(ada)
        print(first.iid, second.iid)


if __name__ == "__main__":
    main()
