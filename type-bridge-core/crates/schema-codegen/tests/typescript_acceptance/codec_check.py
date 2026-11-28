"""Provider-free acceptance for Node's generated Serialization codec."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[5]
CORE = ROOT / "type-bridge-core"
NODE_PACKAGE = CORE / "crates/node"
PRODUCER = CORE / "crates/schema-codegen/tests/typescript_acceptance/sdk_serialization_codec.mjs"


def native_artifact() -> Path:
    if selected := os.environ.get("TYPE_BRIDGE_NODE_NATIVE_PATH"):
        return Path(selected)
    artifacts = list(NODE_PACKAGE.glob("type_bridge_node.*.node"))
    if len(artifacts) != 1:
        raise AssertionError("build exactly one Node native addon before codec acceptance")
    return artifacts[0]


def install_runtime(stage: Path) -> None:
    destination = stage / "node_modules/@type-bridge/node"
    destination.mkdir(parents=True)
    shutil.copy2(NODE_PACKAGE / "package.json", destination / "package.json")
    shutil.copytree(NODE_PACKAGE / "dist", destination / "dist")
    artifact = native_artifact()
    if not artifact.is_file():
        raise AssertionError("build the Node native addon before Serialization acceptance")
    shutil.copy2(artifact, destination / "type_bridge_node.node")


def run_producer(stage: Path, output: Path, operational: Path) -> None:
    environment = os.environ.copy()
    environment["TYPE_BRIDGE_GENERATED_NODE_PACKAGE"] = str(
        stage / "generated_ordered/dist/legacy.js"
    )
    environment["TYPE_BRIDGE_GENERATED_NODE_FOREIGN_PACKAGE"] = str(
        stage / "generated_ordered_foreign/dist/legacy.js"
    )
    environment["TYPE_BRIDGE_SDK_SERIALIZATION_CORPUS"] = str(output)
    environment["TYPE_BRIDGE_SDK_SERIALIZATION_OPERATIONAL_EVIDENCE"] = str(operational)
    subprocess.run(["node", str(PRODUCER)], cwd=ROOT, env=environment, check=True)


def check(tmp_path: Path) -> None:
    stage = tmp_path / "generated"
    # The serialization ordered fixtures exist only for the frozen sdk profile.
    fixture_environment = os.environ.copy()
    fixture_environment["TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE"] = "typedb-3.13.6/v1"
    subprocess.run(
        [
            str(ROOT / "scripts/ci/prepare_generated_live_fixture.sh"),
            "node",
            str(stage),
        ],
        cwd=ROOT,
        env=fixture_environment,
        check=True,
    )
    install_runtime(stage)
    first = Path(
        os.environ.get(
            "TYPE_BRIDGE_SDK_SERIALIZATION_NODE_CORPUS",
            tmp_path / "node-serialization-corpus.json",
        )
    )
    repeated = tmp_path / "node-serialization-corpus-repeat.json"
    operational = Path(
        os.environ.get(
            "TYPE_BRIDGE_SDK_SERIALIZATION_NODE_OPERATIONAL_EVIDENCE",
            tmp_path / "node-serialization-operational.json",
        )
    )
    repeated_operational = tmp_path / "node-serialization-operational-repeat.json"
    run_producer(stage, first, operational)
    run_producer(stage, repeated, repeated_operational)
    assert first.read_bytes() == repeated.read_bytes()
    assert operational.read_bytes() == repeated_operational.read_bytes()
    corpus = json.loads(first.read_bytes())
    assert corpus["format"] == "typebridge.sdk-serialization-provider-free-corpus/v1"
    assert corpus["binding"] == "node"
    assert len(corpus["record_b64"]) == 9
    assert corpus["archive_b64"]
    evidence = json.loads(operational.read_bytes())
    assert evidence["format"] == "typebridge.sdk-serialization-operational-evidence/v1"
    assert evidence["binding"] == "node"
    assert evidence["diagnostic"] == {
        "category": "invalid_input",
        "code": "projected_record_schema_mismatch",
        "path": ["declared_schema_identity"],
        "payload_absent": True,
    }
    assert evidence["lifecycle"]["sibling_usable"] is True


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="type-bridge-node-codec-") as directory:
        check(Path(directory))
    print("Node canonical codec acceptance passed")
