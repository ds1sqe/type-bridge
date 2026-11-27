#!/usr/bin/env python3
"""Validate the C distribution contract."""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
import c_package_artifacts as packages  # noqa: E402
import sdk_profile_matrix as profile_matrix  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_CONTRACT = ROOT / "tests/contracts/c-distribution-v1.json"
ARTIFACTS_CATALOG = ROOT / "tests/contracts/sdk_conformance/artifacts/catalog.json"
MANIFEST = ROOT / "tests/contracts/sdk_conformance/manifest.json"
FULL_C_AUDIT = ROOT / "tests/contracts/c-full-sdk-audit.json"
# The released header is retained only to describe the transition from ABI 1.6.
ABI_1_6_HEADER = "type-bridge-core/crates/c/tests/fixtures/abi-1.6/typebridge/type_bridge.h"
HEADER_EXPORT = re.compile(r"\b(type_bridge_[a-z0-9_]+)\s*\(")
TRANSITION_CASES = [
    "sdk.runtime.cancellation",
    "sdk.runtime.timeout-resource-limits",
    "sdk.diagnostic.all-workflows",
    "sdk.distribution.standalone-cli",
    "sdk.runtime.explicit-close",
]


class ContractError(ValueError):
    """The distribution authority is malformed, stale, or unsafe."""


def _unique_object(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    for key, value in pairs:
        if key in result:
            raise ContractError(f"duplicate key: {key}")
        result[key] = value
    return result


def _load(path: Path) -> dict[str, Any]:
    try:
        value = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=_unique_object)
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise ContractError(f"cannot read {path}: {error}") from error
    if not isinstance(value, dict):
        raise ContractError(f"{path} must contain one JSON object")
    return value


def _require(condition: bool, message: str) -> None:
    if not condition:
        raise ContractError(message)


def _added_exports(root: Path, contract_path: object) -> list[str]:
    """Exports of the current ABI contract absent from the released 1.6 header."""
    _require(isinstance(contract_path, str), "ABI contract path is missing")
    inventory = _load(root / str(contract_path)).get("exports")
    if not isinstance(inventory, list) or not all(isinstance(name, str) for name in inventory):
        raise ContractError("ABI export inventory is missing")
    exports = {str(name) for name in inventory}
    try:
        previous = (root / ABI_1_6_HEADER).read_text(encoding="utf-8")
    except (OSError, UnicodeError) as error:
        raise ContractError(f"cannot read the released 1.6 header: {error}") from error
    released = set(HEADER_EXPORT.findall(previous))
    added = sorted(exports - released)
    _require(bool(added), f"ABI {packages.ABI_LINE} adds no exports")
    return added


