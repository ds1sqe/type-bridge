//! Closed, replay-verified canonical schema migration manifests.

mod arm;
pub use arm::{
    ArmBoundaryState, ArmDerivedStep, ArmProvenance, ArmSegment, ArmStepOrigin, ArmStepSource,
};

use crate::function_dependencies::apply_delta;
use crate::function_dependencies::plan_schema_operations;
use std::collections::BTreeSet;
use type_bridge_contract::error_code::ErrorCode;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::codec::{from_canonical_json, to_canonical_json};
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::limits::{MAX_CANONICAL_COLLECTION_LEN, StructuralLimits};
use type_bridge_contract::managed_scope::{ManagedScopeBinding, SemanticProfileBinding};
use type_bridge_contract::migration::{
    MigrationAppLabel, MigrationFormat, MigrationId, MigrationManifestDigest, MigrationName,
    MigrationPlanFingerprint, MigrationStep, MigrationStepId, SchemaDeltaStep,
};
use type_bridge_contract::migration_assertion::{
    AssertionExpectation, decode_migration_assertion_plan,
};
use type_bridge_contract::migration_backfill::decode_attribute_backfill_plan;
use type_bridge_contract::migration_data::{DataProgram, DataStep};
use type_bridge_contract::query_plan::decode_query_plan;
use type_bridge_contract::schema::{
    DeclaredIdentityFingerprint, DeclaredSchema, decode_schema_delta,
};
use type_bridge_contract::schema_delta::ManagedSchemaState;
use type_bridge_contract::schema_fingerprint::{
    ManagedDeclaredIdentityFingerprint, ManagedSemanticSchemaFingerprint,
};
use type_bridge_contract::schema_lowering::SchemaLoweringProfileBinding;
use type_bridge_query::{
    MigrationAssertionValidationContext, ValidatedMigrationAssertionPlan, lower_condition_to_plan,
};
use type_bridge_schema::{
    DeltaError, ManagedDeltaContext, RequiredSafetyCondition, SafetyClass, SafetyCondition,
    SafetyConditionDomainIndex, SafetyDerivationProfile,
    derive_safety_conditions_with_domain_index, managed_schema_state, resolve,
};

use crate::legacy::{
    LEGACY_APPLIED_SET_ALGORITHM, LEGACY_APPLIED_SET_CANONICALIZATION, LEGACY_CHECKSUM_ALGORITHM,
    LegacyAppliedSetDigest, LegacyMigrationChecksum, LegacyMigrationId, LegacyMigrationReference,
};
use crate::profile::{MigrationProfile, lowering_profile_binding};

const MANIFEST_SCHEMA_CANONICALIZATION: &str = "typebridge.schema-c14n/v2";
const MANIFEST_CODEC: &str = "typebridge.canonical-json/v1";
const MANIFEST_DELTA_IR: &str = "typebridge.schema-delta/v1";

/// Trusted authoring input containing only context-free schema steps.
///
/// This type deliberately has no serialization implementation. Persisted bytes
/// can only be produced after replay by [`build_verified_manifest`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SchemaMigrationDraft {
    id: MigrationId,
    parents: Vec<MigrationId>,
    steps: Vec<MigrationStep>,
    legacy_parents: Vec<LegacyMigrationReference>,
    legacy_applied_set: Option<LegacyAppliedSetDigest>,
    profile_bridge: Option<MigrationProfile>,
    join: bool,
    arm_provenance: Option<ArmProvenance>,
}

impl SchemaMigrationDraft {
    /// Construct a draft, canonicalizing its set-like parent order.
    pub fn new<S>(
        id: MigrationId,
        mut parents: Vec<MigrationId>,
        steps: Vec<S>,
    ) -> Result<Self, Diagnostic>
    where
        S: Into<MigrationStep>,
    {
        let steps = steps.into_iter().map(Into::into).collect::<Vec<_>>();
        if steps.len() > MAX_CANONICAL_COLLECTION_LEN {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_STEP_LIMIT,
                "migration draft exceeds the canonical step-count ceiling",
            ));
        }
        parents.sort();
        if parents.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_DUPLICATE_PARENT,
                "migration draft contains a duplicate parent identity",
            ));
        }
        if parents.iter().any(|parent| parent == &id) {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_SELF_PARENT,
                "migration draft cannot name itself as a parent",
            ));
        }
        let mut step_ids = BTreeSet::new();
        for step in &steps {
            step.validate()?;
            if !step_ids.insert(step.id().clone()) {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_DUPLICATE_STEP_ID,
                    "migration draft contains a duplicate step identity",
                ));
            }
        }
        Ok(Self {
            id,
            parents,
            steps,
            legacy_parents: Vec::new(),
            legacy_applied_set: None,
            profile_bridge: None,
            join: false,
            arm_provenance: None,
        })
    }

    /// Construct a nonempty single-parent merge arm with recorded provenance (v3).
    pub fn arm(
        id: MigrationId,
        parent: MigrationId,
        steps: Vec<MigrationStep>,
        provenance: ArmProvenance,
    ) -> Result<Self, Diagnostic> {
        if steps.is_empty() {
            return Err(arm_shape_failure());
        }
        let mut draft = Self::new(id, vec![parent], steps)?;
        draft.arm_provenance = Some(provenance);
        Ok(draft)
    }

    /// Construct the step-free join of two or more parents (format v2).
    ///
    /// Build it against the first (smallest) parent's verified target schema.
    /// Its source and target are that one state; history graph validation
    /// requires every parent to reach it exactly. A database applies the join
    /// after one of its parents, so the join records which parent path ran.
    pub fn join(id: MigrationId, parents: Vec<MigrationId>) -> Result<Self, Diagnostic> {
        if parents.len() < 2 {
            return Err(join_shape_failure());
        }
        let mut draft = Self::new(id, parents, Vec::<MigrationStep>::new())?;
        draft.join = true;
        Ok(draft)
    }

    /// Construct the zero-operation profile-upgrade bridge draft.
    ///
    /// The bridge moves a history from the `from` TypeDB line to the line of
    /// the context it is built under. It carries no steps and exactly one
    /// parent: its source state is the parent's target under `from`, and its
    /// target state is the same declared schema under the newer profile.
    /// A retired `from` (see [`MigrationProfile::is_retired`]) is accepted for
    /// history replay and test construction only; the CLI refuses to author it.
    pub fn profile_bridge(
        id: MigrationId,
        parent: MigrationId,
        from: MigrationProfile,
    ) -> Result<Self, Diagnostic> {
        if parent == id {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_SELF_PARENT,
                "migration draft cannot name itself as a parent",
            ));
        }
        Ok(Self {
            id,
            parents: vec![parent],
            steps: Vec::new(),
            legacy_parents: Vec::new(),
            legacy_applied_set: None,
            profile_bridge: Some(from),
            join: false,
            arm_provenance: None,
        })
    }

    /// Construct the zero-operation legacy-frontier bridge draft.
    ///
    /// The bridge is the only manifest that names legacy parents; it carries
    /// no steps and no canonical parents, so its verified source and target
    /// are the identical reconstructed legacy head.
    pub fn legacy_bridge(
        id: MigrationId,
        mut legacy_parents: Vec<LegacyMigrationReference>,
        legacy_applied_set: LegacyAppliedSetDigest,
    ) -> Result<Self, Diagnostic> {
        if legacy_parents.is_empty() {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_EMPTY_LEGACY_FRONTIER,
                "a legacy-frontier bridge must name at least one legacy parent",
            ));
        }
        if legacy_parents.len() > MAX_CANONICAL_COLLECTION_LEN {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_LEGACY_FRONTIER_TOO_LARGE,
                "legacy-frontier bridge exceeds the canonical collection ceiling",
            ));
        }
        legacy_parents.sort();
        if legacy_parents
            .windows(2)
            .any(|pair| pair[0].id() == pair[1].id())
        {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_DUPLICATE_LEGACY_PARENT,
                "legacy-frontier bridge names a legacy identity twice",
            ));
        }
        Ok(Self {
            id,
            parents: Vec::new(),
            steps: Vec::new(),
            legacy_parents,
            legacy_applied_set: Some(legacy_applied_set),
            profile_bridge: None,
            join: false,
            arm_provenance: None,
        })
    }

    /// Return the compound migration identity.
    pub const fn id(&self) -> &MigrationId {
        &self.id
    }

    /// Return canonical-sorted parent identities.
    pub fn parents(&self) -> &[MigrationId] {
        &self.parents
    }

    /// Return ordered trusted schema steps.
    pub fn steps(&self) -> &[MigrationStep] {
        &self.steps
    }

    /// Return canonical-sorted legacy frontier references (bridge only).
    pub fn legacy_parents(&self) -> &[LegacyMigrationReference] {
        &self.legacy_parents
    }

    /// Return the complete released applied-set digest (bridge only).
    pub const fn legacy_applied_set(&self) -> Option<&LegacyAppliedSetDigest> {
        self.legacy_applied_set.as_ref()
    }

    /// Return the profile a profile-upgrade bridge moves from (bridge only).
    pub const fn profile_bridge_from(&self) -> Option<MigrationProfile> {
        self.profile_bridge
    }
}

