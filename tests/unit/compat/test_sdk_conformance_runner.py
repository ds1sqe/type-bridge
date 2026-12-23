"""SDK producer orchestration, cleanup, and publication contracts."""

from __future__ import annotations

import importlib.util
import json
import os
import signal
import subprocess
import sys
from pathlib import Path
from typing import Any

import pytest

ROOT = Path(__file__).resolve().parents[3]
CI = ROOT / "scripts/ci"
sys.path.insert(0, str(CI))
SPEC = importlib.util.spec_from_file_location(
    "sdk_conformance_runner", CI / "run_sdk_conformance.py"
)
assert SPEC is not None and SPEC.loader is not None
RUNNER = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = RUNNER
SPEC.loader.exec_module(RUNNER)


def capture(monkeypatch: pytest.MonkeyPatch) -> list[list[str]]:
    commands: list[list[str]] = []
    monkeypatch.setattr(RUNNER, "run", lambda command, **_kwargs: commands.append(command))
    return commands


def test_run_inherits_stderr_when_capturing_stdout(capfd: pytest.CaptureFixture[str]) -> None:
    child = "import os, sys; print(os.fstat(2).st_ino); print('progress', file=sys.stderr)"
    assert RUNNER.run([sys.executable, "-c", child], capture=True) == str(os.fstat(2).st_ino)
    assert capfd.readouterr().err == "progress\n"


def test_run_can_capture_a_scenario_failure(capsys: pytest.CaptureFixture[str]) -> None:
    child = "import sys; print('attempt', file=sys.stderr); sys.exit('internal_failure')"
    with pytest.raises(RUNNER.RunnerError, match="^internal_failure$"):
        RUNNER.run([sys.executable, "-c", child], capture=True, capture_stderr=True)
    assert capsys.readouterr().err == "attempt\ninternal_failure\n"


