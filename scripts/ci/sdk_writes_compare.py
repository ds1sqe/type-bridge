#!/usr/bin/env python3
"""Compare the four `writes` reports of one staged program.

Every binding runs the same program (`tests/contracts/sdk_conformance/writes`):
its plans must have the expected canonical bytes, and, on a live run, the
same answers directly and over the proxy, with the same proxy commits and
provider state the fixture observed.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from bisect import insort
from collections import Counter
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
from sdk_conformance_common import (  # noqa: E402
    MAX_JSON_BYTES,
    ContractError,
    LoadedJson,
    _exact_object,
    _load_json,
    canonical_json_bytes,
)
from sdk_profile_matrix import require_server_profile, shared_value  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
SUITE = "tests/contracts/sdk_conformance/writes"
BINDINGS = ("python", "node", "rust", "c")
TRANSPORTS = ("direct", "proxy")
# Timing-dependent faults were caught in at least 40% of measured rounds.
# At that rate, the probability of missing one in 14 rounds is 0.6**14 < 0.001.
RACE_ROUNDS = 14
# One loss per competing commit. With at most 20 open orders, a 21st conflict has no winner.
MAX_ATTEMPTS = 21
REPORT_FORMAT = "typebridge.sdk-writes-report/v1"
SUMMARY_FORMAT = "typebridge.sdk-writes-comparison/v1"
REPORT_KEYS = {"format", "binding", "program", "semantic_profile", "plans", "results", "observed"}
OBSERVED_KEYS = {"proxy_commits", "direct_state", "proxy_state"}


def writes_profile(suite: str, *, root: Path = ROOT) -> str:
    document = "scenarios.json" if suite == "scenarios" else "program.json"
    return _load_json(root / SUITE / suite / document, suite).value["semantic_profile"]


def load_program(name: str = "purchase", *, root: Path = ROOT) -> tuple[Any, Any]:
    """The program's step layout and its expected bytes, answers and state."""

    directory = root / SUITE / name
    program = _load_json(directory / "program.json", f"{name} program").value
    expected = _load_json(directory / "expected.json", f"{name} expected results").value
    if program.get("program") != name or expected.get("program") != name:
        raise ContractError("invalid_program", f"{name} contract names another program")
    steps = {step["name"]: step["plans"] for step in program["steps"]}
    # A step's `rolled_back` plans are staged and rolled back before its
    # `plans`: they have bytes but no answers.
    built = {
        plan for step in program["steps"] for plan in (*step.get("rolled_back", ()), *step["plans"])
    }
    if set(expected["plans"]) != built:
        raise ContractError("invalid_program", f"{name} expected plans differ from its steps")
    if {step: set(answers) for step, answers in expected["results"].items()} != {
        step: set(plans) for step, plans in steps.items()
    }:
        raise ContractError("invalid_program", f"{name} expected answers differ from its steps")
    return program, expected


def _compare(label: str, actual: Any, expected: Any, code: str) -> None:
    if actual != expected:
        raise ContractError(code, f"{label} is {actual!r}, expected {expected!r}")


