import json
import os
import sys

import statements
from shop_models import DirectConnectionPolicy, OrderLine, connect, connect_proxy


def order_snapshot(order: OrderLine) -> dict[str, object]:
    return {
        "type": "order-line",
        "iid": str(order.iid),
        "deleted": order.deleted,
        "fields": {
            "order-id": order.order_id.value,
            "placed-at": order.placed_at.value.isoformat(),
            "quantity": order.quantity.value,
        },
        "roles": {
            name: str(player.iid)
            for name, player in (
                ("buyer", order.buyer),
                ("product", order.product),
                ("seller", order.seller),
            )
        },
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
    print(json.dumps(["models", [order_snapshot(order) for order in database.write(statement)]]))


if __name__ == "__main__":
    main()
