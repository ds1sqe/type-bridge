"""The `writes` comparator holds four binding reports to one staged program."""

from __future__ import annotations

import copy
import importlib.util
import json
import sys
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

ROOT = Path(__file__).resolve().parents[3]
CI = ROOT / "scripts/ci"
sys.path.insert(0, str(CI))
SPEC = importlib.util.spec_from_file_location("sdk_writes_compare", CI / "sdk_writes_compare.py")
assert SPEC is not None and SPEC.loader is not None
COMPARE = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = COMPARE
SPEC.loader.exec_module(COMPARE)

PROGRAM, EXPECTED = COMPARE.load_program()
EXPLANATION = ROOT / "tests/contracts/plan/explain/purchase-sdk.typedb-3.13.6-v1.json"


def report(binding: str, *, live: bool) -> dict[str, Any]:
    """The report a correct program run gives for `binding`."""
    return {
        "format": COMPARE.REPORT_FORMAT,
        "binding": binding,
        "program": "purchase",
        "semantic_profile": EXPECTED["semantic_profile"],
        **({"server_version": "3.16.0-rc1"} if live else {}),
        "plans": dict(EXPECTED["plans"]),
        "read_back": (
            {transport: dict(EXPECTED["read_back"]) for transport in COMPARE.TRANSPORTS}
            if live
            else {}
        ),
        **(
            {"explanation": json.loads(EXPLANATION.read_text())}
            if binding in COMPARE.EXPLAINING_BINDINGS
            else {}
        ),
        "results": (
            {transport: copy.deepcopy(EXPECTED["results"]) for transport in COMPARE.TRANSPORTS}
            if live
            else {}
        ),
        "observed": (
            {
                "proxy_commits": list(EXPECTED["proxy_commits"]),
                "direct_state": dict(EXPECTED["state"]),
                "proxy_state": dict(EXPECTED["state"]),
            }
            if live
            else None
        ),
    }


def write(tmp_path: Path, reports: list[dict[str, Any]]) -> list[Path]:
    paths = []
    for value in reports:
        path = tmp_path / f"{value['binding']}.json"
        path.write_bytes(COMPARE.canonical_json_bytes(value))
        paths.append(path)
    return paths


def test_the_program_contract_names_every_step_plan_and_answer() -> None:
    steps = {step["name"]: step["plans"] for step in PROGRAM["steps"]}
    assert steps == {
        "seed": ["seed"],
        "program": ["purchase", "touch", "batch"],
        "read": ["sold_out", "charged", "orders", "on_call"],
        "journeys": ["put_doctor", "returns", "refer", "remove"],
        "read_back": ["read_back"],
        "after": ["doctors_on_call", "referred", "removed"],
        "rollback": ["kept"],
    }
    # The rollback step stages ghost, rolls it back, then stages kept.
    rolled_back = {step["name"]: step.get("rolled_back", []) for step in PROGRAM["steps"]}
    assert {step: plans for step, plans in rolled_back.items() if plans} == {"rollback": ["ghost"]}
    assert {"ghost", "kept"} <= set(EXPECTED["plans"])
    assert EXPECTED["results"]["rollback"] == {"kept": ["count", 1]}
    assert EXPECTED["results"]["program"] == {
        "purchase": ["count", 1],
        "touch": ["count", 1],
        "batch": ["count", 50],
    }
    # Put, update answering rows, insert with inserted players, delete.
    assert EXPECTED["results"]["journeys"] == {
        "put_doctor": ["count", 1],
        "returns": ["rows", 1],
        "refer": ["count", 1],
        "remove": ["count", 1],
    }
    assert EXPECTED["results"]["after"] == {
        "doctors_on_call": ["count", 2],
        "referred": ["count", 1],
        "removed": ["exists", 0],
    }
    assert len(PROGRAM["plans"]["batch"]["rows"]) == 50
    # 1 purchase + 50 batch orders + R1 - O1.
    assert EXPECTED["state"]["orders"] == 51
    # The rolled-back ghost (D3, on call) left no state.
    assert EXPECTED["state"]["on_call"] == 2
    # Seed, program, read, journeys, after and rollback: one signed commit
    # each; the rollback itself sends nothing.
    assert EXPECTED["proxy_commits"] == ["true:ok"] * 7


@pytest.mark.parametrize("live", [False, True])
def test_four_matching_reports_compare_in_any_order(tmp_path: Path, live: bool) -> None:
    paths = write(tmp_path, [report(binding, live=live) for binding in COMPARE.BINDINGS])
    summary = COMPARE.compare_reports(list(reversed(paths)), live=live)
    assert summary["bindings"] == list(COMPARE.BINDINGS)
    assert summary["transports"] == (["direct", "proxy"] if live else [])
    assert summary.get("server_version") == ("3.16.0-rc1" if live else None)
    assert set(summary["plan_sha256"]) == set(EXPECTED["plans"])
    # One digest per plan, in execution order.
    assert all(
        len(digests) == len(COMPARE.plan_list(EXPECTED["plans"][name]))
        for name, digests in summary["plan_sha256"].items()
    )
    assert set(summary["report_sha256"]) == set(COMPARE.BINDINGS)


