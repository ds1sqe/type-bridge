"""Stage two entity inserts in one transaction."""

from contextlib import closing

from app_models import DirectConnectionPolicy, Person, connect


def main() -> None:
    policy = DirectConnectionPolicy("localhost:1729", "typebridge-examples")
    with closing(connect(policy)) as db:
        with db.write() as tx:
            grace = tx.stage(
                Person.insert(person_id="grace", display_name="Grace Hopper", age=85).one()
            )
            alan = tx.stage(
                Person.insert(person_id="alan", display_name="Alan Turing", age=41).one()
            )
        print([grace.result().iid, alan.result().iid])


if __name__ == "__main__":
    main()
