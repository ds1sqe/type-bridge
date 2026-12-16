"""Offline checks of the scaling recorder and its raw replay wire decoder."""

import json
import os
import shutil
import struct
import sys
from pathlib import Path
from types import SimpleNamespace

import pytest

from perf.harness import scaling
from perf.harness.scaling import shape, slope, summary
from perf.harness.wire import Frames, Tap, entry, fields, queries
from perf.released.python.scaling import oracle_extras, oracle_tags, replace, without_proxy_guard


def test_wide_oracle_checks_each_scalar_without_attribute_joins():
    assert oracle_extras([{"key": "a", "attributes": {"extra-0": [11], "extra-1": 12}}], 5) == [
        {"key": "a", "extra_0": 11, "extra_1": 12}
    ]
    with pytest.raises(RuntimeError, match="one value"):
        oracle_extras([{"attributes": {"extra-0": [1, 2]}}], 4)
    with pytest.raises(KeyError):
        oracle_extras([{"attributes": {}}], 4)


def varint(value):
    encoded = bytearray()
    while value > 127:
        encoded.append((value & 127) | 128)
        value >>= 7
    return bytes(encoded) + bytes([value])


def test_multi_value_oracle_retains_every_attribute_value():
    values = list(range(150))
    documents = [{"key": "a", "attributes": {"tag": values[::-1]}}]
    normalized = oracle_extras(oracle_tags(documents), 3)
    assert normalized == [{"key": "a", "tags": sorted(values, key=json.dumps)}]
    assert oracle_tags([{"attributes": {"tag": 4}}])[0]["tags"] == [4]
    with pytest.raises(KeyError):
        oracle_tags([{"attributes": {}}])


def message(tag, payload):
    return varint((tag << 3) | 2) + varint(len(payload)) + payload


def request():
    cell = message(2, message(5, b"seed-0"))
    given = message(1, b"key") + message(2, message(1, cell))
    query = message(2, b"given $key: string; match $e has item-id == $key; select $e;") + message(
        3, given
    )
    query = message(1, b"\x08\x01\x10\x02") + query
    return message(1, message(1, b"request-id") + message(4, query))