/// The older TypeDB line a profile-upgrade bridge moves a history from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigrationProfileBridge {
    from: MigrationProfile,
    from_lowering_profile: SchemaLoweringProfileBinding,
    from_semantic_profile: SemanticProfileBinding,
}

impl MigrationProfileBridge {
    fn resolve(from: MigrationProfile) -> Result<Self, Diagnostic> {
        Ok(Self {
            from,
            from_lowering_profile: from.binding()?,
            from_semantic_profile: SemanticProfileBinding::resolve(from.semantic_profile_id())?,
        })
    }

    /// Return the closed registry profile the history moves from.
    pub const fn from(&self) -> MigrationProfile {
        self.from
    }

    /// Return the semantic-profile binding every bridge ancestor carries.
    pub const fn from_semantic_profile(&self) -> &SemanticProfileBinding {
        &self.from_semantic_profile
    }

    /// Return the lowering-profile binding every bridge ancestor carries.
    pub const fn from_lowering_profile(&self) -> &SchemaLoweringProfileBinding {
        &self.from_lowering_profile
    }
}

/// A manifest whose complete schema program has been replayed and recomputed.
///
/// The type is Serialize-free by design; use [`encode_verified_manifest`] so
/// canonical limits and the closed wire shape cannot be bypassed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedSchemaMigrationManifest {
    format: MigrationFormat,
    arm_provenance: Option<ArmProvenance>,
    id: MigrationId,
    legacy_parents: Vec<LegacyMigrationReference>,
    legacy_applied_set: Option<LegacyAppliedSetDigest>,
    lowering_profile: SchemaLoweringProfileBinding,
    managed_scope: ManagedScopeBinding,
    parents: Vec<MigrationId>,
    plan_fingerprint: MigrationPlanFingerprint,
    profile_bridge: Option<MigrationProfileBridge>,
    required_capabilities: CapabilitySet,
    reversible: bool,
    safety: SafetyClass,
    semantic_profile: SemanticProfileBinding,
    source_schema: DeclaredSchema,
    source_state: ManagedSchemaState,
    steps: Vec<MigrationStep>,
    target_schema: DeclaredSchema,
    target_state: ManagedSchemaState,
}

impl VerifiedSchemaMigrationManifest {
    /// Return the closed migration manifest format identifier.
    pub const fn format(&self) -> &MigrationFormat {
        &self.format
    }

    /// Return the content-derived migration identity.
    pub const fn id(&self) -> &MigrationId {
        &self.id
    }

    /// Return canonical parent migration identities.
    pub fn parents(&self) -> &[MigrationId] {
        &self.parents
    }

    /// Return canonical-sorted legacy frontier references (bridge only).
    pub fn legacy_parents(&self) -> &[LegacyMigrationReference] {
        &self.legacy_parents
    }

    /// Return the complete released applied-set digest (bridge only).
    pub const fn legacy_applied_set(&self) -> Option<&LegacyAppliedSetDigest> {
        self.legacy_applied_set.as_ref()
    }

    /// Return whether this manifest is the zero-operation legacy bridge.
    pub fn is_legacy_bridge(&self) -> bool {
        !self.legacy_parents.is_empty()
    }

    /// Return whether this manifest is the zero-operation profile-upgrade bridge.
    pub const fn is_profile_bridge(&self) -> bool {
        self.profile_bridge.is_some()
    }

    /// Return locally verified provenance for a v3 arm.
    pub const fn arm_provenance(&self) -> Option<&ArmProvenance> {
        self.arm_provenance.as_ref()
    }

    /// Return whether this manifest is a step-free join (format v2).
    pub const fn is_join(&self) -> bool {
        matches!(self.format, MigrationFormat::V2)
    }

    /// Return the older profile a profile-upgrade bridge moves from (bridge only).
    pub const fn profile_bridge(&self) -> Option<&MigrationProfileBridge> {
        self.profile_bridge.as_ref()
    }

    /// Return the verified migration steps in execution order.
    pub fn steps(&self) -> &[MigrationStep] {
        &self.steps
    }

    /// Return the managed-scope binding verified during replay.
    pub const fn managed_scope(&self) -> &ManagedScopeBinding {
        &self.managed_scope
    }

    /// Return the semantic-profile binding verified during replay.
    pub const fn semantic_profile(&self) -> &SemanticProfileBinding {
        &self.semantic_profile
    }

    /// Return the provider lowering-profile binding verified during replay.
    pub const fn lowering_profile(&self) -> &SchemaLoweringProfileBinding {
        &self.lowering_profile
    }

    /// Return the capabilities required to execute every step.
    pub const fn required_capabilities(&self) -> &CapabilitySet {
        &self.required_capabilities
    }

    /// Return the highest verifier-effective policy floor in the migration plan.
    ///
    /// Raw operation classifications remain visible on lowered statement
    /// units. A normally backfill-required constraint over a provably empty
    /// source domain carries a `Conditional` manifest floor after the verifier
    /// discharges it; policy never receives a general backfill waiver.
    pub const fn safety(&self) -> SafetyClass {
        self.safety
    }

    /// Return whether the verified migration has a complete inverse plan.
    pub const fn reversible(&self) -> bool {
        self.reversible
    }

    /// Return the canonical execution-plan fingerprint.
    pub const fn plan_fingerprint(&self) -> &MigrationPlanFingerprint {
        &self.plan_fingerprint
    }

    /// Return the exact managed schema state expected before execution.
    pub const fn source_state(&self) -> &ManagedSchemaState {
        &self.source_state
    }

    /// Return the replay-authoritative declared schema at this migration's source.
    ///
    /// This is verified runtime state and is deliberately absent from the
    /// canonical manifest wire, whose source identity claims remain unchanged.
    pub const fn source_schema(&self) -> &DeclaredSchema {
        &self.source_schema
    }

    /// Return the exact managed schema state expected after execution.
    pub const fn target_state(&self) -> &ManagedSchemaState {
        &self.target_state
    }

