"""Independent controls refuse unsafe identities and preserve complete results."""

import pytest

from perf.released.python.handwritten import control, normalize
from perf.released.python.scaling import verify_return_order, verify_returned_iids


def test_iid_proof_rejects_permuted_identities_even_when_the_sets_match():
    physical = {"a": "0x1111", "b": "0x2222"}
    valid = [{"key": "a", "iid": "0x1111"}, {"key": "b", "iid": "0x2222"}]
    verify_returned_iids(valid, physical)
    assert valid == [{"key": "a"}, {"key": "b"}]
    with pytest.raises(RuntimeError, match="different stored key"):
        verify_returned_iids(
            [{"key": "a", "iid": "0x2222"}, {"key": "b", "iid": "0x1111"}], physical
        )


def test_isolated_worker_loads_its_control_without_path_injection():
    import subprocess
    import sys
    from pathlib import Path

    worker = Path(__file__).resolve().parents[3] / "perf/released/python/scaling.py"
    subprocess.run(
        [
            sys.executable,
            "-I",
            "-c",
            "import runpy,sys; from pathlib import Path; worker=Path(sys.argv[1]); namespace=runpy.run_path(str(worker), run_name='imported'); control=namespace['load_module'](worker.with_name('handwritten.py')).control; assert callable(control); assert str(worker.parent) not in sys.path",
            str(worker),
        ],
        check=True,
        capture_output=True,
        text=True,
    )


def config(axis="table", op="filter", size=10, **values):
    return dict(axis=axis, op=op, size=size, stored=1000, width=3, **values)


def root_rows(documents, c):
    result = normalize(documents, c)
    assert isinstance(result, list)
    return result


def test_controls_select_only_needed_attributes_and_keep_actual_iids():
    assert (
        control(config(op="all"), "p-", [])[0]["typeql"]
        == 'match $e isa item; fetch {"_iid": iid($e), "attributes": {$e.*}};'
    )
    query = control(config(op="get_by_iid"), "p-", ["0x1234"])[0]["typeql"]
    assert "$e iid 0x1234;" in query and "has stock" not in query
    writes = control(
        config(axis="batch", op="update_many", size=65), "p-", [f"0x{i:04x}" for i in range(65)]
    )
    assert len(writes) == 2
    assert all("iid($e) ==" not in q["typeql"] for q in writes)
    assert all("fetch" in q["typeql"] for q in writes)
    with pytest.raises(ValueError):
        control(config(op="delete"), "p-", ["0x12; delete $other"])
    with pytest.raises(ValueError):
        control(config(op="get_by_iid"), "p-", [])


def test_multi_value_insert_and_normalization_retain_all_values():
    c = config(axis="values", op="insert_one", size=150)
    query = control(c, "p-", [])[0]
    assert "has tag 149" in query["typeql"] and query["rows"] == [["p-0", 0, 5]]
    document = {
        "_iid": "0x1234",
        "attributes": {"item-id": "p-0", "stock": 0, "price": 5, "tag": list(range(150))},
    }
    rows = root_rows([document], c)
    assert set(rows[0]["tags"]) == set(range(150)) and len(rows[0]["tags"]) == 150
    with pytest.raises(ValueError):
        normalize([document, document], c)
    document["attributes"]["stock"] = [0, 1]
    with pytest.raises(ValueError):
        normalize([document], c)


def test_role_control_proves_every_complete_player_and_selected_root():
    c = config(axis="roles", op="insert_one", size=2)
    statements = control(c, "p-", [], ["0x1111", "0x2222"])
    assert len(statements) == 2 and "member: $p0, member: $p1" in statements[0]["typeql"]
    assert "$p0 isa item, iid 0x1111;" in statements[0]["typeql"]
    assert "$p1 isa item, iid 0x2222;" in statements[0]["typeql"]
    assert '$key == "p-0"' in statements[1]["typeql"]
    docs = [
        {"_iid": "0x1234", "attributes": {"item-id": "p-0", "stock": 0, "price": 5}},
        {
            "_root_iid": "0x1234",
            "_player_iid": "0x1111",
            "member": {"item-id": "seed-0", "stock": 0, "price": 5},
        },
        {
            "_root_iid": "0x1234",
            "_player_iid": "0x2222",
            "member": {"item-id": "seed-1", "stock": 1, "price": 5},
        },
    ]
    assert root_rows(docs, c)[0]["members"] == [
        dict(key="seed-0", iid="0x1111", stock=0, price=5),
        dict(key="seed-1", iid="0x2222", stock=1, price=5),
    ]
    with pytest.raises(ValueError):
        control(c, "p-", [], ["0x1111"])
    with pytest.raises(ValueError):
        normalize(docs + [{"_root_iid": "0x0000", "member": {}}], c)