def _set(path: tuple[str, ...], value: Any) -> Callable[[dict[str, Any]], None]:
    def mutate(item: dict[str, Any]) -> None:
        target = item
        for key in path[:-1]:
            target = target[key]
        target[path[-1]] = value

    return mutate


def _flip_plan(item: dict[str, Any]) -> None:
    *head, encoded = COMPARE.plan_list(item["plans"]["batch"])
    item["plans"]["batch"] = [*head, encoded[:-2] + ("00" if encoded[-2:] != "00" else "01")]


def reject_one_changed_report(
    tmp_path: Path, reports: list[dict[str, Any]], mutate: Callable[[dict[str, Any]], None]
) -> Any:
    mutate(reports[-1])
    with pytest.raises(COMPARE.ContractError) as error:
        COMPARE.compare_reports(write(tmp_path, reports), live=True)
    return error.value


@pytest.mark.parametrize(
    ("mutate", "code"),
    [
        (_flip_plan, "plan_bytes_mismatch"),
        (_set(("read_back", "proxy", "buyer"), "A1"), "read_back_mismatch"),
        (_set(("results", "proxy", "program", "batch"), ["count", 49]), "answer_mismatch"),
        (_set(("results", "direct", "read", "on_call"), ["exists", 0]), "answer_mismatch"),
        (lambda item: item["results"].pop("proxy"), "invalid_object_fields"),
        (_set(("observed", "proxy_state", "orders"), 50), "state_mismatch"),
        (_set(("observed", "proxy_commits"), ["true:ok"] * 2), "proxy_commits_mismatch"),
        (_set(("semantic_profile",), "typedb-3.12.1/v1"), "semantic_profile_mismatch"),
        (_set(("server_version",), "3.14.0"), "server_profile_mismatch"),
        (lambda item: item["plans"].pop("touch"), "invalid_object_fields"),
        (_set(("format",), "typebridge.sdk-writes-report/v0"), "invalid_report_format"),
    ],
)
def test_one_divergent_binding_rejects_the_live_set(
    tmp_path: Path, mutate: Callable[[dict[str, Any]], None], code: str
) -> None:
    reports = [report(binding, live=True) for binding in COMPARE.BINDINGS]
    assert reject_one_changed_report(tmp_path, reports, mutate).code == code


def test_an_offline_report_set_cannot_pass_as_live(tmp_path: Path) -> None:
    paths = write(tmp_path, [report(binding, live=False) for binding in COMPARE.BINDINGS])
    with pytest.raises(COMPARE.ContractError) as error:
        COMPARE.compare_reports(paths, live=True)
    assert error.value.code == "invalid_object_fields"


def test_a_duplicate_binding_and_noncanonical_json_are_refused(tmp_path: Path) -> None:
    reports = [report(binding, live=False) for binding in ("python", "node", "rust", "rust")]
    paths = [tmp_path / f"{index}.json" for index in range(4)]
    for path, value in zip(paths, reports, strict=True):
        path.write_bytes(COMPARE.canonical_json_bytes(value))
    with pytest.raises(COMPARE.ContractError) as error:
        COMPARE.compare_reports(paths, live=False)
    assert error.value.code == "incomplete_binding_set"
    paths[0].write_text(json.dumps(reports[0], indent=2))
    with pytest.raises(COMPARE.ContractError) as error:
        COMPARE.compare_reports(paths, live=False)
    assert error.value.code == "noncanonical_report_json"


def test_the_cli_requires_live_results_only_when_asked(tmp_path: Path) -> None:
    paths = [
        str(path) for path in write(tmp_path, [report(b, live=False) for b in COMPARE.BINDINGS])
    ]
    assert COMPARE.main(paths) == 0
    assert COMPARE.main(["--live", *paths]) == 1


def test_every_writes_suite_contract_is_consistent() -> None:
    program, expected = COMPARE.load_program("constraints")
    assert [step["name"] for step in program["steps"]] == ["seed", "reject"]
    # The duplicate key is rejected while the commit runs the staged insert.
    assert expected["results"]["reject"]["duplicate_doctor"] == [
        "failure",
        {"code": "CNT9", "phase": "query", "reason": "unique", "retry_safe": True},
    ]


def test_reports_naming_no_single_program_are_refused(tmp_path: Path) -> None:
    paths = []
    for binding, program in zip(
        COMPARE.BINDINGS, ("purchase", "constraints", "purchase", "purchase")
    ):
        value = report(binding, live=False) | {"program": program}
        path = tmp_path / f"{binding}.json"
        path.write_bytes(COMPARE.canonical_json_bytes(value))
        paths.append(path)
    with pytest.raises(COMPARE.ContractError, match="no single program"):
        COMPARE.compare_reports(paths, live=False)


