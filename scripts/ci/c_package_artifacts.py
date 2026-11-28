#!/usr/bin/env python3
"""Build, validate, and consume C package artifacts."""

from __future__ import annotations

import argparse
import gzip
import io
import json
import os
import platform
import re
import shlex
import shutil
import stat
import subprocess
import tarfile
import tempfile
from collections.abc import Mapping, Sequence
from pathlib import Path, PurePosixPath
from typing import Any

import standalone_cli_artifact as shared

ROOT = Path(__file__).resolve().parents[2]
CORE = ROOT / "type-bridge-core"
CONTRACT_PATH = ROOT / "tests/contracts/c-distribution-v1.json"
ABI_PATH = ROOT / "tests/contracts/c-abi.json"
SCHEMA_PATH = ROOT / "tests/contracts/sdk_conformance/models/schema.yaml"
LICENSE_PATH = ROOT / "LICENSE"
NOTICE_PATH = CORE / "crates/c/THIRD_PARTY_NOTICES.md"
TARGET = "x86_64-unknown-linux-gnu"
RUNTIME_NAME = "type-bridge-c-runtime"
RUNTIME_LIBRARY = "libtype_bridge_c.so"
HEADER_PATH = CORE / "crates/c/include/typebridge/type_bridge.h"
# The generated example uses the unversioned package prefix.
PACKAGE_NAME = "tb_sdk"
PACKAGE_VERSION = "1.0.0"
PUBLICATION_DISPOSITION = "signed-github-release"
RUNTIME_FORMAT = "typebridge.c-runtime-artifact/v1"
PACKAGE_FORMAT = "typebridge.generated-c-package-artifact/v1"
MAX_ARCHIVE_BYTES = 192 * 1024 * 1024
MAX_MEMBER_BYTES = 128 * 1024 * 1024
MAX_EXPANDED_BYTES = 192 * 1024 * 1024

RUNTIME_MEMBERS = (
    PurePosixPath("include/typebridge/type_bridge.h"),
    PurePosixPath(f"lib/{RUNTIME_LIBRARY}"),
    PurePosixPath("lib/cmake/TypeBridge/TypeBridgeConfig.cmake"),
    PurePosixPath("lib/cmake/TypeBridge/TypeBridgeConfigVersion.cmake"),
    PurePosixPath("lib/pkgconfig/type-bridge.pc"),
    PurePosixPath("LICENSE"),
    PurePosixPath("THIRD_PARTY_NOTICES.md"),
    PurePosixPath("artifact-manifest.json"),
)
PACKAGE_MEMBERS = (
    PurePosixPath(f"include/{PACKAGE_NAME}/{PACKAGE_NAME}.h"),
    PurePosixPath(f"src/{PACKAGE_NAME}.c"),
    PurePosixPath(f"lib/cmake/{PACKAGE_NAME}/{PACKAGE_NAME}Config.cmake"),
    PurePosixPath(f"lib/cmake/{PACKAGE_NAME}/{PACKAGE_NAME}ConfigVersion.cmake"),
    PurePosixPath(f"lib/pkgconfig/{PACKAGE_NAME}.pc"),
    PurePosixPath(f"share/{PACKAGE_NAME}/package-manifest.json"),
    PurePosixPath("LICENSE.template"),
    # The legacy authoring layers, included only under TYPE_BRIDGE_C_LEGACY_V2.
    PurePosixPath(f"include/{PACKAGE_NAME}/legacy.h"),
)
# Members the manifest records, in order: every member but the manifest.
PAYLOAD_MEMBERS = (*PACKAGE_MEMBERS[:5], *PACKAGE_MEMBERS[6:])


class ArtifactError(RuntimeError):
    """A C package artifact is incomplete, stale, or unsafe."""


def runtime_abi(header: Path = HEADER_PATH) -> tuple[int, int]:
    """Return the `(major, minor)` C ABI the runtime header declares."""
    text = header.read_text(encoding="utf-8")
    major, minor = (
        re.search(rf"^#define TYPE_BRIDGE_C_ABI_{part} (\d+)u$", text, re.M)
        for part in ("MAJOR", "MINOR")
    )
    if major is None or minor is None:
        raise ArtifactError("the runtime header declares no C ABI version")
    return int(major[1]), int(minor[1])


# Runtime archive names, installed package metadata and generated-package
# fences all follow the ABI the runtime header declares. Generated packages
# accept that runtime up to, not including, the next major.
ABI_MAJOR, ABI_MINOR = runtime_abi()
ABI_LINE = f"{ABI_MAJOR}.{ABI_MINOR}"
ABI_VERSION = f"{ABI_LINE}.0"
ABI_CEILING = f"{ABI_MAJOR + 1}.0.0"
RUNTIME_ARCHIVE = f"{RUNTIME_NAME}-abi-{ABI_LINE}-{TARGET}.tar.gz"
# The generated example's projection-bound archive name, which CI and the
# release policy consume; `build` refuses any other.
GENERATED_ARCHIVE = (
    "tb_sdk-c-59f83a285234e7865efcdcc3453072521f6dcdcc713b1072fa30c685dde1d144.tar.gz"
)


