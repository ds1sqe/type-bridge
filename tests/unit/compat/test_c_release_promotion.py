"""Reject substituted sources, incomplete acceptance and changed C release bytes."""

from __future__ import annotations

import copy
import dataclasses
import hashlib
import importlib
import importlib.util
import io
import json
import re
import stat
import sys
import tomllib
import zipfile
from pathlib import Path
from typing import Any

import pytest
import yaml

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "scripts/ci"))
promotion = importlib.import_module("promote_c_release")
policy = importlib.import_module("c_release_policy")
TAG = f"v{policy.VERSION}"
SOURCE = "a" * 40
TREE = "b" * 40


def policy_for(version: str, monkeypatch: pytest.MonkeyPatch) -> Any:
    """Load the policy as the source of another release version sees it."""
    inventory = importlib.import_module("cargo_release_inventory")
    selected = dataclasses.replace(inventory.load_inventory(), release_version=version)
    monkeypatch.setattr(inventory, "load_inventory", lambda: selected)
    spec = importlib.util.spec_from_file_location("other_release_policy", policy.__file__)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_saved_consumer_locks_use_current_first_party_versions() -> None:
    packages = [
        tomllib.loads(path.read_text())["package"]
        for path in (ROOT / "type-bridge-core/crates").glob("*/Cargo.toml")
    ]
    versions = {package["name"]: package["version"] for package in packages}
    locks = [
        *ROOT.glob("tests/contracts/*Cargo.lock"),
        *ROOT.glob("tests/support/*/Cargo.lock"),
        *ROOT.glob("type-bridge-core/crates/**/tests/**/*Cargo.lock"),
    ]
    assert len(locks) == 6
    for path in locks:
        for package in tomllib.loads(path.read_text())["package"]:
            if package["name"] in versions and "source" not in package:
                assert package["version"] == versions[package["name"]], (path, package["name"])


def run_snapshot() -> dict[str, Any]:
    return {
        "id": 123,
        "head_sha": SOURCE,
        "path": ".github/workflows/ci.yml",
        "event": "push",
        "head_branch": policy.SOURCE_BRANCH,
        "run_attempt": 1,
        "status": "completed",
        "conclusion": "success",
        "repository": {"full_name": "ds1sqe/type-bridge", "id": 1085407082},
        "head_repository": {"full_name": "ds1sqe/type-bridge", "id": 1085407082},
    }


def test_selected_policy_matches_every_current_ci_step_and_workflow() -> None:
    selected = policy.selected_policy()
    frozen = json.loads(policy.POLICY.read_text())
    assert frozen == selected
    # V1/V2 server probes are replaced by the staged binary and raw gates.
    assert (
        selected["ci_jobs"]["Rust integration (typedb/typedb:3.16.0-rc1)"][
            "Run production staged server live smoke"
        ]
        == "success"
    )
    assert len(selected["ci_jobs"]) == 52
    assert (
        selected["ci_jobs"]["Four-SDK walkthrough (TypeDB 3.16.0-rc1)"][
            "Compare all SDKs, page blocks and captured statements"
        ]
        == "success"
    )
    # One server: every staged-live step runs on it.
    staged = selected["ci_jobs"]["Staged plans live (typedb/typedb:3.16.0-rc1)"]
    assert set(staged.values()) == {"success"}
    for step in (
        "Run raw TypeQL HTTP parity and host policy",
        "Run staged writes races across processes",
        "Run concurrency guide races as staged plans",
        "Run C ABI 3.0 builder purchase race",
        "Run SDK writes in four languages",
        "Upload SDK writes reports",
    ):
        assert step in staged
    assert selected["ci_jobs"]["Rust MSRV 1.88"]["Check C foundation on MSRV 1.88"] == "success"
    # The Windows C evidence runs in its own job, beside the Windows Rust tests.
    windows_c = selected["ci_jobs"]["C evidence windows-2022"]
    assert windows_c["Build C ABI and check strict headers and consumer on Windows"] == "success"
    assert (
        "Build C ABI and check strict headers and consumer on Windows"
        not in selected["ci_jobs"]["Rust windows-2022"]
    )
    assert (
        selected["ci_jobs"]["Rust schema-codegen acceptance windows-2022"][
            "Initialize MSVC and require clang-cl for Windows C tests"
        ]
        == "success"
    )
    assert (
        selected["ci_jobs"]["Rust schema-codegen rest ubuntu-24.04"][
            "Initialize MSVC and require clang-cl for Windows C tests"
        ]
        == "skipped"
    )
    assert (
        selected["ci_jobs"]["Python Integration (schema, typedb/typedb:3.16.0-rc1)"][
            "Upload Python queries report"
        ]
        == "success"
    )
    assert not any("3.11.5" in job for job in selected["ci_jobs"])
    assert not any("3.12." in job for job in selected["ci_jobs"])
    assert selected["typedb"] == "3.16.0-rc1"


