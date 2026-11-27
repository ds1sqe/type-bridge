"""Every code TypeBridge raises is in ``tests/contracts/error-codes.json``.

A source scan, chosen over a runtime check because test fixtures raise
made-up codes on purpose: it reads the literal codes at the raise sites of
the runtime crates and the Python and TypeScript runtimes and fails on a
code the table does not list. Test-only Rust items (``#[cfg(test)]`` and
``#[cfg(all(test, ..))]``) are cut out; everything else is scanned.

It sees literal codes only; a code assembled at run time is outside it.
An integrity refusal under an input code needs no scan:
``SdkExecutionDiagnostic::integrity`` turns it into
``stored_value_constraint_violation`` itself.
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
    # A native error whose whole reason is a code, and a generated-model
    # validation error after its path argument.
    r'|\bfrom_reason\(\s*"([a-z][a-z0-9]*(?:_[a-z0-9]+)+)"\s*\)'
    r'|\bValidationError::new\(\s*[^",;]+,\s*"([a-z][a-z0-9_]*)"'
)
PAIRED = re.compile(
    r'\b([a-z_][a-z0-9_]*)\(\s*(?:[A-Za-z_][\w:.]*,\s*)?"([a-z][a-z0-9]*(?:_[a-z0-9]+)+)",\s*"'
)
HOST = re.compile(
    r'(?:tableError\(|\b_error\(\s*|TypeBridgeError\(\s*"[a-z_]+",\s*)"([a-z][a-z0-9_]*)"'
)
TEST_ITEM = re.compile(r"#\[cfg\((?:test|all\(test\b[^\]]*)\)\]")
RAW_STRING = re.compile(r'b?r(#*)"')
CHAR_LITERAL = re.compile(r"'(?:\\.|[^\\'])'")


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
        yield relative, _without_test_items(path.read_text())


def _without_test_items(text: str) -> str:
    """Cut each test-only item: a ``mod x;`` or other declaration up to its
    ``;``, or a braced item through its matching ``}``."""
    kept, at = [], 0
    while match := TEST_ITEM.search(text, at):
        kept.append(text[at : match.start()])
        at = _item_end(text, match.end())
    kept.append(text[at:])
    return "".join(kept)


def _item_end(text: str, at: int) -> int:
    """The index after the item starting at ``at``. Strings, raw strings,
    character literals and comments do not count as braces."""
    depth = 0
    while at < len(text):
        char = text[at]
        if text.startswith("//", at):
            at = text.find("\n", at)
            at = len(text) if at < 0 else at
            continue
        if text.startswith("/*", at):
            at = text.index("*/", at) + 2
            continue
        raw = RAW_STRING.match(text, at)
        if raw and (at == 0 or not text[at - 1].isalnum()):
            at = text.index('"' + raw.group(1), raw.end()) + 1 + len(raw.group(1))
            continue
        if char == '"':
            at += 1
            while text[at] != '"':
                at += 2 if text[at] == "\\" else 1
            at += 1
            continue
        char_literal = CHAR_LITERAL.match(text, at)
        if char_literal:
            at = char_literal.end()
            continue
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth == 0:
                return at + 1
        elif char == ";" and depth == 0:
            return at + 1
        at += 1
    return at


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


def _balanced_arguments(text: str, open_paren: int) -> str:
    depth = 0
    for index in range(open_paren, len(text)):
        if text[index] == "(":
            depth += 1
        elif text[index] == ")":
            depth -= 1
            if depth == 0:
                return text[open_paren + 1 : index]
    return ""


def _emitter_validator_codes() -> Iterator[tuple[str, str]]:
    """The codes generated Rust raises through ``ValidationError::new``: the
    last snake_case literal of each call in an emitter template, or the
    literals bound to the ``{name:?}`` the call formats in."""
    for path in sorted((ROOT / "type-bridge-core/crates/schema-codegen/src").rglob("*.rs")):
        relative = path.relative_to(ROOT).as_posix()
        text = _without_test_items(path.read_text())
        for match in re.finditer(r"ValidationError::new\(", text):
            arguments = _balanced_arguments(text, match.end() - 1)
            literals = re.findall(r'\\?"([a-z][a-z0-9]*(?:_[a-z0-9]+)+)\\?"', arguments)
            if literals:
                yield literals[-1], relative
            for name in re.findall(r"\{(\w+):\?\}", arguments):
                binding = re.search(rf"let {name} = [^;]*;", text[: match.start()][-4000:], re.S)
                for code in re.findall(
                    r'"([a-z][a-z0-9]*(?:_[a-z0-9]+)+)"', binding.group(0) if binding else ""
                ):
                    yield code, relative


def test_every_raised_code_is_in_the_table() -> None:
    missing: dict[str, str] = {}
    for relative, text in _rust_sources():
        codes = [code for match in EXPLICIT.finditer(text) for code in match.groups() if code]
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
    for code, relative in _emitter_validator_codes():
        if code not in TABLE:
            missing.setdefault(code, relative)
    assert missing == {}, "raised codes missing from the table: " + ", ".join(
        f"{code} ({where})" for code, where in sorted(missing.items())
    )


def test_only_test_items_are_cut() -> None:
    source = (
        '#[cfg(test)]\nmod tests;\nfn a() { named("kept_one", "x") }\n'
        '#[cfg(all(test, feature = "typedb"))]\nmod live {\n'
        "    const BRACE: char = '}';\n"
        '    fn f() { named("cut", "{ not a brace }"); r#"}"#; } // }\n'
        "}\n"
        'fn b() { Error::from_reason("kept_two") }\n'
    )
    kept = _without_test_items(source)
    assert "cut" not in kept
    codes = [code for match in EXPLICIT.finditer(kept) for code in match.groups() if code]
    codes += [match.group(2) for match in PAIRED.finditer(kept)]
    assert sorted(codes) == ["kept_one", "kept_two"]
