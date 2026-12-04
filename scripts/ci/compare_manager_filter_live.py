#!/usr/bin/env python3
"""Compare four Manager-filter reports that share one models matrix profile."""

from __future__ import annotations

import argparse
import copy
import hashlib
import re
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
import sdk_profile_matrix as profile_matrix  # noqa: E402
from sdk_conformance_common import (  # noqa: E402, F401
    ContractError,
    _duplicate_key_object,
    _exact_object,
    _json_value,
    _regular_bytes,
    canonical_json_bytes,
)
from sdk_conformance_common import validate_producer_source as check_producer_source  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
SCHEMA_RELATIVE = "tests/contracts/sdk_conformance/models/schema.yaml"
JOURNEY_RELATIVE = "tests/contracts/sdk_conformance/models/journey.json"
PROVIDER_RELATIVE = "tests/contracts/sdk_conformance/models/provider.tql"
# Filter-terminal explanations carry plan-shape fingerprints, which cover the
# profile's managed semantics, so they are pinned per semantic profile. Their
# statements spell optional write blocks for the connected server; they are
# recorded on the tested server, TypeDB 3.16 (see the models suite README).
EXPLANATIONS_RELATIVE = "tests/contracts/sdk_conformance/models/manager-filter-explanations.json"
EXPLANATIONS_FORMAT = "typebridge.manager-filter-explanations/v1"
EXPLAINED_TERMINALS = frozenset({"all", "count", "delete", "exists", "first", "update"})

REPORT_FORMAT = "typebridge.manager-filter-live-report/v1"
SUMMARY_FORMAT = "typebridge.manager-filter-live-summary/v1"
# The models catalog profile; reports may carry any models matrix profile.
SEMANTIC_PROFILE = profile_matrix.catalog_profile("models")
REPORT_BINDINGS = ("python", "node", "rust", "c")
REPORT_OUTPUT_ENV = "TYPE_BRIDGE_MANAGER_LIVE_REPORT"
REPORT_WRITE_SEMANTICS = "create_new"

SOURCE_SHA256 = {
    "schema": "74b9161e3d8fd70a1f22c3a8b7fc70a823b18cb07973064e2e10ce0940f76f1f",
    "journey": "1f5e25af31bdfc90982bce60e407c117decdf09b4c5d68640a31c1c363bad5c5",
    "provider": "af61aaece22d666e19d2c1357f8ebc39b8cbcf4bff7b98a19a56daf171a1faba",
}
SOURCE_PATHS = {
    "schema": SCHEMA_RELATIVE,
    "journey": JOURNEY_RELATIVE,
    "provider": PROVIDER_RELATIVE,
}

MAX_REPORT_BYTES = 256 * 1024
MAX_AUTHORITY_BYTES = 1024 * 1024
MAX_PRODUCER_SOURCE_BYTES = 1024 * 1024
FORBIDDEN_REPORT_KEYS = frozenset(
    {
        "address",
        "database",
        "database_name",
        "endpoint",
        "host",
        "iid",
        "port",
    }
)
FORBIDDEN_PRODUCER_IMPORT_MARKERS = (
    "compare_manager_filter_live",
    "expected_observation",
    "expected_report",
    "load_contract",
)
TYPEDB_IID_RE = re.compile(r"^0x[0-9a-f]{2,}$")
ENDPOINT_RE = re.compile(r"^(?:https?|typedb)://", re.IGNORECASE)


@dataclass(frozen=True)
class ManagerManagerLiveContract:
    authority: dict[str, dict[str, str]]
    observation: dict[str, Any]
    explanations: dict[str, dict[str, Any]]