@pytest.mark.parametrize("event", ["push", "workflow_dispatch"])
@pytest.mark.parametrize(
    ("key", "value"),
    [
        ("head_branch", "master" if policy.PRERELEASE else "v3"),
        ("id", 124),
        ("id", True),
        ("head_sha", "c" * 40),
        ("head_branch", "develop"),
        ("head_branch", "release/c-sdk-readiness"),
        ("head_branch", TAG),
        ("path", ".github/workflows/release.yml"),
        ("event", "pull_request"),
        ("event", "schedule"),
        ("event", None),
        ("event", True),
        ("run_attempt", 0),
        ("run_attempt", True),
        ("run_attempt", None),
        ("status", "in_progress"),
        ("conclusion", "failure"),
        ("repository", {"full_name": "ds1sqe/type-bridge", "id": 1}),
        ("head_repository", {"full_name": "attacker/type-bridge", "id": 1085407082}),
    ],
)
def test_source_run_rejects_identity_and_acceptance_changes(
    event: str, key: str, value: Any
) -> None:
    run = run_snapshot()
    run["event"] = event
    promotion.validate_ci_run(run, run_id=123, source=SOURCE)
    run[key] = value
    with pytest.raises(promotion.PromotionError):
        promotion.validate_ci_run(run, run_id=123, source=SOURCE)


# Only the cache steps of a master push depend on the event of the CI run.
EVENT_STEPS = {
    ("C artifact-only live journey (Linux x86_64 GNU)", "Save cargo build cache"),
    *(
        (job, step)
        for job in (
            "C runtime and generated package artifacts (Linux x86_64 GNU)",
            "Rust macos-latest",
            "Rust ubuntu-24.04",
            "Rust windows-2022",
            "Standalone CLI artifact (Linux x86_64 GNU)",
        )
        for step in ("Prune cargo target", "Save cargo build cache")
    ),
}


def test_only_cache_steps_depend_on_the_ci_event(monkeypatch: pytest.MonkeyPatch) -> None:
    prerelease = policy_for("3.0.0-rc0", monkeypatch).workflow_jobs()
    stable = policy_for("3.0.0", monkeypatch).workflow_jobs()
    either = {
        (job, step)
        for job, steps in stable.items()
        for step, conclusion in steps.items()
        if conclusion == policy.EITHER
    }
    assert either == EVENT_STEPS
    # No accepted run of a prerelease is a master push, so its policy is exact.
    for job, steps in stable.items():
        for step, conclusion in steps.items():
            expected = "skipped" if (job, step) in EVENT_STEPS else conclusion
            assert prerelease[job][step] == expected


def ci_snapshot(jobs: dict[str, dict[str, str]], cache: str) -> dict[str, Any]:
    """Return a complete successful CI run whose cache steps ended as given."""
    common = {"run_id": 123, "run_attempt": 1, "head_sha": SOURCE, "status": "completed"}
    return {
        "total_count": len(jobs),
        "jobs": [
            {
                **common,
                "id": index,
                "name": job,
                "conclusion": "success",
                "steps": [
                    {
                        "name": step,
                        "status": "completed",
                        "conclusion": cache if (job, step) in EVENT_STEPS else conclusion,
                    }
                    for step, conclusion in steps.items()
                ],
            }
            for index, (job, steps) in enumerate(jobs.items())
        ],
    }