def test_fragmented_http2_grpc_preserves_exact_query_and_rows():
    payload = request()
    grpc = b"\0" + len(payload).to_bytes(4, "big") + payload
    frames = bytearray(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n")
    for part in (grpc[:7], grpc[7:]):
        frames += len(part).to_bytes(3, "big") + b"\0\0" + (3).to_bytes(4, "big") + part
    captured = []
    decoder = Frames(captured.append)
    for byte in frames:
        decoder.feed(bytes([byte]))
    assert captured == queries(payload)
    assert captured[0]["variables"] == ["key"]
    assert captured[0]["rows"] == [["seed-0"]]
    assert captured[0]["options"] == {"include_instance_types": True, "prefetch_size": 2}


def test_given_scalar_values_and_unknown_types():
    assert entry(message(1, b"")) is None
    assert entry(message(2, b"\x08\x01")) is True
    assert entry(message(2, b"\x10\x03")) == -2
    assert entry(message(2, b"\x19" + struct.pack("<d", 1.25))) == 1.25
    with pytest.raises(ValueError, match="unsupported given scalar"):
        entry(message(2, message(6, b"")))
    with pytest.raises(ValueError, match="truncated"):
        fields(b"\x0a\x02a")


def test_nontransaction_rpc_does_not_capture_credentials():
    assert queries(message(1, b"admin")) == []


def test_replay_substitution_updates_iids_and_keys_without_mutating_template():
    template = [{"typeql": "match $x iid 0xaabb;", "rows": [["point-00001-0", 5, None]]}]
    changed = replace(template, {"0xaabb": "0xccdd", "point-00001-": "point-00002-"})
    assert changed[0]["typeql"] == "match $x iid 0xccdd;"
    assert changed[0]["rows"] == [["point-00002-0", 5, None]]
    assert template[0]["rows"][0][0] == "point-00001-0"
    assert replace("0xaa 0xbb", {"0xaa": "0xbb", "0xbb": "0xaa"}) == "0xbb 0xaa"


def test_summary_and_growth_require_three_points():
    assert summary([1, 2, 3])["median_ns"] == 2
    assert slope([(1, 10), (2, 20)]) is None
    assert slope([(1, 15), (10, 105), (100, 1005)]) == pytest.approx(10)
    with pytest.raises(ValueError):
        summary([])


def test_width_has_requested_ownership_count_and_single_key():
    text, schema = shape(20)
    assert len(schema["attributes"]) == 20
    assert len(schema["entities"]["item"]["owns"]) == 20
    assert text.count("@key") == 1


def test_peer_reset_is_normal_tap_shutdown():
    tap = Tap.__new__(Tap)
    tap.errors = []

    class ClosedSocket:
        def recv(self, _):
            raise ConnectionResetError("client disconnected")

        def shutdown(self, _):
            pass

        def close(self):
            pass

    tap.pipe(ClosedSocket(), ClosedSocket(), object())
    assert tap.errors == []


@pytest.mark.parametrize("drift", [False, True, "middle", "overload", "idle"])
def test_versions_alternate_and_ratios_use_adjacent_samples(monkeypatch, tmp_path, drift):
    calls = []

    class FakeWorker:
        def __init__(self, _python, config, directory, _tap, _budget):
            self.directory = directory
            directory.mkdir()
            self.stderr = SimpleNamespace(closed=True)
            self.report = {
                "config": config,
                "status": "working",
                "load_blocks": [],
                "equivalence": {"status": "equal", "sha256": "same-outcome"},
            }
            self.values = [1, 100, 100] if config["version"] == "2.3.3" else [2, 100, 1000]
            self.report["samples"] = self.values
            self.index = 0

        def advance(self):
            calls.append(self.report["config"]["version"])
            sample = {"sample": self.index, "elapsed_ns": self.values[self.index]}
            self.index += 1
            if self.index == 3:
                self.report["status"] = "ok"
            return sample

        def finish(self):
            return self.report

    monkeypatch.setattr(scaling, "Worker", FakeWorker)
    loads = iter([1, 1, 1, 1, 1, 2 if drift else 1])
    monkeypatch.setattr(scaling.os, "cpu_count", lambda: 4)
    if drift == "middle":
        loads = iter([1, 1, 1, 2, 1, 1])
    if drift == "overload":
        loads = iter([2] * 6)
        monkeypatch.setattr(scaling.os, "cpu_count", lambda: 1)
    if drift == "idle":
        loads = iter([17, 18, 18, 10, 10, 4])
        monkeypatch.setattr(scaling.os, "cpu_count", lambda: 144)
    monkeypatch.setattr(scaling.os, "getloadavg", lambda: (next(loads), 0, 0))
    reports = scaling.paired_point(
        [
            (Path("unused"), {"version": version}, tmp_path / version)
            for version in ("2.3.3", "head")
        ],
        Tap.__new__(Tap),
        300,
    )
    assert calls == ["2.3.3", "head"] * 3
    if drift == "overload":
        assert all(report["status"] == "host_overloaded_discarded" for report in reports)
        assert "paired_ratios" not in reports[1]
    elif drift and drift != "idle":
        assert all(report["status"] == "load_drift_discarded" for report in reports)
        assert "paired_ratios" not in reports[1]
    else:
        assert reports[1]["paired_ratios"]["samples"] == [2, 1, 10]
        assert reports[1]["paired_ratios"]["median"] == 2


def test_round_load_guard_checks_sample_peaks_and_absolute_gate():
    block = dict(load_before=18, load_after=4, cpu_count=144)
    assert scaling.load_quality([block], 72) == "ok"
    assert scaling.load_quality([{**block, "load_sample": 145}], 72) == "host_overloaded_discarded"
    assert scaling.load_quality([{**block, "load_sample": 60}], 72) == "load_drift_discarded"
    assert scaling.load_quality([{**block, "load_before": 73}], 72) == "load_gate_discarded"


def test_load_gate_waits_before_starting_block(monkeypatch):
    loads = iter([200, 150, 70])
    waits = []
    monkeypatch.setattr(scaling.os, "getloadavg", lambda: (next(loads), 0, 0))
    monkeypatch.setattr(scaling.time, "sleep", waits.append)
    scaling.wait_for_load(72)
    assert waits == [5, 5]


def test_large_query_sampling_policy_shares_slower_calibration():
    policy = dict(
        threshold_ns=10_000_000_000,
        samples=10,
        warmup=2,
        slow_samples=5,
        slow_warmup=1,
        label="budget exception",
    )
    assert scaling.sampling_policy(10_000_000_000, policy)["samples"] == 10
    slower = scaling.sampling_policy(10_000_000_001, policy)
    assert (slower["samples"], slower["warmup"]) == (5, 1)
    assert slower["label"] == "budget exception"


@pytest.mark.skipif(
    not hasattr(os, "sched_getaffinity") or shutil.which("taskset") is None,
    reason="scaling process pinning requires Linux taskset",
)
def test_budget_stops_worker_before_returning_to_next_version(tmp_path):
    script = tmp_path / "blocked.py"
    script.write_text("import time\ntime.sleep(60)\n")
    tap = Tap.__new__(Tap)
    tap.events, tap.errors = [], []
    worker = scaling.Worker(
        Path(sys.executable),
        {"worker": str(script), "cpu_set": ",".join(map(str, sorted(os.sched_getaffinity(0))))},
        tmp_path / "point",
        tap,
        0.05,
    )
    try:
        assert worker.report["status"] == "budget_exceeded"
        assert worker.process.poll() is not None
        assert worker.report["phase_seconds"]["setup"] > 0
        assert abs(sum(worker.report["phase_seconds"].values()) - worker.seconds) < 0.01
    finally:
        worker.finish()


@pytest.mark.skipif(
    not hasattr(os, "sched_getaffinity") or shutil.which("taskset") is None,
    reason="scaling process pinning requires Linux taskset",
)
def test_sdk_ceiling_stops_inflight_sample_before_point_budget(tmp_path):
    script = tmp_path / "blocked_sdk.py"
    script.write_text(
        'import time\nprint(\'{"phase":"sdk"}\', flush=True)\ninput()\n'
        "print('{\"sdk_started\":true}', flush=True)\ninput()\ntime.sleep(60)\n"
    )
    tap = Tap.__new__(Tap)
    tap.events, tap.errors = [], []
    worker = scaling.Worker(
        Path(sys.executable),
        {
            "worker": str(script),
            "cpu_set": ",".join(map(str, sorted(os.sched_getaffinity(0)))),
            "sample_ceiling_ns": 50_000_000,
        },
        tmp_path / "point",
        tap,
        5,
    )
    try:
        assert worker.report["status"] == "sample_ceiling_exceeded"
        assert worker.process.poll() is not None
        assert worker.seconds < 5
        assert worker.report["phase_seconds"]["sdk"] >= 0.04
        assert abs(sum(worker.report["phase_seconds"].values()) - worker.seconds) < 0.01
    finally:
        worker.finish()


def test_multi_value_and_role_schema_cardinality():
    _, values = shape(3, "values")
    assert values["entities"]["item"]["owns"]["tag"]["card"]["max"] == 150
    _, roles = shape(3, "roles")
    assert roles["plays"] == {"item": {"bundle": ["member"]}}
    assert roles["relations"]["bundle"]["relates"]["member"]["card"]["max"] == 150


def test_guard_control_retains_separate_final_hydration():
    guard = {
        "variables": ["ordinal", "iid", "key0"],
        "typeql": "match try { $actual1 isa item; }; try { $matched2 isa item; }; select $actual1, $matched2;",
    }
    gate = {
        "variables": ["key_guard_iid"],
        "typeql": "given $key_guard_iid: string; select $key_guard_iid;",
    }
    write = {"variables": ["stock"], "typeql": "match $x isa item; insert $x has stock == $stock;"}
    hydrate = {"variables": [], "typeql": 'match $x isa item; fetch {"attributes": {$x.*}};'}
    assert without_proxy_guard([guard, gate, write, hydrate]) == [write, hydrate]
    single = {
        "variables": ["in0"],
        "typeql": "given $in0: string; match $x has key $key_value1; $key_value1 != $in0; limit 1;",
    }
    assert without_proxy_guard([write, single, hydrate]) == [write, hydrate]


def test_render_keeps_sdk_and_transport_curves_separate():
    reports = []
    for sdk, mode, old, head in [
        ("python", "direct", 10, 20),
        ("node", "direct", 100, 50),
        ("python", "proxy", 1000, 1500),
    ]:
        for version, base in [("2.3.3", old), ("head", head)]:
            for size in [1, 2, 3]:
                reports.append(
                    {
                        "config": {
                            "typedb": "3.13.6",
                            "sdk": sdk,
                            "mode": mode,
                            "axis": "batch",
                            "op": "insert_many",
                            "version": version,
                            "size": size,
                        },
                        "status": "ok",
                        "sdk": {"median_ns": base * size, "p95_ns": base * size, "n": 30},
                        "raw_query": {"median_ns": size},
                        "statement_counts": [1],
                    }
                )
    rendered = scaling.render(reports)
    assert "| TypeDB | SDK | mode |" in rendered
    assert "Ratios python direct head/2.3.3: 1: 2.000x, 2: 2.000x, 3: 2.000x" in rendered
    assert "Ratios node direct head/2.3.3: 1: 0.500x, 2: 0.500x, 3: 0.500x" in rendered
    assert "Ratios python proxy head/2.3.3: 1: 1.500x, 2: 1.500x, 3: 1.500x" in rendered
    assert "python direct batch/insert_many head: 20.00 ns/unit" in rendered
    assert "node direct batch/insert_many head: 50.00 ns/unit" in rendered


def test_delete_intent_counts_prepared_targets_in_initial_table_size():
    bulk = scaling.intent("delete_many", 4096, 10000, "python", "head")
    assert bulk["baseline_rows"] == 10000 and bulk["initial_rows"] == 14096
    assert scaling.intent("delete", 1, 1000, "node", "head")["initial_rows"] == 1001
    assert scaling.intent("update_many", 4096, 10000, "python", "head")["initial_rows"] == 10000


def test_insert_oracle_reads_actual_scalar_values_from_attribute_map():
    from perf.released.python.scaling import oracle_base_fields

    rows = [{"key": "new", "attributes": {"stock": [99], "price": 6}}]
    assert oracle_extras(oracle_base_fields(rows), 3) == [{"key": "new", "stock": 99, "price": 6}]
    for bad in ([], [1, 2]):
        with pytest.raises(RuntimeError, match="one value"):
            oracle_base_fields([{"attributes": {"stock": bad, "price": 5}}])
    with pytest.raises(KeyError):
        oracle_base_fields([{"attributes": {"stock": 0}}])


def test_released_nested_failure_is_scoped_to_the_reproduced_sdk_error():
    config = dict(version="2.3.3", sdk="node", axis="nesting", op="nested", size=3)
    stderr = '{"error_type":"TypeError"}\nnative projected wire is missing member itemId\n'
    assert scaling.released_nested_failure(config, stderr) is not None
    for changed in (
        dict(version="head"),
        dict(sdk="python"),
        dict(axis="roles"),
        dict(op="filter"),
        dict(size=1),
    ):
        assert scaling.released_nested_failure(config | changed, stderr) is None
    assert scaling.released_nested_failure(config, stderr.replace("itemId", "price")) is None
    assert scaling.released_nested_failure(config, stderr.replace("TypeError", "Error")) is None


@pytest.mark.skipif(
    not hasattr(os, "sched_getaffinity") or shutil.which("taskset") is None,
    reason="scaling process pinning requires Linux taskset",
)
def test_completed_worker_shutdown_uses_remaining_point_budget(tmp_path, monkeypatch):
    script = tmp_path / "closing.py"
    script.write_text(
        'import time\nprint(\'{"result":{"samples":[1],"raw_query_samples":[1]}}\', '
        "flush=True)\ntime.sleep(0.04)\n"
    )
    waits = []
    original_wait = scaling.subprocess.Popen.wait

    def wait(process, timeout=None):
        waits.append(timeout)
        return original_wait(process, timeout=timeout)

    monkeypatch.setattr(scaling.subprocess.Popen, "wait", wait)
    tap = Tap.__new__(Tap)
    tap.events, tap.errors = [], []
    worker = scaling.Worker(
        Path(sys.executable),
        {"worker": str(script), "cpu_set": ",".join(map(str, sorted(os.sched_getaffinity(0))))},
        tmp_path / "point",
        tap,
        20,
    )
    try:
        assert worker.report["status"] == "ok"
        assert 10 < waits[0] <= 20
        assert worker.report["phase"] == "worker_shutdown"
        assert worker.report["phase_seconds"]["worker_shutdown"] >= 0.02
    finally:
        worker.finish()


def test_completed_result_does_not_bypass_shutdown_budget(tmp_path, monkeypatch):
    from io import StringIO

    clock = SimpleNamespace(now=0.0)
    waits = []

    class Process:
        pid = 12345
        returncode = None
        stdin = StringIO()
        stdout = StringIO('{"result":{"samples":[1],"raw_query_samples":[1]}}\n')

        def poll(self):
            return self.returncode

        def wait(self, timeout=None):
            waits.append(timeout)
            if self.returncode is None:
                assert timeout is not None
                assert timeout == 0.5
                clock.now += timeout
                raise scaling.subprocess.TimeoutExpired("worker", timeout)
            return self.returncode

    process = Process()
    selector = SimpleNamespace(
        register=lambda *_: None, select=lambda **_: [True], close=lambda: None
    )
    monkeypatch.setattr(scaling.subprocess, "Popen", lambda *_, **__: process)
    monkeypatch.setattr(scaling.selectors, "DefaultSelector", lambda: selector)
    monkeypatch.setattr(scaling, "time", SimpleNamespace(monotonic=lambda: clock.now))
    monkeypatch.setattr(scaling.os, "killpg", lambda *_: setattr(process, "returncode", -15))
    tap = Tap.__new__(Tap)
    tap.events, tap.errors = [], []
    worker = scaling.Worker(
        Path(sys.executable),
        {"cpu_set": "0"},
        tmp_path / "point",
        tap,
        0.5,
    )
    try:
        assert worker.report["status"] == "budget_exceeded"
        assert worker.report["phase"] == "worker_shutdown"
        assert worker.report["phase_seconds"]["worker_shutdown"] == 0.5
        assert worker.process.poll() == -15
        assert waits == [0.5, 5]
        assert worker.seconds == 0.5
    finally:
        worker.finish()


@pytest.mark.parametrize(
    "entry", [None, "family = 'legacy'", "import missing_benchmark_dependency"]
)
def test_comparison_package_uses_the_shipped_entry(tmp_path, entry):
    from unittest.mock import patch

    from perf.released.python import load_models

    (tmp_path / "__init__.py").write_text("family = 'root'")
    if entry:
        private = tmp_path / "_legacy"
        private.mkdir()
        (private / "__init__.py").write_text(entry)
    with patch.dict(sys.modules):
        if entry == "import missing_benchmark_dependency":
            with pytest.raises(ModuleNotFoundError, match="missing_benchmark_dependency"):
                load_models(tmp_path, "comparison_example", "2.3.3")
        else:
            assert load_models(tmp_path, "comparison_example", "2.3.3").family == (
                "legacy" if entry else "root"
            )
        if entry is None:
            with pytest.raises(ModuleNotFoundError, match="comparison_example._legacy"):
                load_models(tmp_path, "comparison_example", "head")


def test_explicit_benchmark_modules_ignore_foreign_generic_imports(tmp_path, monkeypatch):
    import sys
    from types import ModuleType

    from perf.released.python import load_module

    foreign = ModuleType("fixture")
    foreign.__dict__["answer"] = "foreign"
    monkeypatch.setitem(sys.modules, "fixture", foreign)
    source = tmp_path / "fixture.py"
    source.write_text("answer = 'selected'\n")
    before = list(sys.path)
    module = load_module(source)
    assert module.answer == "selected"
    assert sys.modules["fixture"] is foreign
    assert sys.path == before
    assert load_module(source) is module


@pytest.mark.parametrize("tool", ["scaling", "complex_scaling"])
def test_scaling_prefix_refuses_non_ascii_before_any_work(tool, tmp_path, monkeypatch):
    import importlib
    import sys

    main = importlib.import_module(f"perf.harness.{tool}").main
    monkeypatch.setattr(
        sys,
        "argv",
        [
            tool,
            "--out",
            str(tmp_path / "out"),
            "--cache-dir",
            str(tmp_path / "cache"),
            "--database-prefix",
            "café_",
        ],
    )
    with pytest.raises(SystemExit) as error:
        main()
    assert error.value.code == 2
    assert not (tmp_path / "out").exists()
