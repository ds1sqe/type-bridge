"""Fail-closed checks for the frozen Record/archive record/archive and ABI contracts."""

from __future__ import annotations

import hashlib
import json
import re
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[3]


def _load(relative: str) -> dict[str, Any]:
    return json.loads((ROOT / relative).read_text())


def test_record_and_archive_formats_are_distinct_and_closed() -> None:
    contract = _load("tests/contracts/projected-record-v1.json")
    record = contract["record"]
    archive = contract["archive"]

    assert record["format"] == "typebridge.projected-record/v1"
    assert archive["format"] == "typebridge.projected-archive/v1"
    assert record["fingerprint_domain"] == "typebridge.projected-record"
    assert archive["fingerprint_domain"] == "typebridge.projected-archive"
    assert record["fingerprint_domain"] != archive["fingerprint_domain"]
    assert record["record_kinds"] == [
        "attribute_value",
        "struct_value",
        "entity_create",
        "relation_create",
        "entity_snapshot",
        "relation_snapshot",
        "reference",
    ]
    assert archive["mode"] == "ordered"
    assert archive["partial_publication"] is False


def test_schema_fence_and_detached_boundary_exclude_target_authority() -> None:
    contract = _load("tests/contracts/projected-record-v1.json")
    fence = contract["schema_fence"]
    snapshot = contract["snapshot"]

    assert fence["declared_schema_identity_domain"] == ("typebridge.schema.declared-identity")
    assert fence["target_projection_fingerprint_in_wire"] is False
    assert fence["installed_projection_required_for_decode"] is True
    assert snapshot == {
        "decoded_state": "detached",
        "database_origin_in_wire": False,
        "transaction_identity_in_wire": False,
        "remote_transport_identity_in_wire": False,
        "mutation_authority_after_decode": False,
    }


def test_limits_and_strict_decode_are_exact() -> None:
    contract = _load("tests/contracts/projected-record-v1.json")
    assert contract["limits"] == {
        "record_input_bytes": 16 * 1024 * 1024,
        "record_output_bytes": 16 * 1024 * 1024,
        "archive_input_bytes": 32 * 1024 * 1024,
        "archive_output_bytes": 32 * 1024 * 1024,
        "depth": 64,
        "records": 4096,
        "members_per_record": 65536,
        "values_per_member": 65536,
        "references_per_role": 65536,
        "string_bytes": 1024 * 1024,
        "decoded_object_weight": 65536,
    }
    decode = contract["decode"]
    assert decode["requires_unique_object_keys"] is True
    assert decode["requires_exact_canonical_bytes"] is True
    assert decode["requires_complete_archive_validation"] is True
    assert decode["numeric_coercion"] is False
    assert decode["best_effort_decode"] is False


