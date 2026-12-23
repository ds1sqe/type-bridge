//! Immutable binding-neutral values for exact generated-model execution.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{RoleId, TypeId, TypeKind, is_canonical_thing_iid};
use type_bridge_contract::limits::{MAX_CANONICAL_BYTES, MAX_CANONICAL_COLLECTION_LEN};
use type_bridge_contract::projection::{
    BindingProjectionFingerprint, BindingTarget, ModelProjection, ProjectedModelForm,
    ProjectedModelUse, ProjectedMultiplicity, ReadRoleProjection,
};
use type_bridge_contract::query_steps::{Row, Thing, Value};
use type_bridge_contract::schema::{AnnotationKindId, OwnsFactId};
use type_bridge_contract::schema_fingerprint::SemanticSchemaFingerprint;
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticDetailValue, SdkDiagnosticMessage, SdkDiagnosticName, SdkDiagnosticPathSegment,
    SdkExecutionDiagnostic,
};
use type_bridge_contract::value::CanonicalValue;

use crate::runtime_projection::{
    InstalledRuntimeProjection, attribute_value_from_canonical, replace_sdk_path,
};
use crate::session::database::DatabaseExecutionIdentity;
use crate::value::AttributeValue;

/// Maximum members across one projected model value, including nested references.
pub const MAX_PROJECTED_MODEL_MEMBERS: usize = MAX_CANONICAL_COLLECTION_LEN;

/// Maximum canonical payload bytes across one projected model value.
pub const MAX_PROJECTED_MODEL_BYTES: usize = MAX_CANONICAL_BYTES;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProjectionBrand {
    semantic: SemanticSchemaFingerprint,
    target: BindingTarget,
    projection: BindingProjectionFingerprint,
}

/// Opaque model origin retained behind one exact generated facade.
///
/// Bindings cannot construct or inspect this value. Its debug form is
/// permanently redacted and its private, non-serializable payload is shared so
/// bindings can retain it cheaply without exposing an identity token. It
/// preserves same-database reference fencing and deleted-snapshot status
/// across facade reconstruction and later writes.
#[doc(hidden)]
#[derive(Clone)]
pub struct ProjectedReferenceOrigin {
    database: Option<Arc<DatabaseExecutionIdentity>>,
    deleted: bool,
}

impl ProjectedReferenceOrigin {
    fn for_database(database: DatabaseExecutionIdentity) -> Self {
        Self {
            database: Some(Arc::new(database)),
            deleted: false,
        }
    }

    /// Whether the retained value is a deleted root snapshot.
    #[must_use]
    pub fn is_deleted(&self) -> bool {
        self.deleted
    }
}

impl std::fmt::Debug for ProjectedReferenceOrigin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ProjectedReferenceOrigin([REDACTED])")
    }
}

impl ProjectionBrand {
    pub(crate) fn from_installed(installed: &InstalledRuntimeProjection) -> Self {
        Self {
            semantic: installed.projection().semantic_fingerprint().clone(),
            target: installed.projection().target(),
            projection: installed.projection().projection_fingerprint().clone(),
        }
    }

    pub(crate) fn validate(
        &self,
        installed: &InstalledRuntimeProjection,
        path: Vec<SdkDiagnosticPathSegment>,
    ) -> Result<(), SdkExecutionDiagnostic> {
        let expected_semantic = installed.projection().semantic_fingerprint();
        if &self.semantic != expected_semantic {
            return Err(generated_token_package_fingerprint_mismatch(
                path,
                expected_semantic.as_fingerprint(),
                self.semantic.as_fingerprint(),
            ));
        }
        if self.target != installed.projection().target() {
            return Err(generated_token_package_mismatch(path));
        }
        let expected_projection = installed.projection().projection_fingerprint();
        if &self.projection != expected_projection {
            return Err(generated_token_package_fingerprint_mismatch(
                path,
                expected_projection.as_fingerprint(),
                self.projection.as_fingerprint(),
            ));
        }
        Ok(())
    }

    pub(crate) const fn semantic(&self) -> &SemanticSchemaFingerprint {
        &self.semantic
    }

    pub(crate) const fn target(&self) -> BindingTarget {
        self.target
    }

    pub(crate) const fn projection(&self) -> &BindingProjectionFingerprint {
        &self.projection
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct ProjectedSize {
    members: usize,
    bytes: usize,
}

/// Allocation-free cached resource measure for one validated projected value.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectedResourceMeasure(ProjectedSize);

impl ProjectedResourceMeasure {
    /// Return the exact recursively charged member count.
    #[must_use]
    pub const fn members(self) -> usize {
        self.0.members
    }

    /// Return the exact recursively charged canonical byte count.
    #[must_use]
    pub const fn bytes(self) -> usize {
        self.0.bytes
    }
}

/// Binding-neutral resource accounting for one projected create payload.
///
/// This hidden SPI keeps generated bindings on the same total-member and byte
/// budget as [`ProjectedCreate::try_new`] without exposing representation or
/// target-language details.
#[doc(hidden)]
#[derive(Debug)]
pub struct ProjectedCreateBudget {
    type_id: TypeId,
    budget: ProjectedBudget,
}

#[derive(Clone, Copy, Debug, Default)]
struct ProjectedBudget(ProjectedSize);

#[derive(Clone, Copy)]
enum ValidationOrigin {
    Input,
    Hydration,
}

impl ProjectedBudget {
    fn add(
        &mut self,
        size: ProjectedSize,
        path: Vec<SdkDiagnosticPathSegment>,
    ) -> Result<(), SdkExecutionDiagnostic> {
        self.add_with_path(size, || path)
    }

    fn add_with_path(
        &mut self,
        size: ProjectedSize,
        path: impl FnOnce() -> Vec<SdkDiagnosticPathSegment>,
    ) -> Result<(), SdkExecutionDiagnostic> {
        let members = match self.0.members.checked_add(size.members) {
            Some(members) if members <= MAX_PROJECTED_MODEL_MEMBERS => members,
            Some(members) => return Err(member_limit(members, path())),
            None => return Err(member_limit(usize::MAX, path())),
        };
        let bytes = match self.0.bytes.checked_add(size.bytes) {
            Some(bytes) if bytes <= MAX_PROJECTED_MODEL_BYTES => bytes,
            Some(bytes) => return Err(byte_limit(bytes, path())),
            None => return Err(byte_limit(usize::MAX, path())),
        };
        self.0 = ProjectedSize { members, bytes };
        Ok(())
    }

    const fn finish(self) -> ProjectedSize {
        self.0
    }
}

/// One canonical scalar proven against an exact projected attribute type.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectedAttributeValue {
    brand: ProjectionBrand,
    attribute_type: TypeId,
    value: CanonicalValue,
    size: ProjectedSize,
}

impl ProjectedAttributeValue {
    /// Validate and brand one canonical scalar using installed projection authority.
    pub fn try_new(
        installed: &InstalledRuntimeProjection,
        attribute_type: TypeId,
        value: CanonicalValue,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        installed.validate_canonical_attribute_value(&attribute_type, &value)?;
        let bytes = type_id_bytes(&attribute_type)
            .checked_add(canonical_value_bytes(&value)?)
            .ok_or_else(|| byte_limit(usize::MAX, type_path(&attribute_type)))?;
        if bytes > MAX_PROJECTED_MODEL_BYTES {
            return Err(byte_limit(bytes, type_path(&attribute_type)));
        }
        Ok(Self {
            brand: ProjectionBrand::from_installed(installed),
            attribute_type,
            value,
            size: ProjectedSize { members: 1, bytes },
        })
    }

    /// Brand a scalar supplied for a model's effective ownership. If the
    /// attribute refuses the value, name the field that received it.
    #[doc(hidden)]
    pub fn try_new_for_field(
        installed: &InstalledRuntimeProjection,
        field: &OwnsFactId,
        value: CanonicalValue,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new(installed, attribute_type_for_field(field), value)
            .map_err(|diagnostic| replace_sdk_path(diagnostic, field_path(field.owner(), field)))
    }

    /// Validate and brand one canonical match-input scalar using installed
    /// projection authority.
    ///
    /// This is the binding-neutral inverse of [`Self::to_attribute_value`].
    /// Language facades use it to admit generated attribute wrappers as
    /// schema-function scalar arguments without duplicating any of the nine
    /// canonical scalar conversions.
    #[doc(hidden)]
    pub fn try_from_attribute_value(
        installed: &InstalledRuntimeProjection,
        attribute_type: TypeId,
        value: &AttributeValue,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let canonical =
            crate::runtime_projection::canonical_attribute_value(value).map_err(|code| {
                SdkExecutionDiagnostic::new(
                    code,
                    SdkDiagnosticMessage::new("projected scalar has the wrong canonical domain")
                        .expect("static projected-value message is canonical"),
                )
            })?;
        Self::try_new(installed, attribute_type, canonical)
    }

    /// Validate and brand one provider-hydrated scalar.
    ///
    /// Provider data that violates generated scalar authority is an integrity
    /// failure, while resource-limit and existing integrity failures retain
    /// their original categories.
    #[doc(hidden)]
    pub fn try_from_hydrated_attribute_value(
        installed: &InstalledRuntimeProjection,
        attribute_type: TypeId,
        value: &AttributeValue,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        // A malformed provider scalar violates the stored domain even when
        // its host constructor would report a canonical contract error.
        let canonical =
            crate::runtime_projection::canonical_attribute_value(value).map_err(|_| {
                stored_value_at(
                    ErrorCode::WRONG_SCALAR_DOMAIN,
                    "The provider scalar is outside its canonical domain",
                    type_path(&attribute_type),
                )
            })?;
        Self::try_from_hydrated_canonical_value(installed, attribute_type, canonical)
    }

    /// Validate and brand one exact canonical provider-hydrated scalar.
    ///
    /// This seam retains private canonical evidence, including the selected
    /// effective offset for either side of a named-zone daylight-saving
    /// overlap, while classifying invalid provider evidence as integrity.
    #[doc(hidden)]
    pub fn try_from_hydrated_canonical_value(
        installed: &InstalledRuntimeProjection,
        attribute_type: TypeId,
        value: CanonicalValue,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new(installed, attribute_type, value)
            .map_err(|diagnostic| diagnostic_for_origin(diagnostic, ValidationOrigin::Hydration))
    }

    /// Return the exact projected attribute identity.
    #[must_use]
    pub const fn attribute_type(&self) -> &TypeId {
        &self.attribute_type
    }

    /// Return the validated canonical scalar.
    #[must_use]
    pub const fn value(&self) -> &CanonicalValue {
        &self.value
    }

    /// Convert this branded canonical scalar into the canonical match-input value.
    ///
    /// Named time-zone values retain their exact resolved offset and authored
    /// zone spelling, and doubles retain their exact finite IEEE-754 value.
    #[doc(hidden)]
    #[must_use]
    pub fn to_attribute_value(&self) -> AttributeValue {
        attribute_value_from_canonical(&self.value)
    }

    /// Return the cached binding-neutral resource measure without allocation.
    #[doc(hidden)]
    #[must_use]
    pub const fn resource_measure(&self) -> ProjectedResourceMeasure {
        ProjectedResourceMeasure(self.size)
    }

    /// Return the semantic-schema brand carried by this value.
    #[must_use]
    pub const fn semantic_fingerprint(&self) -> &SemanticSchemaFingerprint {
        &self.brand.semantic
    }

    /// Return the exact binding target carried by this value.
    #[must_use]
    pub const fn binding_target(&self) -> BindingTarget {
        self.brand.target
    }

    /// Return the exact binding-projection brand carried by this value.
    #[must_use]
    pub const fn projection_fingerprint(&self) -> &BindingProjectionFingerprint {
        &self.brand.projection
    }

    /// Verify that this value belongs to the supplied installed projection.
    pub fn validate_for(
        &self,
        installed: &InstalledRuntimeProjection,
    ) -> Result<(), SdkExecutionDiagnostic> {
        self.brand
            .validate(installed, type_path(&self.attribute_type))?;
        installed.validate_canonical_attribute_value(&self.attribute_type, &self.value)
    }
}

/// A nonrecursive IID-or-key reference to one exact projected thing type.
#[derive(Clone, Debug)]
pub struct ProjectedReference {
    brand: ProjectionBrand,
    database_origin: Option<ProjectedReferenceOrigin>,
    type_id: TypeId,
    iid: Option<String>,
    keys: BTreeMap<OwnsFactId, ProjectedAttributeValue>,
    size: ProjectedSize,
}

impl PartialEq for ProjectedReference {
    fn eq(&self, other: &Self) -> bool {
        self.brand == other.brand
            && self.type_id == other.type_id
            && self.iid == other.iid
            && self.keys == other.keys
            && self.size == other.size
    }
}

impl Eq for ProjectedReference {}

impl ProjectedReference {
    /// Validate and brand one exact projected reference.
    pub fn try_new(
        installed: &InstalledRuntimeProjection,
        type_id: TypeId,
        iid: Option<String>,
        keys: Vec<(OwnsFactId, ProjectedAttributeValue)>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new_with_origin(installed, type_id, iid, keys, None)
    }

    /// Validate and brand one provider-hydrated, provider-free reference.
    ///
    /// This constructor is intentionally hydration-specific: it converts
    /// invalid provider identity or key evidence into an integrity diagnostic
    /// without exposing a generic diagnostic-category remapping API.
    #[doc(hidden)]
    pub fn try_new_for_hydration(
        installed: &InstalledRuntimeProjection,
        type_id: TypeId,
        iid: Option<String>,
        keys: Vec<(OwnsFactId, ProjectedAttributeValue)>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new_for_hydration_with_origin_carrier(installed, type_id, iid, keys, None)
    }

    /// Validate a provider-hydrated reference while restoring its opaque origin.
    #[doc(hidden)]
    pub fn try_new_for_hydration_with_origin_carrier(
        installed: &InstalledRuntimeProjection,
        type_id: TypeId,
        iid: Option<String>,
        keys: Vec<(OwnsFactId, ProjectedAttributeValue)>,
        origin: Option<ProjectedReferenceOrigin>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        refuse_deleted(origin.as_ref(), &type_id)?;
        Self::try_new_with_origin(installed, type_id, iid, keys, origin)
            .map_err(|diagnostic| diagnostic_for_origin(diagnostic, ValidationOrigin::Hydration))
    }

    /// Validate a reference while restoring an opaque hydrated origin.
    #[doc(hidden)]
    pub fn try_new_with_origin_carrier(
        installed: &InstalledRuntimeProjection,
        type_id: TypeId,
        iid: Option<String>,
        keys: Vec<(OwnsFactId, ProjectedAttributeValue)>,
        origin: Option<ProjectedReferenceOrigin>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new_with_origin(installed, type_id, iid, keys, origin)
    }

    pub(crate) fn try_new_for_database(
        installed: &InstalledRuntimeProjection,
        type_id: TypeId,
        iid: Option<String>,
        keys: Vec<(OwnsFactId, ProjectedAttributeValue)>,
        database_identity: DatabaseExecutionIdentity,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new_with_origin(
            installed,
            type_id,
            iid,
            keys,
            Some(ProjectedReferenceOrigin::for_database(database_identity)),
        )
    }

