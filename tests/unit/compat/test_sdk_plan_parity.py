"""Only run-recorded IIDs may vary in cross-binding canonical plan twins."""

from __future__ import annotations

import copy
import json
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "scripts/ci"))
from scripts.ci import sdk_plan_parity as parity  # noqa: E402


def test_exchange_recorder_rejects_duplicate_calls_and_extra_io(tmp_path: Path) -> None:
    policy = {"timeout_milliseconds": 10}
    recorder = parity.WitnessRecorder(
        tmp_path / "witness.json",
        "queries",
        "python",
        "typedb-3.13.6/v1",
        caller=policy,
        session=policy,
    )
    recorder.mark("terminals.one")
    recorder.exchange(b"actual-first-request")
    with pytest.raises(parity.ContractError, match="plan_extra_exchange"):
        recorder.exchange(b"unexpected-second-request")
    with pytest.raises(parity.ContractError, match="plan_witness_call"):
        recorder.mark("terminals.one")
    recorder.stop()
    recorder.exchange(b"unselected-cleanup")
    assert len(recorder.value["calls"]["terminals.one"]["requests"]) == 1


def test_only_run_recorded_named_iids_change_and_reincarnations_keep_their_identity() -> None:
    records = parity.iid_records({"query-ada": ["0x01", "0x02"]}, {"query-ada"})
    value = {
        "plans": [{"iid": "0x01", "caller_value": "Ada"}, {"iid": "0x02"}],
        "capabilities": ["query.given"],
        "limits": {"items": 42},
    }
    assert parity.logical_iids(value, records) == {
        "plans": [
            {"iid": "@record/query-ada", "caller_value": "Ada"},
            {"iid": "@record/query-ada"},
        ],
        "capabilities": ["query.given"],
        "limits": {"items": 42},
    }
    with pytest.raises(parity.ContractError, match="plan_unknown_iid"):
        parity.logical_iids({"iid": "0x99"}, records)
    with pytest.raises(parity.ContractError, match="plan_record_identity"):
        parity.iid_records({"unknown-record": ["0x01"]}, {"query-ada"})
    with pytest.raises(parity.ContractError, match="plan_record_identity"):
        parity.iid_records(
            {"query-ada": ["0x01"], "query-dana": ["0x01"]}, {"query-ada", "query-dana"}
        )


def test_exchange_capture_keeps_plan_content_and_statement_order() -> None:
    plan = {
        "format": "typebridge.query-plan/v3",
        "pipeline": [{"kind": "match"}, {"kind": "fetch"}],
        "required_capabilities": ["query.given"],
        "given_rows": [[{"kind": "string", "value": "0x01"}]],
    }
    request = {
        "advertisement": "transport-identity",
        "expires_at_unix_ms": 2,
        "format": "typebridge.query-remote-request/v3",
        "kind": "read",
        "limits": {"max_items": 23},
        "nonce": "transport-nonce",
        "prepared_at_unix_ms": 1,
        "plans": [
            {"plan_bytes": parity.canonical_json_bytes(plan).removesuffix(b"\n").hex(), "rows": []}
        ],
    }
    stack = parity.exchange_stack(json.dumps(request).encode())
    assert stack == [{"plan": plan, "rows": []}]
    logical = parity.logical_iids(stack, {"0x01": "query-ada"})
    reordered = copy.deepcopy(logical)
    reordered[0]["plan"]["pipeline"].reverse()
    assert parity.canonical_json_bytes(reordered) != parity.canonical_json_bytes(logical)
    changed = copy.deepcopy(logical)
    changed[0]["plan"]["required_capabilities"] = ["query.other"]
    assert parity.canonical_json_bytes(changed) != parity.canonical_json_bytes(logical)
    hydration = {"source_plan": 0, "source_column": 0, "provider_bytes": 4096}
    request["plans"].append(request["plans"][0] | {"hydration": hydration})
    captured = parity.exchange_stack(json.dumps(request).encode())
    assert captured[1]["hydration"] == hydration
    request["plans"][1]["hydration"] = hydration | {"source_plan": 1}
    with pytest.raises(parity.ContractError, match="plan_exchange_shape"):
        parity.exchange_stack(json.dumps(request).encode())
    request["plans"].pop()
    request["plans"][0]["plan_bytes"] = "7B7D"
    with pytest.raises(parity.ContractError, match="plan_exchange_bytes"):
        parity.exchange_stack(json.dumps(request).encode())