    /// Return the replay-authoritative declared target schema.
    pub const fn target_schema(&self) -> &DeclaredSchema {
        &self.target_schema
    }
}

/// Replay a trusted draft against an exact declared source and managed context.
pub fn build_verified_manifest(
    draft: SchemaMigrationDraft,
    context: (&DeclaredSchema, &ManagedDeltaContext),
) -> Result<VerifiedSchemaMigrationManifest, Diagnostic> {
    for step in &draft.steps {
        if let Some((_, plan)) = step.as_backfill() {
            plan.require_new_authoring()?;
        }
    }
    rebuild_verified_manifest(draft, context)
}

fn rebuild_verified_manifest(
    draft: SchemaMigrationDraft,
    context: (&DeclaredSchema, &ManagedDeltaContext),
) -> Result<VerifiedSchemaMigrationManifest, Diagnostic> {
    let (source_schema, delta_context) = context;
    let source_state =
        managed_schema_state(source_schema, delta_context).map_err(delta_diagnostic)?;
    let managed_scope = ManagedScopeBinding::exclusive(delta_context.scope_id().clone())?;
    if source_state.scope() != &managed_scope {
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_MANIFEST_SCOPE_MISMATCH,
            "managed source state does not match the verification scope binding",
        ));
    }
    let semantic_profile =
        SemanticProfileBinding::resolve(delta_context.semantic_profile().clone())?;
    let lowering_profile = lowering_profile_binding(delta_context.semantic_profile())?;
    let safety_profile =
        SafetyDerivationProfile::new(semantic_profile.clone(), lowering_profile.clone())?;

    let SchemaMigrationDraft {
        id,
        parents,
        steps,
        legacy_parents,
        legacy_applied_set,
        profile_bridge,
        join,
        arm_provenance,
    } = draft;
    let profile_bridge = profile_bridge
        .map(|from| {
            validate_profile_bridge_draft(from, &parents, &steps, &legacy_parents, delta_context)
        })
        .transpose()?;
    if legacy_parents.is_empty() {
        if legacy_applied_set.is_some() {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_LEGACY_APPLIED_SET_WITHOUT_BRIDGE,
                "an ordinary migration cannot carry a legacy applied-set digest",
            ));
        }
        if steps.is_empty() && profile_bridge.is_none() && !join {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_EMPTY_PROGRAM,
                "a migration without schema steps is valid only as a join, a legacy-frontier or a profile bridge",
            ));
        }
    } else {
        if legacy_applied_set.is_none() {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_LEGACY_APPLIED_SET_MISSING,
                "a legacy-frontier bridge requires its complete applied-set digest",
            ));
        }
        if !steps.is_empty() || !parents.is_empty() {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_BRIDGE_NOT_ZERO_OPERATION,
                "a legacy-frontier bridge carries no steps and no canonical parents",
            ));
        }
    }
    let mut current_schema = source_schema.clone();
    let mut required_capabilities = source_schema.required_capabilities().clone();
    let mut safety = SafetyClass::FormalOnly;
    let mut reversible = true;
    let mut pending_assertions = Vec::new();

    for step in &steps {
        if let Some(data) = step.as_data() {
            if !pending_assertions.is_empty() {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_ASSERTION_BEFORE_DATA,
                    "assertion steps must be immediately followed by a schema delta",
                ));
            }
            step.validate()?;
            step.required_capabilities()
                .ensure_supported_by(delta_context.available_capabilities())?;
            let intermediate =
                managed_schema_state(&current_schema, delta_context).map_err(delta_diagnostic)?;
            for program in std::iter::once(data.forward()).chain(data.reverse()) {
                if let DataProgram::Plan { plan } = program {
                    decode_query_plan(&to_canonical_json(plan)?, &current_schema)?;
                    if plan.managed_semantics() != intermediate.managed_semantic_schema() {
                        return Err(Diagnostic::new(
                            ErrorCode::MIGRATION_DATA_PLAN_SCHEMA_MISMATCH,
                            "data plan does not bind its historical intermediate schema",
                        ));
                    }
                }
            }
            for capability in step.required_capabilities().iter().cloned() {
                required_capabilities.insert(capability);
            }
            safety = safety.max(SafetyClass::Opaque);
            reversible &= data.reverse().is_some();
            continue;
        }
        if let Some((contract, plan)) = step.as_backfill() {
            if !pending_assertions.is_empty() {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_ASSERTION_BEFORE_BACKFILL,
                    "assertion steps must be immediately followed by a schema delta",
                ));
            }
            step.validate()?;
            step.required_capabilities()
                .ensure_supported_by(delta_context.available_capabilities())?;
            let intermediate_state =
                managed_schema_state(&current_schema, delta_context).map_err(delta_diagnostic)?;
            if plan.managed_semantics() != intermediate_state.managed_semantic_schema()
                || contract.source_semantics() != intermediate_state.managed_semantic_schema()
                || contract.target_semantics() != intermediate_state.managed_semantic_schema()
            {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_BACKFILL_SCHEMA_MISMATCH,
                    "backfill plan does not bind the exact historical intermediate schema",
                ));
            }
            validate_backfill_historical_schema(plan, &current_schema, delta_context)?;
            for capability in step.required_capabilities().iter().cloned() {
                required_capabilities.insert(capability);
            }
            safety = safety.max(SafetyClass::BackfillRequired);
            reversible &= contract.reverse().is_some();
            continue;
        }
        let Some(schema_step) = step.as_schema_delta() else {
            step.validate()?;
            step.required_capabilities()
                .ensure_supported_by(delta_context.available_capabilities())?;
            pending_assertions.push(step);
            continue;
        };
        let delta = schema_step.delta();
        if delta.source().scope() != &managed_scope || delta.target().scope() != &managed_scope {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_SCOPE_MISMATCH,
                "schema step crosses the verified managed scope lineage",
            ));
        }
        delta
            .required_capabilities()
            .ensure_supported_by(delta_context.available_capabilities())?;

        let target_schema = apply_delta(&current_schema, delta, delta_context).map_err(|_| {
            Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_STEP_CHAIN_MISMATCH,
                "schema step source does not chain from the preceding verified target",
            )
        })?;
        let planned = plan_schema_operations(&current_schema, &target_schema, delta_context)
            .map_err(|_| {
                Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_DEPENDENCY_PLAN_INVALID,
                    "schema step cannot be reproduced by the dependency planner",
                )
            })?;
        if planned != delta.operations() {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_DEPENDENCY_PLAN_MISMATCH,
                "schema step operations are not in the canonical dependency plan",
            ));
        }

        let coverage = verify_assertion_coverage(
            &pending_assertions,
            delta,
            &current_schema,
            &target_schema,
            &safety_profile,
        )?;
        for assertion in &pending_assertions {
            for capability in assertion.required_capabilities().iter().cloned() {
                required_capabilities.insert(capability);
            }
        }
        pending_assertions.clear();

        safety = safety.max(coverage.effective_safety());

        for capability in delta.required_capabilities().iter().cloned() {
            required_capabilities.insert(capability);
        }

        if let Some(reverse) = schema_step.contract().reverse() {
            let restored = apply_delta(&target_schema, reverse, delta_context).map_err(|_| {
                Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_INVERSE_REPLAY_MISMATCH,
                    "schema step inverse does not replay from its verified target",
                )
            })?;
            let planned_reverse = plan_schema_operations(&target_schema, &restored, delta_context)
                .map_err(|_| {
                    Diagnostic::new(
                        ErrorCode::MIGRATION_MANIFEST_INVERSE_PLAN_INVALID,
                        "schema step inverse has no dependency-safe plan",
                    )
                })?;
            if planned_reverse != reverse.operations()
                || restored.canonical_identity_bytes()?
                    != current_schema.canonical_identity_bytes()?
            {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_INVERSE_REPLAY_MISMATCH,
                    "schema step inverse does not restore the exact declared source",
                ));
            }
            reject_reverse_assertion_requirement(
                reverse,
                &target_schema,
                &restored,
                &safety_profile,
            )?;
        } else {
            reversible = false;
        }
        current_schema = target_schema;
    }

    if !pending_assertions.is_empty() {
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_MANIFEST_ORPHAN_ASSERTION,
            "assertion steps must be immediately followed by a schema delta",
        ));
    }

    let target_state =
        managed_schema_state(&current_schema, delta_context).map_err(delta_diagnostic)?;
    // A profile bridge starts where its parent ended, under the older
    // profile, and ends at the same declared schema under the newer one. It
    // is the only manifest whose two states differ by profile alone.
    let source_state = match &profile_bridge {
        None => source_state,
        Some(bridge) => {
            reversible = false;
            let from_context = ManagedDeltaContext::new(
                delta_context.scope_id().clone(),
                bridge.from.semantic_profile_id(),
                delta_context.available_capabilities().clone(),
            );
            managed_schema_state(source_schema, &from_context).map_err(delta_diagnostic)?
        }
    };
    if let Some(provenance) = &arm_provenance {
        provenance.verify(&source_state, &steps)?;
    }
    let plan_fingerprint = MigrationPlanFingerprint::compute(&steps)?;
    Ok(VerifiedSchemaMigrationManifest {
        format: if join {
            MigrationFormat::V2
        } else if arm_provenance.is_some() {
            MigrationFormat::V3
        } else {
            MigrationFormat::V1
        },
        id,
        arm_provenance,
        legacy_parents,
        legacy_applied_set,
        lowering_profile,
        managed_scope,
        parents,
        plan_fingerprint,
        profile_bridge,
        required_capabilities,
        reversible,
        safety,
        semantic_profile,
        source_schema: source_schema.clone(),
        source_state,
        steps,
        target_schema: current_schema,
        target_state,
    })
}

