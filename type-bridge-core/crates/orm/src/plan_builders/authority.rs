//! The schema authority helper plans are validated against.

use std::collections::BTreeMap;
use std::sync::Arc;
use type_bridge_contract::error_code::ErrorCode;

use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::codec::FormatVersion;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::projection::RuntimeProjection;
use type_bridge_contract::schema::{
    AnnotationFact, AnnotationKindId, AnnotationSubjectId, DeclaredSchema, DocumentId, OwnsFact,
    PlaysFact, RelatesFact, RelatesFactId, SchemaFact, SchemaFactId, SourceSpan, SourcedSchemaFact,
    SubFact, TypeFact, ValueFact, ValueFactId,
};
use type_bridge_contract::schema_fingerprint::ManagedSemanticSchemaFingerprint;
use type_bridge_schema::VerifiedSchemaAuthority;

/// Declared schema and managed semantics a helper plan carries.
#[derive(Clone, Debug)]
pub(crate) struct PlanAuthority {
    declared: Arc<DeclaredSchema>,
    managed_semantics: ManagedSemanticSchemaFingerprint,
    /// Whether the declarations come from a verified package authority.
    /// Plans built from projection-rebuilt declarations run locally only.
    verified: bool,
    query_limits: Option<Arc<type_bridge_contract::limits::QueryLimits>>,
}

impl PlanAuthority {
    pub(crate) fn from_installed(authority: &crate::_registry::InstalledSchemaAuthority) -> Self {
        Self {
            declared: authority.shared_declared(),
            managed_semantics: authority.managed().managed_semantic_schema().clone(),
            verified: true,
            query_limits: None,
        }
    }

    /// A package's verified authority, used as is.
    pub(crate) fn from_verified(authority: &VerifiedSchemaAuthority) -> Self {
        Self {
            declared: authority.shared_declared_schema(),
            managed_semantics: authority.managed_state().managed_semantic_schema().clone(),
            verified: true,
            query_limits: None,
        }
    }