def _validate(report: LoadedJson, expected: Any, *, live: bool, root: Path = ROOT) -> str:
    keys = (
        REPORT_KEYS
        | ({"server_version"} if live else set())
        | ({"read_back"} if "read_back" in expected else set())
        | ({"explanation"} if expected["program"] == "purchase" else set())
    )
    value = _exact_object(report.value, keys, f"{report.path.name}")
    binding = value["binding"]
    if binding not in BINDINGS:
        raise ContractError("unknown_binding", f"{report.path.name} names binding {binding!r}")
    _compare(f"{binding} report format", value["format"], REPORT_FORMAT, "invalid_report_format")
    _compare(f"{binding} program", value["program"], expected["program"], "program_mismatch")
    _compare(
        f"{binding} semantic profile",
        value["semantic_profile"],
        expected["semantic_profile"],
        "semantic_profile_mismatch",
    )
    if expected["program"] == "purchase":
        profile = value["semantic_profile"].replace("/", "-")
        fixture = root / f"tests/contracts/plan/explain/purchase-sdk.{profile}.json"
        explanation = _load_json(fixture, "purchase explanation").value
        _compare(
            f"{binding} explanation", value["explanation"], explanation, "explanation_mismatch"
        )
    plans = _exact_object(value["plans"], set(expected["plans"]), f"{binding} plans")
    for name, encoded in expected["plans"].items():
        _compare(f"{binding} plan {name} bytes", plans[name], encoded, "plan_bytes_mismatch")
    results = _exact_object(
        value["results"], set(TRANSPORTS) if live else set(), f"{binding} results"
    )
    for transport in sorted(results):
        steps = _exact_object(
            results[transport], set(expected["results"]), f"{binding} {transport} results"
        )
        for step, answers in expected["results"].items():
            _compare(f"{binding} {transport} {step}", steps[step], answers, "answer_mismatch")
    if "read_back" in expected:
        snapshots = _exact_object(
            value["read_back"], set(TRANSPORTS) if live else set(), f"{binding} read_back"
        )
        for transport, snapshot in snapshots.items():
            _compare(
                f"{binding} {transport} read_back",
                snapshot,
                expected["read_back"],
                "read_back_mismatch",
            )
    if not live:
        _compare(f"{binding} observed", value["observed"], None, "unexpected_observation")
        return binding
    require_server_profile(value["semantic_profile"], value["server_version"], error=ContractError)
    observed = _exact_object(value["observed"], OBSERVED_KEYS, f"{binding} observed")
    _compare(
        f"{binding} proxy commits",
        observed["proxy_commits"],
        expected["proxy_commits"],
        "proxy_commits_mismatch",
    )
    for transport in TRANSPORTS:
        _compare(
            f"{binding} {transport} state",
            observed[f"{transport}_state"],
            expected["state"],
            "state_mismatch",
        )
    return binding


def load_scenarios(*, root: Path = ROOT) -> tuple[dict[str, Any], dict[str, Any]]:
    directory = root / SUITE / "scenarios"
    stories = _load_json(directory / "scenarios.json", "shop scenarios").value["scenarios"]
    for story in stories.values():
        if "setup_from" in story:
            setup = stories[story["setup_from"]]
            story.update(cast=setup["cast"], givens=setup["givens"])
    plans = _load_json(directory / "expected.json", "shop plans").value
    if set(plans) - set(stories):
        raise ContractError("unknown_scenario", "a recorded plan has no shop story")
    for name, actors in plans.items():
        _exact_object(actors, set(stories[name]["cast"]), f"{name} recordings")
    return stories, plans


def race_refusal(story: dict, route: str) -> str | None:
    if route == "proxy" and "proxy_stop_code" in story:
        return story["proxy_stop_code"]
    return story["answer"].get("refusal")


def race_cast(cast: list[str], number: int) -> list[tuple[str, str]]:
    return [
        (BINDINGS[(number - 1 + index) % len(BINDINGS)], buyer) for index, buyer in enumerate(cast)
    ]


def named_answer(answer: Any, keys: dict[str, str]) -> Any:
    """Resolve only IIDs returned by the SDK against the fixture’s raw reads of this database."""
    if (
        not isinstance(answer, list)
        or len(answer) != 2
        or answer[0] != "models"
        or not isinstance(answer[1], list)
    ):
        return answer
    try:
        models = []
        for model in answer[1]:
            if not isinstance(model, dict) or "key" in model:
                raise ValueError("expected a model with an IID")
            named = model.copy()
            iid = named.pop("iid")
            if not isinstance(iid, str) or not iid:
                raise ValueError("expected a model with an IID")
            if named["type"] != "listing":  # A listing is identified by its seller and product.
                named["key"] = keys[iid]
            named["roles"] = {role: keys[iid] for role, iid in named["roles"].items()}
            models.append(named)
        return ["models", models]
    except (AttributeError, KeyError, TypeError, ValueError) as error:
        return f"invalid model answer ({error}): {answer!r}"


