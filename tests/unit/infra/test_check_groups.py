"""The parallel source-check groups cover each gate in the default run exactly once."""

import subprocess
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]


def gates(scope: str) -> list[str]:
    # Exercise the actual dispatch and stage ordering without running builds.
    script = """
        source scripts/check.sh
        run_step() { printf 'gate=%s\\n' "$1"; }
        run_scope "$1"
    """
    result = subprocess.run(
        ["bash", "-c", script, "check", scope], cwd=ROOT, text=True, capture_output=True, check=True
    )
    return [
        line.removeprefix("gate=")
        for line in result.stdout.splitlines()
        if line.startswith("gate=")
    ]


def test_parallel_groups_partition_all_source_gates() -> None:
    expected = gates("all")
    grouped = {
        scope: gates(scope)
        for scope in ("stable-docs", "msrv-docs", "rust-tests", "remaining-source")
    }
    assert grouped["stable-docs"] == ["first-party public Cargo docs"]
    assert grouped["msrv-docs"] == ["first-party public Cargo docs on MSRV 1.88"]
    assert grouped["rust-tests"] == ["cargo test --all-targets"]
    assert len(expected) == len(set(expected))
    assert Counter(name for group in grouped.values() for name in group) == Counter(expected)