def test_advertisement_identity_matches_the_retained_core_capture() -> None:
    directory = ROOT / "tests/contracts/sdk_conformance/parity/oracle-answers/wire/page-with-total"
    advertisement = (directory / "advertisement.json").read_bytes().removesuffix(b"\n")
    request = json.loads((directory / "request.json").read_bytes())
    assert parity.advertisement_digest(advertisement) == request["advertisement"]


def test_transport_budgets_are_checked_independently_from_the_plan_twin() -> None:
    policy = {
        "timeout_milliseconds": 30,
        "items": 10,
        "bytes": 1000,
        "graph_nodes": 20,
        "attribute_values": 30,
        "collection_members": 40,
        "role_players": 50,
        "statements": None,
    }
    advertisement = parity.canonical_json_bytes({"answer_limits": {"items": 7}}).removesuffix(b"\n")
    plan = {"format": "typebridge.query-plan/v3", "pipeline": []}
    limits = {
        "deadline_ms": 25,
        "max_items": 7,
        "max_bytes": 1000,
        "max_graph_nodes": 20,
        "max_attribute_values": 30,
        "max_collection_members": 40,
        "max_role_players": 50,
        "max_read_statements": 3,
        "max_staged_plans": 64,
        "max_write_statements": 256,
    }
    request = {
        "format": "typebridge.query-remote-request/v3",
        "kind": "read",
        "advertisement": parity.advertisement_digest(advertisement),
        "nonce": "test-nonce-00000001",
        "prepared_at_unix_ms": 1000,
        "expires_at_unix_ms": 61_000,
        "limits": limits,
        "plans": [
            {"plan_bytes": parity.canonical_json_bytes(plan).removesuffix(b"\n").hex(), "rows": []}
        ],
    }

    def evidence(value: dict, advertisement_bytes: bytes = advertisement) -> dict:
        return {
            "request_hex": json.dumps(value).encode().hex(),
            "advertisement_hex": advertisement_bytes.hex(),
            "caller": policy,
            "session": policy,
            "proxy_defaults": policy,
            "caller_deadline_ms": 27,
        }

    assert parity.checked_exchange(evidence(request)) == [{"plan": plan, "rows": []}]
    hydration_advertisement = parity.canonical_json_bytes(
        {"answer_limits": {"items": 7}, "capabilities": ["query.stage.hydration-v1"]}
    ).removesuffix(b"\n")
    hydrated = copy.deepcopy(request)
    hydrated["advertisement"] = parity.advertisement_digest(hydration_advertisement)
    hydrated["limits"]["max_read_statements"] = 4096
    source = {"source_plan": 0, "source_column": 0}
    hydrated["plans"].append(
        hydrated["plans"][0] | {"hydration": source | {"provider_bytes": 1000}}
    )
    assert (
        parity.checked_exchange(evidence(hydrated, hydration_advertisement))[1]["hydration"]
        == source
    )
    unadvertised = hydrated | {"advertisement": parity.advertisement_digest(advertisement)}
    with pytest.raises(parity.ContractError, match="plan_envelope_capability"):
        parity.checked_exchange(evidence(unadvertised))
    hydrated["plans"][1]["hydration"]["provider_bytes"] = 999
    with pytest.raises(parity.ContractError, match="plan_envelope_budget"):
        parity.checked_exchange(evidence(hydrated, hydration_advertisement))
    shorter_admission = copy.deepcopy(request)
    shorter_admission["limits"]["admission_window_milliseconds"] = 17
    shorter_admission["expires_at_unix_ms"] = 1017
    assert parity.checked_exchange(evidence(shorter_admission)) == [{"plan": plan, "rows": []}]
    tighter_advertisement = parity.canonical_json_bytes(
        {"answer_limits": {"items": 7}, "admission_window_milliseconds": 16}
    ).removesuffix(b"\n")
    shorter_admission["advertisement"] = parity.advertisement_digest(tighter_advertisement)
    with pytest.raises(parity.ContractError, match="plan_envelope_deadline"):
        parity.checked_exchange(evidence(shorter_admission, tighter_advertisement))
    shorter_admission["limits"]["admission_window_milliseconds"] = 16
    shorter_admission["expires_at_unix_ms"] = 1016
    assert parity.checked_exchange(evidence(shorter_admission, tighter_advertisement)) == [
        {"plan": plan, "rows": []}
    ]
    for window in (0, -1, False, "17", 60_001, 2**64):
        changed = copy.deepcopy(request)
        changed["limits"]["admission_window_milliseconds"] = window
        if type(window) is int:
            changed["expires_at_unix_ms"] = 1000 + window
        with pytest.raises(parity.ContractError, match="plan_envelope_deadline"):
            parity.checked_exchange(evidence(changed))
    for expiry in (1025, 60_999, 61_001):
        changed = copy.deepcopy(request)
        changed["expires_at_unix_ms"] = expiry
        with pytest.raises(parity.ContractError, match="plan_envelope_deadline"):
            parity.checked_exchange(evidence(changed))
    for field, value, code in [
        ("max_items", 8, "plan_envelope_budget"),
        ("deadline_ms", 0, "plan_envelope_deadline"),
        ("deadline_ms", 28, "plan_envelope_deadline"),
    ]:
        changed = copy.deepcopy(request)
        changed["limits"][field] = value
        with pytest.raises(parity.ContractError, match=code):
            parity.checked_exchange(evidence(changed))
    for field, value in [("kind", "write"), ("advertisement", "0" * 64)]:
        changed = copy.deepcopy(request)
        changed[field] = value
        with pytest.raises(parity.ContractError, match="plan_envelope_identity"):
            parity.checked_exchange(evidence(changed))
    for field in ("prepared_at_unix_ms", "expires_at_unix_ms"):
        for value in ("1000", False, -1, 2**64):
            changed = copy.deepcopy(request)
            changed[field] = value
            with pytest.raises(parity.ContractError, match="plan_envelope_deadline"):
                parity.checked_exchange(evidence(changed))