    fn try_new_with_origin(
        installed: &InstalledRuntimeProjection,
        type_id: TypeId,
        iid: Option<String>,
        keys: Vec<(OwnsFactId, ProjectedAttributeValue)>,
        database_origin: Option<ProjectedReferenceOrigin>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        refuse_deleted(database_origin.as_ref(), &type_id)?;
        let model = require_projected_thing_model(installed, &type_id)?;
        if model.reference_read().target_name().is_none() {
            return Err(diagnostic_at(
                ErrorCode::REFERENCE_FACET_NOT_PROJECTED,
                "The selected model has no generated reference facet",
                type_path(&type_id),
            ));
        }
        let mut budget = ProjectedBudget::default();
        budget.add(
            ProjectedSize {
                members: 1 + usize::from(iid.is_some()),
                bytes: type_id_bytes(&type_id) + iid.as_ref().map_or(0, String::len),
            },
            type_path(&type_id),
        )?;
        if iid
            .as_deref()
            .is_some_and(|value| !is_canonical_thing_iid(value))
        {
            return Err(diagnostic_at(
                ErrorCode::NONCANONICAL_IID,
                "The reference IID is not canonical TypeDB identity text",
                argument_path(&type_id, "iid"),
            ));
        }

        let iid = iid.map(|iid| iid.to_ascii_lowercase());

        let reference_keys = model
            .reference_read()
            .key_fields()
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        let mut validated = BTreeMap::new();
        for (index, (field_id, value)) in keys.into_iter().enumerate() {
            let path = indexed_field_path(&type_id, "keys", index, &field_id);
            budget.add(
                ProjectedSize {
                    members: 1,
                    bytes: owns_fact_bytes(&field_id),
                },
                path.clone(),
            )?;
            budget.add(value.size, path.clone())?;
            value.brand.validate(installed, path.clone())?;
            if field_id.owner() != &type_id || !reference_keys.contains(&field_id) {
                return Err(diagnostic_at(
                    ErrorCode::REFERENCE_KEY_NOT_PROJECTED,
                    "The ownership token is not an exact projected reference key",
                    path,
                ));
            }
            let expected_attribute = attribute_type_for_field(&field_id);
            if value.attribute_type != expected_attribute {
                return Err(diagnostic_at(
                    ErrorCode::FIELD_VALUE_ATTRIBUTE_MISMATCH,
                    "The branded scalar belongs to a different attribute type",
                    indexed_field_path(&type_id, "keys", index, &field_id),
                ));
            }
            installed.validate_canonical_field_value(&type_id, &field_id, &value.value)?;
            if validated.insert(field_id.clone(), value).is_some() {
                return Err(diagnostic_at(
                    ErrorCode::DUPLICATE_REFERENCE_KEY,
                    "The same projected reference key appears more than once",
                    indexed_field_path(&type_id, "keys", index, &field_id),
                ));
            }
        }
        if iid.is_none() && validated.is_empty() {
            return Err(diagnostic_at(
                ErrorCode::MISSING_REFERENCE_IDENTITY,
                "A projected reference requires a canonical IID or one projected key",
                type_path(&type_id),
            ));
        }
        if iid.is_none() && validated.len() != 1 {
            return Err(diagnostic_at(
                ErrorCode::AMBIGUOUS_REFERENCE_KEYS,
                "A key-backed projected reference requires exactly one key",
                argument_path(&type_id, "keys"),
            ));
        }
        Ok(Self {
            brand: ProjectionBrand::from_installed(installed),
            database_origin,
            type_id,
            iid,
            keys: validated,
            size: budget.finish(),
        })
    }

    /// Return the exact referenced thing type.
    #[must_use]
    pub const fn type_id(&self) -> &TypeId {
        &self.type_id
    }

    /// Return the canonical IID when this reference is IID-backed.
    #[must_use]
    pub fn iid(&self) -> Option<&str> {
        self.iid.as_deref()
    }

    /// Return deterministic exact projected key evidence.
    #[must_use]
    pub const fn keys(&self) -> &BTreeMap<OwnsFactId, ProjectedAttributeValue> {
        &self.keys
    }

    /// Return the cached binding-neutral resource measure without allocation.
    #[doc(hidden)]
    #[must_use]
    pub const fn resource_measure(&self) -> ProjectedResourceMeasure {
        ProjectedResourceMeasure(self.size)
    }

    /// Return the semantic-schema brand carried by this reference.
    #[must_use]
    pub const fn semantic_fingerprint(&self) -> &SemanticSchemaFingerprint {
        &self.brand.semantic
    }

    /// Return the exact binding target carried by this reference.
    #[must_use]
    pub const fn binding_target(&self) -> BindingTarget {
        self.brand.target
    }

    /// Return the exact binding-projection brand carried by this reference.
    #[must_use]
    pub const fn projection_fingerprint(&self) -> &BindingProjectionFingerprint {
        &self.brand.projection
    }

    pub(crate) fn database_identity(&self) -> Option<&DatabaseExecutionIdentity> {
        self.database_origin
            .as_ref()
            .and_then(|origin| origin.database.as_deref())
    }

    /// Clone the opaque hydrated database origin, when present.
    #[doc(hidden)]
    #[must_use]
    pub fn origin_carrier(&self) -> Option<ProjectedReferenceOrigin> {
        self.database_origin.clone()
    }

    /// Project the keys of a model supplied as a player. The record
    /// always requires a unique key lookup, regardless of its origin.
    pub fn from_player_keys(
        installed: &InstalledRuntimeProjection,
        type_id: TypeId,
        keys: Vec<(OwnsFactId, ProjectedAttributeValue)>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        if installed.projection().step_key(&type_id).is_none() {
            return Err(player_key_required(&type_id));
        }
        Self::try_new(installed, type_id, None, keys)
    }

    /// The value a relation write matches, even for a hydrated player.
    /// Snapshot identity stays available to explicit bindings only.
    pub fn player_key(
        &self,
        installed: &InstalledRuntimeProjection,
    ) -> Result<(&OwnsFactId, &ProjectedAttributeValue), SdkExecutionDiagnostic> {
        self.validate_for(installed)?;
        installed
            .projection()
            .step_key(&self.type_id)
            .and_then(|key| self.keys.get_key_value(key))
            .ok_or_else(|| player_key_required(&self.type_id))
    }

    /// Match a player exactly as the generated `get(key)` binding does.
    pub fn step_player(
        &self,
        installed: &InstalledRuntimeProjection,
    ) -> Result<Thing, SdkExecutionDiagnostic> {
        let (field, key) = self.player_key(installed)?;
        Ok(Thing::get(
            self.type_id.clone(),
            field.attribute().clone(),
            Value::literal(key.value().clone()),
        ))
    }

    /// Verify that this reference belongs to the supplied installed projection.
    pub fn validate_for(
        &self,
        installed: &InstalledRuntimeProjection,
    ) -> Result<(), SdkExecutionDiagnostic> {
        self.brand.validate(installed, type_path(&self.type_id))
    }
}

/// A player passed to a write as a value must supply a usable lookup key.
pub fn player_key_required(id: &TypeId) -> SdkExecutionDiagnostic {
    diagnostic_at(
        ErrorCode::INCOMPATIBLE_ROLE_PLAYER,
        "A player model needs one unambiguous lookup key. Otherwise pass a binding",
        type_path(id),
    )
}

/// One immutable nonrecursive hydrated role player.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectedRolePlayer {
    reference: ProjectedReference,
    evidence: ProjectedRolePlayerEvidence,
    size: ProjectedSize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ProjectedRolePlayerEvidence {
    Legacy,
    Reference,
    Complete {
        fields: BTreeMap<OwnsFactId, Vec<ProjectedAttributeValue>>,
        present_fields: BTreeSet<OwnsFactId>,
    },
}

impl ProjectedRolePlayer {
    /// Validate legacy hydrated nonrecursive role-player evidence.
    ///
    /// This compatibility constructor does not assert whether a historical
    /// binding hydrated a complete or reference facade. New common producers
    /// use the exact form-specific constructors below.
    pub fn try_new(
        installed: &InstalledRuntimeProjection,
        reference: ProjectedReference,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        reference.validate_for(installed)?;
        require_concrete_thing_model(installed, reference.type_id(), ValidationOrigin::Hydration)?;
        if reference.iid().is_none() {
            return Err(stored_value_at(
                ErrorCode::HYDRATED_PLAYER_IID_MISSING,
                "A hydrated role player requires a canonical provider IID",
                type_path(reference.type_id()),
            ));
        }
        let size = reference.size;
        Ok(Self {
            reference,
            evidence: ProjectedRolePlayerEvidence::Legacy,
            size,
        })
    }

    /// Validate one exact reference-form player for an exact read role.
    #[doc(hidden)]
    pub fn try_new_reference_for_hydration(
        installed: &InstalledRuntimeProjection,
        read_role: &ReadRoleProjection,
        reference: ProjectedReference,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        reference.validate_for(installed)?;
        let model = require_concrete_thing_model(
            installed,
            reference.type_id(),
            ValidationOrigin::Hydration,
        )?;
        if reference.iid().is_none() {
            return Err(stored_value_at(
                ErrorCode::HYDRATED_PLAYER_IID_MISSING,
                "A hydrated role player requires a canonical provider IID",
                type_path(reference.type_id()),
            ));
        }
        let selected = select_read_role_player_form(installed, read_role, reference.type_id())?;
        if selected != ProjectedModelForm::Reference {
            return Err(stored_value_at(
                ErrorCode::HYDRATED_ROLE_PLAYER_FORM_MISMATCH,
                "The hydrated role player form does not match its exact read-role projection",
                read_role_player_path(read_role, reference.type_id()),
            ));
        }
        validate_exact_hydrated_reference_keys(model, &reference)?;
        let size = reference.size;
        Ok(Self {
            reference,
            evidence: ProjectedRolePlayerEvidence::Reference,
            size,
        })
    }

    /// Validate one complete nonrecursive entity role player for an exact read role.
    ///
    /// The concrete player type selects its nearest projected role-player form.
    /// Complete relation players are rejected because relation materialization
    /// would recursively require their roles. Reference-form players continue
    /// to use [`Self::try_new_reference_for_hydration`].
    #[doc(hidden)]
    pub fn try_new_complete_for_hydration(
        installed: &InstalledRuntimeProjection,
        read_role: &ReadRoleProjection,
        reference: ProjectedReference,
        fields: Vec<(OwnsFactId, Vec<ProjectedAttributeValue>)>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        reference.validate_for(installed)?;
        let model = require_concrete_thing_model(
            installed,
            reference.type_id(),
            ValidationOrigin::Hydration,
        )?;
        if reference.iid().is_none() {
            return Err(stored_value_at(
                ErrorCode::HYDRATED_PLAYER_IID_MISSING,
                "A hydrated role player requires a canonical provider IID",
                type_path(reference.type_id()),
            ));
        }
        if reference.type_id().kind() != TypeKind::Entity {
            return Err(stored_value_at(
                ErrorCode::COMPLETE_RELATION_ROLE_PLAYER_UNSUPPORTED,
                "A complete nonrecursive role player must be an entity",
                read_role_player_path(read_role, reference.type_id()),
            ));
        }
        let selected = select_read_role_player_form(installed, read_role, reference.type_id())?;
        if selected != ProjectedModelForm::Complete {
            return Err(stored_value_at(
                ErrorCode::HYDRATED_ROLE_PLAYER_FORM_MISMATCH,
                "The hydrated role player form does not match its exact read-role projection",
                read_role_player_path(read_role, reference.type_id()),
            ));
        }

        let mut budget = ProjectedBudget::default();
        budget.add(
            ProjectedSize {
                members: 2,
                bytes: type_id_bytes(reference.type_id()) + reference.iid().map_or(0, str::len),
            },
            read_role_player_path(read_role, reference.type_id()),
        )?;
        let supplied = collect_unique_fields(
            reference.type_id(),
            fields,
            &mut budget,
            ValidationOrigin::Hydration,
        )?;
        let (fields, present_fields) =
            validate_read_fields(installed, reference.type_id(), model, supplied, &mut budget)?;
        validate_exact_hydrated_reference_keys(model, &reference)?;
        for field_id in model.reference_read().key_fields() {
            let Some(expected) = reference.keys().get(field_id) else {
                return Err(stored_value_at(
                    ErrorCode::HYDRATED_REFERENCE_KEY_MISMATCH,
                    "The complete role player does not retain its exact reference key",
                    field_path(reference.type_id(), field_id),
                ));
            };
            let Some([actual]) = fields.get(field_id).map(Vec::as_slice) else {
                return Err(stored_value_at(
                    ErrorCode::HYDRATED_REFERENCE_KEY_MISMATCH,
                    "The complete role player does not retain its exact reference key",
                    field_path(reference.type_id(), field_id),
                ));
            };
            if actual != expected {
                return Err(stored_value_at(
                    ErrorCode::HYDRATED_REFERENCE_KEY_MISMATCH,
                    "The complete role player does not retain its exact reference key",
                    field_path(reference.type_id(), field_id),
                ));
            }
        }
        Ok(Self {
            reference,
            evidence: ProjectedRolePlayerEvidence::Complete {
                fields,
                present_fields,
            },
            size: budget.finish(),
        })
    }

    /// Return the exact role-player type.
    #[must_use]
    pub const fn type_id(&self) -> &TypeId {
        self.reference.type_id()
    }

    /// Return the canonical mandatory role-player IID.
    #[must_use]
    pub fn iid(&self) -> &str {
        self.reference
            .iid()
            .expect("projected role-player construction requires an IID")
    }

    /// Return deterministic projected key evidence carried with the player.
    #[must_use]
    pub const fn keys(&self) -> &BTreeMap<OwnsFactId, ProjectedAttributeValue> {
        self.reference.keys()
    }

    /// Return the exact common-producer form, if this is not legacy evidence.
    #[must_use]
    pub const fn exact_form(&self) -> Option<ProjectedModelForm> {
        match &self.evidence {
            ProjectedRolePlayerEvidence::Legacy => None,
            ProjectedRolePlayerEvidence::Reference => Some(ProjectedModelForm::Reference),
            ProjectedRolePlayerEvidence::Complete { .. } => Some(ProjectedModelForm::Complete),
        }
    }

    /// Return complete nonrecursive fields, or an empty map for a reference player.
    #[must_use]
    pub const fn fields(&self) -> &BTreeMap<OwnsFactId, Vec<ProjectedAttributeValue>> {
        match &self.evidence {
            ProjectedRolePlayerEvidence::Complete { fields, .. } => fields,
            ProjectedRolePlayerEvidence::Legacy | ProjectedRolePlayerEvidence::Reference => {
                const EMPTY: &BTreeMap<OwnsFactId, Vec<ProjectedAttributeValue>> = &BTreeMap::new();
                EMPTY
            }
        }
    }

    /// Return whether a complete role-player field was explicitly present.
    #[must_use]
    pub fn field_is_present(&self, field: &OwnsFactId) -> bool {
        match &self.evidence {
            ProjectedRolePlayerEvidence::Complete { present_fields, .. } => {
                present_fields.contains(field)
            }
            ProjectedRolePlayerEvidence::Legacy | ProjectedRolePlayerEvidence::Reference => false,
        }
    }

    /// Return this role player's nonrecursive reference value.
    #[must_use]
    pub const fn reference(&self) -> &ProjectedReference {
        &self.reference
    }

    /// Return the cached binding-neutral resource measure without allocation.
    #[doc(hidden)]
    #[must_use]
    pub const fn resource_measure(&self) -> ProjectedResourceMeasure {
        ProjectedResourceMeasure(self.size)
    }

    #[doc(hidden)]
    pub fn form_for_read_role(
        installed: &InstalledRuntimeProjection,
        read_role: &ReadRoleProjection,
        concrete_type: &TypeId,
    ) -> Result<ProjectedModelForm, SdkExecutionDiagnostic> {
        select_read_role_player_form(installed, read_role, concrete_type)
    }

    /// Return the semantic-schema brand carried by this role player.
    #[must_use]
    pub const fn semantic_fingerprint(&self) -> &SemanticSchemaFingerprint {
        self.reference.semantic_fingerprint()
    }

    /// Return the exact binding target carried by this role player.
    #[must_use]
    pub const fn binding_target(&self) -> BindingTarget {
        self.reference.binding_target()
    }

    /// Return the exact binding-projection brand carried by this role player.
    #[must_use]
    pub const fn projection_fingerprint(&self) -> &BindingProjectionFingerprint {
        self.reference.projection_fingerprint()
    }

    /// Verify that this role player belongs to the supplied installed projection.
    pub fn validate_for(
        &self,
        installed: &InstalledRuntimeProjection,
    ) -> Result<(), SdkExecutionDiagnostic> {
        self.reference.validate_for(installed)
    }
}

fn validate_exact_hydrated_reference_keys(
    model: &ModelProjection,
    reference: &ProjectedReference,
) -> Result<(), SdkExecutionDiagnostic> {
    for field_id in model.reference_read().key_fields() {
        if !reference.keys().contains_key(field_id) {
            return Err(stored_value_at(
                ErrorCode::HYDRATED_REFERENCE_KEY_MISMATCH,
                "The exact hydrated role player is missing a projected reference key",
                field_path(reference.type_id(), field_id),
            ));
        }
    }
    if reference.keys().len() != model.reference_read().key_fields().len() {
        return Err(stored_value_at(
            ErrorCode::HYDRATED_REFERENCE_KEY_MISMATCH,
            "The exact hydrated role player carries a different projected reference key set",
            type_path(reference.type_id()),
        ));
    }
    Ok(())
}

impl ProjectedCreateBudget {
    /// Start the exact structural budget for one concrete generated create model.
    pub fn try_new(
        installed: &InstalledRuntimeProjection,
        type_id: &TypeId,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let model = require_creatable_thing_model(installed, type_id)?;
        let mut budget = ProjectedBudget::default();
        budget.add(
            ProjectedSize {
                members: 1,
                bytes: type_id_bytes(type_id),
            },
            type_path(type_id),
        )?;
        for field in model.create().fields() {
            let field_id = field.token();
            budget.add(
                ProjectedSize {
                    members: 1,
                    bytes: owns_fact_bytes(field_id),
                },
                field_path(type_id, field_id),
            )?;
        }
        for role_id in model.create().roles().keys() {
            budget.add(
                ProjectedSize {
                    members: 1,
                    bytes: role_id_bytes(role_id),
                },
                role_path(type_id, role_id),
            )?;
        }
        Ok(Self {
            type_id: type_id.clone(),
            budget,
        })
    }