RUNTIME_CONFIG_VERSION_TEMPLATE = CORE / "crates/c/cmake/TypeBridgeConfigVersion.cmake.in"
# A generated package accepts a newer minor of its runtime major, never another major.
RUNTIME_VERSION_PROBES = {
    f"{ABI_MAJOR - 1}.0.0": False,
    f"{ABI_MAJOR}.{ABI_MINOR + 1}.0": True,
    ABI_CEILING: False,
}


def runtime_config_version(template: str, version: str) -> str:
    """Configure the runtime's version file as a runtime of ABI `version`."""
    major = version.split(".")[0]
    values = {
        "TYPE_BRIDGE_C_ABI_VERSION": version,
        "TYPE_BRIDGE_C_ABI_MAJOR": major,
        "TYPE_BRIDGE_C_ABI_OLDEST": f"{major}.0.0",
    }
    return re.sub(r"@(\w+)@", lambda match: values[match[1]], template)


def require_pinned_generated(filename: str) -> None:
    """Refuse a generated example archive whose name moved from the pin."""
    if filename != GENERATED_ARCHIVE:
        raise ArtifactError(
            f"generated archive {filename} differs from the pinned {GENERATED_ARCHIVE}; "
            f"re-pin with: sed -i 's/{GENERATED_ARCHIVE}/{filename}/g' "
            "scripts/ci/c_package_artifacts.py .github/workflows/ci.yml "
            "&& uv run python scripts/ci/c_release_policy.py"
        )


def run(
    command: Sequence[str],
    *,
    cwd: Path = ROOT,
    env: Mapping[str, str] | None = None,
) -> str:
    try:
        return shared.run(command, cwd=cwd, env=env)
    except shared.ArtifactError as error:
        raise ArtifactError(str(error)) from error


def require_command_failure(
    command: Sequence[str], *, cwd: Path = ROOT, env: Mapping[str, str] | None = None
) -> None:
    try:
        result = subprocess.run(
            command,
            cwd=cwd,
            env=None if env is None else dict(env),
            check=False,
            capture_output=True,
            text=True,
            timeout=120,
        )
    except (OSError, subprocess.TimeoutExpired) as error:
        raise ArtifactError(
            f"rejection command could not run: {' '.join(command)}: {error}"
        ) from error
    if result.returncode == 0:
        raise ArtifactError(f"incompatible artifact was accepted: {' '.join(command)}")


def canonical_json(value: object) -> bytes:
    return shared.canonical_json(value)


def sha256(value: bytes) -> str:
    return shared.sha256(value)


def read_regular(path: Path, *, maximum: int = MAX_MEMBER_BYTES) -> bytes:
    try:
        metadata = path.lstat()
        if stat.S_ISLNK(metadata.st_mode) or not stat.S_ISREG(metadata.st_mode):
            raise ArtifactError(f"linked or non-regular input: {path}")
        if metadata.st_size < 0 or metadata.st_size > maximum:
            raise ArtifactError(f"input exceeds its byte budget: {path}")
        body = path.read_bytes()
    except OSError as error:
        raise ArtifactError(f"cannot read {path}: {error}") from error
    if len(body) != metadata.st_size:
        raise ArtifactError(f"input changed while being read: {path}")
    return body


def load_json(path: Path) -> dict[str, Any]:
    try:
        value = json.loads(read_regular(path).decode("utf-8"), object_pairs_hook=unique_object)
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        raise ArtifactError(f"invalid JSON in {path}: {error}") from error
    if not isinstance(value, dict):
        raise ArtifactError(f"JSON authority is not an object: {path}")
    return value


