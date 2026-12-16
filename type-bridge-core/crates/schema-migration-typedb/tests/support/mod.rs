//! Semantic profile selection for the connected-migration live suites.
//!
//! `TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE` names the workspace profile the
//! suite runs under (default `typedb-3.13.6/v1`). The servers it runs on are
//! the ones the connection gate admits.

use type_bridge_contract::fingerprint::SemanticProfileId;

/// Environment variable naming the live suite's semantic profile.
pub const PROFILE_ENV: &str = "TYPE_BRIDGE_MIGRATION_SEMANTIC_PROFILE";

/// The semantic profile the live suite runs under.
pub fn live_profile() -> SemanticProfileId {
    let profile = std::env::var(PROFILE_ENV).unwrap_or_else(|_| "typedb-3.13.6/v1".to_owned());
    let profile = SemanticProfileId::new(&profile)
        .unwrap_or_else(|error| panic!("{PROFILE_ENV}={profile:?} is invalid: {error}"));
    assert!(
        type_bridge_schema_migration_typedb::require_supported_migration_profile(&profile).is_ok(),
        "{PROFILE_ENV}={} cannot run connected migrations",
        profile.as_str()
    );
    profile
}
