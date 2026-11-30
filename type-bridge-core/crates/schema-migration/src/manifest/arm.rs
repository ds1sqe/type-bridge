//! Local wire claims for a v3 arm. Donor history is checked separately at merge time.

use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::fingerprint::FingerprintDigest;
use type_bridge_contract::limits::MAX_CANONICAL_COLLECTION_LEN;
use type_bridge_contract::migration::{MigrationId, MigrationStep, MigrationStepId};
use type_bridge_contract::schema_delta::ManagedSchemaState;

use super::MigrationIdCandidate;

/// Ordered donor boundaries and physical step labels of one merge arm.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArmProvenance {
    /// One entry per donor manifest in replay order, including zero-output donors.
    pub segments: Vec<ArmSegment>,
    /// One label per physical arm step in execution order.
    pub step_sources: Vec<ArmStepSource>,
}

/// A complete donor manifest's contribution to the arm.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArmSegment {
    /// Immediate donor manifest.
    #[serde(deserialize_with = "migration_id")]
    pub donor: MigrationId,
    /// Exclusive step offset in this arm.
    pub end: usize,
    /// Receiver-side state after the last contributed step.
    pub state_after: ArmBoundaryState,
}

/// The three endpoint digests in the enclosing arm's scope and profile.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArmBoundaryState {
    /// Managed declared identity.
    pub declared_identity: FingerprintDigest,
    /// Scope-independent declared identity.
    pub resolution_identity: FingerprintDigest,
    /// Managed schema semantics.
    pub semantics: FingerprintDigest,
}

impl From<&ManagedSchemaState> for ArmBoundaryState {
    fn from(state: &ManagedSchemaState) -> Self {
        Self {
            declared_identity: state.managed_declared_identity().as_fingerprint().digest(),
            resolution_identity: state.declared_identity().as_fingerprint().digest(),
            semantics: state.managed_semantic_schema().as_fingerprint().digest(),
        }
    }
}

/// The ordinary migration and local step that first defined a copied step.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArmStepOrigin {
    /// Defining migration identity.
    #[serde(deserialize_with = "migration_id")]
    pub migration_id: MigrationId,
    /// Step ID in that migration.
    #[serde(deserialize_with = "step_id")]
    pub step_id: MigrationStepId,
}

/// A physical arm step either carries an original identity or was derived locally.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ArmStepSource {
    /// Work copied from the donor covering this offset.
    Copied {
        /// Step ID in the immediate donor.
        #[serde(deserialize_with = "step_id")]
        donor_step: MigrationStepId,
        /// Original defining step, including through nested copies.
        origin: ArmStepOrigin,
    },
    /// Schema work authored for the receiving route.
    Derived {
        /// The kind of schema work authored.
        derived: ArmDerivedStep,
    },
}

/// Steps that can be derived locally when authoring an arm.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArmDerivedStep {
    /// Assertion derived for a schema delta.
    Assertion,
    /// Delta resolving the schema on this route.
    Resolution,
}

fn migration_id<'de, D: Deserializer<'de>>(de: D) -> Result<MigrationId, D::Error> {
    MigrationIdCandidate::deserialize(de)?
        .rebuild()
        .map_err(D::Error::custom)
}

fn step_id<'de, D: Deserializer<'de>>(de: D) -> Result<MigrationStepId, D::Error> {
    MigrationStepId::new(String::deserialize(de)?).map_err(D::Error::custom)
}

impl ArmProvenance {
    /// Verify against the steps *after* schema replay has verified every delta target.
    pub(super) fn verify(
        &self,
        source: &ManagedSchemaState,
        steps: &[MigrationStep],
    ) -> Result<(), Diagnostic> {
        if self.segments.len() > MAX_CANONICAL_COLLECTION_LEN
            || self.step_sources.len() > MAX_CANONICAL_COLLECTION_LEN
        {
            return Err(Diagnostic::new(
                ErrorCode::CANONICAL_COLLECTION_TOO_LARGE,
                "arm provenance exceeds the canonical collection ceiling",
            ));
        }
        if self.step_sources.len() != steps.len() {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_ARM_STEP_SOURCE,
                "the arm must label every physical step exactly once",
            ));
        }
        let mut start = 0;
        let mut state = ArmBoundaryState::from(source);
        for segment in &self.segments {
            let group = steps.get(start..segment.end).ok_or_else(boundary_error)?;
            if group
                .last()
                .is_some_and(|step| step.as_assertion().is_some())
            {
                return Err(boundary_error());
            }
            // Data, backfills and assertions leave the declared schema unchanged.
            // Each schema delta's full target was compared with apply_delta's result.
            if let Some(delta) = group.iter().rev().find_map(MigrationStep::as_schema_delta) {
                state = ArmBoundaryState::from(delta.delta().target());
            }
            if state != segment.state_after {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_ARM_BOUNDARY_STATE,
                    "recorded arm boundary state differs from the replayed schema",
                )
                .with_detail("donor", crate::history::display_id(&segment.donor))
                .with_detail("end", segment.end as i64));
            }
            start = segment.end;
        }
        for (index, (label, step)) in self.step_sources.iter().zip(steps).enumerate() {
            let valid = match label {
                ArmStepSource::Copied { .. } => index < start,
                ArmStepSource::Derived {
                    derived: ArmDerivedStep::Assertion,
                } => step.as_assertion().is_some(),
                ArmStepSource::Derived {
                    derived: ArmDerivedStep::Resolution,
                } => {
                    step.as_schema_delta().is_some() && (index < start || index + 1 == steps.len())
                }
            };
            if !valid {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_ARM_STEP_SOURCE,
                    "arm step source disagrees with its step kind or final resolution",
                )
                .with_detail("step_id", step.id().as_str().to_owned()));
            }
        }
        Ok(())
    }
}

fn boundary_error() -> Diagnostic {
    Diagnostic::new(
        ErrorCode::MIGRATION_MANIFEST_ARM_BOUNDARY,
        "arm segment ends must be ordered step offsets outside assertion groups",
    )
}