def test_binding_alpha_renaming_is_bijective_and_keeps_all_semantic_values() -> None:
    plan = {
        "bindings": [{"id": 8, "variable": "person"}, {"id": 3, "variable": "score"}],
        "given_rows": [[{"kind": "long", "value": "8"}]],
        "output": {"kind": "rows", "columns": [8]},
        "pipeline": [
            {
                "kind": "match",
                "patterns": [
                    {"kind": "has", "owner": 8, "attribute": 3, "attribute_id": "score"},
                    {
                        "kind": "value",
                        "left": {"kind": "binding", "binding": 3},
                        "right": {"kind": "input", "column": 8},
                        "comparator": "gte",
                    },
                ],
            }
        ],
    }
    renamed = copy.deepcopy(plan)
    renamed["bindings"] = [{"id": 99, "variable": "other"}, {"id": 10, "variable": "value"}]
    renamed["output"]["columns"] = [99]
    renamed["pipeline"][0]["patterns"][0].update(owner=99, attribute=10)
    renamed["pipeline"][0]["patterns"][1]["left"]["binding"] = 10
    actual = parity.alpha_bindings(plan)
    assert actual == parity.alpha_bindings(renamed)
    assert actual["given_rows"] == plan["given_rows"]
    assert actual["pipeline"][0]["patterns"][1]["right"]["column"] == 8
    for bad in [
        [{"id": 8, "variable": "same"}, {"id": 3, "variable": "same"}],
        [{"id": 8, "variable": "a"}, {"id": 8, "variable": "b"}],
        [{"id": 8, "variable": "a"}],
    ]:
        with pytest.raises(parity.ContractError, match="plan_binding_identity"):
            parity.alpha_bindings(plan | {"bindings": bad})