def books_balance(before: dict, after: dict) -> str | None:
    """Reconcile purchases against the provider's two snapshots, including any seeded orders."""
    prices = {item["fields"]["sku"]: item["fields"]["price"] for item in before["catalog"]}
    units, charges = Counter(), Counter()
    for sign, state in ((-1, before), (1, after)):
        for order in state["orders"]:
            units[order["store"], order["item"]] += sign * order["quantity"]
            charges[order["buyer"]] += sign * order["quantity"] * prices[order["item"]]

    stock = {(r["store"], r["item"]): r["stock"] for r in before["shelf"]}
    left = {(r["store"], r["item"]): r["stock"] for r in after["shelf"]}
    balances = {r["person"]: r["balance"] for r in before["balances"]}
    remaining = {r["person"]: r["balance"] for r in after["balances"]}
    if stock.keys() != left.keys() or not units.keys() <= stock.keys():
        return "no lost unit: shelf missing"
    for shelf, count in stock.items():
        if count - left[shelf] != units[shelf]:
            return f"no lost unit: {shelf} has {left[shelf]}, expected {count - units[shelf]}"
    debit = sum(balances.values()) - sum(remaining.values())
    if debit != charges.total():
        return f"no lost coin: accounts paid {debit}, orders cost {charges.total()}"
    if (
        balances.keys() != remaining.keys()
        or not charges.keys() <= balances.keys()
        or any(balances[buyer] - remaining[buyer] != charges[buyer] for buyer in balances)
        or any(order not in after["orders"] for order in before["orders"])
    ):
        return "no half purchase: an order, its buyer's charge or a prior purchase is missing"
    if any(value < 0 for value in (*left.values(), *remaining.values())):
        return "nothing below zero: negative stock or balance"
    return None


def order_model(order: dict, *, deleted: bool) -> dict:
    return {
        "type": "order-line",
        "deleted": deleted,
        "key": order["order"],
        "fields": {
            "order-id": order["order"],
            "quantity": order["quantity"],
            "placed-at": order["placed-at"].removesuffix(".000000000"),
        },
        "roles": {"buyer": order["buyer"], "seller": order["store"], "product": order["item"]},
    }


def buying_round(story: dict, result: dict) -> str | None:
    racers = result["racers"]
    refusal = story["answer"].get("refusal")
    losing_answer = ["failure", {"code": refusal}] if refusal else ["models", []]
    winners = set()
    for racer in racers:
        answer = racer["answer"]
        if answer == losing_answer:
            continue
        match answer:
            case ["models", [dict()]]:
                winners.add(racer["buyer"])
            case _:
                return f"{racer['buyer']} expected one order or {losing_answer!r}, got {answer!r}"
    expected_buyers = story["answer"]["buyers who get a Coke"]
    if len(winners) != expected_buyers:
        return f"{len(winners)} winners {sorted(winners)}, expected {expected_buyers}"
    before, after = result["before"], result["after"]
    if before["orders"]:
        return "expected no orders before the buyers started"
    if problem := books_balance(before, after):
        return problem
    orders = {row["order"]: row for row in after["orders"]}
    keys = result["keys"] | {order["iid"]: key for key, order in orders.items()}
    expected_orders = {f"{buyer}s-coke" for buyer in winners}
    if set(orders) != expected_orders or len(orders) != len(after["orders"]):
        return f"orders {sorted(orders)}, expected {sorted(expected_orders)}"
    balances = {r["person"]: r["balance"] for r in after["balances"]}
    for racer in racers:
        buyer = racer["buyer"]
        expected_balance = story["state"]["balances"][
            "each buyer who got a Coke" if buyer in winners else "every other buyer"
        ]
        if balances.get(buyer) != expected_balance:
            return f"{buyer} has {balances.get(buyer)}, expected {expected_balance}"
        if buyer not in winners:
            continue
        key = f"{buyer}s-coke"
        order = orders[key]
        expected = ["models", [order_model(order, deleted=False)]]
        if (
            order["buyer"] != buyer
            or order["quantity"] != 1
            or canonical_json_bytes(named_answer(racer["answer"], keys))
            != canonical_json_bytes(expected)
        ):
            return f"{buyer}'s answer does not match their one-unit order {key}"
    if after["shelf"] != story["state"]["shelf"] or before["catalog"] != after["catalog"]:
        return f"shelf or catalog changed unexpectedly: {after!r}"
    return None


