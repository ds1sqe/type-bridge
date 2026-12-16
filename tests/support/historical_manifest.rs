//! Construct a v1 history file with an identity reserved by current authoring.
use type_bridge_contract::{
    codec::to_canonical_json,
    migration::{MigrationId, MigrationStep},
    schema::DeclaredSchema,
};
use type_bridge_schema::ManagedDeltaContext;
use type_bridge_schema_migration::{
    SchemaMigrationDraft, VerifiedSchemaMigrationManifest, build_verified_manifest,
    decode_verified_manifest, encode_verified_manifest,
};

pub fn historical_manifest(
    id: MigrationId,
    parents: Vec<MigrationId>,
    steps: Vec<MigrationStep>,
    context: (&DeclaredSchema, &ManagedDeltaContext),
) -> VerifiedSchemaMigrationManifest {
    let draft = SchemaMigrationDraft::new(
        MigrationId::new(id.app_label().as_str(), "fixture").unwrap(),
        parents,
        steps,
    )
    .unwrap();
    let manifest = build_verified_manifest(draft, context).unwrap();
    let mut wire: serde_json::Value =
        serde_json::from_slice(&encode_verified_manifest(&manifest).unwrap()).unwrap();
    wire["id"] = serde_json::to_value(id).unwrap();
    decode_verified_manifest(&to_canonical_json(&wire).unwrap(), context).unwrap()
}