    /// Charge one already-validated projected field value atomically.
    pub fn try_add_field_value(
        &mut self,
        installed: &InstalledRuntimeProjection,
        field_id: &OwnsFactId,
        index: usize,
        value: &ProjectedAttributeValue,
    ) -> Result<(), SdkExecutionDiagnostic> {
        self.try_add_field_values(installed, field_id, index, std::iter::once(value))
    }

    /// Validate and atomically charge a streamed chunk of exact field values.
    pub fn try_add_field_values<'a>(
        &mut self,
        installed: &InstalledRuntimeProjection,
        field_id: &OwnsFactId,
        start_index: usize,
        values: impl ExactSizeIterator<Item = &'a ProjectedAttributeValue>,
    ) -> Result<(), SdkExecutionDiagnostic> {
        let model = require_creatable_thing_model(installed, &self.type_id)?;
        let field = model
            .create()
            .fields()
            .iter()
            .find(|field| field.token() == field_id)
            .ok_or_else(|| {
                diagnostic_at(
                    ErrorCode::FIELD_NOT_CREATABLE,
                    "The ownership token is outside the selected create facet",
                    field_path(&self.type_id, field_id),
                )
            })?;
        let total = start_index.saturating_add(values.len());
        enforce_incremental_max_cardinality(
            field_path(&self.type_id, field_id),
            field.multiplicity(),
            total,
            ErrorCode::FIELD_CARDINALITY_VIOLATION,
            "The projected ownership violates its exact cardinality",
        )?;
        let expected_attribute = attribute_type_for_field(field_id);
        let mut candidate = self.budget;
        for (offset, value) in values.enumerate() {
            let index = start_index.saturating_add(offset);
            let path = || indexed_value_path(&self.type_id, field_id, index);
            value.brand.validate(installed, path())?;
            if value.attribute_type != expected_attribute {
                return Err(diagnostic_at(
                    ErrorCode::FIELD_VALUE_ATTRIBUTE_MISMATCH,
                    "The branded scalar belongs to a different attribute type",
                    path(),
                ));
            }
            installed.validate_canonical_field_value(&self.type_id, field_id, &value.value)?;
            candidate.add_with_path(value.size, || {
                indexed_value_path(&self.type_id, field_id, index)
            })?;
        }
        self.budget = candidate;
        Ok(())
    }

    /// Charge one already-validated projected role reference atomically.
    pub fn try_add_role_reference(
        &mut self,
        installed: &InstalledRuntimeProjection,
        role_id: &RoleId,
        index: usize,
        reference: &ProjectedReference,
    ) -> Result<(), SdkExecutionDiagnostic> {
        self.try_add_role_references(installed, role_id, index, std::iter::once(reference))
    }

    /// Validate and atomically charge a streamed chunk of exact role references.
    pub fn try_add_role_references<'a>(
        &mut self,
        installed: &InstalledRuntimeProjection,
        role_id: &RoleId,
        start_index: usize,
        references: impl ExactSizeIterator<Item = &'a ProjectedReference>,
    ) -> Result<(), SdkExecutionDiagnostic> {
        let model = require_creatable_thing_model(installed, &self.type_id)?;
        let role = model.create().roles().get(role_id).ok_or_else(|| {
            diagnostic_at(
                ErrorCode::ROLE_NOT_CREATABLE,
                "The role token is outside the selected create facet",
                role_path(&self.type_id, role_id),
            )
        })?;
        let token = model.query_tokens().roles().get(role_id).ok_or_else(|| {
            stored_value_at(
                ErrorCode::PROJECTED_ROLE_TOKEN_MISSING,
                "The create facet refers to an absent projected role token",
                role_path(&self.type_id, role_id),
            )
        })?;
        let total = start_index.saturating_add(references.len());
        // Unordered cardinality is checked after set normalization at completion.
        if !token.multiplicity().collection_mode().is_unordered() {
            enforce_incremental_max_cardinality(
                role_path(&self.type_id, role_id),
                role.multiplicity(),
                total,
                ErrorCode::ROLE_CARDINALITY_VIOLATION,
                "The projected role violates its exact cardinality",
            )?;
        }
        let mut candidate = self.budget;
        for (offset, reference) in references.enumerate() {
            let index = start_index.saturating_add(offset);
            let path = || indexed_player_path(&self.type_id, role_id, index, reference.type_id());
            reference.brand.validate(installed, path())?;
            if !role_domain_intersects(
                installed,
                role.players(),
                token.accepted_players(),
                reference.type_id(),
            ) {
                return Err(diagnostic_at(
                    ErrorCode::ROLE_PLAYER_NOT_ACCEPTED,
                    "The referenced thing type is outside the projected role-player domain",
                    path(),
                ));
            }
            candidate.add_with_path(reference.size, || {
                indexed_player_path(&self.type_id, role_id, index, reference.type_id())
            })?;
        }
        self.budget = candidate;
        Ok(())
    }
}

/// Check how many values a generated facade holds for one create member
/// against the member's projected cardinality, before the value is encoded.
///
/// `member` is the generated target name of a field or role of `type_id`.
/// The rule and codes are the ones encoding applies: no value for a
/// required member is `missing_required_field` / `missing_required_role`,
/// any other count outside the cardinality is `field_cardinality_violation`
/// / `role_cardinality_violation`, with `actual_count`, `minimum_count`, and
/// `maximum_count` details.
pub fn validate_projected_create_member_count(
    installed: &InstalledRuntimeProjection,
    type_id: &TypeId,
    member: &str,
    count: usize,
) -> Result<(), SdkExecutionDiagnostic> {
    let origin = ValidationOrigin::Input;
    let model = require_projected_thing_model(installed, type_id)?;
    let tokens = model.query_tokens();
    if let Some((field_id, _)) = tokens
        .fields()
        .iter()
        .find(|(_, token)| token.target_name().as_str() == member)
    {
        let field = model
            .create()
            .fields()
            .iter()
            .find(|field| field.token() == field_id)
            .ok_or_else(|| {
                diagnostic_at(
                    ErrorCode::FIELD_NOT_CREATABLE,
                    "The ownership token is outside the selected create facet",
                    field_path(type_id, field_id),
                )
            })?;
        return enforce_cardinality(type_id, field_id, field.multiplicity(), count, origin);
    }
    if let Some((role_id, _)) = tokens
        .roles()
        .iter()
        .find(|(_, token)| token.target_name().as_str() == member)
    {
        let role = model.create().roles().get(role_id).ok_or_else(|| {
            diagnostic_at(
                ErrorCode::ROLE_NOT_CREATABLE,
                "The role token is outside the selected create facet",
                role_path(type_id, role_id),
            )
        })?;
        return enforce_role_cardinality(type_id, role_id, role.multiplicity(), count, origin);
    }
    Err(diagnostic_at(
        ErrorCode::PROJECTED_MEMBER_UNKNOWN,
        "The member is not a field or role of the projected model",
        type_path(type_id),
    ))
}

/// Check how many values a provider row hydrated for one member against the
/// member's projected complete-read cardinality, before a binding builds its
/// host value.
///
/// `member` is the generated target name of a field or role of `type_id`.
/// The rule and codes are the ones [`ProjectedThing`] hydration applies, in
/// the `integrity` category: `missing_required_field` /
/// `missing_required_role` for no value, otherwise
/// `field_cardinality_violation` / `role_cardinality_violation`, with
/// `actual_count`, `minimum_count`, and `maximum_count` details.
pub fn validate_projected_hydrated_member_count(
    installed: &InstalledRuntimeProjection,
    type_id: &TypeId,
    member: &str,
    count: usize,
) -> Result<(), SdkExecutionDiagnostic> {
    let origin = ValidationOrigin::Hydration;
    let model = require_projected_thing_model(installed, type_id)
        .map_err(|diagnostic| diagnostic_for_origin(diagnostic, origin))?;
    let tokens = model.query_tokens();
    if let Some((field_id, _)) = tokens
        .fields()
        .iter()
        .find(|(_, token)| token.target_name().as_str() == member)
    {
        let field = model
            .complete_read()
            .fields()
            .iter()
            .find(|field| field.token() == field_id)
            .ok_or_else(|| {
                stored_value_at(
                    ErrorCode::FIELD_NOT_READABLE,
                    "The ownership token is outside the selected complete-read facet",
                    field_path(type_id, field_id),
                )
            })?;
        return enforce_cardinality(type_id, field_id, field.multiplicity(), count, origin);
    }
    if let Some((role_id, _)) = tokens
        .roles()
        .iter()
        .find(|(_, token)| token.target_name().as_str() == member)
    {
        let role = model.complete_read().roles().get(role_id).ok_or_else(|| {
            stored_value_at(
                ErrorCode::ROLE_NOT_READABLE,
                "The role token is outside the selected complete-read facet",
                role_path(type_id, role_id),
            )
        })?;
        return enforce_role_cardinality(type_id, role_id, role.multiplicity(), count, origin);
    }
    // A hydrated row naming an unknown member is a binding/projection
    // mismatch, not a stored value breaking an input rule.
    Err(match origin {
        ValidationOrigin::Input => diagnostic_at(
            ErrorCode::PROJECTED_MEMBER_UNKNOWN,
            "The member is not a field or role of the projected model",
            type_path(type_id),
        ),
        ValidationOrigin::Hydration => stored_value_at(
            ErrorCode::HYDRATED_MEMBER_UNKNOWN,
            "The hydrated member is not a field or role of the projected model",
            type_path(type_id),
        ),
    })
}

/// An immutable exact create payload for one projected entity or relation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectedCreate {
    brand: ProjectionBrand,
    type_id: TypeId,
    fields: BTreeMap<OwnsFactId, Vec<ProjectedAttributeValue>>,
    present_fields: BTreeSet<OwnsFactId>,
    roles: BTreeMap<RoleId, Vec<ProjectedReference>>,
    present_roles: BTreeSet<RoleId>,
    size: ProjectedSize,
    unsupported_ordered_member: Option<SdkDiagnosticPathSegment>,
}

impl ProjectedCreate {
    /// Validate and brand an exact generated-model create payload.
    pub fn try_new(
        installed: &InstalledRuntimeProjection,
        type_id: TypeId,
        fields: Vec<(OwnsFactId, Vec<ProjectedAttributeValue>)>,
        roles: Vec<(RoleId, Vec<ProjectedReference>)>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let model = require_creatable_thing_model(installed, &type_id)?;
        let mut budget = ProjectedBudget::default();
        budget.add(
            ProjectedSize {
                members: 1,
                bytes: type_id_bytes(&type_id),
            },
            type_path(&type_id),
        )?;
        let supplied_fields =
            collect_unique_fields(&type_id, fields, &mut budget, ValidationOrigin::Input)?;
        let supplied_roles =
            collect_unique_roles(&type_id, roles, &mut budget, ValidationOrigin::Input)?;
        let mut unsupported_ordered_member = None;
        let (fields, present_fields) = validate_create_fields(
            installed,
            &type_id,
            model,
            supplied_fields,
            &mut budget,
            &mut unsupported_ordered_member,
        )?;
        let (roles, present_roles) = validate_create_roles(
            installed,
            &type_id,
            model,
            supplied_roles,
            &mut budget,
            &mut unsupported_ordered_member,
        )?;
        let size = budget.finish();
        Ok(Self {
            unsupported_ordered_member,
            brand: ProjectionBrand::from_installed(installed),
            type_id,
            fields,
            present_fields,
            roles,
            present_roles,
            size,
        })
    }

    /// All measured providers reject nonempty lists; keep this refusal before IO.
    #[doc(hidden)]
    pub fn validate_native_write(&self) -> Result<(), SdkExecutionDiagnostic> {
        if let Some(member) = &self.unsupported_ordered_member {
            return Err(with_path(
                SdkExecutionDiagnostic::new(
                    ErrorCode::QUERY_PLAN_ORDERED_COLLECTION_UNSUPPORTED,
                    sdk_message("Supported TypeDB providers do not implement ordered list DML"),
                ),
                vec![
                    SdkDiagnosticPathSegment::Type(self.type_id.clone()),
                    member.clone(),
                ],
            ));
        }
        Ok(())
    }

    /// Return the exact projected model type.
    #[must_use]
    pub const fn type_id(&self) -> &TypeId {
        &self.type_id
    }

    /// Return deterministic exact ownership inputs, including normalized empty optionals.
    #[must_use]
    pub const fn fields(&self) -> &BTreeMap<OwnsFactId, Vec<ProjectedAttributeValue>> {
        &self.fields
    }

    /// Return deterministic exact role inputs, including normalized empty optionals.
    #[must_use]
    pub const fn roles(&self) -> &BTreeMap<RoleId, Vec<ProjectedReference>> {
        &self.roles
    }

    /// Return whether a normalized create field was explicitly supplied.
    #[must_use]
    pub fn field_is_present(&self, field: &OwnsFactId) -> bool {
        self.present_fields.contains(field)
    }

    /// Return whether a normalized create role was explicitly supplied.
    #[must_use]
    pub fn role_is_present(&self, role: &RoleId) -> bool {
        self.present_roles.contains(role)
    }

    /// Return the cached binding-neutral resource measure without allocation.
    #[doc(hidden)]
    #[must_use]
    pub const fn resource_measure(&self) -> ProjectedResourceMeasure {
        ProjectedResourceMeasure(self.size)
    }

    /// Return the semantic-schema brand carried by this create value.
    #[must_use]
    pub const fn semantic_fingerprint(&self) -> &SemanticSchemaFingerprint {
        &self.brand.semantic
    }

    /// Return the exact binding target carried by this create value.
    #[must_use]
    pub const fn binding_target(&self) -> BindingTarget {
        self.brand.target
    }

    /// Return the exact binding-projection brand carried by this create value.
    #[must_use]
    pub const fn projection_fingerprint(&self) -> &BindingProjectionFingerprint {
        &self.brand.projection
    }

    /// Bind the literal fields and key matches of a whole record in the
    /// same order and under the same tokens as a named step write.
    pub fn step_row(
        &self,
        installed: &InstalledRuntimeProjection,
    ) -> Result<Row, SdkExecutionDiagnostic> {
        self.validate_for(installed)?;
        self.validate_native_write()?;
        let fields = installed.projection().models()[&self.type_id]
            .query_tokens()
            .fields();
        let mut row = Row::default();
        for (field, values) in &self.fields {
            for value in values {
                row.fields.push((
                    fields[field].declaring_id().clone(),
                    Value::literal(value.value().clone()),
                ));
            }
        }
        for (role, players) in &self.roles {
            for player in players {
                row.players
                    .push((role.clone(), player.step_player(installed)?));
            }
        }
        Ok(row)
    }

    /// Verify that this create value belongs to the supplied installed projection.
    pub fn validate_for(
        &self,
        installed: &InstalledRuntimeProjection,
    ) -> Result<(), SdkExecutionDiagnostic> {
        self.brand.validate(installed, type_path(&self.type_id))
    }
}

/// An immutable completely hydrated exact projected thing.
#[derive(Clone, Debug)]
pub struct ProjectedThing {
    brand: ProjectionBrand,
    database_origin: Option<ProjectedReferenceOrigin>,
    type_id: TypeId,
    iid: String,
    fields: BTreeMap<OwnsFactId, Vec<ProjectedAttributeValue>>,
    present_fields: BTreeSet<OwnsFactId>,
    roles: BTreeMap<RoleId, Vec<ProjectedRolePlayer>>,
    present_roles: BTreeSet<RoleId>,
    size: ProjectedSize,
}