fn validate_profile_bridge_draft(
    from: MigrationProfile,
    parents: &[MigrationId],
    steps: &[MigrationStep],
    legacy_parents: &[LegacyMigrationReference],
    delta_context: &ManagedDeltaContext,
) -> Result<MigrationProfileBridge, Diagnostic> {
    if !steps.is_empty() || parents.len() != 1 || !legacy_parents.is_empty() {
        return Err(profile_bridge_shape_failure());
    }
    let to = MigrationProfile::for_semantic_profile(delta_context.semantic_profile()).ok_or_else(
        || {
            Diagnostic::new(
                ErrorCode::SCHEMA_LOWERING_SEMANTIC_PROFILE_UNSUPPORTED,
                "no schema-transition registry exists for the semantic profile",
            )
        },
    )?;
    if from >= to {
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_MANIFEST_PROFILE_BRIDGE_NOT_UPGRADE,
            "a profile bridge must move from a strictly older profile than its own",
        )
        .with_detail(
            "from_profile",
            from.semantic_profile_id().as_str().to_owned(),
        )
        .with_detail("to_profile", to.semantic_profile_id().as_str().to_owned()));
    }
    MigrationProfileBridge::resolve(from)
}

fn arm_shape_failure() -> Diagnostic {
    Diagnostic::new(
        ErrorCode::MIGRATION_MANIFEST_ARM_SHAPE,
        "only a nonempty single-parent v3 arm carries arm provenance",
    )
}

fn join_shape_failure() -> Diagnostic {
    Diagnostic::new(
        ErrorCode::MIGRATION_MANIFEST_JOIN_SHAPE,
        "a join carries at least two parents, no steps and no bridge members",
    )
}

fn profile_bridge_shape_failure() -> Diagnostic {
    Diagnostic::new(
        ErrorCode::MIGRATION_MANIFEST_PROFILE_BRIDGE_SHAPE,
        "a profile bridge carries no steps, no legacy parents and exactly one parent",
    )
}

fn validate_backfill_historical_schema(
    plan: &type_bridge_contract::migration_backfill::AttributeBackfillPlan,
    schema: &DeclaredSchema,
    context: &ManagedDeltaContext,
) -> Result<(), Diagnostic> {
    let resolved = resolve(schema, context.semantic_profile()).map_err(|diagnostics| {
        diagnostics
            .iter()
            .next()
            .map(|diagnostic| diagnostic.diagnostic().clone())
            .unwrap_or_else(|| {
                Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_BACKFILL_RESOLUTION_FAILED,
                    "backfill historical schema resolution failed without a diagnostic",
                )
            })
    })?;
    let owner = resolved.types().get(plan.owner()).ok_or_else(|| {
        Diagnostic::new(
            ErrorCode::MIGRATION_MANIFEST_BACKFILL_OWNER_MISSING,
            "backfill owner does not exist in the historical intermediate schema",
        )
    })?;
    for (role, attribute) in [
        ("source", plan.source()),
        ("destination", plan.destination()),
        ("partition", plan.partition().stable_attribute()),
    ] {
        let attribute_type = type_bridge_contract::id::TypeId::new(
            type_bridge_contract::id::TypeKind::Attribute,
            attribute.label().as_str(),
        )?;
        let resolved_attribute = resolved.types().get(&attribute_type);
        if role != "partition"
            && plan.mode() == type_bridge_contract::query_plan::TypeMatchMode::IsaExact
            && resolved_attribute.is_some_and(|attribute| attribute.is_abstract())
        {
            return Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_ABSTRACT_EXACT_OWNERSHIP,
                "abstract ownership labels require isa, not isa!",
            ));
        }
        let source_owned = role == "source"
            && resolved_attribute.is_some_and(|attribute_type| {
                std::iter::once(plan.owner())
                    .chain(owner.subtypes())
                    .any(|candidate| {
                        resolved.types().get(candidate).is_some_and(|candidate| {
                            candidate.is_constructible()
                                && candidate.owns().keys().any(|owned| {
                                    owned == attribute
                                        || (plan.mode()
                                            == type_bridge_contract::query_plan::TypeMatchMode::Isa
                                            && attribute_type
                                                .subtypes()
                                                .iter()
                                                .any(|subtype| subtype.label() == owned.label()))
                                })
                        })
                    })
            });
        if !source_owned && !owner.owns().contains_key(attribute) {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_BACKFILL_ATTRIBUTE_NOT_OWNED,
                "backfill attribute is not effectively owned by the historical owner",
            )
            .with_detail("attribute_role", role)
            .with_detail("attribute", attribute.label().as_str().to_owned()));
        }
    }
    if !owner
        .key_attributes()
        .contains(plan.partition().stable_attribute())
    {
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_MANIFEST_BACKFILL_PARTITION_NOT_KEY,
            "backfill partition attribute must be an effective key of the historical owner",
        ));
    }
    Ok(())
}

/// Decode canonical bytes and return only a fully replay-verified manifest.
pub fn decode_verified_manifest(
    bytes: &[u8],
    context: (&DeclaredSchema, &ManagedDeltaContext),
) -> Result<VerifiedSchemaMigrationManifest, Diagnostic> {
    let candidate = from_canonical_json::<ManifestCandidate>(bytes)?;
    candidate.validate_header()?;
    let draft = candidate.into_draft(context)?;
    let verified = rebuild_verified_manifest(draft, context)?;
    if encode_verified_manifest(&verified)? != bytes {
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_MANIFEST_VERIFICATION_MISMATCH,
            "manifest claims do not equal the replay-derived verified encoding",
        ));
    }
    Ok(verified)
}

