"""Ablations retain bindings and hydration while removing only their target."""

import pytest

from perf.harness.ablation import clauses, iid_prefix, iid_rematch, transform
from perf.released.python.ablation import normalize_roots

PATTERN = """match $b0 isa person; $b1 isa! employment;
$b1 isa! employment, links (worker: $b0);
$b0 has tag $b2; $b2 isa! tag; $b2 == $input0;
{ $input1 == "P"; $b3 like "^P.*"; };
try { $b1 has note $b4; $b4 isa! note; };
"""
QUERY = (
    "given $input0: string, $input1: string; "
    + PATTERN
    + "let $plan_model_input0 = $input0; let $plan_model_input1 = $input1; "
    + "let $b5 = iid($b0); select $b0, $b5, $plan_model_input0, $plan_model_input1; "
    + "distinct; sort $b3 asc, $b5 asc; limit 10; "
    + PATTERN.replace("$input", "$plan_model_input")
    + "select $b0, $b1, $b4; distinct; select $b0, $b1, $b4;"
)


def statements():
    return [
        dict(
            typeql=QUERY,
            variables=["input0", "input1"],
            rows=[["a", "P"]],
            options={"prefetch_size": 32},
        ),
        dict(
            typeql='match $b0 isa person; fetch {"_iid": iid($b0), "attributes": {$b0.*}};',
            variables=[],
            rows=[],
        ),
    ]


def changed(variant):
    return transform(statements(), variant, {"tag", "note"}, {"employment"})


def test_full_baseline_is_byte_exact_and_does_not_mutate_input():
    original = statements()
    assert changed("full") == original
    assert "".join(clauses(QUERY)) == QUERY
    changed("g")
    assert statements() == original


def test_first_stage_removal_keeps_limit_and_complete_hydration():
    result = changed("a")
    assert result[0]["typeql"].count("match $b0 isa person") == 1
    assert result[0]["typeql"].rstrip().endswith("limit 10;")
    assert result[1] == statements()[1]


def test_optional_removal_drops_only_its_projection_variables():
    text = changed("b")[0]["typeql"]
    assert "try {" not in text
    assert "$b4" not in text
    assert "select $b0, $b1;" in text
    assert "links (worker: $b0)" in text


def test_exact_type_removal_keeps_initial_relation_admission():
    text = changed("c")[0]["typeql"]
    assert "$b1 isa! employment;" in text
    assert "$b1 links (worker: $b0)" in text
    assert "isa! tag" not in text and "isa! note" not in text
    assert "match $b0 isa person" in text


def test_guard_unwrap_keeps_like_and_disjunction_scope():
    text = changed("d")[0]["typeql"]
    assert '== "P"' not in text
    assert text.count('$b3 like "^P.*";') == 2
    assert "$b2 == $input0;" in text


def test_forwarding_removal_reuses_given_inputs_without_self_comparison():
    result = changed("e")
    text = result[0]["typeql"]
    assert "$plan_model_input" not in text
    assert text.count("$b2 == $input0;") == 2
    assert result[0]["rows"] == statements()[0]["rows"]
    assert result[0]["options"] == statements()[0]["options"]


def test_one_sort_key_retains_iid_computation_for_isolation():
    text = changed("f")[0]["typeql"]
    assert "sort $b3 asc;" in text
    assert "let $b5 = iid($b0);" in text


def test_combined_removal_applies_all_independent_changes():
    text = changed("g")[0]["typeql"]
    assert text.count("match $b0 isa person") == 1
    assert all(
        value not in text
        for value in ["try {", "isa! tag", '== "P"', "$plan_model_input", ", $b5 asc"]
    )
    assert text.rstrip().endswith("limit 10;")


@pytest.mark.parametrize("text", ["match { $x isa person;", 'match $x has tag "a;'])
def test_unbalanced_queries_fail_before_execution(text):
    with pytest.raises(ValueError, match="unbalanced"):
        clauses(text)


