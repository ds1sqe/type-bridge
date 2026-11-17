"""Keep native resource ceilings distinct from sampling budgets and unknown failures."""

import json

from perf.harness.scaling import native_limit_failure
from perf.released.python.scaling import NodeWorkloadError


def test_explicit_allocation_limit_preserves_public_diagnostic():
    diagnostic = {
        "error_type": "MatchRequestError",
        "code": "projected_batch_preparation_allocation_limit",
        "path": [{"kind": "argument", "value": "bytes"}],
        "details": {"actual_bytes": 33_215_560, "maximum_bytes": 32_016_652},
    }
    result = native_limit_failure("warning\n" + json.dumps(diagnostic) + "\nTraceback")
    assert result == {"status": "native_allocation_limit_exceeded", "diagnostic": diagnostic}
    assert native_limit_failure(json.dumps({"code": "unexpected_failure"})) is None
    assert native_limit_failure("not JSON") is None
    for code in (None, [], {}):
        assert native_limit_failure(json.dumps({"code": code})) is None


def test_remote_plan_limit_preserves_public_diagnostic():
    diagnostic = {
        "error_type": "MatchRequestError",
        "code": "query_remote_plan_limit",
        "details": {},
    }
    assert native_limit_failure(json.dumps(diagnostic)) == {
        "status": "native_plan_limit_exceeded",
        "diagnostic": diagnostic,
    }


def test_processed_item_limit_preserves_public_count_and_source():
    diagnostic = {
        "code": "processed_item_limit",
        "path": [{"kind": "provider_evidence"}],
        "details": {"actual": "65537", "maximum": "65536", "source": "default"},
    }
    assert native_limit_failure(json.dumps(diagnostic)) == {
        "status": "native_item_limit_exceeded",
        "diagnostic": diagnostic,
    }


def test_node_workload_error_preserves_native_fields():
    source = dict(
        name="MatchRequestError",
        message="byte ceiling",
        code="projected_batch_preparation_allocation_limit",
        path=["limits", "bytes"],
        details={"maximum_bytes": 32_016_652},
    )
    error = NodeWorkloadError(source)
    assert str(error) == "byte ceiling"
    assert (error.sdk_error_type, error.code, error.path, error.details) == (
        source["name"],
        source["code"],
        source["path"],
        source["details"],
    )


def test_node_error_protocol_stays_responsive_for_cleanup(tmp_path):
    import shutil
    from pathlib import Path

    import pytest

    from perf.released.python.scaling import NodeClient

    if shutil.which("node") is None:
        pytest.skip("Node is required for the worker IPC check")
    models = tmp_path / "models"
    package = models / "node_modules/@type-bridge/node"
    package.mkdir(parents=True)
    (models / "dist").mkdir()
    (models / "package.json").write_text('{"type":"module"}')
    (package / "package.json").write_text('{"main":"index.cjs"}')
    (package / "index.cjs").write_text("exports.Database={connect(){return {close(){}}}};")
    (models / "dist/index.js").write_text(
        "export const ItemId={create:value=>({value})};"
        "export const Stock=ItemId,Price=ItemId;"
        "export const Item={create:value=>value,manager:()=>({insert(){"
        "const error=new Error('byte ceiling');error.name='MatchRequestError';"
        "error.code='projected_batch_preparation_allocation_limit';"
        "error.details={actual_bytes:33215560n};throw error;}})};"
    )
    config = tmp_path / "config.json"
    config.write_text(
        json.dumps(
            dict(
                nodeModels=str(models),
                axis="batch",
                op="insert_one",
                size=1,
                stored=0,
                width=3,
                mode="direct",
                version="head",
            )
        )
    )
    script = Path(__file__).resolve().parents[3] / "perf/released/node/scaling.mjs"
    client = NodeClient(script, config)
    try:
        assert client.request("ready") == {"ready": True}
        client.request("prepare", index=0)
        response = client.request("call", verify=True)
        assert response["error"]["code"] == "projected_batch_preparation_allocation_limit"
        assert response["error"]["details"]["actual_bytes"] == "33215560"
    finally:
        client.close()
    assert client.process.returncode == 0
