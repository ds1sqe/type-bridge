"""The shared snippet must cover the whole breaking-change inventory."""

import re
import subprocess
import sys
import tomllib

import pytest

from scripts.ci.check_upgrade_guide import (
    END,
    INCLUDE,
    ROOT,
    START,
    check,
    check_release_date,
    fenced_blocks,
)

VERSION = tomllib.loads((ROOT / "scripts/ci/cargo_release_inventory.toml").read_text())[
    "release-version"
]


def test_repository_upgrade_guide_covers_every_breaking_entry() -> None:
    assert (
        check(
            (ROOT / "CHANGELOG.md").read_text(),
            (ROOT / "docs/guide/upgrade-3.0.md").read_text(),
        )
        > 0
    )


@pytest.mark.parametrize("extra", ["- Unshared change\n", "\n- Unshared change"])
def test_entries_outside_shared_snippet_are_rejected(extra: str) -> None:
    snippet = f"{START}\n- Shared change\n{END}"
    breaking = extra + snippet if extra.startswith("-") else snippet + extra
    with pytest.raises(AssertionError, match="outside shared snippet"):
        check(f"## [3.0.0] - Unreleased\n### Breaking\n{breaking}", INCLUDE)


def test_missing_guide_include_is_rejected() -> None:
    with pytest.raises(AssertionError, match="complete shared snippet"):
        check(f"## [3.0.0] - Unreleased\n### Breaking\n{START}\n- Change\n{END}", "")


@pytest.mark.parametrize("published", ["Unreleased", "2026-02-30", "2026-1-02"])
def test_publication_rejects_undated_or_invalid_changelog(published: str) -> None:
    changelog = f"## [3.0.0] - {published}\n### Breaking\n{START}\n- Change\n{END}"
    with pytest.raises((AssertionError, ValueError)):
        check(changelog, INCLUDE, release=True, version="3.0.0")


def test_publication_accepts_dated_changelog() -> None:
    changelog = f"## [3.0.0] - 2026-11-16\n### Breaking\n{START}\n- Change\n{END}"
    assert check(changelog, INCLUDE, release=True, version="3.0.0") == 1


def test_release_date_checks_selected_version_instead_of_previous_release() -> None:
    changelog = "## [3.1.0] - Unreleased\n\n## [3.0.0] - 2026-11-16\n"
    with pytest.raises(ValueError, match="release 3.1.0"):
        check_release_date(changelog, "3.1.0")
    check_release_date(changelog.replace("[3.1.0] - Unreleased", "[3.1.0] - 2026-12-01"), "3.1.0")


def test_a_dated_prerelease_does_not_release_the_stable_version() -> None:
    changelog = (
        f"## [3.0.0] - Unreleased\n### Breaking\n{START}\n- Change\n{END}\n"
        "\n## [3.0.0-rc0] - 2026-12-23\nInstallable preview.\n"
    )
    assert check(changelog, INCLUDE, release=True, version="3.0.0-rc0") == 1
    with pytest.raises(ValueError, match="release 3.0.0 changelog"):
        check(changelog, INCLUDE, release=True, version="3.0.0")


def test_release_date_is_enforced_with_python_optimization() -> None:
    result = subprocess.run(
        [
            sys.executable,
            "-O",
            "-c",
            "from scripts.ci.check_upgrade_guide import check_release_date; "
            "check_release_date('## [3.1.0] - Unreleased\\n', '3.1.0')",
        ],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    assert result.returncode != 0
    assert "must have a publication date" in result.stderr


@pytest.mark.skipif("-" not in VERSION, reason="only a prerelease leaves 3.0.0 unreleased")
def test_prerelease_source_does_not_date_the_stable_version() -> None:
    with pytest.raises(ValueError, match="release 3.0.0 changelog"):
        check_release_date((ROOT / "CHANGELOG.md").read_text(), "3.0.0")


def test_public_install_commands_name_the_release_version() -> None:
    """An unpinned command installs 2.3.4, and `:latest` is another server."""
    pages = [
        ROOT / "README.md",
        ROOT / "docs/SKILL.md",
        ROOT / f".github/release/notes-{VERSION}.md",
        *(ROOT / "docs/getting-started").glob("*.md"),
        *(ROOT / "docs/guide").glob("*.md"),
        *(ROOT / "type-bridge-core/crates").glob("*/README.md"),
    ]
    python_version = VERSION.replace("-rc", "rc")
    command = re.compile(
        r"(?:pip install|uv add|npm install|cargo add|cargo install|gh release download)\b.*"
        r"type-bridge"
    )
    seen = 0
    for page in pages:
        if page.name in ("upgrade-2.3.md", "upgrade-v2.md"):
            continue
        for block in fenced_blocks(page, "bash"):
            for line in filter(command.search, block.splitlines()):
                expected = f"=={python_version}" if re.search(r"pip |uv ", line) else VERSION
                assert re.search(rf"{re.escape(expected)}(?![\w.])", line), f"{page}: {line}"
                seen += 1
        for tag in re.findall(r"ghcr\.io/ds1sqe/type-bridge-server:([\w.-]+)", page.read_text()):
            assert tag == VERSION, f"{page}: {tag}"
            seen += 1
    assert seen >= 15