def test_current_abi_has_one_complete_header_and_export_inventory() -> None:
    contract = _load("tests/contracts/c-abi.json")
    header = ROOT / contract["header"]
    assert hashlib.sha256(header.read_bytes()).hexdigest() == contract["header_sha256"]
    assert contract["version"] == "3.0.0"
    assert not any(key.startswith("parent_") for key in contract)
    exports = set(
        re.findall(r"TYPE_BRIDGE_CALL\s+(type_bridge_[a-z0-9_]+)\s*\(", header.read_text())
    )
    assert contract["exports"] == sorted(exports)
    assert len(exports) == 401
    # ABI 3.0 removes the 2.x surfaces (managers, CRUD, the query session,
    # the recording, ...): their declarations move to the in-tree legacy
    # header, which the shipped runtime does not export.
    legacy_header = header.with_name("type_bridge_legacy.h")
    removed = set(
        re.findall(r"TYPE_BRIDGE_CALL\s+(type_bridge_[a-z0-9_]+)\s*\(", legacy_header.read_text())
    )
    assert len(removed) == 352
    assert "type_bridge_plan_builder_check_handle" in removed
    assert "type_bridge_plan_step_iid" not in exports | removed
    assert not removed & exports
    previous = ROOT / "type-bridge-core/crates/c/tests/fixtures/abi-1.6/typebridge/type_bridge.h"
    assert hashlib.sha256(previous.read_bytes()).hexdigest() == (
        "fa990bf4e896948f104645e343131ac81be958069b3741a2691672aebd888fbb"
    )
    previous_exports: set[str] = set(
        re.findall(r"\b(type_bridge_[a-z0-9_]+)\s*\(", previous.read_text())
    )
    # ABI 3.0 renames the typed query entry points retained from ABI 1.6.
    previous_exports = {
        name.removesuffix("_v1")
        if name.startswith("type_bridge_query_") or "_query_execute_" in name
        else name
        for name in previous_exports
    }
    query_names = {
        "type_bridge_query_add_hidden": "type_bridge_query_match",
        "type_bridge_query_role_connects": "type_bridge_query_role_links",
    }
    previous_exports = {query_names.get(name, name) for name in previous_exports}
    # ABI 3.0 consolidates old package/database openers into current signatures.
    opener_names = {
        "type_bridge_schema_package_open_v1": "type_bridge_schema_package_open",
        "type_bridge_schema_package_open_v2": "type_bridge_schema_package_open",
        "type_bridge_schema_package_open_chunked_v1": "type_bridge_schema_package_open_chunked",
        "type_bridge_schema_package_open_chunked_v2": "type_bridge_schema_package_open_chunked",
        "type_bridge_database_open_v1": "type_bridge_database_open",
        "type_bridge_database_open_v2": "type_bridge_database_open",
        "type_bridge_database_config_validate_v2": "type_bridge_database_config_validate",
    }
    opener_names.update(
        {
            f"type_bridge_{name}_v2": f"type_bridge_{name}"
            for name in (
                "read_transaction_open",
                "write_transaction_open",
                "write_transaction_commit",
            )
        }
    )
    opener_names.update(
        {
            f"type_bridge_{target}_{kind}_{operation}_v2": f"type_bridge_{target}_{kind}_{operation}"
            for target in ("database", "read_transaction", "write_transaction")
            for kind in ("entity", "relation")
            for operation in ("insert", "put", "get_by_iid", "update", "delete_by_iid", "count")
            if target != "read_transaction" or operation in ("get_by_iid", "count")
        }
    )
    previous_exports = {opener_names.get(name, name) for name in previous_exports}
    # ABI 3.0 names integer and double accessors with their width.
    previous_exports = {
        re.sub(r"_double(_open|_bits)?$", r"_double_64\1", name) for name in previous_exports
    }
    previous_exports = {
        re.sub(r"_long(_open)?$", r"_integer_64\1", name) for name in previous_exports
    }
    builder = {
        f"type_bridge_plan_builder_{name}"
        for name in (
            "new free type owns role exact subtypes field links compare input let "
            "expr_arith expr_call update update_player insert put thing_field "
            "thing_player delete delete_field delete_player row returning count "
            "exists fetch build value_string value_integer_64 value_double_64 value_boolean "
            "value_date value_datetime value_datetime_tz value_decimal value_duration"
        ).split()
    }
    cursors = {
        f"type_bridge_{prefix}_{suffix}"
        for prefix in ("document_attribute", "row_value")
        for suffix in (
            "string",
            "integer_64",
            "double_64",
            "boolean",
            "date",
            "datetime",
            "datetime_tz",
            "decimal",
            "duration",
        )
    }
    cursors |= {
        "type_bridge_pending_document_count",
        "type_bridge_pending_document",
        "type_bridge_pending_row_count",
        "type_bridge_pending_row",
        "type_bridge_document_iid",
        "type_bridge_document_type",
        "type_bridge_document_role",
        "type_bridge_document_attribute_count",
        "type_bridge_document_attribute_kind",
        "type_bridge_row_value_kind",
    }
    retained = (
        previous_exports
        | builder
        | cursors
        | {
            "type_bridge_write_transaction_rollback_keep",
            "type_bridge_plan_builder_selection_plan",
            "type_bridge_plan_decode",
            "type_bridge_plan_canonical_bytes",
            "type_bridge_plan_explain",
            "type_bridge_plan_free",
            "type_bridge_database_transaction",
            "type_bridge_debug_listener_set",
            "type_bridge_proxy_connection_transaction",
            "type_bridge_staged_transaction_stage",
            "type_bridge_staged_transaction_commit",
            "type_bridge_staged_transaction_rollback",
            "type_bridge_staged_transaction_close",
            "type_bridge_pending_answer",
            "type_bridge_pending_free",
            "type_bridge_execution_diagnostics_failure_get_v1",
            "type_bridge_proxy_connection_open_v1",
            "type_bridge_database_open_with_query_limits",
            "type_bridge_proxy_connection_open_with_query_limits_v1",
            "type_bridge_proxy_connection_close",
            "type_bridge_proxy_query_execute",
            "type_bridge_query_session_open_with_limits",
        }
    )
    # Every ABI 1.6 export, renamed, is either kept or removed by 3.0.
    assert retained <= exports | removed
    assert {
        "type_bridge_database_read",
        "type_bridge_database_write",
        "type_bridge_database_with_limits",
        "type_bridge_database_with_cancellation",
        "type_bridge_proxy_connection_read",
        "type_bridge_proxy_connection_write",
        "type_bridge_proxy_connection_with_limits",
        "type_bridge_proxy_connection_with_cancellation",
        "type_bridge_staged_transaction_stage_step",
        "type_bridge_staged_step_rows",
        "type_bridge_plan_step_explain",
        "type_bridge_plan_step_plan_bytes",
        "type_bridge_migration_transaction_read",
        "type_bridge_migration_transaction_write",
    } <= exports
    assert "type_bridge_rows_stage" not in exports
    assert contract["options"]["size_64_bit"] == 72
    assert contract["options"]["alignment_64_bit"] == 8
    assert contract["ownership"]["partial_archive_result"] is False


def test_sdk_serialization_history_is_preserved_after_final_broad_transition() -> None:
    catalog = _load("tests/contracts/sdk_conformance/serialization/catalog.json")
    manifest = _load("tests/contracts/sdk_conformance/manifest.json")

    assert catalog["authority_state"] == "finalized"
    assert catalog["report_bindings"] == ["python", "node", "rust", "c"]
    assert catalog["manifest_transition_cases"] == ["sdk.model.serialization"]
    assert catalog["evidence_only_gap_cases"] == [
        "sdk.runtime.cancellation",
        "sdk.runtime.timeout-resource-limits",
        "sdk.diagnostic.all-workflows",
        "sdk.runtime.explicit-close",
    ]
    assert [proof["case_id"] for proof in catalog["selected_proofs"]] == [
        case["id"] for case in catalog["cases"]
    ]
    capabilities = {item["code"]: item for item in manifest["capabilities"]}
    assert capabilities["G07"]["case_ids"] == ["sdk.model.serialization"]
    assert capabilities["G07"]["binding_profile"] == "current_and_c_live_future_planned"
    for code in ("G05", "G06", "G08", "G13"):
        assert capabilities[code]["binding_profile"] == "terminal_broad_live_future_planned"