def _reject_forbidden_claims(value: Any, path: str = "report") -> None:
    if type(value) is dict:
        for key, item in value.items():
            normalized = key.casefold().replace("-", "_")
            if normalized in FORBIDDEN_REPORT_KEYS:
                raise ContractError(
                    "forbidden_report_claim",
                    f"{path}.{key} is outside the manager-filter live contract",
                )
            _reject_forbidden_claims(item, f"{path}.{key}")
    elif type(value) is list:
        for index, item in enumerate(value):
            _reject_forbidden_claims(item, f"{path}[{index}]")
    elif type(value) is str and (TYPEDB_IID_RE.fullmatch(value) or ENDPOINT_RE.match(value)):
        raise ContractError(
            "forbidden_report_claim",
            f"{path} carries a provider-local identifier or endpoint",
        )


def validate_producer_source(source: str | bytes) -> None:
    check_producer_source(source, MAX_PRODUCER_SOURCE_BYTES, FORBIDDEN_PRODUCER_IMPORT_MARKERS)


def _source_identity(label: str) -> tuple[dict[str, str], bytes]:
    relative = SOURCE_PATHS[label]
    raw = _regular_bytes(ROOT / relative, f"Manager {label}", MAX_AUTHORITY_BYTES)
    digest = hashlib.sha256(raw).hexdigest()
    if digest != SOURCE_SHA256[label]:
        raise ContractError(
            "authority_hash_mismatch",
            f"Manager {label} is not the frozen exact authority",
        )
    return {"path": relative, "sha256": digest}, raw


def _manager_observation(journey: dict[str, Any]) -> dict[str, Any]:
    expected = journey.get("expected_observations")
    if type(expected) is not dict:
        raise ContractError("invalid_journey_observation", "journey observations are malformed")
    observation = _exact_object(
        expected.get("manager_field_token_filter"),
        {
            "model",
            "field_token",
            "operator_literal",
            "operator_outcomes",
            "conjunction",
            "terminals",
            "first",
            "rejections",
            "borrowed_read",
        },
        "manager-filter observation",
    )
    if observation.get("model") != "person":
        raise ContractError("invalid_journey_observation", "manager model drifted")
    field_token = _exact_object(
        observation.get("field_token"),
        {"owner", "attribute", "binding_name"},
        "manager field token",
    )
    if field_token != {
        "owner": "entity:person",
        "attribute": "attribute:foo__bar",
        "binding_name": "foo__bar",
    }:
        raise ContractError("invalid_journey_observation", "manager field token drifted")
    literal = _exact_object(
        observation.get("operator_literal"),
        {"kind", "value"},
        "manager operator literal",
    )
    if literal != {"kind": "long", "value": "7"}:
        raise ContractError("invalid_journey_observation", "manager literal drifted")
    outcomes = observation.get("operator_outcomes")
    if type(outcomes) is not list or [item.get("operator") for item in outcomes] != [
        "eq",
        "ne",
        "gt",
        "gte",
        "lt",
        "lte",
    ]:
        raise ContractError("invalid_journey_observation", "manager operator ledger drifted")
    for index, outcome in enumerate(outcomes):
        _exact_object(outcome, {"operator", "normalized_keys"}, f"operator outcome {index}")
        keys = outcome["normalized_keys"]
        if (
            type(keys) is not list
            or keys != sorted(keys)
            or any(type(key) is not str for key in keys)
        ):
            raise ContractError(
                "invalid_journey_observation",
                f"operator outcome {index} keys are not normalized ascending",
            )
    conjunction = _exact_object(
        observation.get("conjunction"),
        {"authored_order", "normalized_keys"},
        "manager conjunction",
    )
    if conjunction["authored_order"] != ["foo__bar:gte:7", "score:gt:40"]:
        raise ContractError("invalid_journey_observation", "authored predicate order drifted")
    if conjunction["normalized_keys"] != sorted(conjunction["normalized_keys"]):
        raise ContractError("invalid_journey_observation", "conjunction keys are not normalized")
    terminals = _exact_object(
        observation.get("terminals"),
        {"all_normalization", "count", "exists"},
        "manager terminals",
    )
    if terminals != {
        "all_normalization": "reference_key_ascending",
        "count": 2,
        "exists": True,
    }:
        raise ContractError("invalid_journey_observation", "manager terminals drifted")
    first = _exact_object(
        observation.get("first"),
        {"identity_predicate", "strict_singular", "result", "nonsingular_rejection"},
        "manager first",
    )
    if (
        first["identity_predicate"] != "identifier:eq:data-ada"
        or first["strict_singular"] is not True
        or first["result"] != "data-ada"
    ):
        raise ContractError("invalid_journey_observation", "strict manager first drifted")
    rejection = _exact_object(
        first["nonsingular_rejection"],
        {"category", "code", "rejected_before_provider_io"},
        "nonsingular first rejection",
    )
    if rejection != {
        "category": "invalid_input",
        "code": "manager_first_requires_identity",
        "rejected_before_provider_io": True,
    }:
        raise ContractError("invalid_journey_observation", "nonsingular first rejection drifted")
    rejections = observation.get("rejections")
    if type(rejections) is not list or [item.get("kind") for item in rejections] != [
        "wrong_field_owner",
        "wrong_scalar_domain",
        "wrong_package",
        "boolean_ordering",
    ]:
        raise ContractError("invalid_journey_observation", "manager rejection ledger drifted")
    for index, item in enumerate(rejections):
        _exact_object(
            item,
            {"kind", "category", "code", "rejected_before_provider_io"},
            f"manager rejection {index}",
        )
        if item["rejected_before_provider_io"] is not True:
            raise ContractError(
                "invalid_journey_observation",
                f"manager rejection {index} is not pre-I/O",
            )
    borrowed = _exact_object(
        observation.get("borrowed_read"),
        {"reusable_after_each_terminal", "sibling_filter_usable", "final_state"},
        "borrowed-read observation",
    )
    if borrowed != {
        "reusable_after_each_terminal": True,
        "sibling_filter_usable": True,
        "final_state": "active",
    }:
        raise ContractError("invalid_journey_observation", "borrowed-read lifecycle drifted")
    _reject_forbidden_claims(observation, "contract.observation")
    return copy.deepcopy(observation)


