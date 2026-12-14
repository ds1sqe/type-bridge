"""Provider-free tests for the Models report assembler."""

from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[3]
CI = ROOT / "scripts/ci"
ASSEMBLER_PATH = CI / "sdk_models_assemble.py"
FRAGMENT_LANES = {
    ("complete_connection_policy", "direct_runtime"),
    ("data_operation_cancellation", "direct_runtime"),
    ("data_operation_resource_limits", "direct_runtime"),
    ("data_operation_structured_diagnostic", "diagnostic"),
    ("projected_constraint_validation", "diagnostic"),
    ("projection_evidence_integrity", "diagnostic"),
    ("token_package_fencing", "diagnostic"),
}


def _load_assembler():
    sys.path.insert(0, str(CI))
    spec = importlib.util.spec_from_file_location("sdk_models_assembler", ASSEMBLER_PATH)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


assembler = _load_assembler()


def _inputs(binding: str = "rust"):
    contracts = assembler.conformance.load_contracts()
    proof = {lane: contracts.observations[lane[0]] for lane in FRAGMENT_LANES}
    live_lanes = sorted(
        {(observation_ref, proof_kind) for _, proof_kind, observation_ref in contracts.selected}
        - FRAGMENT_LANES
    )
    live = {
        "format": assembler.LIVE_FORMAT,
        "binding": binding,
        "semantic_profile": assembler.SEMANTIC_PROFILE,
        "producer": contracts.report_producers[binding]["id"],
        "semantic_fingerprint": contracts.semantic_fingerprint,
        "projection_fingerprint": contracts.projection_fingerprints[binding],
        "results": [
            {
                "observation_ref": observation_ref,
                "proof_kind": proof_kind,
                "outcome": "passed",
                # A producer reports the journey less its binding's gaps.
                "observation": assembler.conformance._less_gaps(
                    contracts, observation_ref, contracts.observations[observation_ref], binding
                ),
            }
            for observation_ref, proof_kind in live_lanes
        ],
    }
    return (contracts, proof, live)


def test_assembler_builds_one_comparator_valid_exact_19_row_report() -> None:
    contracts, proof, live = _inputs()
    report = assembler.assemble_report(
        live, binding="rust", contracts=contracts, proof_observations=proof
    )
    assert len(live["results"]) == 12
    assert len(report["results"]) == 19
    assert report["fixture"]["projection_target"] == "rust"
    assembler.conformance._validate_report(
        assembler.conformance.LoadedJson(
            path=Path("rust-models.json"),
            raw=assembler.conformance.canonical_json_bytes(report),
            value=report,
        ),
        contracts,
    )


def test_assembler_rejects_missing_live_lane_and_fragment_overlap() -> None:
    contracts, proof, live = _inputs()
    live["results"].pop()
    with pytest.raises(assembler.AssemblyError) as missing:
        assembler.assemble_report(
            live, binding="rust", contracts=contracts, proof_observations=proof
        )
    assert missing.value.code == "live_lane_coverage_mismatch"
    contracts, proof, live = _inputs()
    overlap = (live["results"][0]["observation_ref"], live["results"][0]["proof_kind"])
    proof[overlap] = live["results"][0]["observation"]
    with pytest.raises(assembler.AssemblyError) as rejected:
        assembler.assemble_report(
            live, binding="rust", contracts=contracts, proof_observations=proof
        )
    assert rejected.value.code == "unexpected_live_lane"


def test_assembler_source_cannot_import_expected_journey_objects() -> None:
    source = ASSEMBLER_PATH.read_text(encoding="utf-8")
    assert "expected_observations" not in source
    assert "contracts.observations" not in source


def test_report_publication_is_create_new_and_leaves_no_temporary_file(tmp_path: Path) -> None:
    destination = tmp_path / "rust-models.json"
    assembler._publish(destination, {"status": "passed"})
    assert destination.read_bytes() == b'{"status":"passed"}\n'
    assert list(tmp_path.iterdir()) == [destination]
    with pytest.raises(assembler.AssemblyError) as rejected:
        assembler._publish(destination, {"status": "replaced"})
    assert rejected.value.code == "report_publication_failed"
    assert destination.read_bytes() == b'{"status":"passed"}\n'
    assert list(tmp_path.iterdir()) == [destination]


def test_composition_reuses_five_lanes_and_requires_seven_supplement_lanes() -> None:
    contracts = assembler.conformance.load_contracts()
    binding = "rust"
    supplement_lanes = sorted(
        {(observation_ref, proof_kind) for _, proof_kind, observation_ref in contracts.selected}
        - FRAGMENT_LANES
        - assembler.REUSED_LANES
    )
    supplement = {
        "format": assembler.SUPPLEMENT_FORMAT,
        "binding": binding,
        "semantic_profile": assembler.SEMANTIC_PROFILE,
        "producer": contracts.report_producers[binding]["id"],
        "semantic_fingerprint": contracts.semantic_fingerprint,
        "projection_fingerprint": contracts.projection_fingerprints[binding],
        "results": [
            {
                "observation_ref": observation_ref,
                "proof_kind": proof_kind,
                "outcome": "passed",
                "observation": contracts.observations[observation_ref],
            }
            for observation_ref, proof_kind in supplement_lanes
        ],
    }
    parity = {
        "observations": {
            name: contracts.observations[name]
            for name in ("integer_key_polymorphic_role", "ordered_distinct_collections")
        }
    }
    inherited = contracts.observations["inherited_relation_role_lifecycle"]
    live = {
        "observations": {
            "inherited_plain_activity_role_lifecycle": {
                "count_after_delete": inherited["count_after_delete"],
                "created": inherited["created"],
                "deleted": inherited["deleted"],
                "inherited_relation": inherited["inherited_relation"],
                "model": inherited["model"],
                "participant": {"key": "data-ada", "model": inherited["player_model"]},
                "read_after_create": inherited["read_after_create"],
                "read_after_delete": inherited["read_after_delete"],
                "ref": "plain-activity-ada",
                "role": inherited["inherited_role"],
                "role_identity_preserved": inherited["role_identity_preserved"],
            }
        }
    }
    bundle = assembler.compose_bundle(
        supplement,
        binding=binding,
        contracts=contracts,
        parity=parity,
        live=live,
        atomic_generation_observation=contracts.observations["atomic_multibinding_generation"],
        field_identity_observation=contracts.observations["field_name_identity"],
    )
    assert len(supplement_lanes) == 7
    assert len(bundle["results"]) == 12
    observations = assembler._live_observations(
        bundle, binding=binding, contracts=contracts, fragment_lanes=FRAGMENT_LANES
    )
    assert {lane: observation for lane, observation in observations.items()} == {
        (observation_ref, proof_kind): contracts.observations[observation_ref]
        for _, proof_kind, observation_ref in contracts.selected
        if (observation_ref, proof_kind) not in FRAGMENT_LANES
    }
    supplement["format"] = assembler.LIVE_FORMAT
    with pytest.raises(assembler.AssemblyError) as rejected:
        assembler.compose_bundle(
            supplement,
            binding=binding,
            contracts=contracts,
            parity=parity,
            live=live,
            atomic_generation_observation=contracts.observations["atomic_multibinding_generation"],
            field_identity_observation=contracts.observations["field_name_identity"],
        )
    assert rejected.value.code == "invalid_supplement_format"
