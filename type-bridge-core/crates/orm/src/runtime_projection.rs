//! Provider descriptors derived one-way from a trusted runtime projection.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use type_bridge_contract::error_code::ErrorCategory;

use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{TypeId, TypeKind};
use type_bridge_contract::projection::{ModelProjection, ProjectedAnnotation, RuntimeProjection};
use type_bridge_contract::schema::{
    AnnotationKindId, DeclaredIdentityFingerprint, SchemaAnnotationValue,
};
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticDetailValue, SdkDiagnosticMessage, SdkDiagnosticName, SdkDiagnosticPathSegment,
    SdkExecutionDiagnostic,
};
use type_bridge_contract::temporal::{CanonicalDate, CanonicalDateTime, CanonicalDuration};
use type_bridge_contract::value::{
    CanonicalDouble, CanonicalString, CanonicalValue, CanonicalVector, Cardinality, DecimalValue,
};

use crate::_attribute::ValueType;
use crate::_descriptor::{
    EntityDescriptor, OwnedAttributeDescriptor, RelationDescriptor, RoleDescriptor, TypeDescriptor,
};
use crate::_dynamic::DynamicAttributeMap;
use crate::_entity::Annotation;
use crate::_registry::{DescriptorRegistry, InstalledSchemaAuthority};
use crate::error::{OrmError, Result};
use crate::plan_builders::authority::PlanAuthority;
use crate::value::AttributeValue;
use type_bridge_schema::VerifiedSchemaAuthority;

/// One package-scoped trusted projection and its provider-facing descriptors.
pub struct InstalledRuntimeProjection {
    projection: Arc<RuntimeProjection>,
    declared_schema_identity: Option<DeclaredIdentityFingerprint>,
    descriptors: BTreeMap<TypeId, TypeDescriptor>,
    schema_authority: OnceLock<Arc<InstalledSchemaAuthority>>,
    /// The authority helper write plans validate against, from the verified
    /// package authority or built once from the projection.
    plan_authority: OnceLock<Arc<PlanAuthority>>,
    manager_registry:
        OnceLock<std::result::Result<Arc<DescriptorRegistry>, crate::match_request::MatchError>>,
    /// The exact match registry, built on first use and shared.
    match_registry: OnceLock<Arc<DescriptorRegistry>>,
}

impl InstalledRuntimeProjection {
    /// Derive provider descriptors without registering them in a shared registry.
    pub fn try_new(projection: RuntimeProjection) -> Result<Self> {
        let mut descriptors = BTreeMap::new();
        for (id, model) in projection.models() {
            let descriptor = match id.kind() {
                TypeKind::Entity => TypeDescriptor::Entity(entity_descriptor(&projection, model)?),
                TypeKind::Relation => {
                    TypeDescriptor::Relation(relation_descriptor(&projection, model)?)
                }
                TypeKind::Attribute | TypeKind::Struct => continue,
            };
            descriptors.insert(id.clone(), descriptor);
        }
        Ok(Self {
            projection: Arc::new(projection),
            declared_schema_identity: None,
            schema_authority: OnceLock::new(),
            descriptors,
            plan_authority: OnceLock::new(),
            manager_registry: OnceLock::new(),
            match_registry: OnceLock::new(),
        })
    }

    /// Bind verified target-independent declared-schema authority to this installation.
    ///
    /// Legacy installations may omit this evidence, but canonical projected-record
    /// encoding and decoding require it and fail closed when it is absent.
    #[doc(hidden)]
    #[must_use]
    pub fn with_declared_schema_identity(
        mut self,
        declared_schema_identity: DeclaredIdentityFingerprint,
    ) -> Self {
        self.declared_schema_identity = Some(declared_schema_identity);
        self
    }

    /// Bind the package's verified schema authority to this installation.
    ///
    /// This supplies the declared-schema identity and the schema context a
    /// query of this package is adapted under, so direct execution uses the
    /// same context as a proxy serving the same package.
    #[doc(hidden)]
    #[must_use]
    pub fn with_schema_authority(mut self, authority: &VerifiedSchemaAuthority) -> Self {
        self.declared_schema_identity = Some(
            authority
                .resolved_schema()
                .declared_identity_fingerprint()
                .clone(),
        );
        self.schema_authority =
            OnceLock::from(Arc::new(InstalledSchemaAuthority::from_verified(authority)));
        self.plan_authority = OnceLock::from(Arc::new(PlanAuthority::from_verified(authority)));
        self.manager_registry = OnceLock::new();
        self.match_registry = OnceLock::new();
        self
    }

    /// Decode a verified Rust runtime projection from JSON bytes and derive provider descriptors.
    pub fn from_verified_rust_json(
        runtime_json: &[u8],
        semantic_json: &[u8],
        projection_json: &[u8],
    ) -> Result<Self> {
        let runtime = type_bridge_contract::projection_wire::decode_runtime_projection_verified(
            runtime_json,
            semantic_json,
            projection_json,
        )
        .map_err(|err| OrmError::DescriptorValidation {
            type_name: "<runtime_projection>".to_owned(),
            message: err.to_string(),
        })?;
        if runtime.target() != type_bridge_contract::projection::BindingTarget::Rust {
            return Err(OrmError::DescriptorValidation {
                type_name: "<runtime_projection>".to_owned(),
                message: format!(
                    "target mismatch: expected Rust binding target, found {:?}",
                    runtime.target()
                ),
            });
        }
        Self::try_new(runtime)
    }

