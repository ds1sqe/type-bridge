from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
CORE = HERE.parents[3]
ROOT = HERE.parents[4]
STAGE = (
    ROOT / os.environ.get("CARGO_TARGET_DIR", CORE / "target") / "schema-codegen-python-acceptance"
)
DOCUMENTED_EXAMPLES = (
    ROOT / "tests" / "contracts" / "typed_query" / "python" / "documented_examples.py"
)
MARKER = re.compile(
    r"# E: (?P<marker>[a-z][a-z0-9_]*):(?P<rule>report[A-Za-z]+(?:,report[A-Za-z]+)*)$"
)


def command(
    arguments: list[str],
    *,
    expected: int = 0,
    cwd: Path = ROOT,
    env: dict[str, str] | None = None,
) -> subprocess.CompletedProcess[str]:
    completed = subprocess.run(
        arguments,
        cwd=cwd,
        text=True,
        capture_output=True,
        check=False,
        env=env,
    )
    if completed.returncode != expected:
        raise AssertionError(
            f"command returned {completed.returncode}, expected {expected}: {arguments}\n"
            f"stdout:\n{completed.stdout}\nstderr:\n{completed.stderr}"
        )
    return completed


def pyright(
    path: Path, *, expected_exit: int, config: str = "pyrightconfig.json"
) -> dict[str, object]:
    completed = command(
        [
            "uv",
            "run",
            "pyright",
            "--outputjson",
            "--project",
            str(STAGE / config),
            str(path),
            str(STAGE / "generated_package"),
        ],
        expected=expected_exit,
    )
    return json.loads(completed.stdout)


def expected_diagnostics(path: Path) -> dict[int, tuple[str, str]]:
    expected: dict[int, tuple[str, str]] = {}
    for line_number, line in enumerate(path.read_text().splitlines()):
        match = MARKER.search(line)
        if match is not None:
            expected[line_number] = (match["marker"], match["rule"])
    if not expected:
        raise AssertionError("negative fixture has no diagnostic markers")
    return expected


def check_negative(report: dict[str, object], path: Path) -> None:
    expected = expected_diagnostics(path)
    diagnostics = report["generalDiagnostics"]
    actual: dict[int, list[str]] = {}
    for diagnostic in diagnostics:
        if Path(diagnostic["file"]).resolve() != path.resolve():
            raise AssertionError(f"unexpected diagnostic outside negative fixture: {diagnostic}")
        line = diagnostic["range"]["start"]["line"]
        actual.setdefault(line, []).append(diagnostic.get("rule", ""))
    if set(actual) != set(expected):
        raise AssertionError(f"diagnostic lines differ: expected {expected}, actual {actual}")
    for line, (marker, rule) in expected.items():
        if sorted(actual[line]) != sorted(rule.split(",")):
            raise AssertionError(
                f"marker {marker} expected exactly {rule}, received {actual[line]}"
            )


