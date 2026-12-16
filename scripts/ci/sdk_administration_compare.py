#!/usr/bin/env python3
"""Validate and compare four real SDK administration reports."""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Any, NoReturn

sys.path.insert(0, str(Path(__file__).resolve().parent))

import sdk_profile_matrix as profile_matrix  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
MANIFEST_RELATIVE = "tests/contracts/sdk_conformance/manifest.json"
CATALOG_RELATIVE = "tests/contracts/sdk_conformance/administration/catalog.json"
JOURNEY_RELATIVE = "tests/contracts/sdk_conformance/administration/journey.json"
REPORT_SCHEMA_RELATIVE = "tests/contracts/sdk_conformance/administration/report-schema.json"
OBSERVATION_SCHEMA_RELATIVE = (
    "tests/contracts/sdk_conformance/administration/observation-schema.json"
)
EXPECTED_BINDINGS = ("python", "node", "rust", "c")
EXPECTED_TRANSITIONS = (
    "sdk.runtime.database-administration",
    "sdk.migration.rollback",
    "sdk.migration.backfill",
    "sdk.migration.runtime-facade",
)
EXPECTED_RETAINED_GAPS = (
    "sdk.runtime.cancellation",
    "sdk.runtime.timeout-resource-limits",
    "sdk.diagnostic.all-workflows",
    "sdk.runtime.explicit-close",
)
EXPECTED_MIGRATION_ORDER = (
    "administration/0001_initial",
    "administration/0002_expand-display-name",
    "administration/0003_backfill-display-name",
    "administration/0004_contract-legacy-name",
)
# New-authoring reports use format 2; profiles.json preserves historical pins.
FORMAT2_HISTORY_FINGERPRINTS = json.loads(
    (
        ROOT / "tests/contracts/sdk_conformance/administration/new-authoring-format2-history.json"
    ).read_text()
)
EXPECTED_CATALOG_FINGERPRINT = FORMAT2_HISTORY_FINGERPRINTS[
    profile_matrix.catalog_profile("administration")
]
# What every binding observes applying the merged history beside its package.
MERGED_HISTORY_ORACLE = json.loads(
    (ROOT / "tests/contracts/sdk_conformance/administration/merged-history-oracle.json").read_text()
)[profile_matrix.catalog_profile("administration")]


