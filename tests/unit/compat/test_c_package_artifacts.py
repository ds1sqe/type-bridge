"""Fail-closed tests for native runtime and generated C package artifacts."""

from __future__ import annotations

import gzip
import importlib.util
import io
import json
import sys
import tarfile
from pathlib import Path, PurePosixPath

import pytest

ROOT = Path(__file__).resolve().parents[3]
SCRIPT_DIRECTORY = ROOT / "scripts/ci"
sys.path.insert(0, str(SCRIPT_DIRECTORY))
SPEC = importlib.util.spec_from_file_location(
    "c_package_artifacts", SCRIPT_DIRECTORY / "c_package_artifacts.py"
)
assert SPEC is not None and SPEC.loader is not None
ARTIFACT = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = ARTIFACT
SPEC.loader.exec_module(ARTIFACT)


def _raw_archive(entries: list[tuple[str, bytes, str]]) -> bytes:
    output = io.BytesIO()
    with gzip.GzipFile(filename="", mode="wb", fileobj=output, mtime=0) as compressed:
        with tarfile.open(fileobj=compressed, mode="w", format=tarfile.USTAR_FORMAT) as archive:
            for name, payload, kind in entries:
                info = tarfile.TarInfo(name)
                info.mtime = 0
                info.uid = 0
                info.gid = 0
                info.mode = 0o644
                if kind == "file":
                    info.size = len(payload)
                    archive.addfile(info, io.BytesIO(payload))
                else:
                    info.type = tarfile.SYMTYPE
                    info.linkname = "LICENSE"
                    archive.addfile(info)
    return output.getvalue()


def test_frozen_archive_layouts_match_artifact_implementation() -> None:
    contract = json.loads(ARTIFACT.CONTRACT_PATH.read_text(encoding="utf-8"))
    runtime_layout = [
        item.replace("{shared-library}", ARTIFACT.RUNTIME_LIBRARY)
        for item in contract["archive_layouts"]["runtime"]
    ]
    package_layout = [
        item.replace("{schema-package}", ARTIFACT.PACKAGE_NAME)
        for item in contract["archive_layouts"]["generated_package"]
    ]

    assert runtime_layout == [path.as_posix() for path in ARTIFACT.RUNTIME_MEMBERS]
    assert package_layout == [path.as_posix() for path in ARTIFACT.PACKAGE_MEMBERS]
    assert len(ARTIFACT.PACKAGE_MEMBERS) == 7
    assert [path.as_posix() for path in ARTIFACT.PAYLOAD_MEMBERS] == [
        path for path in package_layout if not path.endswith("/package-manifest.json")
    ]
    assert contract["abi"]["version"] == "3.0.0"
    assert contract["abi"]["package_metadata_version"] == ARTIFACT.ABI_VERSION == "3.0.0"
    assert contract["publication_disposition"] == ARTIFACT.PUBLICATION_DISPOSITION


def test_abi_line_comes_from_the_runtime_header(tmp_path: Path) -> None:
    assert ARTIFACT.runtime_abi() == (ARTIFACT.ABI_MAJOR, ARTIFACT.ABI_MINOR) == (3, 0)
    assert (ARTIFACT.ABI_LINE, ARTIFACT.ABI_CEILING) == ("3.0", "4.0.0")
    assert ARTIFACT.RUNTIME_ARCHIVE == f"type-bridge-c-runtime-abi-3.0-{ARTIFACT.TARGET}.tar.gz"
    header = tmp_path / "type_bridge.h"
    header.write_text("#define TYPE_BRIDGE_C_ABI_MAJOR 4u\n#define TYPE_BRIDGE_C_ABI_MINOR 1u\n")
    assert ARTIFACT.runtime_abi(header) == (4, 1)
    header.write_text("#define TYPE_BRIDGE_C_ABI_MAJOR 4u\n")
    with pytest.raises(ARTIFACT.ArtifactError, match="declares no C ABI version"):
        ARTIFACT.runtime_abi(header)


def test_build_refuses_a_generated_archive_name_that_moved_from_its_pin() -> None:
    ARTIFACT.require_pinned_generated(ARTIFACT.GENERATED_ARCHIVE)
    moved = f"{ARTIFACT.PACKAGE_NAME}-c-{'0' * 64}.tar.gz"
    with pytest.raises(ARTIFACT.ArtifactError) as refused:
        ARTIFACT.require_pinned_generated(moved)
    message = str(refused.value)
    assert moved in message and ARTIFACT.GENERATED_ARCHIVE in message
    assert "uv run python scripts/ci/c_release_policy.py" in message
    # The suggested re-pin rewrites the literal pin and every CI consumer.
    assert ARTIFACT.GENERATED_ARCHIVE.startswith(f"{ARTIFACT.PACKAGE_NAME}-c-")
    for pinned in ("scripts/ci/c_package_artifacts.py", ".github/workflows/ci.yml"):
        assert ARTIFACT.GENERATED_ARCHIVE in (ROOT / pinned).read_text(encoding="utf-8")