def test_explanation_drift_is_refused(tmp_path: Path) -> None:
    reports = [report(binding, live=False) for binding in COMPARE.BINDINGS]
    reports[0]["explanation"]["fingerprint"]["digest"] = "0" * 64
    with pytest.raises(COMPARE.ContractError, match="explanation"):
        COMPARE.compare_reports(write(tmp_path, reports), live=False)


def test_only_python_node_and_rust_report_the_explanation(tmp_path: Path) -> None:
    reports = [report(binding, live=False) for binding in COMPARE.BINDINGS]
    assert "explanation" not in reports[-1]
    reports[-1]["explanation"] = reports[0]["explanation"]
    with pytest.raises(COMPARE.ContractError) as error:
        COMPARE.compare_reports(write(tmp_path, reports), live=False)
    assert error.value.code == "invalid_object_fields"
    reports = [report(binding, live=False) for binding in COMPARE.BINDINGS]
    del reports[1]["explanation"]
    with pytest.raises(COMPARE.ContractError) as error:
        COMPARE.compare_reports(write(tmp_path, reports), live=False)
    assert error.value.code == "invalid_object_fields"


def test_a_recorded_plan_string_reads_as_a_list_of_one(tmp_path: Path) -> None:
    assert COMPARE.plan_list("ab") == ["ab"]
    assert COMPARE.plan_list(["ab", "cd"]) == ["ab", "cd"]
    reports = [report(binding, live=False) for binding in COMPARE.BINDINGS]
    # Each one-plan entry in the other shape: a string as a list, a list as a string.
    flip = {
        name: [encoded]
        if isinstance(encoded, str)
        else encoded[0]
        if len(encoded) == 1
        else encoded
        for name, encoded in EXPECTED["plans"].items()
    }
    assert flip != EXPECTED["plans"]
    for item in reports:
        item["plans"] = dict(flip)
    summary = COMPARE.compare_reports(write(tmp_path, reports), live=False)
    assert set(summary["bindings"]) == set(COMPARE.BINDINGS)


ALICE = "alice_cannot_afford_a_coke"
JACK = "jack_cancels_his_order"
INVENTORY = "what_the_stores_sell"
TOGETHER = "danial_and_jack_buy_at_the_same_moment"
LAST_COKE = "the_last_coke"
CHECKOUT = "a_checkout_that_fails_after_paying"
PACKERS = "packers_take_the_open_orders"
PER_ROW = "night_owl_lists_coke_once_for_each_cheaper_drink"
PUT_BOTH = "a_put_answers_both_coke_listings_night_owl_has"
BONUS = "the_first_customer_bonus_skips_an_account_without_an_opening_date"
PAPERBACK = "noor_adds_her_paperback_to_the_catalog"
STORIES, SHOP_PLANS = COMPARE.load_scenarios()


def with_race_evidence(name: str, result: dict) -> dict:
    exchanges = []
    for i, r in enumerate(result["racers"]):
        plans = SHOP_PLANS[name][r["packer" if name == PACKERS else "buyer"]]
        writes = [COMPARE.shop_shape(p) for p in plans]
        r.update(release_ns=10 + i, first_answer_ns=100 + i, commits=[], conflicts=int(i > 0))
        if r["conflicts"]:
            exchanges.append("STC2")
            r["commits"].append({"writes": writes, "outcome": "error", "conflict": "STC2"})
            r["attempts"] = 2
        terminal = len(r["answer"][1]) + 1 if name == PACKERS else 1
        refused = r["answer"][0] == "failure"
        # A buyer refused at the shelf rolls back before writing the order.
        sent = writes[:-1] if refused else writes
        for _ in range(terminal):
            r["commits"].append({"writes": sent, "outcome": "error" if refused else "ok"})
            exchanges.append("query_model_exactly_one" if refused else "ok")
    result["exchanges"] = exchanges
    return result


def purchase_round(
    name: str, cast: list[tuple[str, str]], stock: int, winners: int, refusal: str | None = None
) -> dict[str, Any]:
    before = copy.deepcopy(STORIES[ALICE]["state"])
    before["shelf"][0]["stock"] = stock
    accounts = {row["person"] for row in before["balances"]}
    before["balances"].extend(
        {"person": buyer, "balance": 100} for _, buyer in cast if buyer not in accounts
    )
    after = copy.deepcopy(before)
    after["shelf"][0]["stock"] -= winners
    balances = {row["person"]: row for row in after["balances"]}
    keys = {}
    racers = []
    for index, (sdk, buyer) in enumerate(cast):
        models = []
        racers.append({"sdk": sdk, "buyer": buyer, "answer": ["models", models], "attempts": 1})
        if index >= winners:
            if refusal:
                racers[-1]["answer"] = ["failure", {"code": refusal}]
            continue
        balances[buyer]["balance"] -= 19
        key = f"{buyer}s-coke"
        model = copy.deepcopy(STORIES[JACK]["answer"][1][0])
        del model["key"]
        model.update(iid=f"iid-of-{key}", deleted=False)
        model["fields"]["order-id"] = key
        model["roles"]["buyer"] = buyer
        for role, player in model["roles"].items():
            keys[f"iid-of-{player}"] = player
            model["roles"][role] = f"iid-of-{player}"
        models.append(model)
        after["orders"].append(
            {
                "order": key,
                "iid": model["iid"],
                "quantity": 1,
                "placed-at": model["fields"]["placed-at"],
                "store": "b-bay",
                "item": "coke",
                "buyer": buyer,
            }
        )
    return with_race_evidence(
        name,
        {"before": before, "after": after, "racers": racers, "keys": keys},
    )


