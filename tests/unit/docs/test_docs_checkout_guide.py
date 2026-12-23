"""Keep the published checkout examples in sync with the working programs."""

from __future__ import annotations

import ast
import re
from pathlib import Path

from scripts.ci.check_upgrade_guide import fenced_blocks

ROOT = Path(__file__).resolve().parents[3]
GUIDE = ROOT / "docs/guide/checkout.md"
INCLUDE = re.compile(r'^ *--8<-- "([^":]+):([a-z][-_0-9a-z]*)"$', re.MULTILINE)


def test_readme_runs_the_same_checkout_as_the_demo() -> None:
    (example,) = (b for b in fenced_blocks(ROOT / "README.md", "python") if "def checkout(" in b)
    demo = (ROOT / "examples/shop/python/checkout.py").read_text(encoding="utf-8")

    def checkout(source: str) -> str:
        (fn,) = (
            node
            for node in ast.parse(source).body
            if isinstance(node, ast.FunctionDef) and node.name == "checkout"
        )
        return ast.dump(fn)

    assert checkout(example) == checkout(demo)


def test_every_guide_include_names_a_section_of_an_existing_file() -> None:
    # pymdownx.snippets skips a missing file or section silently.
    includes = INCLUDE.findall(GUIDE.read_text(encoding="utf-8"))
    assert {path for path, _ in includes} == {
        "examples/shop/ts/program.ts",
        "examples/shop/rust/main.rs",
        "examples/shop/c/program.c",
    }
    for path, section in includes:
        text = (ROOT / path).read_text(encoding="utf-8")
        for marker in ("start", "end"):
            assert text.count(f"--8<-- [{marker}:{section}]") == 1, (path, section, marker)
