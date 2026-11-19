from pathlib import Path

from scripts.ci.check_public_any import inventory


def test_imported_private_bases_expose_only_inherited_public_annotations(tmp_path: Path) -> None:
    package = tmp_path / "sample"
    package.mkdir()
    base = package / "_runtime.pyi"
    base.write_text(
        "from typing import Any\n"
        "class _Base[T]:\n"
        "    def value(self) -> Any: ...\n"
        "class _Unused:\n"
        "    def unrelated(self) -> Any: ...\n"
    )
    (package / "_middle.pyi").write_text(
        "from . import _runtime as native\nclass _Middle(native._Base[int]): ...\n"
    )
    (package / "__init__.pyi").write_text(
        "from sample._middle import _Middle as Parent\nclass Public(Parent): ...\n"
    )
    assert inventory(package) == {"annotation generated/_runtime.pyi _Base.value.return": 1}
