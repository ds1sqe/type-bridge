"""Python half of ``tests/contracts/error-codes.json``.

``type_bridge_core/error_codes.py`` is rendered from the core code table's
JSON; the test fails when they differ. Run with
``TYPE_BRIDGE_UPDATE_ERROR_CODES=1`` to rewrite the module.
"""

import json
import os
import typing
from pathlib import Path

from type_bridge_core import error_codes

ROOT = Path(__file__).parents[3]
CORPUS = json.loads((ROOT / "tests" / "contracts" / "error-codes.json").read_text())
MODULE = ROOT / "type-bridge-core" / "python" / "type_bridge_core" / "error_codes.py"


def _literal(name: str, values: list[str]) -> str:
    members = "".join(f'    "{value}",\n' for value in values)
    return f"type {name} = Literal[\n{members}]\n"


def _rendered() -> str:
    return (
        '"""The TypeBridge error categories and codes.\n\n'
        "Rendered from ``tests/contracts/error-codes.json`` by\n"
        "``tests/unit/core_engine/test_error_codes.py``; do not edit.\n"
        '"""\n\n'
        "from typing import Literal\n\n"
        + _literal("ErrorCategory", CORPUS["categories"])
        + "\n"
        + _literal("ErrorCode", [entry["code"] for entry in CORPUS["codes"]])
    )


def test_error_codes_module_is_rendered_from_the_core_table() -> None:
    rendered = _rendered()
    if os.environ.get("TYPE_BRIDGE_UPDATE_ERROR_CODES"):
        MODULE.write_text(rendered)
        return
    assert MODULE.read_text() == rendered, (
        "type_bridge_core/error_codes.py is stale; rerun with TYPE_BRIDGE_UPDATE_ERROR_CODES=1"
    )


def test_python_categories_and_codes_equal_the_core_table() -> None:
    assert list(typing.get_args(error_codes.ErrorCategory.__value__)) == CORPUS["categories"]
    assert list(typing.get_args(error_codes.ErrorCode.__value__)) == [
        entry["code"] for entry in CORPUS["codes"]
    ]
