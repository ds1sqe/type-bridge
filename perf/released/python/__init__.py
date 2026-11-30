"""Isolated benchmark workers and their explicit source-module loader."""

import hashlib
import importlib.util
import sys
from pathlib import Path
from types import ModuleType


def load_module(path: Path, name: str | None = None) -> ModuleType:
    """Load the selected source, without adding generic names to sys.path."""
    source = path.resolve()
    if source.is_dir():
        source /= "__init__.py"
    name = name or "_tb_perf_" + hashlib.sha256(str(source).encode()).hexdigest()
    if existing := sys.modules.get(name):
        if existing.__file__ is None or Path(existing.__file__).resolve() != source:
            raise ImportError(f"benchmark module {name!r} is already loaded from another path")
        return existing
    spec = importlib.util.spec_from_file_location(name, source)
    if spec is None or spec.loader is None:
        raise ImportError(f"cannot load benchmark module from {source}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    try:
        spec.loader.exec_module(module)
    except BaseException:
        sys.modules.pop(name, None)
        raise
    return module


def load_models(path: Path, name: str, version: str) -> ModuleType:
    """Use the comparison API shipped by this wheel and generated package."""
    package = load_module(path, name)
    entry = f"{name}._legacy"
    if version != "head" and importlib.util.find_spec(entry) is None:
        return package
    return importlib.import_module(entry)