    /// Return the schema authority helper write plans are validated against.
    ///
    /// A package's verified authority is used as is; otherwise the
    /// declarations are rebuilt from the projection once.
    pub(crate) fn plan_authority(&self) -> std::result::Result<Arc<PlanAuthority>, Diagnostic> {
        if let Some(authority) = self.plan_authority.get() {
            return Ok(Arc::clone(authority));
        }
        let built = Arc::new(PlanAuthority::from_projection(&self.projection)?);
        Ok(Arc::clone(self.plan_authority.get_or_init(|| built)))
    }

    pub(crate) fn plan_authority_with_query_limits(
        &self,
        limits: Option<&Arc<type_bridge_contract::limits::QueryLimits>>,
    ) -> std::result::Result<Arc<PlanAuthority>, Diagnostic> {
        let authority = self.plan_authority()?;
        Ok(match limits {
            Some(limits) => Arc::new(
                authority
                    .as_ref()
                    .clone()
                    .with_query_limits(Arc::clone(limits)),
            ),
            None => authority,
        })
    }

    /// Return the trusted source projection.
    pub fn projection(&self) -> &Arc<RuntimeProjection> {
        &self.projection
    }

    /// Return the verified declared-schema authority available to canonical codecs.
    #[doc(hidden)]
    #[must_use]
    pub const fn declared_schema_identity(&self) -> Option<&DeclaredIdentityFingerprint> {
        self.declared_schema_identity.as_ref()
    }

    /// Resolve one provider descriptor by its kind-qualified identity.
    pub fn descriptor(&self, id: &TypeId) -> Result<&TypeDescriptor> {
        self.descriptors.get(id).ok_or_else(|| {
            OrmError::DescriptorNotFound(format!(
                "{}:{}",
                kind_name(id.kind()),
                id.label().as_str()
            ))
        })
    }

    /// Resolve one entity descriptor.
    pub fn entity_descriptor(&self, id: &TypeId) -> Result<&EntityDescriptor> {
        match self.descriptor(id)? {
            TypeDescriptor::Entity(value) => Ok(value),
            TypeDescriptor::Relation(_) => Err(kind_conflict(id, "entity")),
        }
    }

    /// Resolve one relation descriptor.
    pub fn relation_descriptor(&self, id: &TypeId) -> Result<&RelationDescriptor> {
        match self.descriptor(id)? {
            TypeDescriptor::Relation(value) => Ok(value),
            TypeDescriptor::Entity(_) => Err(kind_conflict(id, "relation")),
        }
    }

    /// Build the exact match registry for this installed generated
    /// projection.
    ///
    /// The registry carries its trusted projection provenance into prepared
    /// execution snapshots so generated-client requests use the direct typed
    /// executor instead of reconstructing schema authority from lossy dynamic
    /// descriptors.
    pub fn match_registry(&self) -> Result<DescriptorRegistry> {
        self.registry_with_authority(self.schema_authority.get().cloned())
    }

    /// The exact match registry of [`Self::match_registry`], built once per
    /// installation and shared by every session, plan and query on it.
    ///
    /// The installation is immutable, so one registry serves all of them; a
    /// failed build is not kept and fails again on the next call.
    pub fn shared_match_registry(&self) -> Result<Arc<DescriptorRegistry>> {
        if let Some(registry) = self.match_registry.get() {
            return Ok(Arc::clone(registry));
        }
        let built = Arc::new(self.match_registry()?);
        Ok(Arc::clone(self.match_registry.get_or_init(|| built)))
    }

    fn registry_with_authority(
        &self,
        authority: Option<Arc<InstalledSchemaAuthority>>,
    ) -> Result<DescriptorRegistry> {
        let registry = DescriptorRegistry::for_installed_projection(
            self.projection.semantic_fingerprint().clone(),
            self.projection.target(),
            self.projection.projection_fingerprint().clone(),
            self.projection.functions().clone(),
            authority,
        );
        for descriptor in self.descriptors.values().cloned() {
            match descriptor {
                TypeDescriptor::Entity(entity) => {
                    registry.register_entity(entity)?;
                }
                TypeDescriptor::Relation(relation) => {
                    registry.register_relation(relation)?;
                }
            }
        }
        Ok(registry)
    }

    /// Return the cached plan authority for generated manager execution.
    ///
    /// Schema-less released projections reconstruct manager authority here;
    /// typed query admission continues to require the installed schema.
    #[doc(hidden)]
    pub fn manager_registry(&self) -> Result<Arc<DescriptorRegistry>> {
        self.manager_registry
            .get_or_init(|| {
                (|| -> Result<Arc<DescriptorRegistry>> {
                    let authority = self.match_schema_authority()?;
                    self.registry_with_authority(Some(authority)).map(Arc::new)
                })()
                .map_err(|_| {
                    crate::match_request::MatchError::new(
                        ErrorCode::MANAGER_PLAN_AUTHORITY_UNAVAILABLE,
                        "Projection cannot form manager schema authority",
                    )
                })
            })
            .as_ref()
            .map(Arc::clone)
            .map_err(|error| error.clone().into())
    }