/// Read only the untrusted identity header needed to order chain decoding.
///
/// The returned identities carry no verification authority: callers must still
/// decode the same bytes through `decode_verified_manifest` before any graph,
/// planning, or execution use.
pub(crate) fn peek_manifest_identity(
    bytes: &[u8],
) -> Result<(MigrationId, Vec<MigrationId>), Diagnostic> {
    let candidate = from_canonical_json::<ManifestCandidate>(bytes)?;
    candidate.validate_header()?;
    let id = candidate.id.rebuild()?;
    let parents = candidate
        .parents
        .iter()
        .map(MigrationIdCandidate::rebuild)
        .collect::<Result<Vec<_>, _>>()?;
    Ok((id, parents))
}

/// Read only the untrusted semantic profile needed to pick a replay context.
///
/// Like [`peek_manifest_identity`], this carries no verification authority:
/// replay under the peeked profile must still re-encode the exact bytes.
pub(crate) fn peek_manifest_semantic_profile(
    bytes: &[u8],
) -> Result<SemanticProfileId, Diagnostic> {
    let candidate = from_canonical_json::<ManifestCandidate>(bytes)?;
    candidate.validate_header()?;
    SemanticProfileId::new(candidate.contract.semantic_profile.id.as_str())
}

/// Inspect only whether an untrusted canonical candidate declares the legacy
/// bridge shape needed to select its genesis authority.
///
/// This is deliberately not verification authority. Callers use it only to
/// reject a bridge whose companion adopted-genesis artifact is absent before
/// replay decoding would otherwise use the wrong (empty) genesis.
pub(crate) fn peek_manifest_declares_legacy_bridge(bytes: &[u8]) -> Result<bool, Diagnostic> {
    let candidate = from_canonical_json::<ManifestCandidate>(bytes)?;
    candidate.validate_header()?;
    Ok(!candidate.legacy_parents.is_empty())
}

/// Encode a verified manifest under the bounded canonical JSON contract.
pub fn encode_verified_manifest(
    manifest: &VerifiedSchemaMigrationManifest,
) -> Result<Vec<u8>, Diagnostic> {
    to_canonical_json(&ManifestWire::from_verified(manifest))
}

/// Compute the external raw full-SHA256 digest of exact canonical manifest bytes.
pub fn verified_manifest_digest(
    manifest: &VerifiedSchemaMigrationManifest,
) -> Result<MigrationManifestDigest, Diagnostic> {
    Ok(MigrationManifestDigest::compute(&encode_verified_manifest(
        manifest,
    )?))
}

fn verified_forward_safety(
    safety: SafetyClass,
    verifier_resolved: bool,
) -> Result<SafetyClass, Diagnostic> {
    if verifier_resolved {
        return match safety {
            SafetyClass::Conditional => Ok(SafetyClass::Conditional),
            // An operation that normally needs backfill becomes executable
            // only when exact source-domain proof shows its anchor has no
            // possible instances. Retain a Conditional manifest floor rather
            // than relabeling the transition as generally additive.
            SafetyClass::BackfillRequired => Ok(SafetyClass::Conditional),
            _ => Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_INVALID_RESOLVED_SAFETY,
                "verifier resolution targets an operation outside the resolvable safety classes",
            )),
        };
    }
    match safety {
        SafetyClass::FormalOnly
        | SafetyClass::SchemaMetadata
        | SafetyClass::Additive
        | SafetyClass::Conditional
        | SafetyClass::Destructive => Ok(safety),
        SafetyClass::BackfillRequired | SafetyClass::Opaque | SafetyClass::Unsupported => {
            Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_UNRESOLVED_SAFETY,
                "migration manifest cannot carry unresolved backfill, opaque, or unsupported work",
            ))
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VerifiedAssertionCoverage {
    discharged_operation_indices: Vec<usize>,
    effective_safety: SafetyClass,
    validated: Vec<ValidatedMigrationAssertionPlan>,
}

impl VerifiedAssertionCoverage {
    pub(crate) fn discharged_operation_indices(&self) -> &[usize] {
        &self.discharged_operation_indices
    }

    pub(crate) const fn effective_safety(&self) -> SafetyClass {
        self.effective_safety
    }

    pub(crate) fn validated(&self) -> &[ValidatedMigrationAssertionPlan] {
        &self.validated
    }
}

pub(crate) fn verify_assertion_coverage(
    assertions: &[&MigrationStep],
    delta: &type_bridge_contract::schema::SchemaDelta,
    source: &DeclaredSchema,
    target: &DeclaredSchema,
    profile: &SafetyDerivationProfile,
) -> Result<VerifiedAssertionCoverage, Diagnostic> {
    let mut required = Vec::new();
    let mut with_destructive_guards = Vec::new();
    let mut discharged_operation_indices = Vec::new();
    let mut effective_safety = SafetyClass::FormalOnly;
    let domain = SafetyConditionDomainIndex::new(source, target);
    for (operation_index, operation) in delta.operations().iter().enumerate() {
        let mut operation_requires_assertion = false;
        let derived = derive_safety_conditions_with_domain_index(
            operation_index,
            operation,
            source,
            target,
            profile,
            &domain,
        )?;
        for condition in derived.conditions() {
            match condition.policy() {
                SafetyClass::Conditional => {
                    operation_requires_assertion = true;
                    if matches!(condition.condition(), SafetyCondition::Unresolvable { .. }) {
                        return Err(Diagnostic::new(
                            ErrorCode::MIGRATION_MANIFEST_UNRESOLVABLE_CONDITIONAL_ASSERTION,
                            "conditional schema work has no canonical assertion representation",
                        ));
                    }
                    required.push(condition.clone());
                    with_destructive_guards.push(condition.clone());
                }
                SafetyClass::Destructive if condition.condition().is_resolvable() => {
                    with_destructive_guards.push(condition.clone());
                }
                _ => {}
            }
        }
        // A conditional operation is discharged either by assertion coverage
        // or by the verifier's condition-free proof (zero derived conditions
        // survive derivation only when the transition is proven safe).
        let discharged = operation_requires_assertion
            || derived.policy() == SafetyClass::Conditional
            || (derived.policy() == SafetyClass::BackfillRequired && derived.is_condition_free());
        if discharged {
            discharged_operation_indices.push(operation_index);
        }
        effective_safety =
            effective_safety.max(verified_forward_safety(derived.policy(), discharged)?);
    }

    let expected: &[RequiredSafetyCondition] = if assertions.is_empty() {
        if !required.is_empty() {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_MISSING_ASSERTION,
                "conditional schema work is missing verifier-derived assertions",
            ));
        }
        &[]
    } else if assertions.len() == required.len() {
        &required
    } else if assertions.len() == with_destructive_guards.len() {
        &with_destructive_guards
    } else {
        return Err(Diagnostic::new(
            if assertions.len() < required.len() {
                ErrorCode::MIGRATION_MANIFEST_MISSING_ASSERTION
            } else {
                ErrorCode::MIGRATION_MANIFEST_EXTRA_ASSERTION
            },
            "assertion count does not equal canonical verifier-derived coverage",
        ));
    };
    if expected.is_empty() && !assertions.is_empty() {
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_MANIFEST_EXTRA_ASSERTION,
            "schema delta has no verifier-derived assertion requirement",
        ));
    }

    let resolved = resolve(source, profile.semantic().id()).map_err(|diagnostics| {
        diagnostics
            .iter()
            .next()
            .map(|diagnostic| diagnostic.diagnostic().clone())
            .unwrap_or_else(|| {
                Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_ASSERTION_RESOLUTION_FAILED,
                    "assertion source resolution failed without a diagnostic",
                )
            })
    })?;
    let context = MigrationAssertionValidationContext::new(&resolved, delta.source());
    let mut validated_plans = Vec::with_capacity(expected.len());
    for (actual, condition) in assertions.iter().zip(expected) {
        let validated = lower_condition_to_plan(condition, &context, StructuralLimits::CANONICAL)?;
        let (contract, plan, expected) = actual.as_assertion().ok_or_else(|| {
            Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_ASSERTION_ORDER_MISMATCH,
                "assertion coverage contains a non-assertion step",
            )
        })?;
        if expected != AssertionExpectation::NoRows
            || plan.canonical_bytes()? != validated.plan().canonical_bytes()?
            || plan.fingerprint()? != validated.plan().fingerprint()?
        {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_ASSERTION_PLAN_MISMATCH,
                "persisted assertion does not equal verifier-derived canonical plan",
            ));
        }
        let rebuilt = MigrationStep::assertion(
            contract.id().clone(),
            validated.plan().clone(),
            AssertionExpectation::NoRows,
        )?;
        if &rebuilt != *actual {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_ASSERTION_CONTRACT_MISMATCH,
                "persisted assertion contract differs from verifier-derived claims",
            ));
        }
        validated_plans.push(validated);
    }
    Ok(VerifiedAssertionCoverage {
        discharged_operation_indices,
        effective_safety,
        validated: validated_plans,
    })
}

