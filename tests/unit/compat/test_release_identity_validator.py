"""Hostile tests for the pre-publication release identity gate."""

from __future__ import annotations

import importlib.util
import json
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path
from types import ModuleType
from typing import Any

import pytest

ROOT = Path(__file__).resolve().parents[3]
VALIDATOR_PATH = ROOT / "scripts/ci/validate_release_identity.py"


def load_module(name: str, path: Path) -> ModuleType:
    """Load one standalone CI validator without making scripts a package."""
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


validator = load_module("validate_release_identity", VALIDATOR_PATH)
# -I keeps the test environment out; the copied scripts import each other.
RUN_SCRIPT = (
    "import runpy, sys; root = sys.argv.pop(1); sys.path.insert(0, root); "
    "runpy.run_path(root + '/validate_release_identity.py', run_name='__main__')"
)
VERSION = validator.TARGET_RELEASE_VERSION
PYTHON_VERSION = validator.python_release_version(VERSION)
TAG = f"v{VERSION}"
CHANNEL = validator.publication_channel(VERSION)
GENERATED_PACKAGES = (
    "crates/schema-codegen/src/rust/package.toml",
    "crates/schema-codegen/src/typescript/package.json",
)

# Keep a final-driver fixture for provenance mutations even when the
# repository pins a release candidate.
REPOSITORY_DRIVER_PIN = validator.TYPEDB_RUNTIME_BAND9_PIN_PATTERN.findall(
    (ROOT / "type-bridge-core/crates/typedb-runtime/src/lib.rs").read_text()
)[0]
STABLE_DRIVER_PIN = REPOSITORY_DRIVER_PIN.partition("+")[0].partition("-")[0]
DRIVER_PIN_FILES = (
    "Cargo.lock",
    "crates/typedb-runtime/Cargo.toml",
    "crates/typedb-runtime/src/lib.rs",
    "python/type_bridge_core/THIRD_PARTY_NOTICES.md",
    "crates/node/THIRD_PARTY_NOTICES.md",
    "vendor/README.md",
)
_MAJOR, _MINOR, _PATCH = STABLE_DRIVER_PIN.split(".")
PIN = STABLE_DRIVER_PIN
NEXT_PIN = f"{_MAJOR}.{_MINOR}.{int(_PATCH) + 1}"
OTHER_PIN = f"{_MAJOR}.{_MINOR}.{int(_PATCH) + 9}"
STABLE_WORKSPACE_MANIFEST: Path | None = None


@pytest.fixture(scope="module", autouse=True)
def stable_workspace(tmp_path_factory: pytest.TempPathFactory) -> None:
    """Build the stable-pin workspace copy that ``validate`` uses by default."""
    global STABLE_WORKSPACE_MANIFEST
    STABLE_WORKSPACE_MANIFEST = copy_workspace_manifests(tmp_path_factory.mktemp("stable-pin"))


def validate(**overrides: object) -> dict[str, Any]:
    """Run the gate against the stable-pin workspace and repository authorities."""
    assert STABLE_WORKSPACE_MANIFEST is not None
    arguments: dict[str, object] = {
        "tag": TAG,
        "artifact_contract": validator.ARTIFACT_CONTRACT_CARGO_INCLUSIVE,
        "release_channel": CHANNEL,
        "workspace_manifest": STABLE_WORKSPACE_MANIFEST,
        "root_python_manifest": ROOT / "pyproject.toml",
        "core_python_manifest": ROOT / "type-bridge-core/pyproject.toml",
        "node_package": ROOT / "type-bridge-core/crates/node/package.json",
        "release_workflow": ROOT / ".github/workflows/release.yml",
    }
    arguments.update(overrides)
    return validator.validate_release_identity(**arguments)


def copy_root_python_authorities(tmp_path: Path) -> tuple[Path, Path]:
    """Copy the facade manifest and import-visible version authority."""
    manifest = tmp_path / "pyproject.toml"
    package_init = tmp_path / "type_bridge/__init__.py"
    package_init.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(ROOT / "pyproject.toml", manifest)
    shutil.copyfile(ROOT / "type_bridge/__init__.py", package_init)
    return manifest, package_init


def copy_workspace_manifests(tmp_path: Path) -> Path:
    """Copy the manifest graph plus source-backed release identity constants."""
    source_root = ROOT / "type-bridge-core"
    target_root = tmp_path / "type-bridge-core"
    workspace_payload = tomllib.loads((source_root / "Cargo.toml").read_text())
    target_root.mkdir()
    shutil.copyfile(source_root / "Cargo.toml", target_root / "Cargo.toml")
    shutil.copyfile(source_root / "Cargo.lock", target_root / "Cargo.lock")
    shutil.copyfile(source_root.parent / "LICENSE", target_root.parent / "LICENSE")
    shutil.copyfile(source_root / "LICENSE", target_root / "LICENSE")
    for member in workspace_payload["workspace"]["members"]:
        target = target_root / member
        target.mkdir(parents=True)
        shutil.copyfile(source_root / member / "Cargo.toml", target / "Cargo.toml")
    for relative in GENERATED_PACKAGES:
        target = target_root / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source_root / relative, target)
    for relative in validator.HISTORICAL_BAND9_PACKAGES:
        target = target_root / relative
        target.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source_root / relative / "Cargo.toml", target / "Cargo.toml")
        shutil.copyfile(source_root / relative / "README.md", target / "README.md")
        shutil.copyfile(source_root / relative / "LICENSE", target / "LICENSE")
    runtime_source = target_root / "crates/typedb-runtime/src"
    runtime_source.mkdir()
    shutil.copyfile(
        source_root / "crates/typedb-runtime/src/lib.rs",
        runtime_source / "lib.rs",
    )
    python_notice = target_root / "python/type_bridge_core/THIRD_PARTY_NOTICES.md"
    python_notice.parent.mkdir(parents=True)
    shutil.copyfile(
        source_root / "python/type_bridge_core/THIRD_PARTY_NOTICES.md",
        python_notice,
    )
    shutil.copyfile(
        source_root / "crates/node/THIRD_PARTY_NOTICES.md",
        target_root / "crates/node/THIRD_PARTY_NOTICES.md",
    )
    shutil.copyfile(source_root / "vendor/README.md", target_root / "vendor/README.md")
    for relative in DRIVER_PIN_FILES:
        path = target_root / relative
        path.write_bytes(
            path.read_bytes().replace(REPOSITORY_DRIVER_PIN.encode(), STABLE_DRIVER_PIN.encode())
        )
    return target_root / "Cargo.toml"


def locked_component(name: str) -> dict[str, str]:
    """Read one TypeDB component's checksum and source from the repository lock."""
    lock = tomllib.loads((ROOT / "type-bridge-core/Cargo.lock").read_text())
    (package,) = [row for row in lock["package"] if row["name"] == name]
    return {
        "checksum": package["checksum"],
        "source": package["source"],
        "version": STABLE_DRIVER_PIN,
    }


DRIVER_CHECKSUM = locked_component("typedb-driver")["checksum"]


def copy_release_graph_authorities(tmp_path: Path) -> tuple[Path, Path, Path]:
    """Copy the ordinary workflow and exact Cargo candidate authorities."""
    workflow = tmp_path / ".github/workflows/release.yml"
    builder = tmp_path / "scripts/ci/cargo_release_candidate.py"
    publisher = tmp_path / "scripts/ci/publish_cargo_release_candidate.py"
    workflow.parent.mkdir(parents=True)
    builder.parent.mkdir(parents=True)
    shutil.copyfile(ROOT / ".github/workflows/release.yml", workflow)
    shutil.copyfile(ROOT / "scripts/ci/cargo_release_candidate.py", builder)
    shutil.copyfile(ROOT / "scripts/ci/publish_cargo_release_candidate.py", publisher)
    return workflow, builder, publisher