def test_native_trace_capture_keeps_plan_order_and_requires_valid_frames(tmp_path: Path) -> None:
    trace = tmp_path / "native.jsonl"
    output = tmp_path / "witness.json"
    plan = {
        "format": "typebridge.query-plan/v3",
        "managed_semantics": {"semantic_profile": "typedb-3.13.6/v1"},
        "bindings": [{"id": 0, "variable": "person"}],
        "pipeline": [],
        "output": {"kind": "rows", "columns": [0]},
    }
    trace.write_text(
        "\n".join(
            json.dumps(
                {
                    "call": "person.first",
                    "plans": [plan | {"operation": {"kind": kind}}],
                }
            )
            for kind in ("count", "rows")
        )
    )
    dependency = {"source_plan": 1, "source_column": 0, "provider_bytes": 0}
    with trace.open("a") as captured:
        captured.write(
            "\n"
            + json.dumps(
                {
                    "call": "person.first",
                    "plans": [plan | {"operation": {"kind": "rows"}}],
                    "hydration": dependency,
                }
            )
        )
    parity.native_witness("models", "typedb-3.13.6/v1", "python", trace, output)
    witness = json.loads(output.read_text())
    calls = parity.witness_calls(witness, "models", "typedb-3.13.6/v1", "python")
    assert [entry["plan"]["operation"]["kind"] for entry in calls["person.first"]] == [
        "count",
        "rows",
        "rows",
    ]
    assert calls["person.first"][-1]["hydration"] == dependency
    for malformed in (None, [], "typedb-3.13.6/v1"):
        changed = copy.deepcopy(witness)
        changed["calls"]["person.first"]["plans"][0]["managed_semantics"] = malformed
        with pytest.raises(parity.ContractError, match="plan_witness_profile"):
            parity.witness_calls(changed, "models", "typedb-3.13.6/v1", "python")
    with pytest.raises(FileExistsError):
        parity.native_witness("models", "typedb-3.13.6/v1", "python", trace, output)
    trace.write_text(json.dumps({"call": "unknown\ncall", "plans": []}))
    with pytest.raises(parity.ContractError, match="plan_trace_frame"):
        parity.native_witness("models", "typedb-3.13.6/v1", "python", trace, tmp_path / "bad.json")


def test_native_identities_keep_the_measured_write_stack(tmp_path: Path) -> None:
    profile = "typedb-3.13.6/v1"
    plan = {
        "format": "typebridge.query-plan/v3",
        "managed_semantics": {"semantic_profile": profile},
        "bindings": [{"id": 0, "variable": "counter"}],
        "pipeline": [{"kind": "match", "patterns": [{"kind": "iid", "binding": 0, "iid": "0x01"}]}],
        "output": {"kind": "rows", "columns": [0]},
    }
    identities = tmp_path / "records.jsonl"
    identities.write_text(json.dumps(["counter-left", "0x01"]) + "\n")
    trace = tmp_path / "update.jsonl"
    trace.write_text(json.dumps({"call": "unkeyed_entity_iid_lifecycle.update", "plans": [plan]}))
    output = tmp_path / "witness.json"
    parity.native_witness("models", profile, "c", trace, output, identities=identities)
    value = json.loads(output.read_text())
    assert value["records"] == {"counter-left": ["0x01"]}
    calls = parity.witness_calls(value, "models", profile, "c")
    assert (
        calls["unkeyed_entity_iid_lifecycle.update"][0]["plan"]["pipeline"][0]["patterns"][0]["iid"]
        == "@record/counter-left"
    )
    identities.write_text(json.dumps(["unknown-record", "0x01"]))
    with pytest.raises(parity.ContractError, match="plan_record_identity"):
        parity.native_witness(
            "models", profile, "c", trace, tmp_path / "bad-identity.json", identities=identities
        )


