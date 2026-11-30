"""Fail-closed execution for individually selected ignored Rust tests."""

from __future__ import annotations

import os
import re
import subprocess
from pathlib import Path
from typing import Any

import pytest
import yaml

REPO_ROOT = Path(__file__).resolve().parents[3]
GATE = REPO_ROOT / "scripts/ci/run_exact_ignored_rust_test.sh"


def _name_count(text: str, test_name: str) -> int:
    """Count whole-name occurrences, so a stale longer selector does not match."""
    return len(re.findall(rf"(?<![\w:]){re.escape(test_name)}(?![\w:])", text))


def _run_gate(tmp_path: Path, selection: str) -> tuple[subprocess.CompletedProcess[str], list[str]]:
    fake_bin = tmp_path / "bin"
    fake_bin.mkdir()
    log = tmp_path / "cargo.log"
    cargo = fake_bin / "cargo"
    cargo.write_text(
        "#!/usr/bin/env bash\n"
        "set -euo pipefail\n"
        'printf \'%s\\n\' "$*" >>"$FAKE_CARGO_LOG"\n'
        'if [[ " $* " == *" --list "* ]]; then\n'
        "    printf '%s\\n' \"$FAKE_SELECTION\"\n"
        "fi\n",
        encoding="utf-8",
    )
    cargo.chmod(0o755)
    environment = {
        **os.environ,
        "FAKE_CARGO_LOG": str(log),
        "FAKE_SELECTION": selection,
        "PATH": f"{fake_bin}{os.pathsep}{os.environ['PATH']}",
    }
    completed = subprocess.run(
        [
            "bash",
            str(GATE),
            "selected_live_test",
            "--manifest-path",
            "workspace/Cargo.toml",
            "-p",
            "live-package",
            "--test",
            "live-target",
        ],
        cwd=tmp_path,
        env=environment,
        capture_output=True,
        text=True,
        check=False,
    )
    calls = log.read_text(encoding="utf-8").splitlines() if log.exists() else []
    return completed, calls


@pytest.mark.parametrize(
    "selection",
    (
        "",
        "different_live_test: test",
        "selected_live_test: test\nselected_live_test: test",
    ),
)
def test_gate_rejects_zero_wrong_or_duplicate_test_selections(
    tmp_path: Path,
    selection: str,
) -> None:
    completed, calls = _run_gate(tmp_path, selection)

    assert completed.returncode == 1
    assert "expected exactly one ignored Rust test" in completed.stderr
    assert len(calls) == 1
    assert "--ignored --exact --list" in calls[0]


def test_gate_executes_only_after_one_exact_selection(tmp_path: Path) -> None:
    completed, calls = _run_gate(tmp_path, "selected_live_test: test")

    assert completed.returncode == 0, completed.stderr
    assert len(calls) == 2
    assert "--ignored --exact --list" in calls[0]
    assert "--ignored --exact --nocapture" in calls[1]