def test_semicolons_and_variable_names_inside_strings_are_untouched():
    text = 'let $plan_model_input0 = $input0; match $x has tag "$plan_model_input0;{}"; $x has note $plan_model_input0;'
    query = [dict(typeql=text, variables=["input0"], rows=[["a"]])]
    result = transform(query, "e", {"tag", "note"}, {"employment"})[0]["typeql"]
    assert '"$plan_model_input0;{}"' in result
    assert "$x has note $input0;" in result


def test_self_comparison_is_refused_before_raw_execution():
    with pytest.raises(ValueError, match="compared with itself"):
        transform(
            [dict(typeql="match $x has score $a; $a >= $a;")], "full", {"score"}, {"employment"}
        )


def test_raw_hydration_proof_compares_legacy_and_current_complete_roots():
    expected = [dict(iid="0x01", type="employee", attributes={"tag": ["a", "z"]})]
    assert (
        normalize_roots(
            [{"_iid": "0x01", "_type": "employee", "attributes": {"tag": ["z", "a"]}}],
            ["0x01"],
        )
        == expected
    )
    assert (
        normalize_roots(
            [
                {
                    "binding": 0,
                    "concept_id": "0x01",
                    "concrete_type": "employee",
                    "attributes": {"tag": ["a", "z"]},
                },
                {"binding": 2, "concept_id": "0x02", "concrete_type": "person", "attributes": {}},
            ],
            ["0x01"],
        )
        == expected
    )
    with pytest.raises(RuntimeError, match="every selected root"):
        normalize_roots([], ["0x01"])


def test_select_once_retains_helper_iids_without_repeating_the_pattern():
    prefix, models = iid_prefix(statements()[0], {"tag", "note"})
    assert models == ["$b0", "$b1"]
    assert prefix["typeql"].count("match $b0 isa person") == 1
    assert "select $b0, $b5, $plan_model_input0, $plan_model_input1, $b1;" in prefix["typeql"]
    assert prefix["rows"] == statements()[0]["rows"]


def test_iid_rematch_uses_literal_iids_and_preserves_helper_snapshots():
    result = iid_rematch(statements()[0], [{"$b0": "0x0102", "$b1": "0x0304"}])
    text = result["typeql"]
    assert "$b0 iid 0x0102;" in text and "$b1 iid 0x0304;" in text
    assert "$plan_model_input" not in text
    assert "$b2 == $input0;" in text
    assert '"_bindings"' in text and '"attributes": {$b1.*}' in text
    assert result["rows"] == statements()[0]["rows"]
    with pytest.raises(ValueError, match="invalid model IID"):
        iid_rematch(statements()[0], [{"$b0": "0x01; delete $b0;"}])


def test_handwritten_control_preserves_predicates_and_fetches_full_root_page():
    from perf.harness.ablation import handwritten_roots

    oracle = 'match $p isa person, has identifier $identifier; $identifier like "^W.*$";\nfetch { "identifier": $identifier, "note": $note };'
    control = handwritten_roots(oracle, 10)
    assert control["typeql"].startswith(oracle.split("\nfetch")[0])
    assert "select $p, $identifier; distinct; sort $identifier; limit 10;" in control["typeql"]
    assert '"attributes": {$p.*}' in control["typeql"]
    assert len([c for c in clauses(control["typeql"]) if c.lstrip().startswith("match ")]) == 2
    with pytest.raises(ValueError):
        handwritten_roots(oracle, 0)
    with pytest.raises(ValueError):
        handwritten_roots("unrecognized oracle", 10)


def test_single_statement_fetch_control_proves_root_iids_and_all_attributes(monkeypatch):
    from types import SimpleNamespace

    from perf.released.python import ablation

    documents = [
        {"_iid": "0xaa", "_type": "employee", "attributes": {"tag": ["z", "a"], "score": 42}}
    ]
    answer = SimpleNamespace(
        is_concept_documents=lambda: True, as_concept_documents=lambda: iter(documents)
    )
    monkeypatch.setattr(ablation, "query_answer", lambda *_: answer)
    ids, returned = ablation.collect(None, [{}])
    assert ids == ["0xaa"]
    assert ablation.normalize_roots(returned, ids) == [
        dict(iid="0xaa", type="employee", attributes={"tag": ["a", "z"], "score": 42})
    ]
