"""Every code TypeBridge raises is in ``tests/contracts/error-codes.json``.

A source scan, chosen over a runtime check because test fixtures raise
made-up codes on purpose: it reads the literal codes at the raise sites of
the runtime crates and the Python and TypeScript runtimes and fails on a
code the table does not list. It also refuses an ``integrity`` constructor
given an input code without ``.stored_value()``: a database value that breaks
an input rule is ``stored_value_constraint_violation``.

It sees literal codes only; a code assembled at run time is outside it.
"""

import json
import re
from collections.abc import Iterator
from pathlib import Path

ROOT = Path(__file__).parents[3]
TABLE = {
    entry["code"]: entry["category"]
    for entry in json.loads((ROOT / "tests/contracts/error-codes.json").read_text())["codes"]
}

# Build-time emitter diagnostics are not SDK refusals.
SKIPPED_CRATES = ("schema-codegen",)
# Literals the patterns catch that are not codes.
NOT_CODES = frozenset({"datetime_tz", "invalid_plan", "projection_evidence"})
# Functions whose leading string arguments are not a code and a message.
NOT_RAISES = frozenset(
    {
        "assert_eq",
        "contains",
        "detail",
        "ends_with",
        "field",
        "format",
        "get",
        "insert",
        "json",
        "matches",
        "name",
        "new_name",
        "push_str",
        "replace",
        "starts_with",
        "text_detail",
        "try_with_detail",
        "with_detail",
        "with_static_detail",
        "with_text",
    }
)
EXPLICIT = re.compile(
    r"\b(?:sdk_code|static_code|code|DiagnosticCode::new|SdkDiagnosticCode::new|refusal)"
    r'\(\s*"([a-z][a-z0-9_]*)"'
)
PAIRED = re.compile(
    r'\b([a-z_][a-z0-9_]*)\(\s*(?:[A-Za-z_][\w:.]*,\s*)?"([a-z][a-z0-9]*(?:_[a-z0-9]+)+)",\s*"'
)
HOST = re.compile(
    r'(?:tableError\(|\b_error\(\s*|TypeBridgeError\(\s*"[a-z_]+",\s*)"([a-z][a-z0-9_]*)"'
)
TEST_MODULE = re.compile(r"^#\[cfg\(test\)\]\s*\n\s*(?:pub(?:\(crate\))? )?mod ", re.M)


def _rust_sources() -> Iterator[tuple[str, str]]:
    for path in sorted((ROOT / "type-bridge-core/crates").rglob("*.rs")):
        relative = path.relative_to(ROOT).as_posix()
        crate = relative.split("/")[2]
        if (
            crate in SKIPPED_CRATES
            or "/tests/" in relative
            or relative.endswith("tests.rs")
            or "/benches/" in relative
            or "/examples/" in relative
        ):
            continue
        text = path.read_text()
        test_module = TEST_MODULE.search(text)
        yield relative, text[: test_module.start()] if test_module else text


def _host_sources() -> Iterator[tuple[str, str]]:
    for pattern in (
        "type_bridge/**/*.py",
        "type-bridge-core/python/type_bridge_core/*.py",
        "type-bridge-core/crates/node/typescript/*.ts",
        "type-bridge-core/crates/schema-codegen/src/python/*.py",
        "type-bridge-core/crates/schema-codegen/src/typescript/*.ts",
    ):
        for path in sorted(ROOT.glob(pattern)):
            yield path.relative_to(ROOT).as_posix(), path.read_text()


def test_every_raised_code_is_in_the_table() -> None:
    missing: dict[str, str] = {}
    for relative, text in _rust_sources():
        codes = [match.group(1) for match in EXPLICIT.finditer(text)]
        codes += [
            match.group(2) for match in PAIRED.finditer(text) if match.group(1) not in NOT_RAISES
        ]
        for code in codes:
            if code not in TABLE and code not in NOT_CODES:
                missing.setdefault(code, relative)
    for relative, text in _host_sources():
        for match in HOST.finditer(text):
            if match.group(1) not in TABLE:
                missing.setdefault(match.group(1), relative)
    assert missing == {}, "raised codes missing from the table: " + ", ".join(
        f"{code} ({where})" for code, where in sorted(missing.items())
    )


def test_integrity_constructors_turn_input_codes_into_stored_values() -> None:
    offenders = []
    for relative, text in _rust_sources():
        for match in PAIRED.finditer(text):
            function, code = match.groups()
            if not function.startswith("integrity") or TABLE.get(code) != "invalid_input":
                continue
            call_end = text.find(";", match.end())
            if ".stored_value()" not in text[match.end() : call_end]:
                offenders.append(f"{code} ({relative})")
    assert offenders == []
