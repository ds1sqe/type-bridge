"""Guard reviewed Any annotations in the SDK, native stub, and generated Python package."""

from __future__ import annotations

import argparse
import ast
import json
import re
import subprocess
import sys
from collections import Counter
from collections.abc import Iterator
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ALLOWLIST = Path(__file__).with_name("public_any_allowlist.json")
TEMPLATES = ROOT / "type-bridge-core/crates/schema-codegen/src/python"
NATIVE = ROOT / "type-bridge-core/python/type_bridge_core/__init__.pyi"


def annotations(path: Path, label: str) -> Counter[str]:
    tree = ast.parse(path.read_text())
    names = {"Any"}
    for entry in ast.walk(tree):
        if isinstance(entry, ast.ImportFrom) and entry.module in {"typing", "typing_extensions"}:
            names.update(a.asname or a.name for a in entry.names if a.name == "Any")
    # Public classes expose inherited methods even when the defining mixin is private.
    classes = {node.name: node for node in ast.walk(tree) if isinstance(node, ast.ClassDef)}
    visible = {name for name in classes if not name.startswith("_")}
    pending = list(visible)
    while pending:
        for base in classes[pending.pop()].bases:
            parent = base.value if isinstance(base, ast.Subscript) else base
            if isinstance(parent, ast.Name) and parent.id in classes and parent.id not in visible:
                visible.add(parent.id)
                pending.append(parent.id)
    result: Counter[str] = Counter()

    def occurrences(node: ast.expr | None) -> int:
        if node is None:
            return 0
        count = 0
        for child in ast.walk(node):
            if (isinstance(child, ast.Name) and child.id in names) or (
                isinstance(child, ast.Attribute) and child.attr == "Any"
            ):
                count += 1
            elif isinstance(child, ast.Constant) and isinstance(child.value, str):
                try:
                    nested = ast.parse(child.value, mode="eval").body
                except SyntaxError:
                    continue
                count += occurrences(nested)
        return count

    def assignment_value(value: ast.expr) -> ast.expr | None:
        if isinstance(value, ast.Call):
            if ast.unparse(value.func).split(".")[-1] in {"TypeVar", "TypeAliasType"}:
                # The first argument names the declaration, not a referenced type.
                return ast.Tuple(
                    elts=[*value.args[1:], *(kw.value for kw in value.keywords)], ctx=ast.Load()
                )
        elif isinstance(value, (ast.Name, ast.Subscript, ast.Attribute, ast.BinOp)):
            return value
        return None

    def declarations(body: list[ast.stmt]) -> Iterator[tuple[str, ast.expr | None]]:
        for node in body:
            if isinstance(node, ast.TypeAlias):
                yield node.name.id, node.value
            elif isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and node.name.startswith(
                "_"
            ):
                for arg in [
                    *node.args.posonlyargs,
                    *node.args.args,
                    *node.args.kwonlyargs,
                    node.args.vararg,
                    node.args.kwarg,
                ]:
                    if arg is not None:
                        yield node.name, arg.annotation
                yield node.name, node.returns
            elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
                yield node.target.id, node.annotation
                if ast.unparse(node.annotation).split(".")[-1] == "TypeAlias":
                    yield node.target.id, node.value
            elif isinstance(node, ast.Assign):
                for target in node.targets:
                    if isinstance(target, ast.Name):
                        yield target.id, assignment_value(node.value)
            elif isinstance(node, ast.If):
                yield from declarations(node.body)
                yield from declarations(node.orelse)

    aliases = list(declarations(tree.body))
    while additions := {
        name for name, value in aliases if name not in names and occurrences(value)
    }:
        names.update(additions)

    def check(node: ast.expr | None, symbol: str) -> None:
        if count := occurrences(node):
            result[f"annotation {label} {symbol}"] += count

    def visit(body: list[ast.stmt], prefix: str) -> None:
        for node in body:
            if isinstance(node, (ast.If, ast.Try)):
                visit(node.body, prefix)
                visit(node.orelse, prefix)
                if isinstance(node, ast.Try):
                    visit(node.finalbody, prefix)
                    for handler in node.handlers:
                        visit(handler.body, prefix)
            elif isinstance(node, ast.ClassDef) and node.name in visible:
                visit(node.body, prefix + node.name + ".")
            elif isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                if node.name.startswith("_") and not node.name.endswith("__"):
                    continue
                name = prefix + node.name
                if prefix and node.name == "__init__":
                    for item in ast.walk(node):
                        if isinstance(item, ast.AnnAssign) and isinstance(
                            item.target, ast.Attribute
                        ):
                            target = item.target
                            if (
                                isinstance(target.value, ast.Name)
                                and target.value.id == "self"
                                and not target.attr.startswith("_")
                            ):
                                check(item.annotation, prefix + target.attr)
                args = node.args
                for arg in [
                    *args.posonlyargs,
                    *args.args,
                    *args.kwonlyargs,
                    args.vararg,
                    args.kwarg,
                ]:
                    if arg is not None:
                        check(arg.annotation, f"{name}.{arg.arg}")
                check(node.returns, f"{name}.return")
            elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
                if not node.target.id.startswith("_"):
                    check(node.annotation, prefix + node.target.id)
                    if ast.unparse(node.annotation).split(".")[-1] == "TypeAlias":
                        check(node.value, prefix + node.target.id)
            elif isinstance(node, ast.TypeAlias) and not node.name.id.startswith("_"):
                check(node.value, prefix + node.name.id)
            elif isinstance(node, ast.Assign):
                for target in node.targets:
                    if isinstance(target, ast.Name) and not target.id.startswith("_"):
                        check(assignment_value(node.value), prefix + target.id)

    visit(tree.body, "")
    return result