def test_ci_and_local_harness_route_cli_live_tests_through_the_gate() -> None:
    workflow = (REPO_ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
    local = (REPO_ROOT / "test.sh").read_text(encoding="utf-8")
    gate_call = "scripts/ci/run_exact_ignored_rust_test.sh"
    positive_tests = {
        "empty_workspace_to_replayed_history_live",
        "completed_legacy_history_then_evolve_live",
        "documented_examples_initial_constraints_apply_and_verify_live",
        "verify_never_creates_databases_live",
        "divergent_histories_merge_then_apply_and_verify_live",
        "independently_merged_environments_converge_and_rollback_live",
        "unpublished_branch_rebase_then_apply_and_verify_live",
    }

    migration_recovery_tests = {
        "runner_rolls_back_the_applied_head_and_reapplies",
        "control_schema_and_fenced_lease_round_trip",
        "databases_at_two_heads_apply_the_join_and_roll_back_to_their_own_head",
        "independent_merges_apply_each_origin_once_and_restore_each_head",
        "joined_heads_preserve_the_applied_bonus_and_backfill",
        "legacy_v1_arms_apply_and_roll_back_from_both_heads",
    }
    # A 2.3.x-bridged 3.12 history replays and records its bridge on one server.
    profile_upgrade_tests = {
        "a_history_bridged_from_3_12_replays_from_empty_on_the_paired_server",
        "a_moved_environment_at_the_bridge_parent_records_the_bridge_once",
    }

    # The typedb-3.13.6/v1 lanes' own selectors: CI runs each once, in live-3-13-6.
    lane_3_13_6_tests = {
        "concurrency_guide_snippets_run_on_3_13_6",
        "staged_plans_race_like_the_concurrency_guide_on_3_13_6",
        "live_c17_consumer_stages_and_commits_contract_plans",
        "live_c17_consumer_builds_stages_and_races_the_purchase",
        "lowering::tests::native_ordered_formatter_exports_and_removes_schema_live",
        "racing_lease_acquirers_serialize_on_the_control_row",
        "raw_answers_match_typedb_http_and_host_refusal_writes_nothing",
    }

    # Two V1 commit probes are replaced by exact staged binary and raw gates.
    # CI also gates generated Rust, generated C, C runtime, TLS probes, and
    # the 3.13.6 lane's selectors exactly.
    # The standalone CLI artifact and C live journey jobs each write the
    # format-2 administration workspace their connected smoke applies.
    format2_writer = "write_format2_administration_workspace"
    assert workflow.count(gate_call) == (
        len(positive_tests)
        + len(migration_recovery_tests)
        + 7
        + len(profile_upgrade_tests)
        + len(lane_3_13_6_tests)
        + 2
    )
    assert workflow.count(f"          {format2_writer}\n") == 2
    for selector in (
        "production_binary_serves_staged_and_removed_routes",
        "raw_answers_match_typedb_http_and_host_refusal_writes_nothing",
    ):
        assert workflow.count(selector) == 1
    # The retired-server migration probe left with its local server branch.
    assert local.count(gate_call) == 19
    assert 'run_exact_ignored_rust_test.sh "$upgrade_live_test"' in local
    for selector in lane_3_13_6_tests:
        assert _name_count(workflow, selector) == 1, selector
        assert _name_count(local, selector) == 1, selector
    assert local.count("fetch_write_commit_failure_reaches_driver_and_v1_query") == 0
    assert (
        local.count("typedb::client::tests::integration_classified_commit_isolation_conflict") == 0
    )
    upgrade_tests = {
        "runner_upgrades_a_3_12_history_to_3_13_at_a_profile_bridge_and_replays_it",
        "upgrade_profile_moves_a_3_12_history_to_3_13_live",
    }

    # TypeDB 3.12 is refused at admission: no harness runs the two-server
    # 3.12 -> 3.13 upgrade lane.
    assert "unsupported_server_apply_creates_neither_database_live" not in local
    for test_name in upgrade_tests:
        assert test_name not in local
        assert test_name not in workflow
    assert "-- --ignored --exact --nocapture" not in local
    for test_name in positive_tests | migration_recovery_tests | profile_upgrade_tests:
        assert _name_count(workflow, test_name) == 1, test_name
    for test_name in positive_tests | migration_recovery_tests | profile_upgrade_tests:
        # Documented examples also name their profile gate in the local loop.
        expected = (
            2 if test_name == "documented_examples_initial_constraints_apply_and_verify_live" else 1
        )
        assert _name_count(local, test_name) == expected, test_name


def test_raw_parity_uses_exact_selection_on_both_profile_servers() -> None:
    workflow = yaml.safe_load((REPO_ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8"))
    job = workflow["jobs"]["live-3-13-6"]
    assert job["strategy"]["matrix"] == {"typedb": ["3.13.6", "3.14.0"]}
    steps = {step["name"]: step for step in job["steps"]}
    step = steps["Run raw TypeQL HTTP parity and host policy"]
    assert "if" not in step
    assert step["env"] == {"TYPEDB_ADDRESS": "localhost:1729", "TYPEDB_HTTP_PORT": "8000"}
    assert " ".join(step["run"].split()) == (
        "bash scripts/ci/run_exact_ignored_rust_test.sh "
        "raw_answers_match_typedb_http_and_host_refusal_writes_nothing "
        "--manifest-path type-bridge-core/Cargo.toml --locked "
        "-p type-bridge-server --test raw_integration_tests"
    )


def test_release_named_ignored_rust_tests_use_the_exact_selection_gate() -> None:
    workflow = yaml.safe_load(
        (REPO_ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
    )
    steps: dict[str, dict[str, Any]] = {
        step["name"]: step for step in workflow["jobs"]["accept-server-oci"]["steps"]
    }
    gate_call = "scripts/ci/run_exact_ignored_rust_test.sh"

    for name, test_name in {
        "Run exact-image staged server smoke": (
            "production_binary_serves_staged_and_removed_routes"
        ),
        "Run external generated Rust application through the exact image": (
            "generated_rust_projection_round_trips_exact_live_models"
        ),
    }.items():
        command = steps[name]["run"]
        assert command.count(gate_call) == 1
        assert command.count(test_name) == 1
        assert "-- --ignored --exact" not in command

    release_source = (REPO_ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
    assert release_source.count(gate_call) == 2
    assert "-- --ignored --exact --nocapture" not in release_source


def test_migration_live_lanes_are_bound_to_the_exact_server_leg() -> None:
    workflow = yaml.safe_load((REPO_ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8"))
    steps: dict[str, dict[str, Any]] = {
        step["name"]: step for step in workflow["jobs"]["rust-integration"]["steps"]
    }

    assert "Prove unsupported migration apply creates no databases" not in steps

    for name, test_name in {
        "Run CLI empty-workspace replay lifecycle": "empty_workspace_to_replayed_history_live",
        "Run CLI divergent-history merge lifecycle": (
            "divergent_histories_merge_then_apply_and_verify_live"
        ),
        "Run CLI unpublished-branch rebase lifecycle": (
            "unpublished_branch_rebase_then_apply_and_verify_live"
        ),
        "Run connected migration rollback and reapply lifecycle": (
            "runner_rolls_back_the_applied_head_and_reapplies"
        ),
        "Run interrupted-plan fenced recovery lifecycle": (
            "control_schema_and_fenced_lease_round_trip"
        ),
        "Run joined-history apply and rollback from both heads": (
            "databases_at_two_heads_apply_the_join_and_roll_back_to_their_own_head"
        ),
    }.items():
        step = steps[name]
        assert step["if"] == "matrix.typedb-server == 'typedb/typedb:3.13.6'"
        assert test_name in step["run"]

    rollback = steps["Run connected migration rollback and reapply lifecycle"]
    assert "--locked" in rollback["run"]
    assert "--test live_runner" in rollback["run"]
    assert rollback["env"]["TYPE_BRIDGE_SCHEMA_MIGRATION_TYPEDB_DATABASE"] == (
        "type_bridge_ci_rollback"
    )

    recovery = steps["Run interrupted-plan fenced recovery lifecycle"]
    assert "--locked" in recovery["run"]
    assert "--test live_store" in recovery["run"]
    assert recovery["env"]["TYPE_BRIDGE_SCHEMA_MIGRATION_TYPEDB_DATABASE"] == (
        "type_bridge_ci_recovery"
    )

    join = steps["Run joined-history apply and rollback from both heads"]
    assert "--locked" in join["run"]
    assert "--test live_runner" in join["run"]
    assert join["env"]["TYPE_BRIDGE_SCHEMA_MIGRATION_TYPEDB_DATABASE"] == "type_bridge_ci_join"


def test_profile_lane_steps_run_on_their_own_profile_job() -> None:
    workflow = yaml.safe_load((REPO_ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8"))
    job = workflow["jobs"]["live-3-13-6"]
    # One leg per server of the typedb-3.13.6/v1 profile.
    assert job["strategy"]["matrix"] == {"typedb": ["3.13.6", "3.14.0"]}
    assert job["services"]["typedb"]["image"] == "typedb/typedb:${{ matrix.typedb }}"
    assert job["services"]["typedb"]["options"] == "--tmpfs /var/lib/typedb/data:rw"
    assert job["env"] == {"TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE": "typedb-3.13.6/v1"}
    steps: dict[str, dict[str, Any]] = {step["name"]: step for step in job["steps"]}
    # The concurrency guide's pinned outcomes, the C staged plans, and the
    # writes and administration suites run on 3.13.6 only; the administration
    # suite admits no other server. Serialization runs on both legs.
    assert {step["name"]: step["if"] for step in job["steps"] if "if" in step} == {
        name: "matrix.typedb == '3.13.6'"
        for name in (
            "Run concurrency guide TypeQL snippets",
            "Run concurrency guide races as staged plans",
            "Run C ABI 3.0 staged contract plans",
            "Run C ABI 3.0 builder purchase race",
            "Run SDK writes in four languages",
            "Upload SDK writes reports",
            "Run SDK administration in four languages",
            "Upload SDK administration reports",
        )
    }
    wait = steps["Wait for TypeDB ${{ matrix.typedb }}"]["run"]
    assert 'test "$version" = "${{ matrix.typedb }}"' in wait

    gated = {
        "Run concurrency guide TypeQL snippets": (
            "concurrency_guide_snippets_run_on_3_13_6",
            "-p type-bridge-typedb-runtime --test concurrency_documentation_live",
        ),
        "Run concurrency guide races as staged plans": (
            "staged_plans_race_like_the_concurrency_guide_on_3_13_6",
            "-p type-bridge-orm --test plan_race_live",
        ),
        "Run C ABI 3.0 staged contract plans": (
            "live_c17_consumer_stages_and_commits_contract_plans",
            "-p type-bridge-c --test schema_package_abi",
        ),
        "Run C ABI 3.0 builder purchase race": (
            "live_c17_consumer_builds_stages_and_races_the_purchase",
            "-p type-bridge-c --test schema_package_abi",
        ),
        "Apply and verify the unchanged documented initial constraints": (
            "documented_examples_initial_constraints_apply_and_verify_live",
            "-p type-bridge-cli --test e2e_workspace_live",
        ),
        "Run native ordered schema formatter export and removal": (
            "lowering::tests::native_ordered_formatter_exports_and_removes_schema_live",
            "-p type-bridge-schema-migration --lib",
        ),
        "Run racing lease acquirers on the control row": (
            "racing_lease_acquirers_serialize_on_the_control_row",
            "-p type-bridge-schema-migration-typedb --test live_store",
        ),
    }
    for name, (test_name, target) in gated.items():
        command = " ".join(steps[name]["run"].replace("\\\n", " ").split())
        assert command.count("scripts/ci/run_exact_ignored_rust_test.sh") == 1
        assert command.count(test_name) == 1
        assert target in command
        assert steps[name]["env"]["TYPEDB_HTTP_PORT"] == "8000"
    for name in (
        "Run C ABI 3.0 staged contract plans",
        "Run C ABI 3.0 builder purchase race",
    ):
        assert steps[name]["env"]["TYPE_BRIDGE_C_REQUIRE_SHARED_CONSUMER"] == "1"
    for name in (
        "Apply and verify the unchanged documented initial constraints",
        "Run racing lease acquirers on the control row",
    ):
        assert steps[name]["env"]["TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE"] == "typedb-3.13.6/v1"
    lease = steps["Run racing lease acquirers on the control row"]
    assert (
        lease["env"]["TYPE_BRIDGE_SCHEMA_MIGRATION_TYPEDB_DATABASE"] == "type_bridge_ci_lease_race"
    )

    # Plain --ignored runs: every ignored test in the target, no exact gate.
    for name, target in {
        "Run staged query-plan/v3 programs at commit": "-p type-bridge-orm --test plan_execute_live",
        "Run staged server live acceptance": (
            "-p type-bridge-server --test staged_integration_tests -- --ignored"
        ),
        "Run Rust SDK plan builder over the staged proxy": (
            "-p type-bridge --test plan_builder_live -- --ignored"
        ),
    }.items():
        command = " ".join(steps[name]["run"].split())
        assert target in command
        assert "run_exact_ignored_rust_test.sh" not in command

    # The races run last; this job owns the container they pause.
    races = steps["Run staged writes races across processes"]
    assert job["steps"][-1] is races
    assert races["run"] == "uv run pytest tests/live/races -m slow -q -p no:cacheprovider"
    assert races["env"]["TB_RACE_ROUNDS"] == "5"
    assert races["env"]["TB_RACE_CONTAINER"] == "${{ job.services.typedb.id }}"


@pytest.mark.parametrize(
    ("relative_path", "test_name"),
    (
        (
            "type-bridge-core/crates/schema-migration-typedb/tests/live_runner.rs",
            "runner_rolls_back_the_applied_head_and_reapplies",
        ),
        (
            "type-bridge-core/crates/schema-migration-typedb/tests/live_store.rs",
            "control_schema_and_fenced_lease_round_trip",
        ),
        (
            "type-bridge-core/crates/schema-migration-typedb/tests/live_runner.rs",
            "databases_at_two_heads_apply_the_join_and_roll_back_to_their_own_head",
        ),
    ),
)
def test_reusable_migration_live_tests_delete_their_isolated_databases(
    relative_path: str,
    test_name: str,
) -> None:
    source = (REPO_ROOT / relative_path).read_text(encoding="utf-8")
    body = source.split(f"async fn {test_name}()", maxsplit=1)[1].split(
        "\n#[tokio::test",
        maxsplit=1,
    )[0]

    assert body.count(".delete_database()") == 2


def test_fresh_replay_and_documented_constraint_probes_cannot_regress_to_offline_only() -> None:
    source = (REPO_ROOT / "type-bridge-core/crates/cli/tests/e2e_workspace_live.rs").read_text(
        encoding="utf-8"
    )
    fresh = source.split("async fn empty_workspace_to_replayed_history_live()", maxsplit=1)[
        1
    ].split("async fn documented_examples_initial_constraints_apply_and_verify_live()", maxsplit=1)[
        0
    ]
    documented = source.split(
        "async fn documented_examples_initial_constraints_apply_and_verify_live()",
        maxsplit=1,
    )[1].split("async fn verify_never_creates_databases_live()", maxsplit=1)[0]

    assert "ensure_database_exists" not in fresh
    assert fresh.count('&["migration", "apply", "--environment"') == 3
    assert '&["migration", "verify", "--environment", "replay"]' in fresh

    assert '"schema/application.yaml"' in documented
    assert "fs::read(source.join(relative))" in documented
    assert documented.count('&["migration", "apply", "--environment", "development"]') == 2
    assert '&["migration", "verify", "--environment", "development"]' in documented


def test_specialized_manager_roles_run_through_the_exact_live_gate() -> None:
    workflow = yaml.safe_load((REPO_ROOT / ".github/workflows/ci.yml").read_text())
    step = next(
        step
        for step in workflow["jobs"]["rust-integration"]["steps"]
        if step["name"] == "Run specialized relation manager role matching regression"
    )
    selector = (
        "plan_builders::manager::tests::"
        "specialized_role_manager_callers_preserve_exact_and_inclusive_mutations"
    )
    assert step["if"] == "matrix.typedb-server == 'typedb/typedb:3.13.6'"
    assert step["env"]["TYPE_BRIDGE_TRANSACTION_LIVE_ADDRESS"] == "localhost:1729"
    assert step["env"]["TYPEDB_HTTP_PORT"] == "8000"
    assert "scripts/ci/run_exact_ignored_rust_test.sh" in step["run"]
    assert selector in step["run"]
    assert "-p type-bridge-orm --lib" in step["run"]
    source = (REPO_ROOT / "test.sh").read_text()
    assert selector in source
