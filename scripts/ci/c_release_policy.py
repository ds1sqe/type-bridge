#!/usr/bin/env python3
"""Freeze the selected C release inventory and the explicit CI step contract."""

from __future__ import annotations

import hashlib
import itertools
import json
import re
from pathlib import Path
from typing import Any

import c_package_artifacts as packages
import cargo_release_inventory

ROOT = Path(__file__).resolve().parents[2]
CI = ROOT / ".github/workflows/ci.yml"
VERSION = cargo_release_inventory.load_inventory().release_version
PRERELEASE = "-" in VERSION
# A prerelease is accepted on its development branch, a stable release on master.
SOURCE_BRANCH = "v3" if PRERELEASE else "master"
POLICY = ROOT / f".github/release/c-{VERSION}.json"
# The runtime, its archive and installed package metadata share the header's ABI.
ABI = packages.ABI_VERSION
TARGET = packages.TARGET
CLI = f"type-bridge-cli-artifact-{TARGET}.tar.gz"
RUNTIME = packages.RUNTIME_ARCHIVE
GENERATED = packages.GENERATED_ARCHIVE
SECURITY_FILES = [
    "artifact-manifest.json",
    "cli.spdx.json",
    "runtime.spdx.json",
    "generated.spdx.json",
    "rustsec-report.json",
    "security-scan.json",
    "provenance.json",
    "signature-policy.json",
]
ARTIFACTS = {
    "standalone-cli-artifact-linux-x86_64-gnu": [CLI],
    "c-package-artifacts-linux-x86_64-gnu": [RUNTIME, GENERATED],
    "c-distribution-security-linux-x86_64-gnu": SECURITY_FILES,
    "c-artifact-clean-consumer-linux-x86_64-gnu": ["c-artifact-clean-consumer.json"],
    "c-artifact-live-consumer-linux-x86_64-gnu": [
        "c-artifact-live-journey.json",
        "c-artifact-acceptance-report.json",
    ],
}
PUBLIC_FILES = {
    CLI: f"type-bridge-cli-{VERSION}-{TARGET}.tar.gz",
    RUNTIME: f"type-bridge-c-runtime-{VERSION}-abi-{packages.ABI_LINE}-{TARGET}.tar.gz",
    GENERATED: f"type-bridge-c-sdk-example-{VERSION}.tar.gz",
}
EVIDENCE = f"type-bridge-c-evidence-{VERSION}.tar.gz"
RECEIPT = f"type-bridge-c-verification-{VERSION}.json"
PROMOTION = f"type-bridge-c-promotion-{VERSION}.json"
VERIFY_ARTIFACT = f"c-verified-release-{VERSION}"
VERIFY_JOB = "Verify FULL C release artifacts"
PUBLISH_JOB = "Promote verified C release artifacts"
WORKFLOW = ".github/workflows/c-release.yml"
IDENTITY = f"https://github.com/ds1sqe/type-bridge/{WORKFLOW}@refs/tags/v{VERSION}"


def expand(value: str, matrix: dict[str, str]) -> str:
    return re.sub(r"\$\{\{ matrix\.([\w-]+) \}\}", lambda m: matrix[m[1]], value)


# Promotion accepts a CI run of either event on the source branch.
CI_EVENTS = ("push", "workflow_dispatch")
# The step runs in one of these events and is skipped in the other.
EITHER = "success-or-skipped"


def step_enabled(expression: str, matrix: dict[str, str], runner: str, event: str) -> bool:
    """Evaluate only the closed comparison grammar used by this CI workflow."""
    run = {"github.event_name": event, "github.ref": f"refs/heads/{SOURCE_BRANCH}"}
    if expression in {"always()", "success()"}:
        return True
    if expression == "failure()":
        return False
    results = []
    for term in expression.split("&&"):
        match = re.fullmatch(
            r"(matrix\.[\w-]+|runner\.os|github\.event_name|github\.ref)\s*(==|!=)\s*'([^']*)'",
            term.strip(),
        )
        if match is None:
            raise ValueError(f"Unreviewed CI condition: {expression}")
        if match[1] in run:
            actual = run[match[1]]
        elif match[1] == "runner.os":
            actual = runner
        else:
            actual = matrix[match[1].removeprefix("matrix.")]
        results.append((actual == match[3]) == (match[2] == "=="))
    return all(results)


