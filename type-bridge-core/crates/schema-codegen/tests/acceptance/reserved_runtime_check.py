"""Generated bindings keep their own methods when schema members reuse those names."""

from dataclasses import dataclass

from generated_reserved import BoundField, BoundVar, Sample, Shared

from type_bridge.session import Database


@dataclass(frozen=True, slots=True)
class SharedRow:
    sample: Sample
    shared: Shared


session = Sample.query(Database(address="localhost:1729", database="reserved-members"))
sample = session.exact(Sample)
shared = session.exact(Shared)

# Members named after binding methods are escaped, so the methods still work.
assert isinstance(sample.is_collection_, BoundField)
assert isinstance(sample.selected_model_, BoundField)
assert isinstance(sample, BoundVar)
assert sample.is_collection() is False
assert sample.selected_model() is Sample
assert session.select(sample).where(sample.is_collection_ == True) is not None  # noqa: E712
assert session.select(sample).where(sample.selected_model_.eq("m")) is not None

# query_as consults is_collection() and selected_model() on every selection.
named = session.query_as(SharedRow, sample=sample, shared=shared)
assert named.where(shared.x_2.links(sample)) is not None

print("reserved member runtime check passed")