fn reject_reverse_assertion_requirement(
    reverse: &type_bridge_contract::schema::SchemaDelta,
    source: &DeclaredSchema,
    target: &DeclaredSchema,
    profile: &SafetyDerivationProfile,
) -> Result<(), Diagnostic> {
    match verify_assertion_coverage(&[], reverse, source, target, profile) {
        Ok(_) => Ok(()),
        Err(error)
            if matches!(
                error.code().as_str(),
                "migration_manifest_missing_assertion"
                    | "migration_manifest_unresolvable_conditional_assertion"
            ) =>
        {
            Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_REVERSE_REQUIRES_ASSERTIONS,
                "claimed reverse requires assertions that are not represented",
            ))
        }
        Err(error) if error.code().as_str() == "migration_manifest_unresolved_safety" => {
            Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_REVERSE_UNRESOLVED_SAFETY,
                "claimed reverse has unresolved non-assertion migration work",
            ))
        }
        Err(error) => Err(error),
    }
}

pub(crate) fn delta_diagnostic(error: DeltaError) -> Diagnostic {
    match error {
        DeltaError::Contract(diagnostic) => diagnostic,
        DeltaError::Schema(diagnostics) => diagnostics
            .iter()
            .next()
            .map(|diagnostic| diagnostic.diagnostic().clone())
            .unwrap_or_else(|| {
                Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_SCHEMA_VERIFICATION_FAILED,
                    "schema verification failed without a diagnostic",
                )
            }),
    }
}

#[derive(Serialize)]
struct ManifestWire<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    arm_provenance: Option<&'a ArmProvenance>,
    contract: ManifestContractWire<'a>,
    fingerprints: ManifestFingerprintsWire<'a>,
    format: &'a MigrationFormat,
    id: &'a MigrationId,
    #[serde(skip_serializing_if = "Option::is_none")]
    legacy_applied_set: Option<LegacyAppliedSetWire<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    legacy_parents: Vec<LegacyParentWire<'a>>,
    managed_scope: &'a ManagedScopeBinding,
    parents: &'a [MigrationId],
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_bridge: Option<ProfileBridgeWire<'a>>,
    required_capabilities: &'a CapabilitySet,
    resources: &'static [()],
    safety: ManifestSafetyWire,
    steps: &'a [MigrationStep],
}

impl<'a> ManifestWire<'a> {
    fn from_verified(manifest: &'a VerifiedSchemaMigrationManifest) -> Self {
        Self {
            arm_provenance: manifest.arm_provenance(),
            contract: ManifestContractWire {
                canonicalization: MANIFEST_SCHEMA_CANONICALIZATION,
                codec: MANIFEST_CODEC,
                delta_ir: MANIFEST_DELTA_IR,
                lowering_profile: &manifest.lowering_profile,
                semantic_profile: &manifest.semantic_profile,
            },
            fingerprints: ManifestFingerprintsWire {
                plan: &manifest.plan_fingerprint,
                source: ManifestEndpointFingerprintsWire {
                    declared_identity: manifest.source_state.managed_declared_identity(),
                    resolution_identity: manifest.source_state.declared_identity(),
                    semantics: manifest.source_state.managed_semantic_schema(),
                },
                target: ManifestEndpointFingerprintsWire {
                    declared_identity: manifest.target_state.managed_declared_identity(),
                    resolution_identity: manifest.target_state.declared_identity(),
                    semantics: manifest.target_state.managed_semantic_schema(),
                },
            },
            format: &manifest.format,
            id: &manifest.id,
            legacy_applied_set: manifest.legacy_applied_set.as_ref().map(|digest| {
                LegacyAppliedSetWire {
                    algorithm: digest.algorithm(),
                    canonicalization: digest.canonicalization(),
                    digest: digest.as_str(),
                }
            }),
            legacy_parents: manifest
                .legacy_parents
                .iter()
                .map(|reference| LegacyParentWire {
                    app_label: reference.id().app_label().as_str(),
                    checksum: LegacyChecksumWire {
                        algorithm: reference.checksum().algorithm(),
                        value: reference.checksum().as_str(),
                    },
                    name: reference.id().name().as_str(),
                })
                .collect(),
            managed_scope: &manifest.managed_scope,
            parents: &manifest.parents,
            profile_bridge: manifest
                .profile_bridge
                .as_ref()
                .map(|bridge| ProfileBridgeWire {
                    from_lowering_profile: &bridge.from_lowering_profile,
                    from_semantic_profile: &bridge.from_semantic_profile,
                }),
            required_capabilities: &manifest.required_capabilities,
            resources: &[],
            safety: ManifestSafetyWire {
                classification: manifest.safety,
                reversible: manifest.reversible,
            },
            steps: &manifest.steps,
        }
    }
}

#[derive(Serialize)]
struct ManifestContractWire<'a> {
    canonicalization: &'static str,
    codec: &'static str,
    delta_ir: &'static str,
    lowering_profile: &'a SchemaLoweringProfileBinding,
    semantic_profile: &'a SemanticProfileBinding,
}

#[derive(Serialize)]
struct ProfileBridgeWire<'a> {
    from_lowering_profile: &'a SchemaLoweringProfileBinding,
    from_semantic_profile: &'a SemanticProfileBinding,
}

#[derive(Serialize)]
struct ManifestFingerprintsWire<'a> {
    plan: &'a MigrationPlanFingerprint,
    source: ManifestEndpointFingerprintsWire<'a>,
    target: ManifestEndpointFingerprintsWire<'a>,
}

#[derive(Serialize)]
struct ManifestEndpointFingerprintsWire<'a> {
    declared_identity: &'a ManagedDeclaredIdentityFingerprint,
    resolution_identity: &'a DeclaredIdentityFingerprint,
    semantics: &'a ManagedSemanticSchemaFingerprint,
}

#[derive(Serialize)]
struct ManifestSafetyWire {
    classification: SafetyClass,
    reversible: bool,
}

