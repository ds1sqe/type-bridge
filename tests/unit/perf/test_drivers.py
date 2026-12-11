"""The SDK pipeline drivers measure the Rust driver's pipelines and schema.

The drivers themselves run against a live TypeDB (see perf.yml's
``pipeline`` job); these checks keep them aligned with the Rust driver and
check the shared schema and seed sizes.
"""

from __future__ import annotations

import inspect
import re
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock

import pytest

from perf.drivers import workspace
from perf.drivers.python import pipelines as python_driver
from perf.harness import binding
from type_bridge.plan import PlanBuilder

ROOT = Path(__file__).resolve().parents[3]
RUST_DRIVER = ROOT / "type-bridge-core/crates/perf/src/bin/pipelines.rs"
PURCHASE_PLAN = ROOT / "type-bridge-core/crates/rust/tests/support/purchase_plan.rs"
NODE_DRIVER = ROOT / "perf/drivers/node/pipelines.cjs"
C_DRIVER = ROOT / "perf/drivers/c/pipelines.c"


def test_drop_deletes_the_pair_through_the_generated_package(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path
) -> None:
    # A bare connection refuses to delete a database with a journal; the
    # generated package's connection deletes both.
    db = Mock()
    models = SimpleNamespace(DirectConnectionPolicy=lambda *policy: policy, connect=Mock())
    models.connect.return_value = db
    loaded: list[Path] = []
    monkeypatch.setattr(workspace, "load_module", lambda path: loaded.append(path) or models)

    workspace.Workspace(tmp_path, Path("cli"), "localhost:1729", 8000).drop(
        "purchase", "admin", "password"
    )

    assert loaded == [tmp_path / "generated/perf_models"]
    models.connect.assert_called_once_with(
        ("localhost:1729", "purchase", "admin", "password", 8000)
    )
    db.delete_database.assert_called_once_with()
    db.close.assert_called_once_with()


def test_the_python_driver_calls_only_current_plan_builder_methods() -> None:
    # The driver only runs in the Perf workflow, so a renamed builder method
    # would otherwise surface there first.
    used = set(re.findall(r"\bplan\.(\w+)\(", inspect.getsource(python_driver)))
    assert {"where", "let", "build"} <= used
    assert [name for name in sorted(used) if not hasattr(PlanBuilder, name)] == []


def _rust_pipelines() -> dict[str, str]:
    source = RUST_DRIVER.read_text(encoding="utf-8")
    start = source.index("const PIPELINES")
    table = source[start : source.index("];", start)]
    return dict(re.findall(r'\("([a-z0-9_]+)", ([A-Z0-9_]+)\)', table))


def test_the_workspace_schema_is_the_rust_purchase_source() -> None:
    source = PURCHASE_PLAN.read_text(encoding="utf-8")
    rust = re.search(r'pub const SOURCE: &str = "(.*?)";\n', source, re.S)
    assert rust is not None
    shipped = (workspace.SCHEMA / "fragments/purchase.yaml").read_text(encoding="utf-8")
    expected = rust.group(1).replace("item-id: {}", "item-id: { key: true }")
    assert shipped == expected.replace("account-id: {}", "account-id: { key: true }")
    assert f'pub const SCOPE: &str = "{workspace.SCOPE}";' in source
    assert f'pub const PROFILE: &str = "{workspace.PROFILE}";' in source


def test_the_sdk_drivers_run_the_rust_data_pipelines_in_order() -> None:
    rust = _rust_pipelines()
    # Migration apply is a CLI operation; no other SDK has an entry for it.
    data = [name for name in rust if name != "migration_apply"]
    assert list(python_driver.PIPELINES) == data
    assert python_driver.PIPELINES["batch_given_rows_1k"] == python_driver.BATCH_ROWS
    source = NODE_DRIVER.read_text(encoding="utf-8")
    start = source.index("const PIPELINES = [")
    node = re.findall(r'\["([a-z0-9_]+)", ', source[start : source.index("];", start)])
    assert node == data
    source = C_DRIVER.read_text(encoding="utf-8")
    start = source.index("PIPELINES[] = {")
    c = re.findall(r'\{"([a-z0-9_]+)", ([A-Z0-9_]+|1)\}', source[start : source.index("};", start)])
    assert [name for name, _ in c] == data
    assert dict(c)["batch_given_rows_1k"] == "BATCH_ROWS"


def test_the_c_driver_declares_the_private_recorder_itself() -> None:
    source = C_DRIVER.read_text(encoding="utf-8")
    assert "size_t tb_perf_stages_json(char *buffer, size_t capacity);" in source
    assert "#include <tb_perf/models.h>" in source
    assert "  c:\n    output: generated/c\n" in workspace.MANIFEST


def test_the_drivers_keep_the_rust_seed_sizes() -> None:
    source = RUST_DRIVER.read_text(encoding="utf-8")
    node = NODE_DRIVER.read_text(encoding="utf-8")
    c_driver = C_DRIVER.read_text(encoding="utf-8")
    for name in ("SEEDED_ITEMS", "FILTER_STOCK", "BATCH_ROWS", "MIXED_BATCH_ROWS", "DOCTORS"):
        found = re.search(rf"const {name}: \w+ = ([0-9_]+);", source)
        assert found is not None, name
        value = int(found.group(1).replace("_", ""))
        assert getattr(python_driver, name) == value, name
        assert f"const {name} = {value};" in node, name
        assert f"#define {name} {value}\n" in c_driver, name


def test_every_driver_times_the_harness_binding_ops_in_order() -> None:
    expected = list(binding.OPS)
    rust = RUST_DRIVER.read_text(encoding="utf-8")
    found = re.search(r"const BINDING_OPS: \[&str; \d+\] = \[([^\]]*)\];", rust)
    assert found is not None
    assert re.findall(r'"([a-z0-9_]+)"', found.group(1)) == expected
    assert list(python_driver.BINDING_OPS) == expected
    node = NODE_DRIVER.read_text(encoding="utf-8")
    found = re.search(r"const BINDING_OPS = \[([^\]]*)\];", node)
    assert found is not None
    assert re.findall(r'"([a-z0-9_]+)"', found.group(1)) == expected
    c = C_DRIVER.read_text(encoding="utf-8")
    found = re.search(r"BINDING_OPS\[\] = \{([^}]*)\};", c)
    assert found is not None
    assert re.findall(r'"([a-z0-9_]+)"', found.group(1)) == expected