def test_runtime_probes_configure_the_real_version_file() -> None:
    template = ARTIFACT.RUNTIME_CONFIG_VERSION_TEMPLATE.read_text(encoding="utf-8")
    assert ARTIFACT.RUNTIME_VERSION_PROBES == {"2.0.0": False, "3.1.0": True, "4.0.0": False}
    configured = ARTIFACT.runtime_config_version(template, "3.1.0")
    assert 'set(PACKAGE_VERSION "3.1.0")' in configured
    assert 'PACKAGE_FIND_VERSION_MAJOR EQUAL "3"' in configured
    assert 'VERSION_GREATER_EQUAL "3.0.0"' in configured
    assert "@" not in configured


def test_archive_encoding_is_byte_deterministic_and_exact(tmp_path: Path) -> None:
    members = (PurePosixPath("one"), PurePosixPath("nested/two"))
    files = {members[0]: b"first", members[1]: b"second"}
    first = ARTIFACT.encode_archive(files, members)
    second = ARTIFACT.encode_archive(files, members)
    archive = tmp_path / "artifact.tar.gz"
    archive.write_bytes(first)

    assert first == second
    assert ARTIFACT.safe_archive_files(archive, members) == files


@pytest.mark.parametrize(
    ("name", "kind", "message"),
    [
        ("../escape", "file", "unsafe archive path"),
        ("member", "symlink", "non-regular archive member"),
    ],
)
def test_archive_reader_rejects_unsafe_members(
    tmp_path: Path, name: str, kind: str, message: str
) -> None:
    archive = tmp_path / "hostile.tar.gz"
    archive.write_bytes(_raw_archive([(name, b"payload", kind)]))

    with pytest.raises(ARTIFACT.ArtifactError, match=message):
        ARTIFACT.safe_archive_files(archive, (PurePosixPath("member"),))


def test_generated_metadata_has_exact_runtime_fences_and_source_discovery() -> None:
    config = ARTIFACT.generated_config().decode()
    package_config = ARTIFACT.generated_pc().decode()

    assert "find_dependency(TypeBridge 3.0.0 EXACT CONFIG)" in config
    assert f"src/{ARTIFACT.PACKAGE_NAME}.c" in config
    assert "type-bridge-abi >= 3.0.0, type-bridge-abi < 4.0.0" in package_config
    assert f"generated_source=${{prefix}}/src/{ARTIFACT.PACKAGE_NAME}.c" in package_config


def test_embedded_fingerprint_parser_requires_canonical_json() -> None:
    value = {
        "algorithm": "sha256",
        "canonicalization": "test/v1",
        "digest": "1" * 64,
        "domain": "test",
    }
    body = ARTIFACT.canonical_json(value)[:-1]
    literals = ", ".join(f"0x{byte:02x}u" for byte in body)
    source = (
        f"static const uint8_t {ARTIFACT.PACKAGE_NAME}_binding_fingerprint_json_chunk_0[] = {{\n"
        f"  {literals},\n"
        "};\n"
    ).encode()

    assert ARTIFACT.embedded_json(source, "binding_fingerprint_json") == value
    noncanonical = json.dumps(value, indent=2).encode()
    noncanonical_literals = ", ".join(f"0x{byte:02x}u" for byte in noncanonical)
    hostile = (
        f"static const uint8_t {ARTIFACT.PACKAGE_NAME}_binding_fingerprint_json_chunk_0[] = {{\n"
        f"  {noncanonical_literals},\n"
        "};\n"
    ).encode()
    with pytest.raises(ARTIFACT.ArtifactError, match="not canonical JSON"):
        ARTIFACT.embedded_json(hostile, "binding_fingerprint_json")


@pytest.mark.parametrize("escaped", [b"\xc3\xbc", b"\xc3\\\xbc", b"\\\xc3\\\xbc"])
def test_pkg_config_reassembles_escaped_unicode_path_bytes(
    escaped: bytes,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from subprocess import CompletedProcess

    output = b"-I/tmp/relocated\\ runtime\\ " + escaped + b"/include -ltype_bridge_c\n"
    monkeypatch.setattr(
        ARTIFACT.subprocess,
        "run",
        lambda *args, **kwargs: CompletedProcess(args, 0, stdout=output),
    )
    assert ARTIFACT.pkg_config_arguments(["--cflags", "--libs", "test"], env={}) == [
        "-I/tmp/relocated runtime ü/include",
        "-ltype_bridge_c",
    ]