#[derive(Serialize)]
struct LegacyParentWire<'a> {
    app_label: &'a str,
    checksum: LegacyChecksumWire<'a>,
    name: &'a str,
}

#[derive(Serialize)]
struct LegacyChecksumWire<'a> {
    algorithm: &'static str,
    value: &'a str,
}

#[derive(Serialize)]
struct LegacyAppliedSetWire<'a> {
    algorithm: &'static str,
    canonicalization: &'static str,
    digest: &'a str,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ManifestCandidate {
    #[serde(
        default,
        deserialize_with = "present_arm_provenance",
        skip_serializing_if = "Option::is_none"
    )]
    arm_provenance: Option<ArmProvenance>,
    contract: ManifestContractCandidate,
    fingerprints: ManifestFingerprintsCandidate,
    format: String,
    id: MigrationIdCandidate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legacy_applied_set: Option<LegacyAppliedSetCandidate>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    legacy_parents: Vec<LegacyParentCandidate>,
    managed_scope: ManagedScopeCandidate,
    parents: Vec<MigrationIdCandidate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile_bridge: Option<ProfileBridgeCandidate>,
    required_capabilities: CapabilitySet,
    resources: Vec<Value>,
    safety: ManifestSafetyCandidate,
    steps: Vec<Value>,
}

// Unlike omission, an explicit null is not a provenance object in any format.
fn present_arm_provenance<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Option<ArmProvenance>, D::Error> {
    ArmProvenance::deserialize(de).map(Some)
}