ORDINALS = (
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
)


def packer_round(cast: list[tuple[str, str]]) -> dict[str, Any]:
    # Start with the same raw order and SDK model that a purchase returns.
    bought = purchase_round(LAST_COKE, [("python", "danial")], 30, 1)
    (raw,) = bought["after"]["orders"]
    (model,) = bought["racers"][0]["answer"][1]
    keys = bought["keys"]
    before = copy.deepcopy(bought["before"])
    after = copy.deepcopy(before)
    racers = [
        {
            "sdk": sdk,
            "packer": packer,
            "attempts": 1,
            "answer": ["models", []],
            "stopped": ["models", []],
        }
        for sdk, packer in cast
    ]
    keys["iid-of-jack"] = "jack"
    # Danial and Jack take turns placing an order each minute, as in the story.
    for index in range(20):
        buyer = ("danial", "jack")[index % 2]
        key = f"{buyer}s-{ORDINALS[index // 2]}-coke"
        iid = f"iid-of-{key}"
        keys[iid] = key
        placed_at = f"2026-12-02T09:{index:02}:00"
        order = dict(raw, iid=iid, order=key, buyer=buyer, **{"placed-at": placed_at})
        before["orders"].append(order)
        snapshot = copy.deepcopy(model)
        snapshot.update(iid=iid, deleted=True)
        snapshot["fields"].update({"order-id": key, "placed-at": placed_at})
        snapshot["roles"]["buyer"] = f"iid-of-{buyer}"
        racers[index % len(racers)]["answer"][1].append(snapshot)
    return with_race_evidence(
        PACKERS, {"before": before, "after": after, "keys": keys, "racers": racers}
    )


def duplicate_packed_order(report: dict[str, Any]) -> None:
    first, second, *_ = report["scenarios"][PACKERS]["direct"]["4"]["racers"]
    second["answer"][1].append(first["answer"][1][0])
    second["commits"].append(second["commits"][-1])


def lose_packed_order(report: dict[str, Any]) -> None:
    cast = COMPARE.race_cast(STORIES[PACKERS]["cast"], 4)
    clean = packer_round(cast)
    report["scenarios"][PACKERS]["proxy"]["4"] = clean
    packer = clean["racers"][0]
    packer["answer"][1].pop(0)


def shop_report(binding: str) -> dict[str, Any]:
    scenarios: dict[str, Any] = dict.fromkeys(STORIES, {})
    for name, story in STORIES.items():
        wait = story.get("waiting", {})
        if "answer" in wait and f"{binding}.statement" not in wait:
            scenarios[name] = {route: wait["answer"] for route in COMPARE.TRANSPORTS}
            scenarios[name]["state"] = dict.fromkeys(COMPARE.TRANSPORTS, wait["state"])
    for name in SHOP_PLANS:
        story = STORIES[name]
        if f"{binding}.statement" in story.get("waiting", {}):
            continue
        entry: dict[str, Any] = {"state": {}, "keys": {}}
        scenarios[name] = entry
        if story.get("race"):
            for number in range(1, COMPARE.RACE_ROUNDS + 1):
                cast = COMPARE.race_cast(story["cast"], number)
                if cast[0][0] == binding:
                    for route in COMPARE.TRANSPORTS:
                        rounds = entry.setdefault(route, {})
                        if name == PACKERS:
                            rounds[str(number)] = packer_round(cast)
                            continue
                        rounds[str(number)] = purchase_round(
                            name,
                            cast,
                            stock=1 if name in (LAST_COKE, CHECKOUT) else 30,
                            winners=story["answer"]["winners"],
                            refusal=story["answer"].get("refusal"),
                        )
            continue
        for route in COMPARE.TRANSPORTS:
            answer = copy.deepcopy(story["answer"])
            keys = {}
            if name == INVENTORY:
                state = copy.deepcopy(story["state"])

                def iid(key: str) -> str:
                    value = f"iid-of-{key}"
                    keys[value] = key
                    return value

                for store in answer[1]:
                    store[0] = iid(store[0])
                    for item, buyers in store[1]:
                        item["iid"] = iid(item.pop("key"))
                        buyers[:] = [iid(buyer) for buyer in buyers]
                for order in state["orders"]:
                    order["iid"] = iid(order["order"])
                entry.setdefault("before", {})[route] = copy.deepcopy(state)
                entry.setdefault("original_keys", {})[route] = keys.copy()
                entry["keys"][route] = keys
                entry[route] = answer
                entry["state"][route] = state
                continue
            for number, model in enumerate(answer[1]):
                # A listing has no key: its seller and product name it.
                order = model.pop("key", f"{model['type']}-{number}")
                keys[f"iid-of-{order}"] = order
                model["iid"] = f"iid-of-{order}"
                for role, player in model["roles"].items():
                    keys[f"iid-of-{player}"] = player
                    model["roles"][role] = f"iid-of-{player}"
            entry["keys"][route] = keys
            entry[route] = answer
            entry["state"][route] = copy.deepcopy(story["state"])
    return {
        "format": COMPARE.REPORT_FORMAT,
        "binding": binding,
        "program": "scenarios",
        "semantic_profile": EXPECTED["semantic_profile"],
        "server_version": "3.16.0-rc1",
        "scenarios": scenarios,
    }