def test_nested_control_returns_all_selected_model_snapshots():
    c = config(axis="nesting", op="nested", size=2)
    query = control(c, "p-", [])[0]["typeql"]
    assert "$e links (member: $node0)" in query and "$node0 links (member: $node1)" in query

    def attrs(key):
        return {"item-id": key, "stock": 990, "price": 5}

    document = {
        "_iid": "0x1234",
        "attributes": attrs("edge-2-seed-990"),
        "_chain": {
            "0": {"iid": "0x1111", "attributes": attrs("edge-1-seed-990")},
            "1": {"iid": "0x2222", "attributes": attrs("seed-990")},
        },
    }
    row = root_rows([document], c)[0]
    assert row["member"]["key"] == "edge-1-seed-990"
    assert row["member"]["member"] == dict(key="seed-990", iid="0x2222", stock=990, price=5)


def test_polymorphic_and_aggregate_controls_preserve_concrete_type_and_count():
    c = config(axis="polymorphism", op="polymorphic", size=20)
    assert "label($HandType)" in control(c, "p-", [])[0]["typeql"]
    doc = {
        "_iid": "0x1234",
        "_type": "variant-19",
        "attributes": {"item-id": "seed-19", "stock": 19, "price": 5},
    }
    assert root_rows([doc], c)[0]["kind"] == "variant-19"
    assert normalize([{"n": 0}], config(op="exists")) is False
    assert normalize([{"n": 10}], config(op="count")) == 10


def test_iid_proof_checks_role_players_and_every_nested_level():
    physical = {"root": "0x1111", "child": "0x2222", "leaf": "0x3333"}
    nested = {
        "key": "root",
        "iid": "0x1111",
        "member": {"key": "child", "iid": "0x2222", "member": {"key": "leaf", "iid": "0x9999"}},
    }
    with pytest.raises(RuntimeError, match="different stored key"):
        verify_returned_iids([nested], physical)
    role = {"key": "root", "iid": "0x1111", "members": [{"key": "child", "iid": "0x2222"}]}
    verify_returned_iids([role], physical)
    assert role == {"key": "root", "members": [{"key": "child"}]}


def test_batch_order_proof_rejects_permutation_with_identical_values():
    rows = [{"key": "second"}, {"key": "first"}]
    with pytest.raises(RuntimeError, match="batch input order"):
        verify_return_order(rows, ["first", "second"])
    verify_return_order(rows, ["second", "first"])


def test_raw_binding_preserves_captured_header_order_and_empty_cells(monkeypatch):
    from types import SimpleNamespace

    from perf.released.python import scaling

    observed = []
    concept = SimpleNamespace(
        new_integer=lambda value: ("int", value),
        new_string=lambda value: ("str", value),
        new_boolean=lambda value: ("bool", value),
        new_double=lambda value: ("float", value),
        given_rows=lambda variables, rows: observed.append((variables, rows)) or "given",
    )
    monkeypatch.setattr(
        scaling,
        "importlib",
        SimpleNamespace(
            import_module=lambda name: SimpleNamespace(TypeDB=SimpleNamespace(Concept=concept))
        ),
    )
    assert (
        scaling.bind(dict(variables=["z", "a"], rows=[[4, None], [5, "key"], [True, 2.5]]))
        == "given"
    )
    assert observed == [
        (
            ["z", "a"],
            [[("int", 4), None], [("int", 5), ("str", "key")], [("bool", True), ("float", 2.5)]],
        )
    ]
    assert scaling.bind(dict(variables=[], rows=[])) is None
    with pytest.raises(ValueError, match="row width"):
        scaling.bind(dict(variables=["z", "a"], rows=[[4]]))
