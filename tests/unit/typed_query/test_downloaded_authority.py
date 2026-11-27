"""A plan authority built from downloaded schema-authority bytes.

The parity fixture is written and checked by the Rust test
`downloaded_purchase_authority_fixture_matches_the_package`: the purchase
package's canonical authority bytes and fingerprint, and the purchase plan
from ``purchase.json``.
"""

from __future__ import annotations

import json
from collections.abc import Mapping
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import pytest
from type_bridge_core import PlanAuthority, TypeBridgeError, plan_authority

from type_bridge.plan import Plan

FIXTURES = Path(__file__).parents[2] / "fixtures" / "plan_builder"
AUTHORITY = json.loads((FIXTURES / "purchase_authority.json").read_text())
PURCHASE = json.loads((FIXTURES / "purchase.json").read_text())


class Item:
    __type_id__ = '{"kind":"entity","label":"item"}'


class Account:
    __type_id__ = '{"kind":"entity","label":"account"}'


class Purchase:
    __type_id__ = '{"kind":"relation","label":"purchase"}'


@dataclass(frozen=True)
class Token:
    owner: type[Any]
    fact: Mapping[str, object]


def field(owner: type[Any], attribute: str) -> Token:
    return Token(owner, {"id": {"owner": json.loads(owner.__type_id__), "attribute": attribute}})


def role(label: str) -> Token:
    return Token(Purchase, {"role": {"declaring_relation": "purchase", "label": label}})


def purchase(authority: PlanAuthority) -> Plan:
    """The purchase of ``purchase.json``, in the Rust SDK's call order."""
    args = PURCHASE["purchase"]
    plan = Plan.builder()
    item = plan.exact(Item)
    buyer = plan.exact(Account)
    order_input = plan.input("order_id", "string")
    item_input = plan.input("item_id", "string")
    account_input = plan.input("account_id", "string")
    item_key = plan.field(item, field(Item, "item-id"))
    buyer_key = plan.field(buyer, field(Account, "account-id"))
    stock = plan.field(item, field(Item, "stock"))
    price = plan.field(item, field(Item, "price"))
    balance = plan.field(buyer, field(Account, "balance"))
    (
        plan.where(item_key.eq(item_input))
        .where(buyer_key.eq(account_input))
        .where(stock.gt(0))
        .where(balance.ge(price))
    )
    next_stock = plan.let("next_stock", stock - 1)
    next_balance = plan.let("next_balance", balance - price)
    plan.update(item, field(Item, "stock"), next_stock)
    plan.update(buyer, field(Account, "balance"), next_balance)
    (
        plan.insert(Purchase)
        .field(field(Purchase, "order-id"), order_input)
        .player(role("buyer"), buyer)
        .player(role("item"), item)
    )
    plan.row(
        [
            order_input.value(args["order"]),
            item_input.value(args["item_id"]),
            account_input.value(args["account_id"]),
        ]
    )
    return plan.build(authority)


def test_downloaded_bytes_build_the_package_purchase_without_a_package() -> None:
    authority = PlanAuthority.from_schema_authority(
        bytes.fromhex(AUTHORITY["authority_hex"]), AUTHORITY["fingerprint"]
    )
    assert authority.authority_fingerprint == AUTHORITY["fingerprint"]
    assert purchase(authority).canonical_bytes().hex() == AUTHORITY["purchase_hex"]
    # The declared-bytes authority builds the same plan but names no bytes.
    declared = plan_authority(
        bytes.fromhex(PURCHASE["declared_hex"]), AUTHORITY["scope"], AUTHORITY["profile"]
    )
    assert declared.authority_fingerprint is None
    assert purchase(declared).canonical_bytes() == purchase(authority).canonical_bytes()


@pytest.mark.parametrize(
    ("fingerprint", "code"),
    [
        (AUTHORITY["mismatched_fingerprint"], "schema_authority_fingerprint_mismatch"),
        ("", "schema_authority_fingerprint_invalid"),
        (AUTHORITY["fingerprint"].upper(), "schema_authority_fingerprint_invalid"),
    ],
)
def test_bytes_that_the_fingerprint_does_not_name_are_refused(fingerprint: str, code: str) -> None:
    with pytest.raises(TypeBridgeError) as error:
        PlanAuthority.from_schema_authority(
            bytearray.fromhex(AUTHORITY["authority_hex"]), fingerprint
        )
    assert error.value.code == code


@pytest.mark.parametrize("profile", ["typedb-3.12.1/v1", "typedb-9.9.9/v1"])
def test_a_profile_no_generated_package_connects_with_is_refused(profile: str) -> None:
    # The retired 3.12.1 profile only replays migration history.
    with pytest.raises(TypeBridgeError) as error:
        PlanAuthority(bytes.fromhex(PURCHASE["declared_hex"]), AUTHORITY["scope"], profile)
    assert error.value.code == "unsupported_semantic_profile"
