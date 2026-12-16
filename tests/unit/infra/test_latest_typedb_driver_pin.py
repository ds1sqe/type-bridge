"""Band 10 must consume the latest official TypeDB 3.16 driver and protocol."""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tomllib
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[3]
VALIDATOR = REPO_ROOT / "scripts/ci/validate_latest_typedb_driver_pin.py"
RELEASE_WORKFLOW = REPO_ROOT / ".github/workflows/release.yml"
CRATES_IO_SOURCE = "registry+https://github.com/rust-lang/crates.io-index"
DRIVER_CHECKSUM = "1" * 64
PROTOCOL_CHECKSUM = "2" * 64


def _lock_entry(
    version: str,
    *,
    name: str = "typedb-driver",
    source: str = CRATES_IO_SOURCE,
    checksum: str | None = DRIVER_CHECKSUM,
    dependencies: list[str] | None = None,
) -> str:
    fields = [
        "[[package]]",
        f'name = "{name}"',
        f'version = "{version}"',
        f'source = "{source}"',
    ]
    if checksum is not None:
        fields.append(f'checksum = "{checksum}"')
    if name == "typedb-driver" and dependencies is None:
        dependencies = ["typedb-protocol"]
    if dependencies is not None:
        fields.append("dependencies = [")
        fields.extend(f" {json.dumps(dependency)}," for dependency in dependencies)
        fields.append("]")
    return "\n".join(fields)


def _run_validator(
    tmp_path: Path,
    requirement: str,
    versions: list[dict[str, object]],
    *,
    dependency: str | None = None,
    lock_entries: list[str] | None = None,
    manifest_suffix: str = "",
    cargo_config: str | None = None,
    driver_dependencies: list[dict[str, object]] | None = None,
    protocol_versions: list[dict[str, object]] | None = None,
    feature_block: str | None = None,
    committed_cutoff: bool = False,
) -> subprocess.CompletedProcess[str]:
    manifest = tmp_path / "Cargo.toml"
    dependency = dependency or (f'typedb-driver = {{ version = "{requirement}", optional = true }}')
    if feature_block is None:
        feature_block = '[features]\ndefault = ["band10"]\nband10 = ["dep:typedb-driver"]\n'
    manifest.write_text(
        '[package]\nname = "probe"\nversion = "0.0.0"\n'
        f"[dependencies]\n{dependency}\n\n{feature_block}\n{manifest_suffix}",
        encoding="utf-8",
    )
    lock_version = requirement.removeprefix("=")
    if lock_entries is None:
        lock_entries = [
            _lock_entry(lock_version),
            _lock_entry(
                lock_version,
                name="typedb-protocol",
                checksum=PROTOCOL_CHECKSUM,
            ),
        ]
    lock = tmp_path / "Cargo.lock"
    lock.write_text("version = 4\n\n" + "\n\n".join(lock_entries) + "\n", encoding="utf-8")
    if cargo_config is not None:
        config_directory = tmp_path / ".cargo"
        config_directory.mkdir()
        (config_directory / "config.toml").write_text(cargo_config, encoding="utf-8")
    metadata = tmp_path / "metadata.json"
    metadata.write_text(json.dumps({"versions": versions}), encoding="utf-8")
    dependencies = tmp_path / "dependencies.json"
    if driver_dependencies is None:
        driver_dependencies = [_dependency(f"={lock_version}")]
    dependencies.write_text(
        json.dumps({"dependencies": driver_dependencies}),
        encoding="utf-8",
    )
    protocol_metadata = tmp_path / "protocol-metadata.json"
    if protocol_versions is None:
        protocol_versions = [_protocol_version(lock_version)]
    protocol_metadata.write_text(
        json.dumps({"versions": protocol_versions}),
        encoding="utf-8",
    )
    arguments = [
        sys.executable,
        str(VALIDATOR),
        "--manifest",
        str(manifest),
        "--metadata",
        str(metadata),
        "--dependencies",
        str(dependencies),
        "--protocol-metadata",
        str(protocol_metadata),
        "--lock",
        str(lock),
    ]
    if committed_cutoff:
        arguments.append("--committed-cutoff")
    return subprocess.run(
        arguments,
        check=False,
        capture_output=True,
        text=True,
    )