    fn match_schema_authority(&self) -> Result<Arc<InstalledSchemaAuthority>> {
        if let Some(authority) = self.schema_authority.get() {
            return Ok(Arc::clone(authority));
        }
        let plan = self.plan_authority().map_err(|_| {
            OrmError::QueryExecution("Projection cannot form manager schema authority".into())
        })?;
        let profile = plan
            .managed_semantics()
            .as_fingerprint()
            .semantic_profile()
            .cloned()
            .ok_or_else(|| {
                OrmError::QueryExecution("Projection plan authority has no semantic profile".into())
            })?;
        let context = type_bridge_schema::ManagedDeltaContext::new(
            type_bridge_contract::managed_scope::ManagedScopeId::new(
                "typebridge-projection-plan-authority",
            )
            .expect("static managed scope"),
            profile,
            type_bridge_schema::schema_authority_capability_vocabulary(),
        );
        let verified = type_bridge_schema::build_schema_authority(
            plan.declared(),
            plan.declared().required_capabilities(),
            &context,
        )
        .map_err(|_| {
            OrmError::QueryExecution(
                "Projection cannot reconstruct manager schema authority".into(),
            )
        })?;
        let authority = Arc::new(InstalledSchemaAuthority::from_verified(&verified));
        Ok(authority)
    }

    /// Decode one fetched role player's raw provider attribute arrays against
    /// this projection's descriptor set.
    pub fn role_player_attributes(
        &self,
        id: &TypeId,
        values: &[(String, serde_json::Value)],
    ) -> Result<DynamicAttributeMap> {
        let descriptors = match self.descriptor(id)? {
            TypeDescriptor::Entity(descriptor) => &descriptor.owned_attributes,
            TypeDescriptor::Relation(descriptor) => &descriptor.owned_attributes,
        };
        decode_role_player_attributes(id, descriptors, values)
    }

    /// Validate one generated attribute scalar against its effective value annotations.
    pub fn validate_attribute_value(&self, id: &TypeId, value: &AttributeValue) -> Result<()> {
        let model = self.projection.models().get(id).ok_or_else(|| {
            OrmError::DescriptorNotFound(format!(
                "{}:{}",
                kind_name(id.kind()),
                id.label().as_str()
            ))
        })?;
        if id.kind() != TypeKind::Attribute {
            return Err(descriptor_error(
                id,
                "generated scalar validation requires an attribute type",
            ));
        }
        if !model
            .declaration()
            .value_annotations()
            .values()
            .any(|annotation| is_value_constraint(annotation.value()))
        {
            return Ok(());
        }
        let canonical = canonical_attribute_value(value)
            .map_err(|code| projected_value_error(id, "value", code.as_str()))?;
        self.validate_canonical_attribute_value(id, &canonical)
            .map_err(|diagnostic| projected_diagnostic_error(id, "value", diagnostic))
    }

    /// Validate one generated owned-field scalar against attribute and ownership constraints.
    pub fn validate_field_value(
        &self,
        id: &TypeId,
        target_name: &str,
        value: &AttributeValue,
    ) -> Result<()> {
        let model = self.projection.models().get(id).ok_or_else(|| {
            OrmError::DescriptorNotFound(format!(
                "{}:{}",
                kind_name(id.kind()),
                id.label().as_str()
            ))
        })?;
        let field = model
            .query_tokens()
            .fields()
            .values()
            .find(|field| field.target_name().as_str() == target_name)
            .ok_or_else(|| {
                descriptor_error(id, "generated value references an unknown projected field")
            })?;
        let attribute_id =
            TypeId::new(TypeKind::Attribute, field.id().attribute().label().as_str())
                .map_err(contract_error)?;
        self.validate_attribute_value(&attribute_id, value)?;
        if !field
            .annotations()
            .values()
            .any(|annotation| is_value_constraint(annotation.value()))
        {
            return Ok(());
        }
        let canonical = canonical_attribute_value(value)
            .map_err(|code| projected_value_error(id, target_name, code.as_str()))?;
        self.validate_canonical_field_value(id, field.id(), &canonical)
            .map_err(|diagnostic| projected_diagnostic_error(id, target_name, diagnostic))
    }

    /// Validate one canonical scalar against an exact projected attribute type.
    pub fn validate_canonical_attribute_value(
        &self,
        id: &TypeId,
        value: &CanonicalValue,
    ) -> std::result::Result<(), SdkExecutionDiagnostic> {
        let model = self.value_type_model(id, value)?;
        validate_canonical_annotations(
            value,
            model.declaration().value_annotations().values(),
            vec![SdkDiagnosticPathSegment::Type(id.clone())],
        )
    }

    /// Check that a canonical scalar has the value type of the projected
    /// attribute `id`, a vector's length included; its rules are not
    /// checked. A value of another type is `wrong_scalar_domain` at the
    /// attribute.
    pub fn validate_canonical_value_type(
        &self,
        id: &TypeId,
        value: &CanonicalValue,
    ) -> std::result::Result<(), SdkExecutionDiagnostic> {
        self.value_type_model(id, value).map(|_| ())
    }

