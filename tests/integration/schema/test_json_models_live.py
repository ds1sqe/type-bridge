"""The shop's Coke from a supplier feed's JSON to a stored item and back,
through a generated Python package, against a live TypeDB."""

from __future__ import annotations

import importlib
import subprocess
import sys
from collections.abc import Iterator
from types import ModuleType

import pytest
from type_bridge_core import TypeBridgeError

from tests.integration.schema.test_generated_projection_live import CORE
from type_bridge import Database

pytestmark = pytest.mark.integration

# The shop schema the TypeScript story uses too.
SHOP = CORE / "crates/node/tests/fixtures/json-shop"
# The supplier's feed for Coke: what TypeDB's `fetch { $i.* }` prints for the
# stored item, keys sorted and tags in TypeDB's order.
FEED = (
    '{"in-stock":true,"made-on":"2026-12-09","name":"Coke","price":"1.25dec",'
    '"shelf-life":"P1Y2M3DT4H5M6.789000000S","size":"small",'
    '"sold-at":"2026-12-09T10:15:30.123456789+09:00","stock":19,'
    '"stocked-at":"2026-12-09T10:15:30.123456789","tag":["cold","fizzy"],"weight":0.5}'
)


@pytest.fixture(scope="module")
def shop(tmp_path_factory: pytest.TempPathFactory) -> Iterator[ModuleType]:
    stage = tmp_path_factory.mktemp("json-shop")
    subprocess.run(
        [
            "cargo",
            "run",
            "--quiet",
            "--locked",
            "--manifest-path",
            str(CORE / "Cargo.toml"),
            "-p",
            "type-bridge-schema-codegen",
            "--example",
            "emit_python_acceptance",
            "--",
            str(SHOP / "schema.yaml"),
            str(stage / "json_shop"),
        ],
        check=True,
    )
    with pytest.MonkeyPatch.context() as patch:
        patch.syspath_prepend(str(stage))
        try:
            yield importlib.import_module("json_shop")
        finally:
            for name in tuple(sys.modules):
                if name == "json_shop" or name.startswith("json_shop."):
                    del sys.modules[name]


def test_the_cokes_feed_json_is_stored_and_printed_back(
    clean_db: Database, shop: ModuleType
) -> None:
    """A supplier feed's JSON for the shop's Coke loads as a model, is put,
    read back, printed as the same JSON, and loads again. When Coke is
    removed, putting the read model back restores every field it held. A
    feed that breaks the name regex is refused while loading, with the
    core's code."""
    Item = shop.Item
    clean_db.execute_query((SHOP / "provider.tql").read_text(), transaction_type="schema")

    # The feed becomes a model, is put, and is read back.
    coke = Item.model_validate_json(FEED)
    clean_db.write(Item.put(coke))
    (stored,) = clean_db.read(Item.get("Coke"))
    assert stored.stock.value == 19

    # Printed with the schema's labels, it is the feed again, and it loads
    # again; printed with the field names, it loads too.
    printed = stored.model_dump_json(by_alias=True)
    assert printed == FEED
    again = Item.model_validate_json(printed)
    assert Item.model_validate_json(stored.model_dump_json()) == again

    # Coke is taken off the shelf; the read model is put back without naming
    # a field, and the new Coke prints as the feed: the put wrote every field.
    clean_db.write(Item.get("Coke").delete())
    (restored,) = clean_db.write(Item.put(stored))
    assert restored.iid != stored.iid
    (reread,) = clean_db.read(Item.get("Coke"))
    assert reread.model_dump_json(by_alias=True) == FEED

    # A feed that writes the name in lowercase breaks the schema's regex:
    # it is refused while loading, with the core's code.
    with pytest.raises(TypeBridgeError) as refused:
        Item.model_validate_json(FEED.replace("Coke", "coke"))
    assert refused.value.code == "regex_constraint_violation"
