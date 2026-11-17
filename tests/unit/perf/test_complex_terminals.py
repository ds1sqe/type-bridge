"""Use each released SDK's supported grouped terminal for the same reducer."""

from types import SimpleNamespace

import pytest

from perf.released.python.complex_scaling import grouped_count


@pytest.mark.parametrize("legacy,method", [(True, "aggregate"), (False, "reduce")])
def test_grouped_count_uses_the_supported_terminal(legacy, method):
    calls = []
    count = object()
    grouped = SimpleNamespace(**{method: lambda value: calls.append(value) or "pending"})

    def group_by(root, field):
        assert root == "person" and field == "identifier"
        return grouped

    query = SimpleNamespace(group_by=group_by)
    assert grouped_count(query, "person", "identifier", count, legacy=legacy) == "pending"
    assert calls == [count]