    /// The attribute `id`'s model, once `value` has its value type.
    fn value_type_model(
        &self,
        id: &TypeId,
        value: &CanonicalValue,
    ) -> std::result::Result<&ModelProjection, SdkExecutionDiagnostic> {
        let path = vec![SdkDiagnosticPathSegment::Type(id.clone())];
        let model = self.projection.models().get(id).ok_or_else(|| {
            diagnostic_at(
                ErrorCode::ATTRIBUTE_NOT_PROJECTED,
                "The attribute type is absent from the installed runtime projection",
                path.clone(),
            )
        })?;
        if id.kind() != TypeKind::Attribute {
            return Err(diagnostic_at(
                ErrorCode::WRONG_ATTRIBUTE_KIND,
                "Canonical scalar validation requires an attribute type",
                path,
            ));
        }
        let expected = model.declaration().value_type().ok_or_else(|| {
            stored_value_at(
                ErrorCode::PROJECTED_ATTRIBUTE_DOMAIN_MISSING,
                "The projected attribute omits its canonical scalar domain",
                vec![SdkDiagnosticPathSegment::Type(id.clone())],
            )
        })?;
        if value.value_type() != expected {
            return Err(diagnostic_at(
                ErrorCode::WRONG_SCALAR_DOMAIN,
                "The canonical scalar must have the same scalar value type as its attribute, including numeric types; for cross-numeric-type comparisons use the generic Plan builder or raw TypeQL with TypeDB semantics",
                vec![SdkDiagnosticPathSegment::Type(id.clone())],
            )
            .try_with_detail(
                sdk_name("expected_value_type"),
                SdkDiagnosticDetailValue::ValueType(expected),
            )
            .expect("the static scalar-domain detail is unique")
            .try_with_detail(
                sdk_name("actual_value_type"),
                SdkDiagnosticDetailValue::ValueType(value.value_type()),
            )
            .expect("the static scalar-domain details fit the contract"));
        }
        Ok(model)
    }

    /// Check each literal `step` writes against the value type of its
    /// field, as a binding checks a host value given for a field: a value
    /// of another type (a vector of another length) is `wrong_scalar_domain`
    /// at the written thing's own type and the field. TypeDB names the
    /// instance's type (DVL15); a field this projection does not hold is
    /// left to plan validation.
    pub fn validate_written_literals(
        &self,
        step: &type_bridge_contract::query_steps::Step,
    ) -> std::result::Result<(), SdkExecutionDiagnostic> {
        for (owner, field, value) in step.written_literals() {
            let Ok(attribute) =
                TypeId::new(TypeKind::Attribute, field.attribute().label().as_str())
            else {
                continue;
            };
            if !self.projection.models().contains_key(&attribute) {
                continue;
            }
            self.validate_canonical_value_type(&attribute, value)
                .map_err(|diagnostic| {
                    let field = type_bridge_contract::schema::OwnsFactId::new(
                        owner.clone(),
                        field.attribute().clone(),
                    )
                    .unwrap_or_else(|_| field.clone());
                    replace_sdk_path(
                        diagnostic,
                        vec![
                            SdkDiagnosticPathSegment::Type(owner.clone()),
                            SdkDiagnosticPathSegment::Field(field),
                        ],
                    )
                })?;
        }
        Ok(())
    }

    /// Validate one canonical scalar against an exact owner-branded field token.
    pub fn validate_canonical_field_value(
        &self,
        owner: &TypeId,
        field_id: &type_bridge_contract::schema::OwnsFactId,
        value: &CanonicalValue,
    ) -> std::result::Result<(), SdkExecutionDiagnostic> {
        let path = vec![
            SdkDiagnosticPathSegment::Type(owner.clone()),
            SdkDiagnosticPathSegment::Field(field_id.clone()),
        ];
        if field_id.owner() != owner {
            return Err(diagnostic_at(
                ErrorCode::FIELD_OWNER_MISMATCH,
                "The ownership token belongs to a different projected model",
                path,
            ));
        }
        let model = self.projection.models().get(owner).ok_or_else(|| {
            diagnostic_at(
                ErrorCode::MODEL_NOT_PROJECTED,
                "The model type is absent from the installed runtime projection",
                path.clone(),
            )
        })?;
        let field = model.query_tokens().fields().get(field_id).ok_or_else(|| {
            diagnostic_at(
                ErrorCode::FIELD_NOT_PROJECTED,
                "The ownership token is absent from the selected projected model",
                path.clone(),
            )
        })?;
        let attribute_id =
            TypeId::new(TypeKind::Attribute, field.id().attribute().label().as_str()).map_err(
                |_| {
                    stored_value_at(
                        ErrorCode::PROJECTED_ATTRIBUTE_IDENTITY_INVALID,
                        "The projected ownership has an invalid attribute identity",
                        path.clone(),
                    )
                },
            )?;
        self.validate_canonical_attribute_value(&attribute_id, value)
            .map_err(|diagnostic| replace_sdk_path(diagnostic, path.clone()))?;
        validate_canonical_annotations(value, field.annotations().values(), path)
    }
}

