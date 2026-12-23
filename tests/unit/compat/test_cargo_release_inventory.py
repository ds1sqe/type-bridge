"""Closed-contract tests for the Cargo release inventory."""

from __future__ import annotations

import importlib.util
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path
from types import ModuleType

import pytest

ROOT = Path(__file__).resolve().parents[3]
INVENTORY_MODULE = ROOT / "scripts/ci/cargo_release_inventory.py"
INVENTORY_FILE = ROOT / "scripts/ci/cargo_release_inventory.toml"
CARGO_PACKAGE_INDEX = ROOT / "docs/guide/cargo-packages.md"


def load_module(name: str, path: Path) -> ModuleType:
    """Load one standalone CI helper without making scripts a package."""
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


inventory_module = load_module("cargo_release_inventory", INVENTORY_MODULE)


def hostile_inventory(tmp_path: Path, old: str, new: str) -> Path:
    """Write one deliberately mutated inventory."""
    source = INVENTORY_FILE.read_text(encoding="utf-8")
    assert source.count(old) == 1
    path = tmp_path / "cargo-release-inventory.toml"
    path.write_text(source.replace(old, new), encoding="utf-8")
    return path


def test_publish_order_follows_every_versioned_first_party_dependency() -> None:
    """Cargo resolves dev-dependencies too when it packages or publishes a crate."""
    inventory = inventory_module.load_inventory()
    orders = {package.name: package.publish_order for package in inventory.public_packages}
    late = []
    for package in inventory.public_packages:
        manifest = tomllib.loads((ROOT / "type-bridge-core" / package.manifest).read_text())
        for kind, table in inventory_module._dependency_tables(manifest):
            for name, specification in table.items():
                if name in orders and "version" in specification:
                    if orders[name] >= orders[package.name]:
                        late.append(f"{package.name} {kind} {name}")
    assert late == []


def test_repository_inventory_closes_every_cargo_product_class() -> None:
    inventory = inventory_module.load_inventory()

    assert inventory.release_version == "3.0.0-rc0"
    assert inventory.first_party_msrv == "1.88"
    assert len(inventory.packages) == 19
    assert len(inventory.public_packages) == 14
    assert len(inventory.first_party_packages) == 14
    assert len(inventory.immutable_packages) == 0
    assert len(inventory.private_packages) == 5
    assert [package.publish_order for package in inventory.public_packages] == list(range(1, 15))
    assert {package.name for package in inventory.binding_packages} == {
        "type-bridge-c",
        "type-bridge-core",
        "type-bridge-node",
    }
    assert [package.name for package in inventory.tooling_packages] == [
        "type-bridge-perf",
        "type-bridge-perf-stages",
    ]
    assert set(inventory.private_packages) == {
        *inventory.binding_packages,
        *inventory.tooling_packages,
    }
    for package in inventory.binding_packages:
        assert package.role == "binding"
    assert inventory.tooling_packages[0].role == "perf-harness"
    for package in inventory.private_packages:
        assert package.version_policy == "lockstep"
        assert package.version == inventory.release_version
        assert package.docs_target == "none"
        assert package.public is False
        assert package.publish_order is None
        assert package.readme is None
        assert package.documentation is None
    server = next(
        package
        for package in inventory.first_party_packages
        if package.name == "type-bridge-server"
    )
    assert server.public is True
    assert server.version == inventory.release_version
    assert server.documentation == (
        f"https://docs.rs/type-bridge-server/{inventory.release_version}"
    )


def test_public_cargo_package_index_is_inventory_closed_and_linked() -> None:
    inventory = inventory_module.load_inventory()
    source = CARGO_PACKAGE_INDEX.read_text(encoding="utf-8")
    row_pattern = re.compile(
        r"^\| \[`(?P<name>[^`]+)`\]\((?P<crate>https://crates\.io/crates/[^)]+)\) "
        r"· \[rustdoc\]\((?P<docs>https://docs\.rs/[^)]+)\) \|",
        re.MULTILINE,
    )
    rows = {
        match.group("name"): (match.group("crate"), match.group("docs"))
        for match in row_pattern.finditer(source)
    }

    assert len(rows) == len(inventory.public_packages) == 14
    assert set(rows) == {package.name for package in inventory.public_packages}
    for package in inventory.public_packages:
        assert rows[package.name] == (
            f"https://crates.io/crates/{package.name}/{package.version}",
            package.documentation,
        )
    assert set(rows).isdisjoint(package.name for package in inventory.private_packages)

    nav = (ROOT / "mkdocs.yml").read_text(encoding="utf-8")
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    assert "Cargo Package Index: guide/cargo-packages.md" in nav
    assert "https://ds1sqe.github.io/type-bridge/guide/cargo-packages/" in readme
    assert len(readme.splitlines()) < 200