@pytest.mark.parametrize(
    ("name", "sku", "field", "expected"),
    [
        ("b_bay_clears_its_sold_out_shelf", "pocket-guide", "author", "Mina Reed"),
        ("the_items_nobody_stocks_are_dropped", "coke", "volume", 330),
    ],
)
def test_a_delete_preserves_the_listed_item(
    name: str, sku: str, field: str, expected: str | int
) -> None:
    story = STORIES[name]
    report = shop_report("python")
    state = copy.deepcopy(story["state"])
    report["scenarios"][name]["state"]["direct"] = state
    item = next(row for row in state["catalog"] if row["fields"]["sku"] == sku)
    assert item in story["state"]["catalog"]
    assert item["fields"].pop(field) == expected
    assert COMPARE.scenario_cell(name, story, SHOP_PLANS, report, "direct").startswith(
        "FAIL (state"
    )


def test_models_from_a_statement_without_a_sort_compare_as_a_set() -> None:
    # Noor's delete through Item does not sort, so the paperback may come back first.
    name = "the_items_nobody_stocks_are_dropped"
    report = shop_report("python")
    report["scenarios"][name]["direct"][1].reverse()
    assert COMPARE.scenario_cell(name, STORIES[name], SHOP_PLANS, report, "direct") == "pass"

    # The packers' statement sorts by placement time, so the same swap is a different answer.
    answer = STORIES[name]["answer"]
    swapped = ["models", answer[1][::-1]]
    unsorted, sorting = SHOP_PLANS[name]["noor"], SHOP_PLANS[PACKERS]["hana"]
    assert COMPARE.comparable(swapped, unsorted) == COMPARE.comparable(answer, unsorted)
    assert COMPARE.comparable(swapped, sorting) != COMPARE.comparable(answer, sorting)


@pytest.mark.parametrize(
    "name", ["the_items_nobody_stocks_are_dropped", "b_bay_clears_its_sold_out_shelf"]
)
def test_rust_deletes_require_sorted_or_subtyped_models_on_both_routes(name: str) -> None:
    report = shop_report("rust")
    story = STORIES[name]
    for route in COMPARE.TRANSPORTS:
        assert COMPARE.scenario_cell(name, story, SHOP_PLANS, report, route) == "pass"
        models = report["scenarios"][name][route][1]
        if name == "the_items_nobody_stocks_are_dropped":
            models[0]["type"] = "item"
        else:
            models.reverse()
        assert COMPARE.scenario_cell(name, story, SHOP_PLANS, report, route).startswith("FAIL")


def test_a_statement_marked_as_waiting_requires_an_empty_entry() -> None:
    name = PER_ROW
    report = shop_report("rust")
    report["scenarios"][name] = {}
    story = {**STORIES[name], "waiting": {"rust.statement": "Missing operation"}}
    assert COMPARE.scenario_cell(name, story, SHOP_PLANS, report, "direct") == (
        f"waiting ({story['waiting']['rust.statement']})"
    )
    report["scenarios"][name] = {"direct": ["models", []]}
    assert COMPARE.scenario_cell(name, story, SHOP_PLANS, report, "direct").startswith("FAIL")


def offline_shop_report(binding: str) -> dict[str, Any]:
    """Offline, a program reports the plan bytes of each recorded actor's statements."""
    report = shop_report(binding)
    report.pop("server_version")
    scenarios: dict[str, Any] = {name: {} for name in STORIES}
    for name, actors in SHOP_PLANS.items():
        if f"{binding}.statement" not in STORIES[name].get("waiting", {}):
            scenarios[name] = {"plans": copy.deepcopy(actors)}
    report["scenarios"] = scenarios
    return report