def _version(
    num: str,
    *,
    yanked: bool = False,
    license_value: object = "Apache-2.0",
    checksum: object = DRIVER_CHECKSUM,
) -> dict[str, object]:
    return {
        "num": num,
        "yanked": yanked,
        "license": license_value,
        "checksum": checksum,
    }


def _dependency(
    requirement: object,
    *,
    optional: object = False,
    kind: object = "normal",
) -> dict[str, object]:
    return {
        "crate_id": "typedb-protocol",
        "req": requirement,
        "optional": optional,
        "kind": kind,
    }


def _protocol_version(
    num: str,
    *,
    yanked: bool = False,
    license_value: object = "MPL-2.0",
    checksum: object = PROTOCOL_CHECKSUM,
) -> dict[str, object]:
    return {
        "num": num,
        "yanked": yanked,
        "license": license_value,
        "checksum": checksum,
    }


def test_accepts_the_exact_latest_non_yanked_stable_patch(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.1",
        [_version("3.16.0"), _version("3.16.1"), _version("3.15.9")],
    )

    assert result.returncode == 0, result.stderr
    assert "=3.16.1" in result.stdout


def test_rejects_a_stable_driver_on_a_newer_minor_line(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.1",
        [_version("3.16.1"), _version("3.17.0"), _version("3.17.2"), _version("4.0.0-rc.1")],
    )

    assert result.returncode == 1
    assert "typedb-driver 3.17.2 on the 3.17 line" in result.stderr
    assert "newer than the supported 3.16 series" in result.stderr


def test_ignores_yanked_and_prerelease_drivers_on_a_newer_minor_line(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.1",
        [_version("3.16.1"), _version("3.17.0", yanked=True), _version("3.17.1-rc.1")],
    )

    assert result.returncode == 0, result.stderr


def test_committed_cutoff_tolerates_a_newer_minor_line(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.1",
        [_version("3.16.1"), _version("3.17.0")],
        committed_cutoff=True,
    )

    assert result.returncode == 0, result.stderr


def test_committed_cutoff_accepts_an_older_official_non_yanked_patch(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0"), _version("3.16.1")],
        committed_cutoff=True,
    )

    assert result.returncode == 0, result.stderr
    assert "committed-cutoff official typedb-driver" in result.stdout


def test_committed_cutoff_still_rejects_a_yanked_selected_driver(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0", yanked=True), _version("3.16.1")],
        committed_cutoff=True,
    )

    assert result.returncode == 1
    assert "typedb-driver =3.16.0 as yanked" in result.stderr


@pytest.mark.parametrize(
    ("version", "message"),
    [
        (
            _version("3.16.0", license_value="MIT"),
            "expected Apache-2.0",
        ),
        (
            _version("3.16.0", checksum="not-a-canonical-sha256"),
            "no canonical SHA-256 checksum for typedb-driver =3.16.0",
        ),
    ],
)
def test_rejects_driver_license_or_checksum_metadata_drift(
    tmp_path: Path,
    version: dict[str, object],
    message: str,
) -> None:
    result = _run_validator(tmp_path, "=3.16.0", [version])

    assert result.returncode == 1
    assert message in result.stderr


def test_rejects_driver_checksum_drift_from_the_official_lock_row(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0", checksum="3" * 64)],
    )

    assert result.returncode == 1
    assert "checksum for typedb-driver =3.16.0" in result.stderr
    assert "canonical crates.io checksum" in result.stderr


def test_rejects_an_exact_pin_when_a_newer_patch_has_been_released(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0"), _version("3.16.1")],
    )

    assert result.returncode == 1
    assert "newest non-yanked 3.16.x release is 3.16.1" in result.stderr