class ContractError(ValueError):
    """A stable fail-closed SDK administration rejection."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(message)
        self.code = code


def _reject(code: str, message: str) -> NoReturn:
    raise ContractError(code, message)


def _unique_object(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    for key, value in pairs:
        if key in result:
            _reject("duplicate_json_key", f"duplicate JSON key {key!r}")
        result[key] = value
    return result


def _load_json(path: Path) -> dict[str, Any]:
    try:
        value = json.loads(path.read_bytes(), object_pairs_hook=_unique_object)
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as error:
        _reject("invalid_json_source", f"cannot load {path}: {error}")
    if not isinstance(value, dict):
        _reject("invalid_json_shape", f"{path} must contain one JSON object")
    return value


def _sha256(path: Path) -> str:
    try:
        return hashlib.sha256(path.read_bytes()).hexdigest()
    except OSError as error:
        _reject("unreadable_source", f"cannot read {path}: {error}")


def _exact_keys(value: dict[str, Any], expected: set[str], label: str) -> None:
    if set(value) != expected:
        _reject("invalid_contract_shape", f"{label} keys are not exact")


@dataclass(frozen=True)
class Contracts:
    manifest: dict[str, Any]
    catalog: dict[str, Any]
    journey: dict[str, Any]
    report_schema: dict[str, Any]
    observation_schema: dict[str, Any]
    selected_cases: tuple[str, ...]
    observation_refs: tuple[str, ...]


def load_contracts(root: Path = ROOT) -> Contracts:
    manifest = _load_json(root / MANIFEST_RELATIVE)
    catalog = _load_json(root / CATALOG_RELATIVE)
    journey = _load_json(root / JOURNEY_RELATIVE)
    report_schema = _load_json(root / REPORT_SCHEMA_RELATIVE)
    observation_schema = _load_json(root / OBSERVATION_SCHEMA_RELATIVE)
    if catalog.get("observation_schema_path") != OBSERVATION_SCHEMA_RELATIVE:
        _reject("observation_schema_drift", "administration observation-schema path is not exact")
    if report_schema.get("$defs", {}).get("result", {}).get("properties", {}).get(
        "observation"
    ) != {"$ref": "observation-schema.json"}:
        _reject(
            "observation_schema_drift",
            "administration report schema does not bind the closed algebra",
        )
    if len(observation_schema.get("oneOf", ())) != 8:
        _reject(
            "observation_schema_drift",
            "administration observation algebra must contain eight lanes",
        )

    transitions = tuple(catalog.get("manifest_transition_cases", ()))
    retained = tuple(catalog.get("evidence_only_gap_cases", ()))
    if transitions != EXPECTED_TRANSITIONS:
        _reject("transition_scope_drift", "administration transition cases are not exact")
    if retained != EXPECTED_RETAINED_GAPS:
        _reject("retained_gap_scope_drift", "administration retained-gap cases are not exact")
    if set(transitions) & set(retained):
        _reject("case_partition_overlap", "transition and retained-gap cases overlap")
    if tuple(catalog.get("report_bindings", ())) != EXPECTED_BINDINGS:
        _reject("binding_scope_drift", "administration report binding order is not exact")

    cases = catalog.get("cases")
    proofs = catalog.get("selected_proofs")
    if not isinstance(cases, list) or not isinstance(proofs, list) or len(cases) != 8:
        _reject("row_scope_drift", "administration must select exactly eight case rows")
    selected_cases = tuple(case.get("id") for case in cases if isinstance(case, dict))
    if selected_cases != transitions + retained or len(proofs) != 8:
        _reject("row_order_drift", "administration case/proof order is not exact")
    proof_cases = tuple(proof.get("case_id") for proof in proofs if isinstance(proof, dict))
    observation_refs = tuple(
        proof.get("observation_ref") for proof in proofs if isinstance(proof, dict)
    )
    if (
        proof_cases != selected_cases
        or tuple(journey.get("expected_observation_refs", ())) != observation_refs
    ):
        _reject("proof_inventory_drift", "administration proof and journey inventories disagree")

    capabilities = {
        capability.get("id"): capability
        for capability in manifest.get("capabilities", ())
        if isinstance(capability, dict)
    }
    for case in cases:
        capability = capabilities.get(case.get("capability_id"))
        if capability is None or capability.get("case_ids") != [case.get("id")]:
            _reject("manifest_case_drift", f"manifest does not own {case.get('id')!r}")

    return Contracts(
        manifest=manifest,
        catalog=catalog,
        journey=journey,
        report_schema=report_schema,
        observation_schema=observation_schema,
        selected_cases=selected_cases,
        observation_refs=observation_refs,
    )


def _validate_source_identity(identity: Any, relative: str, root: Path, label: str) -> None:
    if not isinstance(identity, dict):
        _reject("invalid_source_identity", f"{label} source identity is absent")
    _exact_keys(identity, {"path", "sha256"}, f"{label} source identity")
    if identity["path"] != relative or identity["sha256"] != _sha256(root / relative):
        _reject("stale_source_identity", f"{label} source identity is stale")


def _matrix_servers() -> set[str]:
    """Exact TypeDB servers the administration profile matrix admits."""

    return {
        entry.live_server_version
        for entry in profile_matrix.load_matrix("administration", error=ContractError).values()
    }


def _validate_report(report: dict[str, Any], observation_refs: tuple[str, ...]) -> None:
    _exact_keys(
        report,
        {
            "format",
            "binding",
            "manifest",
            "catalog",
            "journey",
            "server_version",
            "results",
            "cleanup",
        },
        "report",
    )
    if report["format"] != "typebridge.sdk-administration-report/v1":
        _reject("invalid_report_schema", "report format is not administration")
    if (
        report["binding"] not in EXPECTED_BINDINGS
        or report["server_version"] not in _matrix_servers()
    ):
        _reject("invalid_report_schema", "report binding or server version is invalid")
    if not isinstance(report["results"], list) or len(report["results"]) != 8:
        _reject("invalid_report_schema", "report must contain exactly eight results")
    if report["cleanup"] != {
        "managed_database_absent": True,
        "journal_database_absent": True,
        "temporary_evidence_absent": True,
    }:
        _reject("invalid_report_schema", "report cleanup invariant is false")
    for index, result in enumerate(report["results"]):
        if not isinstance(result, dict):
            _reject("invalid_report_schema", "report result must be an object")
        _exact_keys(
            result,
            {"case_id", "capability_id", "proof_kind", "outcome", "observation"},
            "report result",
        )
        if result["outcome"] != "passed" or not isinstance(result["observation"], dict):
            _reject("invalid_report_schema", "report result outcome is invalid")
        _validate_observation(
            observation_refs[index],
            result["observation"],
            FORMAT2_HISTORY_FINGERPRINTS[
                profile_matrix.select_server(
                    "administration", report["server_version"]
                ).semantic_profile
            ],
        )


def _bool(value: Any, label: str) -> None:
    if type(value) is not bool:
        _reject("invalid_observation_shape", f"{label} must be boolean")


def _uint(value: Any, label: str) -> None:
    if type(value) is not int or value < 0:
        _reject("invalid_observation_shape", f"{label} must be an unsigned integer")


def _enum(value: Any, allowed: set[str], label: str) -> None:
    if not isinstance(value, str) or value not in allowed:
        _reject("invalid_observation_shape", f"{label} is outside its closed vocabulary")


def _digest(value: Any, label: str) -> None:
    if (
        not isinstance(value, str)
        or len(value) != 64
        or any(character not in "0123456789abcdef" for character in value)
    ):
        _reject("invalid_observation_shape", f"{label} must be lowercase SHA-256")


def _identities(values: Any, label: str) -> None:
    if (
        not isinstance(values, list)
        or not values
        or not all(
            isinstance(value, str) and value.startswith("administration/") for value in values
        )
    ):
        _reject("invalid_observation_shape", f"{label} must be canonical migration identities")


def _validate_observation(
    reference: str,
    observation: dict[str, Any],
    expected_history_fingerprint: str | None = EXPECTED_CATALOG_FINGERPRINT,
) -> None:
    """Validate one independently observed lane against the closed administration algebra."""
    if reference == "bound_database_administration":
        _exact_keys(
            observation,
            {"create", "repeat_create", "pair_state", "delete", "repeat_delete"},
            reference,
        )
        _enum(observation["create"], {"created"}, f"{reference}.create")
        _enum(
            observation["repeat_create"],
            {"already_exists"},
            f"{reference}.repeat_create",
        )
        _enum(
            observation["pair_state"],
            {"standalone_managed", "owned_pair"},
            f"{reference}.pair_state",
        )
        _enum(
            observation["delete"],
            {"deleted_standalone_managed", "deleted_owned_pair"},
            f"{reference}.delete",
        )
        _enum(
            observation["repeat_delete"],
            {"already_absent"},
            f"{reference}.repeat_delete",
        )
    elif reference == "rollback_reapply_recovery":
        _exact_keys(
            observation,
            {
                "apply_status",
                "rollback_without_approval_code",
                "rollback_status",
                "unknown_target_code",
                "repeat_rollback_status",
                "reapply_status",
            },
            reference,
        )
        for field in ["apply_status", "reapply_status"]:
            _enum(observation[field], {"applied"}, f"{reference}.{field}")
        _enum(observation["rollback_status"], {"rolled_back"}, f"{reference}.rollback_status")
        _enum(
            observation["repeat_rollback_status"],
            {"up_to_date"},
            f"{reference}.repeat_rollback_status",
        )
        _enum(
            observation["rollback_without_approval_code"],
            {"migration_rollback_approval_required"},
            f"{reference}.rollback_without_approval_code",
        )
        _enum(
            observation["unknown_target_code"],
            {"migration_history_unknown_rollback_target"},
            f"{reference}.unknown_target_code",
        )
    elif reference == "binding_neutral_backfill":
        _exact_keys(
            observation,
            {
                "conflict_certainty",
                "conflict_code",
                "conflict_visible_destination_count",
                "forward_changed",
                "forward_transaction_groups",
                "equal_copy_count",
                "retry_changed",
                "reverse_changed",
                "remaining_destination_count",
            },
            reference,
        )
        _enum(
            observation["conflict_certainty"],
            {"definitely_aborted"},
            f"{reference}.conflict_certainty",
        )
        _enum(
            observation["conflict_code"],
            {"migration_typedb_backfill_destination_conflict"},
            f"{reference}.conflict_code",
        )
        for field in set(observation) - {"conflict_certainty", "conflict_code"}:
            _uint(observation[field], f"{reference}.{field}")
    elif reference == "migration_runtime_facade":
        _exact_keys(
            observation,
            {
                "catalog_entries",
                "catalog_fingerprint",
                "apply_order",
                "rollback_order",
                "backfill_steps",
                "merged_history",
            },
            reference,
        )
        _uint(observation["catalog_entries"], f"{reference}.catalog_entries")
        _uint(observation["backfill_steps"], f"{reference}.backfill_steps")
        _digest(observation["catalog_fingerprint"], f"{reference}.catalog_fingerprint")
        for field in ["apply_order", "rollback_order"]:
            _identities(observation[field], f"{reference}.{field}")
        merged = observation["merged_history"]
        if not isinstance(merged, dict):
            _reject("invalid_observation_shape", f"{reference}.merged_history must be an object")
        _exact_keys(
            merged,
            {
                "catalog_entries",
                "catalog_fingerprint",
                "fresh_order",
                "join_order",
                "join_status",
                "remaining",
            },
            f"{reference}.merged_history",
        )
        _uint(merged["catalog_entries"], f"{reference}.merged_history.catalog_entries")
        _uint(merged["remaining"], f"{reference}.merged_history.remaining")
        _digest(merged["catalog_fingerprint"], f"{reference}.merged_history.catalog_fingerprint")
        for field in ["fresh_order", "join_order"]:
            _identities(merged[field], f"{reference}.merged_history.{field}")
        _enum(merged["join_status"], {"applied"}, f"{reference}.merged_history.join_status")
        if (
            observation["catalog_entries"] != 4
            or observation["backfill_steps"] != 1
            or observation["catalog_fingerprint"] != expected_history_fingerprint
            or tuple(observation["apply_order"]) != EXPECTED_MIGRATION_ORDER
            or tuple(observation["rollback_order"]) != tuple(reversed(EXPECTED_MIGRATION_ORDER))
        ):
            _reject(
                "migration_catalog_observation_drift",
                "generated runtime facade did not observe the exact administration catalog",
            )
    elif reference == "administration_migration_cancellation":
        _exact_keys(observation, {"code", "before_effect"}, reference)
        _enum(observation["code"], {"migration_execution_cancelled"}, f"{reference}.code")
        _bool(observation["before_effect"], f"{reference}.before_effect")
    elif reference == "administration_migration_resource_limits":
        _exact_keys(observation, {"code", "bounded"}, reference)
        _enum(observation["code"], {"migration_execution_group_limit"}, f"{reference}.code")
        _bool(observation["bounded"], f"{reference}.bounded")
    elif reference == "administration_migration_structured_diagnostic":
        _exact_keys(observation, {"code", "category", "provider_text_absent"}, reference)
        _enum(observation["code"], {"migration_execution_cancelled"}, f"{reference}.code")
        _enum(observation["category"], {"cancelled"}, f"{reference}.category")
        _bool(observation["provider_text_absent"], f"{reference}.provider_text_absent")
    elif reference == "administration_migration_resource_lifecycle":
        _exact_keys(
            observation, {"explicit_close", "repeat_close", "temporary_evidence_absent"}, reference
        )
        _bool(observation["explicit_close"], f"{reference}.explicit_close")
        _bool(observation["repeat_close"], f"{reference}.repeat_close")
        _bool(observation["temporary_evidence_absent"], f"{reference}.temporary_evidence_absent")
    else:
        _reject(
            "unknown_observation_reference", f"unknown administration observation {reference!r}"
        )


def compare_reports(paths: list[Path], root: Path = ROOT) -> dict[str, Any]:
    contracts = load_contracts(root)
    authority_state = contracts.catalog.get("authority_state")
    if authority_state != "finalized":
        _reject(
            "invalid_administration_authority",
            "SDK administration authority state is outside the closed vocabulary",
        )
    if len(paths) != len(EXPECTED_BINDINGS):
        _reject("missing_binding_report", "exactly four administration reports are required")

    reports: dict[str, dict[str, Any]] = {}
    expected_observations: tuple[Any, ...] | None = None
    for path in paths:
        report = _load_json(path)
        _validate_report(report, contracts.observation_refs)
        binding = report["binding"]
        if binding in reports:
            _reject("duplicate_binding_report", f"duplicate {binding!r} report")
        _validate_source_identity(report["manifest"], MANIFEST_RELATIVE, root, "manifest")
        _validate_source_identity(report["catalog"], CATALOG_RELATIVE, root, "catalog")
        _validate_source_identity(report["journey"], JOURNEY_RELATIVE, root, "journey")

        results = report["results"]
        case_ids = tuple(result["case_id"] for result in results)
        observations = tuple(result["observation"] for result in results)
        if case_ids != contracts.selected_cases:
            _reject("report_row_order_drift", f"{binding} report row order is not exact")
        for reference in ("rollback_reapply_recovery", "binding_neutral_backfill"):
            index = contracts.observation_refs.index(reference)
            expected = contracts.journey["shared_fixture_oracles"][reference]
            if observations[index] != expected:
                _reject(
                    "exact_live_oracle_drift",
                    f"{binding} independently observed {reference} differs from the frozen exact-live oracle",
                )
        facade = observations[contracts.observation_refs.index("migration_runtime_facade")]
        if facade["merged_history"] != MERGED_HISTORY_ORACLE:
            _reject(
                "exact_live_oracle_drift",
                f"{binding} independently observed merged_history differs from the frozen oracle",
            )
        if expected_observations is None:
            expected_observations = observations
        elif observations != expected_observations:
            _reject(
                "cross_binding_observation_drift", "administration observations differ by binding"
            )
        reports[binding] = report

    if tuple(reports) != EXPECTED_BINDINGS:
        _reject("binding_order_drift", "administration reports are not supplied in canonical order")
    profile_matrix.shared_value(
        (report["server_version"] for report in reports.values()),
        "server version",
        error=ContractError,
    )

    capabilities = {
        capability.get("case_ids", ())[0]: capability
        for capability in contracts.manifest.get("capabilities", ())
        if isinstance(capability, dict) and len(capability.get("case_ids", ())) == 1
    }
    profiles = contracts.manifest.get("binding_profiles", {})
    pending_promotions = []
    for case_id in EXPECTED_TRANSITIONS:
        capability = capabilities[case_id]
        profile = profiles.get(capability.get("binding_profile"), {})
        accepted = tuple(profile.get("accepted_live", ()))
        if accepted != EXPECTED_BINDINGS:
            pending_promotions.append(
                {
                    "case_id": case_id,
                    "capability_id": capability["id"],
                    "binding_profile": capability["binding_profile"],
                }
            )
    for case_id in EXPECTED_RETAINED_GAPS:
        capability = capabilities[case_id]
        if capability.get("binding_profile") not in {
            "current_gap_future_planned",
            "terminal_broad_live_future_planned",
        }:
            _reject(
                "invalid_successor_profile",
                f"retained administration evidence case {case_id!r} successor profile drifted",
            )
    if authority_state == "finalized" and pending_promotions:
        _reject(
            "finalized_authority_has_pending_promotions",
            "finalized administration authority still has exact manifest promotions pending",
        )
    return {
        "format": "typebridge.sdk-administration-comparison/v1",
        "authority_state": authority_state,
        "bindings": list(EXPECTED_BINDINGS),
        "selected_cases": list(contracts.selected_cases),
        "manifest_transition_cases": list(EXPECTED_TRANSITIONS),
        "retained_gap_cases": list(EXPECTED_RETAINED_GAPS),
        "pending_promotions": pending_promotions,
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("reports", nargs="*", type=Path)
    args = parser.parse_args()
    try:
        comparison = compare_reports(args.reports)
    except ContractError as error:
        print(f"administration conformance rejected [{error.code}]: {error}", file=sys.stderr)
        return 1
    print(json.dumps(comparison, sort_keys=True, separators=(",", ":")))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