const fn is_value_constraint(value: &SchemaAnnotationValue) -> bool {
    matches!(
        value,
        SchemaAnnotationValue::Regex(_)
            | SchemaAnnotationValue::Range(_)
            | SchemaAnnotationValue::Values(_)
    )
}

fn validate_canonical_annotations<'a>(
    value: &CanonicalValue,
    annotations: impl IntoIterator<Item = &'a ProjectedAnnotation>,
    path: Vec<SdkDiagnosticPathSegment>,
) -> std::result::Result<(), SdkExecutionDiagnostic> {
    for annotation in annotations {
        match annotation.value() {
            SchemaAnnotationValue::Regex(pattern) => {
                let CanonicalValue::String(text) = value else {
                    return Err(stored_value_at(
                        ErrorCode::PROJECTED_REGEX_DOMAIN_MISMATCH,
                        "The installed regular-expression constraint has a different scalar domain",
                        path,
                    ));
                };
                let expression = regex::Regex::new(pattern.as_str()).map_err(|_| {
                    stored_value_at(
                        ErrorCode::INVALID_PROJECTED_REGEX,
                        "The installed projection contains an invalid regular expression",
                        path.clone(),
                    )
                })?;
                if !expression.is_match(text.as_str()) {
                    return Err(diagnostic_at(
                        ErrorCode::REGEX_CONSTRAINT_VIOLATION,
                        "The canonical scalar violates a projected regular expression",
                        path,
                    ));
                }
            }
            SchemaAnnotationValue::Range(range) => {
                if let Some(lower) = range.lower() {
                    let ordering = value.semantic_cmp_same_domain(lower).ok_or_else(|| {
                        stored_value_at(
                            ErrorCode::PROJECTED_RANGE_DOMAIN_MISMATCH,
                            "The installed range constraint has a different scalar domain",
                            path.clone(),
                        )
                    })?;
                    if ordering == std::cmp::Ordering::Less {
                        return Err(range_violation(value, lower, "minimum", path));
                    }
                }
                if let Some(upper) = range.upper() {
                    let ordering = value.semantic_cmp_same_domain(upper).ok_or_else(|| {
                        stored_value_at(
                            ErrorCode::PROJECTED_RANGE_DOMAIN_MISMATCH,
                            "The installed range constraint has a different scalar domain",
                            path.clone(),
                        )
                    })?;
                    if ordering == std::cmp::Ordering::Greater {
                        return Err(range_violation(value, upper, "maximum", path));
                    }
                }
            }
            SchemaAnnotationValue::Values(allowed) => {
                if allowed
                    .iter()
                    .any(|candidate| candidate.value_type() != value.value_type())
                {
                    return Err(stored_value_at(
                        ErrorCode::PROJECTED_VALUES_DOMAIN_MISMATCH,
                        "The installed allowed-values constraint has a different scalar domain",
                        path,
                    ));
                }
                let accepted = allowed.iter().any(|candidate| {
                    value.semantic_cmp_same_domain(candidate) == Some(std::cmp::Ordering::Equal)
                        || value == candidate
                });
                if !accepted {
                    return Err(diagnostic_at(
                        ErrorCode::VALUES_CONSTRAINT_VIOLATION,
                        "The canonical scalar is absent from the projected allowed values",
                        path,
                    ));
                }
            }
            SchemaAnnotationValue::Presence
            | SchemaAnnotationValue::Cardinality(_)
            | SchemaAnnotationValue::Doc(_)
            | SchemaAnnotationValue::Meta(_)
            | SchemaAnnotationValue::Index(_) => {}
        }
    }
    Ok(())
}

fn range_violation(
    value: &CanonicalValue,
    bound: &CanonicalValue,
    bound_name: &'static str,
    path: Vec<SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    let diagnostic = diagnostic_at(
        ErrorCode::RANGE_CONSTRAINT_VIOLATION,
        "The canonical scalar is outside a projected range",
        path,
    );
    let (CanonicalValue::Long(actual), CanonicalValue::Long(bound)) = (value, bound) else {
        return diagnostic;
    };
    diagnostic
        .try_with_detail(
            sdk_name("actual"),
            SdkDiagnosticDetailValue::Signed(*actual),
        )
        .expect("the static range detail is unique")
        .try_with_detail(
            sdk_name(bound_name),
            SdkDiagnosticDetailValue::Signed(*bound),
        )
        .expect("the static range details fit the contract")
}

fn diagnostic_at(
    code: ErrorCode,
    message: &'static str,
    path: Vec<SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    sdk_path(
        SdkExecutionDiagnostic::new(code, sdk_message(message)),
        path,
    )
}

fn stored_value_at(
    code: ErrorCode,
    message: &'static str,
    path: Vec<SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    sdk_path(
        SdkExecutionDiagnostic::new(code, sdk_message(message)).stored_value(),
        path,
    )
}