def test_offline_every_sdk_builds_each_actors_recorded_plans(tmp_path: Path) -> None:
    # Every racer of the last Coke builds its own purchase: the actors' plans
    # differ only in the buyer's name, and each must match its own recording.
    reports = [offline_shop_report(sdk) for sdk in COMPARE.BINDINGS]
    summary = COMPARE.compare_reports(write(tmp_path, reports), live=False)
    for sdk in COMPARE.BINDINGS:
        assert f"{LAST_COKE} | {sdk} | pass" in summary["table"]

    plans = reports[0]["scenarios"][LAST_COKE]["plans"]
    plans["jack"] = plans["danial"]
    with pytest.raises(COMPARE.ContractError, match="jack: plan 1 differs from jack's recording"):
        COMPARE.compare_reports(write(tmp_path, reports), live=False)

    del plans["jack"]
    with pytest.raises(COMPARE.ContractError, match="the plans of every recorded actor"):
        COMPARE.compare_reports(write(tmp_path, reports), live=False)


def test_four_clean_shop_reports_pass(tmp_path: Path) -> None:
    reports = [shop_report(sdk) for sdk in COMPARE.BINDINGS]
    summary = COMPARE.compare_reports(write(tmp_path, reports), live=True)
    for sdk in COMPARE.BINDINGS:
        assert f"{ALICE} | {sdk} | pass | pass" in summary["table"]
        assert f"{PACKERS} | {sdk} | pass | pass" in summary["table"]


def test_a_packer_must_take_older_orders_first() -> None:
    reports = {sdk: shop_report(sdk) for sdk in COMPARE.BINDINGS}
    packer = reports["python"]["scenarios"][PACKERS]["direct"]["1"]["racers"][0]
    claims = packer["answer"][1]
    claims.reverse()
    newest, older = (claim["fields"]["order-id"] for claim in claims[:2])
    problems = COMPARE.race_problems(
        PACKERS, STORIES[PACKERS], SHOP_PLANS[PACKERS], reports, "direct"
    )
    took = f"{packer['packer']} (python) took {older} after the newer {newest}"
    assert problems["python"] == f"round 1: {took}"


def match_c_key_lookup_exactly(report: dict[str, Any]) -> None:
    plans = report["scenarios"][ALICE]["plans"]["alice"]
    plan = json.loads(bytes.fromhex(plans[0]))
    keyed = next(p for p in plan["pipeline"][0]["patterns"] if p["kind"] == "isa")
    assert keyed["include_subtypes"] is True
    keyed["include_subtypes"] = False
    plans[0] = COMPARE.canonical_json_bytes(plan).rstrip(b"\n").hex()


def change_c_order_time(report: dict[str, Any]) -> None:
    plans = report["scenarios"][ALICE]["plans"]["alice"]
    plan = json.loads(bytes.fromhex(plans[0]))
    placed_at = next(given for given in plan["given_rows"][0] if given["kind"] == "datetime")
    placed_at["value"] = "2026-12-03T23:59:00"
    plans[0] = COMPARE.canonical_json_bytes(plan).rstrip(b"\n").hex()


@pytest.mark.parametrize(
    ("mutate", "field"),
    [(match_c_key_lookup_exactly, "pipeline"), (change_c_order_time, "given_rows")],
)
def test_offline_a_plan_that_differs_from_its_recording_fails(
    tmp_path: Path, mutate: Callable[[dict[str, Any]], None], field: str
) -> None:
    reports = [offline_shop_report(sdk) for sdk in COMPARE.BINDINGS]
    mutate(next(report for report in reports if report["binding"] == "c"))
    with pytest.raises(COMPARE.ContractError) as error:
        COMPARE.compare_reports(write(tmp_path, reports), live=False)
    assert (
        f"{ALICE} c offline offline: FAIL (alice: plan 1 differs from alice's recording in {field})"
        in str(error.value)
    )


