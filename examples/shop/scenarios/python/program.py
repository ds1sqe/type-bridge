import json
import os
import sys

import statements
from shop_models import DirectConnectionPolicy, connect, connect_proxy

from type_bridge.model_values import Model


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


def main() -> None:
    name, buyer, route = sys.argv[1:]
    statement = getattr(statements, name)(buyer)
    if route == "plans":
        print(json.dumps([plan.hex() for plan in statement._program().plan_bytes()]))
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
    print(json.dumps(["models", [model_snapshot(model) for model in database.write(statement)]]))


if __name__ == "__main__":
    main()