def packing_round(
    story: dict, cast: list[tuple[str, str]], result: dict, route: str, gaps: set[str]
) -> str | None:
    before, after = result["before"], result["after"]
    unchanged = {field: before[field] for field in ("balances", "shelf", "catalog")}
    if after != unchanged | story["state"]:
        return "open orders remain or other shop state changed"
    orders = {row["order"]: row for row in before["orders"]}
    if len(orders) != story["answer"]["open_orders"] or len(orders) != len(before["orders"]):
        return "wrong number of distinct open orders before packing"
    racers = result["racers"]

    owners: dict[str, str] = {}
    proxy_failure = False
    allowed_stop = race_refusal(story, route)
    for racer in racers:
        packer = racer["packer"]
        match named_answer(racer["answer"], result["keys"]):
            case ["models", list() as models]:
                pass
            case invalid:
                return f"{packer} returned an invalid model answer: {invalid!r}"
        for raw, model in zip(racer["answer"][1], models, strict=True):
            key = model["key"]
            if key in owners:
                return f"{key} answered to both {owners[key]} and {packer}"
            if (
                key not in orders
                or raw["iid"] != orders[key]["iid"]
                or canonical_json_bytes(model)
                != canonical_json_bytes(order_model(orders[key], deleted=True))
            ):
                return f"{packer}'s answer for {key} differs from the open order"
            owners[key] = packer
        if route == "proxy" and allowed_stop and racer["stopped"] == {"error": allowed_stop}:
            proxy_failure = True
        elif racer["stopped"] != ["models", []]:
            return f"{packer} stopped with {racer['stopped']!r}"
    # A proxy delete can commit and lose its answer. The report cannot identify
    # who deleted an unanswered order, so every SDK in that round waits.
    if proxy_failure:
        gaps.update(sdk for sdk, _ in cast)
    elif missing := sorted(orders.keys() - owners.keys()):
        return f"unanswered orders {missing}"
    return None


def check_order_rows(state: dict) -> None:
    for order in state["orders"]:
        for field in ("buyer", "store", "item", "quantity", "placed-at"):
            if order.get(field) is None:
                raise ValueError(f"order {order['order']} is missing {field}")


def shop_shape(encoded: str) -> str:
    """The shop steps parameterize their literals, so only the input rows vary by buyer."""
    plan = json.loads(bytes.fromhex(encoded))
    plan.pop("given_rows", None)
    digest = hashlib.sha256(b"typebridge.fingerprint/v1\0")
    for field in (b"typebridge.query.plan-shape", b"typebridge.query-plan-c14n/v3"):
        digest.update(len(field).to_bytes(8, "big") + field)
    shape = canonical_json_bytes(plan).rstrip(b"\n")
    digest.update(b"\0" + len(shape).to_bytes(8, "big") + shape)
    return digest.hexdigest()


def check_direct_commits(racer: dict, shapes: list[str], packing: bool) -> None:
    terminals = len(racer["answer"][1]) + 1 if packing else 1
    commits = racer["commits"]
    conflicts = 0
    attempts = peak = 1
    for commit in commits:
        if commit["writes"] != shapes:
            raise ValueError("provider results do not match the expected statements")
        if "conflict" in commit:
            if commit["conflict"] != "STC2" or commit["outcome"] != "error":
                raise ValueError("reported conflict without a failed native commit")
            conflicts += 1
            attempts += 1
            peak = max(peak, attempts)
        else:
            expected = "error" if racer["answer"][0] == "failure" else "ok"
            if commit["outcome"] != expected:
                raise ValueError(f"native commit outcome {commit['outcome']}, expected {expected}")
            attempts = 1
    if len(commits) - conflicts != terminals:
        raise ValueError(
            f"{len(commits) - conflicts} terminal provider executions, expected {terminals}"
        )
    if attempts != 1 or peak != racer["attempts"] or conflicts != racer["conflicts"]:
        raise ValueError("conflict retries do not match the fresh native executions")