impl ManifestCandidate {
    fn validate_header(&self) -> Result<(), Diagnostic> {
        let format = MigrationFormat::new(&self.format)?;
        if (format == MigrationFormat::V3) != self.arm_provenance.is_some()
            || (format == MigrationFormat::V3
                && (self.parents.len() != 1
                    || self.steps.is_empty()
                    || self.profile_bridge.is_some()
                    || !self.legacy_parents.is_empty()
                    || self.legacy_applied_set.is_some()))
        {
            return Err(arm_shape_failure());
        }
        if self.contract.canonicalization != MANIFEST_SCHEMA_CANONICALIZATION
            || self.contract.codec != MANIFEST_CODEC
            || self.contract.delta_ir != MANIFEST_DELTA_IR
        {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_CONTRACT_MISMATCH,
                "manifest contract metadata is not supported",
            ));
        }
        if !self.resources.is_empty() {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_RESOURCES_NOT_EMPTY,
                "schema-only manifest resources must be exactly empty",
            ));
        }
        parse_safety(&self.safety.classification)?;
        Ok(())
    }

    fn into_draft(
        self,
        context: (&DeclaredSchema, &ManagedDeltaContext),
    ) -> Result<SchemaMigrationDraft, Diagnostic> {
        if MigrationFormat::new(&self.format)? == MigrationFormat::V2 {
            if self.profile_bridge.is_some()
                || !self.legacy_parents.is_empty()
                || self.legacy_applied_set.is_some()
                || !self.steps.is_empty()
            {
                return Err(join_shape_failure());
            }
            return SchemaMigrationDraft::join(
                self.id.rebuild()?,
                self.parents
                    .iter()
                    .map(MigrationIdCandidate::rebuild)
                    .collect::<Result<Vec<_>, _>>()?,
            );
        }
        if let Some(bridge) = &self.profile_bridge {
            if !self.legacy_parents.is_empty()
                || self.legacy_applied_set.is_some()
                || !self.steps.is_empty()
            {
                return Err(profile_bridge_shape_failure());
            }
            let [parent] = self.parents.as_slice() else {
                return Err(profile_bridge_shape_failure());
            };
            let from_id = SemanticProfileId::new(bridge.from_semantic_profile.id.as_str())?;
            let from = MigrationProfile::for_semantic_profile(&from_id).ok_or_else(|| {
                Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_PROFILE_BRIDGE_UNSUPPORTED_PROFILE,
                    "a profile bridge names a profile without a schema-transition registry",
                )
            })?;
            return SchemaMigrationDraft::profile_bridge(
                self.id.rebuild()?,
                parent.rebuild()?,
                from,
            );
        }
        if !self.legacy_parents.is_empty() {
            if !self.parents.is_empty() || !self.steps.is_empty() {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_BRIDGE_NOT_ZERO_OPERATION,
                    "a legacy-frontier bridge carries no steps and no canonical parents",
                ));
            }
            return SchemaMigrationDraft::legacy_bridge(
                self.id.rebuild()?,
                self.legacy_parents
                    .iter()
                    .map(LegacyParentCandidate::rebuild)
                    .collect::<Result<Vec<_>, _>>()?,
                self.legacy_applied_set
                    .as_ref()
                    .ok_or_else(|| {
                        Diagnostic::new(
                            ErrorCode::MIGRATION_MANIFEST_LEGACY_APPLIED_SET_MISSING,
                            "a legacy-frontier bridge requires its complete applied-set digest",
                        )
                    })?
                    .rebuild()?,
            );
        }
        if self.legacy_applied_set.is_some() {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_LEGACY_APPLIED_SET_WITHOUT_BRIDGE,
                "an ordinary migration cannot carry a legacy applied-set digest",
            ));
        }
        let mut draft = SchemaMigrationDraft::new(
            self.id.rebuild()?,
            self.parents
                .iter()
                .map(MigrationIdCandidate::rebuild)
                .collect::<Result<Vec<_>, _>>()?,
            {
                let mut current = context.0.clone();
                let mut steps = Vec::with_capacity(self.steps.len());
                for candidate in &self.steps {
                    let step = rebuild_step_candidate(candidate, &current)?;
                    if let Some(delta) = step.as_schema_delta() {
                        current = apply_delta(&current, delta.delta(), context.1)
                            .map_err(delta_diagnostic)?;
                    }
                    steps.push(step);
                }
                steps
            },
        )?;
        draft.arm_provenance = self.arm_provenance;
        Ok(draft)
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ManifestContractCandidate {
    canonicalization: String,
    codec: String,
    delta_ir: String,
    lowering_profile: ProfileBindingCandidate,
    semantic_profile: ProfileBindingCandidate,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ProfileBridgeCandidate {
    from_lowering_profile: ProfileBindingCandidate,
    from_semantic_profile: ProfileBindingCandidate,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ProfileBindingCandidate {
    fingerprint: Value,
    id: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MigrationIdCandidate {
    app_label: String,
    name: String,
}

impl MigrationIdCandidate {
    fn rebuild(&self) -> Result<MigrationId, Diagnostic> {
        Ok(MigrationId::from_components(
            MigrationAppLabel::new(self.app_label.clone())?,
            MigrationName::new(self.name.clone())?,
        ))
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LegacyParentCandidate {
    app_label: String,
    checksum: LegacyChecksumCandidate,
    name: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LegacyChecksumCandidate {
    algorithm: String,
    value: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct LegacyAppliedSetCandidate {
    algorithm: String,
    canonicalization: String,
    digest: String,
}

impl LegacyAppliedSetCandidate {
    fn rebuild(&self) -> Result<LegacyAppliedSetDigest, Diagnostic> {
        if self.algorithm != LEGACY_APPLIED_SET_ALGORITHM
            || self.canonicalization != LEGACY_APPLIED_SET_CANONICALIZATION
        {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_LEGACY_APPLIED_SET_CONTRACT,
                "legacy applied-set binding carries unsupported digest vocabulary",
            ));
        }
        LegacyAppliedSetDigest::new(self.digest.clone())
    }
}

impl LegacyParentCandidate {
    fn rebuild(&self) -> Result<LegacyMigrationReference, Diagnostic> {
        if self.checksum.algorithm != LEGACY_CHECKSUM_ALGORITHM {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_LEGACY_CHECKSUM_ALGORITHM,
                "legacy parent checksum carries an unsupported algorithm tag",
            ));
        }
        Ok(LegacyMigrationReference::new(
            LegacyMigrationId::new(self.app_label.clone(), self.name.clone())?,
            LegacyMigrationChecksum::new(self.checksum.value.clone())?,
        ))
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ManagedScopeCandidate {
    id: String,
    profile: ProfileBindingCandidate,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ManifestFingerprintsCandidate {
    plan: Value,
    source: ManifestEndpointFingerprintsCandidate,
    target: ManifestEndpointFingerprintsCandidate,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ManifestEndpointFingerprintsCandidate {
    declared_identity: Value,
    resolution_identity: Value,
    semantics: Value,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ManifestSafetyCandidate {
    classification: String,
    reversible: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SchemaStepCandidate {
    contract: SchemaStepContractCandidate,
    delta: Value,
    kind: String,
}

impl SchemaStepCandidate {
    fn rebuild(&self) -> Result<MigrationStep, Diagnostic> {
        let delta = decode_schema_delta(&to_canonical_json(&self.delta)?)?;
        let reverse = self
            .contract
            .reverse
            .as_ref()
            .map(|reverse| decode_schema_delta(&to_canonical_json(reverse)?))
            .transpose()?;
        let trusted = SchemaDeltaStep::new(
            MigrationStepId::new(self.contract.id.clone())?,
            delta,
            reverse,
        )?;
        if to_canonical_json(self)? != trusted.canonical_bytes()? {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_STEP_CONTRACT_MISMATCH,
                "schema step claims do not match the trusted delta-derived contract",
            ));
        }
        Ok(MigrationStep::from(trusted))
    }
}

fn rebuild_step_candidate(
    value: &Value,
    schema: &DeclaredSchema,
) -> Result<MigrationStep, Diagnostic> {
    let kind = value
        .as_object()
        .and_then(|object| object.get("kind"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_MISSING_STEP_KIND,
                "migration step requires a closed kind discriminator",
            )
        })?;
    let bytes = to_canonical_json(value)?;
    match kind {
        "schema_delta" => from_canonical_json::<SchemaStepCandidate>(&bytes)?.rebuild(),
        "assertion" => from_canonical_json::<AssertionStepCandidate>(&bytes)?.rebuild(),
        "backfill" => from_canonical_json::<BackfillStepCandidate>(&bytes)?.rebuild(),
        "data" => from_canonical_json::<DataStepCandidate>(&bytes)?.rebuild(schema),
        _ => Err(Diagnostic::new(
            ErrorCode::MIGRATION_MANIFEST_UNKNOWN_STEP_KIND,
            "migration step kind is not in the closed step vocabulary",
        )),
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct BackfillStepCandidate {
    contract: BackfillStepContractCandidate,
    kind: String,
    plan: Value,
}

impl BackfillStepCandidate {
    fn rebuild(&self) -> Result<MigrationStep, Diagnostic> {
        if self.kind != "backfill" {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_BACKFILL_KIND_MISMATCH,
                "persisted backfill kind is not supported",
            ));
        }
        let plan = decode_attribute_backfill_plan(&to_canonical_json(&self.plan)?)?;
        let trusted =
            MigrationStep::backfill(MigrationStepId::new(self.contract.id.clone())?, plan)?;
        if to_canonical_json(self)? != trusted.canonical_bytes()? {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_BACKFILL_CONTRACT_MISMATCH,
                "backfill step claims do not match the trusted plan-derived contract",
            ));
        }
        Ok(trusted)
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AssertionStepCandidate {
    contract: AssertionStepContractCandidate,
    expected: String,
    kind: String,
    plan: Value,
}

impl AssertionStepCandidate {
    fn rebuild(&self) -> Result<MigrationStep, Diagnostic> {
        if self.kind != "assertion" || self.expected != "no_rows" {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_ASSERTION_KIND_MISMATCH,
                "persisted assertion kind or expectation is not supported",
            ));
        }
        let plan = decode_migration_assertion_plan(&to_canonical_json(&self.plan)?)?;
        let trusted = MigrationStep::assertion(
            MigrationStepId::new(self.contract.id.clone())?,
            plan,
            AssertionExpectation::NoRows,
        )?;
        if to_canonical_json(self)? != trusted.canonical_bytes()? {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MANIFEST_ASSERTION_CONTRACT_MISMATCH,
                "assertion step claims do not match the trusted plan-derived contract",
            ));
        }
        Ok(trusted)
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AssertionStepContractCandidate {
    id: String,
    plan_fingerprint: Value,
    recovery: String,
    required_capabilities: CapabilitySet,
    retry: String,
    source_semantics: Value,
    target_semantics: Value,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct BackfillStepContractCandidate {
    id: String,
    plan_fingerprint: Value,
    recovery: String,
    required_capabilities: CapabilitySet,
    retry: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reverse: Option<String>,
    source_semantics: Value,
    target_semantics: Value,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SchemaStepContractCandidate {
    delta_fingerprint: Value,
    id: String,
    recovery: String,
    required_capabilities: CapabilitySet,
    retry: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reverse: Option<Value>,
    source_semantics: Value,
    target_semantics: Value,
}

fn parse_safety(value: &str) -> Result<SafetyClass, Diagnostic> {
    match value {
        "formal_only" => Ok(SafetyClass::FormalOnly),
        "schema_metadata" => Ok(SafetyClass::SchemaMetadata),
        "additive" => Ok(SafetyClass::Additive),
        "conditional" => Ok(SafetyClass::Conditional),
        "backfill_required" => Ok(SafetyClass::BackfillRequired),
        "destructive" => Ok(SafetyClass::Destructive),
        "opaque" => Ok(SafetyClass::Opaque),
        "unsupported" => Ok(SafetyClass::Unsupported),
        _ => Err(Diagnostic::new(
            ErrorCode::MIGRATION_MANIFEST_UNKNOWN_SAFETY,
            "manifest safety classification is not in the closed eight-class vocabulary",
        )),
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DataStepCandidate {
    kind: String,
    step: DataStepBodyCandidate,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DataStepBodyCandidate {
    id: String,
    forward: DataProgramCandidate,
    reverse: Option<DataProgramCandidate>,
}
#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum DataProgramCandidate {
    Plan { plan: Value },
    Typeql { text: String },
    User { step_id: String },
}
impl DataProgramCandidate {
    fn rebuild(self, schema: &DeclaredSchema) -> Result<DataProgram, Diagnostic> {
        Ok(match self {
            Self::Plan { plan } => DataProgram::Plan {
                plan: Box::new(decode_query_plan(&to_canonical_json(&plan)?, schema)?),
            },
            Self::Typeql { text } => DataProgram::Typeql { text },
            Self::User { step_id } => DataProgram::User {
                step_id: MigrationStepId::new(step_id)?,
            },
        })
    }
}
impl DataStepCandidate {
    fn rebuild(self, schema: &DeclaredSchema) -> Result<MigrationStep, Diagnostic> {
        if self.kind != "data" {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_DATA_KIND_MISMATCH,
                "data step has the wrong kind",
            ));
        }
        Ok(MigrationStep::Data(DataStep::new(
            MigrationStepId::new(self.step.id)?,
            self.step.forward.rebuild(schema)?,
            self.step
                .reverse
                .map(|value| value.rebuild(schema))
                .transpose()?,
        )?))
    }
}