def test_inventory_classifies_the_real_workspace_without_omissions() -> None:
    inventory = inventory_module.load_inventory()
    result = subprocess.run(
        [
            "cargo",
            "metadata",
            "--manifest-path",
            str(ROOT / "type-bridge-core/Cargo.toml"),
            "--no-deps",
            "--format-version",
            "1",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    metadata = json.loads(result.stdout)
    packages = {package["name"]: package for package in metadata["packages"]}

    assert set(packages) == {package.name for package in inventory.packages}
    for expected in inventory.packages:
        actual = packages[expected.name]
        manifest = Path(actual["manifest_path"]).relative_to(ROOT / "type-bridge-core")
        assert manifest.as_posix() == expected.manifest
        assert actual["version"] == expected.version
        if expected.classification == inventory_module.PUBLIC_FIRST_PARTY:
            assert actual["publish"] == ["crates-io"]
            assert actual["readme"] == expected.readme
            assert actual["documentation"] == expected.documentation
            assert actual["rust_version"] == inventory.first_party_msrv
        elif expected.classification == inventory_module.PUBLIC_IMMUTABLE:
            # Accepted compatibility sources remain byte-identical to their
            # upstream manifests; release tooling verifies them in place.
            assert actual["publish"] is None
        else:
            assert actual["publish"] == []


@pytest.mark.parametrize(
    ("old", "new", "message"),
    [
        (
            "schema-version = 1",
            "schema-version = 2",
            "schema-version must be 1",
        ),
        (
            'name = "type-bridge-node"',
            'name = "type-bridge-core"',
            "duplicate Cargo package name",
        ),
        (
            'name = "type-bridge-c"',
            'name = "type-bridge-ffi"',
            "private binding package set must be exact",
        ),
        (
            'name = "type-bridge-perf"',
            'name = "type-bridge-bench"',
            "private tooling package set must be exact",
        ),
        (
            "publish-order = 14",
            "publish-order = 15",
            "publish-order must be contiguous",
        ),
        (
            'name = "type-bridge-core"\nmanifest = "crates/python/Cargo.toml"\nclassification = "private-binding"\nrole = "binding"\nversion-policy = "lockstep"\ndocs-target = "none"',
            'name = "type-bridge-core"\nmanifest = "crates/python/Cargo.toml"\nclassification = "private-binding"\nrole = "binding"\nversion-policy = "lockstep"\npublish-order = 20\ndocs-target = "none"',
            "private package type-bridge-core cannot have publish-order",
        ),
    ],
)
def test_inventory_rejects_identity_and_order_drift(
    tmp_path: Path,
    old: str,
    new: str,
    message: str,
) -> None:
    path = hostile_inventory(tmp_path, old, new)

    with pytest.raises(inventory_module.InventoryError, match=message):
        inventory_module.load_inventory(path)


def test_inventory_rejects_an_immutable_package(tmp_path: Path) -> None:
    path = tmp_path / "cargo-release-inventory.toml"
    path.write_text(
        INVENTORY_FILE.read_text(encoding="utf-8") + "\n[[packages]]\n"
        'name = "unexpected-immutable"\n'
        'manifest = "vendor/unexpected/Cargo.toml"\n'
        'classification = "public-immutable"\n'
        'role = "compatibility"\n'
        'version-policy = "fixed"\n'
        'version = "1.0.0"\n'
        "publish-order = 15\n"
        'docs-target = "lib"\n'
        'registry-checksum = "' + "0" * 64 + '"\n',
        encoding="utf-8",
    )
    with pytest.raises(
        inventory_module.InventoryError, match="must not contain immutable packages"
    ):
        inventory_module.load_inventory(path)


def _workspace_copy(tmp_path: Path, manifest: str, old: str, new: str) -> Path:
    """Copy every inventoried manifest, mutating one of them."""
    inventory = inventory_module.load_inventory()
    workspace = tmp_path / "type-bridge-core"
    for package in inventory.packages:
        target = workspace / package.manifest
        target.parent.mkdir(parents=True, exist_ok=True)
        text = (ROOT / "type-bridge-core" / package.manifest).read_text(encoding="utf-8")
        if package.manifest == manifest:
            assert old in text
            text = text.replace(old, new)
        target.write_text(text, encoding="utf-8")
    return workspace


def test_tooling_dependency_rule_accepts_the_checked_in_manifests() -> None:
    inventory = inventory_module.load_inventory()
    workspace = ROOT / "type-bridge-core"
    assert inventory_module.tooling_dependency_violations(inventory, workspace) == []


PYTHON_PERF_DEPENDENCY = 'type-bridge-perf-stages = { path = "../perf-stages", default-features = false, optional = true }'


@pytest.mark.parametrize(
    ("manifest", "old", "new", "message"),
    [
        (
            "crates/orm/Cargo.toml",
            "[dependencies]\n",
            '[dependencies]\ntype-bridge-perf-stages = { path = "../perf-stages", optional = true }\n',
            "only a private binding may link tooling",
        ),
        (
            "crates/python/Cargo.toml",
            PYTHON_PERF_DEPENDENCY,
            'type-bridge-perf-stages = { path = "../perf-stages", default-features = false }',
            "must be an optional normal dependency",
        ),
        (
            "crates/python/Cargo.toml",
            PYTHON_PERF_DEPENDENCY,
            'type-bridge-perf-stages = { path = "../perf-stages", optional = true }',
            "must be an optional normal dependency",
        ),
        (
            "crates/python/Cargo.toml",
            "default = []",
            'default = ["perf-stages"]',
            "must be off by default",
        ),
        (
            "crates/python/Cargo.toml",
            "default = []",
            'default = []\nprofiling = ["type-bridge-perf-stages/tracing"]',
            "must be enabled by 'perf-stages' alone",
        ),
    ],
)
def test_tooling_dependency_rule_rejects_other_links(
    tmp_path: Path, manifest: str, old: str, new: str, message: str
) -> None:
    workspace = _workspace_copy(tmp_path, manifest, old, new)
    violations = inventory_module.tooling_dependency_violations(
        inventory_module.load_inventory(), workspace
    )
    assert any(message in violation for violation in violations), violations