def workflow_jobs() -> dict[str, dict[str, str]]:
    # Only policy maintenance uses YAML. Promotion consumes committed JSON and
    # therefore needs no dependency installer or build toolchain.
    import yaml

    workflow = yaml.load(CI.read_text(), Loader=yaml.BaseLoader)
    result = {}
    for job in workflow["jobs"].values():
        matrix = job.get("strategy", {}).get("matrix", {})
        dimensions = {k: v for k, v in matrix.items() if k not in {"include", "exclude"}}
        if "exclude" in matrix:
            raise ValueError("CI exclusions need an explicit policy implementation")
        cells = [
            dict(zip(dimensions, row, strict=True))
            for row in itertools.product(*dimensions.values())
        ]
        if not dimensions:
            cells = [] if matrix.get("include") else [{}]
        for addition in matrix.get("include", []):
            matches = [
                cell
                for cell in cells
                if all(cell[k] == v for k, v in addition.items() if k in dimensions)
            ]
            if dimensions and matches:
                for cell in matches:
                    cell.update(addition)
            else:
                cells.append(addition.copy())
        for cell in cells:
            runner_name = expand(job["runs-on"], cell)
            runner = (
                "Windows"
                if runner_name.startswith("windows")
                else "macOS"
                if runner_name.startswith("macos")
                else "Linux"
            )
            name = expand(job["name"], cell)
            if name in result:
                raise ValueError(f"Duplicate CI job: {name}")
            steps = {}
            for step in job["steps"]:
                step_name = expand(step["name"], cell)
                if step_name in steps:
                    raise ValueError(f"Duplicate CI step: {name}/{step_name}")
                condition = step.get("if", "success()")
                enabled = {step_enabled(condition, cell, runner, event) for event in CI_EVENTS}
                steps[step_name] = (
                    EITHER if len(enabled) > 1 else "success" if enabled.pop() else "skipped"
                )
            result[name] = steps
    return result


def abi_contract() -> dict[str, Any]:
    """Bind the selected runtime to the complete current public header."""
    contract = json.loads((ROOT / "tests/contracts/c-abi.json").read_text())
    header = (ROOT / contract["header"]).read_bytes()
    exports = sorted(
        set(re.findall(r"TYPE_BRIDGE_CALL\s+(type_bridge_[a-z0-9_]+)\s*\(", header.decode()))
    )
    if (
        contract["version"] != ABI
        or contract["header_sha256"] != hashlib.sha256(header).hexdigest()
        or contract["exports"] != exports
    ):
        raise ValueError("C ABI contract disagrees with the public header")
    return {key: contract[key] for key in ("header", "header_sha256", "exports")}


def selected_policy() -> dict[str, Any]:
    import yaml

    release_workflow = yaml.load((ROOT / WORKFLOW).read_text(), Loader=yaml.BaseLoader)
    return {
        "format": "typebridge.c-release-policy/v1",
        "version": VERSION,
        "repository": "ds1sqe/type-bridge",
        "repository_id": 1085407082,
        "tag": f"v{VERSION}",
        "abi": ABI,
        "abi_contract": abi_contract(),
        "target": TARGET,
        "runner": "ubuntu-24.04",
        "linkage": "shared",
        "typedb": "3.16.0-rc1",
        "semantic_profile": "typedb-3.13.6/v1",
        "workflow": WORKFLOW,
        "certificate_identity": IDENTITY,
        "certificate_issuer": "https://token.actions.githubusercontent.com",
        "cosign_version": "3.0.6",
        "artifact_disposition": "unchanged; promotion is a separate signed record",
        "ci_workflow_sha256": hashlib.sha256(CI.read_bytes()).hexdigest(),
        "ci_jobs": workflow_jobs(),
        "ci_artifacts": ARTIFACTS,
        "public_files": PUBLIC_FILES,
        "evidence": EVIDENCE,
        "verification_receipt": RECEIPT,
        "promotion_record": PROMOTION,
        "verification_artifact": VERIFY_ARTIFACT,
        "verification_steps": {
            step["name"]: "success" for step in release_workflow["jobs"]["verify"]["steps"]
        },
        "recovery": "draft-only; absent-or-identical payloads; verify and retain existing signatures",
    }


if __name__ == "__main__":
    POLICY.write_text(json.dumps(selected_policy(), indent=2, sort_keys=True) + "\n")