def unique_object(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    value: dict[str, Any] = {}
    for key, item in pairs:
        if key in value:
            raise ArtifactError(f"duplicate JSON key: {key}")
        value[key] = item
    return value


def git_identity() -> tuple[str, str]:
    try:
        return shared.git_identity()
    except shared.ArtifactError as error:
        raise ArtifactError(str(error)) from error


def toolchain_identity() -> dict[str, str]:
    toolchain = shared.artifact_toolchain()
    return {
        "cargo": run(["cargo", f"+{toolchain}", "-V"]),
        "rustc": run(["rustc", f"+{toolchain}", "-Vv"]),
        "version": toolchain,
    }


def member_record(path: PurePosixPath, body: bytes) -> dict[str, object]:
    return {
        "mode": "0644",
        "path": path.as_posix(),
        "sha256": sha256(body),
        "size": len(body),
    }


def encode_archive(files: Mapping[PurePosixPath, bytes], members: Sequence[PurePosixPath]) -> bytes:
    output = io.BytesIO()
    with gzip.GzipFile(filename="", mode="wb", fileobj=output, mtime=0, compresslevel=9) as gz:
        with tarfile.open(fileobj=gz, mode="w", format=tarfile.USTAR_FORMAT) as archive:
            for path in members:
                body = files[path]
                info = tarfile.TarInfo(path.as_posix())
                info.size = len(body)
                info.mode = 0o644
                info.mtime = 0
                info.uid = 0
                info.gid = 0
                info.uname = ""
                info.gname = ""
                archive.addfile(info, io.BytesIO(body))
    return output.getvalue()


def publish_archive(output: Path, filename: str, body: bytes) -> Path:
    output.mkdir(parents=True, exist_ok=True)
    destination = output / filename
    temporary = output / f".{filename}.tmp"
    temporary.write_bytes(body)
    os.chmod(temporary, 0o644)
    os.replace(temporary, destination)
    return destination


def safe_archive_files(
    archive_path: Path, members: Sequence[PurePosixPath]
) -> dict[PurePosixPath, bytes]:
    body = read_regular(archive_path, maximum=MAX_ARCHIVE_BYTES)
    if len(body) < 10 or body[:3] != b"\x1f\x8b\x08" or body[3] != 0 or body[4:8] != b"\0" * 4:
        raise ArtifactError("archive gzip metadata is not canonical")
    files: dict[PurePosixPath, bytes] = {}
    folded: set[str] = set()
    expanded = 0
    try:
        with tarfile.open(fileobj=io.BytesIO(body), mode="r:gz") as archive:
            for member in archive:
                name = member.name
                if (
                    not name
                    or "\\" in name
                    or name.startswith("/")
                    or "\0" in name
                    or any(part in ("", ".", "..") for part in name.split("/"))
                ):
                    raise ArtifactError(f"unsafe archive path: {name!r}")
                if name.casefold() in folded:
                    raise ArtifactError(f"duplicate or case-colliding archive path: {name}")
                folded.add(name.casefold())
                if not member.isfile() or member.issym() or member.islnk():
                    raise ArtifactError(f"non-regular archive member: {name}")
                if (
                    member.mode != 0o644
                    or member.mtime != 0
                    or member.uid != 0
                    or member.gid != 0
                    or member.uname
                    or member.gname
                ):
                    raise ArtifactError(f"archive metadata drifted: {name}")
                if member.size < 0 or member.size > MAX_MEMBER_BYTES:
                    raise ArtifactError(f"archive member exceeds its byte budget: {name}")
                expanded += member.size
                if expanded > MAX_EXPANDED_BYTES:
                    raise ArtifactError("archive exceeds its expanded byte budget")
                stream = archive.extractfile(member)
                if stream is None:
                    raise ArtifactError(f"unreadable archive member: {name}")
                payload = stream.read(member.size + 1)
                if len(payload) != member.size:
                    raise ArtifactError(f"archive member size drifted: {name}")
                files[PurePosixPath(name)] = payload
    except ArtifactError:
        raise
    except (EOFError, OSError, tarfile.TarError) as error:
        raise ArtifactError(f"cannot read archive: {error}") from error
    if tuple(files) != tuple(members):
        raise ArtifactError(f"archive layout/order drifted: {[str(path) for path in files]}")
    return files


def write_files(files: Mapping[PurePosixPath, bytes], destination: Path) -> None:
    for relative, body in files.items():
        path = destination.joinpath(*relative.parts)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(body)
        os.chmod(path, 0o644)


def inspect_shared_elf(library: Path) -> dict[str, object]:
    body = read_regular(library)
    if len(body) < 20 or body[:4] != b"\x7fELF" or body[4:6] != b"\x02\x01":
        raise ArtifactError("runtime is not little-endian ELF64")
    if int.from_bytes(body[18:20], "little") != 62:
        raise ArtifactError("runtime ELF machine is not x86_64")
    dynamic = run(["readelf", "-dW", str(library)])
    needed = sorted(set(re.findall(r"Shared library: \[([^\]]+)\]", dynamic)))
    soname = re.findall(r"Library soname: \[([^\]]+)\]", dynamic)
    rpath = re.findall(r"Library (?:runpath|rpath): \[([^\]]+)\]", dynamic, flags=re.I)
    if not needed:
        raise ArtifactError("runtime has no ELF dependency inventory")
    if rpath:
        raise ArtifactError(f"runtime carries a forbidden RPATH/RUNPATH: {rpath}")
    exports = sorted(
        line.split(maxsplit=2)[2]
        for line in run(["nm", "-D", "--defined-only", str(library)]).splitlines()
        if len(line.split(maxsplit=2)) == 3
    )
    required = sorted(
        {
            name.decode("ascii")
            for name in re.findall(
                rb"TYPE_BRIDGE_CALL\s+(type_bridge_[a-zA-Z0-9_]+)\s*\(",
                read_regular(CORE / "crates/c/include/typebridge/type_bridge.h"),
            )
        }
    )
    if exports != required:
        raise ArtifactError("runtime exports do not match the current header")
    return {
        "exports": exports,
        "format": "elf64-x86-64-shared",
        "needed": needed,
        "rpath": [],
        "soname": soname[0] if len(soname) == 1 else None,
    }


def embedded_json(source: bytes, label: str) -> dict[str, Any]:
    text = source.decode("utf-8")
    pattern = re.compile(
        rf"static const uint8_t {PACKAGE_NAME}_{label}_chunk_\d+\[\] = \{{\n(.*?)\n\}};",
        re.DOTALL,
    )
    chunks = pattern.findall(text)
    if not chunks:
        raise ArtifactError(f"generated source omits embedded {label}")
    body = bytes(
        int(value, 16) for chunk in chunks for value in re.findall(r"0x([0-9a-fA-F]{2})u", chunk)
    )
    try:
        value = json.loads(body, object_pairs_hook=unique_object)
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        raise ArtifactError(f"embedded {label} is invalid: {error}") from error
    if not isinstance(value, dict) or canonical_json(value)[:-1] != body:
        raise ArtifactError(f"embedded {label} is not canonical JSON")
    return value


def runtime_manifest(
    files: Mapping[PurePosixPath, bytes], *, commit: str, tree: str, library_path: Path
) -> dict[str, object]:
    payload_members = [member_record(path, files[path]) for path in RUNTIME_MEMBERS[:-1]]
    payload_digest = sha256(canonical_json(payload_members))
    identity = sha256(
        canonical_json(
            {
                "payload-sha256": payload_digest,
                "source-commit": commit,
                "source-tree": tree,
                "target": TARGET,
            }
        )
    )
    library = files[PurePosixPath(f"lib/{RUNTIME_LIBRARY}")]
    return {
        "abi": ABI_VERSION,
        "artifact-id": f"sha256:{identity}",
        "dependencies": inspect_shared_elf(library_path),
        "filename": RUNTIME_ARCHIVE,
        "format": RUNTIME_FORMAT,
        "members": payload_members,
        "name": RUNTIME_NAME,
        "payload-sha256": payload_digest,
        "publication-disposition": PUBLICATION_DISPOSITION,
        "sha256": sha256(library),
        "size": len(library),
        "source-commit": commit,
        "source-tree": tree,
        "target": TARGET,
        "toolchain": toolchain_identity(),
        "version": shared.package_version(),
    }


def build_runtime(output: Path, build_root: Path, *, commit: str, tree: str) -> Path:
    toolchain = shared.artifact_toolchain()
    target_dir = build_root / "cargo"
    environment = shared.artifact_build_environment(target_dir)
    run(
        [
            "cargo",
            f"+{toolchain}",
            "build",
            "--locked",
            "--release",
            "--target",
            TARGET,
            "--manifest-path",
            str(CORE / "Cargo.toml"),
            "-p",
            "type-bridge-c",
            "--lib",
            # Shipped runtimes leave out the removed surfaces (legacy-v2).
            "--no-default-features",
        ],
        env=environment,
    )
    library = (target_dir / TARGET / "release" / RUNTIME_LIBRARY).resolve()
    cmake_build = build_root / "runtime-cmake"
    staging = build_root / "runtime-stage"
    run(
        [
            "cmake",
            "-S",
            str(CORE / "crates/c"),
            "-B",
            str(cmake_build),
            f"-DTYPE_BRIDGE_C_LIBRARY={library}",
            "-DCMAKE_INSTALL_LIBDIR=lib",
            "-DCMAKE_INSTALL_INCLUDEDIR=include",
            "-DCMAKE_INSTALL_BINDIR=bin",
        ]
    )
    run(["cmake", "--install", str(cmake_build), "--prefix", str(staging)])
    files = {path: read_regular(staging.joinpath(*path.parts)) for path in RUNTIME_MEMBERS[:-3]}
    files[PurePosixPath("LICENSE")] = read_regular(LICENSE_PATH)
    files[PurePosixPath("THIRD_PARTY_NOTICES.md")] = read_regular(NOTICE_PATH)
    manifest = runtime_manifest(files, commit=commit, tree=tree, library_path=library)
    files[PurePosixPath("artifact-manifest.json")] = canonical_json(manifest)
    archive = encode_archive(files, RUNTIME_MEMBERS)
    return publish_archive(output, str(manifest["filename"]), archive)


def generated_config() -> bytes:
    return f'''# Generated TypeBridge C schema source-package config.
include(CMakeFindDependencyMacro)
find_dependency(TypeBridge {ABI_VERSION} EXACT CONFIG)
get_filename_component(_tb_package_prefix "${{CMAKE_CURRENT_LIST_DIR}}/../../.." ABSOLUTE)
if(NOT TARGET {PACKAGE_NAME}::schema)
  add_library({PACKAGE_NAME}_schema STATIC "${{_tb_package_prefix}}/src/{PACKAGE_NAME}.c")
  add_library({PACKAGE_NAME}::schema ALIAS {PACKAGE_NAME}_schema)
  set_target_properties({PACKAGE_NAME}_schema PROPERTIES EXPORT_NAME schema POSITION_INDEPENDENT_CODE ON)
  target_compile_features({PACKAGE_NAME}_schema PUBLIC c_std_17)
  target_include_directories({PACKAGE_NAME}_schema PUBLIC "${{_tb_package_prefix}}/include")
  target_link_libraries({PACKAGE_NAME}_schema PUBLIC TypeBridge::C)
endif()
set({PACKAGE_NAME}_VERSION "{PACKAGE_VERSION}")
'''.encode()


def generated_config_version() -> bytes:
    return f'''set(PACKAGE_VERSION "{PACKAGE_VERSION}")
if(PACKAGE_FIND_VERSION_MAJOR EQUAL 1 AND NOT PACKAGE_FIND_VERSION VERSION_GREATER PACKAGE_VERSION)
  set(PACKAGE_VERSION_COMPATIBLE TRUE)
endif()
if(PACKAGE_FIND_VERSION VERSION_EQUAL PACKAGE_VERSION)
  set(PACKAGE_VERSION_EXACT TRUE)
endif()
'''.encode()


def generated_pc() -> bytes:
    return f"""prefix=${{pcfiledir}}/../..
includedir=${{prefix}}/include
generated_source=${{prefix}}/src/{PACKAGE_NAME}.c

Name: {PACKAGE_NAME} schema
Description: Generated TypeBridge C schema source package
Version: {PACKAGE_VERSION}
Requires: type-bridge-abi >= {ABI_VERSION}, type-bridge-abi < {ABI_CEILING}
Cflags: -I${{includedir}}
""".encode()


def build_generation_workspace(root: Path) -> Path:
    workspace = root / "workspace"
    (workspace / "schema").mkdir(parents=True)
    (workspace / "migrations/v2").mkdir(parents=True)
    shutil.copy2(SCHEMA_PATH, workspace / "schema/sdk.yaml")
    (workspace / "schema/schema.yaml").write_text(
        "format: typebridge.schema-set/v1\nsources: [sdk.yaml]\n", encoding="utf-8"
    )
    (workspace / "typebridge.yaml").write_text(
        "format: typebridge.workspace/v1\n"
        "schema:\n  root: schema/schema.yaml\n  ownership: exclusive\n"
        "  managed-scope: models-package\n"
        "compatibility:\n  semantic-profile: typedb-3.13.6/v1\n"
        "migrations:\n  directory: migrations/v2\n  app-label: sdk\n"
        "bindings:\n  c:\n    output: generated/c\n",
        encoding="utf-8",
    )
    return workspace


def build_generated(output: Path, build_root: Path, *, commit: str, tree: str) -> Path:
    toolchain = shared.artifact_toolchain()
    target_dir = build_root / "cargo"
    environment = shared.artifact_build_environment(target_dir)
    environment.update(
        {
            "TYPE_BRIDGE_BUILD_SOURCE_COMMIT": commit,
            "TYPE_BRIDGE_BUILD_SOURCE_TREE": tree,
        }
    )
    run(
        [
            "cargo",
            f"+{toolchain}",
            "build",
            "--locked",
            "--release",
            "--target",
            TARGET,
            "--manifest-path",
            str(CORE / "Cargo.toml"),
            "-p",
            "type-bridge-cli",
            "--bin",
            "type-bridge",
        ],
        env=environment,
    )
    build_root.mkdir(parents=True, exist_ok=True)
    generation_root = Path(tempfile.mkdtemp(prefix="generation-", dir=build_root))
    workspace = build_generation_workspace(generation_root)
    binary = (target_dir / TARGET / "release/type-bridge").resolve()
    run([str(binary), "schema", "generate"], cwd=workspace)
    generated = workspace / "generated/c"
    original_header = read_regular(generated / f"include/{PACKAGE_NAME}/models.h")
    original_source = read_regular(generated / "src/models.c")
    old_include = f"#include <{PACKAGE_NAME}/models.h>".encode()
    new_include = f"#include <{PACKAGE_NAME}/{PACKAGE_NAME}.h>".encode()
    if original_source.count(old_include) != 1:
        raise ArtifactError("generated source include authority drifted")
    source = original_source.replace(old_include, new_include, 1)
    semantic = embedded_json(source, "semantic_fingerprint_json")
    projection = embedded_json(source, "binding_fingerprint_json")
    projection_digest = projection.get("digest")
    if (
        not isinstance(projection_digest, str)
        or re.fullmatch(r"[0-9a-f]{64}", projection_digest) is None
    ):
        raise ArtifactError("generated projection fingerprint is malformed")
    files: dict[PurePosixPath, bytes] = {
        PACKAGE_MEMBERS[0]: original_header,
        PACKAGE_MEMBERS[1]: source,
        PACKAGE_MEMBERS[2]: generated_config(),
        PACKAGE_MEMBERS[3]: generated_config_version(),
        PACKAGE_MEMBERS[4]: generated_pc(),
        PACKAGE_MEMBERS[6]: read_regular(LICENSE_PATH),
        PACKAGE_MEMBERS[7]: read_regular(generated / f"include/{PACKAGE_NAME}/legacy.h"),
    }
    payload_members = [member_record(path, files[path]) for path in PAYLOAD_MEMBERS]
    payload_digest = sha256(canonical_json(payload_members))
    identity = sha256(
        canonical_json(
            {
                "payload-sha256": payload_digest,
                "projection-fingerprint": projection_digest,
                "source-commit": commit,
                "source-tree": tree,
            }
        )
    )
    filename = f"{PACKAGE_NAME}-c-{projection_digest}.tar.gz"
    require_pinned_generated(filename)
    manifest = {
        "artifact-id": f"sha256:{identity}",
        "declared-schema-source": "tests/contracts/sdk_conformance/models/schema.yaml",
        "declared-schema-source-sha256": sha256(read_regular(SCHEMA_PATH)),
        "filename": filename,
        "format": PACKAGE_FORMAT,
        "members": payload_members,
        "name": PACKAGE_NAME,
        "payload-sha256": payload_digest,
        "projection-fingerprint": projection,
        "publication-disposition": PUBLICATION_DISPOSITION,
        "required-runtime-abi": {"exact": ABI_VERSION},
        "semantic-fingerprint": semantic,
        "source-commit": commit,
        "source-generated": {
            "header-sha256": sha256(original_header),
            "source-sha256": sha256(original_source),
        },
        "source-tree": tree,
        "version": PACKAGE_VERSION,
    }
    files[PACKAGE_MEMBERS[5]] = canonical_json(manifest)
    archive = encode_archive(files, PACKAGE_MEMBERS)
    destination = publish_archive(output, filename, archive)
    shutil.rmtree(generation_root)
    return destination


def build(output: Path) -> dict[str, str]:
    if platform.system() != "Linux" or platform.machine() not in {"x86_64", "AMD64"}:
        raise ArtifactError(f"C artifacts require native {TARGET}")
    contract = load_json(CONTRACT_PATH)
    if contract.get("abi", {}).get("package_metadata_version") != ABI_VERSION:
        raise ArtifactError("frozen package metadata version drifted")
    if contract.get("publication_disposition") != PUBLICATION_DISPOSITION:
        raise ArtifactError("frozen publication disposition drifted")
    commit, tree = git_identity()
    build_root = output / "build"
    runtime = build_runtime(output, build_root, commit=commit, tree=tree)
    generated = build_generated(output, build_root, commit=commit, tree=tree)
    validate_runtime(runtime)
    validate_generated(generated)
    return {"generated-package": str(generated), "runtime": str(runtime)}


def validate_runtime(archive: Path) -> dict[str, Any]:
    files = safe_archive_files(archive, RUNTIME_MEMBERS)
    manifest_body = files[RUNTIME_MEMBERS[-1]]
    manifest = json.loads(manifest_body, object_pairs_hook=unique_object)
    if not isinstance(manifest, dict) or canonical_json(manifest) != manifest_body:
        raise ArtifactError("runtime manifest is not canonical JSON")
    if manifest.get("format") != RUNTIME_FORMAT or manifest.get("abi") != ABI_VERSION:
        raise ArtifactError("runtime format or ABI drifted")
    if manifest.get("filename") != archive.name or manifest.get("target") != TARGET:
        raise ArtifactError("runtime filename or target drifted")
    expected = [member_record(path, files[path]) for path in RUNTIME_MEMBERS[:-1]]
    if manifest.get("members") != expected:
        raise ArtifactError("runtime member manifest drifted")
    payload_digest = sha256(canonical_json(expected))
    if manifest.get("payload-sha256") != payload_digest:
        raise ArtifactError("runtime payload digest drifted")
    if files[PurePosixPath("LICENSE")] != read_regular(LICENSE_PATH):
        raise ArtifactError("runtime license drifted")
    if files[PurePosixPath("THIRD_PARTY_NOTICES.md")] != read_regular(NOTICE_PATH):
        raise ArtifactError("runtime notice drifted")
    with tempfile.TemporaryDirectory(prefix="type-bridge-runtime-validate-") as temporary:
        root = Path(temporary)
        write_files(files, root)
        observed = inspect_shared_elf(root / f"lib/{RUNTIME_LIBRARY}")
    if manifest.get("dependencies") != observed:
        raise ArtifactError("runtime dependency/export inventory drifted")
    if manifest.get("sha256") != sha256(files[PurePosixPath(f"lib/{RUNTIME_LIBRARY}")]):
        raise ArtifactError("runtime library digest drifted")
    if manifest.get("publication-disposition") != PUBLICATION_DISPOSITION:
        raise ArtifactError(f"runtime publication disposition must be {PUBLICATION_DISPOSITION}")
    return manifest


def validate_generated(archive: Path) -> dict[str, Any]:
    files = safe_archive_files(archive, PACKAGE_MEMBERS)
    manifest_body = files[PACKAGE_MEMBERS[5]]
    manifest = json.loads(manifest_body, object_pairs_hook=unique_object)
    if not isinstance(manifest, dict) or canonical_json(manifest) != manifest_body:
        raise ArtifactError("generated package manifest is not canonical JSON")
    if manifest.get("format") != PACKAGE_FORMAT or manifest.get("name") != PACKAGE_NAME:
        raise ArtifactError("generated package identity drifted")
    if manifest.get("filename") != archive.name:
        raise ArtifactError("generated package filename drifted")
    expected = [member_record(path, files[path]) for path in PAYLOAD_MEMBERS]
    if manifest.get("members") != expected:
        raise ArtifactError("generated package member manifest drifted")
    if manifest.get("payload-sha256") != sha256(canonical_json(expected)):
        raise ArtifactError("generated package payload digest drifted")
    source = files[PACKAGE_MEMBERS[1]]
    projection = embedded_json(source, "binding_fingerprint_json")
    semantic = embedded_json(source, "semantic_fingerprint_json")
    if (
        manifest.get("projection-fingerprint") != projection
        or manifest.get("semantic-fingerprint") != semantic
    ):
        raise ArtifactError("generated embedded compatibility identity drifted")
    digest = projection.get("digest")
    if archive.name != f"{PACKAGE_NAME}-c-{digest}.tar.gz":
        raise ArtifactError("generated archive name is not projection-bound")
    if files[PACKAGE_MEMBERS[6]] != read_regular(LICENSE_PATH):
        raise ArtifactError("generated license template drifted")
    config = files[PACKAGE_MEMBERS[2]].decode("utf-8")
    pc = files[PACKAGE_MEMBERS[4]].decode("utf-8")
    if f"find_dependency(TypeBridge {ABI_VERSION} EXACT CONFIG)" not in config:
        raise ArtifactError("generated CMake runtime ABI fence drifted")
    if f"type-bridge-abi >= {ABI_VERSION}, type-bridge-abi < {ABI_CEILING}" not in pc:
        raise ArtifactError("generated pkg-config runtime ABI fence drifted")
    if manifest.get("publication-disposition") != PUBLICATION_DISPOSITION:
        raise ArtifactError(f"generated publication disposition must be {PUBLICATION_DISPOSITION}")
    return manifest


def cmake_consumer_source() -> tuple[bytes, bytes, bytes]:
    cmake = f"""cmake_minimum_required(VERSION 3.20)
project(type_bridge_artifact_consumer LANGUAGES C CXX)
find_package(TypeBridge {ABI_VERSION} EXACT CONFIG REQUIRED)
find_package({PACKAGE_NAME} 1.0.0 EXACT CONFIG REQUIRED)
add_executable(consumer main.c)
add_library(cpp_header OBJECT header.cpp)
set_target_properties(consumer PROPERTIES C_STANDARD 17 C_STANDARD_REQUIRED YES C_EXTENSIONS NO)
set_target_properties(cpp_header PROPERTIES CXX_STANDARD 17 CXX_STANDARD_REQUIRED YES CXX_EXTENSIONS NO)
target_link_libraries(consumer PRIVATE {PACKAGE_NAME}::schema)
target_link_libraries(cpp_header PRIVATE {PACKAGE_NAME}::schema)
if(MSVC)
  target_compile_options(consumer PRIVATE /W4 /WX)
else()
  target_compile_options(consumer PRIVATE -Wall -Wextra -Werror -pedantic-errors)
  target_compile_options(cpp_header PRIVATE -Wall -Wextra -Werror -pedantic-errors)
endif()
""".encode()
    main = f"""#include <string.h>
#include <{PACKAGE_NAME}/{PACKAGE_NAME}.h>
int main(void) {{
  const char expected_version[] = {json.dumps(shared.package_version())};
  type_bridge_byte_view_t version = {{0}};
  type_bridge_byte_view_t identifier_input = {{(const uint8_t *)"person-1", 8u}};
  type_bridge_byte_view_t identifier_output = {{0}};
  type_bridge_schema_package_t *package = NULL;
  {PACKAGE_NAME}_identifier *identifier = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  if (type_bridge_runtime_version(&version) != TYPE_BRIDGE_STATUS_OK ||
      version.length != sizeof(expected_version) - 1u ||
      memcmp(version.data, expected_version, sizeof(expected_version) - 1u) != 0) return 10;
  if ({PACKAGE_NAME}_schema_package_open(&package, &diagnostics) != TYPE_BRIDGE_STATUS_OK ||
      package == NULL || diagnostics != NULL) return 11;
  if ({PACKAGE_NAME}_identifier_open(package, identifier_input, &identifier, &diagnostics) !=
          TYPE_BRIDGE_STATUS_OK || identifier == NULL || diagnostics != NULL) return 12;
  if ({PACKAGE_NAME}_identifier_value(identifier, &identifier_output, &diagnostics) !=
          TYPE_BRIDGE_STATUS_OK || diagnostics != NULL || identifier_output.length != 8u ||
      memcmp(identifier_output.data, "person-1", 8u) != 0) return 13;
  if ({PACKAGE_NAME}_identifier_close(&identifier) != TYPE_BRIDGE_STATUS_OK || identifier != NULL) return 14;
  if ({PACKAGE_NAME}_identifier_close(&identifier) != TYPE_BRIDGE_STATUS_OK) return 15;
  if (type_bridge_schema_package_close(&package) != TYPE_BRIDGE_STATUS_OK || package != NULL) return 16;
  return 0;
}}
""".encode()
    cpp = f"""#include <type_traits>
#include <{PACKAGE_NAME}/{PACKAGE_NAME}.h>
static_assert(std::is_standard_layout_v<type_bridge_byte_view_t>);
void type_bridge_cpp_header_probe() {{ auto open = &{PACKAGE_NAME}_schema_package_open; (void)open; }}
""".encode()
    return cmake, main, cpp


def pkg_config_arguments(arguments: Sequence[str], *, env: Mapping[str, str]) -> list[str]:
    # Some pkg-config implementations shell-escape individual UTF-8 bytes.
    # Split the shell words before decoding each reconstructed argument.
    try:
        result = subprocess.run(
            ["pkg-config", *arguments],
            env=dict(env),
            cwd=ROOT,
            capture_output=True,
            check=True,
            timeout=120,
        )
    except (OSError, subprocess.SubprocessError) as error:
        raise ArtifactError(f"pkg-config failed: {error}") from error
    return [
        word.encode("utf-8", "surrogateescape").decode("utf-8")
        for word in shlex.split(result.stdout.decode("utf-8", "surrogateescape"))
    ]


def smoke(runtime_archive: Path, generated_archive: Path) -> dict[str, object]:
    runtime_manifest_value = validate_runtime(runtime_archive)
    generated_manifest_value = validate_generated(generated_archive)
    runtime_files = safe_archive_files(runtime_archive, RUNTIME_MEMBERS)
    generated_files = safe_archive_files(generated_archive, PACKAGE_MEMBERS)
    with tempfile.TemporaryDirectory(prefix="type-bridge-c-consumer-") as temporary:
        root = Path(temporary)
        runtime = root / "runtime prefix"
        generated = root / "generated prefix"
        runtime.mkdir()
        generated.mkdir()
        write_files(runtime_files, runtime)
        write_files(generated_files, generated)
        relocated_runtime = root / "relocated runtime ü"
        relocated_generated = root / "relocated generated ü"
        runtime.rename(relocated_runtime)
        generated.rename(relocated_generated)
        source = root / "consumer source"
        build = root / "consumer build"
        source.mkdir()
        cmake, main, cpp = cmake_consumer_source()
        (source / "CMakeLists.txt").write_bytes(cmake)
        (source / "main.c").write_bytes(main)
        (source / "header.cpp").write_bytes(cpp)
        environment = os.environ.copy()
        environment["LD_LIBRARY_PATH"] = str(relocated_runtime / "lib")
        run(
            [
                "cmake",
                "-S",
                str(source),
                "-B",
                str(build),
                f"-DTypeBridge_DIR={relocated_runtime / 'lib/cmake/TypeBridge'}",
                f"-D{PACKAGE_NAME}_DIR={relocated_generated / f'lib/cmake/{PACKAGE_NAME}'}",
            ],
            env=environment,
        )
        run(["cmake", "--build", str(build), "--parallel", "2"], env=environment)
        run([str(build / "consumer")], env=environment)

        probe_source = root / "runtime probe source"
        probe_source.mkdir()
        (probe_source / "CMakeLists.txt").write_text(
            "cmake_minimum_required(VERSION 3.20)\n"
            "project(type_bridge_runtime_probe LANGUAGES C)\n"
            f"find_package({PACKAGE_NAME} 1.0.0 EXACT CONFIG REQUIRED)\n",
            encoding="utf-8",
        )
        template = read_regular(RUNTIME_CONFIG_VERSION_TEMPLATE).decode("utf-8")
        for version, accepted in RUNTIME_VERSION_PROBES.items():
            fake_runtime = root / f"fake runtime {version}"
            fake_runtime.mkdir()
            sentinel = fake_runtime / "provider-io-sentinel"
            (fake_runtime / "TypeBridgeConfig.cmake").write_text(
                f'file(WRITE "{sentinel}" "loaded")\n'
                "add_library(TypeBridge::C INTERFACE IMPORTED)\n",
                encoding="utf-8",
            )
            (fake_runtime / "TypeBridgeConfigVersion.cmake").write_text(
                runtime_config_version(template, version), encoding="utf-8"
            )
            command = [
                "cmake",
                "-S",
                str(probe_source),
                "-B",
                str(root / f"runtime probe build {version}"),
                f"-DTypeBridge_DIR={fake_runtime}",
                f"-D{PACKAGE_NAME}_DIR={relocated_generated / f'lib/cmake/{PACKAGE_NAME}'}",
            ]
            if accepted:
                run(command, env=environment)
            else:
                require_command_failure(command, env=environment)
            if sentinel.exists() != accepted:
                raise ArtifactError(f"runtime {version} probe loaded the runtime package wrongly")

        pkg_environment = {
            **environment,
            "PKG_CONFIG_PATH": f"{relocated_generated / 'lib/pkgconfig'}:{relocated_runtime / 'lib/pkgconfig'}",
        }
        pkg_sources = pkg_config_arguments(
            ["--variable=generated_source", PACKAGE_NAME],
            env=pkg_environment,
        )
        if len(pkg_sources) != 1:
            raise ArtifactError("pkg-config generated source path is ambiguous")
        pkg_source = pkg_sources[0]
        flags = pkg_config_arguments(["--cflags", "--libs", PACKAGE_NAME], env=pkg_environment)
        pkg_executable = root / "pkg consumer"
        run(
            [
                "cc",
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-pedantic-errors",
                str(source / "main.c"),
                pkg_source,
                *flags,
                "-o",
                str(pkg_executable),
            ],
            env=pkg_environment,
        )
        run([str(pkg_executable)], env=pkg_environment)
        shutil.rmtree(relocated_runtime)
        shutil.rmtree(relocated_generated)
        if relocated_runtime.exists() or relocated_generated.exists():
            raise ArtifactError("artifact uninstall left package files behind")
    return {
        "cmake-c17-cpp17": True,
        "generated-artifact-id": generated_manifest_value["artifact-id"],
        "pkg-config-c17": True,
        "relocation": True,
        "runtime-version-probes": {
            version: "accepted" if accepted else "refused"
            for version, accepted in RUNTIME_VERSION_PROBES.items()
        },
        "runtime-artifact-id": runtime_manifest_value["artifact-id"],
        "uninstall": "clean",
    }


def parse_args(argv: Sequence[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    build_parser = commands.add_parser("build")
    build_parser.add_argument("--output", type=Path, required=True)
    runtime_parser = commands.add_parser("validate-runtime")
    runtime_parser.add_argument("archive", type=Path)
    generated_parser = commands.add_parser("validate-generated")
    generated_parser.add_argument("archive", type=Path)
    smoke_parser = commands.add_parser("smoke")
    smoke_parser.add_argument("runtime", type=Path)
    smoke_parser.add_argument("generated", type=Path)
    return parser.parse_args(argv)


def main(argv: Sequence[str] | None = None) -> int:
    arguments = parse_args(argv)
    try:
        if arguments.command == "build":
            result: object = build(arguments.output)
        elif arguments.command == "validate-runtime":
            result = validate_runtime(arguments.archive)
        elif arguments.command == "validate-generated":
            result = validate_generated(arguments.archive)
        else:
            result = smoke(arguments.runtime, arguments.generated)
    except (ArtifactError, shared.ArtifactError) as error:
        print(f"C package artifact rejected: {error}", file=os.sys.stderr)
        return 1
    print(canonical_json(result).decode("utf-8"), end="")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