/// Root a value refusal at `path`, keeping its code, message and details.
/// A binding uses it to name the field a value was given for, as
/// [`InstalledRuntimeProjection::validate_canonical_field_value`] does.
#[doc(hidden)]
pub fn replace_sdk_path(
    diagnostic: SdkExecutionDiagnostic,
    path: Vec<SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    let mut replaced = match diagnostic.category() {
        ErrorCategory::InvalidInput
        | ErrorCategory::InvalidPlan
        | ErrorCategory::InvalidContract
        | ErrorCategory::Cardinality
        | ErrorCategory::Integrity
        | ErrorCategory::StaleSchema
        | ErrorCategory::ResultDecode => {
            SdkExecutionDiagnostic::new(diagnostic.code(), diagnostic.message())
        }
        _ => return diagnostic,
    };
    for (key, value) in diagnostic.details() {
        replaced = replaced
            .try_with_detail(key.clone(), value.clone())
            .expect("validated SDK diagnostic details remain bounded and unique");
    }
    sdk_path(replaced, path)
}

fn sdk_path(
    mut diagnostic: SdkExecutionDiagnostic,
    path: Vec<SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    for segment in path {
        diagnostic = diagnostic
            .try_at(segment)
            .expect("projected-value diagnostic paths fit the SDK contract");
    }
    diagnostic
}

fn sdk_message(value: &'static str) -> SdkDiagnosticMessage {
    SdkDiagnosticMessage::new(value).expect("static projected-value diagnostic message is valid")
}

fn sdk_name(value: &'static str) -> SdkDiagnosticName {
    SdkDiagnosticName::new(value).expect("static projected-value diagnostic name is canonical")
}

pub(crate) fn canonical_attribute_value(
    value: &AttributeValue,
) -> std::result::Result<CanonicalValue, ErrorCode> {
    match value {
        AttributeValue::String(value) => CanonicalString::new(value.clone())
            .map(CanonicalValue::String)
            .map_err(|_| ErrorCode::WRONG_SCALAR_DOMAIN),
        AttributeValue::Long(value) => Ok(CanonicalValue::Long(*value)),
        AttributeValue::Double(value) => CanonicalDouble::new(*value)
            .map(CanonicalValue::Double)
            .map_err(|_| ErrorCode::WRONG_SCALAR_DOMAIN),
        AttributeValue::Boolean(value) => Ok(CanonicalValue::Boolean(*value)),
        AttributeValue::Date(value) => value
            .parse::<CanonicalDate>()
            .map(CanonicalValue::Date)
            .map_err(|_| ErrorCode::WRONG_SCALAR_DOMAIN),
        AttributeValue::DateTime(value) => value
            .parse::<CanonicalDateTime>()
            .map(CanonicalValue::DateTime)
            .map_err(|_| ErrorCode::WRONG_SCALAR_DOMAIN),
        AttributeValue::DateTimeTZ(value) => {
            type_bridge_schema::parse_provider_datetime_tz_evidence(value)
                .map(CanonicalValue::DateTimeTz)
                .map_err(|_| ErrorCode::WRONG_SCALAR_DOMAIN)
        }
        AttributeValue::Decimal(value) => DecimalValue::new(value)
            .map(CanonicalValue::Decimal)
            .map_err(|_| ErrorCode::WRONG_SCALAR_DOMAIN),
        AttributeValue::Duration(value) => value
            .parse::<CanonicalDuration>()
            .map(CanonicalValue::Duration)
            .map_err(|_| ErrorCode::WRONG_SCALAR_DOMAIN),
        AttributeValue::Vector(elements) => CanonicalVector::new(elements.iter().copied())
            .map(CanonicalValue::Vector)
            .map_err(|_| ErrorCode::WRONG_SCALAR_DOMAIN),
    }
}

pub(crate) fn attribute_value_from_canonical(value: &CanonicalValue) -> AttributeValue {
    match value {
        CanonicalValue::String(value) => AttributeValue::String(value.as_str().to_owned()),
        CanonicalValue::Long(value) => AttributeValue::Long(*value),
        CanonicalValue::Double(value) => AttributeValue::Double(value.get()),
        CanonicalValue::Boolean(value) => AttributeValue::Boolean(*value),
        CanonicalValue::Date(value) => AttributeValue::Date(value.to_string()),
        CanonicalValue::DateTime(value) => AttributeValue::DateTime(value.to_string()),
        CanonicalValue::DateTimeTz(value) => AttributeValue::DateTimeTZ(
            type_bridge_schema::format_provider_datetime_tz_evidence(value),
        ),
        CanonicalValue::Decimal(value) => AttributeValue::Decimal(value.as_str().to_owned()),
        CanonicalValue::Duration(value) => AttributeValue::Duration(value.to_string()),
        CanonicalValue::Vector(value) => AttributeValue::Vector(value.elements().collect()),
    }
}

fn projected_value_error(id: &TypeId, path: &str, code: &str) -> OrmError {
    OrmError::DescriptorValidation {
        type_name: id.label().as_str().to_owned(),
        message: format!("{code} at {path}"),
    }
}

fn projected_diagnostic_error(
    id: &TypeId,
    path: &str,
    diagnostic: SdkExecutionDiagnostic,
) -> OrmError {
    let legacy_code = match diagnostic.code().as_str() {
        "invalid_projected_regex" => "invalid_regex_pattern",
        "regex_constraint_violation" => "regex_violation",
        "projected_range_domain_mismatch" | "projected_values_domain_mismatch" => {
            "wrong_scalar_domain"
        }
        "range_constraint_violation" => "range_violation",
        "values_constraint_violation" => "values_violation",
        code => code,
    };
    projected_value_error(id, path, legacy_code)
}