def inventory(generated: Path | None) -> Counter[str]:
    result: Counter[str] = Counter()
    if generated is not None:
        for stub in sorted(generated.rglob("*.pyi")):
            result.update(annotations(stub, "generated/" + stub.relative_to(generated).as_posix()))
        if not (generated / "_runtime.pyi").is_file():
            raise ValueError(f"missing freshly generated package stubs in {generated}")
        return result
    for path in [
        *sorted((ROOT / "type_bridge").rglob("*.py")),
        *sorted((ROOT / "type_bridge").rglob("*.pyi")),
        NATIVE,
    ]:
        result.update(annotations(path, path.relative_to(ROOT).as_posix()))
    for fixture in (
        "tests/typing/public_surface.py",
        "type-bridge-core/crates/schema-codegen/tests/typescript_acceptance/negative.ts",
    ):
        source = (ROOT / fixture).read_text()
        # Pin the expression as well as its marker. Python probes can span lines.
        expressions = {}
        if fixture.endswith(".py"):
            expressions = {
                node.end_lineno: ast.unparse(node.value)
                for node in ast.walk(ast.parse(source))
                if isinstance(node, ast.Expr) and isinstance(node.value, ast.Call)
            }
        for number, line in enumerate(source.splitlines(), 1):
            if match := re.search(r"(?:#|//) known-gap: ([a-z-]+)$", line):
                code = (
                    expressions.get(number, "")
                    if fixture.endswith(".py")
                    else line[: match.start()].strip()
                )
                if not code or code.startswith(("//", "/*")):
                    continue
                result[f"probe {fixture} {match[1]} {code}"] += 1
    lint = subprocess.run(
        [
            "ruff",
            "check",
            "--select",
            "ANN401",
            "--output-format",
            "json",
            "type_bridge",
            str(TEMPLATES),
        ],
        cwd=ROOT,
        text=True,
        capture_output=True,
        check=False,
    )
    if lint.returncode not in (0, 1):
        raise RuntimeError(lint.stderr)
    for finding in json.loads(lint.stdout):
        path = Path(finding["filename"])
        line = finding["location"]["row"]
        tree = ast.parse(path.read_text())
        owners = sorted(
            (
                node
                for node in ast.walk(tree)
                if isinstance(node, (ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef))
                and node.lineno <= line <= (node.end_lineno or node.lineno)
            ),
            key=lambda node: node.lineno,
        )
        symbol = ".".join(node.name for node in owners)
        result[f"ANN401 {path.relative_to(ROOT)} {symbol} {finding['message']}"] += 1
    return result


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--generated", type=Path)
    args = parser.parse_args()
    actual = inventory(args.generated)
    entries = json.loads(ALLOWLIST.read_text())
    expected = Counter(
        {
            key: row["count"]
            for key, row in entries.items()
            if key.startswith("annotation generated/") == (args.generated is not None)
        }
    )
    for key, value in entries.items():
        if not value["owner"].startswith("11."):
            raise ValueError(f"missing owner minor for {key}")
    for label, difference in [("new", actual - expected), ("stale", expected - actual)]:
        for key, count in sorted(difference.items()):
            print(f"{label}: {key} ({count})", file=sys.stderr)
    categories: Counter[str] = Counter()
    for key, count in actual.items():
        categories[key.split()[0]] += count
    print("Reviewed public typing inventory:", dict(sorted(categories.items())))
    if actual != expected:
        print(
            "Review scripts/ci/public_any_allowlist.json: count pins occurrences and owner names the fixing minor. "
            "Reduce count or remove the entry when fixed. Remove a fixed TS known-gap probe entry "
            "and pin its expected diagnostic in negative.ts.",
            file=sys.stderr,
        )
    return int(actual != expected)


if __name__ == "__main__":
    raise SystemExit(main())