def replace_lock_package_text(
    workspace: Path,
    package: str,
    old: str,
    new: str,
) -> None:
    """Replace text only inside one copied Cargo.lock package block."""
    lock = workspace.parent / "Cargo.lock"
    source = lock.read_text()
    marker = f'[[package]]\nname = "{package}"'
    prefix, found, remainder = source.partition(marker)
    assert found
    block, next_marker, suffix = remainder.partition("\n[[package]]")
    assert old in block
    block = block.replace(old, new, 1)
    lock.write_text(prefix + marker + block + next_marker + suffix)


def replace_both_native_notices(workspace: Path, old: str, new: str) -> None:
    """Apply one hostile mutation without tripping byte-parity first."""
    for relative in (
        "python/type_bridge_core/THIRD_PARTY_NOTICES.md",
        "crates/node/THIRD_PARTY_NOTICES.md",
    ):
        notice = workspace.parent / relative
        source = notice.read_text()
        assert old in source
        notice.write_text(source.replace(old, new, 1))


def test_repository_cargo_inclusive_identity_is_complete() -> None:
    report = validate()

    assert report["status"] == "ok"
    assert report["artifact_contract"] == "cargo-inclusive"
    assert report["crates_io_mutation"] is True
    assert report["release_channel"] == CHANNEL
    assert report["tag"] == TAG
    assert report["version"] == VERSION
    assert report["python_version"] == PYTHON_VERSION
    assert report["python_core_requirement"] == f"type-bridge-core=={PYTHON_VERSION}"
    assert report["python_package_version"] == PYTHON_VERSION
    assert report["node_package_lock_version"] == VERSION
    assert report["npm_dist_tag"] == validator.npm_dist_tag(VERSION)
    assert report["server_oci_aliases"] == validator.server_oci_aliases(VERSION)
    assert report["server_oci_signing_identity"].endswith(f"release.yml@refs/tags/{TAG}")
    assert set(report["cargo_licenses"].values()) == {
        "MIT",
        "Apache-2.0",
        "MPL-2.0",
    }
    assert "typedb_runtime_band7_driver_pin" not in report
    assert report["typedb_runtime_driver_pin"] == STABLE_DRIVER_PIN
    assert report["typedb_runtime_band9_driver_pin"] == STABLE_DRIVER_PIN
    assert report["typedb_runtime_band9_components"] == {
        "typedb-driver": locked_component("typedb-driver"),
        "typedb-protocol": locked_component("typedb-protocol"),
    }
    assert report["historical_band9_quarantine"] == [
        "type-bridge-typedb-driver-b9",
        "type-bridge-typedb-protocol-b9",
    ]


def test_stable_release_accepts_repository_driver_pin() -> None:
    report = validate(workspace_manifest=ROOT / "type-bridge-core/Cargo.toml")
    assert report["typedb_runtime_driver_pin"] == REPOSITORY_DRIVER_PIN


@pytest.mark.parametrize("pin", ["3.16.0-rc0", "3.16.0-rc1", "3.17.0-rc0", "3.15.0"])
def test_stable_release_requires_the_supported_driver_series(tmp_path: Path, pin: str) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    for relative in DRIVER_PIN_FILES:
        path = workspace.parent / relative
        path.write_text(path.read_text().replace(PIN, pin))
    if pin.startswith("3.16."):
        assert validate(workspace_manifest=workspace)["typedb_runtime_driver_pin"] == pin
    else:
        with pytest.raises(validator.ValidationError, match="must be a TypeDB 3.16.x release"):
            validate(workspace_manifest=workspace)


def test_repository_cargo_graph_is_complete_and_ordered() -> None:
    report = validate()

    assert report["status"] == "ok"
    assert report["crates_io_mutation"] is True
    assert report["cargo_publication_plan"] == list(validator.EXPECTED_NEW_CRATES)
    assert report["cargo_manifest_publishable_crates"] == list(validator.PUBLISHED_CRATES)
    assert "unpublished_v2_crates" not in report
    assert report["retired_crates"] == ["type-bridge-migration", "type-bridge-toml-transpiler"]
    assert not set(report["retired_crates"]) & set(report["cargo_publication_plan"])
    assert validator.PREEXISTING_CRATES == ()
    assert not set(validator.PREEXISTING_CRATES) & set(validator.EXPECTED_NEW_CRATES)
    assert report["unpublished_crates"] == [
        "type-bridge-c",
        "type-bridge-core",
        "type-bridge-node",
        "type-bridge-perf",
        "type-bridge-perf-stages",
    ]
    dependency_order = report["cargo_manifest_dependency_order"]
    assert isinstance(dependency_order, dict)
    assert dependency_order["type-bridge-core-lib"] == ["type-bridge-contract"]
    assert dependency_order["type-bridge-schema-migration-typedb"] == [
        "type-bridge-contract",
        "type-bridge-core-lib",
        "type-bridge-orm",
        "type-bridge-query",
        "type-bridge-schema",
        "type-bridge-schema-compat",
        "type-bridge-schema-migration",
    ]
    assert {
        (entry["package"], entry["unpublished_dependency"])
        for entry in report["rust_publication_blockers"]
    } == validator.KNOWN_PUBLICATION_BLOCKER_EDGES
    cargo_packages = report["cargo_packages"]
    assert isinstance(cargo_packages, dict)
    assert all(
        isinstance(package, str) and isinstance(version, str)
        for package, version in cargo_packages.items()
    )
    assert set(cargo_packages) == {
        "type-bridge",
        "type-bridge-c",
        "type-bridge-cli",
        "type-bridge-contract",
        "type-bridge-core",
        "type-bridge-core-lib",
        "type-bridge-node",
        "type-bridge-orm",
        "type-bridge-perf",
        "type-bridge-perf-stages",
        "type-bridge-query",
        "type-bridge-schema",
        "type-bridge-schema-codegen",
        "type-bridge-schema-compat",
        "type-bridge-schema-migration",
        "type-bridge-schema-migration-typedb",
        "type-bridge-server",
        "type-bridge-workspace",
        "type-bridge-typedb-runtime",
    }


@pytest.mark.parametrize(
    ("directory", "package_name"),
    [
        ("contract", "type-bridge-contract"),
        ("schema", "type-bridge-schema"),
        ("query", "type-bridge-query"),
        ("schema-migration", "type-bridge-schema-migration"),
        ("schema-migration-typedb", "type-bridge-schema-migration-typedb"),
        ("schema-codegen", "type-bridge-schema-codegen"),
        ("schema-compat", "type-bridge-schema-compat"),
        ("workspace", "type-bridge-workspace"),
        ("cli", "type-bridge-cli"),
    ],
)
def test_crate_manifest_is_first_party_and_crates_io_publishable(
    directory: str,
    package_name: str,
) -> None:
    manifest = tomllib.loads(
        (ROOT / "type-bridge-core/crates" / directory / "Cargo.toml").read_text()
    )["package"]

    assert manifest["name"] == package_name
    assert manifest["version"] == VERSION
    assert manifest["publish"] == ["crates-io"]


@pytest.mark.parametrize(
    ("directory", "package_name"),
    [
        ("c", "type-bridge-c"),
        ("python", "type-bridge-core"),
        ("node", "type-bridge-node"),
    ],
)
def test_binding_crate_manifest_remains_first_party_and_unpublished(
    directory: str,
    package_name: str,
) -> None:
    manifest = tomllib.loads(
        (ROOT / "type-bridge-core/crates" / directory / "Cargo.toml").read_text()
    )["package"]

    assert manifest["name"] == package_name
    assert manifest["version"] == VERSION
    assert manifest["publish"] is False


def test_repository_workflow_uses_the_cargo_inclusive_contract() -> None:
    workflow = ROOT / ".github/workflows/release.yml"
    source = workflow.read_text()

    assert "validate_historical_band9_registry.py" in source
    assert "validate_latest_typedb_driver_pin.py" in source
    assert "--artifact-contract cargo-inclusive" in source
    validator.workflow_preflight_sequences(workflow)
    validator.workflow_registry_preflight_sequences(workflow)


