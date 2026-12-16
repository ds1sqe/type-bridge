"""Independent TypeQL controls for the synthetic scalar Item workloads."""

import json
import re

# Match the baseline emitter's measured indexed-IID query ceiling.
IID_ROWS = 64


def control(config, prefix, iids, players=()):
    axis, op, size = config["axis"], config["op"], config["size"]
    stored, width = config.get("stored", 1000), config.get("width", 3)
    label = "bundle" if axis == "roles" else f"edge-{size}" if axis == "nesting" else "item"
    match = f"match $e isa {label}; "
    statements: list[dict] = []
    if op in ("insert_one", "insert_many", "put_many"):
        text = "given $key: string, $stock: integer, $price: integer; "
        links = ""
        if axis == "roles":
            if len(players) != size or any(
                not re.fullmatch(r"0x(?:[0-9a-fA-F]{2})+", value) for value in players
            ):
                raise ValueError("role insert needs every explicit player IID")
            text += (
                "match "
                + " ".join(f"$p{i} isa item, iid {value};" for i, value in enumerate(players))
                + " "
            )
            links = ", links (" + ", ".join(f"member: $p{i}" for i in range(size)) + ")"
        text += (
            ("put " if op == "put_many" else "insert ")
            + f"$e isa {label}"
            + links
            + ", has item-id == $key, has stock == $stock, has price == $price"
        )
        text += "".join(f", has extra-{i} {i}" for i in range(width - 3))
        if axis == "values":
            text += "".join(f", has tag {i}" for i in range(size))
        text += "; "
        rows = [[prefix + str(i), 0, 5] for i in range(1 if op == "insert_one" else size)]
        statements = [dict(typeql=text, variables=["key", "stock", "price"], rows=rows, options={})]
    elif op in ("update_one", "update_many", "delete", "delete_many"):
        if not iids or any(not re.fullmatch(r"0x(?:[0-9a-fA-F]{2})+", iid) for iid in iids):
            raise ValueError("write control requires the actual input IIDs")
        statements = []
        for start in range(0, len(iids), IID_ROWS):
            branches = " or ".join(
                "{ $e iid " + iid + "; }" for iid in iids[start : start + IID_ROWS]
            )
            mutation = "delete $e;" if op in ("delete", "delete_many") else "update $e has price 7;"
            statements.append(
                dict(
                    typeql=f"match $e isa item; {branches}; {mutation}",
                    variables=[],
                    rows=[],
                    options={},
                )
            )
    elif op == "put_existing":
        statements = [
            dict(
                typeql="given $key: string, $stock: integer, $price: integer; put $e isa item, has item-id == $key; update $e has stock == $stock; $e has price == $price;",
                variables=["key", "stock", "price"],
                rows=[[f"seed-{i}", i, 7] for i in range(size)],
                options={},
            )
        ]
    else:
        if op == "fetch_by_key":
            match += '$e has item-id $key; $key == "seed-0"; '
        elif op == "get_by_iid":
            if len(iids) != 1 or not re.fullmatch(r"0x(?:[0-9a-fA-F]{2})+", iids[0]):
                raise ValueError("get control requires input IID")
            match += "$e iid " + iids[0] + "; "
        elif op not in ("all", "polymorphic"):
            if axis == "predicates":
                match += "$e has stock $stock; "
                if size >= 2:
                    match += "$e has price $price; "
                if size >= 5:
                    match += "$e has item-id $key; "
                match += (
                    " ".join(
                        [
                            "$stock >= 0;",
                            "$price >= 0;",
                            f"$stock < {stored};",
                            "$price < 10;",
                            '$key >= "seed-";',
                            '$key < "seed-z";',
                        ][:size]
                    )
                    + " "
                )
            else:
                match += f"$e has stock $stock; $stock >= {max(0, stored - size) if axis == 'result' else stored - 10}; "
        if op in ("count", "exists"):
            return [
                dict(
                    typeql=match + 'reduce $n = count; fetch {"n": $n};',
                    variables=[],
                    rows=[],
                    options={},
                )
            ]
        statements = [dict(typeql=match, variables=[], rows=[], options={})]
    chain = ""
    if axis == "nesting":
        for depth in range(size):
            parent = "$e" if depth == 0 else f"$node{depth - 1}"
            child = f"edge-{size - depth - 1}" if depth < size - 1 else "item"
            statements[0]["typeql"] += (
                f"{parent} links (member: $node{depth}); $node{depth} isa {child}; "
            )
        snapshots = ", ".join(
            f'"{depth}": {{"iid": iid($node{depth}), "attributes": {{$node{depth}.*}}}}'
            for depth in range(size)
        )
        chain = ', "_chain": {' + snapshots + "}"
    if op in ("delete", "delete_many"):
        return statements
    for statement in statements:
        kind = ""
        if axis == "polymorphism":
            statement["typeql"] += "match $e isa! $HandType; "
            kind = ', "_type": label($HandType)'
        statement["typeql"] += 'fetch {"_iid": iid($e), "attributes": {$e.*}' + kind + chain + "};"
    if axis == "roles":
        if op == "insert_one":
            match += "$e has item-id $key; $key == " + json.dumps(prefix + "0") + "; "
        statements.append(
            dict(
                typeql=match
                + '$e links (member: $player); fetch {"_root_iid": iid($e), "_player_iid": iid($player), "member": {$player.*}};',
                variables=[],
                rows=[],
                options={},
            )
        )
    return statements


def normalize(documents, config):
    if config["op"] in ("count", "exists"):
        if len(documents) != 1:
            raise ValueError("expected one aggregate document")
        count = documents[0]["n"]
        return bool(count) if config["op"] == "exists" else count
    result = []
    seen = set()

    def scalar(attributes, label):
        value = attributes[label]
        if isinstance(value, list):
            if len(value) != 1:
                raise ValueError("scalar control attribute has wrong cardinality")
            return value[0]
        return value

    def fields(attributes):
        return dict(
            key=scalar(attributes, "item-id"),
            stock=scalar(attributes, "stock"),
            price=scalar(attributes, "price"),
        )

    for document in documents:
        if "_root_iid" in document:
            continue
        iid = document["_iid"]
        if not re.fullmatch(r"0x(?:[0-9a-fA-F]{2})+", iid) or iid in seen:
            raise ValueError("invalid or duplicate returned IID")
        seen.add(iid)
        attributes = document["attributes"]

        row = fields(attributes)
        row["iid"] = iid
        row.update(
            {
                f"extra_{i}": scalar(attributes, f"extra-{i}")
                for i in range(config.get("width", 3) - 3)
            }
        )
        if config["axis"] == "polymorphism":
            row["kind"] = document["_type"]
        if config["axis"] == "roles":
            row["members"] = sorted(
                [
                    dict(**fields(child["member"]), iid=child["_player_iid"])
                    for child in documents
                    if child.get("_root_iid") == iid
                ],
                key=lambda value: value["key"],
            )
        if config["axis"] == "nesting":
            nested = None
            for depth in range(config["size"] - 1, -1, -1):
                child = fields(document["_chain"][str(depth)]["attributes"])
                child["iid"] = document["_chain"][str(depth)]["iid"]
                if nested is not None:
                    child["member"] = nested
                nested = child
            row["member"] = nested
        if config["axis"] == "values":
            values = attributes["tag"]
            row["tags"] = sorted(values if isinstance(values, list) else [values], key=json.dumps)
        result.append(row)
    if any(
        document.get("_root_iid") not in seen for document in documents if "_root_iid" in document
    ):
        raise ValueError("role control returned a player for an unselected root")
    return result
