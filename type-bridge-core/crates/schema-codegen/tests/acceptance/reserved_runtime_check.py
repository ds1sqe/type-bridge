"""Generated models keep their own methods when schema members reuse those names."""

from typing import Protocol

from generated_reserved import Links, Sample, Shared
from type_bridge_core import TypeBridgeError

# Class annotations and write metadata must resolve the nominal attribute.
assert Shared.__tb_field_names__["Links"] == "Links_"
assert Shared.Links_._attribute_type is Links
assert Shared.__tb_write_fields__["Links_"][0] is Links
assert Shared.model_fields["Links_"].annotation == Links | None


class Explainable(Protocol):
    def explain(self) -> object: ...


def first_statement(statement: Explainable) -> str:
    return str(statement.explain()).split("\n")[0]


# Members named after model methods are escaped and still read their label.
assert "has is-collection" in first_statement(Sample.where(Sample.is_collection_ == True))  # noqa: E712
assert "has selected-model" in first_statement(Sample.where(Sample.selected_model_ == "m"))
assert Sample(is_collection_=True, selected_model_="m").selected_model_.value == "m"

# The field keeps the plain name and the role with the same label is
# numbered; each reads the member its schema label names.
assert "$shared has select $shared_select; $shared has x $shared_x;" in first_statement(
    Shared.where(Shared.select_ == "s", Shared.x >= 1)
)
assert "links (select: $sample, x: $sample_2)" in first_statement(
    Shared.where(Shared.select__2 == Sample.all(), Shared.x_2 == Sample.all())
)
for wrong in (Shared.select_ == 1, Shared.x == "1"):
    try:
        Shared.where(wrong).explain()
    except TypeBridgeError as error:
        assert error.code == "query_builder_scalar_host_type"
    else:
        raise AssertionError("an escaped field accepted a value of the wrong type")

print("reserved member runtime check passed")
