//! The parity fixture for building a plan authority from downloaded
//! schema-authority bytes and their fingerprint, without a generated
//! package. Each SDK checks its own entry against it.

use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::query_plan::decode_query_plan;
use type_bridge_contract::schema::decode_declared_schema;
use type_bridge_orm::plan_authority::{QueryAuthority, verify_schema_authority};
use type_bridge_schema::{ManagedDeltaContext, build_schema_authority, encode_schema_authority};

const PURCHASE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/fixtures/plan_builder/purchase.json"
);
const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/fixtures/plan_builder/purchase_authority.json"
);

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

/// The purchase package's canonical authority bytes and fingerprint, as a
/// proxy serving the purchase package downloads them. The purchase plan in
/// `purchase.json` carries exactly the semantics an authority built from
/// these bytes gives plans. `TB_UPDATE_PLAN_BUILDER_FIXTURE=1` rewrites it.
#[test]
fn downloaded_purchase_authority_fixture_matches_the_package() {
    let purchase: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(PURCHASE).unwrap()).unwrap();
    let text = |key: &str| purchase[key].as_str().unwrap().to_owned();
    let declared = decode_declared_schema(&unhex(&text("declared_hex"))).unwrap();
    let package = build_schema_authority(
        &declared,
        declared.required_capabilities(),
        &ManagedDeltaContext::new(
            ManagedScopeId::new(text("scope")).unwrap(),
            SemanticProfileId::new(text("profile")).unwrap(),
            CapabilitySet::new(),
        ),
    )
    .unwrap();
    let bytes = encode_schema_authority(&package);
    let fingerprint = package.authority_fingerprint().digest().to_hex();

    let downloaded = QueryAuthority::from_schema_authority(&bytes, &fingerprint).unwrap();
    assert_eq!(
        downloaded.authority_fingerprint(),
        Some(fingerprint.as_str())
    );
    let plan = decode_query_plan(&unhex(&text("purchase_hex")), downloaded.declared()).unwrap();
    assert_eq!(
        plan.managed_semantics(),
        downloaded
            .context()
            .managed_state()
            .managed_semantic_schema()
    );

    // A fingerprint of other bytes, or no fingerprint at all, is refused.
    let other = format!(
        "{}{}",
        &fingerprint[..63],
        if fingerprint.ends_with('0') { '1' } else { '0' }
    );
    for (wrong, code) in [
        (other.as_str(), "schema_authority_fingerprint_mismatch"),
        ("", "schema_authority_fingerprint_invalid"),
        (
            &fingerprint.to_uppercase()[..],
            "schema_authority_fingerprint_invalid",
        ),
    ] {
        assert_eq!(
            verify_schema_authority(&bytes, wrong)
                .unwrap_err()
                .code()
                .as_str(),
            code
        );
    }

    let fixture = serde_json::json!({
        "scope": text("scope"),
        "profile": text("profile"),
        "authority_hex": hex(&bytes),
        "fingerprint": fingerprint,
        "mismatched_fingerprint": other,
        "purchase_hex": text("purchase_hex"),
    });
    let expected = format!("{}\n", serde_json::to_string_pretty(&fixture).unwrap());
    if std::env::var_os("TB_UPDATE_PLAN_BUILDER_FIXTURE").is_some() {
        std::fs::write(FIXTURE, &expected).unwrap();
    }
    assert_eq!(std::fs::read_to_string(FIXTURE).unwrap(), expected);
}
