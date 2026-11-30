"""One isolated scaling point; controlled by perf.harness.scaling over JSON lines."""

import argparse
import asyncio
import hashlib
import importlib
import json
import re
import runpy
import socket
import subprocess
import sys
import time
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from contextlib import nullcontext
from pathlib import Path
from typing import Any

loaders = runpy.run_path(str(Path(__file__).with_name("__init__.py")))
load_module, load_models = loaders["load_module"], loaders["load_models"]


def exchange(value):
    print(json.dumps(value), flush=True)
    response = sys.stdin.readline()
    if not response:
        raise RuntimeError("scaling controller disconnected")
    return json.loads(response)


class NodeWorkloadError(RuntimeError):
    def __init__(self, error):
        super().__init__(error.get("message", "Node SDK call failed"))
        self.sdk_error_type = error.get("name", "NodeWorkloadError")
        self.code = error.get("code")
        self.path = error.get("path")
        self.details = error.get("details")


class NodeClient:
    def __init__(self, script, config):
        self.process = subprocess.Popen(
            ["node", str(script), str(config)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        )

        assert self.process.stdin is not None and self.process.stdout is not None
        self.stdin, self.stdout = self.process.stdin, self.process.stdout

    def request(self, kind, **values):
        self.stdin.write(json.dumps({"kind": kind, **values}) + "\n")
        self.stdin.flush()
        line = self.stdout.readline()
        if not line:
            raise RuntimeError("Node workload exited; see stderr.log")
        return json.loads(line)

    def close(self):
        if self.process.poll() is None:
            self.stdin.write('{"kind":"close"}\n')
            self.stdin.flush()
            self.stdin.close()
            self.process.wait(timeout=5)
        elif not self.stdin.closed:
            self.stdin.close()
        self.stdout.close()


def delete_owned(driver, name):
    from typedb.common.exception import TypeDBDriverException
    from typedb.driver import TransactionOptions, TransactionType

    for attempt in range(30):
        if not driver.databases.contains(name):
            return
        with driver.transaction(
            name, TransactionType.READ, TransactionOptions(transaction_timeout_millis=3000)
        ):
            pass
        try:
            driver.databases.get(name).delete()
            return
        except TypeDBDriverException as error:
            if "[DBD2]" not in str(error) or attempt == 29:
                raise
            time.sleep(0.5)


def replace(value: Any, substitutions: dict[str, str]) -> Any:
    # IID permutations must be simultaneous, and a 100k-row batch must not
    # build a 100k-alternative regex for every cell or statement.
    other = [re.escape(key) for key in substitutions if not re.fullmatch(r"0x[0-9a-fA-F]+", key)]
    pattern = re.compile("|".join([r"0x[0-9a-fA-F]+", *other]))

    def visit(item):
        if isinstance(item, str):
            return pattern.sub(lambda match: substitutions.get(match[0], match[0]), item)
        if isinstance(item, list):
            return [visit(cell) for cell in item]
        if isinstance(item, dict):
            return {key: visit(cell) for key, cell in item.items()}
        return item

    return visit(value)


def oracle_scalar(attributes, label):
    value = attributes[label]
    if isinstance(value, list):
        if len(value) != 1:
            raise RuntimeError("raw oracle expected one value per scalar attribute")
        value = value[0]
    return value


def oracle_base_fields(documents):
    for document in documents:
        for label in ("stock", "price"):
            document[label] = oracle_scalar(document["attributes"], label)
    return documents


def oracle_extras(documents, width):
    for document in documents:
        attributes = document.pop("attributes")
        for number in range(width - 3):
            document[f"extra_{number}"] = oracle_scalar(attributes, f"extra-{number}")
    return documents


def oracle_tags(documents):
    for document in documents:
        values = document["attributes"]["tag"]
        document["tags"] = sorted(values if isinstance(values, list) else [values], key=json.dumps)
    return documents


def verify_returned_iids(rows, physical_iids):
    """Check each key's identity, then remove physical IDs for version pairing."""
    for row in rows:
        if row.pop("iid") != physical_iids[row["key"]]:
            raise RuntimeError("returned model IID belongs to a different stored key")
        if "members" in row:
            verify_returned_iids(row["members"], physical_iids)
        if "member" in row:
            verify_returned_iids([row["member"]], physical_iids)


def verify_return_order(rows, input_keys):
    if [row["key"] for row in rows] != input_keys:
        raise RuntimeError("returned snapshots differ from batch input order")


def bind(query):
    # Preserve captured Given column order.
    concept = importlib.import_module("typedb.driver").TypeDB.Concept
    variables = query["variables"]
    if not variables:
        return None
    if any(len(row) != len(variables) for row in query["rows"]):
        raise ValueError("Given row width differs from captured header")
    converters = {
        str: concept.new_string,
        int: concept.new_integer,
        bool: concept.new_boolean,
        float: concept.new_double,
    }
    rows = [
        [converters[type(value)](value) if value is not None else None for value in row]
        for row in query["rows"]
    ]
    return concept.given_rows(variables, rows)


def without_proxy_guard(queries):
    """Drop only diagnostic/gate reads; retain every write and hydration query."""
    return [
        query
        for query in queries
        if not (
            "key_guard_iid" in query["variables"]
            or (
                {"ordinal", "iid"}.issubset(query["variables"])
                and "$actual" in query["typeql"]
                and "$matched" in query["typeql"]
            )
            or (
                re.search(r"\$key_value\d+\s*!=\s*\$\w+", query["typeql"])
                and "limit 1" in query["typeql"]
                and "fetch" not in query["typeql"]
                and not re.search(r"\b(insert|put|update|delete)\b", query["typeql"])
            )
        )
    ]


def legacy_atomic_batch(connection, model, operation, rows):
    """2.3.3's database-bound batch methods otherwise commit once per row."""
    with connection.transaction("write") as transaction:
        return getattr(model.manager(transaction), operation)(rows)


def drain(tx, query, given=None, documents=None):
    from typedb.driver import QueryOptions

    if given is None and query["variables"]:
        given = bind(query)
    answer = tx.query(
        query["typeql"], QueryOptions(**query.get("options", {})), given_rows=given
    ).resolve()
    if answer.is_concept_documents():
        values = list(answer.as_concept_documents())
        if documents is not None:
            documents.extend(values)
        return len(values)
    if answer.is_concept_rows():
        return len(list(answer.as_concept_rows()))
    return 0


def start_proxy(config, directory, authority_bytes):
    requested = config["proxy_port"]
    candidates = (
        [requested] + [port for port in range(41730, 41740) if port != requested]
        if 41730 <= requested < 41740
        else [requested]
    )
    for port in candidates:
        probe = socket.socket()
        try:
            probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            probe.bind(("127.0.0.1", port))
            config["proxy_port"] = port
            break
        except OSError:
            continue
        finally:
            probe.close()
    else:
        raise RuntimeError(f"no available owned proxy port in {candidates}")
    (directory / "config.json").write_text(json.dumps(config, indent=2))
    address, name = config["address"], config["database"]
    authority = directory / "schema-authority.json"
    authority.write_bytes(authority_bytes)
    server_config = directory / "server.toml"
    server_config.write_text(f'''[server]
host = "127.0.0.1"
port = {config["proxy_port"]}
[typedb]
address = "{address}"
database = "{name}"
username = "admin"
password = "password"
http_port = {config["http_port"]}
tls = false
[logging]
level = "warn"
format = "text"
[staged]
enabled = true
schema_authority_file = "{authority}"
authority_mode = "query_only"
allow_unauthenticated_staged_writes = true
''')
    server_log = (directory / "server.log").open("w")
    server = subprocess.Popen(
        [config["server_binary"], "--config", str(server_config)],
        stdout=server_log,
        stderr=server_log,
    )
    endpoint = f"http://127.0.0.1:{config['proxy_port']}"
    try:
        for attempt in range(100):
            if server.poll() is not None:
                raise RuntimeError("proxy server exited; see server.log")
            try:
                with urllib.request.urlopen(endpoint + "/health", timeout=0.1):
                    break
            except (urllib.error.URLError, TimeoutError):
                time.sleep(0.1)
        else:
            raise RuntimeError("proxy server did not become healthy")
    except BaseException:
        if server.poll() is None:
            server.terminate()
            server.wait(timeout=5)
        server_log.close()
        raise
    exchange({"phase": "seeded", "proxy_port": config["proxy_port"]})
    return server, server_log, endpoint


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config", type=Path, required=True)
    args = parser.parse_args()
    config = json.loads(args.config.read_text())
    m = load_models(Path(config["models"]) / "release_models", "release_models", config["version"])
    from typedb.driver import (
        Credentials,
        DriverOptions,
        DriverTlsConfig,
        TransactionType,
        TypeDB,
    )

    from type_bridge import Database

    name = config["database"]
    address = config["address"]
    axis, size = config["axis"], config["size"]
    model = (
        m.Bundle if axis == "roles" else getattr(m, f"Edge{size}") if axis == "nesting" else m.Item
    )
    root_label = "bundle" if axis == "roles" else f"edge-{size}" if axis == "nesting" else "item"
    seed_prefix = (
        "group-seed-" if axis == "roles" else f"edge-{size}-seed-" if axis == "nesting" else "seed-"
    )
    players = []
    db = Database(database=name, address=address, http_port=config["http_port"])
    db.connect()
    driver = TypeDB.driver(
        address, Credentials("admin", "password"), DriverOptions(DriverTlsConfig.disabled())
    )
    manager = model.manager(db)
    query_connection = db
    width = config.get("width", 3)
    loop = asyncio.new_event_loop() if axis in ("polymorphism", "nesting") else None

    def item(key, stock=0):
        values = dict(item_id=m.ItemId(key), stock=m.Stock(stock), price=m.Price(5))
        for number in range(width - 3):
            values[f"extra_{number}"] = getattr(m, f"Extra{number}")(number)
        if axis == "values":
            values["tag"] = [m.Tag(number) for number in range(size)]
        if axis == "roles":
            values["member"] = players
        return model(**values)

    def raw_seed(count):
        with driver.transaction(name, TransactionType.WRITE) as tx:
            item_count = max(count, size) if axis == "roles" else count
            for start in range(0, item_count, 1000):
                variables = ["key", "stock"]
                text = "given $key: string, $stock: integer; insert $e isa item, has item-id == $key, has stock == $stock, has price 5"
                for number in range(width - 3):
                    text += f", has extra-{number} {number}"
                if axis == "values":
                    text += "".join(f", has tag {number}" for number in range(size))
                text += ";"
                rows = [[f"seed-{n}", n] for n in range(start, min(item_count, start + 1000))]
                if axis == "polymorphism":
                    for kind in range(size):
                        selected_rows = [row for row in rows if row[1] % size == kind]
                        if selected_rows:
                            drain(
                                tx,
                                dict(
                                    typeql=text.replace("isa item,", f"isa variant-{kind},"),
                                    variables=variables,
                                    rows=selected_rows,
                                ),
                            )
                else:
                    drain(tx, dict(typeql=text, variables=variables, rows=rows))
            if axis == "roles":
                text = "given $key: string, $stock: integer; match "
                text += " ".join(
                    f'$p{number} isa item, has item-id "seed-{number}";' for number in range(size)
                )
                links = ", ".join(f"member: $p{number}" for number in range(size))
                text += f" insert $g isa bundle, links ({links}), has item-id == $key, has stock == $stock, has price 5;"
                drain(
                    tx,
                    dict(
                        typeql=text,
                        variables=["key", "stock"],
                        rows=[[f"group-seed-{number}", number] for number in range(count)],
                    ),
                )
            if axis == "nesting":
                for level in range(1, size + 1):
                    parent = "item" if level == 1 else f"edge-{level - 1}"
                    previous_prefix = "seed-" if level == 1 else f"edge-{level - 1}-seed-"
                    text = f"given $key: string, $parent_key: string, $stock: integer; match $parent isa {parent}, has item-id == $parent_key; insert $e isa edge-{level}, links (member: $parent), has item-id == $key, has stock == $stock, has price 5;"
                    drain(
                        tx,
                        dict(
                            typeql=text,
                            variables=["key", "parent_key", "stock"],
                            rows=[
                                [f"edge-{level}-seed-{n}", previous_prefix + str(n), n]
                                for n in range(count)
                            ],
                        ),
                    )
            tx.commit()

    op, size = config["op"], config["size"]
    seeded = config.get("stored", 1000)
    write = op in (
        "insert_one",
        "insert_many",
        "put_many",
        "put_existing",
        "update_many",
        "update_one",
        "delete_many",
        "delete",
    )
    template = previous = None
    samples, raw_samples, counts = [], [], []
    hand_samples, hand_statements = [], []
    guard_off_samples = []
    latency_samples = []
    node = None
    server = None
    server_log = None
    pool = ThreadPoolExecutor(max_workers=size) if op in ("mixed", "writers") else None
    clients = []
    endpoint = None
    rows = []
    predicted = []
    iid = None
    raw_count = 0

    def node_call(kind, **values) -> Any:
        assert node is not None
        response = node.request(kind, **values)
        if "error" in response:
            raise NodeWorkloadError(response["error"])
        return response

    def verify_point(result, prefix, *, transaction=None, returned_override=None):
        expected: list[dict[str, Any]]
        nested_models = {}
        if op in ("mixed", "writers"):
            selected = f'$key like "^{prefix}.*$";'
            expected = [
                dict(key=prefix + f"{client}-{step}", stock=0, price=5)
                for client in range(size)
                for step in (range(8) if op == "writers" else (0, 4))
            ]
        elif op in ("insert_one", "insert_many", "put_many", "delete", "delete_many"):
            selected = f'$key like "^{prefix}.*$";'
            expected = (
                []
                if op in ("delete", "delete_many")
                else [
                    dict(key=prefix + str(n), stock=0, price=5)
                    for n in range(1 if op == "insert_one" else size)
                ]
            )
        elif op in ("fetch_by_key", "get_by_iid"):
            selected = '$key == "seed-0";'
            expected = [dict(key="seed-0", stock=0, price=5)]
        else:
            lower, upper = 0, seeded
            if op in ("update_many", "update_one", "put_existing"):
                upper = 1 if op == "update_one" else size
            elif op not in ("all", "polymorphic") and axis != "predicates":
                lower = max(0, seeded - size) if axis == "result" else seeded - 10
            selected = f"$stock >= {lower}; $stock < {upper};"
            expected = [
                dict(
                    key=seed_prefix + str(n),
                    stock=n,
                    price=7 if op in ("update_many", "update_one", "put_existing") else 5,
                )
                for n in range(lower, upper)
            ]
        for value in expected:
            value.update({f"extra_{n}": n for n in range(width - 3)})
            if axis == "polymorphism":
                value["kind"] = f"variant-{value['stock'] % size}"
        match = (
            f"match $e isa {root_label}, has item-id $key, has stock $stock, has price $price; "
            + selected
        )
        if axis == "polymorphism":
            match += "$e isa! $ConcreteType; "
        # Fetch attributes without a wide join: planning 150 has-patterns can
        # exhaust the point budget before the first timed SDK sample.
        key_selected_write = op in ("insert_one", "insert_many", "put_many", "mixed", "writers")
        attribute_map = width > 3 or axis == "values" or key_selected_write
        extra_fields = ', "attributes": { $e.* }' if attribute_map else ""
        if axis == "polymorphism":
            extra_fields += ', "kind": label($ConcreteType)'
        fetch = (
            ' fetch {"key": $key, "stock": $stock, "price": $price, "_iid": iid($e)'
            + extra_fields
            + "};"
        )
        if key_selected_write:
            # Read all stored values through the map without redundant scalar joins.
            match = f"match $e isa {root_label}, has item-id $key; " + selected
            if axis == "polymorphism":
                match += "$e isa! $ConcreteType; "
            fetch = ' fetch {"key": $key, "_iid": iid($e)' + extra_fields + "};"
        if op in ("delete", "delete_many"):
            # No row may remain: avoid joining unused attributes of the stored table.
            absence = "$key == " + json.dumps(prefix + "0") + ";" if op == "delete" else selected
            match = f"match $e isa {root_label}, has item-id $key; " + absence
            fetch = ' fetch {"key": $key, "_iid": iid($e)};'
        with (
            driver.transaction(name, TransactionType.READ)
            if transaction is None
            else nullcontext(transaction)
        ) as tx:
            total = list(
                tx.query(f'match $e isa {root_label}; reduce $n = count; fetch {{"n": $n}};')
                .resolve()
                .as_concept_documents()
            )[0]["n"]
            additions = (
                len(expected)
                if op in ("insert_one", "insert_many", "put_many", "mixed", "writers")
                else 0
            )
            if total != seeded + additions:
                raise RuntimeError("independent raw root count differs after the operation")
            found = list(tx.query(match + fetch).resolve().as_concept_documents())
            physical_iids = {row["key"]: row.pop("_iid") for row in found}
            if axis in ("roles", "nesting"):
                identities = list(
                    tx.query('match $e has item-id $key; fetch {"key": $key, "iid": iid($e)};')
                    .resolve()
                    .as_concept_documents()
                )
                physical_iids.update({row["key"]: row["iid"] for row in identities})
            if key_selected_write:
                found = oracle_base_fields(found)
            if axis == "values":
                found = oracle_tags(found)
            if attribute_map:
                found = oracle_extras(found, width)
            if axis == "roles":
                edge = '$e links (member: $player); $player has item-id $player_key, has stock $player_stock, has price $player_price; fetch {"key": $key, "value": {"key": $player_key, "stock": $player_stock, "price": $player_price}};'
                extra = list(tx.query(match + edge).resolve().as_concept_documents())
                for row in found:
                    row["members"] = sorted(
                        [edge["value"] for edge in extra if edge["key"] == row["key"]],
                        key=lambda value: json.dumps(value, sort_keys=True),
                    )
            if axis in ("values", "roles"):
                field = "tags" if axis == "values" else "members"
                wanted = (
                    list(range(size))
                    if axis == "values"
                    else [dict(key=f"seed-{n}", stock=n, price=5) for n in range(size)]
                )
                for row in expected:
                    row[field] = sorted(wanted, key=lambda value: json.dumps(value, sort_keys=True))
            if axis == "nesting":
                chain, payload = match, ""
                for depth in range(1, size + 1):
                    parent = "$e" if depth == 1 else f"$node{depth - 1}"
                    chain += f" {parent} links (member: $node{depth}); $node{depth} has item-id $key{depth}, has stock $stock{depth}, has price $price{depth};"
                for depth in range(size, 0, -1):
                    child = ', "member": ' + payload if payload else ""
                    payload = f'{{"key": $key{depth}, "stock": $stock{depth}, "price": $price{depth}{child}}}'
                extra = list(
                    tx.query(chain + ' fetch {"key": $key, "value": ' + payload + "};")
                    .resolve()
                    .as_concept_documents()
                )
                by_key = {row["key"]: row["value"] for row in extra}
                for row in found:
                    row["member"] = by_key[row["key"]]
                for row in expected:
                    nested: dict[str, Any] = dict(
                        key=f"seed-{row['stock']}", stock=row["stock"], price=5
                    )
                    for level in range(1, size):
                        nested = dict(
                            key=f"edge-{level}-seed-{row['stock']}",
                            stock=row["stock"],
                            price=5,
                            member=nested,
                        )
                    row["member"] = nested

        def canonical(values):
            return sorted(values, key=lambda value: value["key"])

        if canonical(found) != canonical(expected):
            raise RuntimeError("independent raw stored-state oracle differs")
        if op not in ("delete", "delete_many"):
            if returned_override is not None:
                returned = returned_override
            elif node is not None:
                returned = result["normalized"]
            elif op in ("count", "exists"):
                returned = result
            else:
                values = (
                    result["inserted"]
                    if op in ("mixed", "writers")
                    else result.items
                    if hasattr(result, "items")
                    else result
                    if isinstance(result, list)
                    else [result]
                )
                if axis == "nesting":
                    nested_models = {str(value.iid): value for row in values for value in row}
                    values = [row[0] for row in values]
                returned_rows: list[dict[str, Any]] = [
                    dict(
                        key=row.item_id.value,
                        iid=str(row.iid),
                        stock=row.stock.value,
                        price=row.price.value,
                        **{
                            f"extra_{n}": getattr(row, f"extra_{n}").value for n in range(width - 3)
                        },
                    )
                    for row in values
                ]
                returned = returned_rows
                for normalized, row in zip(returned_rows, values, strict=True):
                    if axis == "polymorphism":
                        kinds = [
                            f"variant-{n}"
                            for n in range(size)
                            if type(row) is getattr(m, f"Variant{n}")
                        ]
                        if len(kinds) != 1:
                            raise RuntimeError("polymorphic read lost its concrete generated class")
                        normalized["kind"] = kinds[0]
                    elif axis == "values":
                        normalized["tags"] = sorted(
                            [tag.value for tag in row.tag], key=lambda value: json.dumps(value)
                        )
                    elif axis == "roles":
                        normalized["members"] = sorted(
                            [
                                dict(
                                    key=player.item_id.value,
                                    iid=str(player.iid),
                                    stock=player.stock.value,
                                    price=player.price.value,
                                )
                                for player in row.member
                            ],
                            key=lambda value: value["key"],
                        )
                    elif axis == "nesting":

                        def nested_value(value, depth):
                            value = nested_models[str(value.iid)]
                            result: dict[str, Any] = dict(
                                key=value.item_id.value,
                                iid=str(value.iid),
                                stock=value.stock.value,
                                price=value.price.value,
                            )
                            if depth:
                                result["member"] = nested_value(value.member, depth - 1)
                            return result

                        normalized["member"] = nested_value(row.member, size - 1)
            if op == "count":
                assert returned == len(expected)
            elif op == "exists":
                assert bool(returned) == bool(expected)
            else:
                if config.get("order_check") and returned_override is None and write:
                    if node is not None:
                        assert isinstance(result, dict)
                        input_keys = result["inputKeys"]
                    else:
                        input_keys = [row.item_id.value for row in rows]
                    verify_return_order(returned, input_keys)
                if (
                    config.get("cleanup_check")
                    and returned_override is None
                    and node is None
                    and op in ("insert_one", "insert_many", "put_many")
                ):
                    verify_returned_iids(
                        [{"key": row.item_id.value, "iid": str(row.iid)} for row in rows],
                        physical_iids,
                    )
                verify_returned_iids(returned, physical_iids)
                if canonical(returned) != canonical(expected):
                    raise RuntimeError("returned model values differ from independent raw oracle")
        return {
            "status": "equal",
            "rows": len(found),
            "root_count": total,
            "sha256": hashlib.sha256(
                json.dumps({"rows": canonical(found), "root_count": total}, sort_keys=True).encode()
            ).hexdigest(),
        }

    try:
        existing = driver.databases.contains(name)
        if existing and not config.get("reuse_database"):
            raise RuntimeError(f"refusing to reuse existing database {name}")
        if not existing:
            driver.databases.create(name)
            with driver.transaction(name, TransactionType.SCHEMA) as tx:
                drain(tx, dict(typeql=config["schema"], variables=[], rows=[]))
                tx.commit()
            raw_seed(seeded)
        exchange({"phase": "seeded", "stored": seeded})
        if config.get("mode") == "proxy":
            server, server_log, endpoint = start_proxy(
                config,
                args.config.parent,
                importlib.import_module("release_models._authority").SCHEMA_AUTHORITY_BYTES,
            )
            if config.get("sdk") != "node":
                query_connection = m.connect_proxy(endpoint)
                manager = model.manager(query_connection)
        if axis == "roles" and config.get("sdk") != "node":
            players = m.Item.manager(query_connection).filter(stock__lt=size).all()
            assert len(players) == size
        if op in ("mixed", "writers") and config.get("sdk") != "node":
            for _ in range(size):
                if config.get("mode") == "proxy":
                    assert endpoint is not None
                    client = m.connect_proxy(endpoint)
                else:
                    client = Database(database=name, address=address, http_port=config["http_port"])
                    client.connect()
                clients.append(client)
        if config.get("sdk") == "node":
            node = NodeClient(Path(__file__).parents[1] / "node/scaling.mjs", args.config)
            assert node.request("ready") == {"ready": True}
        if op in ("update_many", "update_one") and node is None:
            count = 1 if op == "update_one" else size
            rows = manager.filter(stock__lt=count).all()
            assert len(rows) == count
            for row in rows:
                row.price = m.Price(7)
        iterations, warmup = config["samples"], config["warmup"]
        index = 0
        while index < warmup + iterations + 1:
            exchange({"ready": index})
            exchange({"phase": "prepare"})
            prefix = f"point-{index:05d}-"
            if config.get("shared_fixture") and op in ("delete", "delete_many"):
                # A timed-out peer can leave a prior iteration's transient row.
                with driver.transaction(name, TransactionType.WRITE) as tx:
                    drain(
                        tx,
                        dict(
                            typeql=f'match $e isa {root_label}, has item-id $key; $key >= "point-"; $key < "point."; delete $e;',
                            variables=[],
                            rows=[],
                        ),
                    )
                    tx.commit()
            # Delete targets are raw-seeded before loading public SDK snapshots.
            if op in ("delete", "delete_many"):
                target_count = 1 if op == "delete" else size
                text = "given $key: string; insert $e isa item, has item-id == $key, has stock 0, has price 5"
                text += (
                    "".join(f", has extra-{number} {number}" for number in range(width - 3)) + ";"
                )
                with driver.transaction(name, TransactionType.WRITE) as tx:
                    for begin in range(0, target_count, 1000):
                        drain(
                            tx,
                            dict(
                                typeql=text,
                                variables=["key"],
                                rows=[
                                    [prefix + str(n)]
                                    for n in range(begin, min(begin + 1000, target_count))
                                ],
                            ),
                        )
                    tx.commit()
            substitutions = {"prefix": prefix}
            if node is not None:
                substitutions = node_call("prepare", index=index)

                def call() -> Any:
                    return node_call("call", verify=index == 0)

            elif op in ("mixed", "writers"):

                def mixed_client(client_index):
                    selected = m.Item.manager(clients[client_index])
                    inserted, latencies = [], []
                    for step in range(8):
                        started_call = time.perf_counter_ns()
                        if op == "writers" or step % 4 == 0:
                            row = item(prefix + f"{client_index}-{step}")
                            result = selected.insert(row)
                            inserted.append(result.items[0] if hasattr(result, "items") else result)
                        else:
                            found = selected.filter(item_id=m.ItemId("seed-0")).first()
                            assert found is not None and found.stock.value == 0
                        latencies.append(time.perf_counter_ns() - started_call)
                    return inserted, latencies

                def call() -> Any:
                    assert pool is not None
                    results = list(pool.map(mixed_client, range(size)))
                    return {
                        "inserted": [row for rows, _ in results for row in rows],
                        "latencies": [latency for _, latencies in results for latency in latencies],
                    }

            elif op == "put_existing":
                rows = [item(f"seed-{n}", n) for n in range(size)]
                for row in rows:
                    row.price = m.Price(7)

                def call() -> Any:
                    return manager.put_many(rows)
            elif op in ("insert_one", "insert_many", "put_many"):
                rows = [item(prefix + str(n)) for n in range(1 if op == "insert_one" else size)]
                call = (
                    (lambda: manager.insert(rows[0]))
                    if op == "insert_one"
                    else lambda: getattr(manager, op)(rows)
                )
            elif op in ("delete_many", "delete"):
                target_count = 1 if op == "delete" else size
                loaded = (
                    manager.filter(item_id=m.ItemId(prefix + "0")).all()
                    if op == "delete"
                    else manager.filter(item_id__startswith=m.ItemId(prefix)).all()
                )
                assert len(loaded) == target_count
                by_key = {row.item_id.value: row for row in loaded}
                rows = [by_key[prefix + str(n)] for n in range(target_count)]
                substitutions.update({f"iid-{n}": str(row.iid) for n, row in enumerate(rows)})
                if op == "delete":

                    def call() -> Any:
                        return manager.delete(rows[0])
                else:

                    def call() -> Any:
                        if config["version"] == "2.3.3":
                            return legacy_atomic_batch(db, model, "delete_many", rows)
                        return manager.delete_many(rows)
            elif op == "update_many":

                def call() -> Any:
                    if config["version"] == "2.3.3":
                        return legacy_atomic_batch(db, model, "update_many", rows)
                    return manager.update_many(rows)
            elif op == "update_one":

                def call() -> Any:
                    return manager.update(rows[0])
            elif op == "get_by_iid":
                if index == 0:
                    iid = manager.filter(item_id=m.ItemId("seed-0")).first().iid

                def call() -> Any:
                    return manager.get_by_iid(iid)

            elif op in ("polymorphic", "nested"):
                session = m.Item.query(query_connection)
                # Head selects with select(); 2.3.3 named the entry query().
                select = getattr(session, "query" if config["version"] == "2.3.3" else "select")
                if op == "polymorphic":
                    root = session.subtypes(m.Item)
                    query = select(root)
                    sort = (root.field(m.Item.item_id).asc(),)
                else:
                    models = [getattr(m, f"Edge{level}") for level in range(size, 0, -1)] + [m.Item]
                    roots = [session.exact(model) for model in models]
                    root = roots[0]
                    links = [
                        getattr(
                            roots[index].role(models[index].member),
                            "connects" if config["version"] == "2.3.3" else "links",
                        )(roots[index + 1])
                        for index in range(size)
                    ]
                    field = root.field(models[0].stock)
                    query = select(*roots).where(
                        *links,
                        getattr(field, "gte" if config["version"] == "2.3.3" else "ge")(
                            m.Stock(seeded - 10)
                        ),
                    )
                    sort = (root.field(models[0].item_id).asc(),)

                def call() -> Any:
                    ordering = {"order_by" if config["version"] == "2.3.3" else "sort": sort}
                    assert loop is not None
                    return loop.run_until_complete(query.rows(limit=seeded + 1, **ordering))

            elif op == "fetch_by_key":

                def call() -> Any:
                    return manager.filter(item_id=m.ItemId("seed-0")).first()
            elif op in ("filter", "all", "count", "exists", "nested"):
                bound = max(0, seeded - size) if config["axis"] == "result" else seeded - 10
                if op == "all":
                    call = manager.all
                else:
                    filters = {"stock__gte": bound}
                    if config["axis"] == "predicates":
                        filters = {
                            "stock__gte": 0,
                            "price__gte": 0,
                            "stock__lt": seeded,
                            "price__lt": 10,
                            "item_id__gte": "seed-",
                            "item_id__lt": "seed-z",
                        }
                        filters = dict(list(filters.items())[:size])
                    selected = manager.filter(**filters)
                    call = getattr(selected, "all" if op in ("filter", "nested") else op)
            else:
                raise ValueError(f"unsupported operation {op}")

            exchange({"phase": "raw_replay"})
            raw_elapsed = None
            guard_off_elapsed = None
            if template is not None:
                assert previous is not None
                changes = {
                    previous[key]: value
                    for key, value in substitutions.items()
                    if previous[key] != value
                }
                predicted = replace(template, changes)
                prepared = [(query, bind(query)) for query in predicted]
                guard_control = (
                    config.get("mode") == "proxy"
                    and op in ("update_one", "update_many")
                    and len(predicted) > 1
                )
                control_queries = without_proxy_guard(predicted) if guard_control else []
                control_ids = {id(query) for query in control_queries}
                guarded_documents = []
                if op in ("mixed", "writers"):

                    def raw_client(prepared_query):
                        statement, given = prepared_query
                        kind = (
                            TransactionType.WRITE
                            if "insert " in statement["typeql"]
                            else TransactionType.READ
                        )
                        with driver.transaction(name, kind) as tx:
                            return drain(tx, statement, given)

                    started = time.perf_counter_ns()
                    assert pool is not None
                    raw_count = sum(pool.map(raw_client, prepared))
                    raw_elapsed = time.perf_counter_ns() - started
                else:
                    tx = driver.transaction(
                        name, TransactionType.WRITE if write else TransactionType.READ
                    )
                    try:
                        started = time.perf_counter_ns()
                        raw_count = sum(
                            drain(
                                tx,
                                query,
                                given,
                                guarded_documents
                                if guard_control and id(query) in control_ids
                                else None,
                            )
                            for query, given in prepared
                        )
                        raw_elapsed = time.perf_counter_ns() - started
                    finally:
                        # Roll back outside the timer so the SDK sees the same rows.
                        tx.close()
                if guard_control and control_queries and len(control_queries) < len(predicted):
                    control = [(query, bind(query)) for query in control_queries]
                    unguarded_documents = []
                    with driver.transaction(name, TransactionType.WRITE) as tx:
                        started = time.perf_counter_ns()
                        for query, given in control:
                            drain(tx, query, given, unguarded_documents)
                        guard_off_elapsed = time.perf_counter_ns() - started
                    if sorted(
                        json.dumps(row, sort_keys=True) for row in guarded_documents
                    ) != sorted(json.dumps(row, sort_keys=True) for row in unguarded_documents):
                        raise RuntimeError("guard-off raw control changed hydrated answers")
            hand_elapsed = None
            if config.get("hand_control"):
                handwritten = load_module(Path(__file__).with_name("handwritten.py"))
                control, normalize = handwritten.control, handwritten.normalize

                input_iids = [
                    value for key, value in substitutions.items() if key.startswith("iid-")
                ]
                if node is None and op in ("update_one", "update_many"):
                    input_iids = [str(row.iid) for row in rows]
                elif node is None and op == "get_by_iid":
                    input_iids = [str(iid)]
                player_iids = (
                    [str(player.iid) for player in players]
                    if node is None
                    else [
                        value for key, value in substitutions.items() if key.startswith("player-")
                    ]
                )
                hand_statements = control(config, prefix, input_iids, player_iids)
                exchange({"phase": "hand_control"})
                if index == 0:
                    with driver.transaction(
                        name, TransactionType.WRITE if write else TransactionType.READ
                    ) as tx:
                        documents = []
                        for statement in hand_statements:
                            drain(tx, statement, documents=documents)
                        proof = verify_point(
                            None,
                            prefix,
                            transaction=tx,
                            returned_override=normalize(documents, config),
                        )
                    exchange({"hand_equivalence": proof})
                prepared_hand = [(statement, bind(statement)) for statement in hand_statements]
                with driver.transaction(
                    name, TransactionType.WRITE if write else TransactionType.READ
                ) as tx:
                    started = time.perf_counter_ns()
                    for statement, given in prepared_hand:
                        drain(tx, statement, given)
                    hand_elapsed = time.perf_counter_ns() - started
            exchange({"phase": "sdk"})
            started = time.perf_counter_ns()
            result = call()
            elapsed = time.perf_counter_ns() - started
            capture = result["capture"] if node is not None else [started, time.perf_counter_ns()]
            if node is not None:
                elapsed = result["elapsed_ns"]
            actual = exchange({"capture": capture})
            if not actual:
                raise RuntimeError("no emitted TypeDB statements captured")
            if template is not None:
                if op in ("mixed", "writers"):
                    matches = sorted(
                        json.dumps(query, sort_keys=True) for query in actual
                    ) == sorted(json.dumps(query, sort_keys=True) for query in predicted)
                else:
                    matches = actual == predicted
                if not matches:
                    raise RuntimeError("raw replay differs from emitted statements")
            template, previous = actual, substitutions
            if index == 0:
                exchange({"observed_sdk_ns": elapsed})
                exchange({"phase": "oracle"})
                exchange({"equivalence": verify_point(result, prefix)})
            if elapsed > 30_000_000_000:
                iterations = min(iterations, 5)
            if index > warmup:
                samples.append(elapsed)
                raw_samples.append(raw_elapsed)
                if hand_elapsed is not None:
                    hand_samples.append(hand_elapsed)
                counts.append(len(actual))
                if guard_off_elapsed is not None:
                    guard_off_samples.append(guard_off_elapsed)
                if op in ("mixed", "writers"):
                    latency_samples.extend(result["latencies"])
                exchange(
                    {
                        "sample": len(samples),
                        "elapsed_ns": elapsed,
                        "raw_query_ns": raw_elapsed,
                        "hand_query_ns": hand_elapsed,
                        "statements": len(actual),
                    }
                )
            if op in ("insert_one", "insert_many", "put_many", "mixed", "writers"):
                exchange({"phase": "cleanup"})
                inserted = (
                    result.get("cleanupIids")
                    if node is not None
                    else [
                        str(row.iid)
                        for row in (result["inserted"] if op in ("mixed", "writers") else rows)
                    ]
                )
                if not inserted or any(
                    not re.fullmatch(r"0x[0-9a-fA-F]+", iid) for iid in inserted
                ):
                    raise RuntimeError("insert cleanup requires returned attached IIDs")
                with driver.transaction(name, TransactionType.WRITE) as tx:
                    for start in range(0, len(inserted), 128):
                        branches = " or ".join(
                            "{ $e iid " + iid + "; }" for iid in inserted[start : start + 128]
                        )
                        drain(
                            tx,
                            {
                                "typeql": f"match $e isa {root_label}; "
                                + branches
                                + "; delete $e;",
                                "variables": [],
                                "rows": [],
                            },
                        )
                    tx.commit()
            if op in ("update_one", "update_many", "put_existing"):
                exchange({"phase": "restore"})
                upper = 1 if op == "update_one" else size
                with driver.transaction(name, TransactionType.WRITE) as tx:
                    drain(
                        tx,
                        dict(
                            typeql=f"match $e isa {root_label}, has stock $stock; $stock < {upper}; update $e has price 5;",
                            variables=[],
                            rows=[],
                        ),
                    )
                    tx.commit()
            if config.get("cleanup_check") and (write or op in ("mixed", "writers")):
                with driver.transaction(name, TransactionType.READ) as tx:
                    remaining = list(
                        tx.query(
                            f'match $e isa {root_label}; reduce $n = count; fetch {{"n": $n}};'
                        )
                        .resolve()
                        .as_concept_documents()
                    )[0]["n"]
                if remaining != seeded:
                    raise RuntimeError("write cleanup did not restore the baseline row count")
            index += 1
        print(
            json.dumps(
                {
                    "result": {
                        "samples": samples,
                        "raw_query_samples": raw_samples,
                        "hand_query_samples": hand_samples,
                        "hand_statements": hand_statements,
                        "statement_counts": counts,
                        "statements": template,
                        "stored": seeded,
                        "raw_answers": raw_count,
                        "raw_guard_off_query_samples": guard_off_samples,
                        "raw_guard_control_equivalent": bool(guard_off_samples),
                        "operation_latency_samples": latency_samples,
                        "operations_per_sample": 8 * size if op in ("mixed", "writers") else 1,
                        "raw_timer": "concurrent raw driver transactions, writes rolled back"
                        if op in ("mixed", "writers")
                        else "query/drain only; pre-opened transaction; rollback outside timer",
                    }
                }
            ),
            flush=True,
        )
    except Exception as error:
        print(
            json.dumps(
                {
                    "error_type": getattr(error, "sdk_error_type", type(error).__name__),
                    "code": getattr(error, "code", None),
                    "path": getattr(error, "path", None),
                    "details": getattr(error, "details", None),
                }
            ),
            file=sys.stderr,
        )
        raise
    finally:
        if node is not None:
            node.close()
        db.close()
        if loop is not None:
            loop.close()
        if pool is not None:
            pool.shutdown(wait=True)
        for client in clients:
            close = getattr(client, "close", None)
            if close is not None:
                close()
        if server is not None:
            server.terminate()
            server.wait(timeout=5)
            assert server_log is not None
            server_log.close()
        if not config.get("keep_database"):
            delete_owned(driver, name)
        driver.close()


if __name__ == "__main__":
    main()