def check_proxy_exchanges(story: dict, result: dict) -> None:
    exchanges = result["exchanges"]
    refusal = story["answer"].get("refusal")
    if not isinstance(exchanges, list) or any(
        code not in ("STC2", "ok", refusal) or not code for code in exchanges
    ):
        raise ValueError("invalid proxy write outcome")
    conflicts = exchanges.count("STC2")
    reported = sum(r["conflicts"] for r in result["racers"])
    if reported != conflicts:
        raise ValueError(f"racers report {reported} conflicts, the proxy logged {conflicts}")
    open_orders = story["answer"].get("open_orders", 0)
    allowed_stop = race_refusal(story, "proxy")
    if (
        open_orders
        and allowed_stop
        and any(r.get("stopped") == {"error": allowed_stop} for r in result["racers"])
    ):
        return
    actual = len(exchanges) - conflicts
    expected = len(story["cast"]) + open_orders
    if actual != expected:
        raise ValueError(
            f"{actual} terminal proxy exchanges, expected {expected} ({len(exchanges)} executed, {conflicts} conflicts)"
        )


def check_overlap(racers: list[dict], cast: list[tuple[str, str]], actor: str) -> None:
    if [(r["sdk"], r[actor]) for r in racers] != cast:
        raise ValueError("missing or incorrect racers")
    for r in racers:
        if "error" in r:
            raise ValueError(f"{r[actor]} ({r['sdk']}): {r['error']}")
        if not 0 < r["release_ns"] < r["first_answer_ns"]:
            raise ValueError(f"invalid release or first answer for {r[actor]} ({r['sdk']})")
    latest = max(racers, key=lambda r: r["release_ns"])
    first = min(racers, key=lambda r: r["first_answer_ns"])
    if latest["release_ns"] >= first["first_answer_ns"]:
        raise ValueError(
            f"{latest[actor]} ({latest['sdk']}) released after {first[actor]} ({first['sdk']}) answered"
        )


def race_problems(
    name: str, story: dict, recorded: dict, bindings: dict, route: str
) -> tuple[dict[str, str], set[str]]:
    problems = {}
    gaps: set[str] = set()
    rounds = Counter()
    contended = Counter()
    packing = story.get("repeat_until_empty", False)
    actor = "packer" if packing else "buyer"
    for number in range(1, RACE_ROUNDS + 1):
        cast = race_cast(story["cast"], number)
        sdks = {sdk for sdk, _ in cast}
        rounds.update(sdks)
        owner = bindings[cast[0][0]]["scenarios"]
        try:
            result = owner[name][route][str(number)]
            racers = result["racers"]
            check_overlap(racers, cast, actor)
            contenders = set()
            for r in racers:
                sdk, person = r["sdk"], r[actor]
                try:
                    if not 1 <= r["attempts"] <= MAX_ATTEMPTS:
                        raise ValueError("reported invalid attempt count")
                    if type(r["conflicts"]) is not int or r["conflicts"] < 0:
                        raise ValueError("reported invalid conflict count")
                    built = r.get("plans")
                    check_shop_plans(
                        built,
                        recorded[person],
                        person,
                        sdk == "c" and "c.plan_bytes" in story["waiting"],
                    )
                    if route == "direct":
                        check_direct_commits(r, [shop_shape(p) for p in built], packing)
                    if r["conflicts"]:
                        contenders.add(sdk)
                except (ValueError, TypeError, KeyError) as error:
                    problems.setdefault(sdk, f"round {number}: {person} ({sdk}): {error}")
            if route == "proxy":
                check_proxy_exchanges(story, result)
            contended.update(sdks if len(cast) == 2 and contenders else contenders)
            check_order_rows(result["before"])
            check_order_rows(result["after"])
            problem = (
                packing_round(story, cast, result, route, gaps)
                if packing
                else buying_round(story, result)
            )
        except KeyError as error:
            problem = f"missing {error.args[0]!r} in the round report"
        except (TypeError, ValueError, AttributeError) as error:
            problem = str(error)
        if problem:
            for sdk, _ in cast:
                problems.setdefault(sdk, f"round {number}: {problem}")
    for sdk, total in rounds.items():
        needed = (total + 1) // 2
        if contended[sdk] < needed:
            problems.setdefault(
                sdk, f"{sdk} contended in {contended[sdk]} of {total} rounds, needs {needed}"
            )
    return problems, gaps


