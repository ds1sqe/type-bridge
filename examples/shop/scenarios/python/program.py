import json
import os
import sys

import statements
from shop_models import DirectConnectionPolicy, connect, connect_proxy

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
    packing = name == "takes_the_oldest_open_order"
    action = (
        statements.takes_the_oldest_open_order() if packing else getattr(statements, name)(buyer)
    )
    first, statement = (action[:-1], action[-1]) if isinstance(action, tuple) else ((), action)
    if route == "plans":
        print(
            json.dumps(
                [
                    plan.hex()
                    for step in (*first, statement)
                    for plan in step._program().plan_bytes()
                ]
            )
        )
        return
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
    racing = mode == ["race"]
    wait = racing
    try:
        while True:
            models = (
                race(database, first, statement, racing, wait)
                if racing or first
                else database.write(statement)
            )
            print(json.dumps(["models", [model_snapshot(model) for model in models]]), flush=True)
            if not (racing and packing and models):
                return
            wait = False
    except TypeBridgeError as error:
        if packing and racing and error.code == "internal_failure":
            print(json.dumps({"error": error.code}))
            return
        if racing and first and error.code == "query_model_exactly_one":
            print(json.dumps(["failure", {"code": error.code}]))
            return
        raise
    finally:
        if racing and route == "direct":
            debug.flush()


if __name__ == "__main__":
    main()
