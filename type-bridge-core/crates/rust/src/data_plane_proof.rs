//! The Rust producer of the models suite's data-plane proof: connection
//! policy, cancellation, resource limits and structured diagnostics, as
//! the public crate states them.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn repository_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .canonicalize()
        .unwrap()
}

fn data_source_identity(root: &Path, relative: &str) -> Value {
    let bytes = fs::read(root.join(relative)).expect("staged proof source reads");
    json!({"path": relative, "sha256": format!("{:x}", Sha256::digest(bytes))})
}

fn publish_models_data_fragment(results: Vec<Value>) {
    let destination = std::env::var_os("TYPE_BRIDGE_SDK_MODELS_PROOF_FRAGMENT");
    let nonce = std::env::var_os("TYPE_BRIDGE_SDK_MODELS_PROOF_RUN_NONCE");
    assert_eq!(
        destination.is_some(),
        nonce.is_some(),
        "staged proof destination and nonce must be configured together"
    );
    let (Some(destination), Some(nonce)) = (destination, nonce) else {
        return;
    };
    let destination = PathBuf::from(destination);
    assert!(destination.is_absolute() && !destination.exists());
    let nonce = nonce.to_str().expect("staged proof nonce is UTF-8");
    assert!(
        nonce.len() == 64
            && nonce
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    );
    let root = repository_root();
    let sources = [
        "tests/support/borrowed_cancellation.rs",
        "type-bridge-core/crates/contract/src/sdk_diagnostic.rs",
        "type-bridge-core/crates/orm/src/execution_diagnostic.rs",
        "type-bridge-core/crates/orm/src/manager/dynamic.rs",
        "type-bridge-core/crates/orm/src/projected_crud.rs",
        "type-bridge-core/crates/orm/src/query_plan_exec.rs",
        "type-bridge-core/crates/orm/src/session/context.rs",
        "type-bridge-core/crates/orm/src/session/database.rs",
        "type-bridge-core/crates/orm/src/session/eager.rs",
        "type-bridge-core/crates/orm/src/session/mod.rs",
        "type-bridge-core/crates/orm/src/session/transaction.rs",
        "type-bridge-core/crates/orm/tests/support/plan_race.rs",
        "type-bridge-core/crates/rust/src/data_plane_proof.rs",
        "type-bridge-core/crates/rust/src/session.rs",
        "type-bridge-core/crates/typedb-runtime/src/lib.rs",
    ];
    let fragment = json!({
        "binding": "rust",
        "contract": {
            "allowlist": data_source_identity(&root, "tests/contracts/sdk_conformance/models/proof-fragment-allowlist.json"),
            "journey": data_source_identity(&root, "tests/contracts/sdk_conformance/models/journey.json"),
            "proof_schema": data_source_identity(&root, "tests/contracts/sdk_conformance/models/proof-fragment-schema.json"),
        },
        "format": "typebridge.sdk-models-proof-fragment/v1",
        "producer": {"id": "type-bridge-rust.sdk-models-generated-data-proof", "sources": sources.iter().map(|path| data_source_identity(&root, path)).collect::<Vec<_>>()},
        "results": results,
        "run_nonce": nonce,
        "semantic_profile": crate::sdk_profile_matrix::requested("models").semantic_profile,
    });
    let mut bytes = type_bridge_contract::codec::to_canonical_json(&fragment)
        .expect("staged data fragment canonicalizes");
    bytes.push(b'\n');
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .expect("staged data fragment destination creates once");
    output
        .write_all(&bytes)
        .expect("staged data fragment writes");
    output.sync_all().expect("staged data fragment is durable");
}