impl PartialEq for ProjectedThing {
    fn eq(&self, other: &Self) -> bool {
        self.brand == other.brand
            && self.type_id == other.type_id
            && self.iid == other.iid
            && self.fields == other.fields
            && self.present_fields == other.present_fields
            && self.roles == other.roles
            && self.present_roles == other.present_roles
            && self.size == other.size
    }
}

impl Eq for ProjectedThing {}

impl ProjectedThing {
    /// Validate and brand one complete projected provider result.
    pub fn try_new(
        installed: &InstalledRuntimeProjection,
        type_id: TypeId,
        iid: String,
        fields: Vec<(OwnsFactId, Vec<ProjectedAttributeValue>)>,
        roles: Vec<(RoleId, Vec<ProjectedRolePlayer>)>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new_with_origin(installed, type_id, iid, fields, roles, None)
    }

    /// Validate a complete provider result while restoring its opaque origin.
    #[doc(hidden)]
    pub fn try_new_with_origin_carrier(
        installed: &InstalledRuntimeProjection,
        type_id: TypeId,
        iid: String,
        fields: Vec<(OwnsFactId, Vec<ProjectedAttributeValue>)>,
        roles: Vec<(RoleId, Vec<ProjectedRolePlayer>)>,
        origin: Option<ProjectedReferenceOrigin>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new_with_origin(installed, type_id, iid, fields, roles, origin)
    }

    /// Validate one provider-hydrated exact model identity and IID.
    #[doc(hidden)]
    pub fn validate_hydrated_iid(
        installed: &InstalledRuntimeProjection,
        type_id: &TypeId,
        iid: &str,
    ) -> Result<(), SdkExecutionDiagnostic> {
        validate_hydrated_thing_identity(installed, type_id, iid).map(|_| ())
    }

    pub(crate) fn try_new_for_database(
        installed: &InstalledRuntimeProjection,
        type_id: TypeId,
        iid: String,
        fields: Vec<(OwnsFactId, Vec<ProjectedAttributeValue>)>,
        roles: Vec<(RoleId, Vec<ProjectedRolePlayer>)>,
        database_identity: DatabaseExecutionIdentity,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new_with_origin(
            installed,
            type_id,
            iid,
            fields,
            roles,
            Some(ProjectedReferenceOrigin::for_database(database_identity)),
        )
    }

    fn try_new_with_origin(
        installed: &InstalledRuntimeProjection,
        type_id: TypeId,
        iid: String,
        fields: Vec<(OwnsFactId, Vec<ProjectedAttributeValue>)>,
        roles: Vec<(RoleId, Vec<ProjectedRolePlayer>)>,
        database_origin: Option<ProjectedReferenceOrigin>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let model = validate_hydrated_thing_identity(installed, &type_id, &iid)?;
        let mut budget = ProjectedBudget::default();
        budget.add(
            ProjectedSize {
                members: 2,
                bytes: type_id_bytes(&type_id) + iid.len(),
            },
            type_path(&type_id),
        )?;
        let supplied_fields =
            collect_unique_fields(&type_id, fields, &mut budget, ValidationOrigin::Hydration)?;
        let supplied_roles =
            collect_unique_role_players(&type_id, roles, &mut budget, ValidationOrigin::Hydration)?;
        let (fields, present_fields) =
            validate_read_fields(installed, &type_id, model, supplied_fields, &mut budget)?;
        let (roles, present_roles) = validate_read_roles(
            installed,
            &type_id,
            model,
            supplied_roles,
            database_origin.as_ref(),
            &mut budget,
        )?;
        let size = budget.finish();
        Ok(Self {
            brand: ProjectionBrand::from_installed(installed),
            database_origin,
            type_id,
            iid,
            fields,
            present_fields,
            roles,
            present_roles,
            size,
        })
    }

    /// Return the exact concrete projected model type.
    #[must_use]
    pub const fn type_id(&self) -> &TypeId {
        &self.type_id
    }

    /// Return the canonical mandatory thing IID.
    #[must_use]
    pub fn iid(&self) -> &str {
        &self.iid
    }

    /// Return deterministic complete ownership evidence.
    #[must_use]
    pub const fn fields(&self) -> &BTreeMap<OwnsFactId, Vec<ProjectedAttributeValue>> {
        &self.fields
    }

    /// Return deterministic nonrecursive role-player evidence.
    #[must_use]
    pub const fn roles(&self) -> &BTreeMap<RoleId, Vec<ProjectedRolePlayer>> {
        &self.roles
    }

    /// Return whether a normalized hydrated field was explicitly present.
    #[must_use]
    pub fn field_is_present(&self, field: &OwnsFactId) -> bool {
        self.present_fields.contains(field)
    }

    /// Return whether a normalized hydrated role was explicitly present.
    #[must_use]
    pub fn role_is_present(&self, role: &RoleId) -> bool {
        self.present_roles.contains(role)
    }

    /// Return the cached binding-neutral resource measure without allocation.
    #[doc(hidden)]
    #[must_use]
    pub const fn resource_measure(&self) -> ProjectedResourceMeasure {
        ProjectedResourceMeasure(self.size)
    }

    /// Whether this value is a snapshot of a deleted thing.
    #[must_use]
    pub fn is_deleted(&self) -> bool {
        self.database_origin
            .as_ref()
            .is_some_and(ProjectedReferenceOrigin::is_deleted)
    }

    pub(crate) fn mark_deleted(&mut self) {
        // A proxy snapshot can be unbound. Only its root was deleted.
        let origin = self
            .database_origin
            .get_or_insert(ProjectedReferenceOrigin {
                database: None,
                deleted: false,
            });
        origin.deleted = true;
    }

    /// Derive an exact nonrecursive reference while preserving database origin.
    ///
    /// The reference carries this thing's canonical IID and one value for
    /// every projected reference key. Provider-hydrated things retain their
    /// private database execution identity; provider-free things remain
    /// unbound.
    pub fn try_to_reference(
        &self,
        installed: &InstalledRuntimeProjection,
    ) -> Result<ProjectedReference, SdkExecutionDiagnostic> {
        self.validate_for(installed)?;
        refuse_deleted(self.database_origin.as_ref(), &self.type_id)?;
        let model =
            require_concrete_thing_model(installed, &self.type_id, ValidationOrigin::Hydration)?;
        let mut keys = Vec::new();
        for field_id in model.reference_read().key_fields() {
            let Some([value]) = self.fields.get(field_id).map(Vec::as_slice) else {
                return Err(stored_value_at(
                    ErrorCode::HYDRATED_REFERENCE_KEY_INVALID,
                    "The hydrated thing does not carry one exact projected reference key",
                    field_path(&self.type_id, field_id),
                ));
            };
            keys.push((field_id.clone(), value.clone()));
        }
        ProjectedReference::try_new_with_origin(
            installed,
            self.type_id.clone(),
            Some(self.iid.clone()),
            keys,
            self.database_origin.clone(),
        )
        .map_err(|diagnostic| diagnostic_for_origin(diagnostic, ValidationOrigin::Hydration))
    }

    /// Clone the opaque hydrated database origin, when present.
    #[doc(hidden)]
    #[must_use]
    pub fn origin_carrier(&self) -> Option<ProjectedReferenceOrigin> {
        self.database_origin.clone()
    }

    /// Return the semantic-schema brand carried by this thing.
    #[must_use]
    pub const fn semantic_fingerprint(&self) -> &SemanticSchemaFingerprint {
        &self.brand.semantic
    }

    /// Return the exact binding target carried by this thing.
    #[must_use]
    pub const fn binding_target(&self) -> BindingTarget {
        self.brand.target
    }

    /// Return the exact binding-projection brand carried by this thing.
    #[must_use]
    pub const fn projection_fingerprint(&self) -> &BindingProjectionFingerprint {
        &self.brand.projection
    }

    /// Verify that this thing belongs to the supplied installed projection.
    pub fn validate_for(
        &self,
        installed: &InstalledRuntimeProjection,
    ) -> Result<(), SdkExecutionDiagnostic> {
        self.brand.validate(installed, type_path(&self.type_id))
    }
}

fn collect_unique_fields(
    type_id: &TypeId,
    fields: Vec<(OwnsFactId, Vec<ProjectedAttributeValue>)>,
    budget: &mut ProjectedBudget,
    origin: ValidationOrigin,
) -> Result<BTreeMap<OwnsFactId, Vec<ProjectedAttributeValue>>, SdkExecutionDiagnostic> {
    let mut supplied = BTreeMap::new();
    for (index, (field_id, values)) in fields.into_iter().enumerate() {
        let path = indexed_field_path(type_id, "fields", index, &field_id);
        budget.add(
            ProjectedSize {
                members: 1,
                bytes: owns_fact_bytes(&field_id),
            },
            path.clone(),
        )?;
        if supplied.insert(field_id.clone(), values).is_some() {
            return Err(origin_error(
                origin,
                ErrorCode::DUPLICATE_FIELD_TOKEN,
                "The same projected ownership token appears more than once",
                path,
            ));
        }
    }
    Ok(supplied)
}

fn collect_unique_roles<T>(
    type_id: &TypeId,
    roles: Vec<(RoleId, Vec<T>)>,
    budget: &mut ProjectedBudget,
    origin: ValidationOrigin,
) -> Result<BTreeMap<RoleId, Vec<T>>, SdkExecutionDiagnostic> {
    let mut supplied = BTreeMap::new();
    for (index, (role_id, players)) in roles.into_iter().enumerate() {
        let path = indexed_role_path(type_id, "roles", index, &role_id);
        budget.add(
            ProjectedSize {
                members: 1,
                bytes: role_id_bytes(&role_id),
            },
            path.clone(),
        )?;
        if supplied.insert(role_id.clone(), players).is_some() {
            return Err(origin_error(
                origin,
                ErrorCode::DUPLICATE_ROLE_TOKEN,
                "The same projected role token appears more than once",
                path,
            ));
        }
    }
    Ok(supplied)
}

fn collect_unique_role_players(
    type_id: &TypeId,
    roles: Vec<(RoleId, Vec<ProjectedRolePlayer>)>,
    budget: &mut ProjectedBudget,
    origin: ValidationOrigin,
) -> Result<BTreeMap<RoleId, Vec<ProjectedRolePlayer>>, SdkExecutionDiagnostic> {
    collect_unique_roles(type_id, roles, budget, origin)
}

type PresentFields = (
    BTreeMap<OwnsFactId, Vec<ProjectedAttributeValue>>,
    BTreeSet<OwnsFactId>,
);
type PresentReferenceRoles = (BTreeMap<RoleId, Vec<ProjectedReference>>, BTreeSet<RoleId>);
type PresentPlayerRoles = (BTreeMap<RoleId, Vec<ProjectedRolePlayer>>, BTreeSet<RoleId>);

fn validate_create_fields(
    installed: &InstalledRuntimeProjection,
    type_id: &TypeId,
    model: &ModelProjection,
    mut supplied: BTreeMap<OwnsFactId, Vec<ProjectedAttributeValue>>,
    budget: &mut ProjectedBudget,
    unsupported_ordered_member: &mut Option<SdkDiagnosticPathSegment>,
) -> Result<PresentFields, SdkExecutionDiagnostic> {
    let allowed = model
        .create()
        .fields()
        .iter()
        .map(|field| field.token())
        .collect::<BTreeSet<_>>();
    if let Some(field_id) = supplied.keys().find(|field_id| !allowed.contains(field_id)) {
        return Err(diagnostic_at(
            ErrorCode::FIELD_NOT_CREATABLE,
            "The ownership token is outside the selected create facet",
            field_path(type_id, field_id),
        ));
    }
    let present_fields = supplied.keys().cloned().collect();
    let mut output = BTreeMap::new();
    for field in model.create().fields() {
        let field_id = field.token();
        let token = model.query_tokens().fields().get(field_id).ok_or_else(|| {
            stored_value_at(
                ErrorCode::PROJECTED_FIELD_TOKEN_MISSING,
                "The create facet refers to an absent projected ownership token",
                field_path(type_id, field_id),
            )
        })?;
        let present = supplied.remove(field_id);
        if present.is_none() {
            budget.add(
                ProjectedSize {
                    members: 1,
                    bytes: owns_fact_bytes(field_id),
                },
                field_path(type_id, field_id),
            )?;
        }
        let values = present.unwrap_or_default();
        validate_field_values(
            installed,
            type_id,
            field_id,
            ProjectedCollectionRule::new(
                field.multiplicity(),
                token
                    .annotations()
                    .keys()
                    .any(|annotation| annotation.kind() == &AnnotationKindId::Distinct),
            ),
            &values,
            budget,
            ValidationOrigin::Input,
        )?;
        if unsupported_ordered_member.is_none()
            && !values.is_empty()
            && !token.multiplicity().collection_mode().is_unordered()
        {
            *unsupported_ordered_member = Some(SdkDiagnosticPathSegment::Field(field_id.clone()));
        }
        output.insert(field_id.clone(), values);
    }
    Ok((output, present_fields))
}

fn validate_read_fields(
    installed: &InstalledRuntimeProjection,
    type_id: &TypeId,
    model: &ModelProjection,
    mut supplied: BTreeMap<OwnsFactId, Vec<ProjectedAttributeValue>>,
    budget: &mut ProjectedBudget,
) -> Result<PresentFields, SdkExecutionDiagnostic> {
    let allowed = model
        .complete_read()
        .fields()
        .iter()
        .map(|field| field.token())
        .collect::<BTreeSet<_>>();
    if let Some(field_id) = supplied.keys().find(|field_id| !allowed.contains(field_id)) {
        return Err(stored_value_at(
            ErrorCode::FIELD_NOT_READABLE,
            "The ownership token is outside the selected complete-read facet",
            field_path(type_id, field_id),
        ));
    }
    let present_fields = supplied.keys().cloned().collect();
    let mut output = BTreeMap::new();
    for field in model.complete_read().fields() {
        let field_id = field.token();
        let token = model.query_tokens().fields().get(field_id).ok_or_else(|| {
            stored_value_at(
                ErrorCode::PROJECTED_FIELD_TOKEN_MISSING,
                "The complete-read facet refers to an absent projected ownership token",
                field_path(type_id, field_id),
            )
        })?;
        let present = supplied.remove(field_id);
        if present.is_none() {
            budget.add(
                ProjectedSize {
                    members: 1,
                    bytes: owns_fact_bytes(field_id),
                },
                field_path(type_id, field_id),
            )?;
        }
        let values = present.unwrap_or_default();
        validate_field_values(
            installed,
            type_id,
            field_id,
            ProjectedCollectionRule::new(
                field.multiplicity(),
                token
                    .annotations()
                    .keys()
                    .any(|annotation| annotation.kind() == &AnnotationKindId::Distinct),
            ),
            &values,
            budget,
            ValidationOrigin::Hydration,
        )?;
        output.insert(field_id.clone(), values);
    }
    Ok((output, present_fields))
}

#[derive(Clone, Copy)]
struct ProjectedCollectionRule {
    multiplicity: ProjectedMultiplicity,
    distinct: bool,
}

impl ProjectedCollectionRule {
    const fn new(multiplicity: ProjectedMultiplicity, distinct: bool) -> Self {
        Self {
            multiplicity,
            distinct,
        }
    }
}

fn validate_field_values(
    installed: &InstalledRuntimeProjection,
    type_id: &TypeId,
    field_id: &OwnsFactId,
    rule: ProjectedCollectionRule,
    values: &[ProjectedAttributeValue],
    budget: &mut ProjectedBudget,
    origin: ValidationOrigin,
) -> Result<(), SdkExecutionDiagnostic> {
    enforce_cardinality(type_id, field_id, rule.multiplicity, values.len(), origin)?;
    let path = field_path(type_id, field_id);
    budget.add(
        combined_size(values.iter().map(|value| value.size), path.clone())?,
        path,
    )?;
    let expected_attribute = attribute_type_for_field(field_id);
    for (index, value) in values.iter().enumerate() {
        let path = indexed_value_path(type_id, field_id, index);
        value.brand.validate(installed, path.clone())?;
        if value.attribute_type != expected_attribute {
            return Err(origin_error(
                origin,
                ErrorCode::FIELD_VALUE_ATTRIBUTE_MISMATCH,
                "The branded scalar belongs to a different attribute type",
                path,
            ));
        }
        installed
            .validate_canonical_field_value(type_id, field_id, &value.value)
            .map_err(|diagnostic| diagnostic_for_origin(diagnostic, origin))?;
    }
    if rule.distinct
        && let Some((first_index, duplicate_index)) = first_canonical_scalar_duplicate(
            values
                .iter()
                .enumerate()
                .map(|(index, value)| (index, &value.value)),
        )
    {
        return Err(ordered_distinct_duplicate(
            origin,
            indexed_value_path(type_id, field_id, duplicate_index),
            first_index,
            duplicate_index,
        ));
    }
    Ok(())
}

