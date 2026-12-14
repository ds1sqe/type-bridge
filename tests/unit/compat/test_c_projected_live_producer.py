"""Source and lifecycle contract for the C Projected exact-live producer."""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HARNESS = ROOT / "type-bridge-core/crates/schema-codegen/tests/c_projected_live.rs"
CONSUMER = ROOT / "type-bridge-core/crates/schema-codegen/tests/c_projected_live/consumer.c"
SETUP = ROOT / "tests/support/provider/main.rs"
HELPER = ROOT / "type-bridge-core/crates/schema-codegen/tests/support/c_provider.rs"

FORBIDDEN_MARKERS = (
    "compare_projected_live",
    "compare_projected_parity",
    "expected_observations",
    "expected_report",
    "load_contract",
)


def _sources() -> tuple[str, str, str]:
    return (
        HARNESS.read_text(encoding="utf-8") + HELPER.read_text(encoding="utf-8"),
        CONSUMER.read_text(encoding="utf-8"),
        SETUP.read_text(encoding="utf-8"),
    )


def test_c_projected_live_producer_is_independent_and_exactly_authority_bound() -> None:
    harness, consumer, setup = _sources()
    joined = "\n".join((harness, consumer, setup))
    assert not any(marker in joined for marker in FORBIDDEN_MARKERS)
    for digest in (
        "74b9161e3d8fd70a1f22c3a8b7fc70a823b18cb07973064e2e10ce0940f76f1f",
        "e58da433dedfd46f6e76fa7f5ad3f8d090637242acc781afbdfbaff4c356c86f",
        "af61aaece22d666e19d2c1357f8ebc39b8cbcf4bff7b98a19a56daf171a1faba",
    ):
        assert digest in harness
    assert 'const REPORT_FORMAT: &str = "typebridge.projected-live-report/v1"' in harness
    assert 'sdk_profile_matrix::requested("models")' in harness
    assert '"semantic_profile": profile.semantic_profile' in harness
    assert '"binding": "c"' in harness
    assert "foreign_fingerprint" in harness
    assert "assert_ne!(" in harness
    assert "projected_foreign_schema_package_open" in consumer


def test_c_projected_live_consumer_owns_data_crud_on_steps_and_omits_ordered_persistence() -> None:
    harness, consumer, setup = _sources()
    assert "execute_raw" not in consumer
    assert "execute_query" not in consumer
    assert "TYPE_BRIDGE_C_LEGACY_V2" not in consumer
    assert "TYPE_BRIDGE_C_LEGACY_V2" not in harness
    assert "type_bridge_database_write(" in consumer
    assert "type_bridge_database_read(" in consumer
    assert "type_bridge_plan_step_insert(" in consumer
    assert "type_bridge_plan_step_delete(" in consumer
    assert "TYPE_BRIDGE_PLAN_STEP_COUNT" in consumer
    assert "aliases" not in consumer.casefold()
    assert "network_link" not in consumer
    assert "execute_raw(PROVIDER_SCHEMA, TxType::Schema)" in setup
    assert "execute_raw" not in harness


def test_c_projected_live_observation_ledger_is_exact_and_runtime_checked() -> None:
    _, consumer, _ = _sources()
    emitted = re.findall(r'printf\("TYPE_BRIDGE_C_PROJECTED_LIVE_FACT\\t([^\\]+)\\t%s', consumer)
    assert emitted == [
        "canonical_scalar_values",
        "cleanup",
        "inherited_plain_activity_role_lifecycle",
        "integer_key_polymorphic_optional_role",
        "relation_as_player",
    ]
    # Every printed fact is read back: no literal report line remains.
    assert 'puts("TYPE_BRIDGE_C_PROJECTED_LIVE_FACT' not in consumer
    for model in ("person", "robot", "interaction", "plain_activity", "event", "container"):
        assert f"&projected_{model}_model" in consumer
    assert "count_of(live, models[index].model, &count)" in consumer
    assert "append_actor(live, created, " in consumer
    assert "thing_at(live, &projected_base_activity_model" in consumer
    # Read through BaseActivity, the plain activity answers as itself.
    assert "base->kind == projected_plain_activity_model.ordinal" in consumer
    assert "*read_after_delete = after != NULL" in consumer
    assert "container->item[0].kind == projected_event_model.ordinal" in consumer
    assert "strcmp(container->item[0].iid, created->event.text)" in consumer


def test_c_projected_live_lifecycle_is_fail_closed_and_publishes_last() -> None:
    harness, consumer, setup = _sources()
    assert "OpenOptions::new()\n        .write(true)\n        .create_new(true)" in harness
    assert "bytes.len() <= MAX_REPORT_BYTES" in harness
    assert "metadata.is_dir() && !metadata.file_type().is_symlink()" in harness
    assert "isolated.cleanup();\n    publish_report(" in harness
    assert "impl Drop for IsolatedDatabase" in harness
    assert "if self.active" in harness
    assert "cleanup_with_retries" in harness
    assert "self.active = stdout.lines().any" in harness
    assert "database_exists()" in setup
    assert "must name an absent database" in setup
    assert "delete_database()" in setup
    assert "type_bridge_database_close(&live.database" in consumer
    assert "type_bridge_runtime_close(&runtime" in consumer
    assert consumer.rfind("type_bridge_schema_package_close") < consumer.rfind(
        "TYPE_BRIDGE_C_PROJECTED_LIVE_FACT"
    )


def test_c_projected_live_requires_exact_ports_database_and_provider_version() -> None:
    harness, consumer, setup = _sources()
    for name in (
        "TYPE_BRIDGE_PROJECTED_LIVE_REPORT",
        "TYPE_BRIDGE_PROJECTED_LIVE_ADDRESS",
        "TYPE_BRIDGE_PROJECTED_LIVE_HTTP_PORT",
        "TYPE_BRIDGE_PROJECTED_LIVE_DATABASE",
    ):
        assert name in harness
    assert "byte.is_ascii_digit()" in harness
    assert "byte.is_ascii_digit()" in setup
    assert "*cursor < (unsigned char)'0'" in consumer
    assert "parsed > 65535ul" in consumer
    assert (
        "EXPECTED_SERVER_VERSION_ENV.to_owned(),\n            profile.live_server_version"
        in harness
    )
    assert 'required("TYPE_BRIDGE_EXPECTED_SERVER_VERSION")' in setup
    assert 'getenv("TYPE_BRIDGE_EXPECTED_SERVER_VERSION")' in consumer
    assert "text_is(version, expected_server_version)" in consumer