def test_a_traced_call_joins_the_producers_own_witness(tmp_path: Path) -> None:
    # Queries producers witness their proxy exchanges themselves; a step call
    # comes from the capture build's trace, and one witness holds both.
    profile = "typedb-3.13.6/v1"
    plan = {
        "format": "typebridge.query-plan/v3",
        "managed_semantics": {"semantic_profile": profile},
        "bindings": [{"id": 0, "variable": "person"}],
        "pipeline": [{"kind": "match", "patterns": [{"kind": "iid", "binding": 0, "iid": "0x01"}]}],
        "output": {"kind": "rows", "columns": [0]},
    }
    produced = tmp_path / "python-exchange.json"
    produced.write_text(
        json.dumps(
            {
                "format": parity.FORMAT,
                "suite": "queries",
                "binding": "python",
                "semantic_profile": profile,
                "records": {"query-ada": ["0x01"]},
                "calls": {"terminals.one": {"source": "trace", "plans": [plan]}},
            }
        )
    )
    trace = tmp_path / "python-native.jsonl"
    output = tmp_path / "python.json"
    parity.native_witness("queries", profile, "python", trace, output, exchange=produced)
    assert json.loads(output.read_text())["calls"].keys() == {"terminals.one"}
    trace.write_text(json.dumps({"call": "structured_query_diagnostic.one", "plans": [plan]}))
    merged = tmp_path / "merged.json"
    parity.native_witness("queries", profile, "python", trace, merged, exchange=produced)
    calls = parity.witness_calls(json.loads(merged.read_text()), "queries", profile, "python")
    assert calls.keys() == {"terminals.one", "structured_query_diagnostic.one"}
    pattern = calls["structured_query_diagnostic.one"][0]["plan"]["pipeline"][0]["patterns"][0]
    assert pattern["iid"] == "@record/query-ada"
    trace.write_text(json.dumps({"call": "terminals.one", "plans": [plan]}))
    with pytest.raises(parity.ContractError, match="plan_witness_call"):
        parity.native_witness(
            "queries", profile, "python", trace, tmp_path / "twice.json", exchange=produced
        )


def test_a_legacy_witness_keeps_only_the_calls_its_binding_still_covers(tmp_path: Path) -> None:
    # C still witnesses `terminals.one` on its legacy consumer, but the
    # bindings that moved it to steps own its twin; the cardinality
    # diagnostic stays C's too.
    profile = "typedb-3.13.6/v1"
    coverage = json.loads(
        (ROOT / "tests/contracts/sdk_conformance/queries/plans/coverage.json").read_text()
    )["observations"]
    assert "c" not in coverage["terminals"]["bindings"]
    assert "bindings" not in coverage["structured_query_diagnostic"]
    plan = {
        "format": "typebridge.query-plan/v3",
        "managed_semantics": {"semantic_profile": profile},
        "bindings": [{"id": 0, "variable": "person"}],
        "pipeline": [{"kind": "match", "patterns": [{"kind": "iid", "binding": 0, "iid": "0x01"}]}],
        "output": {"kind": "rows", "columns": [0]},
    }
    produced = tmp_path / "c-exchange.json"
    produced.write_text(
        json.dumps(
            {
                "format": parity.FORMAT,
                "suite": "queries",
                "binding": "c",
                "semantic_profile": profile,
                "records": {"query-ada": ["0x01"]},
                "calls": {
                    name: {"source": "trace", "plans": [plan]}
                    for name in ("terminals.one", "structured_query_diagnostic.one")
                },
            }
        )
    )
    output = tmp_path / "c.json"
    parity.native_witness(
        "queries", profile, "c", tmp_path / "c-native.jsonl", output, exchange=produced
    )
    assert json.loads(output.read_text())["calls"].keys() == {"structured_query_diagnostic.one"}


