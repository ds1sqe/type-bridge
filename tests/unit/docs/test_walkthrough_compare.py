"""The walkthrough comparator must preserve statement and identity differences."""

from __future__ import annotations

import importlib.util
import json
from copy import deepcopy
from pathlib import Path

import pytest

PATH = Path(__file__).parents[3] / "examples/walkthrough/compare.py"
SPEC = importlib.util.spec_from_file_location("walkthrough_compare", PATH)
assert SPEC is not None and SPEC.loader is not None
compare = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(compare)


def test_iid_normalization_preserves_references_and_user_values() -> None:
    assert compare.normalize({"iid": "0xaa", "buyer_iid": "0xaa", "name": "0xaa"}) == {
        "iid": "iid:0",
        "buyer_iid": "iid:0",
        "name": "0xaa",
    }
    assert compare.normalize([{"iid": "0xaa"}, {"iid": "0xbb"}]) != compare.normalize(
        [{"iid": "0xaa"}, {"iid": "0xaa"}]
    )


def test_comparison_rejects_typeql_and_hydration_changes() -> None:
    first = {
        "purchase": {
            "plan": [{"pipeline": [{"kind": "insert"}]}],
            "explain": ["insert $x isa item;"],
            "models": [{"iid": "0xaa", "stock": 4}],
        }
    }
    second = deepcopy(first)
    second["purchase"]["models"][0]["iid"] = "0xbb"
    compare.compare({"python": first, "typescript": second})
    second["purchase"]["explain"][0] += " "
    with pytest.raises(ValueError, match="purchase/explain"):
        compare.compare({"python": first, "typescript": second})
    second = deepcopy(first)
    second["purchase"]["plan"][0]["pipeline"][0]["kind"] = "put"
    with pytest.raises(ValueError, match="purchase/plan"):
        compare.compare({"python": first, "typescript": second})
    second = deepcopy(first)
    second["purchase"]["models"][0]["stock"] = 5
    with pytest.raises(ValueError, match="purchase/models"):
        compare.compare({"python": first, "typescript": second})


def test_transcript_rejects_missing_steps(tmp_path: Path) -> None:
    path = tmp_path / "python.jsonl"
    path.write_text(json.dumps({"case": "purchase", "step": "call", "value": "insert()"}))
    with pytest.raises(ValueError, match="steps must be"):
        compare.read(path)


def test_comparison_compares_raw_answers_after_iid_normalization() -> None:
    first = {"raw_unchecked": {"call": "", "unchecked": "", "raw": [{"iid": "0xaa", "n": 4}]}}
    second = deepcopy(first)
    second["raw_unchecked"]["raw"][0]["iid"] = "0xbb"
    compare.compare({"python": first, "typescript": second})
    second["raw_unchecked"]["raw"][0]["n"] = 5
    with pytest.raises(ValueError, match="raw_unchecked/raw differs"):
        compare.compare({"python": first, "typescript": second})


def test_page_checks_exact_statement_bytes_and_rejects_missing_or_duplicate_blocks(
    tmp_path: Path,
) -> None:
    case = {
        "purchase": {
            "call": "Item.insert(sku='I1')",
            "plan": [{"bindings": []}],
            "explain": ["insert $x isa item;\nfetch { $x.* };"],
            "models": [{"iid": "0xaa", "stock": 4}],
        }
    }
    transcripts = {"python": case, "c": deepcopy(case)}
    blocks = compare.page_blocks(transcripts)
    page = "\n\n".join(
        f"<!-- walkthrough:{marker} -->\n```{language}\n{value}\n```"
        for marker, (language, value) in blocks.items()
    )
    path = tmp_path / "page.md"
    path.write_text(page)
    compare.check_page(path, transcripts)
    compare.check_page(path, {"python": case})
    guide, records = tmp_path / "guide", tmp_path / "development"
    guide.mkdir()
    records.mkdir()
    python_block = (
        f"<!-- walkthrough:purchase:call:python -->\n```python\n{case['purchase']['call']}\n```"
    )
    link = "[Python producer calls](../development/walkthrough-python.md)"
    (guide / "worked.md").write_text(page.replace(python_block, link))
    record = records / "walkthrough-python.md"
    record.write_text(python_block)
    compare.check_page(guide / "worked.md", transcripts)
    record.write_text(python_block.replace("I1", "I2"))
    with pytest.raises(ValueError, match="differs byte for byte"):
        compare.check_page(guide / "worked.md", transcripts)
    for changed, message in [
        (page.replace("insert $x isa item;", "insert  $x isa item;"), "differs byte for byte"),
        (page.replace('"bindings": []', '"bindings": [ ]'), "differs byte for byte"),
        (page.replace("walkthrough:purchase:plan", "unmarked:purchase:plan"), "missing page block"),
        (page + "\n" + page, "duplicate page block"),
        (page.replace("\n", "\r\n"), "missing page block"),
    ]:
        path.write_bytes(changed.encode())
        with pytest.raises(ValueError, match=message):
            compare.check_page(path, transcripts)
