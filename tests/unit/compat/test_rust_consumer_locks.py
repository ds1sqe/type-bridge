"""Registry changes in source-controlled consumer locks require explicit selection."""

import re
from pathlib import Path

import pytest

from scripts.ci import refresh_rust_consumer_locks as consumer_locks
from scripts.ci.refresh_rust_consumer_locks import FIXTURES, validate_registry_changes


def lock(*packages: tuple[str, str, str]) -> bytes:
    return (
        "version = 4\n"
        + "".join(
            f'\n[[package]]\nname = "{name}"\nversion = "{version}"\n'
            f'source = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "{checksum}"\n'
            for name, version, checksum in packages
        )
    ).encode()


def test_path_package_record_changes_preserve_registry_pins() -> None:
    before = lock(("pinned", "1.0.0", "original"))
    after = (
        before + b'\n[[package]]\nname = "local"\nversion = "3.0.0"\ndependencies = ["pinned"]\n'
    )
    validate_registry_changes(before, after, set())


@pytest.mark.parametrize(
    "after",
    [lock(("pinned", "1.1.0", "new")), lock(("pinned", "1.0.0", "changed")), lock()],
)
def test_unselected_version_checksum_or_removal_is_refused(after: bytes) -> None:
    with pytest.raises(ValueError, match="pinned"):
        validate_registry_changes(lock(("pinned", "1.0.0", "original")), after, set())


def test_named_update_does_not_authorize_another_package() -> None:
    before = lock(("selected", "1.0.0", "original"), ("other", "1.0.0", "original"))
    selected = lock(("selected", "1.1.0", "new"), ("other", "1.0.0", "original"))
    validate_registry_changes(before, selected, {"selected"})
    with pytest.raises(ValueError, match="other"):
        validate_registry_changes(
            before, lock(("selected", "1.1.0", "new"), ("other", "1.1.0", "new")), {"selected"}
        )


def test_refresh_accepts_explicitly_retired_pins(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    path = tmp_path / "Cargo.lock"
    path.write_bytes(lock(("retired", "1.0.0", "old"), ("bumped", "1.0.0", "old")))
    resolved = lock(("bumped", "2.0.0", "new"))
    monkeypatch.setattr(consumer_locks, "ROOT", tmp_path)
    monkeypatch.setattr(consumer_locks, "FIXTURES", [("Cargo.lock", "probe", "provider")])

    def resolve(_toolchain: str, arguments: list[str]) -> None:
        assert arguments[0] == "metadata"
        Path(arguments[-1]).with_name("Cargo.lock").write_bytes(resolved)

    monkeypatch.setattr(consumer_locks, "cargo", resolve)
    result = consumer_locks.refresh(
        check=False, updates=["retired", "bumped@1.0.0"], toolchain="1.94.1"
    )
    assert result == 0
    assert path.read_bytes() == resolved


def test_refresh_updates_a_selected_pin_that_metadata_cannot_unlock(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    # typeql 3.16.0-rc0 pins regex exactly, while the old lock keeps an
    # older regex for a path package: metadata refuses, update resolves.
    path = tmp_path / "Cargo.lock"
    path.write_bytes(lock(("typeql", "3.15.0", "old"), ("regex", "1.13.1", "old")))
    resolved = lock(("typeql", "3.16.0-rc0", "new"), ("regex", "1.13.2", "new"))
    monkeypatch.setattr(consumer_locks, "ROOT", tmp_path)
    monkeypatch.setattr(consumer_locks, "FIXTURES", [("Cargo.lock", "probe", "provider")])
    calls: list[str] = []

    def resolve(_toolchain: str, arguments: list[str]) -> None:
        calls.append(arguments[0])
        staged = Path(arguments[arguments.index("--manifest-path") + 1]).with_name("Cargo.lock")
        if arguments[0] == "update":
            staged.write_bytes(resolved)
        elif staged.read_bytes() != resolved:
            raise ValueError("failed to select a version for `regex`")

    monkeypatch.setattr(consumer_locks, "cargo", resolve)
    assert consumer_locks.refresh(check=False, updates=["typeql", "regex"], toolchain="1.94.1") == 0
    assert path.read_bytes() == resolved
    assert calls[:2] == ["metadata", "update"]
    with pytest.raises(ValueError, match="regex"):
        path.write_bytes(lock(("typeql", "3.15.0", "old"), ("regex", "1.13.1", "old")))
        consumer_locks.refresh(check=False, updates=[], toolchain="1.94.1")


def test_every_maintained_consumer_lock_is_covered() -> None:
    repository = Path(__file__).resolve().parents[3]
    audit = (repository / "scripts/ci/check_dependency_security.sh").read_text()
    maintained = set(re.findall(r"^\s+(\S*Cargo\.lock)(?:\s|$)", audit, re.MULTILINE))
    # The workspace and standalone rule-wire fixture are not generated SDK consumers.
    maintained -= {
        "type-bridge-core/Cargo.lock",
        "type-bridge-core/crates/core/tests/fixtures/rule-wire-standalone/Cargo.lock",
    }
    assert {entry[0] for entry in FIXTURES} == maintained


def test_fetch_uses_only_selected_staged_locks(monkeypatch: pytest.MonkeyPatch) -> None:
    fetched = []

    def fetch(_toolchain: str, arguments: list[str]) -> None:
        assert arguments[:-1] == ["fetch", "--locked", "--manifest-path"]
        staged = Path(arguments[-1]).with_name("Cargo.lock")
        fetched.append(staged.read_bytes())

    monkeypatch.setattr(consumer_locks, "cargo", fetch)
    assert (
        consumer_locks.refresh(check=False, updates=[], toolchain="1.94.1", fetch=["offline"]) == 0
    )
    assert fetched == [(consumer_locks.ROOT / "tests/support/rust-offline/Cargo.lock").read_bytes()]