@pytest.mark.parametrize(
    ("scenario", "mutate", "route", "message"),
    [
        (
            ALICE,
            _set(("scenarios", ALICE, "proxy"), ["models", [{"type": "order-line"}]]),
            "proxy",
            "answer",
        ),
        (
            ALICE,
            lambda report: report["scenarios"][ALICE]["state"]["proxy"]["shelf"][0].update(
                stock=29
            ),
            "proxy",
            "state",
        ),
        (
            ALICE,
            _set(("scenarios", ALICE, "direct"), {"error": "connection refused"}),
            "direct",
            "connection refused",
        ),
        (ALICE, lambda report: report["scenarios"].pop(ALICE), "proxy", "missing scenario"),
        (
            PACKERS,
            duplicate_packed_order,
            "direct",
            "round 4: danials-first-coke answered to both hana and leo",
        ),
        (
            PACKERS,
            lambda report: report["scenarios"][PACKERS]["proxy"]["4"]["before"]["orders"][0].update(
                buyer=None
            ),
            "proxy",
            "round 4: order danials-first-coke is missing buyer",
        ),
        (
            PACKERS,
            lose_packed_order,
            "proxy",
            "round 4: unanswered orders ['danials-first-coke']",
        ),
        (
            CHECKOUT,
            lambda report: next(
                row
                for row in report["scenarios"][CHECKOUT]["direct"]["4"]["after"]["balances"]
                if row["person"] == "jack"
            ).update(balance=81),
            "direct",
            "round 4: no lost coin: accounts paid 38, orders cost 19",
        ),
        (
            CHECKOUT,
            lambda report: report["scenarios"][CHECKOUT]["proxy"]["4"]["racers"][1].update(
                answer=["failure", {"code": "internal_failure"}]
            ),
            "proxy",
            "round 4: jack expected one order or ['failure', {'code': 'query_model_exactly_one'}], got ['failure', {'code': 'internal_failure'}]",
        ),
        (
            CHECKOUT,
            _set(
                ("scenarios", CHECKOUT, "direct", "4"),
                purchase_round(
                    CHECKOUT,
                    COMPARE.race_cast(STORIES[CHECKOUT]["cast"], 4),
                    stock=1,
                    winners=2,
                    refusal="query_model_exactly_one",
                ),
            ),
            "direct",
            "round 4: 2 winners ['danial', 'jack'], expected 1",
        ),
        (
            LAST_COKE,
            _set(
                ("scenarios", LAST_COKE, "direct", "4"),
                purchase_round(
                    LAST_COKE, COMPARE.race_cast(STORIES[LAST_COKE]["cast"], 4), stock=1, winners=2
                ),
            ),
            "direct",
            "round 4: 2 winners ['danial', 'jack'], expected 1",
        ),
        (
            TOGETHER,
            lambda report: report["scenarios"][TOGETHER]["direct"]["4"]["after"]["shelf"][0].update(
                stock=29
            ),
            "direct",
            "round 4: no lost unit",
        ),
        (
            TOGETHER,
            lambda report: report["scenarios"][TOGETHER]["proxy"]["4"]["after"]["balances"][
                1
            ].update(balance=62),
            "proxy",
            "round 4: no lost coin",
        ),
        (
            JACK,
            lambda report: report["scenarios"][JACK]["direct"][1][0]["roles"].update(
                product="iid-of-jack"
            ),
            "direct",
            "answer",
        ),
        (
            JACK,
            lambda report: report["scenarios"][JACK]["state"]["proxy"]["balances"].remove(
                {"person": "jack", "balance": 81}
            ),
            "proxy",
            "state",
        ),
        (
            # The insert ran once per drink instead of once per row.
            PER_ROW,
            lambda report: report["scenarios"][PER_ROW]["direct"][1].pop(0),
            "direct",
            "answer",
        ),
        (
            # The put inserted a third listing although two matched.
            PUT_BOTH,
            lambda report: report["scenarios"][PUT_BOTH]["state"]["proxy"]["shelf"].append(
                {"store": "night-owl", "item": "coke", "stock": 0}
            ),
            "proxy",
            "state",
        ),
        (
            INVENTORY,
            lambda report: report["scenarios"][INVENTORY]["direct"][1][0][1].reverse(),
            "direct",
            "answer",
        ),
        (
            INVENTORY,
            lambda report: report["scenarios"][INVENTORY]["proxy"][1][0][1][1][1].clear(),
            "proxy",
            "answer",
        ),
        (
            INVENTORY,
            lambda report: report["scenarios"][INVENTORY]["direct"][1].pop(),
            "direct",
            "answer",
        ),
        (
            INVENTORY,
            lambda report: report["scenarios"][INVENTORY]["proxy"][1][0][1].pop(0),
            "proxy",
            "answer",
        ),
        (
            INVENTORY,
            lambda report: report["scenarios"][INVENTORY]["proxy"][1][0][1][0][0]["fields"].pop(
                "author"
            ),
            "proxy",
            "answer",
        ),
        (
            INVENTORY,
            lambda report: report["scenarios"][INVENTORY]["before"]["direct"]["orders"].clear(),
            "direct",
            "state",
        ),
        (
            # The Book came back without the author it owns.
            PAPERBACK,
            lambda report: report["scenarios"][PAPERBACK]["direct"][1][0]["fields"].pop("author"),
            "direct",
            "answer",
        ),
        (
            # Alice's missing opening date sorted first and she got the bonus.
            BONUS,
            lambda report: report["scenarios"][BONUS]["state"]["direct"]["balances"][0].update(
                balance=15
            ),
            "direct",
            "state",
        ),
    ],
)
def test_shop_scenario_names_the_failing_cell(
    tmp_path: Path,
    scenario: str,
    mutate: Callable[[dict[str, Any]], None],
    route: str,
    message: str,
) -> None:
    reports = [shop_report(sdk) for sdk in COMPARE.BINDINGS]
    error = reject_one_changed_report(tmp_path, reports, mutate)
    assert f"{scenario} c {route} 3.16.0-rc1: FAIL ({message}" in str(error)


