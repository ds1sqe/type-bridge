//! The v3 wire boundary, exercised through the ordinary verified reader.

use serde_json::{Value, json};
use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::codec::FormatVersion;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::limits::MAX_CANONICAL_COLLECTION_LEN;
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::schema::{DeclaredSchema, SourcedSchemaFact};
use type_bridge_schema::ManagedDeltaContext;
use type_bridge_schema_migration::{
    decode_verified_manifest, migration_runtime_capability_vocabulary, verified_manifest_digest,
};

const ARM: &[u8] = include_bytes!("../../../../tests/contracts/migration/arm-v3.json");
const PARENT: &[u8] = include_bytes!("../../../../tests/contracts/migration/manifest-v1.json");

fn parent_context() -> (DeclaredSchema, ManagedDeltaContext) {
    let ctx = ManagedDeltaContext::new(
        ManagedScopeId::new("example-schema").unwrap(),
        SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        migration_runtime_capability_vocabulary().unwrap(),
    );
    let genesis = DeclaredSchema::from_facts(
        FormatVersion::V1,
        CapabilitySet::new(),
        Vec::<SourcedSchemaFact>::new(),
    )
    .unwrap();
    let parent = decode_verified_manifest(PARENT, (&genesis, &ctx)).unwrap();
    (parent.target_schema().clone(), ctx)
}

#[test]
fn arm_records_are_closed_bounded_and_exclusive_to_v3() {
    let (source, ctx) = parent_context();
    let original: Value = serde_json::from_slice(ARM).unwrap();
    let refuse = |wire: Value, expected: &str, case: &str| {
        let err = decode_verified_manifest(&serde_json::to_vec(&wire).unwrap(), (&source, &ctx))
            .unwrap_err();
        assert_eq!(err.code().as_str(), expected, "{case}");
    };
    for object in [
        "",
        "/arm_provenance",
        "/arm_provenance/segments/0",
        "/arm_provenance/segments/0/donor",
        "/arm_provenance/segments/0/state_after",
        "/arm_provenance/step_sources/0",
        "/arm_provenance/step_sources/0/origin",
        "/arm_provenance/step_sources/0/origin/migration_id",
    ] {
        let mut wire = original.clone();
        wire.pointer_mut(object).unwrap()["extra"] = json!(0);
        refuse(wire, "invalid_canonical_value", object);
    }
    for format in ["typebridge.migration/v1", "typebridge.migration/v2"] {
        let mut wire = original.clone();
        wire["format"] = json!(format);
        refuse(wire, "migration_manifest_arm_shape", format);
    }
    let mut missing = original.clone();
    missing.as_object_mut().unwrap().remove("arm_provenance");
    refuse(missing, "migration_manifest_arm_shape", "missing records");
    for (field, value) in [
        ("parents", json!([])),
        ("parents", json!([original["id"], original["id"]])),
        ("steps", json!([])),
    ] {
        let mut wire = original.clone();
        wire[field] = value;
        refuse(wire, "migration_manifest_arm_shape", field);
    }
    let binding = &original["contract"];
    for (field, value) in [
        (
            "profile_bridge",
            json!({"from_semantic_profile": binding["semantic_profile"], "from_lowering_profile": binding["lowering_profile"]}),
        ),
        (
            "legacy_parents",
            json!([{"app_label":"legacy","name":"m","checksum":{"algorithm":"python-source-sha256/16","value":"0000000000000000"}}]),
        ),
        (
            "legacy_applied_set",
            json!({"algorithm":"sha256","canonicalization":"legacy","digest":"0".repeat(64)}),
        ),
    ] {
        let mut wire = original.clone();
        wire[field] = value;
        refuse(wire, "migration_manifest_arm_shape", field);
    }
    for (object, key) in [
        ("/arm_provenance", "segments"),
        ("/arm_provenance", "step_sources"),
        ("/arm_provenance/segments/0", "state_after"),
        ("/arm_provenance/segments/0", "donor"),
        ("/arm_provenance/segments/0", "end"),
        (
            "/arm_provenance/segments/0/state_after",
            "resolution_identity",
        ),
        ("/arm_provenance/step_sources/0", "origin"),
        ("/arm_provenance/step_sources/0", "donor_step"),
        ("/arm_provenance/step_sources/0/origin", "step_id"),
        ("/arm_provenance/step_sources/0/origin", "migration_id"),
    ] {
        let mut wire = original.clone();
        wire.pointer_mut(object)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(key);
        refuse(wire, "invalid_canonical_value", key);
    }
    let step_source = &original["arm_provenance"]["step_sources"][0];
    for (field, value, code) in [
        ("/arm_provenance", Value::Null, "invalid_canonical_value"),
        (
            "/arm_provenance/segments/0/end",
            json!(-1),
            "invalid_canonical_value",
        ),
        (
            "/arm_provenance/segments/0/end",
            json!(2),
            "migration_manifest_arm_boundary",
        ),
        (
            "/arm_provenance/segments/0/state_after/semantics",
            json!("A".repeat(64)),
            "invalid_canonical_value",
        ),
        (
            "/arm_provenance/step_sources/0/origin/step_id",
            json!("a".repeat(256)),
            "invalid_canonical_value",
        ),
        (
            "/arm_provenance/segments/0/donor/name",
            json!("invalid/name"),
            "invalid_canonical_value",
        ),
        (
            "/arm_provenance/segments",
            json!([]),
            "migration_manifest_arm_step_source",
        ),
        (
            "/arm_provenance/step_sources",
            json!([]),
            "migration_manifest_arm_step_source",
        ),
        (
            "/arm_provenance/step_sources",
            json!([step_source, step_source]),
            "migration_manifest_arm_step_source",
        ),
        (
            "/arm_provenance/step_sources/0",
            json!({"derived":"resolution"}),
            "migration_manifest_arm_step_source",
        ),
        (
            "/arm_provenance/step_sources/0",
            json!({"derived":"assertion"}),
            "migration_manifest_arm_step_source",
        ),
        (
            "/arm_provenance/step_sources/0",
            json!({"derived":"data"}),
            "invalid_canonical_value",
        ),
        (
            "/arm_provenance/step_sources/0",
            json!({"derived":"assertion","donor_step":"seed","origin":step_source["origin"]}),
            "invalid_canonical_value",
        ),
    ] {
        let mut wire = original.clone();
        *wire.pointer_mut(field).unwrap() = value;
        refuse(wire, code, field);
    }
    for field in ["segments", "step_sources"] {
        let mut wire = original.clone();
        wire["arm_provenance"][field] =
            Value::Array(vec![Value::Null; MAX_CANONICAL_COLLECTION_LEN + 1]);
        refuse(wire, "canonical_collection_too_large", field);
    }
}

#[test]
fn provenance_changes_the_external_checksum_and_preserves_the_plan_fingerprint() {
    let (source, ctx) = parent_context();
    let arm = decode_verified_manifest(ARM, (&source, &ctx)).unwrap();
    let mut wire: Value = serde_json::from_slice(ARM).unwrap();
    // Local verification can validate these IDs without possessing the donor branch.
    wire["arm_provenance"]["step_sources"][0]["origin"]["step_id"] = json!("other");
    let edited =
        decode_verified_manifest(&serde_json::to_vec(&wire).unwrap(), (&source, &ctx)).unwrap();
    assert_eq!(arm.plan_fingerprint(), edited.plan_fingerprint());
    assert_ne!(
        verified_manifest_digest(&arm).unwrap(),
        verified_manifest_digest(&edited).unwrap()
    );
}