def test_release_command_accepts_repository_pin(tmp_path: Path) -> None:
    """Run the unmodified release command with offline crates.io responses."""
    core = REPO_ROOT / "type-bridge-core"
    packages = tomllib.loads((core / "Cargo.lock").read_text())["package"]
    (driver,) = (p for p in packages if p["name"] == "typedb-driver")
    (protocol,) = (p for p in packages if p["name"] == "typedb-protocol")
    pin = driver["version"]
    responses = {
        "/api/v1/crates/typedb-driver": {
            "versions": [_version(pin, checksum=driver["checksum"])],
        },
        f"/api/v1/crates/typedb-driver/{pin}/dependencies": {
            "dependencies": [_dependency("=" + protocol["version"])],
        },
        "/api/v1/crates/typedb-protocol": {
            "versions": [_protocol_version(protocol["version"], checksum=protocol["checksum"])],
        },
    }
    # Supply only the HTTP transport in the child so argument and path defaults
    # are exactly those used by the release step.
    (tmp_path / "sitecustomize.py").write_text(
        "import io, json, urllib.request\n"
        f"responses = {responses!r}\n"
        "def urlopen(request, timeout):\n"
        "    stream = io.BytesIO(json.dumps(responses[request.selector]).encode())\n"
        "    stream.headers = {}\n"
        "    return stream\n"
        "urllib.request.urlopen = urlopen\n"
    )
    result = subprocess.run(
        [sys.executable, "scripts/ci/validate_latest_typedb_driver_pin.py", "--committed-cutoff"],
        env={**os.environ, "PYTHONPATH": str(tmp_path)},
        cwd=REPO_ROOT,
        check=False,
        capture_output=True,
        text=True,
        timeout=60,
    )

    assert result.returncode == 0, result.stderr
    assert f"committed-cutoff official typedb-driver 3.16.x: ={pin}" in result.stdout


@pytest.mark.parametrize("pin", ["3.16.0-rc0", "3.16.0-rc.1", "3.16.0-rc10"])
def test_accepts_latest_candidate_and_its_protocol(tmp_path: Path, pin: str) -> None:
    result = _run_validator(
        tmp_path, f"={pin}", [_version(pin), _version("3.16.0-rc11", yanked=True)]
    )
    assert result.returncode == 0, result.stderr


@pytest.mark.parametrize("newest", ["3.16.0-rc10", "3.16.0"])
def test_rejects_superseded_candidate_before_cutoff(tmp_path: Path, newest: str) -> None:
    result = _run_validator(tmp_path, "=3.16.0-rc9", [_version("3.16.0-rc9"), _version(newest)])
    assert result.returncode == 1
    assert f"newest non-yanked 3.16.x release is {newest}" in result.stderr


@pytest.mark.parametrize(
    "requirement",
    [
        "3.16.0",
        "=3.16.x",
        "^3.16.0",
        ">=3.16.0-rc0",
        "=3.16.0-rc0,<3.17",
        "=3.16.0-rc",
        "=3.15.0",
        "=3.17.0-rc0",
    ],
)
def test_rejects_invalid_or_out_of_series_requirements(
    tmp_path: Path,
    requirement: str,
) -> None:
    result = _run_validator(tmp_path, requirement, [_version("3.16.0")])

    assert result.returncode == 1
    assert "pin" in result.stderr


def test_prefers_a_final_over_a_later_patch_candidate_and_ignores_yanks(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [
            _version("3.16.0"),
            _version("3.16.1", yanked=True),
            _version("3.16.2-rc.1"),
        ],
    )

    assert result.returncode == 0, result.stderr


@pytest.mark.parametrize(
    ("dependencies", "message"),
    [
        ([], "exactly one typedb-protocol dependency, found 0"),
        (
            [_dependency("=3.16.0"), _dependency("=3.16.0")],
            "exactly one typedb-protocol dependency, found 2",
        ),
        (
            [_dependency("=3.16.0", optional=True)],
            "one nonoptional normal dependency",
        ),
        (
            [_dependency("=3.16.0", kind="dev")],
            "one nonoptional normal dependency",
        ),
        (
            [_dependency("^3.16.0")],
            "must exact-pin typedb-protocol",
        ),
        (
            [_dependency("=3.17.0-rc0")],
            "must exact-pin a 3.16.x typedb-protocol release",
        ),
    ],
)
def test_rejects_noncanonical_driver_protocol_dependency_metadata(
    tmp_path: Path,
    dependencies: list[dict[str, object]],
    message: str,
) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        driver_dependencies=dependencies,
    )

    assert result.returncode == 1
    assert message in result.stderr


