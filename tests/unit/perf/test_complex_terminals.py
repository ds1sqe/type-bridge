"""Use each released SDK's supported grouped terminal for the same reducer."""

from types import SimpleNamespace

import pytest

from perf.released.python.complex_scaling import grouped_count


def test_grouped_count_uses_each_release_s_grouped_terminal():
    calls = []
    count = object()

    def legacy_group_by(root, field):
        assert root == "person" and field == "identifier"
        return SimpleNamespace(aggregate=lambda value: calls.append(value) or "legacy")

    def group_by(field):
        assert field == "identifier"
        return SimpleNamespace(reduce=lambda value: calls.append(value) or "current")

    legacy_models = SimpleNamespace(aggregate=SimpleNamespace(count=lambda: count))
    models = SimpleNamespace(count=lambda root: count if root == "person" else None)
    legacy = SimpleNamespace(group_by=legacy_group_by)
    current = SimpleNamespace(group_by=group_by)
    assert grouped_count(legacy, "person", "identifier", legacy_models, legacy=True) == "legacy"
    assert grouped_count(current, "person", "identifier", models, legacy=False) == "current"
    assert calls == [count, count]


@pytest.mark.parametrize("keep,prefix", [(False, None), (True, "custom_perf_")])
def test_complex_cli_retains_only_requested_fixtures_and_passes_owned_controls(
    tmp_path, monkeypatch, keep, prefix
):
    import sys
    from pathlib import Path

    from perf.harness import complex_scaling

    captured, cleaned, closed = [], [], []
    monkeypatch.setattr(
        complex_scaling, "prepare", lambda *_: (Path(sys.executable), tmp_path / "models", "")
    )
    monkeypatch.setattr(
        complex_scaling,
        "Tap",
        lambda *_: SimpleNamespace(port=41726, close=lambda: closed.append(True)),
    )

    def measure(specs, *_args, **_kwargs):
        captured.extend(config for _, config, _ in specs)
        return []

    monkeypatch.setattr(complex_scaling.scaling, "measure_block", measure)
    monkeypatch.setattr(
        complex_scaling.scaling, "cleanup", lambda address, name: cleaned.append((address, name))
    )
    arguments = [
        "complex_scaling",
        "--cache-dir",
        str(tmp_path / "cache"),
        "--server",
        "3.14.0,127.0.0.1:1729,8000",
        "--out",
        str(tmp_path / "out"),
        "--sizes",
        "1",
        "--widths",
        "2",
        "--limits",
        "1",
        "--cpu-set",
        "7,8",
    ]
    if keep:
        arguments.append("--keep-databases")
    if prefix:
        arguments.extend(["--database-prefix", prefix])
    monkeypatch.setattr(sys, "argv", arguments)
    complex_scaling.main()
    assert len(captured) == 2
    assert all(config["cpu_set"] == "7,8" for config in captured)
    assert all(config["database"].startswith(prefix or "tb_perf_") for config in captured)
    assert cleaned == (
        [] if keep else [("127.0.0.1:1729", config["database"]) for config in captured]
    )
    assert closed == [True]