def test_release_workflow_must_bind_the_centralized_cargo_graph(tmp_path: Path) -> None:
    workflow, _, _ = copy_release_graph_authorities(tmp_path)
    workflow.write_text(
        workflow.read_text().replace(
            "python scripts/ci/publish_cargo_release_candidate.py publish",
            "echo cargo publish omitted",
            1,
        )
    )

    with pytest.raises(validator.ValidationError, match="exactly once with publish"):
        validator.workflow_publish_sequence(workflow)


def test_centralized_cargo_publish_order_cannot_drift(tmp_path: Path) -> None:
    workflow, _, publisher = copy_release_graph_authorities(tmp_path)
    source = publisher.read_text()
    marker = "for candidate in bundle.packages:"
    assert source.count(marker) == 1
    publisher.write_text(source.replace(marker, "for candidate in reversed(bundle.packages):", 1))

    with pytest.raises(validator.ValidationError, match="publication loop is malformed"):
        validate(release_workflow=workflow)


def test_centralized_cargo_preflight_loop_cannot_be_bypassed(tmp_path: Path) -> None:
    workflow, builder, _ = copy_release_graph_authorities(tmp_path)
    source = builder.read_text()
    marker = "for package in inventory.public_packages:"
    assert source.count(marker) == 1
    builder.write_text(source.replace(marker, "for package in ():", 1))

    with pytest.raises(validator.ValidationError, match="staged package loop is malformed"):
        validator.workflow_preflight_sequences(workflow)


@pytest.mark.parametrize(
    ("old", "new", "message"),
    [
        (
            "tool: cargo-about@0.9.1",
            "tool: cargo-about@latest",
            "pinned cargo-about 0.9.1",
        ),
        (
            "python scripts/ci/generate_native_dependency_notice.py --check",
            "echo native notice check omitted",
            "freshness gate",
        ),
        (
            "python scripts/ci/validate_cargo_rustdoc.py",
            "echo public Cargo rustdoc gate omitted",
            "Cargo rustdoc gate",
        ),
        (
            "python scripts/ci/cargo_release_candidate.py build",
            "echo Cargo graph packaging omitted",
            "package the Cargo graph",
        ),
        (
            "python scripts/ci/validate_rust_release_artifacts.py",
            "echo Rust archive gate omitted",
            "Rust archive-content gate",
        ),
    ],
)
def test_release_workflow_requires_ordered_native_artifact_gates(
    tmp_path: Path,
    old: str,
    new: str,
    message: str,
) -> None:
    workflow = tmp_path / "release.yml"
    source = (ROOT / ".github/workflows/release.yml").read_text()
    assert source.count(old) == 1
    workflow.write_text(source.replace(old, new, 1))

    with pytest.raises(validator.ValidationError, match=message):
        validator.validate_native_notice_workflow(workflow)


@pytest.mark.parametrize(
    ("old", "new"),
    [
        (
            "for alias in ${SERVER_OCI_ALIASES:-}; do",
            "for alias in 2.0 2 latest; do",
        ),
        (
            "release.yml@refs/tags/${{ env.RELEASE_TAG }}'",
            "release.yml@refs/tags/v2[.]0[.]0$'",
        ),
        (
            '"aliases": os.environ.get("SERVER_OCI_ALIASES", "").split(),',
            '"aliases": ["2.0", "2", "latest"],',
        ),
    ],
)
def test_server_oci_channel_identity_drift_hard_fails(
    tmp_path: Path,
    old: str,
    new: str,
) -> None:
    workflow = tmp_path / "release.yml"
    source = (ROOT / ".github/workflows/release.yml").read_text()
    assert source.count(old) == 1
    workflow.write_text(source.replace(old, new, 1))

    with pytest.raises(
        validator.ValidationError,
        match="release/OCI channel identities",
    ):
        validator.validate_server_oci_release_channels(workflow)


def test_release_tag_freeze_and_publisher_rechecks_cannot_be_bypassed(tmp_path: Path) -> None:
    workflow = tmp_path / "release.yml"
    source = (ROOT / ".github/workflows/release.yml").read_text()
    node = validator._release_workflow_job(source, "publish-node-npm")
    check = '          test "$tag_object" = "$EXPECTED_RELEASE_TAG_OBJECT"\n'
    assert node.count(check) == 1
    workflow.write_text(source.replace(node, node.replace(check, "", 1), 1))

    with pytest.raises(validator.ValidationError, match="publish-node-npm tag-object equality"):
        validator.validate_server_oci_release_channels(workflow)


def test_stable_cosign_identity_cannot_be_broadened(tmp_path: Path) -> None:
    workflow = tmp_path / "release.yml"
    source = (ROOT / ".github/workflows/release.yml").read_text()
    exact = "release.yml@refs/tags/${{ env.RELEASE_TAG }}"
    assert source.count(exact) == 1
    workflow.write_text(source.replace(exact, "release.yml@refs/tags/.*$", 1))

    with pytest.raises(validator.ValidationError, match="Cosign identities"):
        validator.validate_server_oci_release_channels(workflow)


def test_cargo_publication_must_follow_the_first_npm_mutation(tmp_path: Path) -> None:
    workflow = tmp_path / "release.yml"
    source = (ROOT / ".github/workflows/release.yml").read_text()
    crates = validator._release_workflow_job(source, "publish-crates")
    guarded = "    needs: [release-tag-preflight, publish-node-npm, validate-release-identity]\n"
    assert guarded in crates
    workflow.write_text(
        source.replace(
            crates,
            crates.replace(guarded, "    needs: release-tag-preflight\n", 1),
            1,
        )
    )

    with pytest.raises(validator.ValidationError, match="npm-first Cargo publication"):
        validator.validate_server_oci_release_channels(workflow)


def test_publisher_without_needs_is_reported_as_validation_failure(tmp_path: Path) -> None:
    workflow = tmp_path / "release.yml"
    source = (ROOT / ".github/workflows/release.yml").read_text()
    crates = validator._release_workflow_job(source, "publish-crates")
    needs = "    needs: [release-tag-preflight, publish-node-npm, validate-release-identity]\n"
    assert crates.count(needs) == 1
    workflow.write_text(source.replace(crates, crates.replace(needs, "", 1), 1))

    with pytest.raises(validator.ValidationError, match="frozen-tag dependency"):
        validator.validate_server_oci_release_channels(workflow)