def test_plan_comparator_requires_every_binding_and_the_exact_committed_bytes(
    tmp_path: Path,
) -> None:
    suite = "queries"
    profile = "typedb-3.13.6/v1"
    directory = tmp_path / "tests/contracts/sdk_conformance" / suite
    directory.mkdir(parents=True)
    (directory / "journey.json").write_text(
        json.dumps({"create_order": ["query-ada"], "expected_observations": ["terminals"]})
    )
    twins = directory / "plans/typedb-3.13.6_v1"
    twins.mkdir(parents=True)
    plan = {
        "format": "typebridge.query-plan/v3",
        "managed_semantics": {"semantic_profile": profile},
        "bindings": [{"id": 5, "variable": "person"}],
        "output": {"kind": "rows", "columns": [5]},
        "pipeline": [{"kind": "match", "patterns": [{"kind": "iid", "binding": 5, "iid": "0x01"}]}],
    }
    paths = {}
    for binding in parity.BINDINGS:
        value = {
            "format": parity.FORMAT,
            "suite": suite,
            "binding": binding,
            "semantic_profile": profile,
            "records": {"query-ada": ["0x01"]},
            "calls": {"terminals.one": {"source": "trace", "plans": [plan]}},
        }
        paths[binding] = tmp_path / f"{binding}.json"
        paths[binding].write_bytes(parity.canonical_json_bytes(value))
    canonical = parity.logical_iids(
        [{"plan": parity.alpha_bindings(plan), "rows": []}], {"0x01": "query-ada"}
    )
    (twins / "terminals.one.json").write_bytes(parity.canonical_json_bytes(canonical))
    coverage = {
        "format": "typebridge.sdk-plan-coverage/v1",
        "suite": suite,
        "observations": {"terminals": {"kind": "native", "calls": ["terminals.one"]}},
    }
    coverage_path = directory / "plans/coverage.json"
    coverage_path.write_text(json.dumps(coverage))
    assert parity.compare_twins(suite, profile, paths, root=tmp_path)["calls"] == 1
    coverage["observations"]["terminals"]["calls"] = ["terminals.count"]
    coverage_path.write_text(json.dumps(coverage))
    with pytest.raises(parity.ContractError, match="plan_coverage_inventory"):
        parity.compare_twins(suite, profile, paths, root=tmp_path)
    coverage_path.unlink()
    with pytest.raises(parity.ContractError, match="invalid_source_file"):
        parity.compare_twins(suite, profile, paths, root=tmp_path)
    coverage["observations"]["terminals"]["calls"] = ["terminals.one"]
    coverage_path.write_text(json.dumps(coverage))
    with pytest.raises(parity.ContractError, match="plan_witness_bindings"):
        parity.compare_twins(suite, profile, {"rust": paths["rust"]}, root=tmp_path)
    (twins / "terminals.one.json").write_text("[]\n")
    with pytest.raises(parity.ContractError, match="plan_twin_drift"):
        parity.compare_twins(suite, profile, paths, root=tmp_path)
    assert parity.agreed_plan_stacks(suite, profile, paths, root=tmp_path) == {
        "terminals.one": canonical
    }
    value = json.loads(paths["node"].read_text())
    value["calls"]["terminals.one"]["plans"][0]["output"]["columns"] = []
    paths["node"].write_text(json.dumps(value))
    with pytest.raises(parity.ContractError, match="plan_binding_drift"):
        parity.agreed_plan_stacks(suite, profile, paths, root=tmp_path)
    value["calls"]["terminals.one"]["plans"][0]["pipeline"][0]["patterns"][0]["iid"] = "0x99"
    paths["node"].write_text(json.dumps(value))
    with pytest.raises(parity.ContractError, match="plan_unknown_iid"):
        parity.compare_twins(suite, profile, paths, root=tmp_path)