fn validate_create_roles(
    installed: &InstalledRuntimeProjection,
    type_id: &TypeId,
    model: &ModelProjection,
    mut supplied: BTreeMap<RoleId, Vec<ProjectedReference>>,
    budget: &mut ProjectedBudget,
    unsupported_ordered_member: &mut Option<SdkDiagnosticPathSegment>,
) -> Result<PresentReferenceRoles, SdkExecutionDiagnostic> {
    let allowed = model.create().roles().keys().collect::<BTreeSet<_>>();
    if let Some(role_id) = supplied.keys().find(|role_id| !allowed.contains(role_id)) {
        return Err(diagnostic_at(
            ErrorCode::ROLE_NOT_CREATABLE,
            "The role token is outside the selected create facet",
            role_path(type_id, role_id),
        ));
    }
    let present_roles = supplied.keys().cloned().collect();
    let mut output = BTreeMap::new();
    for (role_id, role) in model.create().roles() {
        let present = supplied.remove(role_id);
        if present.is_none() {
            budget.add(
                ProjectedSize {
                    members: 1,
                    bytes: role_id_bytes(role_id),
                },
                role_path(type_id, role_id),
            )?;
        }
        let mut references = present.unwrap_or_default();
        let token = model.query_tokens().roles().get(role_id).ok_or_else(|| {
            stored_value_at(
                ErrorCode::PROJECTED_ROLE_TOKEN_MISSING,
                "The create facet refers to an absent projected role token",
                role_path(type_id, role_id),
            )
        })?;
        let role_value_path = role_path(type_id, role_id);
        budget.add(
            combined_size(
                references.iter().map(|reference| reference.size),
                role_value_path.clone(),
            )?,
            role_value_path,
        )?;
        for (index, reference) in references.iter().enumerate() {
            let path = indexed_player_path(type_id, role_id, index, reference.type_id());
            reference.brand.validate(installed, path.clone())?;
            if !role_domain_intersects(
                installed,
                role.players(),
                token.accepted_players(),
                reference.type_id(),
            ) {
                return Err(diagnostic_at(
                    ErrorCode::ROLE_PLAYER_NOT_ACCEPTED,
                    "The referenced thing type is outside the projected role-player domain",
                    path,
                ));
            }
        }
        if token.multiplicity().collection_mode().is_unordered() {
            // Validate and charge every supplied reference before set normalization.
            let mut unique: Vec<ProjectedReference> = Vec::with_capacity(references.len());
            for (index, mut reference) in references.into_iter().enumerate() {
                let mut insert_at = unique.len();
                while let Some(slot) = unique
                    .iter()
                    .position(|previous| same_projected_player(installed, previous, &reference))
                {
                    let path = indexed_player_path(type_id, role_id, index, reference.type_id());
                    let previous = unique.remove(slot);
                    reference = merge_projected_player(installed, &previous, reference, path)?;
                    insert_at = insert_at.min(slot);
                }
                unique.insert(insert_at.min(unique.len()), reference);
            }
            references = unique;
        }
        enforce_role_cardinality(
            type_id,
            role_id,
            role.multiplicity(),
            references.len(),
            ValidationOrigin::Input,
        )?;
        if token
            .annotations()
            .keys()
            .any(|annotation| annotation.kind() == &AnnotationKindId::Distinct)
            && let Some((first_index, duplicate_index)) =
                first_projected_reference_duplicate(&references)
        {
            return Err(ordered_distinct_duplicate(
                ValidationOrigin::Input,
                indexed_player_path(
                    type_id,
                    role_id,
                    duplicate_index,
                    references[duplicate_index].type_id(),
                ),
                first_index,
                duplicate_index,
            ));
        }
        if unsupported_ordered_member.is_none()
            && !references.is_empty()
            && !token.multiplicity().collection_mode().is_unordered()
        {
            *unsupported_ordered_member = Some(SdkDiagnosticPathSegment::Role(role_id.clone()));
        }
        output.insert(role_id.clone(), references);
    }
    Ok((output, present_roles))
}

fn validate_read_roles(
    installed: &InstalledRuntimeProjection,
    type_id: &TypeId,
    model: &ModelProjection,
    mut supplied: BTreeMap<RoleId, Vec<ProjectedRolePlayer>>,
    database_origin: Option<&ProjectedReferenceOrigin>,
    budget: &mut ProjectedBudget,
) -> Result<PresentPlayerRoles, SdkExecutionDiagnostic> {
    let allowed = model
        .complete_read()
        .roles()
        .keys()
        .collect::<BTreeSet<_>>();
    if let Some(role_id) = supplied.keys().find(|role_id| !allowed.contains(role_id)) {
        return Err(stored_value_at(
            ErrorCode::ROLE_NOT_READABLE,
            "The role token is outside the selected complete-read facet",
            role_path(type_id, role_id),
        ));
    }
    let present_roles = supplied.keys().cloned().collect();
    let mut output = BTreeMap::new();
    for (role_id, role) in model.complete_read().roles() {
        let present = supplied.remove(role_id);
        if present.is_none() {
            budget.add(
                ProjectedSize {
                    members: 1,
                    bytes: role_id_bytes(role_id),
                },
                role_path(type_id, role_id),
            )?;
        }
        let players = present.unwrap_or_default();
        enforce_role_cardinality(
            type_id,
            role_id,
            role.multiplicity(),
            players.len(),
            ValidationOrigin::Hydration,
        )?;
        let token = model.query_tokens().roles().get(role_id).ok_or_else(|| {
            stored_value_at(
                ErrorCode::PROJECTED_ROLE_TOKEN_MISSING,
                "The complete-read facet refers to an absent projected role token",
                role_path(type_id, role_id),
            )
        })?;
        let role_value_path = role_path(type_id, role_id);
        budget.add(
            combined_size(
                players.iter().map(|player| player.size),
                role_value_path.clone(),
            )?,
            role_value_path,
        )?;
        for (index, player) in players.iter().enumerate() {
            let path = indexed_player_path(type_id, role_id, index, player.type_id());
            player.reference.brand.validate(installed, path.clone())?;
            validate_role_player_database_origin(
                database_origin,
                player.reference.database_origin.as_ref(),
                path.clone(),
            )?;
            if !role_accepts_concrete(
                installed,
                role.players(),
                token.accepted_players(),
                player.type_id(),
            ) {
                return Err(stored_value_at(
                    ErrorCode::HYDRATED_ROLE_PLAYER_NOT_ACCEPTED,
                    "The hydrated thing type is outside the projected role-player domain",
                    path,
                ));
            }
            if let Some(actual) = player.exact_form() {
                let selected = select_read_role_player_form(installed, role, player.type_id())?;
                if actual != selected {
                    return Err(stored_value_at(
                        ErrorCode::HYDRATED_ROLE_PLAYER_FORM_MISMATCH,
                        "The hydrated role player form does not match its exact read-role projection",
                        path,
                    ));
                }
            }
        }
        if token
            .annotations()
            .keys()
            .any(|annotation| annotation.kind() == &AnnotationKindId::Distinct)
            && let Some((first_index, duplicate_index)) = first_projected_player_duplicate(&players)
        {
            return Err(ordered_distinct_duplicate(
                ValidationOrigin::Hydration,
                indexed_player_path(
                    type_id,
                    role_id,
                    duplicate_index,
                    players[duplicate_index].type_id(),
                ),
                first_index,
                duplicate_index,
            ));
        }
        output.insert(role_id.clone(), players);
    }
    Ok((output, present_roles))
}

fn validate_role_player_database_origin(
    thing_origin: Option<&ProjectedReferenceOrigin>,
    player_origin: Option<&ProjectedReferenceOrigin>,
    path: Vec<SdkDiagnosticPathSegment>,
) -> Result<(), SdkExecutionDiagnostic> {
    match (
        thing_origin.and_then(|o| o.database.as_deref()),
        player_origin.and_then(|o| o.database.as_deref()),
    ) {
        (Some(expected), Some(actual)) if expected == actual => Ok(()),
        (Some(_), None) => Err(stored_value_at(
            ErrorCode::HYDRATED_ROLE_PLAYER_DATABASE_ORIGIN_MISSING,
            "A database-bound hydrated role player is missing its opaque database origin",
            path,
        )),
        (Some(_), Some(_)) => Err(stored_value_at(
            ErrorCode::HYDRATED_ROLE_PLAYER_DATABASE_ORIGIN_MISMATCH,
            "A hydrated role player belongs to a different opaque database origin",
            path,
        )),
        (None, Some(_)) => Err(stored_value_at(
            ErrorCode::PROVIDER_FREE_ROLE_PLAYER_DATABASE_ORIGIN_PRESENT,
            "A provider-free projected thing cannot contain a database-bound role player",
            path,
        )),
        (None, None) => Ok(()),
    }
}

fn require_projected_thing_model<'a>(
    installed: &'a InstalledRuntimeProjection,
    type_id: &TypeId,
) -> Result<&'a ModelProjection, SdkExecutionDiagnostic> {
    if !matches!(type_id.kind(), TypeKind::Entity | TypeKind::Relation) {
        return Err(diagnostic_at(
            ErrorCode::WRONG_THING_KIND,
            "Projected model values require an entity or relation type",
            type_path(type_id),
        ));
    }
    let model = installed
        .projection()
        .models()
        .get(type_id)
        .ok_or_else(|| {
            diagnostic_at(
                ErrorCode::MODEL_NOT_PROJECTED,
                "The model type is absent from the installed runtime projection",
                type_path(type_id),
            )
        })?;
    Ok(model)
}

fn require_concrete_thing_model<'a>(
    installed: &'a InstalledRuntimeProjection,
    type_id: &TypeId,
    origin: ValidationOrigin,
) -> Result<&'a ModelProjection, SdkExecutionDiagnostic> {
    let model = require_projected_thing_model(installed, type_id)
        .map_err(|diagnostic| diagnostic_for_origin(diagnostic, origin))?;
    if model.declaration().is_abstract() || !model.declaration().is_constructible() {
        return Err(origin_error(
            origin,
            ErrorCode::MODEL_NOT_CONSTRUCTIBLE,
            "The selected projected model is abstract or not constructible",
            type_path(type_id),
        ));
    }
    Ok(model)
}

fn validate_hydrated_thing_identity<'a>(
    installed: &'a InstalledRuntimeProjection,
    type_id: &TypeId,
    iid: &str,
) -> Result<&'a ModelProjection, SdkExecutionDiagnostic> {
    let model = require_concrete_thing_model(installed, type_id, ValidationOrigin::Hydration)?;
    if !is_canonical_thing_iid(iid) {
        return Err(stored_value_at(
            ErrorCode::NONCANONICAL_HYDRATED_IID,
            "The hydrated thing IID is not canonical TypeDB identity text",
            argument_path(type_id, "iid"),
        ));
    }
    Ok(model)
}

pub(crate) fn require_creatable_thing_model<'a>(
    installed: &'a InstalledRuntimeProjection,
    type_id: &TypeId,
) -> Result<&'a ModelProjection, SdkExecutionDiagnostic> {
    let model = require_concrete_thing_model(installed, type_id, ValidationOrigin::Input)?;
    if !model.create().enabled() {
        return Err(diagnostic_at(
            ErrorCode::MODEL_NOT_CREATABLE,
            "The selected projected model has no generated create facet",
            type_path(type_id),
        ));
    }
    Ok(model)
}

fn role_domain_intersects(
    installed: &InstalledRuntimeProjection,
    projected_players: &BTreeSet<ProjectedModelUse>,
    token_players: &BTreeSet<TypeId>,
    referenced_type: &TypeId,
) -> bool {
    installed.projection().models().values().any(|candidate| {
        matches!(candidate.id().kind(), TypeKind::Entity | TypeKind::Relation)
            && !candidate.declaration().is_abstract()
            && candidate.declaration().is_constructible()
            && is_same_or_subtype(installed, candidate.id(), referenced_type)
            && projected_players
                .iter()
                .any(|allowed| is_same_or_subtype(installed, candidate.id(), allowed.id()))
            && token_players
                .iter()
                .any(|allowed| is_same_or_subtype(installed, candidate.id(), allowed))
    })
}

fn role_accepts_concrete(
    installed: &InstalledRuntimeProjection,
    projected_players: &BTreeSet<ProjectedModelUse>,
    token_players: &BTreeSet<TypeId>,
    concrete_type: &TypeId,
) -> bool {
    installed
        .projection()
        .models()
        .get(concrete_type)
        .is_some_and(|candidate| {
            !candidate.declaration().is_abstract()
                && candidate.declaration().is_constructible()
                && projected_players
                    .iter()
                    .any(|allowed| is_same_or_subtype(installed, concrete_type, allowed.id()))
                && token_players
                    .iter()
                    .any(|allowed| is_same_or_subtype(installed, concrete_type, allowed))
        })
}

fn select_read_role_player_form(
    installed: &InstalledRuntimeProjection,
    read_role: &ReadRoleProjection,
    concrete_type: &TypeId,
) -> Result<ProjectedModelForm, SdkExecutionDiagnostic> {
    require_concrete_thing_model(installed, concrete_type, ValidationOrigin::Hydration)?;
    let mut nearest_distance = None;
    let mut nearest_forms = BTreeSet::new();
    for allowed in read_role.players() {
        let Some(distance) = inheritance_distance(installed, concrete_type, allowed.id()) else {
            continue;
        };
        match nearest_distance {
            None => {
                nearest_distance = Some(distance);
                nearest_forms.insert(allowed.form());
            }
            Some(nearest) if distance < nearest => {
                nearest_distance = Some(distance);
                nearest_forms.clear();
                nearest_forms.insert(allowed.form());
            }
            Some(nearest) if distance == nearest => {
                nearest_forms.insert(allowed.form());
            }
            Some(_) => {}
        }
    }
    let mut forms = nearest_forms.into_iter();
    let Some(form) = forms.next() else {
        return Err(stored_value_at(
            ErrorCode::HYDRATED_ROLE_PLAYER_NOT_ACCEPTED,
            "The hydrated thing type is outside the projected read-role domain",
            read_role_player_path(read_role, concrete_type),
        ));
    };
    if forms.next().is_some() {
        return Err(stored_value_at(
            ErrorCode::HYDRATED_ROLE_PLAYER_FORM_AMBIGUOUS,
            "The concrete hydrated role player selects more than one exact projected form",
            read_role_player_path(read_role, concrete_type),
        ));
    }
    Ok(form)
}

fn inheritance_distance(
    installed: &InstalledRuntimeProjection,
    candidate: &TypeId,
    ancestor: &TypeId,
) -> Option<usize> {
    let mut current = Some(candidate);
    let mut visited = BTreeSet::new();
    let mut distance = 0_usize;
    while let Some(type_id) = current {
        if type_id == ancestor {
            return Some(distance);
        }
        if !visited.insert(type_id) {
            return None;
        }
        current = installed
            .projection()
            .models()
            .get(type_id)
            .and_then(|model| model.declaration().parent());
        distance = distance.checked_add(1)?;
    }
    None
}

fn is_same_or_subtype(
    installed: &InstalledRuntimeProjection,
    candidate: &TypeId,
    ancestor: &TypeId,
) -> bool {
    inheritance_distance(installed, candidate, ancestor).is_some()
}

fn enforce_cardinality(
    type_id: &TypeId,
    field_id: &OwnsFactId,
    multiplicity: ProjectedMultiplicity,
    count: usize,
    origin: ValidationOrigin,
) -> Result<(), SdkExecutionDiagnostic> {
    enforce_exact_cardinality(
        origin,
        multiplicity,
        count,
        field_path(type_id, field_id),
        ErrorCode::MISSING_REQUIRED_FIELD,
        "A required projected ownership has no value",
        ErrorCode::FIELD_CARDINALITY_VIOLATION,
        "The projected ownership violates its exact cardinality",
    )
}