def check_root_surface() -> None:
    # Check the same retired names against the imported module and its stub.
    retired = """
        Aggregate BatchWriteResult BoundField BoundRole BoundVar Collected ExchangeConnection
        FieldToken FilterExplain FunctionCall FunctionInput FunctionRef GroupedQuery
        GroupedQueryExplain ManagerExplain NamedQuery Page Predicate ProjectedManagerComparison
        ProjectedModelFilter ProjectedModelManager ProjectedModelNotFoundError ProxyConnection
        Query QueryConnection QueryExplain QueryLimits QueryOrder QuerySession RoleToken
        SubtypeBoundVar WriteResult find_events qualifying_score IntegerCall IntegerInput integer_input query
    """.split()
    handles = command(
        [
            sys.executable,
            "-c",
            "import generated_package._legacy as old; "
            "print(' '.join(n for n in old.__all__ if n.endswith('Handle')))",
        ],
        cwd=STAGE,
    ).stdout.split()
    retired.extend(handles)
    members = [
        "manager",
        "query",
        "filter",
        "get_by_iid",
        "decode_create",
        "delete_returning",
        "delete_many_returning",
        "put_many",
        "positional",
        "page_by",
        "page",
        "query_as",
        "allow_cross_join",
        "insert_many",
        "update_many",
        "delete_many",
    ]
    resources = """
        DirectConnectionPolicy DirectTlsMode MigrationCatalog
        MIGRATION_HISTORY_RESOURCE PLAYING_FACTS PROJECTION_FINGERPRINT_JSON RUNTIME_PROJECTION_JSON
        SEMANTIC_SCHEMA_FINGERPRINT_JSON PlayerStats QueryCancellation QueryExecutionResourceLimits
        decode_archive decode_archive_controlled encode_archive encode_archive_controlled
        open_migration_catalog schema_authority
    """.split()
    command(
        [
            sys.executable,
            "-c",
            (
                "import generated_package as api\n"
                "from generated_package import models, _legacy\n"
                "from input_models import Purchase, Basket\n"
                "assert all(not hasattr(cls, 'decode_create') for cls in (Purchase, Basket))\n"
                "assert api.Person is not _legacy.Person and api.connect is not _legacy.connect\n"
                "names = {n for n in vars(models) if not n.startswith('_')}\n"
                "assert all(getattr(api, n) is getattr(models, n) for n in names)\n"
                f"assert set(api.__all__) == names.union({resources!r})\n"
                f"assert all(getattr(api, n) is getattr(_legacy, n) for n in {resources!r})\n"
                f"assert all(hasattr(_legacy, n) and not hasattr(api, n) for n in {retired!r})\n"
                f"assert not any(hasattr(api.Person, n) for n in {members!r})\n"
            ),
        ],
        cwd=STAGE,
    )
    positive = STAGE / "retained_root.py"
    positive.write_text(
        "import generated_package as api\n" + "".join(f"print(api.{name})\n" for name in resources)
    )
    pyright(positive, expected_exit=0)
    import_rules = "reportAttributeAccessIssue,reportUnknownVariableType,reportUnusedImport"
    imports = "".join(
        f"try:\n    from {module} import {name} as _{module.split('.')[-1]}_{name}  # E: removed:{import_rules}\n"
        f"except ImportError:\n    pass\nelse:\n    raise AssertionError({name!r})\n"
        for module, name in [
            *(("generated_package", n) for n in retired),
            *(
                (module, name)
                for module in ("generated_package", "generated_package._legacy")
                for name in ("CrudEvent", "CrudHook", "HookCancelled")
            ),
            ("input_models", "PurchaseDecodedCreate"),
            ("input_models.models", "PurchaseDecodedCreate"),
            ("type_bridge.model_values", "DecodedCreate"),
        ]
    )
    command([sys.executable, "-c", imports], cwd=STAGE)
    negative = STAGE / "removed_root.py"
    names = [*retired, *(f"Person.{name}" for name in members)]
    rules = "reportAttributeAccessIssue,reportUnknownArgumentType,reportUnknownMemberType"
    negative.write_text(
        "import generated_package as api\nfrom input_models import Purchase, Basket\n"
        + imports
        + f"print(Purchase.decode_create)  # E: removed:{rules}\n"
        + f"print(Basket.decode_create)  # E: removed:{rules}\n"
        + "".join(f"print(api.{name})  # E: removed:{rules}\n" for name in names)
    )
    check_negative(pyright(negative, expected_exit=1), negative)