fn decode_role_player_attributes(
    id: &TypeId,
    descriptors: &[OwnedAttributeDescriptor],
    values: &[(String, serde_json::Value)],
) -> Result<DynamicAttributeMap> {
    let mut attributes = Vec::new();
    for (name, value) in values {
        let descriptor = descriptors
            .iter()
            .find(|descriptor| descriptor.attr_name == *name)
            .ok_or_else(|| OrmError::Hydration {
                type_name: id.label().as_str().to_owned(),
                message: "role-player row contains an unprojected attribute".into(),
            })?;
        let values = match value {
            serde_json::Value::Array(values) => values.as_slice(),
            value => std::slice::from_ref(value),
        };
        for value in values {
            let value = AttributeValue::from_json(value, &descriptor.value_type.as_str())
                .ok_or_else(|| OrmError::Hydration {
                    type_name: id.label().as_str().to_owned(),
                    message: "role-player attribute has the wrong provider value type".into(),
                })?;
            attributes.push((name.clone(), value));
        }
    }
    Ok(attributes)
}

fn entity_descriptor(
    projection: &RuntimeProjection,
    model: &ModelProjection,
) -> Result<EntityDescriptor> {
    Ok(EntityDescriptor {
        type_name: model.id().label().as_str().to_owned(),
        is_abstract: model.declaration().is_abstract(),
        parent_type: model
            .declaration()
            .parent()
            .map(|id| id.label().as_str().to_owned()),
        owned_attributes: owned_attributes(projection, model)?,
        doc: None,
        meta: BTreeMap::new(),
    })
}

fn relation_descriptor(
    projection: &RuntimeProjection,
    model: &ModelProjection,
) -> Result<RelationDescriptor> {
    let mut roles = Vec::new();
    for role in model.query_tokens().roles().values() {
        let distinct = role
            .annotations()
            .keys()
            .any(|id| id.kind() == &AnnotationKindId::Distinct);
        roles.push(RoleDescriptor {
            role_name: role.role().label().as_str().to_owned(),
            player_type_names: role
                .accepted_players()
                .iter()
                .map(|id| id.label().as_str().to_owned())
                .collect(),
            cardinality: Some(provider_cardinality(role.multiplicity().cardinality())?),
            overrides: role.specializes().map(|id| id.label().as_str().to_owned()),
            is_abstract: role.is_abstract(),
            ordered: !role.multiplicity().collection_mode().is_unordered(),
            distinct,
            plays_cardinality: None,
            doc: None,
            meta: BTreeMap::new(),
        });
    }
    Ok(RelationDescriptor {
        type_name: model.id().label().as_str().to_owned(),
        is_abstract: model.declaration().is_abstract(),
        parent_type: model
            .declaration()
            .parent()
            .map(|id| id.label().as_str().to_owned()),
        owned_attributes: owned_attributes(projection, model)?,
        roles,
        doc: None,
        meta: BTreeMap::new(),
    })
}

fn owned_attributes(
    projection: &RuntimeProjection,
    model: &ModelProjection,
) -> Result<Vec<OwnedAttributeDescriptor>> {
    model
        .query_tokens()
        .fields()
        .values()
        .map(|field| {
            let attribute_id =
                TypeId::new(TypeKind::Attribute, field.id().attribute().label().as_str())
                    .map_err(contract_error)?;
            let attribute = projection.models().get(&attribute_id).ok_or_else(|| {
                descriptor_error(
                    model.id(),
                    "projected ownership references an absent attribute model",
                )
            })?;
            let value_type = attribute.declaration().value_type().ok_or_else(|| {
                descriptor_error(&attribute_id, "projected attribute omits its value type")
            })?;
            let mut annotations = Vec::new();
            if field.is_key() {
                annotations.push(Annotation::Key);
            } else if field.is_unique() {
                annotations.push(Annotation::Unique);
            }
            if field
                .annotations()
                .keys()
                .any(|id| id.kind() == &AnnotationKindId::Distinct)
            {
                annotations.push(Annotation::Distinct);
            }
            annotations.push(Annotation::Card(
                provider_cardinality(field.multiplicity().cardinality())?.0,
                provider_cardinality(field.multiplicity().cardinality())?.1,
            ));
            Ok(OwnedAttributeDescriptor {
                field_name: field.target_name().as_str().to_owned(),
                attr_name: field.id().attribute().label().as_str().to_owned(),
                value_type: ValueType::from(value_type),
                annotations,
                is_optional: !field.multiplicity().required(),
                is_ordered: !field.multiplicity().collection_mode().is_unordered(),
                doc: None,
                meta: BTreeMap::new(),
            })
        })
        .collect()
}

fn provider_cardinality(value: Cardinality) -> Result<(u32, Option<u32>)> {
    let min = u32::try_from(value.min()).map_err(|_| OrmError::DescriptorValidation {
        type_name: "<runtime-projection>".into(),
        message: "cardinality minimum exceeds the provider descriptor domain".into(),
    })?;
    let max =
        value
            .max()
            .map(u32::try_from)
            .transpose()
            .map_err(|_| OrmError::DescriptorValidation {
                type_name: "<runtime-projection>".into(),
                message: "cardinality maximum exceeds the provider descriptor domain".into(),
            })?;
    Ok((min, max))
}