fn first_canonical_scalar_duplicate<'value>(
    values: impl IntoIterator<Item = (usize, &'value CanonicalValue)>,
) -> Option<(usize, usize)> {
    let mut values = values.into_iter().collect::<Vec<_>>();
    values.sort_by(|(left_index, left), (right_index, right)| {
        canonical_scalar_cmp(left, right).then_with(|| left_index.cmp(right_index))
    });
    values
        .windows(2)
        .filter_map(|pair| {
            let [(left_index, left), (right_index, right)] = pair else {
                return None;
            };
            if !canonical_scalar_equal(left, right) {
                return None;
            }
            Some((
                (*left_index).min(*right_index),
                (*left_index).max(*right_index),
            ))
        })
        .min_by_key(|(first_index, duplicate_index)| (*duplicate_index, *first_index))
}

fn canonical_scalar_cmp(left: &CanonicalValue, right: &CanonicalValue) -> Ordering {
    left.semantic_cmp_same_domain(right)
        .unwrap_or_else(|| left.cmp(right))
}

fn canonical_scalar_equal(left: &CanonicalValue, right: &CanonicalValue) -> bool {
    left == right || left.semantic_cmp_same_domain(right) == Some(Ordering::Equal)
}

fn same_projected_player(
    installed: &InstalledRuntimeProjection,
    left: &ProjectedReference,
    right: &ProjectedReference,
) -> bool {
    if let (Some(left), Some(right)) = (&left.iid, &right.iid)
        && left.eq_ignore_ascii_case(right)
    {
        return true;
    }
    (is_same_or_subtype(installed, &left.type_id, &right.type_id)
        || is_same_or_subtype(installed, &right.type_id, &left.type_id))
        && left.keys.iter().any(|(field, value)| {
            right.keys.iter().any(|(other, candidate)| {
                field.attribute() == other.attribute()
                    && canonical_scalar_equal(value.value(), candidate.value())
            })
        })
}

fn merge_projected_player(
    installed: &InstalledRuntimeProjection,
    left: &ProjectedReference,
    right: ProjectedReference,
    path: Vec<SdkDiagnosticPathSegment>,
) -> Result<ProjectedReference, SdkExecutionDiagnostic> {
    if let (Some(left), Some(right)) = (&left.iid, &right.iid)
        && !left.eq_ignore_ascii_case(right)
    {
        return Err(diagnostic_at(
            ErrorCode::REFERENCE_IDENTITY_MISMATCH,
            "Equivalent player keys identify conflicting IIDs",
            path,
        ));
    }
    let type_id = if is_same_or_subtype(installed, &left.type_id, &right.type_id) {
        left.type_id.clone()
    } else if is_same_or_subtype(installed, &right.type_id, &left.type_id) {
        right.type_id.clone()
    } else {
        return Err(diagnostic_at(
            ErrorCode::ROLE_PLAYER_NOT_ACCEPTED,
            "Repeated player references require compatible types",
            path,
        ));
    };
    if let (Some(left), Some(right)) = (left.database_identity(), right.database_identity())
        && left != right
    {
        return Err(diagnostic_at(
            ErrorCode::REFERENCE_DATABASE_MISMATCH,
            "Repeated player references belong to different databases",
            path,
        ));
    }
    let mut keys: BTreeMap<OwnsFactId, ProjectedAttributeValue> = BTreeMap::new();
    for (field, value) in left.keys.iter().chain(&right.keys) {
        let field =
            OwnsFactId::new(type_id.clone(), field.attribute().clone()).expect("thing ownership");
        if let Some(previous) = keys.get(&field) {
            if !canonical_scalar_equal(previous.value(), value.value()) {
                return Err(diagnostic_at(
                    ErrorCode::DUPLICATE_REFERENCE_KEY,
                    "Repeated player references have conflicting key evidence",
                    path,
                ));
            }
        } else {
            keys.insert(field, value.clone());
        }
    }
    ProjectedReference::try_new_with_origin(
        installed,
        type_id,
        left.iid.clone().or(right.iid),
        keys.into_iter().collect(),
        left.database_origin.clone().or(right.database_origin),
    )
}

fn first_projected_reference_duplicate(
    references: &[ProjectedReference],
) -> Option<(usize, usize)> {
    let mut duplicate = None;
    let mut iids = BTreeMap::<&str, usize>::new();
    let mut keys = BTreeMap::<(&TypeId, &OwnsFactId), Vec<(usize, &CanonicalValue)>>::new();
    for (index, reference) in references.iter().enumerate() {
        if let Some(iid) = reference.iid() {
            if let Some(first_index) = iids.insert(iid, index) {
                retain_earliest_duplicate(&mut duplicate, (first_index, index));
            }
        } else if let Some((field_id, value)) = reference.keys().iter().next() {
            keys.entry((reference.type_id(), field_id))
                .or_default()
                .push((index, value.value()));
        }
    }
    for values in keys.into_values() {
        if let Some(candidate) = first_canonical_scalar_duplicate(values) {
            retain_earliest_duplicate(&mut duplicate, candidate);
        }
    }
    duplicate
}

fn first_projected_player_duplicate(players: &[ProjectedRolePlayer]) -> Option<(usize, usize)> {
    let mut duplicate = None;
    let mut iids = BTreeMap::<&str, usize>::new();
    for (index, player) in players.iter().enumerate() {
        if let Some(first_index) = iids.insert(player.iid(), index) {
            retain_earliest_duplicate(&mut duplicate, (first_index, index));
        }
    }
    duplicate
}

fn retain_earliest_duplicate(retained: &mut Option<(usize, usize)>, candidate: (usize, usize)) {
    if retained.is_none_or(|current| (candidate.1, candidate.0) < (current.1, current.0)) {
        *retained = Some(candidate);
    }
}

fn ordered_distinct_duplicate(
    origin: ValidationOrigin,
    path: Vec<SdkDiagnosticPathSegment>,
    first_index: usize,
    duplicate_index: usize,
) -> SdkExecutionDiagnostic {
    origin_error(
        origin,
        ErrorCode::ORDERED_DISTINCT_DUPLICATE,
        "The ordered-distinct projected collection contains a duplicate canonical member",
        path,
    )
    .try_with_detail(
        sdk_name("first_index"),
        SdkDiagnosticDetailValue::Count(u64::try_from(first_index).unwrap_or(u64::MAX)),
    )
    .expect("the static ordered-distinct detail is unique")
    .try_with_detail(
        sdk_name("duplicate_index"),
        SdkDiagnosticDetailValue::Count(u64::try_from(duplicate_index).unwrap_or(u64::MAX)),
    )
    .expect("the static ordered-distinct details fit the contract")
}

fn enforce_role_cardinality(
    type_id: &TypeId,
    role_id: &RoleId,
    multiplicity: ProjectedMultiplicity,
    count: usize,
    origin: ValidationOrigin,
) -> Result<(), SdkExecutionDiagnostic> {
    enforce_exact_cardinality(
        origin,
        multiplicity,
        count,
        role_path(type_id, role_id),
        ErrorCode::MISSING_REQUIRED_ROLE,
        "A required projected role has no player",
        ErrorCode::ROLE_CARDINALITY_VIOLATION,
        "The projected role violates its exact cardinality",
    )
}

