import json
import os
import sys
from itertools import groupby

import statements
from shop_models import Account, Book, DirectConnectionPolicy, Drink, Store, connect, connect_proxy

from type_bridge import TypeBridgeError, debug
from type_bridge.model_values import Model
from type_bridge.steps import Plan, StepConnection

# One loss per competing commit. With at most 20 open orders, a 21st conflict has no winner.
MAX_ATTEMPTS = 21


def model_snapshot(model: Model) -> dict[str, object]:
    fields = {}
    roles = {}
    for name, (_, kind, identity) in model.__tb_step_members__.items():
        member = getattr(model, name)
        if kind == "role":
            roles[json.loads(identity)["label"]] = str(member.iid)
        else:
            fields[identity] = member.value.isoformat() if kind == "datetime" else member.value
    return {
        "type": json.loads(model.__type_id__)["label"],
        "iid": str(model.iid),
        "deleted": model.deleted,
        "fields": fields,
        "roles": roles,
    }


def print_inventory(rows: list[tuple[Store, Book | Drink | None, list[Account]]]) -> None:
    inventory = []
    for store, group in groupby(rows, key=lambda row: str(row[0].iid)):
        items = []
        for _, item, buyers in group:
            if item is None:
                if buyers:
                    raise ValueError("buyers without a product")
            else:
                items.append([model_snapshot(item), [str(buyer.iid) for buyer in buyers]])
        inventory.append([store, items])
    print(json.dumps(["inventory", inventory]))


def print_plans(steps: tuple[Plan[object], ...]) -> None:
    """Every plan the statements stage, in order, from the plan bytes accessor."""
    plans = [plan.hex() for step in steps for plan in step.plan_bytes()]
    print(json.dumps(["plans", plans]), flush=True)


def race[T](
    database: StepConnection,
    first: tuple[Plan[object], ...],
    statement: Plan[T],
    racing: bool,
    wait: bool,
) -> T:
    attempt = 0
    while True:
        attempt += 1
        try:
            with database.write() as tx:
                for step in first:
                    tx.stage(step)
                pending = tx.stage(statement)
                if wait and attempt == 1:
                    print("ready", flush=True)
                    if sys.stdin.readline() != "\n":
                        raise RuntimeError("race release missing")
            return pending.result()
        except TypeBridgeError as error:
            if (
                not racing
                or not (error.failure and error.failure.reason == "conflict" and error.retry_safe)
                or attempt == MAX_ATTEMPTS
            ):
                raise
            if os.environ.get("RUST_LOG"):
                debug.flush()
            print(f"conflict {error.failure.code} {attempt}", file=sys.stderr)


def main() -> None:
    name, buyer, route, *mode = sys.argv[1:]
    action = getattr(statements, name)(buyer)
    first, statement = (action[:-1], action[-1]) if isinstance(action, tuple) else ((), action)
    if route == "plans":
        # Offline: the plans alone, without a connection.
        print_plans((*first, statement))
        return
    if route not in ("direct", "proxy"):
        raise ValueError("Expected direct, proxy or plans")
    if route == "proxy":
        database = connect_proxy(os.environ["TYPE_BRIDGE_SDK_WRITES_PROXY_ENDPOINT"])
    else:
        database = connect(
            DirectConnectionPolicy(
                os.environ["TYPEDB_ADDRESS"],
                os.environ["TYPE_BRIDGE_SDK_WRITES_DIRECT_DATABASE"],
                os.environ["TYPEDB_USERNAME"],
                os.environ["TYPEDB_PASSWORD"],
                int(os.environ["TYPEDB_HTTP_PORT"]),
            )
        )
    racing = bool(mode)
    repeats = racing and mode[0] == "race-until-empty"
    refusal = mode[1] if len(mode) == 2 else None
    wait = racing
    try:
        if name == "what_the_stores_sell":
            print_inventory(database.read(statement))
            return
        while True:
            if racing or first:
                models = race(database, first, statement, racing, wait)
            else:
                models = database.write(statement)
            print(json.dumps(["models", [model_snapshot(model) for model in models]]), flush=True)
            if not (repeats and models):
                return
            wait = False
    except TypeBridgeError as error:
        if racing and error.code != refusal:
            raise
        print(json.dumps(["failure", {"code": error.code}]))
    finally:
        if racing and route == "direct":
            debug.flush()


if __name__ == "__main__":
    main()