def main() -> None:
    if shutil.which("uv") is None or shutil.which("uvx") is None:
        raise RuntimeError("required tool is unavailable: uv (including uvx)")
    fixtures = [
        HERE / "positive.py",
        HERE / "negative.py",
        HERE / "runtime_check.py",
        HERE / "fingerprint_check.py",
        HERE / "projected_parity_check.py",
        HERE / "reserved_runtime_check.py",
        HERE / "negative_standard.py",
        HERE / "step_functions.py",
        HERE / "step_writes.py",
        HERE / "step_plans.py",
        HERE / "step_purchase.py",
        DOCUMENTED_EXAMPLES,
    ]
    for fixture in fixtures:
        source = fixture.read_text()
        for forbidden in ("# type: ignore", "cast(", "# pyright:"):
            if forbidden in source:
                raise AssertionError(f"{fixture.name} contains forbidden typing escape {forbidden}")
    for fixture in (HERE / "positive.py", HERE / "runtime_check.py", DOCUMENTED_EXAMPLES):
        source = fixture.read_text()
        for forbidden in ("PlanAuthority", "declared-schema.json", ".read_bytes()"):
            if forbidden in source:
                raise AssertionError(
                    f"{fixture.name} bypasses generated embedded authority with {forbidden}"
                )

    shutil.rmtree(STAGE, ignore_errors=True)
    STAGE.mkdir(parents=True)
    for fixture in (
        "positive.py",
        "negative.py",
        "runtime_check.py",
        "fingerprint_check.py",
        "authority_rejection_check.py",
        "projected_parity_check.py",
        "reserved_runtime_check.py",
        "negative_standard.py",
        "step_functions.py",
        "step_writes.py",
        "step_plans.py",
        "step_purchase.py",
        "pyrightconfig.json",
    ):
        shutil.copy2(HERE / fixture, STAGE / fixture)
    standard_config = json.loads((HERE / "pyrightconfig.json").read_text())
    standard_config["typeCheckingMode"] = "standard"
    (STAGE / "pyrightconfig-standard.json").write_text(json.dumps(standard_config))
    parity = json.loads((HERE.parent / "operator_parity.json").read_text())
    for accepted, name in ((True, "positive.py"), (False, "negative.py")):
        with (STAGE / name).open("a") as fixture:
            fixture.write("\nfrom generated_package._legacy import PersonHandle\n\n")
            fixture.write(
                "def operator_parity(person_var: BoundVar[Person], handle: PersonHandle) -> None:\n"
            )
            for case in parity:
                if case["accept"] == accepted:
                    marker = "" if accepted else f"  # E: {case['id']}:{case['pyright']}"
                    fixture.write(f"    {case['python']}{marker}\n")
                    if recording := case.get("recording"):
                        if not accepted and "pyright" in recording:
                            marker = f"  # E: {case['id']}:{recording['pyright']}"
                        for owner in ("Person", "handle"):
                            expression = (
                                f"{owner}.{recording['python_field']}.{recording['python']}"
                            )
                            fixture.write(f"    {expression}{marker}\n")
    shutil.copy2(DOCUMENTED_EXAMPLES, STAGE / "documented_examples.py")

    command(["bash", str(ROOT / "scripts/ci/run_maturin.sh"), "develop"], cwd=CORE)

    for schema, package in (
        (HERE / "schema.yaml", "generated_package"),
        (HERE / "schema-python-step-shop.yaml", "shop"),
        (HERE / "schema-python-step-inheritance.yaml", "rv"),
        (ROOT / "tests/unit/core_engine/fixtures/pydantic-models.yaml", "input_models"),
    ):
        command(
            [
                "cargo",
                "run",
                "--quiet",
                "--manifest-path",
                str(CORE / "Cargo.toml"),
                "--package",
                "type-bridge-schema-codegen",
                "--example",
                "emit_python_acceptance",
                "--",
                str(schema),
                str(STAGE / package),
            ]
        )
    shutil.copytree(STAGE / "generated_package", STAGE / "generated_identical")
    command(
        [
            "cargo",
            "run",
            "--quiet",
            "--manifest-path",
            str(CORE / "Cargo.toml"),
            "--package",
            "type-bridge-schema-codegen",
            "--example",
            "emit_python_acceptance",
            "--",
            str(HERE / "schema-ordered.yaml"),
            str(STAGE / "generated_ordered"),
        ]
    )
    command(
        [
            "cargo",
            "run",
            "--quiet",
            "--manifest-path",
            str(CORE / "Cargo.toml"),
            "--package",
            "type-bridge-schema-codegen",
            "--example",
            "emit_python_acceptance",
            "--",
            str(HERE.parent / "fixtures" / "reserved-member-names.yaml"),
            str(STAGE / "generated_reserved"),
        ]
    )
    ordered = pyright(STAGE / "generated_ordered", expected_exit=0)
    if ordered["summary"]["errorCount"] != 0:
        raise AssertionError(f"ordered generated package Pyright failed: {ordered}")
    command(
        [
            "uv",
            "run",
            "ruff",
            "check",
            "--isolated",
            "--select",
            "F401",
            str(STAGE / "generated_ordered" / "_models.py"),
            str(STAGE / "generated_ordered" / "_models.pyi"),
        ]
    )

    variant_source = (
        (HERE / "schema.yaml")
        .read_text()
        .replace(
            "member: { card: { min: 0, max: 2 }, doc: membership player }",
            "member: { card: { min: 0, max: 3 }, doc: membership player }",
        )
    )
    if variant_source == (HERE / "schema.yaml").read_text():
        raise AssertionError("fingerprint variant did not modify the playing fact")
    variant_schema = STAGE / "schema-variant.yaml"
    variant_schema.write_text(variant_source)
    command(
        [
            "cargo",
            "run",
            "--quiet",
            "--manifest-path",
            str(CORE / "Cargo.toml"),
            "--package",
            "type-bridge-schema-codegen",
            "--example",
            "emit_python_acceptance",
            "--",
            str(variant_schema),
            str(STAGE / "generated_variant"),
        ]
    )

    projected_schema = ROOT / "tests/contracts/sdk_conformance/models/schema.yaml"
    command(
        [
            "cargo",
            "run",
            "--quiet",
            "--manifest-path",
            str(CORE / "Cargo.toml"),
            "--package",
            "type-bridge-schema-codegen",
            "--example",
            "emit_python_acceptance",
            "--",
            str(projected_schema),
            str(STAGE / "generated_projected"),
        ]
    )
    projected_source = projected_schema.read_text()
    projected_foreign_source = projected_source.replace(
        "member: { card: { min: 0, max: 2 }, doc: membership player }",
        "member: { card: { min: 0, max: 3 }, doc: membership player }",
    )
    if projected_foreign_source == projected_source:
        raise AssertionError("Projected foreign package variant did not modify one playing fact")
    projected_foreign_schema = STAGE / "projected-foreign-schema.yaml"
    projected_foreign_schema.write_text(projected_foreign_source)
    command(
        [
            "cargo",
            "run",
            "--quiet",
            "--manifest-path",
            str(CORE / "Cargo.toml"),
            "--package",
            "type-bridge-schema-codegen",
            "--example",
            "emit_python_acceptance",
            "--",
            str(projected_foreign_schema),
            str(STAGE / "generated_projected_foreign"),
        ]
    )
    external_projected_report = os.environ.get("TYPE_BRIDGE_PROJECTED_PARITY_REPORT")
    projected_report = (
        Path(external_projected_report)
        if external_projected_report is not None
        else STAGE / "projected-python-report.json"
    )
    if external_projected_report is not None:
        if not projected_report.is_absolute() or projected_report.exists():
            raise AssertionError("external Projected parity report must be absent and absolute")
    projected_environment = os.environ.copy()
    projected_environment.update(
        {
            "TYPE_BRIDGE_PROJECTED_PARITY_REPORT": str(projected_report.resolve()),
            "TYPE_BRIDGE_PROJECTED_PYTHON_PACKAGE_ROOT": str(STAGE.resolve()),
            "TYPE_BRIDGE_PROJECTED_REPOSITORY_ROOT": str(ROOT.resolve()),
        }
    )
    command(
        [sys.executable, str(STAGE / "projected_parity_check.py")],
        env=projected_environment,
    )
    command(
        [
            sys.executable,
            "-c",
            (
                "import importlib.util, pathlib, sys; "
                "path = pathlib.Path(sys.argv[1]); "
                "spec = importlib.util.spec_from_file_location('projected_comparator', path); "
                "module = importlib.util.module_from_spec(spec); "
                "sys.modules[spec.name] = module; spec.loader.exec_module(module); "
                "module._load_report(pathlib.Path(sys.argv[2]), module.load_contract())"
            ),
            str(ROOT / "scripts/ci/compare_projected_parity.py"),
            str(projected_report),
        ]
    )
    command([sys.executable, str(STAGE / "fingerprint_check.py")])
    command([sys.executable, str(STAGE / "authority_rejection_check.py")])

    for package in (
        "generated_package",
        "generated_ordered",
        "generated_variant",
        "generated_projected",
        "generated_projected_foreign",
    ):
        command(
            [
                sys.executable,
                str(ROOT / "scripts/ci/check_public_any.py"),
                "--generated",
                str(STAGE / package),
            ]
        )
    check_root_surface()
    surface = STAGE / "public_surface.py"
    shutil.copy2(ROOT / "tests/typing/public_surface.py", surface)
    pyright(surface, expected_exit=0)
    positive = pyright(STAGE / "positive.py", expected_exit=0)
    if positive["summary"]["errorCount"] != 0:
        raise AssertionError(f"positive Pyright fixture failed: {positive}")

    documented = pyright(STAGE / "documented_examples.py", expected_exit=0)
    if documented["summary"]["errorCount"] != 0:
        raise AssertionError(f"documented Pyright fixture failed: {documented}")

    negative_path = STAGE / "negative.py"
    negative = pyright(negative_path, expected_exit=1)
    check_negative(negative, negative_path)
    deprecations = {
        diagnostic["message"]
        for diagnostic in negative["generalDiagnostics"]
        if diagnostic.get("rule") == "reportDeprecated"
    }
    for replacement in ("is_missing()", "is_present()"):
        if not any(replacement in message for message in deprecations):
            raise AssertionError(f"no None comparison points to {replacement}: {deprecations}")

    step_functions = STAGE / "step_functions.py"
    check_negative(pyright(step_functions, expected_exit=1), step_functions)
    command([sys.executable, str(step_functions)])
    step_writes = STAGE / "step_writes.py"
    check_negative(pyright(step_writes, expected_exit=1), step_writes)

    pyright(STAGE / "step_purchase.py", expected_exit=0)

    step_plans = STAGE / "step_plans.py"
    check_negative(pyright(step_plans, expected_exit=1), step_plans)

    standard_path = STAGE / "negative_standard.py"
    standard = pyright(standard_path, expected_exit=1, config="pyrightconfig-standard.json")
    check_negative(standard, standard_path)

    command([sys.executable, str(STAGE / "runtime_check.py")])
    command([sys.executable, str(STAGE / "reserved_runtime_check.py")])
    print("schema-codegen Python acceptance passed")


if __name__ == "__main__":
    main()