def load_contract() -> ManagerManagerLiveContract:
    """Derive the focused live observation from the frozen Models journey."""

    authority: dict[str, dict[str, str]] = {}
    journey_raw = b""
    for label in ("schema", "journey", "provider"):
        identity, raw = _source_identity(label)
        authority[label] = identity
        if label == "journey":
            journey_raw = raw
    journey = _exact_object(
        _json_value(journey_raw, "Manager journey"),
        {
            "format",
            "fixture_id",
            "version",
            "semantic_profile",
            "records",
            "create_order",
            "cleanup_order",
            "expected_observations",
        },
        "Manager journey",
    )
    if (
        journey["format"] != "typebridge.sdk-models-journey/v1"
        or journey["fixture_id"] != "models"
        or journey["version"] != 3
        or journey["semantic_profile"] != SEMANTIC_PROFILE
    ):
        raise ContractError("invalid_journey_authority", "models identity drifted")
    return ManagerManagerLiveContract(
        authority=authority,
        observation=_manager_observation(journey),
        explanations=_explanation_pins(),
    )


def _explanation_pins() -> dict[str, dict[str, Any]]:
    raw = _regular_bytes(ROOT / EXPLANATIONS_RELATIVE, "explanation pins", MAX_AUTHORITY_BYTES)
    pins = _exact_object(_json_value(raw, "explanation pins"), {"format", "profiles"}, "pins")
    if pins["format"] != EXPLANATIONS_FORMAT or type(pins["profiles"]) is not dict:
        raise ContractError("invalid_explanation_pins", "explanation pins are malformed")
    profiles: dict[str, dict[str, Any]] = {}
    for profile, value in pins["profiles"].items():
        if profile not in profile_matrix.supported_profiles("models"):
            raise ContractError("invalid_explanation_pins", f"{profile} is not a models profile")
        entry = _exact_object(value, set(EXPLAINED_TERMINALS), f"{profile} explanation pins")
        _reject_forbidden_claims(entry, f"pins.{profile}")
        profiles[profile] = entry
    return profiles