def normalize_c_key_lookups(plan: dict) -> None:
    # C key lookups currently match the exact type. Only those isa flags and
    # the corresponding capability may differ from the recorded plan.
    subtype_tag = "query.pattern.isa-subtypes"
    patterns = plan["pipeline"][0]["patterns"]
    equal_inputs = {
        p["left"]["binding"]
        for p in patterns
        if p["kind"] == "value"
        and p["comparator"] == "equal"
        and p["left"]["kind"] == "binding"
        and p["right"]["kind"] == "input"
    }
    keyed = {
        p["owner"]
        for p in patterns
        if p["kind"] == "has"
        and p["attribute_id"] in {"account-id", "order-id", "sku", "store-name"}
        and p["attribute"] in equal_inputs
    }
    isa = [p for p in patterns if p["kind"] == "isa"]
    tags = plan["required_capabilities"]
    if any(p["include_subtypes"] is True for p in isa) != (subtype_tag in tags):
        raise ValueError(f"inconsistent {subtype_tag} capability")
    for p in isa:
        if p["binding"] in keyed and p["include_subtypes"] is False:
            p["include_subtypes"] = True
            if subtype_tag not in tags:
                insort(tags, subtype_tag)


def check_shop_plans(built: Any, recorded: list[str], actor: str, c_key_lookup: bool) -> None:
    if isinstance(built, dict) and "error" in built:
        raise ValueError(f"plan capture failed: {built['error']}")
    if not isinstance(built, list) or not built:
        raise ValueError("plan capture failed: empty or missing capture")
    if built == recorded:
        if c_key_lookup:
            raise ValueError("now passes; remove waiting")
        return
    if len(built) != len(recorded):
        raise ValueError(f"expected {len(recorded)} plans, got {len(built)}")
    for number, (encoded, golden) in enumerate(zip(built, recorded, strict=True), start=1):
        if encoded == golden:
            continue
        expected = json.loads(bytes.fromhex(golden))
        try:
            plan = json.loads(bytes.fromhex(encoded))
            if (
                not isinstance(plan, dict)
                or canonical_json_bytes(plan).rstrip(b"\n").hex() != encoded
            ):
                raise ValueError("invalid canonical plan")
            if c_key_lookup:
                normalize_c_key_lookups(plan)
        except (ValueError, TypeError, KeyError, IndexError, RecursionError) as error:
            raise ValueError(
                f"plan {number} has invalid plan bytes or structure: {error}"
            ) from error
        for field in sorted(expected.keys() | plan.keys()):
            if (
                field not in plan
                or field not in expected
                or canonical_json_bytes(plan[field]) != canonical_json_bytes(expected[field])
            ):
                raise ValueError(f"plan {number} differs from {actor}'s recording in {field}")