def validate(contract_path: Path = DEFAULT_CONTRACT, root: Path = ROOT) -> dict[str, Any]:
    contract = _load(contract_path)
    _require(contract.get("format") == "typebridge.c-distribution/v1", "format drifted")
    _require(contract.get("authority_state") == "frozen", "authority is not frozen")
    _require(
        contract.get("publication_disposition") == "signed-github-release",
        "signed release disposition is missing",
    )

    gate = contract.get("release_gate")
    _require(isinstance(gate, dict) and gate.get("issue") == 189, "#189 gate is missing")
    _require(gate.get("state") == "closed", "#189 state drifted")
    for field in ("landing_authorized", "publication_authorized", "public_support_authorized"):
        _require(gate.get(field) is True, f"closed #189 gate requires {field}=true")

    # Every ABI version below is the one the runtime header declares.
    line, version = packages.ABI_LINE, packages.ABI_VERSION
    abi = contract.get("abi")
    _require(
        isinstance(abi, dict) and abi.get("decision") == f"breaking-{line}", "ABI decision drifted"
    )
    _require(abi.get("version") == version, f"distribution must use ABI {line}")
    _require(
        abi.get("package_metadata_version") == version,
        f"installed package metadata must use ABI {line}",
    )
    description = abi.get("package_metadata_description")
    _require(
        isinstance(description, str) and bool(description.strip()) and "\n" not in description,
        "package metadata version needs a one-line description",
    )
    _require(
        abi.get("accepted_descriptor_minors") == list(range(packages.ABI_MINOR + 1)),
        "descriptor ABI range drifted",
    )
    _require(
        abi.get("added_exports") == _added_exports(root, abi.get("contract_path")),
        "ABI transition exports drifted",
    )
    _require(abi.get("static_linkage") == "unsupported", "static linkage was not selected")
    _require(abi.get("shared_linkage") == "artifact", "shared artifact linkage is missing")

    compatibility = contract.get("compatibility")
    _require(isinstance(compatibility, dict), "compatibility contract is missing")
    _require(
        compatibility.get("runtime_abi") == {"exact": version},
        "runtime ABI range drifted",
    )
    _require(
        contract.get("identities", {}).get("runtime", {}).get("archive_stem")
        == f"type-bridge-c-runtime-abi-{line}-{{target}}",
        "runtime archive stem drifted",
    )
    _require(
        compatibility.get("provider_io_on_failure") is False, "failed handshake may perform I/O"
    )
    _require(
        compatibility.get("failure_publication") == "none", "failed handshake may publish output"
    )

    matrix = contract.get("matrix")
    _require(isinstance(matrix, dict), "platform matrix is missing")
    supported = matrix.get("artifact_supported")
    _require(isinstance(supported, list) and len(supported) == 1, "artifact matrix widened")
    _require(
        supported[0].get("target") == "x86_64-unknown-linux-gnu", "native prototype target drifted"
    )
    _require(
        matrix.get("public_supported") == ["x86_64-unknown-linux-gnu"],
        "public support must match the selected Ubuntu 24.04 x86_64 matrix",
    )
    _require(supported[0].get("runner") == "ubuntu-24.04", "supported OS drifted")
    _require(
        matrix.get("configured_unverified")
        == ["aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-pc-windows-msvc"],
        "unverified native matrix drifted",
    )

    policy = contract.get("artifact_policy")
    _require(isinstance(policy, dict), "artifact policy is missing")
    for field in (
        "absolute_paths",
        "parent_traversal",
        "symlinks",
        "case_collisions",
        "post_build_mutation",
        "source_checkout_at_consumer_time",
        "cargo_at_consumer_time",
        "python_at_consumer_time",
        "undeclared_downloads",
    ):
        _require(policy.get(field) is False, f"unsafe artifact policy enabled: {field}")
    _require(policy.get("regular_files_only") is True, "regular-file policy is missing")
    _require(
        policy.get("debug_symbols") == "stripped-no-separate-package",
        "debug-symbol disposition drifted",
    )

    security = contract.get("security_policy")
    _require(isinstance(security, dict), "security policy is missing")
    _require(security.get("cargo_audit_version") == "0.22.2", "cargo-audit pin drifted")
    _require(security.get("vulnerabilities") == "deny-all", "vulnerability policy widened")
    _require(
        security.get("warnings") == "deny-unless-exactly-adjudicated",
        "RustSec warning policy widened",
    )
    adjudications = security.get("adjudications")
    expected_adjudications = [
        ("RUSTSEC-2025-0134", "rustls-pemfile", "2.2.0"),
        ("RUSTSEC-2026-0543", "chrono", "0.4.45"),
        ("RUSTSEC-2026-0555", "chrono-tz", "0.9.0"),
    ]
    _require(
        isinstance(adjudications, list)
        and all(isinstance(item, dict) for item in adjudications)
        and [
            (item.get("advisory"), item.get("package"), item.get("version"))
            for item in adjudications
        ]
        == expected_adjudications
        and all(item.get("classification") == "unmaintained" for item in adjudications),
        "RustSec adjudication set drifted",
    )
    signature = security.get("protected_signature")
    _require(isinstance(signature, dict), "protected signature policy is missing")
    _require(signature.get("cosign_version") == "3.0.6", "Cosign pin drifted")
    _require(
        signature.get("issuer") == "https://token.actions.githubusercontent.com",
        "signature issuer drifted",
    )
    _require(
        signature.get("artifact_signatures") == "forbidden-before-authorization",
        "artifact signing boundary widened",
    )

    authorities = contract.get("source_authorities")
    _require(isinstance(authorities, list) and authorities, "source authorities are missing")
    seen: set[str] = set()
    for item in authorities:
        _require(
            isinstance(item, dict) and set(item) == {"path", "sha256"}, "invalid source authority"
        )
        relative = item["path"]
        _require(isinstance(relative, str) and relative not in seen, "duplicate source authority")
        seen.add(relative)
        source = root / relative
        _require(
            source.is_file() and not source.is_symlink(),
            f"source authority is not a regular file: {relative}",
        )
        digest = hashlib.sha256(source.read_bytes()).hexdigest()
        _require(digest == item["sha256"], f"stale source authority: {relative}")

    abi_path = root / abi["contract_path"]
    _require(
        hashlib.sha256(abi_path.read_bytes()).hexdigest() == abi["contract_sha256"],
        "ABI contract digest drifted",
    )
    cmake = (root / "type-bridge-core/crates/c/CMakeLists.txt").read_text(encoding="utf-8")
    generated_cmake = (
        root / "type-bridge-core/crates/schema-codegen/src/c/CMakeLists.txt.in"
    ).read_text(encoding="utf-8")
    generated_pc = (root / "type-bridge-core/crates/schema-codegen/src/c/schema.pc.in").read_text(
        encoding="utf-8"
    )
    _require(
        'project(TypeBridge VERSION "${TYPE_BRIDGE_C_ABI_VERSION}"' in cmake,
        "runtime CMake no longer takes its version from the header ABI",
    )
    _require(
        f"find_package(TypeBridge {version} EXACT CONFIG REQUIRED)" in generated_cmake,
        "generated CMake range drifted",
    )
    _require(
        f"type-bridge-abi >= {version}, type-bridge-abi < {packages.ABI_CEILING}" in generated_pc,
        "generated pkg-config range drifted",
    )

    catalog = _load(ARTIFACTS_CATALOG)
    _require(catalog.get("authority_state") == "frozen", "Artifacts authority is not frozen")
    _require(
        catalog.get("broad_case_ledger_path") == "tests/contracts/c-broad-case-ledger.json",
        "Artifacts broad-case ledger path drifted",
    )
    _require(
        catalog.get("manifest_transition_cases") == TRANSITION_CASES,
        "Artifacts transition set drifted",
    )
    _require(
        catalog.get("required_non_selected_proof_count_per_binding") == 25,
        "Artifacts non-selected proof count drifted",
    )
    _require(catalog.get("full_c", {}).get("capability_count") == 44, "FULL-C count drifted")
    _require(
        catalog.get("full_c", {}).get("publication_authority") is False,
        "Artifacts grants publication authority",
    )

    manifest = _load(MANIFEST)
    capabilities = {item["code"]: item for item in manifest["capabilities"]}
    full_c = _load(FULL_C_AUDIT)
    _require(full_c.get("authority_state") == "frozen", "FULL-C authority is not frozen")
    _require(
        full_c.get("capability_codes") == list(capabilities),
        "FULL-C capability inventory disagrees with the manifest",
    )
    _require(
        full_c.get("report_suites") == list(profile_matrix.SUITES), "FULL-C report fan-in drifted"
    )
    _require(
        full_c.get("output", {}).get("manual_override") is False, "FULL-C permits manual override"
    )
    _require(
        full_c.get("output", {}).get("publication_authority") is False,
        "FULL-C grants publication authority",
    )
    selected = [
        case
        for code in ("G05", "G06", "G08", "G12", "G13")
        for case in capabilities[code]["case_ids"]
    ]
    _require(selected == TRANSITION_CASES, "Artifacts cases disagree with the manifest")
    for code in ("G05", "G06", "G08", "G13"):
        _require(
            capabilities[code]["binding_profile"] == "terminal_broad_live_future_planned",
            f"{code} final broad profile drifted",
        )
    _require(
        capabilities["G12"]["binding_profile"] == "standalone_distribution_offline_future_planned",
        "G12 final distribution profile drifted",
    )
    return contract