fn enforce_incremental_max_cardinality(
    path: Vec<SdkDiagnosticPathSegment>,
    multiplicity: ProjectedMultiplicity,
    count: usize,
    violation_code: ErrorCode,
    violation_message: &'static str,
) -> Result<(), SdkExecutionDiagnostic> {
    let actual = u64::try_from(count).unwrap_or(u64::MAX);
    let cardinality = multiplicity.cardinality();
    if cardinality.max().is_some_and(|maximum| actual > maximum) {
        return Err(cardinality_diagnostic(
            ValidationOrigin::Input,
            violation_code,
            violation_message,
            path,
            actual,
            cardinality.min(),
            cardinality.max(),
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn enforce_exact_cardinality(
    origin: ValidationOrigin,
    multiplicity: ProjectedMultiplicity,
    count: usize,
    path: Vec<SdkDiagnosticPathSegment>,
    missing_code: ErrorCode,
    missing_message: &'static str,
    violation_code: ErrorCode,
    violation_message: &'static str,
) -> Result<(), SdkExecutionDiagnostic> {
    let count = u64::try_from(count).unwrap_or(u64::MAX);
    let cardinality = multiplicity.cardinality();
    if count == 0 && cardinality.min() > 0 {
        return Err(cardinality_diagnostic(
            origin,
            missing_code,
            missing_message,
            path,
            count,
            cardinality.min(),
            cardinality.max(),
        ));
    }
    if count < cardinality.min() || cardinality.max().is_some_and(|maximum| count > maximum) {
        return Err(cardinality_diagnostic(
            origin,
            violation_code,
            violation_message,
            path,
            count,
            cardinality.min(),
            cardinality.max(),
        ));
    }
    Ok(())
}

fn cardinality_diagnostic(
    origin: ValidationOrigin,
    code: ErrorCode,
    message: &'static str,
    path: Vec<SdkDiagnosticPathSegment>,
    actual: u64,
    minimum: u64,
    maximum: Option<u64>,
) -> SdkExecutionDiagnostic {
    let mut diagnostic = origin_error(origin, code, message, path)
        .try_with_detail(
            sdk_name("actual_count"),
            SdkDiagnosticDetailValue::Count(actual),
        )
        .expect("the static cardinality detail is unique")
        .try_with_detail(
            sdk_name("minimum_count"),
            SdkDiagnosticDetailValue::Count(minimum),
        )
        .expect("the static cardinality details fit the contract");
    if let Some(maximum) = maximum {
        diagnostic = diagnostic
            .try_with_detail(
                sdk_name("maximum_count"),
                SdkDiagnosticDetailValue::Count(maximum),
            )
            .expect("the static cardinality details fit the contract");
    }
    diagnostic
}

fn canonical_value_bytes(value: &CanonicalValue) -> Result<usize, SdkExecutionDiagnostic> {
    // Canonical scalars are already admitted; measurement must retain their explicit codec policy.
    serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .map_err(|_| {
            stored_value_at(
                ErrorCode::CANONICAL_VALUE_MEASUREMENT_FAILED,
                "The validated canonical scalar could not be measured",
                Vec::new(),
            )
        })
}

fn combined_size(
    sizes: impl IntoIterator<Item = ProjectedSize>,
    path: Vec<SdkDiagnosticPathSegment>,
) -> Result<ProjectedSize, SdkExecutionDiagnostic> {
    let mut combined = ProjectedSize::default();
    for size in sizes {
        combined.members = combined
            .members
            .checked_add(size.members)
            .ok_or_else(|| member_limit(usize::MAX, path.clone()))?;
        combined.bytes = combined
            .bytes
            .checked_add(size.bytes)
            .ok_or_else(|| byte_limit(usize::MAX, path.clone()))?;
    }
    Ok(combined)
}

pub(crate) fn attribute_type_for_field(field_id: &OwnsFactId) -> TypeId {
    TypeId::new(TypeKind::Attribute, field_id.attribute().label().as_str())
        .expect("an ownership fact always carries a validated attribute label")
}

fn type_id_bytes(type_id: &TypeId) -> usize {
    1_usize.saturating_add(type_id.label().as_str().len())
}

fn owns_fact_bytes(field_id: &OwnsFactId) -> usize {
    type_id_bytes(field_id.owner())
        .saturating_add(1)
        .saturating_add(field_id.attribute().label().as_str().len())
}

fn role_id_bytes(role_id: &RoleId) -> usize {
    role_id
        .declaring_relation()
        .as_str()
        .len()
        .saturating_add(1)
        .saturating_add(role_id.label().as_str().len())
}

fn generated_token_package_fingerprint_mismatch(
    path: Vec<SdkDiagnosticPathSegment>,
    expected: &type_bridge_contract::fingerprint::Fingerprint,
    actual: &type_bridge_contract::fingerprint::Fingerprint,
) -> SdkExecutionDiagnostic {
    generated_token_package_mismatch(path)
        .try_with_detail(
            sdk_name("expected_fingerprint"),
            SdkDiagnosticDetailValue::Fingerprint(expected.clone()),
        )
        .expect("the static brand detail is unique")
        .try_with_detail(
            sdk_name("actual_fingerprint"),
            SdkDiagnosticDetailValue::Fingerprint(actual.clone()),
        )
        .expect("the static brand details fit the contract")
}

fn generated_token_package_mismatch(path: Vec<SdkDiagnosticPathSegment>) -> SdkExecutionDiagnostic {
    path.into_iter().fold(
        SdkExecutionDiagnostic::generated_token_package_mismatch(),
        |diagnostic, segment| {
            diagnostic
                .try_at(segment)
                .expect("a projected-value operation path fits the SDK diagnostic contract")
        },
    )
}

fn member_limit(actual: usize, path: Vec<SdkDiagnosticPathSegment>) -> SdkExecutionDiagnostic {
    diagnostic_at(
        ErrorCode::PROJECTED_MODEL_MEMBER_LIMIT_EXCEEDED,
        "The projected model value exceeds its total member ceiling",
        path,
    )
    .try_with_detail(
        sdk_name("actual_members"),
        SdkDiagnosticDetailValue::Count(u64::try_from(actual).unwrap_or(u64::MAX)),
    )
    .expect("the static resource detail is unique")
    .try_with_detail(
        sdk_name("maximum_members"),
        SdkDiagnosticDetailValue::Count(
            u64::try_from(MAX_PROJECTED_MODEL_MEMBERS).expect("member limit fits u64"),
        ),
    )
    .expect("the static resource details fit the contract")
}

fn byte_limit(actual: usize, path: Vec<SdkDiagnosticPathSegment>) -> SdkExecutionDiagnostic {
    diagnostic_at(
        ErrorCode::PROJECTED_MODEL_BYTE_LIMIT_EXCEEDED,
        "The projected model value exceeds its total byte ceiling",
        path,
    )
    .try_with_detail(
        sdk_name("actual_bytes"),
        SdkDiagnosticDetailValue::ByteCount(u64::try_from(actual).unwrap_or(u64::MAX)),
    )
    .expect("the static resource detail is unique")
    .try_with_detail(
        sdk_name("maximum_bytes"),
        SdkDiagnosticDetailValue::ByteCount(
            u64::try_from(MAX_PROJECTED_MODEL_BYTES).expect("byte limit fits u64"),
        ),
    )
    .expect("the static resource details fit the contract")
}

fn origin_error(
    origin: ValidationOrigin,
    code: ErrorCode,
    message: &'static str,
    path: Vec<SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    match origin {
        ValidationOrigin::Input => diagnostic_at(code, message, path),
        ValidationOrigin::Hydration => diagnostic_at(code, message, path).stored_value(),
    }
}

/// A deleted snapshot used as a live reference is the caller's mistake, not
/// a stored value, so it is refused before any hydration relabelling.
fn refuse_deleted(
    origin: Option<&ProjectedReferenceOrigin>,
    type_id: &TypeId,
) -> Result<(), SdkExecutionDiagnostic> {
    if origin.is_some_and(ProjectedReferenceOrigin::is_deleted) {
        return Err(diagnostic_at(
            ErrorCode::THING_DELETED,
            "A deleted snapshot cannot be mutated",
            type_path(type_id),
        ));
    }
    Ok(())
}

fn diagnostic_for_origin(
    diagnostic: SdkExecutionDiagnostic,
    origin: ValidationOrigin,
) -> SdkExecutionDiagnostic {
    match origin {
        ValidationOrigin::Input => diagnostic,
        ValidationOrigin::Hydration => diagnostic.stored_value(),
    }
}

pub(crate) fn diagnostic_at(
    code: ErrorCode,
    message: &'static str,
    path: Vec<SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    with_path(
        SdkExecutionDiagnostic::new(code, sdk_message(message)),
        path,
    )
}

fn stored_value_at(
    code: ErrorCode,
    message: &'static str,
    path: Vec<SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    with_path(
        SdkExecutionDiagnostic::new(code, sdk_message(message)).stored_value(),
        path,
    )
}

fn with_path(
    mut diagnostic: SdkExecutionDiagnostic,
    path: Vec<SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    for segment in path {
        diagnostic = diagnostic
            .try_at(segment)
            .expect("projected-model diagnostic paths fit the SDK contract");
    }
    diagnostic
}

fn sdk_message(value: &'static str) -> SdkDiagnosticMessage {
    SdkDiagnosticMessage::new(value).expect("static projected-model diagnostic message is valid")
}

fn sdk_name(value: &'static str) -> SdkDiagnosticName {
    SdkDiagnosticName::new(value).expect("static projected-model diagnostic name is canonical")
}

fn type_path(type_id: &TypeId) -> Vec<SdkDiagnosticPathSegment> {
    vec![SdkDiagnosticPathSegment::Type(type_id.clone())]
}

fn argument_path(type_id: &TypeId, name: &'static str) -> Vec<SdkDiagnosticPathSegment> {
    vec![
        SdkDiagnosticPathSegment::Type(type_id.clone()),
        SdkDiagnosticPathSegment::Argument(sdk_name(name)),
    ]
}

pub(crate) fn field_path(type_id: &TypeId, field_id: &OwnsFactId) -> Vec<SdkDiagnosticPathSegment> {
    vec![
        SdkDiagnosticPathSegment::Type(type_id.clone()),
        SdkDiagnosticPathSegment::Field(field_id.clone()),
    ]
}

pub(crate) fn role_path(type_id: &TypeId, role_id: &RoleId) -> Vec<SdkDiagnosticPathSegment> {
    vec![
        SdkDiagnosticPathSegment::Type(type_id.clone()),
        SdkDiagnosticPathSegment::Role(role_id.clone()),
    ]
}

fn indexed_field_path(
    type_id: &TypeId,
    argument: &'static str,
    index: usize,
    field_id: &OwnsFactId,
) -> Vec<SdkDiagnosticPathSegment> {
    vec![
        SdkDiagnosticPathSegment::Type(type_id.clone()),
        SdkDiagnosticPathSegment::Argument(sdk_name(argument)),
        SdkDiagnosticPathSegment::Index(u64::try_from(index).unwrap_or(u64::MAX)),
        SdkDiagnosticPathSegment::Field(field_id.clone()),
    ]
}

fn indexed_role_path(
    type_id: &TypeId,
    argument: &'static str,
    index: usize,
    role_id: &RoleId,
) -> Vec<SdkDiagnosticPathSegment> {
    vec![
        SdkDiagnosticPathSegment::Type(type_id.clone()),
        SdkDiagnosticPathSegment::Argument(sdk_name(argument)),
        SdkDiagnosticPathSegment::Index(u64::try_from(index).unwrap_or(u64::MAX)),
        SdkDiagnosticPathSegment::Role(role_id.clone()),
    ]
}

fn indexed_value_path(
    type_id: &TypeId,
    field_id: &OwnsFactId,
    index: usize,
) -> Vec<SdkDiagnosticPathSegment> {
    vec![
        SdkDiagnosticPathSegment::Type(type_id.clone()),
        SdkDiagnosticPathSegment::Field(field_id.clone()),
        SdkDiagnosticPathSegment::Index(u64::try_from(index).unwrap_or(u64::MAX)),
    ]
}

fn indexed_player_path(
    type_id: &TypeId,
    role_id: &RoleId,
    index: usize,
    player_type: &TypeId,
) -> Vec<SdkDiagnosticPathSegment> {
    vec![
        SdkDiagnosticPathSegment::Type(type_id.clone()),
        SdkDiagnosticPathSegment::Role(role_id.clone()),
        SdkDiagnosticPathSegment::Index(u64::try_from(index).unwrap_or(u64::MAX)),
        SdkDiagnosticPathSegment::Type(player_type.clone()),
    ]
}

fn read_role_player_path(
    read_role: &ReadRoleProjection,
    player_type: &TypeId,
) -> Vec<SdkDiagnosticPathSegment> {
    vec![
        SdkDiagnosticPathSegment::Role(read_role.role().clone()),
        SdkDiagnosticPathSegment::Type(player_type.clone()),
    ]
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use type_bridge_contract::error_code::ErrorCategory;
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::id::AttributeId;
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
    use type_bridge_contract::schema::DocumentId;
    use type_bridge_contract::value::{CanonicalDouble, CanonicalString};
    use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

    #[test]
    fn scalar_measurement_matches_canonical_bytes_without_reapplying_default_limits() {
        for value in [
            CanonicalValue::String(CanonicalString::new("한\n\"\\").unwrap()),
            CanonicalValue::Long(i64::MAX),
            CanonicalValue::Double(CanonicalDouble::new(-0.0).unwrap()),
            CanonicalValue::Boolean(true),
        ] {
            assert_eq!(
                canonical_value_bytes(&value).unwrap(),
                type_bridge_contract::codec::to_canonical_json(&value)
                    .unwrap()
                    .len()
            );
        }
        let limits = type_bridge_contract::limits::CodecLimits {
            max_string_bytes: 2 * 1024 * 1024,
            ..Default::default()
        };
        let value = CanonicalValue::String(
            CanonicalString::new_with_limits("x".repeat(1024 * 1024 + 1), limits).unwrap(),
        );
        assert_eq!(
            canonical_value_bytes(&value).unwrap(),
            type_bridge_contract::codec::to_canonical_json_with_limits(&value, limits)
                .unwrap()
                .len()
        );
    }

    const ORIGIN_SCHEMA: &str = r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
entities:
  person:
    owns:
      identifier: { key: true }
relations:
  friendship:
    relates:
      friend: { card: 1 }
plays:
  person:
    friendship: [friend]
"#;

    pub(crate) fn origin_projection() -> InstalledRuntimeProjection {
        let documents = SchemaDocumentSet::parse([(
            DocumentId::new("projected-origin.yaml").unwrap(),
            ORIGIN_SCHEMA,
        )])
        .unwrap();
        let resolved = resolve(
            &normalize_documents(&documents).unwrap(),
            &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        )
        .unwrap();
        let declared_identity = resolved.declared_identity_fingerprint().clone();
        let runtime = project(
            &resolved,
            BindingTarget::Rust,
            &ProjectionConfig::rust(),
            &[ProjectionHandler::rust_v1()],
            &[],
        )
        .unwrap();
        InstalledRuntimeProjection::try_new(runtime)
            .unwrap()
            .with_declared_schema_identity(declared_identity)
    }

    #[test]
    fn unordered_key_evidence_cannot_bridge_two_different_iids() {
        let schema = ORIGIN_SCHEMA
            .replace(
                "attributes:\n",
                "attributes:\n  secondary: { value: string }\n",
            )
            .replace(
                "      identifier: { key: true }",
                "      identifier: { key: true }\n      secondary: { key: true }",
            )
            .replace("friend: { card: 1 }", "friend: { card: { min: 0 } }");
        let documents =
            SchemaDocumentSet::parse([(DocumentId::new("bridge.yaml").unwrap(), schema.as_str())])
                .unwrap();
        let resolved = resolve(
            &normalize_documents(&documents).unwrap(),
            &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        )
        .unwrap();
        let installed = InstalledRuntimeProjection::try_new(
            project(
                &resolved,
                BindingTarget::Rust,
                &ProjectionConfig::rust(),
                &[ProjectionHandler::rust_v1()],
                &[],
            )
            .unwrap(),
        )
        .unwrap();
        let person = TypeId::new(TypeKind::Entity, "person").unwrap();
        let key = |name: &str| {
            (
                OwnsFactId::new(person.clone(), AttributeId::new(name).unwrap()).unwrap(),
                ProjectedAttributeValue::try_new(
                    &installed,
                    TypeId::new(TypeKind::Attribute, name).unwrap(),
                    CanonicalValue::String(CanonicalString::new(name).unwrap()),
                )
                .unwrap(),
            )
        };
        let reference = |iid: Option<&str>, keys| {
            ProjectedReference::try_new(&installed, person.clone(), iid.map(str::to_owned), keys)
                .unwrap()
        };
        let references = vec![
            reference(Some("0x1"), vec![key("identifier")]),
            reference(Some("0x2"), vec![key("secondary")]),
            reference(Some("0x1"), vec![key("identifier"), key("secondary")]),
        ];
        let error = ProjectedCreate::try_new(
            &installed,
            TypeId::new(TypeKind::Relation, "friendship").unwrap(),
            vec![],
            vec![(RoleId::new("friendship", "friend").unwrap(), references)],
        )
        .unwrap_err();
        assert_eq!(error.code().as_str(), "reference_identity_mismatch");
    }

    fn origin_complete_player(
        installed: &InstalledRuntimeProjection,
        reference: ProjectedReference,
    ) -> ProjectedRolePlayer {
        let person = TypeId::new(TypeKind::Entity, "person").unwrap();
        let friendship = TypeId::new(TypeKind::Relation, "friendship").unwrap();
        let friend = RoleId::new("friendship", "friend").unwrap();
        let identifier =
            OwnsFactId::new(person.clone(), AttributeId::new("identifier").unwrap()).unwrap();
        let identifier_value = ProjectedAttributeValue::try_new(
            installed,
            TypeId::new(TypeKind::Attribute, "identifier").unwrap(),
            CanonicalValue::String(CanonicalString::new("ada").unwrap()),
        )
        .unwrap();
        let reference = ProjectedReference::try_new_with_origin_carrier(
            installed,
            person,
            reference.iid().map(str::to_owned),
            vec![(identifier.clone(), identifier_value.clone())],
            reference.origin_carrier(),
        )
        .unwrap();
        let read_role = &installed.projection().models()[&friendship]
            .complete_read()
            .roles()[&friend];
        ProjectedRolePlayer::try_new_complete_for_hydration(
            installed,
            read_role,
            reference,
            vec![(identifier, vec![identifier_value])],
        )
        .unwrap()
    }

    #[test]
    fn unordered_role_repeated_reference_counts_as_one_player() {
        let installed = origin_projection();
        let person = TypeId::new(TypeKind::Entity, "person").unwrap();
        let friendship = TypeId::new(TypeKind::Relation, "friendship").unwrap();
        let friend = RoleId::new("friendship", "friend").unwrap();
        let reference =
            ProjectedReference::try_new(&installed, person, Some("0x1234".to_owned()), vec![])
                .unwrap();
        let create = ProjectedCreate::try_new(
            &installed,
            friendship,
            vec![],
            vec![(friend.clone(), vec![reference.clone(), reference])],
        )
        .unwrap();
        assert_eq!(create.roles()[&friend].len(), 1);
    }

    #[test]
    fn unordered_player_identity_merges_evidence_without_losing_origin_or_keys() {
        let installed = origin_projection();
        let person = TypeId::new(TypeKind::Entity, "person").unwrap();
        let friendship = TypeId::new(TypeKind::Relation, "friendship").unwrap();
        let friend = RoleId::new("friendship", "friend").unwrap();
        let key = OwnsFactId::new(person.clone(), AttributeId::new("identifier").unwrap()).unwrap();
        let value = |text: &str| {
            ProjectedAttributeValue::try_new(
                &installed,
                TypeId::new(TypeKind::Attribute, "identifier").unwrap(),
                CanonicalValue::String(CanonicalString::new(text).unwrap()),
            )
            .unwrap()
        };
        let reference = |iid: Option<&str>, text: &str| {
            ProjectedReference::try_new(
                &installed,
                person.clone(),
                iid.map(str::to_owned),
                vec![(key.clone(), value(text))],
            )
            .unwrap()
        };
        let create = |references| {
            ProjectedCreate::try_new(
                &installed,
                friendship.clone(),
                vec![],
                vec![(friend.clone(), references)],
            )
        };
        let identity = DatabaseExecutionIdentity::isolated("same-player");
        let bound = ProjectedReference::try_new_for_database(
            &installed,
            person.clone(),
            Some("0x1".into()),
            vec![(key.clone(), value("ada"))],
            identity.clone(),
        )
        .unwrap();
        let plain =
            ProjectedReference::try_new(&installed, person.clone(), Some("0x1".into()), vec![])
                .unwrap();
        let normalized = create(vec![plain, bound.clone(), reference(None, "ada")]).unwrap();
        let players = &normalized.roles()[&friend];
        assert_eq!(players.len(), 1);
        assert_eq!(players[0].iid(), Some("0x1"));
        assert_eq!(players[0].keys()[&key].value(), value("ada").value());
        assert_eq!(players[0].database_identity(), Some(&identity));
        assert_eq!(
            create(vec![bound.clone(), reference(Some("0x1"), "bob")])
                .unwrap_err()
                .code()
                .as_str(),
            "duplicate_reference_key"
        );
        let mixed_case = create(vec![
            reference(Some("0xAbCd"), "same"),
            reference(Some("0xaBcD"), "same"),
        ])
        .unwrap();
        assert_eq!(mixed_case.roles()[&friend].len(), 1);
        assert_eq!(mixed_case.roles()[&friend][0].iid(), Some("0xabcd"));
        assert_eq!(
            create(vec![
                reference(Some("0x1"), "ada"),
                reference(Some("0x2"), "ada")
            ])
            .unwrap_err()
            .code()
            .as_str(),
            "reference_identity_mismatch"
        );
        let foreign = ProjectedReference::try_new_for_database(
            &installed,
            person,
            Some("0x1".into()),
            vec![],
            DatabaseExecutionIdentity::isolated("foreign-player"),
        )
        .unwrap();
        assert_eq!(
            create(vec![bound, foreign]).unwrap_err().code().as_str(),
            "reference_database_mismatch"
        );
    }

    #[test]
    fn canonical_distinct_identity_uses_scalar_semantics_not_representation_bits() {
        let negative_zero = CanonicalValue::Double(CanonicalDouble::new(-0.0).unwrap());
        let positive_zero = CanonicalValue::Double(CanonicalDouble::new(0.0).unwrap());

        assert_ne!(negative_zero, positive_zero);
        assert_eq!(
            first_canonical_scalar_duplicate([(0, &negative_zero), (1, &positive_zero)]),
            Some((0, 1))
        );
    }

    #[test]
    fn total_member_budget_rejects_one_over_the_ceiling() {
        let mut budget = ProjectedBudget::default();
        let diagnostic = budget
            .add(
                ProjectedSize {
                    members: MAX_PROJECTED_MODEL_MEMBERS + 1,
                    bytes: 0,
                },
                Vec::new(),
            )
            .unwrap_err();
        assert_eq!(diagnostic.category(), ErrorCategory::ResourceLimit);
        assert_eq!(
            diagnostic.code().as_str(),
            "projected_model_member_limit_exceeded"
        );
    }

    #[test]
    fn create_budget_charges_exact_structure_and_failed_adds_are_atomic() {
        let installed = origin_projection();
        let person = TypeId::new(TypeKind::Entity, "person").unwrap();
        let friendship = TypeId::new(TypeKind::Relation, "friendship").unwrap();
        let friend = RoleId::new("friendship", "friend").unwrap();
        let identifier =
            OwnsFactId::new(person.clone(), AttributeId::new("identifier").unwrap()).unwrap();
        let mut value = ProjectedAttributeValue::try_new(
            &installed,
            TypeId::new(TypeKind::Attribute, "identifier").unwrap(),
            CanonicalValue::String(CanonicalString::new("ada").unwrap()),
        )
        .unwrap();

        let mut budget = ProjectedCreateBudget::try_new(&installed, &person).unwrap();
        assert_eq!(budget.budget.finish().members, 2);
        budget
            .try_add_field_value(&installed, &identifier, 0, &value)
            .unwrap();
        assert_eq!(budget.budget.finish().members, 3);
        ProjectedCreate::try_new(
            &installed,
            person.clone(),
            vec![(identifier.clone(), vec![value.clone()])],
            Vec::new(),
        )
        .unwrap();

        let mut exact = ProjectedCreateBudget::try_new(&installed, &person).unwrap();
        value.size = ProjectedSize {
            members: MAX_PROJECTED_MODEL_MEMBERS - 2,
            bytes: 0,
        };
        exact
            .try_add_field_value(&installed, &identifier, 0, &value)
            .unwrap();
        let accepted = exact.budget.finish();
        assert_eq!(accepted.members, MAX_PROJECTED_MODEL_MEMBERS);

        value.size = ProjectedSize {
            members: 1,
            bytes: 0,
        };
        let diagnostic = exact
            .try_add_field_value(&installed, &identifier, 0, &value)
            .unwrap_err();
        assert_eq!(
            diagnostic.code().as_str(),
            "projected_model_member_limit_exceeded"
        );
        assert_eq!(exact.budget.finish(), accepted);

        let mut bytes = ProjectedCreateBudget::try_new(&installed, &person).unwrap();
        let before = bytes.budget.finish();
        value.size = ProjectedSize {
            members: 1,
            bytes: MAX_PROJECTED_MODEL_BYTES + 1,
        };
        let diagnostic = bytes
            .try_add_field_value(&installed, &identifier, 0, &value)
            .unwrap_err();
        assert_eq!(
            diagnostic.code().as_str(),
            "projected_model_byte_limit_exceeded"
        );
        assert_eq!(bytes.budget.finish(), before);

        let mut chunk = ProjectedCreateBudget::try_new(&installed, &person).unwrap();
        let mut first = value.clone();
        first.size = ProjectedSize {
            members: 1,
            bytes: 0,
        };
        let mut second = value.clone();
        second.size = ProjectedSize {
            members: MAX_PROJECTED_MODEL_MEMBERS,
            bytes: 0,
        };
        let before = chunk.budget.finish();
        chunk
            .try_add_field_values(&installed, &identifier, 0, [&first, &second].into_iter())
            .unwrap_err();
        assert_eq!(chunk.budget.finish(), before);

        let mut invalid = ProjectedCreateBudget::try_new(&installed, &person).unwrap();
        let before = invalid.budget.finish();
        let outside = OwnsFactId::new(
            person.clone(),
            AttributeId::new("outside-create-facet").unwrap(),
        )
        .unwrap();
        let diagnostic = invalid
            .try_add_field_value(&installed, &outside, 0, &first)
            .unwrap_err();
        assert_eq!(diagnostic.code().as_str(), "field_not_creatable");
        assert_eq!(invalid.budget.finish(), before);

        let mut wrong_nominal = first.clone();
        wrong_nominal.attribute_type = TypeId::new(TypeKind::Attribute, "wrong-attribute").unwrap();
        let diagnostic = invalid
            .try_add_field_value(&installed, &identifier, 0, &wrong_nominal)
            .unwrap_err();
        assert_eq!(diagnostic.code().as_str(), "field_value_attribute_mismatch");
        assert_eq!(invalid.budget.finish(), before);

        value.size = ProjectedSize {
            members: MAX_PROJECTED_MODEL_MEMBERS - 2,
            bytes: 0,
        };
        ProjectedCreate::try_new(
            &installed,
            person.clone(),
            vec![(identifier.clone(), vec![value.clone()])],
            Vec::new(),
        )
        .unwrap();
        value.size.members += 1;
        let diagnostic = ProjectedCreate::try_new(
            &installed,
            person.clone(),
            vec![(identifier.clone(), vec![value])],
            Vec::new(),
        )
        .unwrap_err();
        assert_eq!(
            diagnostic.code().as_str(),
            "projected_model_member_limit_exceeded"
        );

        let mut reference =
            ProjectedReference::try_new(&installed, person, Some("0x1".into()), Vec::new())
                .unwrap();
        let mut role_budget = ProjectedCreateBudget::try_new(&installed, &friendship).unwrap();
        let before = role_budget.budget.finish();
        role_budget
            .try_add_role_references(&installed, &friend, 0, [&reference, &reference].into_iter())
            .unwrap();
        assert_eq!(
            role_budget.budget.finish().members,
            before.members + 2 * reference.size.members
        );
        let mut role_budget = ProjectedCreateBudget::try_new(&installed, &friendship).unwrap();

        let mut wrong_player = reference.clone();
        wrong_player.type_id = friendship.clone();
        let diagnostic = role_budget
            .try_add_role_reference(&installed, &friend, 0, &wrong_player)
            .unwrap_err();
        assert_eq!(diagnostic.code().as_str(), "role_player_not_accepted");
        assert_eq!(role_budget.budget.finish(), before);

        reference.size = ProjectedSize {
            members: MAX_PROJECTED_MODEL_MEMBERS - 2,
            bytes: 0,
        };
        role_budget
            .try_add_role_reference(&installed, &friend, 0, &reference)
            .unwrap();
        assert_eq!(
            role_budget.budget.finish().members,
            MAX_PROJECTED_MODEL_MEMBERS
        );
        ProjectedCreate::try_new(
            &installed,
            friendship.clone(),
            Vec::new(),
            vec![(friend.clone(), vec![reference.clone()])],
        )
        .unwrap();
        reference.size.members += 1;
        let diagnostic = ProjectedCreate::try_new(
            &installed,
            friendship,
            Vec::new(),
            vec![(friend, vec![reference])],
        )
        .unwrap_err();
        assert_eq!(
            diagnostic.code().as_str(),
            "projected_model_member_limit_exceeded"
        );
    }

    #[test]
    fn deleted_relation_carrier_preserves_surviving_players_and_refuses_root_references() {
        let installed = origin_projection();
        let bound = ProjectedReferenceOrigin::for_database(DatabaseExecutionIdentity::isolated(
            "deleted-relation",
        ));
        for origin in [None, Some(bound)] {
            let player = origin_complete_player(
                &installed,
                ProjectedReference::try_new_with_origin_carrier(
                    &installed,
                    TypeId::new(TypeKind::Entity, "person").unwrap(),
                    Some("0x1".into()),
                    vec![],
                    origin.clone(),
                )
                .unwrap(),
            );
            let relation = TypeId::new(TypeKind::Relation, "friendship").unwrap();
            let roles = vec![(
                RoleId::new("friendship", "friend").unwrap(),
                vec![player.clone()],
            )];
            let mut snapshot = ProjectedThing::try_new_with_origin_carrier(
                &installed,
                relation.clone(),
                "0x10".into(),
                vec![],
                roles.clone(),
                origin,
            )
            .unwrap();
            let live_copy = snapshot.clone();
            snapshot.mark_deleted();
            assert!(snapshot.is_deleted());
            assert!(!live_copy.is_deleted());
            let restored = ProjectedThing::try_new_with_origin_carrier(
                &installed,
                relation.clone(),
                "0x10".into(),
                vec![],
                roles,
                snapshot.origin_carrier(),
            )
            .unwrap();
            assert!(restored.is_deleted());
            let deleted = restored.try_to_reference(&installed).unwrap_err();
            assert_eq!(deleted.code().as_str(), "thing_deleted");
            // Every SDK's error form reads the diagnostic's own text: the same
            // refusal has the same message in Python, TypeScript, Rust and C.
            assert_eq!(
                serde_json::to_value(deleted.error_json()).unwrap()["message"],
                "A deleted snapshot cannot be mutated"
            );
            assert_eq!(
                ProjectedReference::try_new_with_origin_carrier(
                    &installed,
                    relation,
                    Some("0x10".into()),
                    vec![],
                    snapshot.origin_carrier(),
                )
                .unwrap_err()
                .code()
                .as_str(),
                "thing_deleted"
            );
            assert!(
                !player
                    .reference()
                    .origin_carrier()
                    .is_some_and(|o| o.is_deleted())
            );
        }
    }

    #[test]
    fn hydrated_database_origins_are_coherent_and_redacted() {
        let identity = DatabaseExecutionIdentity::isolated("projected-model-a");
        let matching = ProjectedReferenceOrigin::for_database(identity.clone());
        let same = ProjectedReferenceOrigin::for_database(identity);
        let different = ProjectedReferenceOrigin::for_database(
            DatabaseExecutionIdentity::isolated("projected-model-a"),
        );

        validate_role_player_database_origin(Some(&matching), Some(&same), Vec::new()).unwrap();
        validate_role_player_database_origin(None, None, Vec::new()).unwrap();

        let missing =
            validate_role_player_database_origin(Some(&matching), None, Vec::new()).unwrap_err();
        assert_eq!(missing.category(), ErrorCategory::Integrity);
        assert_eq!(
            missing.code().as_str(),
            "hydrated_role_player_database_origin_missing"
        );

        let mismatch =
            validate_role_player_database_origin(Some(&matching), Some(&different), Vec::new())
                .unwrap_err();
        assert_eq!(mismatch.category(), ErrorCategory::Integrity);
        assert_eq!(
            mismatch.code().as_str(),
            "hydrated_role_player_database_origin_mismatch"
        );

        let stripped =
            validate_role_player_database_origin(None, Some(&matching), Vec::new()).unwrap_err();
        assert_eq!(stripped.category(), ErrorCategory::Integrity);
        assert_eq!(
            stripped.code().as_str(),
            "provider_free_role_player_database_origin_present"
        );
        assert_eq!(
            format!("{matching:?}"),
            "ProjectedReferenceOrigin([REDACTED])"
        );
    }

    #[test]
    fn projected_thing_constructors_enforce_role_player_database_origins() {
        let installed = origin_projection();
        let person = TypeId::new(TypeKind::Entity, "person").unwrap();
        let friendship = TypeId::new(TypeKind::Relation, "friendship").unwrap();
        let friend = RoleId::new("friendship", "friend").unwrap();
        let first = DatabaseExecutionIdentity::isolated("first");
        let second = DatabaseExecutionIdentity::isolated("second");

        let unbound = origin_complete_player(
            &installed,
            ProjectedReference::try_new(&installed, person.clone(), Some("0x1".into()), vec![])
                .unwrap(),
        );
        let missing = ProjectedThing::try_new_for_database(
            &installed,
            friendship.clone(),
            "0x10".into(),
            vec![],
            vec![(friend.clone(), vec![unbound])],
            first.clone(),
        )
        .unwrap_err();
        assert_eq!(
            missing.code().as_str(),
            "hydrated_role_player_database_origin_missing"
        );

        let bound_player = |identity: DatabaseExecutionIdentity| {
            origin_complete_player(
                &installed,
                ProjectedReference::try_new_for_database(
                    &installed,
                    person.clone(),
                    Some("0x1".into()),
                    vec![],
                    identity,
                )
                .unwrap(),
            )
        };
        ProjectedThing::try_new_for_database(
            &installed,
            friendship.clone(),
            "0x11".into(),
            vec![],
            vec![(friend.clone(), vec![bound_player(first.clone())])],
            first.clone(),
        )
        .unwrap();

        let mismatch = ProjectedThing::try_new_for_database(
            &installed,
            friendship.clone(),
            "0x12".into(),
            vec![],
            vec![(friend.clone(), vec![bound_player(second)])],
            first.clone(),
        )
        .unwrap_err();
        assert_eq!(
            mismatch.code().as_str(),
            "hydrated_role_player_database_origin_mismatch"
        );

        let stripped = ProjectedThing::try_new(
            &installed,
            friendship,
            "0x13".into(),
            vec![],
            vec![(friend, vec![bound_player(first)])],
        )
        .unwrap_err();
        assert_eq!(
            stripped.code().as_str(),
            "provider_free_role_player_database_origin_present"
        );
    }

    #[test]
    fn hydration_carrier_constructors_retain_nested_and_provider_free_origins() {
        let installed = origin_projection();
        let person = TypeId::new(TypeKind::Entity, "person").unwrap();
        let friendship = TypeId::new(TypeKind::Relation, "friendship").unwrap();
        let friend = RoleId::new("friendship", "friend").unwrap();
        let identity = DatabaseExecutionIdentity::isolated("hydration-carrier");

        let bound_reference = ProjectedReference::try_new_for_database(
            &installed,
            person.clone(),
            Some("0x1".into()),
            vec![],
            identity.clone(),
        )
        .unwrap();
        let retained_origin = bound_reference.origin_carrier().unwrap();
        let cloned_origin = retained_origin.clone();
        assert!(Arc::ptr_eq(
            retained_origin.database.as_ref().unwrap(),
            cloned_origin.database.as_ref().unwrap()
        ));
        assert_eq!(
            format!("{retained_origin:?}"),
            "ProjectedReferenceOrigin([REDACTED])"
        );
        assert!(!format!("{bound_reference:?}").contains("hydration-carrier"));
        let rebuilt_reference = ProjectedReference::try_new_for_hydration_with_origin_carrier(
            &installed,
            person.clone(),
            Some("0x1".into()),
            vec![],
            Some(cloned_origin),
        )
        .unwrap();
        assert_eq!(rebuilt_reference.database_identity(), Some(&identity));

        let noncanonical = ProjectedReference::try_new_with_origin_carrier(
            &installed,
            person.clone(),
            Some("not-an-iid".into()),
            vec![],
            Some(retained_origin.clone()),
        )
        .unwrap_err();
        assert_eq!(noncanonical.category(), ErrorCategory::InvalidInput);
        assert_eq!(noncanonical.code().as_str(), "noncanonical_iid");

        let identifier =
            OwnsFactId::new(person.clone(), AttributeId::new("identifier").unwrap()).unwrap();
        let identifier_value = ProjectedAttributeValue::try_new(
            &installed,
            TypeId::new(TypeKind::Attribute, "identifier").unwrap(),
            CanonicalValue::String(CanonicalString::new("ada").unwrap()),
        )
        .unwrap();
        let duplicate_key = ProjectedReference::try_new_with_origin_carrier(
            &installed,
            person.clone(),
            Some("0x1".into()),
            vec![
                (identifier.clone(), identifier_value.clone()),
                (identifier, identifier_value),
            ],
            Some(retained_origin),
        )
        .unwrap_err();
        assert_eq!(duplicate_key.category(), ErrorCategory::InvalidInput);
        assert_eq!(duplicate_key.code().as_str(), "duplicate_reference_key");
        let bound_player = origin_complete_player(&installed, rebuilt_reference);

        let source = ProjectedThing::try_new_for_database(
            &installed,
            friendship.clone(),
            "0x10".into(),
            vec![],
            vec![(friend.clone(), vec![bound_player.clone()])],
            identity.clone(),
        )
        .unwrap();
        let rebuilt = ProjectedThing::try_new_with_origin_carrier(
            &installed,
            friendship.clone(),
            "0x10".into(),
            vec![],
            vec![(friend.clone(), vec![bound_player])],
            source.origin_carrier(),
        )
        .unwrap();
        assert_eq!(
            rebuilt
                .database_origin
                .as_ref()
                .and_then(|origin| origin.database.as_deref()),
            Some(&identity)
        );
        assert_eq!(
            rebuilt.roles()[&friend][0].reference().database_identity(),
            Some(&identity)
        );

        let unbound_player = origin_complete_player(
            &installed,
            ProjectedReference::try_new_for_hydration_with_origin_carrier(
                &installed,
                person,
                Some("0x2".into()),
                vec![],
                None,
            )
            .unwrap(),
        );
        let unbound = ProjectedThing::try_new_with_origin_carrier(
            &installed,
            friendship,
            "0x11".into(),
            vec![],
            vec![(friend.clone(), vec![unbound_player])],
            None,
        )
        .unwrap();
        assert!(unbound.database_origin.is_none());
        assert!(
            unbound.roles()[&friend][0]
                .reference()
                .database_identity()
                .is_none()
        );
    }

    #[test]
    fn hydrated_iid_validation_has_the_complete_thing_integrity_contract() {
        let installed = origin_projection();
        let person = TypeId::new(TypeKind::Entity, "person").unwrap();
        ProjectedThing::validate_hydrated_iid(&installed, &person, "0x1").unwrap();

        let diagnostic =
            ProjectedThing::validate_hydrated_iid(&installed, &person, "not-an-iid").unwrap_err();
        assert_eq!(diagnostic.category(), ErrorCategory::Integrity);
        assert_eq!(diagnostic.code().as_str(), "noncanonical_hydrated_iid");
        assert_eq!(
            diagnostic.path(),
            [
                SdkDiagnosticPathSegment::Type(person),
                SdkDiagnosticPathSegment::Argument(sdk_name("iid")),
            ]
        );
    }

    #[test]
    fn thing_reference_derivation_copies_keys_and_preserves_optional_database_origin() {
        let installed = origin_projection();
        let person = TypeId::new(TypeKind::Entity, "person").unwrap();
        let identifier =
            OwnsFactId::new(person.clone(), AttributeId::new("identifier").unwrap()).unwrap();
        let value = ProjectedAttributeValue::try_new(
            &installed,
            TypeId::new(TypeKind::Attribute, "identifier").unwrap(),
            CanonicalValue::String(CanonicalString::new("ada").unwrap()),
        )
        .unwrap();
        let fields = || vec![(identifier.clone(), vec![value.clone()])];

        let unbound =
            ProjectedThing::try_new(&installed, person.clone(), "0x1".into(), fields(), vec![])
                .unwrap()
                .try_to_reference(&installed)
                .unwrap();
        assert_eq!(unbound.iid(), Some("0x1"));
        assert_eq!(unbound.keys().get(&identifier), Some(&value));
        assert!(unbound.database_identity().is_none());

        let identity = DatabaseExecutionIdentity::isolated("projected-model-a");
        let bound = ProjectedThing::try_new_for_database(
            &installed,
            person,
            "0x2".into(),
            fields(),
            vec![],
            identity.clone(),
        )
        .unwrap()
        .try_to_reference(&installed)
        .unwrap();
        assert_eq!(bound.iid(), Some("0x2"));
        assert_eq!(bound.keys().get(&identifier), Some(&value));
        assert_eq!(bound.database_identity(), Some(&identity));
    }
}