def scenario_cell(
    name: str,
    story: Any,
    plans: Any,
    report: Any,
    route: str,
    race_problem: str | None = None,
    uncertain_claims: bool = False,
) -> str:
    sdk = report["binding"]
    if name not in report["scenarios"]:
        return "FAIL (missing scenario)"
    actual = report["scenarios"][name]
    if not isinstance(actual, dict):
        return "FAIL (invalid scenario report)"
    waiting = story["waiting"]
    if "scenario" in waiting and name not in plans:
        reason = waiting.get(f"{sdk}.statement")
        if reason or route == "offline" or "statement" not in story:
            return (
                f"waiting ({reason or waiting['scenario']})"
                if actual == {}
                else f"FAIL (unexpected evidence: {actual!r})"
            )
        answer = named_answer(actual.get(route), actual.get("keys", {}).get(route, {}))
        states = actual.get("state")
        state = states.get(route) if isinstance(states, dict) else states
        if answer == story["answer"] and state == story["state"]:
            return "FAIL (now passes; remove waiting)"
        if answer != waiting["answer"]:
            return f"FAIL (answer {answer!r}, expected {waiting['answer']!r})"
        if state != waiting["state"]:
            return f"FAIL (state {state!r}, expected {waiting['state']!r})"
        return f"waiting ({waiting['scenario']})"
    if name not in plans:
        return "FAIL (missing core recording)"
    if route == "offline":
        return "live only" if actual == {} else "FAIL (unexpected offline execution evidence)"
    checks = []
    plan_wait = waiting.get("c.plan_bytes") if sdk == "c" else None
    if story.get("race"):
        if race_problem:
            return f"FAIL ({race_problem})"
        checks.append(
            (
                not uncertain_claims,
                "proxy packer stopped with internal_failure",
                waiting.get(f"{sdk}.{route}"),
            )
        )
    else:
        if route not in actual:
            return "FAIL (missing answer)"
        answer = named_answer(actual[route], actual.get("keys", {}).get(route, {}))
        problem = answer.get("error") if isinstance(answer, dict) else None
        matches = canonical_json_bytes(answer) == canonical_json_bytes(story["answer"])
        lost_answer = answer == ["failure", {"code": "internal_failure"}] or (
            "internal_failure" in str(problem)
        )
        route_wait = waiting.get(f"{sdk}.{route}") if matches or lost_answer else None
        checks.append(
            (matches, problem or f"answer {answer!r}, expected {story['answer']!r}", route_wait)
        )
        states = actual.get("state")
        state = states.get(route) if isinstance(states, dict) else None
        checks.append(
            (state == story["state"], f"state {state!r}, expected {story['state']!r}", None)
        )

        actor = story["cast"][0]
        try:
            captures = actual.get("plans")
            built = captures.get(route) if isinstance(captures, dict) else None
            check_shop_plans(built, plans[name][actor], actor, bool(plan_wait))
        except ValueError as error:
            return f"FAIL ({error})"
    if plan_wait:
        checks.append((False, "plan bytes differ from core", plan_wait))
    whole_story = waiting.get("scenario")
    awaiting = []
    for passed, problem, reason in checks:
        if passed and reason:
            return "FAIL (now passes; remove waiting)"
        if not passed:
            if not (reason or whole_story):
                return f"FAIL ({problem})"
            awaiting.append(reason or whole_story)
    if awaiting:
        return f"waiting ({' '.join(dict.fromkeys(awaiting))})"
    return "FAIL (now passes; remove waiting)" if whole_story else "pass"