fn descriptor_error(id: &TypeId, message: &str) -> OrmError {
    OrmError::DescriptorValidation {
        type_name: id.label().as_str().to_owned(),
        message: message.to_owned(),
    }
}

fn contract_error(error: type_bridge_contract::diagnostic::Diagnostic) -> OrmError {
    OrmError::DescriptorValidation {
        type_name: "<runtime-projection>".into(),
        message: error.to_string(),
    }
}

fn kind_conflict(id: &TypeId, expected: &str) -> OrmError {
    OrmError::DescriptorConflict {
        type_name: id.label().as_str().to_owned(),
        message: format!("installed descriptor is not an {expected}"),
    }
}

const fn kind_name(kind: TypeKind) -> &'static str {
    match kind {
        TypeKind::Entity => "entity",
        TypeKind::Relation => "relation",
        TypeKind::Attribute => "attribute",
        TypeKind::Struct => "struct",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use type_bridge_contract::temporal::{CanonicalDateTimeTz, TimeZoneDesignator};

    #[test]
    fn provider_role_player_arrays_decode_once_in_the_orm() {
        let id = TypeId::new(TypeKind::Entity, "person").unwrap();
        let descriptors = vec![OwnedAttributeDescriptor {
            field_name: "scores".into(),
            attr_name: "score".into(),
            value_type: ValueType::Long,
            annotations: vec![],
            is_optional: true,
            is_ordered: false,
            doc: None,
            meta: BTreeMap::new(),
        }];
        let values = vec![("score".into(), serde_json::json!(["9007199254740993", "2"]))];
        assert_eq!(
            decode_role_player_attributes(&id, &descriptors, &values).unwrap(),
            vec![
                ("score".into(), AttributeValue::Long(9_007_199_254_740_993)),
                ("score".into(), AttributeValue::Long(2)),
            ]
        );
        assert!(
            decode_role_player_attributes(
                &id,
                &descriptors,
                &[("unknown".into(), serde_json::json!(1))],
            )
            .is_err()
        );
    }

    #[test]
    fn canonical_match_value_conversion_preserves_double_bits_and_named_zone_evidence() {
        let double = CanonicalValue::Double(CanonicalDouble::new(-0.0).unwrap());
        let AttributeValue::Double(projected) = attribute_value_from_canonical(&double) else {
            panic!("double changed scalar domain")
        };
        assert_eq!(projected.to_bits(), (-0.0_f64).to_bits());

        let named = CanonicalDateTimeTz::new_named_resolved(
            "2024-10-27T01:30:00".parse().unwrap(),
            "Europe/London",
            3_600,
        )
        .unwrap();
        let value = CanonicalValue::DateTimeTz(named.clone());
        let AttributeValue::DateTimeTZ(projected) = attribute_value_from_canonical(&value) else {
            panic!("datetime-tz changed scalar domain")
        };
        assert_eq!(projected, "2024-10-27T01:30:00+01:00[Europe/London]");
        let round_trip = canonical_attribute_value(&AttributeValue::DateTimeTZ(projected)).unwrap();
        assert_eq!(round_trip, CanonicalValue::DateTimeTz(named));
        assert_eq!(
            match round_trip {
                CanonicalValue::DateTimeTz(value) => value.zone().clone(),
                _ => unreachable!(),
            },
            TimeZoneDesignator::Named("Europe/London".to_owned())
        );
    }
}

#[cfg(test)]
mod canonical_label_tests {
    use super::*;
    use type_bridge_contract::projection::{
        BindingTarget, CSymbolPrefix, ProjectionConfig, ProjectionHandler,
    };
    use type_bridge_contract::schema::DocumentId;
    use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

    #[test]
    fn count_attribute_forms_manager_authority_for_every_target() {
        let documents = SchemaDocumentSet::parse([(DocumentId::new("count.yaml").unwrap(),
            "format: typebridge.schema/v2\nattributes:\n  count: {value: integer}\nentities:\n  record:\n    owns: [count]\n")]).unwrap();
        let declared = normalize_documents(&documents).unwrap();
        let profile =
            type_bridge_contract::fingerprint::SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
        let resolved = resolve(&declared, &profile).unwrap();
        for (target, config, handler) in [
            (
                BindingTarget::Python,
                ProjectionConfig::python(),
                ProjectionHandler::python_v1(),
            ),
            (
                BindingTarget::TypeScript,
                ProjectionConfig::typescript(),
                ProjectionHandler::typescript_v1(),
            ),
            (
                BindingTarget::Rust,
                ProjectionConfig::rust(),
                ProjectionHandler::rust_v1(),
            ),
            (
                BindingTarget::C,
                ProjectionConfig::c(CSymbolPrefix::new("count_test").unwrap()),
                ProjectionHandler::c_v1(),
            ),
        ] {
            let projection = project(&resolved, target, &config, &[handler], &[]).unwrap();
            let installed = InstalledRuntimeProjection::try_new(projection).unwrap();
            let registry = installed.manager_registry().unwrap();
            assert!(registry.entity("record").is_ok());
        }
    }
}