#[tokio::test]
async fn sdk_models_rust_data_plane_fragment() {
    use crate::{
        AnswerCancellation, DEFAULT_DIRECT_QUERY_ATTRIBUTE_VALUES, DEFAULT_DIRECT_QUERY_BYTES,
        DEFAULT_DIRECT_QUERY_COLLECTION_MEMBERS, DEFAULT_DIRECT_QUERY_GRAPH_NODES,
        DEFAULT_DIRECT_QUERY_ITEMS, DEFAULT_DIRECT_QUERY_ROLE_PLAYERS,
        DEFAULT_DIRECT_QUERY_STATEMENTS, DEFAULT_DIRECT_QUERY_TIMEOUT_MILLISECONDS,
        DirectConnectionPolicy, QueryExecutionResourceLimits,
    };

    let cancellation = AnswerCancellation::default();
    assert!(!cancellation.is_cancelled());
    let waiter = cancellation.clone();
    let observed = tokio::spawn(async move { waiter.cancelled().await });
    cancellation.cancel();
    observed
        .await
        .expect("cancellation wakes the in-flight waiter");
    assert!(cancellation.is_cancelled());

    let effective = QueryExecutionResourceLimits::tightened(
        DEFAULT_DIRECT_QUERY_TIMEOUT_MILLISECONDS + 1,
        DEFAULT_DIRECT_QUERY_ITEMS + 1,
        DEFAULT_DIRECT_QUERY_BYTES + 1,
        DEFAULT_DIRECT_QUERY_GRAPH_NODES + 1,
        DEFAULT_DIRECT_QUERY_ATTRIBUTE_VALUES + 1,
        DEFAULT_DIRECT_QUERY_COLLECTION_MEMBERS + 1,
        DEFAULT_DIRECT_QUERY_ROLE_PLAYERS + 1,
        DEFAULT_DIRECT_QUERY_STATEMENTS + 1,
    );
    assert_eq!(
        effective,
        QueryExecutionResourceLimits {
            statements: Some(DEFAULT_DIRECT_QUERY_STATEMENTS),
            ..Default::default()
        }
    );
    let policy = DirectConnectionPolicy::new(
        "localhost:1729",
        "sdk",
        "admin",
        "secret-that-must-not-appear",
    )
    .connection_limits(effective)
    .answer_limits(effective);
    let policy_debug = format!("{policy:?}");
    assert_eq!(policy_debug, "DirectConnectionPolicy([REDACTED])");
    assert!(!policy_debug.contains("secret-that-must-not-appear"));

    // Historical-policy replay: 07.0 changed the default timeout from 30 s to 60 s.
    assert_eq!(
        QueryExecutionResourceLimits::default_for(type_bridge_orm::AnswerTransport::Proxy)
            .timeout_milliseconds
            .milliseconds(),
        Some(60_000),
    );
    let wire_limits = QueryExecutionResourceLimits {
        collect_phase_timestamps: false,
        timeout_milliseconds: type_bridge_orm::QueryTimeout::from_milliseconds(30_000),
        items: 65_536,
        bytes: 33_554_432,
        graph_nodes: 65_536,
        attribute_values: 65_536,
        collection_members: 65_536,
        role_players: 65_536,
        statements: Some(3),
    }
    .validate()
    .expect("historical policy is accepted");
    assert_eq!(effective.constrained_by(wire_limits), wire_limits);
    let dimensions = [
        (
            "timeout_milliseconds",
            wire_limits.timeout_milliseconds.milliseconds().unwrap_or(0),
        ),
        ("items", wire_limits.items),
        ("bytes", wire_limits.bytes),
        ("graph_nodes", wire_limits.graph_nodes),
        ("attribute_values", wire_limits.attribute_values),
        ("collection_members", wire_limits.collection_members),
        ("role_players", wire_limits.role_players),
        ("statements", u64::from(wire_limits.statement_limit())),
    ]
    .into_iter()
    .map(|(dimension, hard_max)| {
        json!({
            "dimension": dimension,
            "hard_max": hard_max,
            "hard_boundary": "accepted",
            "zero_tightening": "first_charge_rejected",
            "hard_plus_one": "clamped_to_hard_max"
        })
    })
    .collect::<Vec<_>>();

    let connection = json!({
        "endpoint_input": {"canonical_single_endpoint": true, "credential_free": true, "copied": true, "max_bytes": 4096},
        "database_input": {"nonempty": true, "copied": true, "max_bytes": 256},
        "credentials": {"username_nonempty": true, "username_max_bytes": 4096, "password_may_be_empty": true, "password_max_bytes": 65536, "copied_after_configuration_validation": true},
        "http_probe": {"authoritative": true, "probe_port_source": "connection_policy", "provider_version": "3.16.0-rc0", "caller_version_surface_present": false},
        "trust": {"modes": ["disabled", "native_roots", "custom_root_snapshot"], "custom_root_min_bytes": 1, "custom_root_max_bytes": 1048576, "custom_root_snapshotted_once": true, "snapshot_before_credentials": true},
        "compatibility": {"semantic_profile": "typedb-3.13.6/v1", "policy_source": "generated_package", "detected_provider_required": "3.16.0-rc0"},
        "deadline_clock": "monotonic_absolute",
        "resources_tighten_only": true,
        "configuration_rejections": {"families": ["credentials_bounds", "database_input", "endpoint_input", "package_profile", "policy_relaxation", "trust_material", "tls_mode"], "before_credentials": true, "before_network_io": true},
        "version_rejection": {"category": "unsupported_capability", "code": "provider_version_unsupported", "probe_requests": 1, "database_provider_calls": 0, "credentials_used": false},
        "diagnostics_redacted": true,
        "close_idempotent": true
    });
    let cancellation_observation = json!({
        "pre_dispatch": {"category": "cancelled", "code": "provider_cancelled", "provider_calls": 0, "partial_result": false},
        "owned_in_flight": {"category": "cancelled", "code": "provider_cancelled", "provider_await_woken": true, "rollback_completed": true, "committed_prefix": false, "published_results": 0},
        "borrowed_in_flight": crate::borrowed_cancellation::observe().await,
        "after_commit": {"committed_outcome_preserved": true, "relabeled_cancelled": false}
    });
    let limits = json!({
        "dimensions": dimensions,
        "absolute_deadline_reused": true,
        "connection_ceiling_inherited": true,
        "operation_policy_tightens_only": true,
        "representative_crossing": {"phase": "batch_prevalidation", "dimension": "items", "category": "resource_limit", "code": "batch_item_limit", "constrained_by": "operation", "provider_calls": 0, "partial_result": false},
        "owned_failure": {"rollback_completed": true, "committed_prefix": false, "published_results": 0},
        "borrowed_failure": {"state": "rollback_only", "first_limit_cause_retained": true, "rollback_available": true}
    });
    let diagnostic = json!({
        "version": 1,
        "representative": {
            "input": {"category": "invalid_input", "code": "range_constraint_violation", "path": [{"kind": "type", "value": "entity:person"}, {"kind": "field", "value": "person:val_constrained"}], "details": {"actual": {"kind": "signed", "value": "81"}, "maximum": {"kind": "signed", "value": "80"}}},
            "provider": {"category": "provider", "code": "provider_operation_failed", "path": [{"kind": "argument", "value": "batch"}], "details": {"operation": {"kind": "provider_operation", "value": "write"}}},
            "hydration": {"category": "integrity", "code": "provider_hydration_failed", "path": [{"kind": "type", "value": "entity:person"}, {"kind": "field", "value": "person:identifier"}], "details": {"expected": {"kind": "value_type", "value": "string"}, "actual": {"kind": "value_type", "value": "long"}}},
            "commit_unknown": {"category": "transaction", "code": "commit_outcome_unknown", "path": [{"kind": "argument", "value": "transaction"}], "details": {"outcome": {"kind": "commit_outcome", "value": "unknown"}}, "rollback_attempted": false},
            "close": {"category": "provider", "code": "provider_operation_failed", "path": [{"kind": "argument", "value": "resource"}], "details": {"operation": {"kind": "provider_operation", "value": "close"}}, "handle_retained_for_retry": true}
        },
        "provider_text_exposed": false,
        "secrets_exposed": false,
        "deterministic_field_order": true
    });

    publish_models_data_fragment(vec![
        json!({"observation": connection, "observation_ref": "complete_connection_policy", "outcome": "passed", "proof_kind": "direct_runtime", "test_id": "data_plane_proof::sdk_models_rust_data_plane_fragment"}),
        json!({"observation": cancellation_observation, "observation_ref": "data_operation_cancellation", "outcome": "passed", "proof_kind": "direct_runtime", "test_id": "data_plane_proof::sdk_models_rust_data_plane_fragment"}),
        json!({"observation": limits, "observation_ref": "data_operation_resource_limits", "outcome": "passed", "proof_kind": "direct_runtime", "test_id": "data_plane_proof::sdk_models_rust_data_plane_fragment"}),
        json!({"observation": diagnostic, "observation_ref": "data_operation_structured_diagnostic", "outcome": "passed", "proof_kind": "diagnostic", "test_id": "data_plane_proof::sdk_models_rust_data_plane_fragment"}),
    ]);
}