@pytest.mark.parametrize(
    ("versions", "message"),
    [
        (
            [_protocol_version("3.16.0", yanked=True)],
            "typedb-protocol =3.16.0 as yanked",
        ),
        (
            [_protocol_version("3.16.0", license_value="Apache-2.0")],
            "expected MPL-2.0",
        ),
        (
            [_protocol_version("3.16.0", checksum="short")],
            "no canonical SHA-256 checksum for typedb-protocol =3.16.0",
        ),
        (
            [_protocol_version("3.16.1")],
            "typedb-protocol =3.16.0 record, found 0",
        ),
        (
            [_protocol_version("3.16.0"), _protocol_version("3.16.0")],
            "typedb-protocol =3.16.0 record, found 2",
        ),
    ],
)
def test_rejects_protocol_registry_metadata_drift(
    tmp_path: Path,
    versions: list[dict[str, object]],
    message: str,
) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        protocol_versions=versions,
    )

    assert result.returncode == 1
    assert message in result.stderr


@pytest.mark.parametrize(
    ("field", "value"),
    [
        ("git", '"https://example.invalid/typedb-driver"'),
        ("path", '"../typedb-driver"'),
        ("registry", '"private"'),
        ("registry-index", '"https://example.invalid/index"'),
        ("package", '"typedb-driver"'),
        ("workspace", "true"),
        ("branch", '"downstream"'),
    ],
)
def test_rejects_non_registry_dependency_selectors(
    tmp_path: Path,
    field: str,
    value: str,
) -> None:
    dependency = f'typedb-driver = {{ version = "=3.16.0", optional = true, {field} = {value} }}'

    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        dependency=dependency,
    )

    assert result.returncode == 1
    assert f"unsupported dependency fields: {field}" in result.stderr


def test_rejects_a_package_alias_instead_of_the_exact_dependency_key(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        dependency=(
            'official-driver = { package = "typedb-driver", version = "=3.16.0", optional = true }'
        ),
    )

    assert result.returncode == 1
    assert "exact dependency key 'typedb-driver'" in result.stderr


def test_rejects_a_package_alias_beside_the_exact_dependency_key(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        dependency=(
            'typedb-driver = { version = "=3.16.0", optional = true }\n'
            'driver-alias = { package = "typedb-driver", version = "=3.16.0" }'
        ),
    )

    assert result.returncode == 1
    assert "package aliases are not allowed: driver-alias" in result.stderr


def test_rejects_default_features_that_do_not_include_band10(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        feature_block=('[features]\ndefault = []\nband10 = ["dep:typedb-driver"]\n'),
    )

    assert result.returncode == 1
    assert "default features must include band10" in result.stderr


def test_rejects_band10_without_a_direct_official_driver_activation(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        dependency=(
            'typedb-driver = { version = "=3.16.0", optional = true }\n'
            'synthetic-driver = { version = "=3.16.0", optional = true }'
        ),
        feature_block=('[features]\ndefault = ["band10"]\nband10 = ["dep:synthetic-driver"]\n'),
    )

    assert result.returncode == 1
    assert "band10 must directly activate exactly dep:typedb-driver" in result.stderr


def test_rejects_a_transitive_retired_driver_activation_from_band10(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        dependency=(
            'typedb-driver = { version = "=3.16.0", optional = true }\n'
            'synthetic-driver = { package = "type-bridge-typedb-driver-retired", version = "=3.16.0", optional = true }'
        ),
        feature_block=(
            '[features]\ndefault = ["band10"]\n'
            'legacy = ["dep:synthetic-driver"]\n'
            'band10 = ["dep:typedb-driver", "legacy"]\n'
        ),
    )

    assert result.returncode == 1
    assert "band10 must activate only the official typedb-driver dependency" in result.stderr


def test_rejects_a_lockfile_version_that_does_not_match_the_pin(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        lock_entries=[_lock_entry("3.16.1")],
    )

    assert result.returncode == 1
    assert "resolves typedb-driver '3.16.1', but band 10 pins =3.16.0" in result.stderr


@pytest.mark.parametrize(
    "source",
    [
        "git+https://example.invalid/typedb-driver#0123456789abcdef",
        "registry+https://example.invalid/index",
    ],
)
def test_rejects_a_non_crates_io_lock_source(tmp_path: Path, source: str) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        lock_entries=[_lock_entry("3.16.0", source=source)],
    )

    assert result.returncode == 1
    assert "official crates.io source" in result.stderr