def test_crate_cannot_be_marked_unpublished(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / "crates/contract/Cargo.toml"
    manifest.write_text(
        manifest.read_text().replace('publish = ["crates-io"]', "publish = false", 1)
    )

    with pytest.raises(validator.ValidationError, match="publishable package set"):
        validate(workspace_manifest=workspace)


def test_historical_band9_quarantine_docs_state_external_compatibility_policy() -> None:
    for relative in validator.HISTORICAL_BAND9_PACKAGES:
        readme = " ".join((ROOT / "type-bridge-core" / relative / "README.md").read_text().split())
        assert "not a current/2.0 release input" in readme
        assert "type-bridge-typedb-driver-b9@3.12.0" in readme
        assert "type-bridge-typedb-protocol-b9@3.12.0" in readme
        assert "must remain non-yanked" in readme
        assert "must never republish or" in readme
        assert "yank them" in readme


@pytest.mark.parametrize("relative", validator.HISTORICAL_BAND9_PACKAGES)
def test_historical_band9_package_must_remain_publish_false(
    tmp_path: Path,
    relative: str,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / relative / "Cargo.toml"
    manifest.write_text(manifest.read_text().replace("publish = false", "publish = true", 1))

    with pytest.raises(validator.ValidationError, match="must remain publish=false"):
        validate(workspace_manifest=workspace)


@pytest.mark.parametrize("relative", validator.HISTORICAL_BAND9_PACKAGES)
def test_historical_band9_package_must_retain_quarantine_wording(
    tmp_path: Path,
    relative: str,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / relative / "Cargo.toml"
    manifest.write_text(
        manifest.read_text().replace(
            "Historical quarantined",
            "Republished compatibility",
            1,
        )
    )

    with pytest.raises(validator.ValidationError, match="quarantine warning"):
        validate(workspace_manifest=workspace)


@pytest.mark.parametrize("relative", validator.HISTORICAL_BAND9_PACKAGES)
def test_historical_band9_readme_must_forbid_consumption(
    tmp_path: Path,
    relative: str,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    readme = workspace.parent / relative / "README.md"
    readme.write_text(readme.read_text().replace("forbidden for", "available for", 1))

    with pytest.raises(validator.ValidationError, match="README.*missing"):
        validate(workspace_manifest=workspace)


@pytest.mark.parametrize("relative", validator.HISTORICAL_BAND9_PACKAGES)
def test_historical_band9_package_must_remain_explicitly_excluded(
    tmp_path: Path,
    relative: str,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    workspace.write_text(workspace.read_text().replace(f'    "{relative}",\n', "", 1))

    with pytest.raises(validator.ValidationError, match="explicitly excluded"):
        validate(workspace_manifest=workspace)


@pytest.mark.parametrize("relative", validator.HISTORICAL_BAND9_PACKAGES)
def test_historical_band9_package_cannot_reenter_workspace_members(
    tmp_path: Path,
    relative: str,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    workspace.write_text(
        workspace.read_text().replace(
            "members = [\n",
            f'members = [\n    "{relative}",\n',
            1,
        )
    )

    with pytest.raises(validator.ValidationError, match="must not be workspace members"):
        validate(workspace_manifest=workspace)


def test_workspace_dependency_cannot_rename_a_historical_band9_package(
    tmp_path: Path,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    marker = "[workspace.dependencies]\n"
    source = workspace.read_text()
    assert marker in source
    workspace.write_text(
        source.replace(
            marker,
            marker + 'retired-driver = { package = "type-bridge-typedb-driver-b9", '
            'path = "vendor/typedb-driver-b9" }\n',
            1,
        )
    )

    with pytest.raises(validator.ValidationError, match="forbidden historical band-9"):
        validate(workspace_manifest=workspace)


@pytest.mark.parametrize(
    ("relative", "section", "declaration"),
    [
        (
            "crates/python/Cargo.toml",
            "dependencies",
            'type_bridge_typedb_driver_b9 = { package = "typedb-driver", version = "=3.12.0" }',
        ),
        (
            "crates/node/Cargo.toml",
            "build-dependencies",
            'retired-driver = { package = "type-bridge-typedb-driver-b9", '
            'path = "../../vendor/typedb-driver-b9" }',
        ),
    ],
)
def test_unpublished_binding_manifest_cannot_reference_historical_band9(
    tmp_path: Path,
    relative: str,
    section: str,
    declaration: str,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / relative
    marker = f"[{section}]\n"
    source = manifest.read_text()
    assert marker in source
    manifest.write_text(source.replace(marker, marker + declaration + "\n", 1))

    with pytest.raises(validator.ValidationError, match="forbidden historical band-9"):
        validate(workspace_manifest=workspace)


@pytest.mark.parametrize("section", ("dependencies", "build-dependencies"))
def test_target_specific_manifest_cannot_reference_historical_band9(
    tmp_path: Path,
    section: str,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / "crates/python/Cargo.toml"
    with manifest.open("a", encoding="utf-8") as source:
        source.write(
            f"\n[target.'cfg(any())'.{section}]\n"
            'retired-protocol = { package = "typedb-protocol", '
            'path = "../../vendor/typedb-protocol-b9" }\n'
        )

    with pytest.raises(validator.ValidationError, match="forbidden historical band-9"):
        validate(workspace_manifest=workspace)


def test_historical_band9_package_must_be_absent_from_cargo_lock(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    lock = workspace.parent / "Cargo.lock"
    with lock.open("a", encoding="utf-8") as source:
        source.write('\n[[package]]\nname = "type-bridge-typedb-driver-b9"\nversion = "3.12.0"\n')

    with pytest.raises(validator.ValidationError, match="lockfile contains a forbidden"):
        validate(workspace_manifest=workspace)


def test_historical_band9_dependency_must_be_absent_from_cargo_lock(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    replace_lock_package_text(
        workspace,
        "typedb-driver",
        ' "typedb-protocol",',
        ' "typedb-protocol",\n "type-bridge-typedb-protocol-b9 3.12.0",',
    )

    with pytest.raises(validator.ValidationError, match="lockfile contains a forbidden"):
        validate(workspace_manifest=workspace)


@pytest.mark.parametrize(
    "tag",
    (
        "v3.0.0-pre0",
        "v3.0.0-pre.0",
        "v3.0.0rc0",
        "v3.0.0-rc99",
        "v3.0.0" if "-" in VERSION else "v3.0.0-rc0",
    ),
)
def test_candidate_channel_rejects_every_other_tag(tag: str) -> None:
    with pytest.raises(validator.ValidationError, match="not armed for this channel"):
        validator.validate_release_identity(
            tag=tag,
            artifact_contract=validator.ARTIFACT_CONTRACT_PYTHON_NPM_ONLY,
            release_channel=validator.RELEASE_CHANNEL_CANDIDATE,
            workspace_manifest=ROOT / "type-bridge-core/Cargo.toml",
            root_python_manifest=ROOT / "pyproject.toml",
            core_python_manifest=ROOT / "type-bridge-core/pyproject.toml",
            node_package=ROOT / "type-bridge-core/crates/node/package.json",
            release_workflow=ROOT / ".github/workflows/release.yml",
        )


def test_release_channel_identity_mapping_is_exact() -> None:
    identity = (VERSION, PYTHON_VERSION)
    assert validator.release_identity_versions(TAG, "candidate") == identity
    assert validator.release_identity_versions(TAG, CHANNEL) == identity
    other = "stable" if CHANNEL == "prerelease" else "prerelease"
    with pytest.raises(validator.ValidationError, match="Unknown release channel"):
        validator.release_identity_versions(TAG, other)


@pytest.mark.parametrize(
    ("version", "python", "channel", "npm_tag", "aliases"),
    [
        ("3.0.0-rc0", "3.0.0rc0", "prerelease", "next", []),
        ("3.0.0-rc1", "3.0.0rc1", "prerelease", "next", []),
        ("3.0.0", "3.0.0", "stable", "latest", ["3.0", "3", "latest"]),
        ("3.1.2", "3.1.2", "stable", "latest", ["3.1", "3", "latest"]),
    ],
)
def test_publication_destinations_follow_the_version(
    version: str, python: str, channel: str, npm_tag: str, aliases: list[str]
) -> None:
    assert validator.python_release_version(version) == python
    assert validator.publication_channel(version) == channel
    assert validator.npm_dist_tag(version) == npm_tag
    assert validator.server_oci_aliases(version) == aliases


@pytest.mark.parametrize("version", ["3.0.0-pre0", "3.0.0-rc.0", "3.0.0+build", "3.0"])
def test_version_without_an_exact_python_spelling_is_refused(version: str) -> None:
    with pytest.raises(validator.ValidationError, match="PEP 440"):
        validator.python_release_version(version)


def identity_workflow(version: str) -> str:
    """Return the repository workflow, armed for one version."""
    source = (ROOT / ".github/workflows/release.yml").read_text()
    python = validator.python_release_version
    names = {
        "NPM_DIST_TAG": validator.npm_dist_tag,
        "SERVER_OCI_ALIASES": lambda value: " ".join(validator.server_oci_aliases(value)),
        "PYTHON_RELEASE_VERSION": python,
        "RELEASE_VERSION": str,
    }
    for name, value in names.items():
        old = f"  {name}: '{value(VERSION)}'\n"
        assert source.count(old) == 1
        source = source.replace(old, f"  {name}: '{value(version)}'\n")
    channel = validator.publication_channel(version)
    return (
        source.replace(f"'v{VERSION}'", f"'v{version}'")
        .replace(f"refs/tags/v{VERSION}'", f"refs/tags/v{version}'")
        .replace(f"          - {CHANNEL}\n", f"          - {channel}\n")
        .replace(f"|| '{CHANNEL}' }}}}", f"|| '{channel}' }}}}")
    )


@pytest.mark.parametrize("version", ["3.0.0-rc0", "3.0.0-rc1", "3.0.0"])
def test_workflow_publishes_a_prerelease_or_a_stable_version(version: str) -> None:
    validator.validate_publication_identity(identity_workflow(version), version)


@pytest.mark.parametrize(
    ("old", "new", "message"),
    [
        ("NPM_DIST_TAG: 'next'", "NPM_DIST_TAG: 'latest'", "npm tag"),
        ("SERVER_OCI_ALIASES: ''", "SERVER_OCI_ALIASES: 'latest'", "OCI aliases"),
        ("SERVER_OCI_ALIASES: ''", "SERVER_OCI_ALIASES: '3'", "OCI aliases"),
        ("SERVER_OCI_ALIASES: ''", "SERVER_OCI_ALIASES: '3.0'", "OCI aliases"),
        ("      - 'v3.0.0-rc0'\n", "      - 'v3.0.0'\n", "tag trigger"),
        ("      - 'v3.0.0-rc0'\n", "      - 'v3.0.0-rc0'\n      - 'v3.0.0'\n", "tag trigger"),
        ("      - 'v3.0.0-rc0'\n", "      - 'v3*'\n", "tag trigger"),
        ("          - prerelease\n", "          - stable\n", "manual channels"),
        (
            "          - prerelease\n",
            "          - prerelease\n          - stable\n",
            "manual channels",
        ),
        ("|| 'prerelease' }}", "|| 'stable' }}", "tag channel"),
        ("RELEASE_VERSION: '3.0.0-rc0'", "RELEASE_VERSION: '3.0.0'", "release version"),
        (' --tag "$NPM_DIST_TAG"', "", "npm publication tag"),
        (' --tag "$NPM_DIST_TAG"', " --tag latest", "npm publication tag"),
        ('--tag "${image}:${version}" \\\n', '--tag "${image}:latest" \\\n', "OCI image tags"),
        ("prerelease: ${{ contains(env.RELEASE_VERSION, '-') }}", "prerelease: false", "GitHub"),
        ("'false' || ''", "'true' || ''", "GitHub"),
        ("          draft: true\n", "          draft: false\n", "GitHub"),
        (
            "    name: Publish Node package to npm\n",
            "    name: Publish Node package to npm\n    env:\n      NPM_DIST_TAG: latest\n",
            "repeated NPM_DIST_TAG",
        ),
        (
            '          image="ghcr.io/ds1sqe/type-bridge-server"\n          version=',
            "          SERVER_OCI_ALIASES=latest\n          version=",
            "repeated SERVER_OCI_ALIASES",
        ),
        (
            "          mkdir -p tmp/server-oci-release\n",
            '          echo "RELEASE_CHANNEL=stable" >> "$GITHUB_ENV"\n',
            "repeated RELEASE_CHANNEL",
        ),
    ],
)
def test_prerelease_source_cannot_publish_as_stable(old: str, new: str, message: str) -> None:
    source = identity_workflow("3.0.0-rc0")
    assert old in source
    with pytest.raises(validator.ValidationError, match=re.escape(message)):
        validator.validate_publication_identity(source.replace(old, new, 1), "3.0.0-rc0")


@pytest.mark.parametrize("job", ["release-tag-preflight", *validator.MUTATING_JOBS])
@pytest.mark.parametrize(
    "new",
    [
        "",
        "      github.ref == 'refs/tags/v3.0.0' &&\n",
        "      (github.ref == 'refs/tags/v3.0.0-rc0' || true) &&\n",
    ],
)
def test_each_publisher_requires_the_exact_prerelease_tag(job: str, new: str) -> None:
    source = identity_workflow("3.0.0-rc0")
    block = validator._release_workflow_job(source, job)
    guard = "      github.ref == 'refs/tags/v3.0.0-rc0' &&\n"
    assert block.count(guard) == 1
    hostile = source.replace(block, block.replace(guard, new), 1)
    with pytest.raises(validator.ValidationError, match="publication (tag )?guard"):
        validator.validate_publication_identity(hostile, "3.0.0-rc0")


def test_stable_workflow_is_refused_for_a_prerelease_source() -> None:
    with pytest.raises(validator.ValidationError, match="tag trigger"):
        validator.validate_publication_identity(identity_workflow("3.0.0"), "3.0.0-rc0")


@pytest.mark.parametrize(
    ("relative", "old", "new"),
    [
        (GENERATED_PACKAGES[0], f'"={VERSION}"', f'"{VERSION}"'),
        (GENERATED_PACKAGES[1], '"@type-bridge/node": "', '"@type-bridge/node": ">='),
        ("crates/orm/Cargo.toml", f'"={VERSION}"', f'"{VERSION}"'),
    ],
)
def test_first_party_requirements_are_exact(
    tmp_path: Path, relative: str, old: str, new: str
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    path = workspace.parent / relative
    assert old in path.read_text()
    path.write_text(path.read_text().replace(old, new, 1))
    with pytest.raises(validator.ValidationError, match="wrong runtime|must pin the release"):
        validate(workspace_manifest=workspace)


def test_every_first_party_requirement_in_the_source_is_exact() -> None:
    """Cover the dev-dependencies and private crates the publication gate leaves out."""
    seen = 0
    for path in sorted((ROOT / "type-bridge-core").glob("crates/*/Cargo.toml")):
        manifest = tomllib.loads(path.read_text())
        for scope in (manifest, *manifest.get("target", {}).values()):
            for table in ("dependencies", "dev-dependencies", "build-dependencies"):
                for name, value in scope.get(table, {}).items():
                    if name.startswith("type-bridge") and "version" in value:
                        assert value["version"] == f"={VERSION}", f"{path}: {name}"
                        seen += 1
    assert seen > 40


def test_the_stable_identity_passes_the_same_gate(tmp_path: Path) -> None:
    """A copy of this source with 3.0.0 and the stable settings is releasable."""
    workspace = copy_workspace_manifests(tmp_path)
    copy_root_python_authorities(tmp_path)
    core = workspace.parent
    shutil.copyfile(ROOT / "type-bridge-core/pyproject.toml", core / "pyproject.toml")
    node = core / "crates/node"
    for name in ("package.json", "package-lock.json"):
        shutil.copyfile(ROOT / "type-bridge-core/crates/node" / name, node / name)
    scripts = tmp_path / "scripts/ci"
    scripts.mkdir(parents=True)
    for source in (
        *(ROOT / "scripts/ci").glob("*.py"),
        ROOT / "scripts/ci/release_crates_graph.sh",
    ):
        shutil.copyfile(source, scripts / source.name)
    shutil.copyfile(
        ROOT / "scripts/ci/cargo_release_inventory.toml", scripts / "cargo_release_inventory.toml"
    )
    for path in (*tmp_path.rglob("*.toml"), *tmp_path.rglob("*.json"), *tmp_path.rglob("*.lock")):
        path.write_text(path.read_text().replace(VERSION, "3.0.0").replace(PYTHON_VERSION, "3.0.0"))
    for path in (tmp_path / "type_bridge/__init__.py",):
        path.write_text(path.read_text().replace(PYTHON_VERSION, "3.0.0"))
    template = core / GENERATED_PACKAGES[1]
    template.write_text(re.sub(r'(node": ")\^?3', r"\1^3", template.read_text()))
    workflow = tmp_path / ".github/workflows/release.yml"
    workflow.parent.mkdir(parents=True)
    workflow.write_text(identity_workflow("3.0.0"))

    def gate(channel: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [
                *(sys.executable, "-I", "-c", RUN_SCRIPT, str(scripts)),
                *("--artifact-contract", "cargo-inclusive"),
                *("--release-channel", channel),
                *("--tag", "v3.0.0"),
                *("--workspace", str(workspace)),
                *("--root-python", str(tmp_path / "pyproject.toml")),
                *("--root-python-init", str(tmp_path / "type_bridge/__init__.py")),
                *("--core-python", str(core / "pyproject.toml")),
                *("--node-package", str(node / "package.json")),
                *("--node-package-lock", str(node / "package-lock.json")),
                *("--release-workflow", str(workflow)),
            ],
            capture_output=True,
            text=True,
            check=False,
            timeout=60,
        )

    accepted = gate("stable")
    assert accepted.returncode == 0, accepted.stderr
    report = json.loads(accepted.stdout)
    assert report["npm_dist_tag"] == "latest"
    assert report["server_oci_aliases"] == ["3.0", "3", "latest"]
    assert gate("prerelease").returncode != 0


def test_release_artifact_contract_must_be_known() -> None:
    with pytest.raises(validator.ValidationError, match="Unknown release artifact contract"):
        validate(artifact_contract="python-maybe")


@pytest.mark.parametrize(
    "replacement",
    (
        f"type-bridge-core>={PYTHON_VERSION}",
        "type-bridge-core==2.0.2; python_version >= '3.12'",
        f"Type-Bridge-Core=={PYTHON_VERSION}",
        f"type_bridge_core=={PYTHON_VERSION}",
        f"type.bridge.core=={PYTHON_VERSION}",
    ),
)
def test_root_python_core_requirement_must_be_canonical_exact_and_unmarked(
    tmp_path: Path,
    replacement: str,
) -> None:
    manifest, package_init = copy_root_python_authorities(tmp_path)
    source = manifest.read_text(encoding="utf-8")
    assert f"type-bridge-core=={PYTHON_VERSION}" in source
    manifest.write_text(
        source.replace(f"type-bridge-core=={PYTHON_VERSION}", replacement, 1),
        encoding="utf-8",
    )

    with pytest.raises(validator.ValidationError, match="canonical, unmarked, exact"):
        validate(root_python_manifest=manifest, root_python_init=package_init)


def test_root_python_core_requirement_cannot_be_duplicated_under_an_alias(
    tmp_path: Path,
) -> None:
    manifest, package_init = copy_root_python_authorities(tmp_path)
    source = manifest.read_text(encoding="utf-8")
    manifest.write_text(
        source.replace(
            f'"type-bridge-core=={PYTHON_VERSION}",',
            f'"type-bridge-core=={PYTHON_VERSION}",\n'
            f"    \"TYPE_BRIDGE_CORE=={PYTHON_VERSION}; python_version >= '3.12'\",",
            1,
        ),
        encoding="utf-8",
    )

    with pytest.raises(validator.ValidationError, match="exactly one type-bridge-core"):
        validate(root_python_manifest=manifest, root_python_init=package_init)


def test_import_visible_python_version_must_match_manifest_and_tag(tmp_path: Path) -> None:
    manifest, package_init = copy_root_python_authorities(tmp_path)
    package_init.write_text(
        package_init.read_text(encoding="utf-8").replace(
            f'__version__ = "{PYTHON_VERSION}"',
            '__version__ = "2.0.2"',
            1,
        ),
        encoding="utf-8",
    )

    with pytest.raises(validator.ValidationError, match="type_bridge.__version__"):
        validate(root_python_manifest=manifest, root_python_init=package_init)


@pytest.mark.parametrize("location", ("root", "package"))
def test_node_package_lock_versions_must_match_package_and_tag(
    tmp_path: Path,
    location: str,
) -> None:
    package = tmp_path / "package.json"
    package_lock = tmp_path / "package-lock.json"
    shutil.copyfile(ROOT / "type-bridge-core/crates/node/package.json", package)
    payload = json.loads(
        (ROOT / "type-bridge-core/crates/node/package-lock.json").read_text(encoding="utf-8")
    )
    if location == "root":
        payload["version"] = "3.0.0-rc.1"
        expected = "package-lock root identity"
    else:
        payload["packages"][""]["version"] = "3.0.0-rc.1"
        expected = r"package-lock packages\[''\] identity"
    package_lock.write_text(json.dumps(payload), encoding="utf-8")

    with pytest.raises(validator.ValidationError, match=expected):
        validate(node_package=package, node_package_lock=package_lock)


def test_node_package_and_lock_cannot_drift_together_from_tag(tmp_path: Path) -> None:
    package = tmp_path / "package.json"
    package_lock = tmp_path / "package-lock.json"
    package_payload = json.loads(
        (ROOT / "type-bridge-core/crates/node/package.json").read_text(encoding="utf-8")
    )
    lock_payload = json.loads(
        (ROOT / "type-bridge-core/crates/node/package-lock.json").read_text(encoding="utf-8")
    )
    package_payload["version"] = "3.0.0-rc.1"
    lock_payload["version"] = "3.0.0-rc.1"
    lock_payload["packages"][""]["version"] = "3.0.0-rc.1"
    package.write_text(json.dumps(package_payload), encoding="utf-8")
    package_lock.write_text(json.dumps(lock_payload), encoding="utf-8")

    with pytest.raises(validator.ValidationError, match="Node package version disagrees"):
        validate(node_package=package, node_package_lock=package_lock)


def test_first_party_cargo_version_drift_hard_fails(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / "crates/orm/Cargo.toml"
    manifest.write_text(
        manifest.read_text().replace(
            f'version = "{VERSION}"',
            'version = "2.0.2"',
            1,
        )
    )

    with pytest.raises(validator.ValidationError, match="type-bridge-orm version"):
        validate(workspace_manifest=workspace)


def test_unpublished_binding_crate_version_drift_hard_fails(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / "crates/python/Cargo.toml"
    manifest.write_text(
        manifest.read_text().replace(
            f'version = "{VERSION}"',
            'version = "2.0.2"',
            1,
        )
    )

    with pytest.raises(validator.ValidationError, match="type-bridge-core version"):
        validate(workspace_manifest=workspace)


def test_workspace_cargo_license_must_remain_mit(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    workspace.write_text(
        workspace.read_text().replace('license = "MIT"', 'license = "Apache-2.0"', 1)
    )

    with pytest.raises(validator.ValidationError, match="workspace license must remain MIT"):
        validate(workspace_manifest=workspace)


def test_workspace_cargo_license_file_body_must_be_canonical_mit(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    license_file = workspace.parent / "LICENSE"
    license_file.write_text(
        license_file.read_text().replace(
            "Permission is hereby granted",
            "Permission is hereby withheld",
            1,
        )
    )

    with pytest.raises(validator.ValidationError, match="not the canonical MIT body"):
        validate(workspace_manifest=workspace)


def test_every_first_party_cargo_member_must_resolve_to_mit(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / "crates/query/Cargo.toml"
    manifest.write_text(
        manifest.read_text().replace("license.workspace = true", 'license = "MPL-2.0"', 1)
    )

    with pytest.raises(
        validator.ValidationError,
        match="type-bridge-query effective license drifted",
    ):
        validate(workspace_manifest=workspace)


def test_first_party_cargo_member_cannot_omit_its_license(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / "crates/cli/Cargo.toml"
    manifest.write_text(manifest.read_text().replace("license.workspace = true\n", "", 1))

    with pytest.raises(validator.ValidationError, match="license.workspace = true"):
        validate(workspace_manifest=workspace)


@pytest.mark.parametrize(
    "replacement",
    ("", 'license-file = "../../../LICENSE"\n'),
)
def test_first_party_cargo_member_must_inherit_workspace_license_file(
    tmp_path: Path,
    replacement: str,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / "crates/query/Cargo.toml"
    manifest.write_text(
        manifest.read_text().replace("license-file.workspace = true\n", replacement, 1)
    )

    with pytest.raises(validator.ValidationError, match="license-file.workspace = true"):
        validate(workspace_manifest=workspace)


def test_unexpected_workspace_vendor_member_hard_fails(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    unexpected = workspace.parent / "vendor/unexpected"
    unexpected.mkdir()
    (unexpected / "Cargo.toml").write_text(
        '[package]\nname = "unexpected-vendor"\nversion = "3.0.0-rc.0"\nlicense = "MIT"\n'
    )
    workspace.write_text(
        workspace.read_text().replace(
            "members = [\n",
            'members = [\n    "vendor/unexpected",\n',
            1,
        )
    )

    with pytest.raises(
        validator.ValidationError,
        match=re.escape("Unpinned workspace vendor crate: unexpected-vendor@3.0.0-rc.0"),
    ):
        validate(workspace_manifest=workspace)


@pytest.mark.parametrize(
    ("relative", "old_license"),
    [
        ("vendor/typedb-driver-b9/Cargo.toml", "Apache-2.0"),
        ("vendor/typedb-protocol-b9/Cargo.toml", "MPL-2.0"),
    ],
)
def test_historical_band9_manifest_license_cannot_drift(
    tmp_path: Path,
    relative: str,
    old_license: str,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / relative
    manifest.write_text(
        manifest.read_text().replace(f'license = "{old_license}"', 'license = "MIT"', 1)
    )

    with pytest.raises(validator.ValidationError, match="Historical band-9 package.*license"):
        validate(workspace_manifest=workspace)


@pytest.mark.parametrize("relative", validator.HISTORICAL_BAND9_PACKAGES)
def test_historical_band9_manifest_must_use_its_local_license_file(
    tmp_path: Path,
    relative: str,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / relative / "Cargo.toml"
    manifest.write_text(
        manifest.read_text().replace(
            'license-file = "LICENSE"',
            'license-file = "../../LICENSE"',
            1,
        )
    )

    with pytest.raises(validator.ValidationError, match="must use its local LICENSE"):
        validate(workspace_manifest=workspace)


def test_root_python_manifest_license_must_remain_mit(tmp_path: Path) -> None:
    manifest = tmp_path / "pyproject.toml"
    shutil.copyfile(ROOT / "pyproject.toml", manifest)
    manifest.write_text(
        manifest.read_text().replace('license = {text = "MIT"}', 'license = "GPL-3.0"')
    )

    with pytest.raises(validator.ValidationError, match="root Python manifest license"):
        validate(root_python_manifest=manifest)


def test_core_python_manifest_license_must_remain_mit(tmp_path: Path) -> None:
    manifest = tmp_path / "pyproject.toml"
    shutil.copyfile(ROOT / "type-bridge-core/pyproject.toml", manifest)
    manifest.write_text(
        manifest.read_text().replace('license = { text = "MIT" }', 'license = "GPL-3.0"')
    )

    with pytest.raises(validator.ValidationError, match="core Python manifest license"):
        validate(core_python_manifest=manifest)


def test_node_package_license_must_remain_mit(tmp_path: Path) -> None:
    package = tmp_path / "package.json"
    shutil.copyfile(ROOT / "type-bridge-core/crates/node/package.json", package)
    package.write_text(package.read_text().replace('"license": "MIT"', '"license": "ISC"'))

    with pytest.raises(validator.ValidationError, match="Node package license must remain MIT"):
        validate(node_package=package)


def test_retired_band7_packages_are_absent_from_the_current_workspace() -> None:
    workspace_members = (ROOT / "type-bridge-core/Cargo.toml").read_text()
    assert "typedb-driver-b7" not in workspace_members
    assert "typedb-protocol-b7" not in workspace_members
    assert not (ROOT / "type-bridge-core/vendor/typedb-driver-b7").exists()
    assert not (ROOT / "type-bridge-core/vendor/typedb-protocol-b7").exists()


def test_retired_band7_dependency_cannot_reenter_the_runtime_manifest(
    tmp_path: Path,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / "crates/typedb-runtime/Cargo.toml"
    manifest.write_text(
        manifest.read_text().replace(
            "[dependencies]",
            "[dependencies]\n"
            'type-bridge-typedb-driver-b7 = { version = "=3.8.1", optional = true }',
            1,
        )
    )

    with pytest.raises(
        validator.ValidationError,
        match="TypeDB runtime must not depend on namespaced driver forks",
    ):
        validate(workspace_manifest=workspace)


def test_band9_driver_requirement_must_exactly_match_runtime_constant(
    tmp_path: Path,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / "crates/typedb-runtime/Cargo.toml"
    manifest.write_text(
        manifest.read_text().replace(
            f'typedb-driver = {{ version = "={PIN}", optional = true }}',
            'typedb-driver = { version = "3", optional = true }',
            1,
        )
    )

    with pytest.raises(
        validator.ValidationError,
        match="typedb-driver dependency must exactly match its runtime pin",
    ):
        validate(workspace_manifest=workspace)


def test_band9_runtime_constant_drift_hard_fails(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    source = workspace.parent / "crates/typedb-runtime/src/lib.rs"
    source.write_text(
        source.read_text().replace(
            f'pub const PINNED_DRIVER_VERSION_B10: &str = "{PIN}";',
            f'pub const PINNED_DRIVER_VERSION_B10: &str = "{NEXT_PIN}";',
            1,
        )
    )

    with pytest.raises(
        validator.ValidationError,
        match=f"actual='={PIN}', expected='={NEXT_PIN}'",
    ):
        validate(workspace_manifest=workspace)


def test_band9_lockfile_source_must_be_official_crates_io(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    replace_lock_package_text(
        workspace,
        "typedb-driver",
        'source = "registry+https://github.com/rust-lang/crates.io-index"',
        'source = "git+https://example.invalid/typedb-driver"',
    )

    with pytest.raises(validator.ValidationError, match="must resolve from official crates.io"):
        validate(workspace_manifest=workspace)


def test_band9_pin_refresh_cannot_leave_native_provenance_stale(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / "crates/typedb-runtime/Cargo.toml"
    manifest.write_text(
        manifest.read_text().replace(
            f'typedb-driver = {{ version = "={PIN}", optional = true }}',
            f'typedb-driver = {{ version = "={NEXT_PIN}", optional = true }}',
            1,
        )
    )
    runtime_source = workspace.parent / "crates/typedb-runtime/src/lib.rs"
    runtime_source.write_text(
        runtime_source.read_text().replace(
            f'pub const PINNED_DRIVER_VERSION_B10: &str = "{PIN}";',
            f'pub const PINNED_DRIVER_VERSION_B10: &str = "{NEXT_PIN}";',
            1,
        )
    )
    replace_lock_package_text(
        workspace,
        "typedb-driver",
        f'version = "{PIN}"',
        f'version = "{NEXT_PIN}"',
    )
    replace_lock_package_text(
        workspace,
        "typedb-driver",
        DRIVER_CHECKSUM,
        "1" * 64,
    )

    with pytest.raises(validator.ValidationError, match="driver version disagrees"):
        validate(workspace_manifest=workspace)


def test_band9_lockfile_must_bind_driver_to_audited_protocol(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    replace_lock_package_text(
        workspace,
        "typedb-driver",
        ' "typedb-protocol",',
        f' "typedb-protocol {OTHER_PIN}",',
    )

    with pytest.raises(validator.ValidationError, match="audited official typedb-protocol"):
        validate(workspace_manifest=workspace)


def test_band9_lockfile_checksum_must_match_packaged_notices(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    replace_lock_package_text(
        workspace,
        "typedb-driver",
        DRIVER_CHECKSUM,
        "0" * 64,
    )

    with pytest.raises(validator.ValidationError, match="archive provenance disagrees"):
        validate(workspace_manifest=workspace)


def test_band9_notice_version_must_match_resolved_protocol(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    replace_both_native_notices(
        workspace,
        f"official `typedb-protocol` {PIN}",
        f"official `typedb-protocol` {OTHER_PIN}",
    )

    with pytest.raises(validator.ValidationError, match="protocol version disagrees"):
        validate(workspace_manifest=workspace)


def test_band9_notice_source_must_name_exact_official_crates_io_package(
    tmp_path: Path,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    replace_both_native_notices(
        workspace,
        f"TypeDB official crates.io package [{PIN}](https://crates.io/crates/typedb-driver/{PIN})",
        f"TypeDB tag [{PIN}]"
        "(https://github.com/typedb/typedb-driver/tree/0000000000000000000000000000000000000000)",
    )

    with pytest.raises(validator.ValidationError, match="official crates.io package"):
        validate(workspace_manifest=workspace)


def test_native_notice_copies_must_remain_byte_identical(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    node_notice = workspace.parent / "crates/node/THIRD_PARTY_NOTICES.md"
    node_notice.write_text(node_notice.read_text().replace("TypeDB-owned", "TypeDB-derived", 1))

    with pytest.raises(validator.ValidationError, match="must be byte-identical"):
        validate(workspace_manifest=workspace)


def test_native_notice_requires_generated_dependency_appendix(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    replace_both_native_notices(
        workspace,
        "## Locked Rust dependency closure",
        "## Unverified Rust dependency list",
    )

    with pytest.raises(validator.ValidationError, match="generated dependency appendix"):
        validate(workspace_manifest=workspace)


@pytest.mark.parametrize(
    ("old", "new", "license_name"),
    [
        (
            "Permission is hereby granted, free of charge",
            "Permission is hereby withheld, free of charge",
            "MIT License",
        ),
        (
            "TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION",
            "TERMS AND CONDITIONS FOR USE AND DISTRIBUTION",
            "Apache License",
        ),
        (
            "Mozilla Public License Version 2.0",
            "Mozilla Public License Version 2.1",
            "Mozilla Public License",
        ),
        (
            "Copyright (c) 2017-2019 isis agora lovecruft.",
            "Copyright (c) 2017-2020 isis agora lovecruft.",
            "ed25519-dalek 3.0.0",
        ),
        (
            "Copyright (c) 2016-2021 Henry de Valence.",
            "Copyright (c) 2016-2022 Henry de Valence.",
            "curve25519-dalek 5.1.0",
        ),
    ],
)
def test_embedded_notice_license_bodies_must_be_canonical(
    tmp_path: Path,
    old: str,
    new: str,
    license_name: str,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    replace_both_native_notices(workspace, old, new)

    with pytest.raises(validator.ValidationError, match=rf"{license_name}.*canonical LICENSE"):
        validate(workspace_manifest=workspace)


def test_root_mit_license_body_is_canonical(tmp_path: Path) -> None:
    root_manifest, root_python_init = copy_root_python_authorities(tmp_path)
    root_license = tmp_path / "LICENSE"
    shutil.copyfile(ROOT / "LICENSE", root_license)
    root_license.write_text(
        root_license.read_text().replace(
            "Permission is hereby granted",
            "Permission is hereby withheld",
            1,
        )
    )

    with pytest.raises(validator.ValidationError, match="not the canonical MIT body"):
        validate(
            root_python_manifest=root_manifest,
            root_python_init=root_python_init,
        )


def test_band9_notice_cannot_relicense_official_driver(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    replace_both_native_notices(
        workspace,
        "Apache-2.0, unmodified official package",
        "MIT, unmodified official package",
    )

    with pytest.raises(validator.ValidationError, match="license/status drifted"):
        validate(workspace_manifest=workspace)


def test_vendor_provenance_band9_versions_must_match_lockfile(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    readme = workspace.parent / "vendor/README.md"
    readme.write_text(
        readme.read_text().replace(
            f"official `typedb-driver` and `typedb-protocol` {PIN}",
            f"official `typedb-driver` {OTHER_PIN} and `typedb-protocol` {PIN}",
            1,
        )
    )

    with pytest.raises(validator.ValidationError, match="versions disagree with Cargo.lock"):
        validate(workspace_manifest=workspace)


def test_vendor_provenance_current_driver_prose_tracks_resolved_pin(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    readme = workspace.parent / "vendor/README.md"
    readme.write_text(
        readme.read_text().replace(
            f"currently that is {PIN}, exercised",
            f"currently that is {OTHER_PIN}, exercised",
            1,
        )
    )

    with pytest.raises(validator.ValidationError, match="Vendor provenance is missing"):
        validate(workspace_manifest=workspace)


@pytest.mark.parametrize(
    "marker",
    (
        "CARGO_REGISTRY_TOKEN",
        "--verify-preexisting type-bridge-core-lib",
        "cargo package -p type-bridge-core-lib",
        "cargo publish",
        "patch.crates-io.type-bridge-core-lib.path=crates/core",
        "needs: publish-crates",
        "publish_crate_idempotently.sh",
        "cargo_release_candidate.py",
        "publish_cargo_release_candidate.py",
        "cargo-release-candidate",
        "publish-crates:",
        "name: rust-crates",
        "path: type-bridge-core/target/package",
        "validate_fresh_typedb_runtime_package.sh",
        "validate_rust_release_artifacts.py",
    ),
)
def test_python_npm_workflow_rejects_every_cargo_artifact_path(
    tmp_path: Path,
    marker: str,
) -> None:
    workflow = tmp_path / "release.yml"
    workflow.write_text(f"name: hostile\n# {marker}\n")

    with pytest.raises(validator.ValidationError, match="forbidden crates.io paths"):
        validator.validate_python_npm_only_workflow(workflow)


def test_internal_crate_cannot_be_implicitly_publishable(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / "crates/python/Cargo.toml"
    manifest.write_text(manifest.read_text().replace("publish = false\n", "", 1))

    with pytest.raises(validator.ValidationError, match="publish = false exactly"):
        validate(workspace_manifest=workspace)


def test_public_crate_path_dependency_requires_a_release_version(tmp_path: Path) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / "crates/orm/Cargo.toml"
    manifest.write_text(
        manifest.read_text().replace(
            f'type-bridge-contract = {{ path = "../contract", version = "={VERSION}" }}',
            'type-bridge-contract = { path = "../contract" }',
            1,
        )
    )

    with pytest.raises(validator.ValidationError, match="must pin the release version"):
        validate(workspace_manifest=workspace)


def test_repository_cargo_graph_has_no_publication_blocker() -> None:
    assert validate()["rust_publication_blockers"] == []


def test_public_crate_cannot_depend_on_an_unpublished_workspace_crate(
    tmp_path: Path,
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / "crates/schema-migration-typedb/Cargo.toml"
    manifest.write_text(
        manifest.read_text().replace(
            f'type-bridge-contract = {{ path = "../contract", version = "={VERSION}" }}',
            f'type-bridge-contract = {{ package = "type-bridge-core", path = "../python", version = "={VERSION}" }}',
            1,
        )
    )

    with pytest.raises(validator.ValidationError, match="depends on unpublished workspace crate"):
        validate(workspace_manifest=workspace)


@pytest.mark.parametrize(
    "manifest_path",
    [
        "crates/orm/Cargo.toml",
        "crates/schema-migration-typedb/Cargo.toml",
    ],
)
def test_planned_public_crate_cannot_be_marked_unpublished(
    tmp_path: Path, manifest_path: str
) -> None:
    workspace = copy_workspace_manifests(tmp_path)
    manifest = workspace.parent / manifest_path
    manifest.write_text(
        manifest.read_text().replace('publish = ["crates-io"]', "publish = false", 1)
    )

    with pytest.raises(validator.ValidationError, match="publishable package set"):
        validate(workspace_manifest=workspace)