@pytest.mark.parametrize("sent", [["pay"], ["pay", "order"], ["pay", "take", "order"]])
def test_a_refused_buyer_sends_exactly_the_payment_and_the_take(sent: list[str]) -> None:
    reports = {sdk: shop_report(sdk) for sdk in COMPARE.BINDINGS}
    racers = reports["python"]["scenarios"][CHECKOUT]["direct"]["1"]["racers"]
    racer = next(r for r in racers if r["sdk"] == "python" and r["answer"][0] == "failure")
    statements = ("pay", "take", "order")
    plans = SHOP_PLANS[CHECKOUT][racer["buyer"]]
    shapes: dict[str, str] = dict(zip(statements, map(COMPARE.shop_shape, plans)))
    racer["commits"][-1]["writes"] = [shapes[statement] for statement in sent]
    problems = COMPARE.race_problems(
        CHECKOUT, STORIES[CHECKOUT], SHOP_PLANS[CHECKOUT], reports, "direct"
    )
    assert problems["python"].endswith("provider results do not match the expected statements")


@pytest.mark.parametrize("name", [TOGETHER, LAST_COKE, CHECKOUT, PACKERS])
@pytest.mark.parametrize("route", COMPARE.TRANSPORTS)
@pytest.mark.parametrize("fault", ["serial", "idle"])
def test_each_race_requires_execution_and_overlap(
    tmp_path: Path, name: str, route: str, fault: str
) -> None:
    reports = [shop_report(sdk) for sdk in COMPARE.BINDINGS]
    first_round = reports[0]["scenarios"][name][route]["1"]
    racers = first_round["racers"]
    first, second = (r["packer" if name == PACKERS else "buyer"] for r in racers[:2])
    if fault == "serial":
        racers[1].update(release_ns=110, first_answer_ns=120)
        message = f"{second} (node) released after {first} (python) answered"
    elif route == "direct":
        racers[1]["commits"][-1]["writes"] = []
        message = f"round 1: {second} (node): provider results do not match the expected statements"
    else:
        first_round["exchanges"].pop()
        expected = len(racers) + STORIES[name]["answer"].get("open_orders", 0)
        message = f"{expected - 1} terminal proxy exchanges, expected {expected}"
    with pytest.raises(COMPARE.ContractError) as error:
        COMPARE.compare_reports(write(tmp_path, reports), live=True)
    assert any(
        f"{name} node {route} 3.16.0-rc1: FAIL" in line and message in line
        for line in str(error.value).splitlines()
    )


@pytest.mark.parametrize("route", COMPARE.TRANSPORTS)
@pytest.mark.parametrize("contended", [0, 1, 6, 7])
def test_python_must_contend_in_half_its_own_rounds(route: str, contended: int) -> None:
    story = STORIES[LAST_COKE]
    reports = {sdk: shop_report(sdk) for sdk in COMPARE.BINDINGS}
    for report in reports.values():
        for number, rnd in report["scenarios"][LAST_COKE][route].items():
            if int(number) <= contended:
                continue
            for racer in rnd["racers"]:
                if racer["sdk"] == "python" and racer["conflicts"]:
                    racer.update(conflicts=0, attempts=1)
                    racer["commits"] = [c for c in racer["commits"] if "conflict" not in c]
                    rnd["exchanges"].remove("STC2")
    problems = COMPARE.race_problems(LAST_COKE, story, SHOP_PLANS[LAST_COKE], reports, route)
    assert problems == (
        {}
        if contended == 7
        else {"python": f"python contended in {contended} of 14 rounds, needs 7"}
    )


@pytest.mark.parametrize("route", COMPARE.TRANSPORTS)
def test_one_conflict_counts_for_both_racers_in_a_pair(
    monkeypatch: pytest.MonkeyPatch, route: str
) -> None:
    monkeypatch.setattr(COMPARE, "RACE_ROUNDS", 1)
    reports = {sdk: shop_report(sdk) for sdk in COMPARE.BINDINGS}
    racers = reports["python"]["scenarios"][TOGETHER][route]["1"]["racers"]
    assert [(r["sdk"], r["conflicts"]) for r in racers] == [("python", 0), ("node", 1)]
    problems = COMPARE.race_problems(
        TOGETHER, STORIES[TOGETHER], SHOP_PLANS[TOGETHER], reports, route
    )
    assert not problems


@pytest.mark.parametrize("name", [LAST_COKE, PACKERS])
def test_proxy_conflict_total_must_match_the_proxy_log(name: str) -> None:
    reports = {sdk: shop_report(sdk) for sdk in COMPARE.BINDINGS}
    rnd = reports["python"]["scenarios"][name]["proxy"]["5"]
    rnd["racers"][1]["conflicts"] -= 1
    problems = COMPARE.race_problems(name, STORIES[name], SHOP_PLANS[name], reports, "proxy")
    assert set(problems.values()) == {"round 5: racers report 6 conflicts, the proxy logged 7"}