@pytest.mark.parametrize("checksum", [None, "", "   "])
def test_rejects_a_missing_lock_checksum(tmp_path: Path, checksum: str | None) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        lock_entries=[_lock_entry("3.16.0", checksum=checksum)],
    )

    assert result.returncode == 1
    assert "has no crates.io checksum" in result.stderr


def test_rejects_a_noncanonical_driver_lock_checksum(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        lock_entries=[_lock_entry("3.16.0", checksum="ABCDEF")],
    )

    assert result.returncode == 1
    assert "no canonical crates.io SHA-256 checksum for typedb-driver" in result.stderr


@pytest.mark.parametrize(
    "entries",
    [[], [_lock_entry("3.16.0"), _lock_entry("3.16.0")]],
)
def test_rejects_missing_or_duplicate_driver_lock_entries(
    tmp_path: Path,
    entries: list[str],
) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        lock_entries=entries,
    )

    assert result.returncode == 1
    assert "must contain exactly one typedb-driver package" in result.stderr


@pytest.mark.parametrize(
    ("protocol_entry", "message"),
    [
        (
            _lock_entry(
                "3.16.0",
                name="typedb-protocol",
                source="registry+https://example.invalid/index",
                checksum=PROTOCOL_CHECKSUM,
            ),
            "official crates.io source",
        ),
        (
            _lock_entry(
                "3.16.1",
                name="typedb-protocol",
                checksum=PROTOCOL_CHECKSUM,
            ),
            "official typedb-driver selects =3.16.0",
        ),
        (
            _lock_entry(
                "3.16.0",
                name="typedb-protocol",
                checksum="4" * 64,
            ),
            "does not match the canonical crates.io checksum",
        ),
        (
            _lock_entry(
                "3.16.0",
                name="typedb-protocol",
                checksum="not-canonical",
            ),
            "no canonical crates.io SHA-256 checksum for typedb-protocol",
        ),
    ],
)
def test_rejects_protocol_lock_source_version_or_checksum_drift(
    tmp_path: Path,
    protocol_entry: str,
    message: str,
) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        lock_entries=[_lock_entry("3.16.0"), protocol_entry],
    )

    assert result.returncode == 1
    assert message in result.stderr


@pytest.mark.parametrize(
    "protocol_entries",
    [
        [],
        [
            _lock_entry(
                "3.16.0",
                name="typedb-protocol",
                checksum=PROTOCOL_CHECKSUM,
            ),
            _lock_entry(
                "3.16.0",
                name="typedb-protocol",
                checksum=PROTOCOL_CHECKSUM,
            ),
        ],
    ],
)
def test_rejects_missing_or_duplicate_protocol_lock_entries(
    tmp_path: Path,
    protocol_entries: list[str],
) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        lock_entries=[_lock_entry("3.16.0"), *protocol_entries],
    )

    assert result.returncode == 1
    assert "must contain exactly one typedb-protocol package" in result.stderr


@pytest.mark.parametrize(
    ("dependencies", "message"),
    [
        ([], "exactly one typedb-protocol dependency edge, found 0"),
        (
            ["typedb-protocol", "typedb-protocol"],
            "exactly one typedb-protocol dependency edge, found 2",
        ),
        (
            ["typedb-protocol 3.16.0 (registry+https://example.invalid/crates.io-index)"],
            "does not resolve the official typedb-protocol =3.16.0 row",
        ),
    ],
)
def test_rejects_a_missing_duplicate_or_forged_driver_protocol_lock_edge(
    tmp_path: Path,
    dependencies: list[str],
    message: str,
) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        lock_entries=[
            _lock_entry("3.16.0", dependencies=dependencies),
            _lock_entry(
                "3.16.0",
                name="typedb-protocol",
                checksum=PROTOCOL_CHECKSUM,
            ),
        ],
    )

    assert result.returncode == 1
    assert message in result.stderr


@pytest.mark.parametrize(
    ("patch_table", "patch"),
    [
        ("patch.crates-io", 'typedb-driver = { path = "../fork" }'),
        (
            'patch."https://github.com/rust-lang/crates.io-index"',
            'driver-fork = { package = "typedb-driver", path = "../fork" }',
        ),
    ],
)
def test_rejects_workspace_driver_patches(
    tmp_path: Path,
    patch_table: str,
    patch: str,
) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        manifest_suffix=f"\n[{patch_table}]\n{patch}\n",
    )

    assert result.returncode == 1
    assert "through [patch." in result.stderr