def regenerate(root: Path = ROOT) -> None:
    """Re-pin current C header exports and distribution sources for the header's ABI."""
    line, version = packages.ABI_LINE, packages.ABI_VERSION
    abi_path = root / "tests/contracts/c-abi.json"
    abi = _load(abi_path)
    header = (root / abi["header"]).read_bytes()
    text = header.decode("utf-8")
    abi["version"] = version
    abi["header_sha256"] = hashlib.sha256(header).hexdigest()
    abi["exports"] = sorted(
        set(re.findall(r"TYPE_BRIDGE_CALL\s+(type_bridge_[a-z0-9_]+)\s*\(", text))
    )
    abi_path.write_text(json.dumps(abi, indent=2) + "\n", encoding="utf-8")
    path = root / "tests/contracts/c-distribution-v1.json"
    contract = _load(path)
    contract["publication_disposition"] = "signed-github-release"
    contract["release_gate"] = {
        "issue": 189,
        "state": "closed",
        "landing_authorized": True,
        "publication_authorized": True,
        "public_support_authorized": True,
    }
    contract["matrix"]["public_supported"] = ["x86_64-unknown-linux-gnu"]
    contract["abi"].update(
        decision=f"breaking-{line}",
        version=version,
        package_metadata_version=version,
        package_metadata_description=(
            f"CMake and pkg-config require ABI {version}; regenerate all earlier schema packages."
        ),
        accepted_descriptor_minors=list(range(packages.ABI_MINOR + 1)),
        added_exports=_added_exports(root, contract["abi"]["contract_path"]),
        contract_sha256=hashlib.sha256(abi_path.read_bytes()).hexdigest(),
    )
    contract["compatibility"]["runtime_abi"] = {"exact": version}
    contract["identities"]["runtime"]["archive_stem"] = (
        f"type-bridge-c-runtime-abi-{line}-{{target}}"
    )
    for item in contract["source_authorities"]:
        item["sha256"] = hashlib.sha256((root / item["path"]).read_bytes()).hexdigest()
    path.write_text(json.dumps(contract, indent=2) + "\n", encoding="utf-8")
    ledger_path = root / "tests/contracts/c-broad-case-ledger.json"
    ledger = ledger_path.read_text(encoding="utf-8")
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    ledger, count = re.subn(
        r'("path": "tests/contracts/c-distribution-v1.json", "sha256": ")[0-9a-f]{64}',
        lambda match: match[1] + digest,
        ledger,
    )
    _require(count == 1, "distribution ledger authority must occur exactly once")
    ledger_path.write_text(ledger, encoding="utf-8")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--contract", type=Path, default=DEFAULT_CONTRACT)
    parser.add_argument(
        "--write", action="store_true", help="regenerate the header ABI's inventories and digests"
    )
    arguments = parser.parse_args()
    try:
        if arguments.write:
            _require(
                arguments.contract == DEFAULT_CONTRACT, "--write requires the repository contract"
            )
            regenerate()
        contract = validate(arguments.contract)
    except ContractError as error:
        print(f"C distribution contract rejected: {error}", file=sys.stderr)
        return 1
    print(
        "validated frozen C distribution contract: "
        f"abi={contract['abi']['version']} "
        f"targets={len(contract['matrix']['artifact_supported'])} "
        "publication=false"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