def compare_scenarios(reports: list[LoadedJson], *, live: bool, root: Path) -> dict[str, Any]:
    stories, plans = load_scenarios(root=root)
    profile = writes_profile("scenarios", root=root)
    bindings = {}
    for report in reports:
        value = _exact_object(
            report.value,
            {"format", "program", "semantic_profile", "binding", "scenarios"}
            | ({"server_version"} if live else set()),
            report.path.name,
        )
        sdk = value["binding"]
        _compare("report format", value["format"], REPORT_FORMAT, "invalid_report_format")
        _compare(
            "semantic profile",
            value["semantic_profile"],
            profile,
            "semantic_profile_mismatch",
        )
        if live:
            require_server_profile(
                value["semantic_profile"], value["server_version"], error=ContractError
            )
        if sdk in bindings or sdk not in BINDINGS:
            raise ContractError("invalid_binding", f"unexpected or duplicate binding {sdk}")
        if extra := set(value["scenarios"]) - set(stories):
            raise ContractError(
                "unknown_scenario", f"{sdk} reports unknown scenarios {sorted(extra)}"
            )
        bindings[sdk] = value
    _compare("bindings", sorted(bindings), sorted(BINDINGS), "incomplete_binding_set")
    server = shared_value(
        (v.get("server_version") for v in bindings.values()), "server version", error=ContractError
    )
    routes = TRANSPORTS if live else ("offline",)
    table = [
        "scenario | SDK | "
        + " | ".join(f"{server} {route}" if live else "offline" for route in routes)
    ]
    failures = []
    for name, story in stories.items():
        problems = (
            {route: race_problems(name, story, plans[name], bindings, route) for route in routes}
            if live and story.get("race") and name in plans
            else {}
        )
        for sdk in BINDINGS:
            cells = []
            for route in routes:
                errors, gaps = problems.get(route, ({}, set()))
                status = scenario_cell(
                    name, story, plans, bindings[sdk], route, errors.get(sdk), sdk in gaps
                )
                cells.append(status)
                if status.startswith("FAIL"):
                    failures.append(f"{name} {sdk} {route} {server or 'offline'}: {status}")
            table.append(" | ".join([name, sdk, *cells]))
    print("\n".join(table), file=sys.stderr)
    if failures:
        raise ContractError("scenario_failed", "\n".join(failures))
    return {
        "format": SUMMARY_FORMAT,
        "program": "scenarios",
        "semantic_profile": profile,
        **({"server_version": server} if live else {}),
        "table": table,
    }


def compare_reports(paths: list[Path], *, live: bool, root: Path = ROOT) -> dict[str, Any]:
    """Validate one report per binding against the program's expectations."""

    # A live shop report carries every racer's full plan on both routes.
    reports = [
        _load_json(path, path.name, require_canonical=True, max_bytes=4 * MAX_JSON_BYTES)
        for path in paths
    ]
    # The reports of one run name one suite; its contract is the expectation.
    names = {
        report.value.get("program") if type(report.value) is dict else None for report in reports
    }
    if len(names) != 1 or not isinstance(name := names.pop(), str) or "/" in name:
        raise ContractError("program_mismatch", "the reports name no single program")
    if not (root / SUITE / name).is_dir():
        raise ContractError("program_mismatch", f"no writes suite named {name!r}")
    if name == "scenarios":
        return compare_scenarios(reports, live=live, root=root)
    _, expected = load_program(name, root=root)
    bindings = [_validate(report, expected, live=live, root=root) for report in reports]
    if sorted(bindings) != sorted(BINDINGS):
        raise ContractError("incomplete_binding_set", f"reports cover {sorted(bindings)}")
    server_version = shared_value(
        (report.value.get("server_version") for report in reports),
        "server version",
        error=ContractError,
    )
    return {
        "format": SUMMARY_FORMAT,
        "program": expected["program"],
        "semantic_profile": expected["semantic_profile"],
        **({"server_version": server_version} if live else {}),
        "bindings": list(BINDINGS),
        "transports": list(TRANSPORTS) if live else [],
        "plan_sha256": {
            name: hashlib.sha256(bytes.fromhex(encoded)).hexdigest()
            for name, encoded in sorted(expected["plans"].items())
        },
        "report_sha256": {
            binding: report.sha256 for binding, report in zip(bindings, reports, strict=True)
        },
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", nargs=len(BINDINGS), type=Path, metavar="REPORT")
    parser.add_argument(
        "--live", action="store_true", help="require direct and proxy results and observations"
    )
    arguments = parser.parse_args(argv)
    try:
        summary = compare_reports(arguments.reports, live=arguments.live)
    except (ContractError, OSError, KeyError, TypeError) as error:
        print(f"writes conformance rejected: {error}", file=sys.stderr)
        return 1
    sys.stdout.buffer.write(canonical_json_bytes(summary))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