def test_rejects_fully_qualified_workspace_replacement_keys(tmp_path: Path) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        manifest_suffix=(
            '\n[replace]\n"registry+https://github.com/rust-lang/'
            'crates.io-index#typedb-driver@3.16.0" = { path = "../fork" }\n'
        ),
    )

    assert result.returncode == 1
    assert "uses [replace]" in result.stderr


@pytest.mark.parametrize(
    "config",
    [
        (
            '[source.crates-io]\nreplace-with = "mirror"\n'
            '[source.mirror]\nregistry = "https://example.invalid/index"\n'
        ),
        '[registries.crates-io]\nindex = "https://example.invalid/index"\n',
        '[patch.crates-io]\ntypedb-driver = { path = "../fork" }\n',
        'include = "source-policy.toml"\n',
        'paths = ["../fork"]\n',
        '[registry]\ndefault = "private"\n',
    ],
)
def test_rejects_cargo_source_overrides(tmp_path: Path, config: str) -> None:
    result = _run_validator(
        tmp_path,
        "=3.16.0",
        [_version("3.16.0")],
        cargo_config=config,
    )

    assert result.returncode == 1
    assert "Cargo source configuration" in result.stderr


def test_release_workflow_binds_the_driver_cutoff_before_cargo_publication() -> None:
    workflow = RELEASE_WORKFLOW.read_text(encoding="utf-8")
    validation_command = "python scripts/ci/validate_latest_typedb_driver_pin.py"
    candidate_build_command = "python scripts/ci/cargo_release_candidate.py build"
    candidate_preflight_command = "python scripts/ci/publish_cargo_release_candidate.py preflight"
    candidate_publish_command = "python scripts/ci/publish_cargo_release_candidate.py publish"
    committed_option = "--committed-cutoff"
    validation = workflow.index(validation_command)
    committed = workflow.index(committed_option, validation)
    preflight = workflow.index("  channel-preflight:")
    cargo_publish = workflow.index("  publish-crates:")
    exact_publish = workflow.index(candidate_publish_command, cargo_publish)

    assert workflow.count(validation_command) == 1
    assert workflow.count(candidate_build_command) == 1
    assert workflow.count(candidate_preflight_command) == 1
    assert workflow.count(candidate_publish_command) == 1
    assert validation < committed < preflight < cargo_publish < exact_publish
    assert "  preflight-publication:" not in workflow
    assert "--cutoff-state" not in workflow
    assert "release_crates_graph" not in workflow
    assert "cargo publish" not in workflow
    assert (
        "needs: [validate-release-identity, accept-python-artifacts, "
        "accept-node-package, accept-live-artifact-parity, accept-server-oci]"
    ) in workflow[preflight:]
    assert (
        "needs: [release-tag-preflight, publish-node-npm, validate-release-identity]"
        in workflow[cargo_publish:]
    )


@pytest.mark.parametrize(
    ("typeql_versions", "message"),
    [
        (["3.16.0"], None),
        # typeql 3.15 cannot spell a vector value type.
        (["3.15.0"], "resolves typeql 3.15.0, but the typeql series is 3.16"),
        (["3.17.0"], "resolves typeql 3.17.0, but the typeql series is 3.16"),
        (["3.16.0-rc0"], None),
        (["3.16.0", "3.15.0"], "exactly one typeql package, found 2"),
        ([], "exactly one typeql package, found 0"),
    ],
)
def test_typeql_must_be_on_its_series(
    tmp_path: Path, typeql_versions: list[str], message: str | None
) -> None:
    import importlib.util

    spec = importlib.util.spec_from_file_location("pin_validator", VALIDATOR)
    assert spec is not None and spec.loader is not None
    validator = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(validator)
    lock = tmp_path / "Cargo.lock"
    lock.write_text(
        "version = 4\n\n"
        + "\n".join(
            _lock_entry(version, name="typeql", dependencies=[]) for version in typeql_versions
        ),
        encoding="utf-8",
    )

    if message is None:
        validator._require_typeql_on_series(lock)
    else:
        with pytest.raises(validator.ValidationError, match=message):
            validator._require_typeql_on_series(lock)