def test_fragment_ledger_covers_each_binding_and_exact_validator(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    commands: list[list[str]] = []
    environments: list[dict[str, str]] = []

    def record(command: list[str], **kwargs: Any) -> None:
        commands.append(command)
        environments.append(kwargs["env"])

    monkeypatch.setattr(RUNNER, "run", record)
    RUNNER.query_proofs(tmp_path, {}, "0" * 64)
    emitters = [env for env in environments if "TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENT" in env]
    assert len(emitters) == 6
    assert all(env["TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE"] == "0" * 64 for env in emitters)
    validators = [command for command in commands if "scripts/ci/proof_fragments.py" in command]
    assert len(validators) == 4
    assert all(command[command.index("--suite") + 1] == "queries" for command in validators)
    assert [
        "uv",
        "run",
        "python",
        "type-bridge-core/crates/schema-codegen/tests/acceptance/check.py",
    ] in commands
    for marker in (
        "python_direct_cancellation_fragment_is_measured_from_owned_execution",
        "node_direct_cancellation_fragment_is_measured_from_owned_execution",
        "sdk_queries_rust_deterministic_proof_fragment",
        "sdk_queries_c_deterministic_proof_fragment",
    ):
        command = next(command for command in commands if any(marker in item for item in command))
        assert "--locked" in command and command[-2:] == ["--", "--exact"]


def test_comparator_ledger_uses_four_queries_reports(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    commands: list[list[str]] = []
    monkeypatch.setattr(RUNNER, "run", lambda command, **_kwargs: commands.append(command))
    RUNNER.compare_queries(tmp_path, {})
    assert len(commands) == 1
    assert len(commands[0]) == 2 + len(RUNNER.BINDINGS)


def test_phase_report_ledger_uses_both_validated_fan_ins(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    commands = capture(monkeypatch)
    RUNNER.model_projections(
        tmp_path,
        {"TYPEDB_ADDRESS": "127.0.0.1:1729", "TYPEDB_HTTP_PORT": "8000"},
    )
    assert len(commands) == 2
    for marker in (
        "run_projected_parity.py",
        "projected",
    ):
        assert (
            sum(
                any(item == marker or item.endswith(marker) for item in command)
                for command in commands
            )
            == 1
        )


def test_assembly_runs_four_compositors_four_assemblers_and_one_fan_in(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    commands = capture(monkeypatch)
    (tmp_path / "fragments").mkdir()
    RUNNER.assemble_models(tmp_path, {}, "0" * 64)
    assert len(commands) == 5
    assert sum(any("sdk_models_assemble" in item for item in command) for command in commands) == 4
    assert any("sdk_models_compare" in item for item in commands[-1])


def test_cleanup_evidence_is_exact_and_non_inferential(tmp_path: Path) -> None:
    path = tmp_path / "cleanup.json"
    RUNNER.write_cleanup(path, "node")
    assert json.loads(path.read_bytes()) == {
        "binding": "node",
        "format": "typebridge.sdk-serialization-cleanup-evidence/v1",
        "managed_database_absent": True,
        "partial_output_absent": True,
        "temporary_evidence_absent": True,
    }
    assert path.read_bytes() == RUNNER.codec_contract.canonical_json_bytes(
        json.loads(path.read_bytes())
    )


def test_live_database_names_can_use_the_assigned_lane_prefix() -> None:
    assert RUNNER.database_name({}, "queries", "node").startswith("type_bridge_queries_node_")
    for suite in ("queries", "models", "serialization"):
        for binding in RUNNER.BINDINGS:
            assert RUNNER.database_name(
                {"TB_SDK_DATABASE_PREFIX": "runner_test_"}, suite, binding
            ).startswith(f"runner_test_{suite}_{binding}_")


def test_serialization_producers_name_their_databases_from_the_prefix(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    environments: list[dict[str, str]] = []
    monkeypatch.setattr(
        RUNNER, "run", lambda _command, **kwargs: environments.append(kwargs.get("env", {}))
    )
    monkeypatch.setattr(RUNNER, "node_live", lambda _pattern, env: environments.append(env))
    RUNNER.codec_live(
        tmp_path,
        {
            "TB_SDK_DATABASE_PREFIX": "lane_x",
            RUNNER.profile_matrix.SEMANTIC_PROFILE_ENV: "typedb-3.13.6/v1",
            "TYPEDB_VERSION": "3.16.0-rc1",
        },
    )
    names = {
        name: value
        for environment in environments
        for name, value in environment.items()
        if name.endswith("_DATABASE")
    }
    assert sorted(names) == [
        "TYPEDB_DATABASE",
        "TYPE_BRIDGE_C_PROJECTION_INTG_DATABASE",
        "TYPE_BRIDGE_NODE_INTG_DATABASE",
        "TYPE_BRIDGE_RUST_PROJECTION_INTG_DATABASE",
    ]
    assert all(value.startswith("lane_x_serialization_") for value in names.values())


def test_database_prefix_option_names_every_database(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.delenv("TB_SDK_DATABASE_PREFIX", raising=False)
    monkeypatch.delenv("TB_SDK_WRITES_DATABASE_PREFIX", raising=False)
    seen: list[dict[str, str]] = []

    def writes(directory: Path, environment: dict[str, str], *, live: bool) -> dict[str, Path]:
        seen.append(environment)
        (directory / "comparison.json").write_text("{}\n")
        return {"comparison.json": directory / "comparison.json"}

    monkeypatch.setattr(RUNNER, "writes", writes)
    argv = ["writes", "--offline", "--semantic-profile", "typedb-3.13.6/v1"]
    output = tmp_path / "published"
    assert RUNNER.main([*argv, "--database-prefix", "lane_x_", "--output", str(output)]) == 0
    assert seen[0]["TB_SDK_DATABASE_PREFIX"] == "lane_x"
    assert seen[0]["TB_SDK_WRITES_DATABASE_PREFIX"] == "lane_x_writes"
    # A prefix that cannot name a database fails before any work starts.
    refused = tmp_path / "refused"
    assert RUNNER.main([*argv, "--database-prefix", "lane-x", "--output", str(refused)]) == 1
    assert len(seen) == 1 and not refused.exists()


def test_assembly_runs_each_real_composer_and_one_fan_in(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    commands: list[list[str]] = []
    monkeypatch.setattr(
        RUNNER,
        "run",
        lambda command, **_kwargs: commands.append(command),
    )
    RUNNER.assemble_codec(tmp_path / "evidence", tmp_path / "reports", {})
    assert len(commands) == 5
    assert (
        sum(
            any(item.endswith("sdk_serialization_assemble.py") for item in command)
            for command in commands
        )
        == 4
    )
    assert (
        sum(
            any(item.endswith("sdk_serialization_assemble.py") for item in command)
            for command in commands
        )
        == 4
    )
    assert any(item.endswith("sdk_serialization_compare.py") for item in commands[-1])


def test_provider_free_fan_in_names_each_binding(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    commands: list[list[str]] = []
    monkeypatch.setattr(
        RUNNER,
        "run",
        lambda command, **_kwargs: commands.append(command),
    )
    RUNNER.codec_offline(tmp_path, {})
    fan_in = [
        command
        for command in commands
        if any(
            Path(item).name in {"sdk_serialization_corpora.py", "sdk_serialization_operational.py"}
            for item in command
        )
    ]
    assert len(fan_in) == 2
    for command in fan_in:
        for binding in RUNNER.BINDINGS:
            assert command.count(f"--{binding}") == 1


def _reports(root: Path) -> None:
    for binding in RUNNER.BINDINGS:
        for version in RUNNER.conformance.predecessor_suites(binding):
            path = root / version / f"{binding}.json"
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("{}", encoding="utf-8")


def test_historical_inventory_does_not_invent_c_v1(tmp_path: Path) -> None:
    _reports(tmp_path)
    assert [version for version, _ in RUNNER.predecessor_paths(tmp_path, "rust")] == [
        "queries",
        "models",
        "administration",
        "serialization",
    ]
    assert [version for version, _ in RUNNER.predecessor_paths(tmp_path, "c")] == [
        "queries",
        "models",
        "administration",
        "serialization",
    ]
    assert not (tmp_path / "v1/c.json").exists()


def test_missing_real_predecessor_fails_closed(tmp_path: Path) -> None:
    _reports(tmp_path)
    (tmp_path / "administration/c.json").unlink()
    with pytest.raises(RUNNER.RunnerError, match="administration c report"):
        RUNNER.predecessor_paths(tmp_path, "c")


def test_c_consumer_is_bound_only_to_query_artifacts() -> None:
    query = {
        "artifacts": {
            "cli": {"artifact-id": f"sha256:{'1' * 64}"},
            "generated-package": {"sha256": "2" * 64},
        }
    }
    report = RUNNER.c_surface_consumer(query, source_commit="3" * 40)
    assert report["surface-sha256"] == "2" * 64
    assert report["cli-artifact-id"] == f"sha256:{'1' * 64}"
    assert report["runtime-provenance"] == "artifact-c-runtime"
    assert report["publication-authority"] is False


@pytest.mark.parametrize(
    ("suite", "stages"),
    [
        ("queries", ("query_proofs", "query_live", "compare_queries")),
        (
            "models",
            (
                "model_projections",
                "model_artifacts",
                "model_proofs",
                "model_live",
                "assemble_models",
            ),
        ),
        ("administration", ("administration",)),
        ("serialization", ("codec_offline", "codec_live", "assemble_codec")),
        ("artifacts", ("artifact_reports",)),
    ],
)
@pytest.mark.parametrize("fail", [False, True])
@pytest.mark.parametrize("record_candidates", [False, True])
def test_suite_runs_in_order_and_publishes_only_validated_reports(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    suite: str,
    stages: tuple[str, ...],
    fail: bool,
    record_candidates: bool,
) -> None:
    record_candidates = record_candidates and suite in {"queries", "models"}
    calls: list[str] = []
    scratch: list[Path] = []
    names = [f"{binding}.json" for binding in RUNNER.BINDINGS]
    published_names = names[:]
    if suite in {"queries", "models"}:
        published_names += [f"plans/{name}" for name in names] + ["plans/summary.json"]
    monkeypatch.setattr(RUNNER, "run", lambda *_args, **_kwargs: "")
    monkeypatch.setattr(RUNNER.plan_parity, "compare_twins", lambda *_args, **_kwargs: {})
    monkeypatch.setattr(
        RUNNER.plan_parity, "agreed_plan_stacks", lambda *_args, **_kwargs: {"terminals.one": []}
    )
    candidate_name = "plan-candidates/typedb-3.13.6_v1/terminals.one.json"
    if record_candidates:
        published_names.append(candidate_name)

    def stage(name: str) -> Any:
        def produce(directory: Path, *_args: Any) -> tuple[Path, ...]:
            calls.append(name)
            scratch.append(directory)
            if name != stages[-1]:
                return ()
            paths = []
            for filename in names:
                path = (
                    directory / "reports" / filename
                    if suite in ("queries", "serialization")
                    else directory / filename
                )
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(filename.encode())
                paths.append(path)
            if fail:
                raise RUNNER.RunnerError("validation failed")
            if suite in {"queries", "models"}:
                (directory / "plans").mkdir()
                for filename in names:
                    (directory / "plans" / filename).write_bytes(f"plans/{filename}".encode())
            return tuple(paths)

        return produce

    for name in stages:
        monkeypatch.setattr(RUNNER, name, stage(name))
    output = tmp_path / "published"
    argv = [suite, "--output", str(output)]
    if record_candidates:
        argv.append("--record-plan-candidates")
    if suite == "artifacts":
        argv += [
            item
            for name in (
                "predecessors",
                "acceptance",
                "provider",
                "live",
                "cli",
                "runtime",
                "generated",
            )
            for item in (f"--{name}", str(tmp_path / name))
        ]
    assert RUNNER.main(argv) == int(fail)
    assert calls == list(stages)
    assert all(not path.exists() for path in scratch)
    assert output.exists() is not fail
    if not fail:
        assert sorted(
            path.relative_to(output).as_posix() for path in output.rglob("*.json")
        ) == sorted(published_names)
        for name in published_names:
            if name == "plans/summary.json":
                expected = (
                    {
                        "bindings": list(RUNNER.BINDINGS),
                        "calls": 1,
                        "semantic_profile": "typedb-3.13.6/v1",
                        "committed_twins_checked": False,
                    }
                    if record_candidates
                    else {}
                )
                assert json.loads((output / name).read_bytes()) == expected
                continue
            if name == candidate_name:
                assert (output / name).read_bytes() == b"[]\n"
                continue
            assert (output / name).read_bytes() == name.encode()


def test_candidate_disagreement_publishes_nothing(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(RUNNER, "run", lambda *_args, **_kwargs: "")
    for name in ("model_projections", "model_artifacts", "model_proofs", "model_live"):
        monkeypatch.setattr(RUNNER, name, lambda *_args: None)
    monkeypatch.setattr(
        RUNNER,
        "assemble_models",
        lambda *_args: tuple(tmp_path / f"{binding}.json" for binding in RUNNER.BINDINGS),
    )

    def disagree(*_args: Any) -> None:
        raise RUNNER.plan_parity.ContractError("plan_binding_drift", "different actual stacks")

    monkeypatch.setattr(RUNNER.plan_parity, "agreed_plan_stacks", disagree)
    output = tmp_path / "published"
    assert RUNNER.main(["models", "--record-plan-candidates", "--output", str(output)]) == 1
    assert not output.exists()


def test_inherited_acceptance_target_fails_before_execution(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setenv("ACCEPTANCE_TARGET_DIR", str(tmp_path / "target"))
    monkeypatch.setattr(RUNNER, "execute", lambda *_args: pytest.fail("must not execute"))
    assert RUNNER.main(["models", "--output", str(tmp_path / "reports")]) == 1
    assert "set CARGO_TARGET_DIR instead" in capsys.readouterr().err


@pytest.mark.parametrize(
    "argv",
    [["artifacts"], ["queries", "--cli", "unused"], ["writes", "--record-plan-candidates"]],
)
def test_invalid_artifact_arguments_fail_before_execution(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, argv: list[str]
) -> None:
    monkeypatch.setattr(RUNNER, "execute", lambda *_args: pytest.fail("must not execute"))
    with pytest.raises(SystemExit) as error:
        RUNNER.main([*argv, "--output", str(tmp_path / "reports")])
    assert error.value.code == 2


@pytest.mark.parametrize("failure", [None, "producer", "termination"])
def test_administration_owns_provider_and_always_cleans_up(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, failure: str | None
) -> None:
    commands: list[list[str]] = []
    previous = signal.getsignal(signal.SIGTERM)

    def run(command: list[str], **kwargs: Any) -> str:
        commands.append(command)
        if "up" in command:
            assert kwargs["env"]["TYPEDB_IMAGE"] == "typedb/typedb:3.16.0-rc1"
            assert kwargs["env"]["TYPEDB_PORT"] == "0"
            assert kwargs["env"]["TYPEDB_HTTP_PORT"] == "0"
        if command[0] == "cargo":
            assert kwargs["env"]["TYPEDB_ADDRESS"] == "127.0.0.1:5010"
            assert kwargs["env"]["TYPEDB_HTTP_PORT"] == "5020"
            if failure == "producer":
                raise RUNNER.RunnerError("producer failed")
            if failure == "termination":
                handler = signal.getsignal(signal.SIGTERM)
                assert callable(handler)
                handler(signal.SIGTERM, None)
            binding = command[command.index("--test") + 1].split("_")[2]
            (tmp_path / f"{binding}-administration-report.json").write_text("{}")
        return "{}"

    monkeypatch.setattr(RUNNER, "run", run)
    monkeypatch.setattr(
        RUNNER, "published_port", lambda _project, port: "5010" if port == "1729" else "5020"
    )
    monkeypatch.setattr(
        RUNNER.subprocess, "run", lambda command, **_kwargs: commands.append(command)
    )
    if failure:
        with pytest.raises(RUNNER.RunnerError, match="administration acceptance failed"):
            RUNNER.administration(tmp_path, {})
    else:
        reports = RUNNER.administration(tmp_path, {})
        assert len(reports) == 4 and all(path.is_file() for path in reports)
        assert [
            command[command.index("--test") + 1] for command in commands if command[0] == "cargo"
        ] == [f"sdk_administration_{binding}_live" for binding in RUNNER.BINDINGS]
        assert any(item.endswith("sdk_administration_compare.py") for item in commands[-2])
    assert commands[-1][-3:] == ["down", "-v", "--remove-orphans"]
    assert commands[0][:6] == commands[-1][:6]
    assert signal.getsignal(signal.SIGTERM) == previous


def test_subprocess_error_is_not_accepted(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(
        RUNNER.subprocess,
        "run",
        lambda *_args, **_kwargs: subprocess.CompletedProcess(["producer"], 23),
    )
    with pytest.raises(RUNNER.RunnerError, match="exit 23"):
        RUNNER.run(["producer"], env={})


def test_full_c_uses_suite_directories_for_every_binding(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    full_c = importlib.import_module("run_full_c_artifact")

    calls: list[tuple[str, ...]] = []
    output = tmp_path / "full-c"

    def run(*arguments: str) -> None:
        calls.append(arguments)

    monkeypatch.setattr(full_c, "run", run)
    monkeypatch.setattr(
        sys, "argv", ["full-c", "--inputs", str(tmp_path / "inputs"), "--output", str(output)]
    )
    full_c.main()
    assert [call[:2] for call in calls] == [
        ("run_sdk_conformance.py", suite) for suite in RUNNER.SUITES
    ]
    assert [Path(call[call.index("--output") + 1]).name for call in calls] == list(RUNNER.SUITES)
    assert calls[-1][calls[-1].index("--predecessors") + 1] == str(output)


@pytest.mark.parametrize(
    ("function", "python_test", "node_pattern", "c_test"),
    [
        (
            "query_live",
            "test_sdk_queries_journey_live",
            "the queries journey reads its records with step statements",
            "live_c17_generated_person_and_membership_crud_round_trips_on_profile_server",
        ),
        (
            "model_live",
            "test_sdk_models_data_model_runtime_live",
            "node.sdk_models_data_model_runtime_live",
            "sdk_models_data_model_runtime_live",
        ),
        (
            "codec_live",
            "test_sdk_serialization_live",
            "node.sdk_serialization_live",
            "live_c17_generated_person_and_membership_crud_round_trips_on_profile_server",
        ),
    ],
)
def test_live_suites_keep_all_four_producers(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    function: str,
    python_test: str,
    node_pattern: str,
    c_test: str,
) -> None:
    compiled = (
        tmp_path
        / "tmp/node-projection-integration/tests/projection-integration/generated-package-live.test.js"
    )
    compiled.parent.mkdir(parents=True)
    compiled.touch()
    monkeypatch.setattr(RUNNER, "ROOT", tmp_path)
    fragments = tmp_path / "fragments"
    fragments.mkdir()
    for binding in RUNNER.BINDINGS:
        (fragments / f"{binding}-0.json").write_text("{}")
    commands = capture(monkeypatch)
    native_calls: list[tuple[Any, ...]] = []
    monkeypatch.setattr(
        RUNNER.plan_parity, "native_witness", lambda *args, **_kwargs: native_calls.append(args)
    )
    args: list[Any] = [tmp_path, {RUNNER.profile_matrix.SEMANTIC_PROFILE_ENV: "typedb-3.13.6/v1"}]
    if function == "query_live":
        args.append("0" * 64)
    getattr(RUNNER, function)(*args)
    # Queries and models dispatch from a capture build; serialization does not.
    assert len(native_calls) == (0 if function == "codec_live" else 4)
    assert (
        sum(any(item.endswith(f"::{python_test}") for item in command) for command in commands) == 1
    )
    assert [
        "node",
        "--test",
        "--test-concurrency=1",
        f"--test-name-pattern={node_pattern}",
        str(compiled),
    ] in commands
    rust = [
        command for command in commands if "scripts/ci/run_exact_ignored_rust_test.sh" in command
    ]
    assert [command[2] for command in rust] == [
        "generated_rust_projection_round_trips_exact_live_models",
        c_test,
    ]
    assert all("--locked" in command for command in rust)


def test_artifacts_build_once_and_compare_all_bindings(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    _reports(tmp_path / "predecessors")
    directory = tmp_path / "evidence"
    directory.mkdir()
    commands = capture(monkeypatch)
    RUNNER.assemble_artifacts(
        directory,
        predecessors=tmp_path / "predecessors",
        acceptance_path=tmp_path / "acceptance.json",
        provider=tmp_path / "provider.json",
        live=tmp_path / "live.json",
        cli=tmp_path / "cli.tar.gz",
        runtime=tmp_path / "runtime.tar.gz",
        generated=tmp_path / "generated.tar.gz",
        source_commit="3" * 40,
        acceptance={
            "artifacts": {
                "cli": {"artifact-id": f"sha256:{'1' * 64}"},
                "generated-package": {"sha256": "2" * 64},
            }
        },
        environment={},
    )
    assert len(commands) == 9
    assert commands[0][1:3] == ["scripts/ci/sdk_artifacts_surfaces.py", "build"]
    assert commands[1][:3] == ["uv", "run", "python"]
    for script in ("sdk_artifacts_assemble.py", "sdk_artifacts_assemble.py"):
        assert sum(f"scripts/ci/{script}" in command for command in commands) == 4
    assert commands[-1][1] == "scripts/ci/sdk_artifacts_compare.py"
    assert len(commands[-1][2:]) == 4


@pytest.mark.parametrize("offline", [False, True])
def test_writes_runs_outside_the_full_c_fan_in_and_publishes_its_comparison(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, offline: bool
) -> None:
    assert "writes" not in RUNNER.SUITES
    calls: list[bool] = []

    def writes(directory: Path, environment: dict[str, str], *, live: bool) -> dict[str, Path]:
        calls.append(live)
        assert environment["TYPEDB_ADDRESS"] == "127.0.0.1:1729"
        names = [*(f"{binding}.json" for binding in RUNNER.BINDINGS), "comparison.json"]
        for name in names:
            (directory / name).write_text("{}\n")
        return {name: directory / name for name in names}

    monkeypatch.setattr(RUNNER, "writes", writes)
    output = tmp_path / "published"
    argv = ["writes", "--output", str(output), "--semantic-profile", "typedb-3.13.6/v1"]
    assert RUNNER.main([*argv, *(["--offline"] if offline else [])]) == 0
    assert calls == [not offline]
    assert sorted(path.name for path in output.iterdir()) == sorted(
        [*(f"{binding}.json" for binding in RUNNER.BINDINGS), "comparison.json"]
    )


def test_offline_is_refused_outside_the_writes_suite(tmp_path: Path) -> None:
    with pytest.raises(SystemExit):
        RUNNER.main(["queries", "--offline", "--output", str(tmp_path / "out")])


def test_writes_runs_every_suite_in_its_own_directory(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    calls = []

    def writes_suite(
        directory: Path, suite: str, environment: dict[str, str], *, live: bool
    ) -> dict[str, Path]:
        calls.append((directory, suite, live))
        return {"python.json": directory / "python.json", "comparison.json": directory / "c.json"}

    monkeypatch.setattr(RUNNER, "writes_suite", writes_suite)
    files = RUNNER.writes(tmp_path, {}, live=True)
    assert calls == [(tmp_path / suite, suite, True) for suite in RUNNER.WRITES_SUITES]
    assert RUNNER.WRITES_SUITES == ("purchase", "constraints", "shop", "subtypes", "scenarios")
    assert sorted(files) == sorted(
        f"{suite}/{name}"
        for suite in RUNNER.WRITES_SUITES
        for name in ("python.json", "comparison.json")
    )
    assert files["constraints/python.json"] == tmp_path / "constraints/python.json"


def test_writes_run_runs_every_binding_and_reports_each_failure(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    ran = []

    def run(command: list[str], **_: object) -> str:
        (binding,) = command
        ran.append(binding)
        if binding in ("python", "rust"):
            raise RUNNER.RunnerError(f"command failed with exit 1: {binding}")
        return json.dumps({"binding": binding})

    monkeypatch.setattr(RUNNER, "run", run)
    programs = {binding: ([binding], tmp_path, {}) for binding in RUNNER.BINDINGS}
    with pytest.raises(RUNNER.RunnerError) as failed:
        RUNNER.writes_run(programs, "purchase", {}, {})
    assert ran == list(RUNNER.BINDINGS)
    assert str(failed.value) == (
        "python: command failed with exit 1: python; rust: command failed with exit 1: rust"
    )


def test_writes_refuses_a_profile_without_staged_plans(tmp_path: Path) -> None:
    environment = {RUNNER.profile_matrix.SEMANTIC_PROFILE_ENV: "typedb-3.12.1/v1"}
    with pytest.raises(RUNNER.RunnerError, match="typedb-3.12.1/v1"):
        RUNNER.writes(tmp_path, environment, live=False)


@pytest.mark.parametrize(
    ("suite", "programs_dir", "package"),
    [
        ("purchase", "purchase", "purchase_models"),
        ("constraints", "purchase", "purchase_models"),
        ("shop", "shop", "shop_models"),
        ("subtypes", "purchase", "purchase_models"),
        ("scenarios", "shop/scenarios", "shop_models"),
    ],
)
def test_writes_builds_every_binding_program_from_the_generated_packages(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    suite: str,
    programs_dir: str,
    package: str,
) -> None:
    generated = tmp_path / "generated"
    for binding in ("python", "typescript/src", "rust", "c"):
        (generated / binding).mkdir(parents=True)
    (tmp_path / "run").mkdir()
    builds = []

    def record_build(command: list[str], *, env: dict, **_kwargs: Any) -> None:
        builds.append((command, env))

    monkeypatch.setattr(RUNNER, "run", record_build)
    programs = RUNNER.writes_programs(tmp_path / "run", suite, generated, {})
    commands = [command for command, _ in builds]
    # The programs print their own plan bytes, so every build is the plain library's.
    for _, env in builds:
        assert "type_bridge_test_plan_capture" not in env.get("RUSTFLAGS", "")
    assert all(extra.keys() <= {"PYTHONPATH"} for _, _, extra in programs.values())
    assert not any("develop" in command for command in commands)
    assert set(programs) == set(RUNNER.BINDINGS)
    assert programs["python"][0][-1].endswith(f"examples/{programs_dir}/python/program.py")
    assert (tmp_path / "run/python" / package).is_dir()
    assert programs["node"][0] == ["node", "dist/program.js"]
    node_source = ROOT / "examples" / programs_dir / ("node" if suite == "scenarios" else "ts")
    files = ("program.ts", "statements.ts") if suite == "scenarios" else ("program.ts",)
    for filename in files:
        compiled_source = generated / "typescript/src" / filename
        assert compiled_source.read_bytes() == (node_source / filename).read_bytes()
    assert (tmp_path / "run/rust/src/main.rs").is_file()
    assert "--offline" in programs["rust"][0]
    compile_c = next(command for command in commands if command[0] == "cc")
    assert "-Werror" in compile_c
    assert any(item.endswith(f"examples/{programs_dir}/c/program.c") for item in compile_c)


def test_race_trace_counts_conflicts_across_packer_claims() -> None:
    commits, peak, conflicts = RUNNER.race_trace(
        ["conflict STC2 1", "conflict STC2 2", "conflict STC2 1", "conflict STC2 1"]
    )
    assert (commits, peak, conflicts) == ([], 3, 4)


@pytest.mark.parametrize("issue", ["none", "missed", "shared", "client", "server"])
def test_deadline_runner_requires_a_purchase_on_each_route(
    monkeypatch: pytest.MonkeyPatch, tmp_path: Path, issue: str
) -> None:
    runner = importlib.import_module("run_sdk_deadlines")
    tests = {
        name: name
        for name in ("staged_integration_tests", "deadline_policy_live", "schema_package_abi")
    }
    monkeypatch.setattr(runner, "build_tests", lambda: tests)
    commands: list[list[str]] = []

    def client(command: list[str], env: dict[str, str]) -> None:
        assert env["TB_DEADLINE_FIXTURE_DIR"] == str(tmp_path)
        assert not (tmp_path / "stop").exists()
        commands.append(command)
        if issue == "client" and command[0] == "schema_package_abi":
            raise subprocess.CalledProcessError(9, command)

    class Fixture:
        def __init__(self, command: list[str], *, cwd: Path, env: dict[str, str]) -> None:
            assert env["TB_DEADLINE_FIXTURE_DIR"] == str(tmp_path)
            assert command[0] == "staged_integration_tests"
            assert cwd == runner.CORE
            entries = {
                f"{sdk}-{route}": {"database": f"{sdk}_{route}"}
                for sdk in ("node", "c", "python", "rust")
                for route in ("direct", "proxy")
            }
            if issue == "shared":
                entries["rust-proxy"] = entries["python-direct"]
            (tmp_path / "fixture.json").write_text(json.dumps({"entries": entries}))

        def __enter__(self) -> Fixture:
            return self

        def __exit__(self, *args: object) -> None:
            assert (tmp_path / "stop").exists()

        def wait(self, *, timeout: float) -> int:
            assert (tmp_path / "stop").exists()
            states = [[1, 1, 1, 1] for _ in range(8)]
            if issue == "missed":
                states[-1] = [0, 0, 0, 1]
            (tmp_path / "states.json").write_text(json.dumps(states))
            return 7 if issue == "server" else 0

    monkeypatch.setattr(runner, "run_client", client)
    monkeypatch.setattr(runner.subprocess, "Popen", Fixture)
    if issue == "shared":
        with pytest.raises(RuntimeError, match="eight independent"):
            runner.run(tmp_path)
        assert not commands
    elif issue == "missed":
        with pytest.raises(RuntimeError, match="one completed purchase"):
            runner.run(tmp_path)
    elif issue in ("client", "server"):
        with pytest.raises(subprocess.CalledProcessError) as caught:
            runner.run(tmp_path)
        assert caught.value.returncode == (9 if issue == "client" else 7)
    else:
        runner.run(tmp_path)
        assert sorted(Path(command[0]).name for command in commands) == sorted(
            (Path(sys.executable).name, "npm", "deadline_policy_live", "schema_package_abi")
        )
    assert (tmp_path / "stop").exists()