    /// Rebuild the declarations the plan validator reads from a projection
    /// installed without a verified authority: types, subtypes, value types,
    /// ownerships, roles, plays, and abstract, key and cardinality annotations.
    /// Plans are identified by the projection's semantic fingerprint.
    pub(crate) fn from_projection(projection: &RuntimeProjection) -> Result<Self, Diagnostic> {
        let mut facts = BTreeMap::<SchemaFactId, SchemaFact>::new();
        let mut add = |fact: SchemaFact| {
            facts.entry(fact.id()).or_insert(fact);
        };
        let wanted = |kind: &AnnotationKindId| {
            matches!(
                kind,
                AnnotationKindId::Abstract
                    | AnnotationKindId::Key
                    | AnnotationKindId::Unique
                    | AnnotationKindId::Distinct
                    | AnnotationKindId::Card
            )
        };
        for (type_id, model) in projection.models() {
            let declaration = model.declaration();
            add(SchemaFact::Type(TypeFact::new(type_id.clone())?));
            if let Some(sub) = declaration.direct_sub() {
                add(SchemaFact::Sub(SubFact::new(sub.id().clone())));
            }
            if let Some(value_type) = declaration.value_type() {
                let attribute =
                    type_bridge_contract::id::AttributeId::new(type_id.label().as_str())?;
                add(SchemaFact::Value(ValueFact::new(
                    ValueFactId::new(attribute),
                    value_type,
                )));
            }
            for field in declaration.direct_fields() {
                let token = model
                    .query_tokens()
                    .fields()
                    .get(field)
                    .ok_or_else(unavailable)?;
                add(SchemaFact::Owns(OwnsFact::new_with_collection_mode(
                    field.clone(),
                    token.multiplicity().collection_mode(),
                )));
            }
            for (role, declared) in declaration.direct_roles() {
                let token = model
                    .query_tokens()
                    .roles()
                    .get(role)
                    .ok_or_else(unavailable)?;
                add(SchemaFact::Relates(RelatesFact::new_with_collection_mode(
                    RelatesFactId::new(type_id.clone(), role.clone())?,
                    declared.specializes().cloned(),
                    token.multiplicity().collection_mode(),
                )?));
            }
            for plays in declaration.direct_plays() {
                add(SchemaFact::Plays(PlaysFact::new(plays.clone())));
            }
            let field_annotations = model
                .query_tokens()
                .fields()
                .values()
                .flat_map(|token| token.annotations().values());
            let role_annotations = model
                .query_tokens()
                .roles()
                .values()
                .flat_map(|token| token.annotations().values());
            let playing_annotations = declaration
                .direct_plays()
                .iter()
                .filter_map(|plays| projection.playing_facts().get(plays))
                .flat_map(|plays| plays.annotations().values());
            for annotation in declaration
                .annotations()
                .values()
                .chain(field_annotations)
                .chain(role_annotations)
                .chain(playing_annotations)
            {
                let declared_here = match annotation.id().subject() {
                    AnnotationSubjectId::Type(subject) => subject == type_id,
                    // Field tokens carry effective ownerships; only the
                    // declaring one is a fact.
                    AnnotationSubjectId::Owns(subject) => {
                        declaration.direct_fields().contains(subject)
                    }
                    AnnotationSubjectId::Relates(subject) => {
                        declaration.direct_roles().contains_key(subject.role())
                    }
                    AnnotationSubjectId::Plays(subject) => {
                        declaration.direct_plays().contains(subject)
                    }
                    _ => false,
                };
                if declared_here && wanted(annotation.id().kind()) {
                    add(SchemaFact::Annotation(AnnotationFact::new(
                        annotation.id().clone(),
                        annotation.value().clone(),
                    )?));
                }
            }
        }
        let document = DocumentId::new("typebridge-projection-plan-authority")?;
        let sourced = facts.into_values().enumerate().map(|(index, fact)| {
            let byte = u64::try_from(index).unwrap_or(u64::MAX - 1);
            let line = u32::try_from(index + 1).unwrap_or(u32::MAX);
            SourceSpan::new(document.clone(), byte, byte + 1, line, 1, line, 2)
                .map(|span| SourcedSchemaFact::new(fact, span))
        });
        let sourced = sourced.collect::<Result<Vec<_>, _>>()?;
        let declared = DeclaredSchema::from_facts(FormatVersion::V1, CapabilitySet::new(), sourced)
            .map_err(|_| unavailable())?;
        let semantic = projection.semantic_fingerprint().as_fingerprint();
        let profile = semantic
            .semantic_profile()
            .cloned()
            .ok_or_else(unavailable)?;
        let managed_semantics =
            ManagedSemanticSchemaFingerprint::compute(profile, &semantic.digest().bytes())?;
        Ok(Self {
            declared: Arc::new(declared),
            managed_semantics,
            verified: false,
            query_limits: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn new(
        declared: DeclaredSchema,
        managed_semantics: ManagedSemanticSchemaFingerprint,
    ) -> Self {
        Self {
            declared: Arc::new(declared),
            managed_semantics,
            verified: true,
            query_limits: None,
        }
    }

    #[cfg(test)]
    pub(crate) const fn unverified(mut self) -> Self {
        self.verified = false;
        self
    }

    pub(crate) fn with_query_limits(
        mut self,
        limits: Arc<type_bridge_contract::limits::QueryLimits>,
    ) -> Self {
        self.query_limits = Some(limits);
        self
    }

    pub(crate) fn shared_query_limits(
        &self,
    ) -> Option<&Arc<type_bridge_contract::limits::QueryLimits>> {
        self.query_limits.as_ref()
    }

    pub(crate) fn query_limits(&self) -> type_bridge_contract::limits::QueryLimits {
        self.query_limits
            .as_deref()
            .copied()
            .unwrap_or(type_bridge_contract::limits::QueryLimits::PLAN)
    }

    pub(crate) fn draft(&self, transport: super::ValueTransport) -> super::PlanDraft {
        super::PlanDraft::with_slot_limit(transport, self.query_limits().structural.bindings)
    }

    pub(crate) const fn verified(&self) -> bool {
        self.verified
    }

    /// Minimum inherited ownership count needed in an allocation/clear piece.
    pub(crate) fn ownership_minimum(
        &self,
        owner: &type_bridge_contract::id::TypeId,
        field: &type_bridge_contract::schema::OwnsFactId,
    ) -> usize {
        use type_bridge_contract::schema::{AnnotationFactId, SchemaAnnotationValue};
        let mut owner = Some(owner.clone());
        let mut minimum = 0;
        while let Some(candidate) = owner {
            let id = type_bridge_contract::schema::OwnsFactId::new(
                candidate.clone(),
                field.attribute().clone(),
            )
            .expect("thing ownership");
            // A key is owned exactly once, as TypeDB's `@key` implies `@card(1..1)`.
            if self
                .declared
                .fact(&SchemaFactId::Annotation(AnnotationFactId::new(
                    AnnotationSubjectId::Owns(id.clone()),
                    AnnotationKindId::Key,
                )))
                .is_some()
            {
                minimum = minimum.max(1);
            }
            if let Some(SchemaFact::Annotation(annotation)) =
                self.declared
                    .fact(&SchemaFactId::Annotation(AnnotationFactId::new(
                        AnnotationSubjectId::Owns(id),
                        AnnotationKindId::Card,
                    )))
                && let SchemaAnnotationValue::Cardinality(cardinality) = annotation.value()
            {
                minimum = minimum.max((*cardinality).min());
            }
            owner = self.declared.facts().find_map(|fact| match fact {
                SchemaFact::Sub(sub) if sub.id().subtype() == &candidate => {
                    Some(sub.id().supertype().clone())
                }
                _ => None,
            });
        }
        usize::try_from(minimum).unwrap_or(usize::MAX)
    }

    pub(crate) fn declared(&self) -> &DeclaredSchema {
        &self.declared
    }

    pub(crate) const fn managed_semantics(&self) -> &ManagedSemanticSchemaFingerprint {
        &self.managed_semantics
    }
}

fn unavailable() -> Diagnostic {
    Diagnostic::new(
        ErrorCode::WRITE_PLAN_AUTHORITY_UNAVAILABLE,
        "the installed projection cannot form write-plan schema authority",
    )
}