def test_binding_scoped_twins_keep_shared_manager_calls_required_in_every_sdk(
    tmp_path: Path,
) -> None:
    suite = "models"
    profile = "typedb-3.13.6/v1"
    directory = tmp_path / "tests/contracts/sdk_conformance/models"
    twins = directory / "plans/typedb-3.13.6_v1"
    twins.mkdir(parents=True)
    (directory / "journey.json").write_text(
        json.dumps(
            {"create_order": ["counter-left"], "expected_observations": ["shared", "returning"]}
        )
    )
    plan = {
        "format": "typebridge.query-plan/v3",
        "managed_semantics": {"semantic_profile": profile},
        "bindings": [{"id": 0, "variable": "counter"}],
        "output": {"kind": "rows", "columns": [0]},
        "pipeline": [{"kind": "match", "patterns": [{"kind": "iid", "binding": 0, "iid": "0x01"}]}],
    }
    canonical = parity.logical_iids(
        [{"plan": parity.alpha_bindings(plan), "rows": []}], {"0x01": "counter-left"}
    )
    paths = {}
    for binding in parity.BINDINGS:
        calls = {"shared.one": {"source": "trace", "plans": [plan]}}
        if binding != "c":
            calls["returning.one"] = {"source": "trace", "plans": [plan]}
        value = {
            "format": parity.FORMAT,
            "suite": suite,
            "binding": binding,
            "semantic_profile": profile,
            "records": {"counter-left": ["0x01"]},
            "calls": calls,
        }
        paths[binding] = tmp_path / f"{binding}.json"
        paths[binding].write_bytes(parity.canonical_json_bytes(value))
    for call in ("shared.one", "returning.one"):
        (twins / f"{call}.json").write_bytes(parity.canonical_json_bytes(canonical))
    coverage = {
        "format": "typebridge.sdk-plan-coverage/v1",
        "suite": suite,
        "observations": {
            "shared": {"kind": "native", "calls": ["shared.one"]},
            "returning": {
                "kind": "native",
                "calls": ["returning.one"],
                "bindings": ["python", "node", "rust"],
            },
        },
    }
    coverage_path = directory / "plans/coverage.json"
    coverage_path.write_text(json.dumps(coverage))
    assert parity.compare_twins(suite, profile, paths, root=tmp_path)["calls"] == 2
    original = paths["c"].read_bytes()
    value = json.loads(original)
    value["calls"]["shared.one"]["plans"].append(plan)
    paths["c"].write_bytes(parity.canonical_json_bytes(value))
    with pytest.raises(parity.ContractError, match="plan_manager_count"):
        parity.compare_twins(suite, profile, paths, root=tmp_path)
    paths["c"].write_bytes(original)
    value = json.loads(original)
    value["calls"] = {"unexpected.one": value["calls"]["shared.one"]}
    paths["c"].write_bytes(parity.canonical_json_bytes(value))
    with pytest.raises(parity.ContractError, match="plan_coverage_inventory"):
        parity.compare_twins(suite, profile, paths, root=tmp_path)
    paths["c"].write_bytes(original)
    del coverage["observations"]["returning"]["bindings"]
    coverage_path.write_text(json.dumps(coverage))
    with pytest.raises(parity.ContractError, match="plan_coverage_inventory"):
        parity.compare_twins(suite, profile, paths, root=tmp_path)


def test_a_binding_no_coverage_names_witnesses_no_call() -> None:
    # C copies the models journey and names no plan twin until its lanes
    # move to steps; its witness is empty, and an empty witness elsewhere
    # still fails the coverage check.
    profile = "typedb-3.13.6/v1"
    coverage = json.loads(
        (ROOT / "tests/contracts/sdk_conformance/models/plans/coverage.json").read_text()
    )["observations"]
    assert all(
        "c" not in entry.get("bindings", ["c"])
        for entry in coverage.values()
        if entry["kind"] == "native"
    )
    witness = {
        "format": parity.FORMAT,
        "suite": "models",
        "binding": "c",
        "semantic_profile": profile,
        "records": {},
        "calls": {},
    }
    assert parity.witness_calls(witness, "models", profile, "c") == {}