def expected_report(
    binding: str, contract: ManagerManagerLiveContract, semantic_profile: str = SEMANTIC_PROFILE
) -> dict[str, Any]:
    """Return the one exact canonical report value admitted for a binding."""

    if binding not in REPORT_BINDINGS:
        raise ContractError("unknown_binding", f"unknown Manager binding {binding!r}")
    explanations = contract.explanations.get(semantic_profile)
    if explanations is None:
        raise ContractError(
            "explanation_profile_unpinned",
            f"{EXPLANATIONS_RELATIVE} pins no explanations for {semantic_profile}",
        )
    return {
        "authority": copy.deepcopy(contract.authority),
        "binding": binding,
        "explanations": copy.deepcopy(explanations),
        "format": REPORT_FORMAT,
        "observation": copy.deepcopy(contract.observation),
        "semantic_profile": semantic_profile,
    }


def _load_report(
    path: Path,
    contract: ManagerManagerLiveContract,
) -> tuple[str, dict[str, Any]]:
    raw = _regular_bytes(path, f"report {path}", MAX_REPORT_BYTES)
    value = _json_value(raw, f"report {path}")
    if raw != canonical_json_bytes(value):
        raise ContractError(
            "noncanonical_report_json",
            f"report {path} must be compact key-sorted JSON with one trailing newline",
        )
    report = _exact_object(
        value,
        {"authority", "binding", "explanations", "format", "observation", "semantic_profile"},
        f"report {path}",
    )
    _reject_forbidden_claims(report)
    binding = report["binding"]
    if type(binding) is not str or binding not in REPORT_BINDINGS:
        raise ContractError("unknown_binding", f"report {path} has an unknown binding")
    if report != expected_report(
        binding, contract, profile_matrix.declared_profile("models", report, SEMANTIC_PROFILE)
    ):
        raise ContractError(
            "manager_live_observation_mismatch",
            f"{binding} report differs from the independently derived manager contract",
        )
    return binding, report


def compare_reports(paths: list[Path]) -> dict[str, Any]:
    """Validate exactly one report per binding and return a canonical summary."""

    if len(paths) != len(REPORT_BINDINGS):
        raise ContractError("report_count_mismatch", "exactly four reports are required")
    contract = load_contract()
    reports: dict[str, dict[str, Any]] = {}
    for path in paths:
        binding, report = _load_report(path, contract)
        if binding in reports:
            raise ContractError("duplicate_binding_report", f"duplicate {binding} report")
        reports[binding] = report
    missing = set(REPORT_BINDINGS) - set(reports)
    if missing:
        raise ContractError("missing_binding_report", f"missing reports: {sorted(missing)}")
    if any(report["authority"] != contract.authority for report in reports.values()):
        raise ContractError("authority_mismatch", "binding authorities differ")
    if any(report["observation"] != contract.observation for report in reports.values()):
        raise ContractError("observation_mismatch", "binding observations differ")
    return {
        "authority": copy.deepcopy(contract.authority),
        "bindings": list(REPORT_BINDINGS),
        "format": SUMMARY_FORMAT,
        "observation_sha256": hashlib.sha256(
            canonical_json_bytes(contract.observation)
        ).hexdigest(),
        "semantic_profile": profile_matrix.shared_value(
            (report["semantic_profile"] for report in reports.values()),
            "semantic profile",
            error=ContractError,
        ),
    }


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "reports",
        nargs=4,
        type=Path,
        metavar="REPORT",
        help="one canonical manager-filter report each for Python, Node, Rust, and C",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    arguments = _parser().parse_args(argv)
    try:
        summary = compare_reports(arguments.reports)
    except (ContractError, OSError) as error:
        print(f"Manager-filter live parity rejected: {error}", file=sys.stderr)
        return 1
    sys.stdout.buffer.write(canonical_json_bytes(summary))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