@pytest.mark.parametrize(
    ("version", "event", "branch", "cache", "accepted"),
    [
        ("3.0.0-rc0", "workflow_dispatch", "v3", "skipped", True),
        ("3.0.0-rc0", "workflow_dispatch", "v3", "success", False),
        ("3.0.0-rc0", "workflow_dispatch", "master", "skipped", False),
        ("3.0.0-rc0", "push", "master", "success", False),
        ("3.0.0", "push", "master", "success", True),
        ("3.0.0", "workflow_dispatch", "master", "skipped", True),
        ("3.0.0", "workflow_dispatch", "v3", "skipped", False),
    ],
)
def test_capture_accepts_ci_only_from_the_source_branch(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    version: str,
    event: str,
    branch: str,
    cache: str,
    accepted: bool,
) -> None:
    selected = policy_for(version, monkeypatch)
    jobs = selected.workflow_jobs()
    monkeypatch.setattr(promotion, "policy", selected)
    # The policy file of the other version does not exist in this source.
    monkeypatch.setattr(selected, "POLICY", policy.POLICY)
    monkeypatch.setattr(promotion, "control", lambda **_: (SOURCE, TREE, {"ci_jobs": jobs}))
    monkeypatch.setattr(promotion, "capture_artifacts", lambda *_: {})
    run = {**run_snapshot(), "event": event, "head_branch": branch}
    snapshot = ci_snapshot(jobs, cache)
    monkeypatch.setattr(promotion, "api", lambda path, _: snapshot if "jobs" in path else run)
    if not accepted:
        with pytest.raises(promotion.PromotionError):
            promotion.capture(123, tmp_path / "output")
        return
    promotion.capture(123, tmp_path / "output")
    assert (tmp_path / "output/capture.json").is_file()


def rerun_attempts(monkeypatch: pytest.MonkeyPatch) -> dict[int, dict[str, Any]]:
    """Serve a CI run that passed on attempt 3; job 5 got no runner before that."""
    attempts = {}
    for attempt in (1, 2, 3):
        attempts[attempt] = ci_snapshot(policy.workflow_jobs(), "skipped")
        for job in attempts[attempt]["jobs"]:
            job.update(run_attempt=attempt, runner_id=7)
        if attempt < 3:
            attempts[attempt]["jobs"][5].update(conclusion="cancelled", steps=[], runner_id=0)
    run = {**run_snapshot(), "event": "workflow_dispatch", "run_attempt": 3}
    monkeypatch.setattr(
        promotion,
        "api",
        lambda path, _: attempts[int(path.split("/")[4])] if "/jobs" in path else run,
    )
    return attempts


def accept_ci(output: Path) -> None:
    promotion.accept_ci(123, source=SOURCE, expected=policy.workflow_jobs(), output=output)


def test_ci_rerun_is_accepted_for_jobs_that_never_started(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    attempts = rerun_attempts(monkeypatch)
    accept_ci(tmp_path)
    # GitHub lists a matrix that waits for a lost job once, without expanding it.
    attempts[1]["jobs"][6].update(
        name="Wheel ${{ matrix.python }}", conclusion="skipped", steps=[], runner_id=None
    )
    accept_ci(tmp_path)


@pytest.mark.parametrize("attempt", [1, 2, 3])
@pytest.mark.parametrize(
    "change",
    [
        {"conclusion": "failure"},
        {"conclusion": "failure", "steps": [], "runner_id": 0},
        {"conclusion": "timed_out"},
        {"conclusion": "cancelled"},
        {"conclusion": "cancelled", "steps": []},  # Its runner died.
        {"conclusion": None, "steps": [], "runner_id": 0},
        {"status": "in_progress"},
        {"run_id": 124},
        {"run_attempt": 4},
        {"head_sha": "c" * 40},
        {"name": "Unknown job"},
        {"name": list(policy.workflow_jobs())[5], "conclusion": "failure"},
        {"steps": []},
    ],
)
def test_ci_rerun_never_hides_a_job_that_ran(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, attempt: int, change: dict[str, Any]
) -> None:
    rerun_attempts(monkeypatch)[attempt]["jobs"][8].update(change)
    with pytest.raises(promotion.PromotionError):
        accept_ci(tmp_path)


@pytest.mark.parametrize("attempt", [1, 2, 3])
@pytest.mark.parametrize("change", ["truncated", "missing-job", "empty", "failed-step"])
def test_every_ci_attempt_is_complete(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, attempt: int, change: str
) -> None:
    snapshot = rerun_attempts(monkeypatch)[attempt]
    if change == "truncated":
        snapshot["total_count"] += 1
    elif change == "missing-job":
        snapshot["jobs"].pop()
        snapshot["total_count"] -= 1
    elif change == "empty":
        snapshot.update(total_count=0, jobs=[])
    else:
        snapshot["jobs"][8]["steps"][0]["conclusion"] = "failure"
    with pytest.raises(promotion.PromotionError):
        accept_ci(tmp_path)


def test_the_last_ci_attempt_accepts_no_lost_job(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    lost = rerun_attempts(monkeypatch)[3]["jobs"][5]
    lost.update(conclusion="cancelled", steps=[], runner_id=0)
    with pytest.raises(promotion.PromotionError, match="Unaccepted job"):
        accept_ci(tmp_path)


def test_c_verification_itself_accepts_no_rerun() -> None:
    run = {
        **run_snapshot(),
        "path": policy.WORKFLOW,
        "event": "workflow_dispatch",
        "run_attempt": 2,
    }
    with pytest.raises(promotion.PromotionError, match="run_attempt"):
        promotion.validate_run(
            run, run_id=123, source=SOURCE, workflow=policy.WORKFLOW, event="workflow_dispatch"
        )


def test_a_skipped_test_step_is_refused() -> None:
    jobs = policy.workflow_jobs()
    snapshot = ci_snapshot(jobs, "skipped")
    promotion.validate_jobs(snapshot, run_id=123, source=SOURCE, expected=jobs)
    job = next(job for job in snapshot["jobs"] if job["name"].startswith("Staged plans live"))
    step = next(step for step in job["steps"] if step["name"].startswith("Run C ABI"))
    step["conclusion"] = "skipped"
    with pytest.raises(promotion.PromotionError, match="Unaccepted step"):
        promotion.validate_jobs(snapshot, run_id=123, source=SOURCE, expected=jobs)


@pytest.mark.parametrize("version", ["3.0.0-rc0", "3.0.0"])
def test_control_runs_only_from_the_source_branch_or_the_exact_tag(
    monkeypatch: pytest.MonkeyPatch, version: str
) -> None:
    selected = policy_for(version, monkeypatch)
    monkeypatch.setattr(selected, "POLICY", policy.POLICY)
    monkeypatch.setattr(promotion, "policy", selected)
    current = policy.selected_policy()
    monkeypatch.setattr(
        promotion,
        "load",
        lambda _: {**current, "version": version, "public_files": selected.PUBLIC_FILES},
    )
    answers = {"HEAD": SOURCE, "HEAD^{tree}": TREE}
    monkeypatch.setattr(promotion, "command", lambda arguments: answers.get(arguments[-1], ""))
    for key, value in {
        "GITHUB_REPOSITORY": promotion.REPOSITORY,
        "GITHUB_SHA": SOURCE,
        "GITHUB_WORKFLOW_SHA": SOURCE,
        "GITHUB_EVENT_NAME": "workflow_dispatch",
        "GITHUB_RUN_ATTEMPT": "1",
    }.items():
        monkeypatch.setenv(key, value)

    def control(ref: str, *, publishing: bool = False) -> None:
        monkeypatch.setenv("GITHUB_REF", ref)
        monkeypatch.setenv(
            "GITHUB_WORKFLOW_REF", f"{promotion.REPOSITORY}/{selected.WORKFLOW}@{ref}"
        )
        promotion.control(publishing=publishing)

    branch, other = ("v3", "master") if "-" in version else ("master", "v3")
    control(f"refs/heads/{branch}")
    control(f"refs/tags/v{version}", publishing=True)
    with pytest.raises(promotion.PromotionError, match="Unselected verification ref"):
        control(f"refs/heads/{other}")
    with pytest.raises(promotion.PromotionError, match="selected release tag"):
        control(f"refs/heads/{branch}", publishing=True)


def jobs_snapshot() -> dict[str, Any]:
    return {
        "total_count": 2,
        "jobs": [
            {
                "id": 1,
                "name": "Verify",
                "run_id": 123,
                "run_attempt": 1,
                "head_sha": SOURCE,
                "status": "completed",
                "conclusion": "success",
                "steps": [
                    {"name": "FULL audit", "status": "completed", "conclusion": "success"},
                    {"name": "Failure logs", "status": "completed", "conclusion": "skipped"},
                    {"name": "Complete job", "status": "completed", "conclusion": "success"},
                ],
            },
            {
                "id": 2,
                "name": "Publish",
                "run_id": 123,
                "run_attempt": 1,
                "head_sha": SOURCE,
                "status": "completed",
                "conclusion": "skipped",
                "steps": [],
            },
        ],
    }


def validate_jobs(snapshot: dict[str, Any]) -> None:
    promotion.validate_jobs(
        snapshot,
        run_id=123,
        source=SOURCE,
        expected={"Verify": {"FULL audit": "success", "Failure logs": "skipped"}},
        skipped={"Publish"},
    )


@pytest.mark.parametrize(
    "change",
    [
        "missing-job",
        "missing-step",
        "skipped-audit",
        "failed-post",
        "duplicate-job",
        "duplicate-step",
        "publisher-ran",
        "wrong-source",
        "rerun",
        "truncated",
    ],
)
def test_job_acceptance_fails_closed(change: str) -> None:
    snapshot = jobs_snapshot()
    validate_jobs(snapshot)
    job = snapshot["jobs"][0]
    if change == "missing-job":
        snapshot["jobs"].pop()
    elif change == "missing-step":
        job["steps"].pop(0)
    elif change == "skipped-audit":
        job["steps"][0]["conclusion"] = "skipped"
    elif change == "failed-post":
        job["steps"][-1]["conclusion"] = "failure"
    elif change == "duplicate-job":
        snapshot["jobs"][1]["id"] = 1
    elif change == "duplicate-step":
        job["steps"].append(copy.deepcopy(job["steps"][0]))
    elif change == "publisher-ran":
        snapshot["jobs"][1]["conclusion"] = "success"
    elif change == "wrong-source":
        job["head_sha"] = "c" * 40
    elif change == "rerun":
        job["run_attempt"] = 2
    else:
        snapshot["total_count"] = 3
    with pytest.raises(promotion.PromotionError):
        validate_jobs(snapshot)


def archive(
    tmp_path: Path, *, member: str = "payload.tar.gz", mode: int = stat.S_IFREG
) -> tuple[Path, dict[str, Any]]:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as bundle:
        entry = zipfile.ZipInfo(member)
        entry.external_attr = (mode | 0o644) << 16
        bundle.writestr(entry, b"accepted bytes")
    path = tmp_path / "artifact.zip"
    path.write_bytes(buffer.getvalue())
    return path, {
        "size_in_bytes": path.stat().st_size,
        "digest": "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest(),
    }


def test_actions_archive_is_verified_before_extraction(tmp_path: Path) -> None:
    path, metadata = archive(tmp_path)
    promotion.extract(path, metadata, ["payload.tar.gz"], tmp_path / "extracted")
    assert (tmp_path / "extracted/payload.tar.gz").read_bytes() == b"accepted bytes"
    metadata["digest"] = "sha256:" + "0" * 64
    with pytest.raises(promotion.PromotionError, match="digest"):
        promotion.extract(path, metadata, ["payload.tar.gz"], tmp_path / "rejected")
    assert not (tmp_path / "rejected").exists()


@pytest.mark.parametrize(
    ("member", "mode"),
    [
        ("../payload.tar.gz", stat.S_IFREG),
        ("/payload.tar.gz", stat.S_IFREG),
        ("payload.tar.gz", stat.S_IFLNK),
        ("payload.tar.gz", stat.S_IFIFO),
    ],
)
def test_actions_archive_rejects_path_escape_and_special_files(
    tmp_path: Path, member: str, mode: int
) -> None:
    path, metadata = archive(tmp_path, member=member, mode=mode)
    with pytest.raises(promotion.PromotionError):
        promotion.extract(path, metadata, ["payload.tar.gz"], tmp_path / "rejected")
    assert not (tmp_path / "rejected").exists()


def accepted_receipt(tmp_path: Path) -> dict[str, Any]:
    names = sorted([*policy.PUBLIC_FILES.values(), policy.EVIDENCE])
    for name in names:
        (tmp_path / name).write_bytes(name.encode())
    receipt = {
        "format": "typebridge.c-release-verification/v1",
        "status": "accepted-full-c-artifacts",
        "source": SOURCE,
        "tree": TREE,
        "verification_run": 123,
        "verification_attempt": 1,
        "policy_sha256": promotion.digest(policy.POLICY),
        "public_name_mapping": policy.PUBLIC_FILES,
        "publication_authority": False,
        "files": [promotion.record(tmp_path / name) for name in names],
    }
    (tmp_path / policy.RECEIPT).write_bytes(promotion.canonical(receipt))
    return receipt


@pytest.mark.parametrize(
    "change",
    [
        "bytes",
        "extra-file",
        "source",
        "tree",
        "verification_run",
        "verification_attempt",
        "policy_sha256",
        "publication_authority",
    ],
)
def test_verified_bundle_rejects_substitution(tmp_path: Path, change: str) -> None:
    receipt = accepted_receipt(tmp_path)
    promotion.validate_receipt(tmp_path, source=SOURCE, tree=TREE, verify_run=123)
    if change == "bytes":
        (tmp_path / policy.EVIDENCE).write_bytes(b"rebuilt")
    elif change == "extra-file":
        (tmp_path / "unselected").write_bytes(b"extra")
    else:
        receipt[change] = True if change == "publication_authority" else "different"
        (tmp_path / policy.RECEIPT).write_bytes(promotion.canonical(receipt))
    with pytest.raises(promotion.PromotionError):
        promotion.validate_receipt(tmp_path, source=SOURCE, tree=TREE, verify_run=123)


def test_tag_requires_an_annotated_direct_same_source_target() -> None:
    reference = {"ref": f"refs/tags/{TAG}", "object": {"type": "tag", "sha": "c" * 40}}
    tag = {
        "sha": "c" * 40,
        "tag": TAG,
        "object": {
            "type": "commit",
            "sha": SOURCE,
            "url": f"https://api.github.com/repos/ds1sqe/type-bridge/git/commits/{SOURCE}",
        },
    }
    assert promotion.validate_tag(reference, tag, SOURCE) == "c" * 40
    tag["object"]["sha"] = "d" * 40
    with pytest.raises(promotion.PromotionError, match="source"):
        promotion.validate_tag(reference, tag, SOURCE)
    reference["object"]["type"] = "commit"
    with pytest.raises(promotion.PromotionError, match="lightweight"):
        promotion.validate_tag(reference, tag, SOURCE)


def test_workflow_keeps_publish_protected_and_without_builders() -> None:
    workflow = yaml.load((ROOT / policy.WORKFLOW).read_text(), Loader=yaml.BaseLoader)
    verification_steps = workflow["jobs"]["verify"]["steps"]
    dependencies = next(
        step for step in verification_steps if step["name"] == "Install verification dependencies"
    )["run"]
    assert "uv pip install maturin==1.14.1" in dependencies
    assert set(workflow["on"]) == {"workflow_dispatch"}
    assert workflow["permissions"] == {"contents": "read", "actions": "read"}
    publish = workflow["jobs"]["publish"]
    assert publish["environment"] == "release"
    assert publish["if"] == f"inputs.mode == 'publish' && github.ref == 'refs/tags/{TAG}'"
    verify = workflow["jobs"]["verify"]
    assert set(re.findall(r"github\.ref == '([^']+)'", verify["if"])) == {
        f"refs/heads/{policy.SOURCE_BRANCH}",
        "refs/heads/release/c-sdk-readiness",
        f"refs/tags/{TAG}",
    }
    assert workflow["concurrency"]["group"] == (
        f"c-release-{policy.VERSION}-${{{{ inputs.mode }}}}"
    )
    assert verification_steps[-1]["with"]["name"] == policy.VERIFY_ARTIFACT
    assert publish["steps"][-1]["with"]["name"] == f"c-release-promotion-{policy.VERSION}"
    assert publish["permissions"] == {"contents": "write", "actions": "read", "id-token": "write"}
    assert all(job["runs-on"] == "ubuntu-24.04" for job in workflow["jobs"].values())
    source = json.dumps(publish)
    for forbidden in (
        "cargo ",
        "npm ",
        "uv ",
        " seal ",
        " capture ",
        "--clobber",
        "release create",
        "release edit",
    ):
        assert forbidden not in source
    assert "--verify-run" in source
    assert policy.selected_policy()["verification_steps"] == {
        step["name"]: "success" for step in workflow["jobs"]["verify"]["steps"]
    }


def test_sealing_preserves_all_accepted_archive_bytes(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    audit = importlib.import_module("audit_full_c_artifact")
    monkeypatch.setattr(promotion, "control", lambda: (SOURCE, TREE, policy.selected_policy()))
    monkeypatch.setenv("GITHUB_RUN_ID", "123")
    inputs = tmp_path / "inputs"
    inputs.mkdir()
    artifacts = {}
    for artifact, names in policy.ARTIFACTS.items():
        directory = inputs / artifact
        directory.mkdir()
        for name in names:
            (directory / name).write_bytes(b"immutable accepted bytes: " + name.encode())
        artifacts[artifact] = {
            "files": [promotion.record(directory / name) for name in sorted(names)]
        }
    for name in ("ci-run.json", "ci-jobs.json", "artifacts.json"):
        (inputs / name).write_text("{}")
    promotion.write(
        inputs / "capture.json",
        {
            "source": SOURCE,
            "tree": TREE,
            "ci_run": 456,
            "artifacts": artifacts,
            "policy_sha256": promotion.digest(policy.POLICY),
        },
    )
    reports = tmp_path / "reports"
    for version, bindings in audit.REPORT_BINDINGS.items():
        (reports / version).mkdir(parents=True)
        for binding in bindings:
            (reports / version / f"{binding}.json").write_text("{}")
    calls: list[dict[str, Any]] = []

    def accepted_audit(**arguments: Any) -> tuple[dict[str, Any], str]:
        calls.append(arguments)
        return {
            "source_commit": SOURCE,
            "authority_state": "accepted-artifact",
            "artifact_set_id": "sha256:" + "d" * 64,
        }, "Accepted audit\n"

    monkeypatch.setattr(audit, "audit", accepted_audit)
    output = tmp_path / "sealed"
    promotion.seal(inputs, reports, output)
    assert len(calls) == 1
    assert set(calls[0]) == {
        "reports_root",
        "acceptance_path",
        "provider",
        "live",
        "cli",
        "runtime",
        "generated",
        "security_evidence",
    }
    for original, public in policy.PUBLIC_FILES.items():
        assert (output / public).read_bytes() == b"immutable accepted bytes: " + original.encode()
    promotion.validate_receipt(output, source=SOURCE, tree=TREE, verify_run=123)


@pytest.mark.parametrize(
    ("prerelease", "message", "requests"),
    [
        (policy.PRERELEASE, "bytes conflict", 2),
        (not policy.PRERELEASE, "Wrong release draft", 1),
    ],
)
def test_conflicting_draft_stops_before_signing_or_upload(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    prerelease: bool,
    message: str,
    requests: int,
) -> None:
    monkeypatch.setattr(promotion, "control", lambda **_: (SOURCE, TREE, policy.selected_policy()))
    payloads = tmp_path / policy.VERIFY_ARTIFACT
    payloads.mkdir()
    accepted_receipt(payloads)
    files = sorted([*policy.PUBLIC_FILES.values(), policy.EVIDENCE, policy.RECEIPT])
    promotion.write(
        payloads / policy.PROMOTION,
        {
            "source": SOURCE,
            "tree": TREE,
            "policy_sha256": promotion.digest(policy.POLICY),
            "tag_object": "c" * 40,
            "files": [promotion.record(payloads / name) for name in files],
        },
    )
    reference = {"ref": f"refs/tags/{TAG}", "object": {"type": "tag", "sha": "c" * 40}}
    tag = {
        "sha": "c" * 40,
        "tag": TAG,
        "object": {
            "type": "commit",
            "sha": SOURCE,
            "url": f"https://api.github.com/repos/ds1sqe/type-bridge/git/commits/{SOURCE}",
        },
    }
    monkeypatch.setattr(
        promotion, "api", lambda endpoint, _: reference if endpoint.startswith("git/ref/") else tag
    )
    conflicting = b"different accepted destination bytes"
    release = {
        "id": 999,
        "draft": True,
        "prerelease": prerelease,
        "tag_name": TAG,
        "target_commitish": SOURCE,
        "body": "Ordinary release",
        "assets": [
            {
                "id": 88,
                "name": files[0],
                "size": len(conflicting),
                "digest": "sha256:" + hashlib.sha256(conflicting).hexdigest(),
            }
        ],
    }
    calls: list[list[str]] = []

    def command(arguments: list[str], *, output: Path | None = None) -> str:
        calls.append(arguments)
        assert arguments[:2] == ["gh", "api"]
        if output is None:
            assert "--paginate" in arguments
            return json.dumps([[release]])
        output.write_bytes(conflicting)
        return ""

    monkeypatch.setattr(promotion, "command", command)
    with pytest.raises(promotion.PromotionError, match=message):
        promotion.publish(tmp_path)
    assert len(calls) == requests


@pytest.mark.parametrize("field", ["header_sha256", "exports", "version"])
def test_policy_refuses_stale_abi_contract(tmp_path: Path, monkeypatch, field: str) -> None:
    contract = json.loads((ROOT / "tests/contracts/c-abi.json").read_text())
    header = tmp_path / contract["header"]
    header.parent.mkdir(parents=True)
    header.write_bytes((ROOT / contract["header"]).read_bytes())
    contract[field] = [] if field == "exports" else "stale"
    path = tmp_path / "tests/contracts/c-abi.json"
    path.parent.mkdir(parents=True)
    path.write_text(json.dumps(contract))
    monkeypatch.setattr(policy, "ROOT", tmp_path)
    with pytest.raises(ValueError, match="disagrees with the public header"):
        policy.abi_contract()


def test_ci_consumes_exact_current_c_artifact_names() -> None:
    source = policy.CI.read_text()
    runtime_names = set(re.findall(r"type-bridge-c-runtime-abi-[\w.-]+\.tar\.gz", source))
    generated_names = set(re.findall(r"tb_sdk\w*-c-[0-9a-f]+\.tar\.gz", source))
    assert runtime_names == {policy.RUNTIME}
    assert generated_names == {policy.GENERATED}
