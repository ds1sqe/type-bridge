//! Immutable projected-model filters and bounded generated-manager terminals.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::sync::Arc;

use type_bridge_contract::id::{Iid, TypeId, TypeKind};
use type_bridge_contract::projection::ProjectedTokenIdentity;
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticCode, SdkDiagnosticDetailValue, SdkDiagnosticMessage, SdkDiagnosticName,
    SdkDiagnosticPathSegment, SdkExecutionDiagnostic, SdkProviderOperation,
    SdkQueryDiagnosticPathKind,
};
use type_bridge_contract::value::{CanonicalValue, ValueTypeTag};

use crate::execution_diagnostic::{lower_execution_error, lower_match_error};
use crate::match_request::result_validation::validate_manager_roots;
use crate::match_request::{
    BindingId, ComparisonOp, DescriptorId, HydratedThing, MatchExpr, MatchMode, MatchOperation,
    MatchResult, RowCardinality, SessionHandle, SlotValue, ValidatedMatchRequest,
    ValidatedMatchResult, Window,
};
use crate::projected_model::{ProjectedAttributeValue, ProjectedThing, ProjectionBrand};
use crate::projected_query::{
    ProjectedQueryOrigin, materialize_projected_manager_things_with_budget,
};
use crate::query_execution_limits::{
    DEFAULT_DIRECT_QUERY_BYTES, DEFAULT_PROXY_QUERY_ATTRIBUTE_VALUES, DEFAULT_PROXY_QUERY_BYTES,
    QueryExecutionDeadline, QueryExecutionResourceLimits,
};
use crate::runtime_projection::InstalledRuntimeProjection;
use crate::session::backend::AnswerCancellation;
use crate::session::{Database, TransactionContext};

#[path = "projected_manager_mutation.rs"]
mod mutation;

const MAX_MANAGER_FILTER_PREDICATES: usize = crate::match_request::MAX_BOOLEAN_TERMS;

/// One closed scalar comparison admitted by an exact generated-manager filter.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ProjectedManagerComparison {
    /// Canonical scalar equality.
    Eq,
    /// Canonical scalar inequality.
    Ne,
    /// Canonical scalar less-than ordering.
    Lt,
    /// Canonical scalar less-than-or-equal ordering.
    Le,
    /// Canonical scalar greater-than ordering.
    Gt,
    /// Canonical scalar greater-than-or-equal ordering.
    Ge,
}

type_bridge_contract::enum_spellings!(ProjectedManagerComparison, "manager_comparison", canonical {
    "eq" => Eq,
    "ne" => Ne,
    "lt" => Lt,
    "le" => Le,
    "gt" => Gt,
    "ge" => Ge,
});

impl TryFrom<type_bridge_contract::projection::ManagerLookup> for ProjectedManagerComparison {
    type Error = type_bridge_contract::projection::ManagerLookup;

    /// The scalar comparison a manager lookup names, if it names one.
    fn try_from(
        lookup: type_bridge_contract::projection::ManagerLookup,
    ) -> Result<Self, Self::Error> {
        use type_bridge_contract::projection::ManagerLookup;
        match lookup {
            ManagerLookup::Eq => Ok(Self::Eq),
            ManagerLookup::Ne => Ok(Self::Ne),
            ManagerLookup::Lt => Ok(Self::Lt),
            ManagerLookup::Lte => Ok(Self::Le),
            ManagerLookup::Gt => Ok(Self::Gt),
            ManagerLookup::Gte => Ok(Self::Ge),
            other => Err(other),
        }
    }
}

impl ProjectedManagerComparison {
    const fn match_operator(self) -> ComparisonOp {
        match self {
            Self::Eq => ComparisonOp::Equal,
            Self::Ne => ComparisonOp::NotEqual,
            Self::Lt => ComparisonOp::LessThan,
            Self::Le => ComparisonOp::LessThanOrEqual,
            Self::Gt => ComparisonOp::GreaterThan,
            Self::Ge => ComparisonOp::GreaterThanOrEqual,
        }
    }

    fn admits(self, domain: ValueTypeTag) -> bool {
        domain != ValueTypeTag::Boolean || matches!(self, Self::Eq | Self::Ne)
    }
}

/// Allocation-free resource measure for one immutable manager filter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectedManagerFilterResourceMeasure {
    items: usize,
    bytes: usize,
    attribute_values: usize,
}

impl ProjectedManagerFilterResourceMeasure {
    /// Return the authored predicate count.
    #[must_use]
    pub const fn items(self) -> usize {
        self.items
    }

    /// Return the exact cached canonical input-byte charge.
    #[must_use]
    pub const fn bytes(self) -> usize {
        self.bytes
    }

    /// Return the exact projected-literal count.
    #[must_use]
    pub const fn attribute_values(self) -> usize {
        self.attribute_values
    }
}

// Keep existing field predicates inline; boxing would add a default-path allocation.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
enum ProjectedManagerPredicate {
    Field(ProjectedManagerFieldPredicate),
    Iid(Iid),
    Iids(Arc<[Iid]>),
}

#[derive(Clone, Debug)]
struct ProjectedManagerFieldPredicate {
    field: OwnsFactId,
    comparison: ProjectedManagerComparison,
    value: ProjectedAttributeValue,
}

/// One persistent generated-field filter, exact for concrete models by default.
///
/// Every transition returns a new value. Field-token provenance is nominally
/// fenced by generated facades before they pass the resolved
/// [`ProjectedTokenIdentity`]; this common seam independently rechecks exact
/// projection membership, effective ownership, scalar domain, and constraints.
#[derive(Clone, Debug)]
pub struct ProjectedManagerFilter {
    brand: ProjectionBrand,
    model: TypeId,
    predicates: Arc<[ProjectedManagerPredicate]>,
    matches_none: bool,
    match_mode: MatchMode,
    measure: ProjectedManagerFilterResourceMeasure,
}

impl ProjectedManagerFilter {
    /// Start an empty conjunction; abstract models read their concrete descendants.
    pub fn try_new(
        installed: &InstalledRuntimeProjection,
        model: TypeId,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        require_manager_model(installed, &model)?;
        let match_mode = manager_read_mode(installed, &model, MatchMode::Exact);
        Ok(Self {
            brand: ProjectionBrand::from_installed(installed),
            measure: ProjectedManagerFilterResourceMeasure {
                items: 0,
                bytes: type_id_bytes(&model),
                attribute_values: 0,
            },
            model,
            predicates: Arc::from([]),
            matches_none: false,
            match_mode,
        })
    }

    /// Include concrete descendants in read terminals. Mutations require exact scope.
    #[must_use]
    pub fn including_subtypes(mut self) -> Self {
        self.match_mode = MatchMode::Subtypes;
        self
    }

    /// Append one exact generated-field comparison without mutating this filter.
    pub fn try_and(
        &self,
        installed: &InstalledRuntimeProjection,
        field: &ProjectedTokenIdentity,
        comparison: ProjectedManagerComparison,
        value: &ProjectedAttributeValue,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        self.validate_for(installed)?;
        let index = self.predicates.len();
        if self.measure.items >= MAX_MANAGER_FILTER_PREDICATES {
            return Err(resource_limit(
                "manager_filter_predicate_limit",
                "The manager filter exceeds the canonical predicate ceiling",
                predicate_collection_path(&self.model),
                u64::try_from(self.measure.items.saturating_add(1)).unwrap_or(u64::MAX),
                u64::try_from(MAX_MANAGER_FILTER_PREDICATES).unwrap_or(u64::MAX),
                false,
            ));
        }
        let (owner, field_id) = match field {
            ProjectedTokenIdentity::Field { owner, field } => (owner, field),
            ProjectedTokenIdentity::Model(_)
            | ProjectedTokenIdentity::Role { .. }
            | ProjectedTokenIdentity::Function(_)
            | _ => {
                return Err(invalid_input(
                    "manager_filter_requires_field_token",
                    "A manager predicate requires one generated field token",
                    indexed_predicate_path(&self.model, index),
                ));
            }
        };
        let path = indexed_field_path(&self.model, index, field_id);
        if owner != &self.model || field_id.owner() != owner {
            return Err(integrity(
                "field_owner_mismatch",
                "The generated field token belongs to a different exact model owner",
                path,
            ));
        }
        if installed
            .projection()
            .projected_token_ordinal(field)
            .is_none()
        {
            return Err(integrity(
                "field_not_projected",
                "The generated field token is absent from the installed projection",
                path,
            ));
        }
        let model = installed
            .projection()
            .models()
            .get(&self.model)
            .expect("the filter model was revalidated");
        let field_projection = model.query_tokens().fields().get(field_id).ok_or_else(|| {
            integrity(
                "field_not_projected",
                "The generated field token is absent from the selected exact model",
                indexed_field_path(&self.model, index, field_id),
            )
        })?;

        if value.semantic_fingerprint() != installed.projection().semantic_fingerprint()
            || value.binding_target() != installed.projection().target()
            || value.projection_fingerprint() != installed.projection().projection_fingerprint()
        {
            return Err(at_path(
                SdkExecutionDiagnostic::generated_token_package_mismatch(),
                indexed_field_path(&self.model, index, field_id),
            ));
        }
        let expected_attribute = TypeId::new(
            TypeKind::Attribute,
            field_projection.id().attribute().label().as_str(),
        )
        .map_err(|_| SdkExecutionDiagnostic::internal_failure())?;
        if value.attribute_type() != &expected_attribute {
            return Err(invalid_input(
                "wrong_scalar_domain",
                "Manager filter literals require the field attribute and the same scalar value type, including numeric types; use the generic Plan builder or raw TypeQL for TypeDB cross-numeric-type semantics",
                indexed_field_path(&self.model, index, field_id),
            ));
        }
        if !comparison.admits(value.value().value_type()) {
            return Err(invalid_input(
                "invalid_operator_for_type",
                "The manager comparison operator is invalid for this scalar domain",
                indexed_field_path(&self.model, index, field_id),
            ));
        }
        installed.validate_canonical_field_value(&self.model, field_id, value.value())?;

        let next_bytes = self
            .measure
            .bytes
            .checked_add(owns_id_bytes(field_id))
            .and_then(|bytes| bytes.checked_add(1))
            .and_then(|bytes| bytes.checked_add(value.resource_measure().bytes()))
            .ok_or_else(|| {
                resource_limit(
                    type_bridge_contract::execution_limits::REQUEST_BYTE_LIMIT,
                    "The manager filter byte counter overflowed",
                    predicate_collection_path(&self.model),
                    u64::MAX,
                    DEFAULT_PROXY_QUERY_BYTES,
                    true,
                )
            })?;
        if u64::try_from(next_bytes).unwrap_or(u64::MAX) > DEFAULT_PROXY_QUERY_BYTES {
            return Err(resource_limit(
                type_bridge_contract::execution_limits::REQUEST_BYTE_LIMIT,
                "The manager filter exceeds the canonical byte ceiling",
                predicate_collection_path(&self.model),
                u64::try_from(next_bytes).unwrap_or(u64::MAX),
                DEFAULT_PROXY_QUERY_BYTES,
                true,
            ));
        }
        let next_attribute_values = self.measure.attribute_values.saturating_add(1);
        if u64::try_from(next_attribute_values).unwrap_or(u64::MAX)
            > DEFAULT_PROXY_QUERY_ATTRIBUTE_VALUES
        {
            return Err(resource_limit(
                "manager_filter_attribute_value_limit",
                "The manager filter exceeds the canonical literal ceiling",
                predicate_collection_path(&self.model),
                u64::try_from(next_attribute_values).unwrap_or(u64::MAX),
                DEFAULT_PROXY_QUERY_ATTRIBUTE_VALUES,
                false,
            ));
        }
        let mut predicates = Vec::new();
        predicates
            .try_reserve_exact(index.saturating_add(1))
            .map_err(|_| {
                resource_exhausted(
                    "manager_filter_allocation_exhausted",
                    "The manager filter could not reserve bounded predicate storage",
                    predicate_collection_path(&self.model),
                )
            })?;
        predicates.extend(self.predicates.iter().cloned());
        predicates.push(ProjectedManagerPredicate::Field(
            ProjectedManagerFieldPredicate {
                field: field_id.clone(),
                comparison,
                value: value.clone(),
            },
        ));
        Ok(Self {
            brand: self.brand.clone(),
            model: self.model.clone(),
            predicates: Arc::from(predicates),
            matches_none: self.matches_none,
            match_mode: self.match_mode,
            measure: ProjectedManagerFilterResourceMeasure {
                items: self.measure.items.saturating_add(1),
                bytes: next_bytes,
                attribute_values: next_attribute_values,
            },
        })
    }

    /// Append one IID while retaining the single-write plan form.
    pub fn try_and_iid(
        &self,
        installed: &InstalledRuntimeProjection,
        iid: &Iid,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        self.try_and_iid_selection(installed, Cow::Borrowed(std::slice::from_ref(iid)), true)
    }

    /// Pure IID selection in authored order, for per-input lifecycle events.
    #[doc(hidden)]
    pub fn exact_iids(&self) -> Option<&[Iid]> {
        match self.predicates.as_ref() {
            [ProjectedManagerPredicate::Iid(iid)] => Some(std::slice::from_ref(iid)),
            [ProjectedManagerPredicate::Iids(iids)] => Some(iids),
            _ => None,
        }
    }

    /// Whether the filter is exactly one authored IID list, including a singleton.
    #[doc(hidden)]
    pub fn is_iid_list(&self) -> bool {
        matches!(
            self.predicates.as_ref(),
            [ProjectedManagerPredicate::Iids(_)]
        )
    }

    /// Append a bounded IID set; an empty set proves that no thing matches.
    /// Pure lists admit the batch input ceiling for ordinal deletes. Read and update
    /// terminals retain the Boolean predicate ceiling when compiling an IID disjunction.
    /// A singleton uses the same native IID predicate as an exact by-IID lookup.
    pub fn try_and_iids(
        &self,
        installed: &InstalledRuntimeProjection,
        iids: &[Iid],
    ) -> Result<Self, SdkExecutionDiagnostic> {
        self.try_and_iid_selection(installed, Cow::Borrowed(iids), false)
    }

    /// Retain a binding-owned list without cloning its validated identifier strings.
    #[doc(hidden)]
    pub fn try_and_owned_iids(
        &self,
        installed: &InstalledRuntimeProjection,
        iids: Vec<Iid>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        self.try_and_iid_selection(installed, Cow::Owned(iids), false)
    }

    fn try_and_iid_selection(
        &self,
        installed: &InstalledRuntimeProjection,
        iids: Cow<'_, [Iid]>,
        single: bool,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        self.validate_for(installed)?;
        let next_items = self.measure.items.saturating_add(iids.len().max(1));
        let pure_list = self.predicates.is_empty() && !single;
        if pure_list {
            crate::ProjectedBatch::validate_binding_row_count(iids.len())?;
        } else if next_items > MAX_MANAGER_FILTER_PREDICATES {
            return Err(self.boolean_predicate_limit(next_items));
        }
        let byte_ceiling = if pure_list {
            DEFAULT_DIRECT_QUERY_BYTES
        } else {
            DEFAULT_PROXY_QUERY_BYTES
        };
        let bytes = iids.iter().fold(self.measure.bytes, |bytes, iid| {
            bytes.saturating_add(iid.as_str().len())
        });
        if bytes as u64 > byte_ceiling {
            return Err(resource_limit(
                type_bridge_contract::execution_limits::REQUEST_BYTE_LIMIT,
                "Request byte limit exceeded",
                predicate_collection_path(&self.model),
                bytes as u64,
                byte_ceiling,
                true,
            ));
        }
        let mut predicates = Vec::new();
        predicates
            .try_reserve_exact(self.predicates.len() + 1)
            .map_err(|_| {
                resource_exhausted(
                    "manager_filter_allocation_exhausted",
                    "The manager filter could not reserve bounded predicate storage",
                    predicate_collection_path(&self.model),
                )
            })?;
        predicates.extend(self.predicates.iter().cloned());
        let matches_none = self.matches_none || iids.is_empty();
        predicates.push(if single {
            ProjectedManagerPredicate::Iid(iids[0].clone())
        } else {
            ProjectedManagerPredicate::Iids(match iids {
                Cow::Borrowed(values) => Arc::from(values),
                Cow::Owned(values) => Arc::from(values),
            })
        });
        Ok(Self {
            brand: self.brand.clone(),
            model: self.model.clone(),
            predicates: Arc::from(predicates),
            matches_none,
            match_mode: self.match_mode,
            measure: ProjectedManagerFilterResourceMeasure {
                items: next_items,
                bytes,
                attribute_values: self.measure.attribute_values,
            },
        })
    }

    /// Whether an authored empty IID set proves that no thing can match.
    #[doc(hidden)]
    pub const fn matches_none(&self) -> bool {
        self.matches_none
    }

    /// Return the exact model selected by this filter.
    #[must_use]
    pub const fn model(&self) -> &TypeId {
        &self.model
    }

    /// Return the authored predicate count.
    #[must_use]
    pub fn len(&self) -> usize {
        self.predicates.len()
    }

    /// Return whether this filter is the empty conjunction.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.predicates.is_empty()
    }

    /// Return the cached exact input-resource measure.
    #[must_use]
    pub const fn resource_measure(&self) -> ProjectedManagerFilterResourceMeasure {
        self.measure
    }

    /// Revalidate this filter against one installed runtime projection.
    pub fn validate_for(
        &self,
        installed: &InstalledRuntimeProjection,
    ) -> Result<(), SdkExecutionDiagnostic> {
        self.brand.validate(installed, type_path(&self.model))?;
        require_manager_model(installed, &self.model)?;
        for (index, predicate) in self.predicates.iter().enumerate() {
            let ProjectedManagerPredicate::Field(predicate) = predicate else {
                continue;
            };
            let identity = ProjectedTokenIdentity::Field {
                owner: self.model.clone(),
                field: predicate.field.clone(),
            };
            if installed
                .projection()
                .projected_token_ordinal(&identity)
                .is_none()
            {
                return Err(integrity(
                    "field_not_projected",
                    "The manager filter contains a field absent from the installed projection",
                    indexed_field_path(&self.model, index, &predicate.field),
                ));
            }
            if predicate.field.owner() != &self.model {
                return Err(integrity(
                    "field_owner_mismatch",
                    "The manager filter contains a field owned by a different exact model",
                    indexed_field_path(&self.model, index, &predicate.field),
                ));
            }
            predicate.value.validate_for(installed)?;
            if !predicate
                .comparison
                .admits(predicate.value.value().value_type())
            {
                return Err(invalid_input(
                    "invalid_operator_for_type",
                    "The manager comparison operator is invalid for this scalar domain",
                    indexed_field_path(&self.model, index, &predicate.field),
                ));
            }
            installed.validate_canonical_field_value(
                &self.model,
                &predicate.field,
                predicate.value.value(),
            )?;
        }
        Ok(())
    }

    /// Reconstruct the strict manager subset from one canonically validated
    /// exact single-model `CountBy` query. Abstract roots use their normalized
    /// subtype-inclusive read scope.
    #[doc(hidden)]
    pub fn try_from_validated_exact_query(
        installed: &InstalledRuntimeProjection,
        validated: &ValidatedMatchRequest,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let request = validated.request();
        let [binding] = request.plan.bindings.as_slice() else {
            return Err(manager_query_shape_invalid());
        };
        let MatchOperation::CountBy { root } = request.operation else {
            return Err(manager_query_shape_invalid());
        };
        if root != binding.id || !request.plan.allowed_cross_joins.is_empty() {
            return Err(manager_query_shape_invalid());
        }
        let model = descriptor_type_id(&binding.descriptor, binding.thing_kind)
            .ok_or_else(manager_query_shape_invalid)?;
        let mut filter = Self::try_new(installed, model.clone())?;
        if binding.match_mode != filter.match_mode {
            return Err(manager_query_shape_invalid());
        }
        if let Some(expression) = request.plan.predicate.as_ref() {
            append_validated_manager_expression(
                installed,
                &model,
                &binding.descriptor,
                root,
                expression,
                &mut filter,
            )?;
        }
        Ok(filter)
    }

    fn require_first_identity(
        &self,
        installed: &InstalledRuntimeProjection,
    ) -> Result<(), SdkExecutionDiagnostic> {
        if self.predicates.iter().any(|predicate| match predicate {
            ProjectedManagerPredicate::Iid(_) => true,
            ProjectedManagerPredicate::Iids(iids) => iids.len() == 1,
            _ => false,
        }) {
            return Ok(());
        }
        let model = installed
            .projection()
            .models()
            .get(&self.model)
            .expect("the filter model was validated");
        let keys = model.reference_read().key_fields();
        if keys.is_empty() {
            return Err(invalid_input(
                "manager_first_requires_identity",
                "Manager first requires equality evidence for every reference-key field",
                type_path(&self.model),
            ));
        }
        for key in keys {
            let mut selected: Option<(&CanonicalValue, usize)> = None;
            for (index, predicate) in self.predicates.iter().enumerate() {
                let ProjectedManagerPredicate::Field(predicate) = predicate else {
                    continue;
                };
                if &predicate.field != key || predicate.comparison != ProjectedManagerComparison::Eq
                {
                    continue;
                }
                if let Some((value, _)) = selected {
                    if !manager_values_semantically_equal(value, predicate.value.value()) {
                        return Err(invalid_input(
                            "manager_first_requires_identity",
                            "Manager first has conflicting equality values for one reference key",
                            indexed_field_path(&self.model, index, key),
                        ));
                    }
                } else {
                    selected = Some((predicate.value.value(), index));
                }
            }
            if selected.is_none() {
                return Err(invalid_input(
                    "manager_first_requires_identity",
                    "Manager first is missing equality evidence for one reference key",
                    vec![
                        SdkDiagnosticPathSegment::Type(self.model.clone()),
                        SdkDiagnosticPathSegment::Field(key.clone()),
                    ],
                ));
            }
        }
        Ok(())
    }

    fn boolean_predicate_limit(&self, items: usize) -> SdkExecutionDiagnostic {
        resource_limit(
            "manager_filter_predicate_limit",
            "The IID filter exceeds the canonical predicate ceiling",
            predicate_collection_path(&self.model),
            items as u64,
            MAX_MANAGER_FILTER_PREDICATES as u64,
            false,
        )
    }

    fn require_boolean_predicates(&self) -> Result<(), SdkExecutionDiagnostic> {
        if self.measure.items > MAX_MANAGER_FILTER_PREDICATES {
            return Err(self.boolean_predicate_limit(self.measure.items));
        }
        Ok(())
    }

    fn check_terminal_resources(
        &self,
        limits: QueryExecutionResourceLimits,
    ) -> Result<(), SdkExecutionDiagnostic> {
        let limits = limits.effective();
        let items = u64::try_from(self.measure.items).unwrap_or(u64::MAX);
        if items > limits.items {
            return Err(resource_limit(
                "manager_filter_predicate_limit",
                "The manager filter exceeds the captured item ceiling",
                predicate_collection_path(&self.model),
                items,
                limits.items,
                false,
            ));
        }
        let bytes = u64::try_from(self.measure.bytes).unwrap_or(u64::MAX);
        if bytes > limits.bytes {
            return Err(resource_limit(
                type_bridge_contract::execution_limits::REQUEST_BYTE_LIMIT,
                "The manager filter exceeds the captured byte ceiling",
                predicate_collection_path(&self.model),
                bytes,
                limits.bytes,
                true,
            ));
        }
        let values = u64::try_from(self.measure.attribute_values).unwrap_or(u64::MAX);
        if values > limits.attribute_values {
            return Err(resource_limit(
                "manager_filter_attribute_value_limit",
                "The manager filter exceeds the captured attribute-value ceiling",
                predicate_collection_path(&self.model),
                values,
                limits.attribute_values,
                false,
            ));
        }
        Ok(())
    }
}

fn append_validated_manager_expression(
    installed: &InstalledRuntimeProjection,
    model: &TypeId,
    binding_descriptor: &DescriptorId,
    root: BindingId,
    expression: &MatchExpr,
    filter: &mut ProjectedManagerFilter,
) -> Result<(), SdkExecutionDiagnostic> {
    match expression {
        MatchExpr::And { expressions } => {
            for expression in expressions {
                append_validated_manager_expression(
                    installed,
                    model,
                    binding_descriptor,
                    root,
                    expression,
                    filter,
                )?;
            }
            Ok(())
        }
        MatchExpr::Or { expressions } => {
            let iids = expressions
                .iter()
                .map(|expression| match expression {
                    MatchExpr::BindingIid { binding, iid } if *binding == root => {
                        Iid::new(iid.clone()).map_err(|_| manager_query_shape_invalid())
                    }
                    _ => Err(manager_query_shape_invalid()),
                })
                .collect::<Result<Vec<_>, _>>()?;
            *filter = filter.try_and_iids(installed, &iids)?;
            Ok(())
        }
        MatchExpr::BindingIid { binding, iid } if *binding == root => {
            let iid = Iid::new(iid.clone()).map_err(|_| manager_query_shape_invalid())?;
            *filter = filter.try_and_iid(installed, &iid)?;
            Ok(())
        }
        MatchExpr::FieldValue {
            field,
            operator,
            value,
        } => {
            if field.binding != root || &field.field.owner != binding_descriptor {
                return Err(manager_query_shape_invalid());
            }
            let model_projection = installed
                .projection()
                .models()
                .get(model)
                .ok_or_else(manager_query_shape_invalid)?;
            let field_projection = model_projection
                .query_tokens()
                .fields()
                .values()
                .find(|candidate| candidate.target_name().as_str() == field.field.name)
                .ok_or_else(manager_query_shape_invalid)?;
            let comparison =
                comparison_from_match(*operator).ok_or_else(manager_query_shape_invalid)?;
            let attribute_type = TypeId::new(
                TypeKind::Attribute,
                field_projection.id().attribute().label().as_str(),
            )
            .map_err(|_| SdkExecutionDiagnostic::internal_failure())?;
            let projected = ProjectedAttributeValue::try_from_attribute_value(
                installed,
                attribute_type,
                value,
            )?;
            *filter = filter.try_and(
                installed,
                &ProjectedTokenIdentity::Field {
                    owner: model.clone(),
                    field: field_projection.id().clone(),
                },
                comparison,
                &projected,
            )?;
            Ok(())
        }
        _ => Err(manager_query_shape_invalid()),
    }
}

/// One manager-terminal policy captured before semantic terminal construction.
#[doc(hidden)]
pub struct ProjectedManagerFilterInvocationControl {
    limits: QueryExecutionResourceLimits,
    deadline: QueryExecutionDeadline,
    cancellation: AnswerCancellation,
}

impl ProjectedManagerFilterInvocationControl {
    /// Capture effective limits, one absolute deadline, and cancellation owner.
    #[must_use]
    pub fn capture(limits: QueryExecutionResourceLimits, cancellation: AnswerCancellation) -> Self {
        let limits = limits.effective();
        Self {
            limits,
            deadline: QueryExecutionDeadline::for_limits(limits),
            cancellation,
        }
    }

    /// Preserve an absolute deadline captured by an enclosing binding
    /// terminal while clamping its effective common resource policy.
    #[doc(hidden)]
    #[must_use]
    pub fn from_parts(
        limits: QueryExecutionResourceLimits,
        deadline: QueryExecutionDeadline,
        cancellation: AnswerCancellation,
    ) -> Self {
        Self {
            limits: limits.effective(),
            deadline,
            cancellation,
        }
    }

    /// Recheck cancellation and deadline at one exact model path.
    pub fn checkpoint(&self, model: &TypeId) -> Result<(), SdkExecutionDiagnostic> {
        self.deadline
            .check(&self.cancellation)
            .map_err(|diagnostic| at_path(diagnostic, type_path(model)))
    }

    /// Tighten resources and the absolute deadline by a connection ceiling,
    /// as [`crate::QueryTarget::budget`] does for every other terminal.
    fn constrained_by(mut self, ceiling: Option<QueryExecutionResourceLimits>) -> Self {
        if let Some(ceiling) = ceiling {
            self.limits = self.limits.constrained_by(ceiling);
            self.deadline = self
                .deadline
                .earliest(QueryExecutionDeadline::for_limits(ceiling));
        }
        self
    }
}

/// The generated-manager read terminal to inspect without provider IO.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProjectedManagerReadTerminal {
    /// Fetch every admitted match within the captured item ceiling.
    All,
    /// Fetch one identity-proven match, retaining the IID lookup fast path.
    First,
    /// Count distinct matching roots.
    Count,
    /// Test whether a matching root exists.
    Exists,
}

struct CompatibilityRead {
    mode: MatchMode,
    terminal: crate::plan_builders::manager::ReadTerminal,
    limit: Option<u64>,
}

enum PreparedFilterRead {
    Iid(Iid),
    Match {
        registry: Arc<crate::_registry::DescriptorRegistry>,
        request: Box<ValidatedMatchRequest>,
    },
}

/// Binding-neutral executor for exact generated-manager filters.
pub struct ProjectedManagerFilterExecutor<'projection> {
    installed: &'projection InstalledRuntimeProjection,
}

impl<'projection> ProjectedManagerFilterExecutor<'projection> {
    /// Create an executor over one verified installed runtime projection.
    #[must_use]
    pub const fn new(installed: &'projection InstalledRuntimeProjection) -> Self {
        Self { installed }
    }

    fn prepare_filter_read(
        &self,
        target: crate::QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        terminal: ProjectedManagerReadTerminal,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<
        (
            ProjectedManagerFilterInvocationControl,
            Option<PreparedFilterRead>,
        ),
        crate::QueryTargetError,
    > {
        let lowered = match terminal {
            ProjectedManagerReadTerminal::All => {
                ManagerTerminal::all(&control, target.manager_item_limit())
            }
            ProjectedManagerReadTerminal::First => ManagerTerminal::first(),
            ProjectedManagerReadTerminal::Count => ManagerTerminal::Count,
            ProjectedManagerReadTerminal::Exists => ManagerTerminal::Exists,
        };
        let control = control.constrained_by(target.answer_limits());
        self.preflight(
            filter,
            &control,
            terminal == ProjectedManagerReadTerminal::First,
        )?;
        target.require_manager_read_target()?;
        filter.require_boolean_predicates()?;
        if filter.matches_none {
            return Ok((control, None));
        }
        if terminal == ProjectedManagerReadTerminal::First
            && let [ProjectedManagerPredicate::Iid(iid)] = filter.predicates.as_ref()
        {
            return Ok((control, Some(PreparedFilterRead::Iid(iid.clone()))));
        }
        let (registry, request) = self.build_request(filter, lowered)?;
        Ok((
            control,
            Some(PreparedFilterRead::Match {
                registry,
                request: Box::new(request),
            }),
        ))
    }

    /// Inspect the complete terminal program using already captured target policy.
    /// Does not open a transaction or fetch proxy capabilities.
    pub fn explain_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        terminal: ProjectedManagerReadTerminal,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<crate::execution_program::ExecutionProgramExplanation, crate::QueryTargetError>
    {
        use crate::execution_program::ExecutionProgramExplanation;
        let (control, prepared) = self.prepare_filter_read(target, filter, terminal, control)?;
        let limits = target.captured_manager_query_limits();
        let diagnostic = |error| {
            crate::QueryTargetError::Direct(crate::plan_builders::manager::diagnostic(error))
        };
        let (registry, request) = match prepared {
            None => {
                return ExecutionProgramExplanation::from_steps(vec![])
                    .map(|program| limits.annotate(program))
                    .map_err(diagnostic);
            }
            Some(PreparedFilterRead::Iid(iid)) => {
                let control = self.prepare_compatibility_input(target, filter.model(), control)?;
                let expressions = [crate::_dynamic::DynamicExpr::Iid {
                    iid: iid.as_str().to_owned(),
                }];
                let (registry, mut program) = self.prepare_compatibility_program(
                    filter.model(),
                    &expressions,
                    CompatibilityRead {
                        mode: filter.match_mode,
                        terminal: crate::plan_builders::manager::ReadTerminal::Fetch,
                        limit: None,
                    },
                    limits.as_ref(),
                )?;
                program.prepare_hydration(
                    &registry,
                    limits.supports_hydration,
                    control.limits.bytes,
                )?;
                let explanation = program
                    .execution_program()
                    .explain_for(target.captured_compatibility_read_plan_inspector()?)
                    .map(|program| limits.annotate(program))
                    .map_err(diagnostic)?;
                return target.explain_manager_read_statements(
                    &program,
                    control.limits,
                    explanation,
                );
            }
            Some(PreparedFilterRead::Match { registry, request }) => (registry, *request),
        };
        target.explain_manager_match(&registry, &request, control.limits)
    }

    /// Inspect keyword-based manager terminals, retaining their existing read builder.
    /// Mode and expressions also cover subtype associations and IID lookup reads.
    pub fn explain_compatibility_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        model: &TypeId,
        expressions: &[crate::_dynamic::DynamicExpr],
        mode: MatchMode,
        terminal: ProjectedManagerReadTerminal,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<crate::execution_program::ExecutionProgramExplanation, crate::QueryTargetError>
    {
        let control = self.prepare_compatibility_input(target, model, control)?;
        let limits = target.captured_manager_query_limits();
        let (kind, limit) = match terminal {
            ProjectedManagerReadTerminal::All => {
                (crate::plan_builders::manager::ReadTerminal::Fetch, None)
            }
            ProjectedManagerReadTerminal::First => {
                (crate::plan_builders::manager::ReadTerminal::Fetch, Some(1))
            }
            ProjectedManagerReadTerminal::Count => {
                (crate::plan_builders::manager::ReadTerminal::Count, None)
            }
            ProjectedManagerReadTerminal::Exists => {
                (crate::plan_builders::manager::ReadTerminal::Exists, None)
            }
        };
        let (registry, mut program) = self.prepare_compatibility_program(
            model,
            expressions,
            CompatibilityRead {
                mode,
                terminal: kind,
                limit,
            },
            limits.as_ref(),
        )?;
        program.prepare_hydration(&registry, limits.supports_hydration, control.limits.bytes)?;
        let explanation = program
            .execution_program()
            .explain_for(target.captured_compatibility_read_plan_inspector()?)
            .map(|program| limits.annotate(program))
            .map_err(|error| {
                crate::QueryTargetError::Direct(crate::plan_builders::manager::diagnostic(error))
            })?;
        target.explain_manager_read_statements(&program, control.limits, explanation)
    }

    /// Preserve keyword-filter selection while using the native plan and hydration owners.
    #[doc(hidden)]
    pub async fn compatibility_all_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        model: &TypeId,
        expressions: &[crate::_dynamic::DynamicExpr],
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<Vec<Arc<ProjectedThing>>, crate::QueryTargetError> {
        self.compatibility_fetch_on_target(
            target,
            model,
            expressions,
            MatchMode::Exact,
            None,
            control,
        )
        .await
    }

    /// Return the released arbitrary first match without an identity-only precondition.
    #[doc(hidden)]
    pub async fn compatibility_first_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        model: &TypeId,
        expressions: &[crate::_dynamic::DynamicExpr],
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<Option<Arc<ProjectedThing>>, crate::QueryTargetError> {
        let values = self
            .compatibility_fetch_on_target(
                target,
                model,
                expressions,
                MatchMode::Exact,
                Some(1),
                control,
            )
            .await?;
        Ok(values.into_iter().next())
    }

    /// Read a generated subtype association through the common native materializer.
    #[doc(hidden)]
    pub async fn all_including_subtypes_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        model: &TypeId,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<Vec<Arc<ProjectedThing>>, crate::QueryTargetError> {
        self.compatibility_fetch_on_target(target, model, &[], MatchMode::Subtypes, None, control)
            .await
    }

    /// Read one IID across a generated subtype association, retaining its concrete model.
    #[doc(hidden)]
    pub async fn get_by_iid_including_subtypes_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        model: &TypeId,
        iid: &str,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<Option<Arc<ProjectedThing>>, crate::QueryTargetError> {
        crate::projected_crud::validate_iid(model, iid)?;
        let expressions = [crate::_dynamic::DynamicExpr::Iid {
            iid: iid.to_owned(),
        }];
        let mut values = self
            .compatibility_fetch_on_target(
                target,
                model,
                &expressions,
                MatchMode::Subtypes,
                None,
                control,
            )
            .await?;
        if values.len() > 1 {
            return Err(integrity(
                "manager_iid_cardinality_invalid",
                "A manager IID lookup returned multiple roots",
                type_path(model),
            )
            .into());
        }
        if let Some(value) = values.last() {
            crate::projected_crud::validate_returned_iid(value.iid(), iid, model)?;
        }
        Ok(values.pop())
    }

    /// Count a generated subtype association using the common scalar answer owner.
    #[doc(hidden)]
    pub async fn count_including_subtypes_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        model: &TypeId,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<u64, crate::QueryTargetError> {
        let (program, answer) = self
            .compatibility_scalar_on_target(
                target,
                model,
                &[],
                crate::plan_builders::manager::ReadTerminal::Count,
                MatchMode::Subtypes,
                control,
            )
            .await?;
        self.compatibility_count_answer(model, &program, answer)
    }

    /// Count exact keyword-filter matches through the common plan target.
    #[doc(hidden)]
    pub async fn compatibility_count_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        model: &TypeId,
        expressions: &[crate::_dynamic::DynamicExpr],
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<u64, crate::QueryTargetError> {
        let (program, answer) = self
            .compatibility_scalar_on_target(
                target,
                model,
                expressions,
                crate::plan_builders::manager::ReadTerminal::Count,
                MatchMode::Exact,
                control,
            )
            .await?;
        self.compatibility_count_answer(model, &program, answer)
    }

    fn compatibility_count_answer(
        &self,
        model: &TypeId,
        program: &crate::plan_builders::manager::ManagerRead,
        answer: crate::query_plan_exec::PlanAnswer,
    ) -> Result<u64, crate::QueryTargetError> {
        let type_bridge_contract::query_remote::StagedAnswer::Rows { rows } =
            answer.to_staged(&program.plans()[0]).map_err(|error| {
                crate::QueryTargetError::Direct(crate::plan_builders::manager::diagnostic(error))
            })?
        else {
            return Err(SdkExecutionDiagnostic::internal_failure().into());
        };
        let invalid_count = || {
            integrity(
                "provider_count_cardinality_invalid",
                "The provider count query did not return one nonnegative integer",
                type_path(model),
            )
        };
        match rows.as_slice() {
            [row] => match row.as_slice() {
                [
                    type_bridge_contract::query_remote::RemoteValue::Value {
                        value: CanonicalValue::Long(count),
                    },
                ] => u64::try_from(*count).map_err(|_| invalid_count().into()),
                _ => Err(invalid_count().into()),
            },
            _ => Err(invalid_count().into()),
        }
    }

    /// Test exact keyword-filter existence through the common plan target.
    #[doc(hidden)]
    pub async fn compatibility_exists_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        model: &TypeId,
        expressions: &[crate::_dynamic::DynamicExpr],
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<bool, crate::QueryTargetError> {
        let (_, answer) = self
            .compatibility_scalar_on_target(
                target,
                model,
                expressions,
                crate::plan_builders::manager::ReadTerminal::Exists,
                MatchMode::Exact,
                control,
            )
            .await?;
        match answer {
            crate::query_plan_exec::PlanAnswer::Exists(value) => Ok(value),
            _ => Err(SdkExecutionDiagnostic::internal_failure().into()),
        }
    }

    fn prepare_compatibility_input(
        &self,
        target: crate::QueryTarget<'_>,
        model: &TypeId,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<ProjectedManagerFilterInvocationControl, crate::QueryTargetError> {
        let control = control.constrained_by(target.answer_limits());
        self.compatibility_preflight(model, &control)?;
        Ok(control)
    }

    fn prepare_compatibility_program(
        &self,
        model: &TypeId,
        expressions: &[crate::_dynamic::DynamicExpr],
        read: CompatibilityRead,
        limits: Option<&Arc<type_bridge_contract::limits::QueryLimits>>,
    ) -> Result<
        (
            Arc<crate::_registry::DescriptorRegistry>,
            crate::plan_builders::manager::ManagerRead,
        ),
        crate::QueryTargetError,
    > {
        let CompatibilityRead {
            mode,
            terminal,
            limit,
        } = read;
        let prepared = if matches!(terminal, crate::plan_builders::manager::ReadTerminal::Fetch) {
            self.build_compatibility_fetch(model, expressions, mode, limit, limits)?
        } else {
            self.build_compatibility_scalar(model, expressions, terminal, mode, limits)?
        };
        Ok(prepared)
    }

    fn compatibility_preflight(
        &self,
        model: &TypeId,
        control: &ProjectedManagerFilterInvocationControl,
    ) -> Result<(), SdkExecutionDiagnostic> {
        require_manager_model(self.installed, model)?;
        let bytes = type_id_bytes(model) as u64;
        if bytes > control.limits.bytes {
            return Err(resource_limit(
                type_bridge_contract::execution_limits::REQUEST_BYTE_LIMIT,
                "The manager filter exceeds the captured byte ceiling",
                predicate_collection_path(model),
                bytes,
                control.limits.bytes,
                true,
            ));
        }
        control.checkpoint(model)
    }

    fn build_compatibility_scalar(
        &self,
        model: &TypeId,
        expressions: &[crate::_dynamic::DynamicExpr],
        terminal: crate::plan_builders::manager::ReadTerminal,
        mode: MatchMode,
        limits: Option<&Arc<type_bridge_contract::limits::QueryLimits>>,
    ) -> Result<
        (
            Arc<crate::_registry::DescriptorRegistry>,
            crate::plan_builders::manager::ManagerRead,
        ),
        crate::QueryTargetError,
    > {
        let mode = manager_read_mode(self.installed, model, mode);
        let registry = self
            .installed
            .manager_registry()
            .map_err(crate::QueryTargetError::Direct)?;
        let plans = crate::plan_builders::manager::ManagerPlans::new(Arc::clone(&registry))
            .with_query_limits(limits);
        let program = plans.read(
            model.label().as_str(),
            mode == MatchMode::Exact,
            expressions,
            &[],
            None,
            None,
            &[],
            terminal,
        )?;
        Ok((registry, program))
    }

    async fn compatibility_scalar_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        model: &TypeId,
        expressions: &[crate::_dynamic::DynamicExpr],
        terminal: crate::plan_builders::manager::ReadTerminal,
        mode: MatchMode,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<
        (
            crate::plan_builders::manager::ManagerRead,
            crate::query_plan_exec::PlanAnswer,
        ),
        crate::QueryTargetError,
    > {
        let control = self.prepare_compatibility_input(target, model, control)?;

        let limits = target
            .manager_query_limits(control.deadline, &control.cancellation)
            .await?;
        let (_, program) = self.prepare_compatibility_program(
            model,
            expressions,
            CompatibilityRead {
                mode,
                terminal,
                limit: None,
            },
            limits.as_ref(),
        )?;
        let mut answers = target
            .execute_manager_read(
                &program,
                control.limits,
                &control.cancellation,
                control.deadline,
            )
            .await?;
        if answers.len() != 1 {
            return Err(SdkExecutionDiagnostic::internal_failure().into());
        }
        Ok((program, answers.pop().expect("one scalar plan answer")))
    }

    fn build_compatibility_fetch(
        &self,
        model: &TypeId,
        expressions: &[crate::_dynamic::DynamicExpr],
        mode: MatchMode,
        limit: Option<u64>,
        limits: Option<&Arc<type_bridge_contract::limits::QueryLimits>>,
    ) -> Result<
        (
            Arc<crate::_registry::DescriptorRegistry>,
            crate::plan_builders::manager::ManagerRead,
        ),
        crate::QueryTargetError,
    > {
        let mode = manager_read_mode(self.installed, model, mode);
        let registry = self
            .installed
            .manager_registry()
            .map_err(crate::QueryTargetError::Direct)?;
        let plans = crate::plan_builders::manager::ManagerPlans::new(Arc::clone(&registry))
            .with_query_limits(limits);
        let program = plans.read(
            model.label().as_str(),
            mode == MatchMode::Exact,
            expressions,
            &[],
            limit,
            None,
            &[],
            crate::plan_builders::manager::ReadTerminal::Fetch,
        )?;
        Ok((registry, program))
    }

    async fn compatibility_fetch_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        model: &TypeId,
        expressions: &[crate::_dynamic::DynamicExpr],
        mode: MatchMode,
        limit: Option<u64>,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<Vec<Arc<ProjectedThing>>, crate::QueryTargetError> {
        let control = self.prepare_compatibility_input(target, model, control)?;

        let mode = manager_read_mode(self.installed, model, mode);
        let limits = target
            .manager_query_limits(control.deadline, &control.cancellation)
            .await?;
        let (registry, mut program) = self.prepare_compatibility_program(
            model,
            expressions,
            CompatibilityRead {
                mode,
                terminal: crate::plan_builders::manager::ReadTerminal::Fetch,
                limit,
            },
            limits.as_ref(),
        )?;
        program.prepare_hydration(
            &registry,
            target.captured_manager_query_limits().supports_hydration,
            control.limits.bytes,
        )?;
        let answers = target
            .execute_manager_read(
                &program,
                control.limits,
                &control.cancellation,
                control.deadline,
            )
            .await?;
        let crate::plan_builders::manager::ManagerRead::Fetch(stack) = program else {
            return Err(SdkExecutionDiagnostic::internal_failure().into());
        };
        let proof = stack
            .resolve(&registry, &answers, stack.execution_limits(control.limits))
            .map_err(|error| reply_error(lower_match_error(&error)))?;
        let roots = collect_manager_roots(proof.request(), proof.result()).map_err(reply_error)?;
        match mode {
            MatchMode::Exact => materialize_projected_manager_things_with_budget(
                self.installed,
                &registry,
                ProjectedQueryOrigin::for_manager_target(&target)?,
                model,
                &roots,
                control.limits.projected(),
                &control.cancellation,
                Some(control.deadline),
            ),
            MatchMode::Subtypes => {
                crate::projected_query::materialize_projected_manager_subtypes_with_budget(
                    self.installed,
                    &registry,
                    ProjectedQueryOrigin::for_manager_target(&target)?,
                    model,
                    &roots,
                    control.limits.projected(),
                    &control.cancellation,
                    Some(control.deadline),
                )
            }
        }
        .map_err(reply_error)
    }

    /// Return all distinct exact-model matches in an owned read transaction.
    pub async fn all(
        &self,
        database: &Database,
        filter: &ProjectedManagerFilter,
        limits: QueryExecutionResourceLimits,
        cancellation: AnswerCancellation,
    ) -> Result<Vec<Arc<ProjectedThing>>, SdkExecutionDiagnostic> {
        self.all_with_control(
            database,
            filter,
            ProjectedManagerFilterInvocationControl::capture(limits, cancellation),
        )
        .await
    }

    /// Return all matches using one pre-captured terminal policy.
    #[doc(hidden)]
    pub async fn all_with_control(
        &self,
        database: &Database,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<Vec<Arc<ProjectedThing>>, SdkExecutionDiagnostic> {
        self.all_on_target(crate::QueryTarget::Database(database), filter, control)
            .await
            .map_err(|error| lower_target_error(error, None))
    }

    /// Run this terminal on the connection's direct, borrowed or proxy target.
    #[doc(hidden)]
    pub async fn all_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<Vec<Arc<ProjectedThing>>, crate::QueryTargetError> {
        let (control, prepared) =
            self.prepare_filter_read(target, filter, ProjectedManagerReadTerminal::All, control)?;
        let (registry, request) = match prepared {
            None => return Ok(Vec::new()),
            Some(PreparedFilterRead::Match { registry, request }) => (registry, *request),
            Some(PreparedFilterRead::Iid(_)) => unreachable!("IID fast path belongs to first"),
        };
        let (request, result) = target
            .execute_manager_match(
                &registry,
                request,
                control.limits,
                &control.cancellation,
                control.deadline,
            )
            .await?;
        let roots = manager_roots(&registry, &request, &result).map_err(reply_error)?;
        self.materialize_roots(
            &registry,
            ProjectedQueryOrigin::for_manager_target(&target).map_err(reply_error)?,
            filter,
            &roots,
            &control,
        )
        .map_err(reply_error)
    }

    /// Return all matches without consuming one caller-owned read transaction.
    pub async fn all_in_read_transaction(
        &self,
        transaction: &TransactionContext,
        filter: &ProjectedManagerFilter,
        limits: QueryExecutionResourceLimits,
        cancellation: AnswerCancellation,
    ) -> Result<Vec<Arc<ProjectedThing>>, SdkExecutionDiagnostic> {
        self.all_in_read_transaction_with_control(
            transaction,
            filter,
            ProjectedManagerFilterInvocationControl::capture(limits, cancellation),
        )
        .await
    }

    /// Borrowed counterpart of [`Self::all_with_control`].
    #[doc(hidden)]
    pub async fn all_in_read_transaction_with_control(
        &self,
        transaction: &TransactionContext,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<Vec<Arc<ProjectedThing>>, SdkExecutionDiagnostic> {
        self.all_on_target(
            crate::QueryTarget::Transaction(transaction),
            filter,
            control,
        )
        .await
        .map_err(|error| lower_target_error(error, None))
    }

    /// Return the optional identity-proven first match in an owned read transaction.
    pub async fn first(
        &self,
        database: &Database,
        filter: &ProjectedManagerFilter,
        limits: QueryExecutionResourceLimits,
        cancellation: AnswerCancellation,
    ) -> Result<Option<Arc<ProjectedThing>>, SdkExecutionDiagnostic> {
        self.first_with_control(
            database,
            filter,
            ProjectedManagerFilterInvocationControl::capture(limits, cancellation),
        )
        .await
    }

    /// Return first using one pre-captured terminal policy.
    #[doc(hidden)]
    pub async fn first_with_control(
        &self,
        database: &Database,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<Option<Arc<ProjectedThing>>, SdkExecutionDiagnostic> {
        self.first_on_target(crate::QueryTarget::Database(database), filter, control)
            .await
            .map_err(|error| lower_target_error(error, Some(filter.model())))
    }

    /// Run this terminal on the connection's direct, borrowed or proxy target.
    #[doc(hidden)]
    pub async fn first_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<Option<Arc<ProjectedThing>>, crate::QueryTargetError> {
        let (control, prepared) =
            self.prepare_filter_read(target, filter, ProjectedManagerReadTerminal::First, control)?;
        let (registry, request) = match prepared {
            None => return Ok(None),
            Some(PreparedFilterRead::Iid(iid)) => {
                let expressions = [crate::_dynamic::DynamicExpr::Iid {
                    iid: iid.as_str().to_owned(),
                }];
                let mut values = self
                    .compatibility_fetch_on_target(
                        target,
                        filter.model(),
                        &expressions,
                        filter.match_mode,
                        None,
                        control,
                    )
                    .await?;
                if values.len() > 1 {
                    return Err(integrity(
                        "manager_iid_cardinality_invalid",
                        "A manager IID lookup returned multiple roots",
                        type_path(filter.model()),
                    )
                    .into());
                }
                return Ok(values.pop());
            }
            Some(PreparedFilterRead::Match { registry, request }) => (registry, *request),
        };
        let (request, result) = target
            .execute_manager_match(
                &registry,
                request,
                control.limits,
                &control.cancellation,
                control.deadline,
            )
            .await
            .map_err(|error| match error {
                crate::QueryTargetError::Callback(_) => error,
                error => reply_error(lower_target_error(error, Some(filter.model()))),
            })?;
        let roots = manager_roots(&registry, &request, &result).map_err(reply_error)?;
        let mut projected = self
            .materialize_roots(
                &registry,
                ProjectedQueryOrigin::for_manager_target(&target).map_err(reply_error)?,
                filter,
                &roots,
                &control,
            )
            .map_err(reply_error)?;
        Ok(projected.pop())
    }

    /// Return first without consuming one caller-owned read transaction.
    pub async fn first_in_read_transaction(
        &self,
        transaction: &TransactionContext,
        filter: &ProjectedManagerFilter,
        limits: QueryExecutionResourceLimits,
        cancellation: AnswerCancellation,
    ) -> Result<Option<Arc<ProjectedThing>>, SdkExecutionDiagnostic> {
        self.first_in_read_transaction_with_control(
            transaction,
            filter,
            ProjectedManagerFilterInvocationControl::capture(limits, cancellation),
        )
        .await
    }

    /// Borrowed counterpart of [`Self::first_with_control`].
    #[doc(hidden)]
    pub async fn first_in_read_transaction_with_control(
        &self,
        transaction: &TransactionContext,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<Option<Arc<ProjectedThing>>, SdkExecutionDiagnostic> {
        self.first_on_target(
            crate::QueryTarget::Transaction(transaction),
            filter,
            control,
        )
        .await
        .map_err(|error| lower_target_error(error, Some(filter.model())))
    }

    /// Count all distinct exact-model matches in an owned read transaction.
    pub async fn count(
        &self,
        database: &Database,
        filter: &ProjectedManagerFilter,
        limits: QueryExecutionResourceLimits,
        cancellation: AnswerCancellation,
    ) -> Result<u64, SdkExecutionDiagnostic> {
        self.count_with_control(
            database,
            filter,
            ProjectedManagerFilterInvocationControl::capture(limits, cancellation),
        )
        .await
    }

    /// Count using one pre-captured terminal policy.
    #[doc(hidden)]
    pub async fn count_with_control(
        &self,
        database: &Database,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<u64, SdkExecutionDiagnostic> {
        self.count_on_target(crate::QueryTarget::Database(database), filter, control)
            .await
            .map_err(|error| lower_target_error(error, None))
    }

    /// Run this terminal on the connection's direct, borrowed or proxy target.
    #[doc(hidden)]
    pub async fn count_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<u64, crate::QueryTargetError> {
        let (control, prepared) =
            self.prepare_filter_read(target, filter, ProjectedManagerReadTerminal::Count, control)?;
        let (registry, request) = match prepared {
            None => return Ok(0),
            Some(PreparedFilterRead::Match { registry, request }) => (registry, *request),
            Some(PreparedFilterRead::Iid(_)) => unreachable!("IID fast path belongs to first"),
        };
        let (request, result) = target
            .execute_manager_match(
                &registry,
                request,
                control.limits,
                &control.cancellation,
                control.deadline,
            )
            .await?;
        let canonical = result.for_request(&request).map_err(|error| {
            crate::QueryTargetError::Reply(crate::RemoteModelQueryError::Match(error))
        })?;
        let crate::match_request::MatchResult::Count { value, .. } = canonical else {
            return Err(reply_error(SdkExecutionDiagnostic::internal_failure()));
        };
        Ok(*value)
    }

    /// Count without consuming one caller-owned read transaction.
    pub async fn count_in_read_transaction(
        &self,
        transaction: &TransactionContext,
        filter: &ProjectedManagerFilter,
        limits: QueryExecutionResourceLimits,
        cancellation: AnswerCancellation,
    ) -> Result<u64, SdkExecutionDiagnostic> {
        self.count_in_read_transaction_with_control(
            transaction,
            filter,
            ProjectedManagerFilterInvocationControl::capture(limits, cancellation),
        )
        .await
    }

    /// Borrowed counterpart of [`Self::count_with_control`].
    #[doc(hidden)]
    pub async fn count_in_read_transaction_with_control(
        &self,
        transaction: &TransactionContext,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<u64, SdkExecutionDiagnostic> {
        self.count_on_target(
            crate::QueryTarget::Transaction(transaction),
            filter,
            control,
        )
        .await
        .map_err(|error| lower_target_error(error, None))
    }

    /// Test whether any exact-model match exists in an owned read transaction.
    pub async fn exists(
        &self,
        database: &Database,
        filter: &ProjectedManagerFilter,
        limits: QueryExecutionResourceLimits,
        cancellation: AnswerCancellation,
    ) -> Result<bool, SdkExecutionDiagnostic> {
        self.exists_with_control(
            database,
            filter,
            ProjectedManagerFilterInvocationControl::capture(limits, cancellation),
        )
        .await
    }

    /// Test existence using one pre-captured terminal policy.
    #[doc(hidden)]
    pub async fn exists_with_control(
        &self,
        database: &Database,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<bool, SdkExecutionDiagnostic> {
        self.exists_on_target(crate::QueryTarget::Database(database), filter, control)
            .await
            .map_err(|error| lower_target_error(error, None))
    }

    /// Run this terminal on the connection's direct, borrowed or proxy target.
    #[doc(hidden)]
    pub async fn exists_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<bool, crate::QueryTargetError> {
        let (control, prepared) = self.prepare_filter_read(
            target,
            filter,
            ProjectedManagerReadTerminal::Exists,
            control,
        )?;
        let (registry, request) = match prepared {
            None => return Ok(false),
            Some(PreparedFilterRead::Match { registry, request }) => (registry, *request),
            Some(PreparedFilterRead::Iid(_)) => unreachable!("IID fast path belongs to first"),
        };
        let (request, result) = target
            .execute_manager_match(
                &registry,
                request,
                control.limits,
                &control.cancellation,
                control.deadline,
            )
            .await?;
        let canonical = result.for_request(&request).map_err(|error| {
            crate::QueryTargetError::Reply(crate::RemoteModelQueryError::Match(error))
        })?;
        let crate::match_request::MatchResult::Exists { value, .. } = canonical else {
            return Err(reply_error(SdkExecutionDiagnostic::internal_failure()));
        };
        Ok(*value)
    }

    /// Test existence without consuming one caller-owned read transaction.
    pub async fn exists_in_read_transaction(
        &self,
        transaction: &TransactionContext,
        filter: &ProjectedManagerFilter,
        limits: QueryExecutionResourceLimits,
        cancellation: AnswerCancellation,
    ) -> Result<bool, SdkExecutionDiagnostic> {
        self.exists_in_read_transaction_with_control(
            transaction,
            filter,
            ProjectedManagerFilterInvocationControl::capture(limits, cancellation),
        )
        .await
    }

    /// Borrowed counterpart of [`Self::exists_with_control`].
    #[doc(hidden)]
    pub async fn exists_in_read_transaction_with_control(
        &self,
        transaction: &TransactionContext,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<bool, SdkExecutionDiagnostic> {
        self.exists_on_target(
            crate::QueryTarget::Transaction(transaction),
            filter,
            control,
        )
        .await
        .map_err(|error| lower_target_error(error, None))
    }

    fn preflight(
        &self,
        filter: &ProjectedManagerFilter,
        control: &ProjectedManagerFilterInvocationControl,
        first: bool,
    ) -> Result<(), SdkExecutionDiagnostic> {
        control.checkpoint(filter.model())?;
        filter.validate_for(self.installed)?;
        filter.check_terminal_resources(control.limits)?;
        if first && !filter.matches_none {
            filter.require_first_identity(self.installed)?;
        }
        control.checkpoint(filter.model())
    }

    fn build_request(
        &self,
        filter: &ProjectedManagerFilter,
        terminal: ManagerTerminal,
    ) -> Result<
        (
            Arc<crate::_registry::DescriptorRegistry>,
            ValidatedMatchRequest,
        ),
        SdkExecutionDiagnostic,
    > {
        let registry = self
            .installed
            .shared_match_registry()
            .map_err(|error| lower_execution_error(error, SdkProviderOperation::Read))?;
        let session = SessionHandle::new(Arc::clone(&registry));
        let root = match filter.match_mode {
            MatchMode::Exact => session.exact(filter.model.label().as_str()),
            MatchMode::Subtypes => session.subtypes(filter.model.label().as_str()),
        }
        .map_err(|error| lower_execution_error(error, SdkProviderOperation::Read))?;
        let shape = session
            .positional([root.one()])
            .map_err(|error| lower_execution_error(error, SdkProviderOperation::Read))?;
        let query = session
            .query(shape)
            .map_err(|error| lower_execution_error(error, SdkProviderOperation::Read))?;
        let mut query = query;
        for predicate in self.build_predicates(filter, &root)? {
            query = query
                .where_predicate(predicate)
                .map_err(|error| lower_execution_error(error, SdkProviderOperation::Read))?;
        }
        let request = match terminal {
            ManagerTerminal::Count => query.validate_count_by(&root),
            ManagerTerminal::Exists => query.validate_exists_by(&root),
            ManagerTerminal::Rows { limit } => query.validate_fetch_rows(
                &[],
                Window { offset: 0, limit },
                RowCardinality::Complete,
            ),
        }
        .map_err(|error| lower_execution_error(error, SdkProviderOperation::Read))?;
        Ok((registry, request))
    }

    fn materialize_roots(
        &self,
        registry: &crate::_registry::DescriptorRegistry,
        origin: ProjectedQueryOrigin,
        filter: &ProjectedManagerFilter,
        roots: &[&HydratedThing],
        control: &ProjectedManagerFilterInvocationControl,
    ) -> Result<Vec<Arc<ProjectedThing>>, SdkExecutionDiagnostic> {
        match filter.match_mode {
            MatchMode::Exact => materialize_projected_manager_things_with_budget(
                self.installed,
                registry,
                origin,
                filter.model(),
                roots,
                control.limits.projected(),
                &control.cancellation,
                Some(control.deadline),
            ),
            MatchMode::Subtypes => {
                crate::projected_query::materialize_projected_manager_subtypes_with_budget(
                    self.installed,
                    registry,
                    origin,
                    filter.model(),
                    roots,
                    control.limits.projected(),
                    &control.cancellation,
                    Some(control.deadline),
                )
            }
        }
    }

    fn build_predicates(
        &self,
        filter: &ProjectedManagerFilter,
        root: &crate::match_request::BindingHandle,
    ) -> Result<Vec<crate::match_request::PredicateHandle>, SdkExecutionDiagnostic> {
        let model = self
            .installed
            .projection()
            .models()
            .get(filter.model())
            .expect("manager preflight validated the model");
        let mut predicates = Vec::new();
        predicates
            .try_reserve_exact(filter.predicates.len())
            .map_err(|_| {
                resource_exhausted(
                    "manager_filter_allocation_exhausted",
                    "The manager terminal could not reserve bounded predicate storage",
                    predicate_collection_path(filter.model()),
                )
            })?;
        for predicate in filter.predicates.iter() {
            let predicate = match predicate {
                ProjectedManagerPredicate::Iid(iid) => {
                    predicates.push(root.iid(iid.as_str()).map_err(|error| {
                        lower_execution_error(error, SdkProviderOperation::Read)
                    })?);
                    continue;
                }
                ProjectedManagerPredicate::Iids(iids) => {
                    let predicate = if let [iid] = iids.as_ref() {
                        root.iid(iid.as_str())
                    } else {
                        root.iid_in(iids.iter().map(Iid::as_str))
                    }
                    .map_err(|error| lower_execution_error(error, SdkProviderOperation::Read))?;
                    predicates.push(predicate);
                    continue;
                }
                ProjectedManagerPredicate::Field(predicate) => predicate,
            };
            let projected = model
                .query_tokens()
                .fields()
                .get(&predicate.field)
                .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
            let field = root
                .field(projected.target_name().as_str())
                .map_err(|error| lower_execution_error(error, SdkProviderOperation::Read))?;
            predicates.push(field.compare_value(
                predicate.comparison.match_operator(),
                predicate.value.to_attribute_value(),
            ));
        }
        Ok(predicates)
    }
}

/// The request a manager terminal runs as.
#[derive(Clone, Copy)]
enum ManagerTerminal {
    Count,
    Exists,
    /// Every distinct match of the root, refused when there are more than
    /// `limit`.
    Rows {
        limit: u64,
    },
}

impl ManagerTerminal {
    /// Every match the terminal's item ceiling can hold.
    fn all(control: &ProjectedManagerFilterInvocationControl, caller_items: Option<u64>) -> Self {
        Self::Rows {
            limit: caller_items.map_or(control.limits.items, |items| {
                items.min(control.limits.items)
            }),
        }
    }

    /// The one match an identity filter admits. A second match is refused
    /// rather than cut off, which is how `first` learns the filter did not
    /// identify a single instance.
    const fn first() -> Self {
        Self::Rows { limit: 1 }
    }
}

/// Borrow the root of every row of a manager `Rows` result, in result order.
fn collect_manager_roots<'result>(
    request: &ValidatedMatchRequest,
    result: &'result ValidatedMatchResult,
) -> Result<Vec<&'result HydratedThing>, SdkExecutionDiagnostic> {
    let canonical = result
        .for_request(request)
        .map_err(|error| lower_match_error(&error))?;
    let MatchResult::Rows { rows } = canonical else {
        return Err(SdkExecutionDiagnostic::internal_failure());
    };
    let mut roots = Vec::new();
    roots
        .try_reserve_exact(rows.len())
        .map_err(|_| SdkExecutionDiagnostic::internal_failure())?;
    for row in rows {
        let [SlotValue::One(root)] = row.slots() else {
            return Err(SdkExecutionDiagnostic::internal_failure());
        };
        roots.push(root);
    }
    Ok(roots)
}

fn manager_roots<'result>(
    registry: &crate::_registry::DescriptorRegistry,
    request: &ValidatedMatchRequest,
    result: &'result ValidatedMatchResult,
) -> Result<Vec<&'result HydratedThing>, SdkExecutionDiagnostic> {
    let roots = collect_manager_roots(request, result)?;
    let [binding] = request.request().plan.bindings.as_slice() else {
        return Err(SdkExecutionDiagnostic::internal_failure());
    };
    validate_manager_roots(registry, request, binding.id, &roots)
        .map_err(|error| lower_execution_error(error.into(), SdkProviderOperation::Read))?;
    Ok(roots)
}

fn reply_error(error: SdkExecutionDiagnostic) -> crate::QueryTargetError {
    crate::QueryTargetError::Reply(crate::RemoteModelQueryError::Execution(error))
}

fn lower_target_error(
    error: crate::QueryTargetError,
    first: Option<&TypeId>,
) -> SdkExecutionDiagnostic {
    use crate::{QueryTargetError, RemoteModelQueryError};
    match error {
        QueryTargetError::Commit(error) => error.diagnostic(),
        QueryTargetError::Direct(error) => match first {
            Some(model) => lower_manager_first(error, model),
            None => lower_execution_error(error, SdkProviderOperation::Read),
        },
        QueryTargetError::Prepare(error) | QueryTargetError::Reply(error) => match error {
            RemoteModelQueryError::Diagnostic(error) => {
                crate::execution_diagnostic::lower_remote_query_diagnostic(error)
            }
            RemoteModelQueryError::Match(error) => match first {
                Some(model) => lower_manager_first(crate::OrmError::Match(error), model),
                None => lower_match_error(&error),
            },
            RemoteModelQueryError::Execution(error) => error,
        },
        QueryTargetError::Interrupted(error) => error,
        error @ QueryTargetError::Callback(_) => error.into_diagnostic(SdkProviderOperation::Read),
    }
}

fn lower_manager_first(error: crate::OrmError, model: &TypeId) -> SdkExecutionDiagnostic {
    if let crate::OrmError::Match(match_error) = &error
        && match_error.code().as_str() == "row_window_exceeded"
    {
        return integrity(
            "manager_first_identity_not_unique",
            "Identity-proven manager first matched multiple exact-model IIDs",
            vec![
                SdkDiagnosticPathSegment::Type(model.clone()),
                SdkDiagnosticPathSegment::Query(SdkQueryDiagnosticPathKind::ProviderEvidence),
            ],
        )
        .try_with_detail(
            sdk_name("identity_count"),
            SdkDiagnosticDetailValue::Count(2),
        )
        .unwrap_or_else(|_| SdkExecutionDiagnostic::internal_failure());
    }
    lower_execution_error(error, SdkProviderOperation::Read)
}

fn manager_read_mode(
    installed: &InstalledRuntimeProjection,
    model: &TypeId,
    mode: MatchMode,
) -> MatchMode {
    if installed
        .projection()
        .models()
        .get(model)
        .is_some_and(|model| model.declaration().is_abstract())
    {
        MatchMode::Subtypes
    } else {
        mode
    }
}

fn require_manager_model(
    installed: &InstalledRuntimeProjection,
    model: &TypeId,
) -> Result<(), SdkExecutionDiagnostic> {
    if !matches!(model.kind(), TypeKind::Entity | TypeKind::Relation) {
        return Err(invalid_input(
            "wrong_model_kind",
            "Generated managers require an entity or relation model",
            type_path(model),
        ));
    }
    if !installed.projection().models().contains_key(model) {
        return Err(invalid_input(
            "model_not_projected",
            "The manager model is absent from the installed runtime projection",
            type_path(model),
        ));
    }
    Ok(())
}

fn comparison_from_match(operator: ComparisonOp) -> Option<ProjectedManagerComparison> {
    match operator {
        ComparisonOp::Equal => Some(ProjectedManagerComparison::Eq),
        ComparisonOp::NotEqual => Some(ProjectedManagerComparison::Ne),
        ComparisonOp::LessThan => Some(ProjectedManagerComparison::Lt),
        ComparisonOp::LessThanOrEqual => Some(ProjectedManagerComparison::Le),
        ComparisonOp::GreaterThan => Some(ProjectedManagerComparison::Gt),
        ComparisonOp::GreaterThanOrEqual => Some(ProjectedManagerComparison::Ge),
        ComparisonOp::Contains
        | ComparisonOp::StartsWith
        | ComparisonOp::EndsWith
        | ComparisonOp::Regex => None,
    }
}

fn manager_values_semantically_equal(left: &CanonicalValue, right: &CanonicalValue) -> bool {
    match (left, right) {
        (CanonicalValue::Duration(left), CanonicalValue::Duration(right)) => left == right,
        _ => left.semantic_cmp_same_domain(right) == Some(Ordering::Equal),
    }
}

fn descriptor_type_id(
    descriptor: &crate::match_request::DescriptorId,
    kind: crate::match_request::ThingKind,
) -> Option<TypeId> {
    let (prefix, label) = descriptor.as_str().split_once(':')?;
    let expected = match kind {
        crate::match_request::ThingKind::Entity => ("entity", TypeKind::Entity),
        crate::match_request::ThingKind::Relation => ("relation", TypeKind::Relation),
    };
    (prefix == expected.0)
        .then(|| TypeId::new(expected.1, label).ok())
        .flatten()
}

fn type_id_bytes(value: &TypeId) -> usize {
    value.label().as_str().len().saturating_add(1)
}

fn owns_id_bytes(value: &OwnsFactId) -> usize {
    type_id_bytes(value.owner())
        .saturating_add(value.attribute().label().as_str().len())
        .saturating_add(1)
}

fn type_path(model: &TypeId) -> Vec<SdkDiagnosticPathSegment> {
    vec![SdkDiagnosticPathSegment::Type(model.clone())]
}

fn predicate_collection_path(model: &TypeId) -> Vec<SdkDiagnosticPathSegment> {
    vec![
        SdkDiagnosticPathSegment::Type(model.clone()),
        SdkDiagnosticPathSegment::Argument(sdk_name("predicates")),
    ]
}

fn indexed_predicate_path(model: &TypeId, index: usize) -> Vec<SdkDiagnosticPathSegment> {
    vec![
        SdkDiagnosticPathSegment::Type(model.clone()),
        SdkDiagnosticPathSegment::Argument(sdk_name("predicates")),
        SdkDiagnosticPathSegment::Index(u64::try_from(index).unwrap_or(u64::MAX)),
    ]
}

fn indexed_field_path(
    model: &TypeId,
    index: usize,
    field: &OwnsFactId,
) -> Vec<SdkDiagnosticPathSegment> {
    let mut path = indexed_predicate_path(model, index);
    path.push(SdkDiagnosticPathSegment::Field(field.clone()));
    path
}

fn manager_query_shape_invalid() -> SdkExecutionDiagnostic {
    invalid_input(
        "manager_filter_query_shape_invalid",
        "Only one exact selected model and an authored conjunction of field literals can become a manager filter",
        vec![SdkDiagnosticPathSegment::Query(
            SdkQueryDiagnosticPathKind::Plan,
        )],
    )
}

fn invalid_input(
    code: &'static str,
    message: &'static str,
    path: Vec<SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    at_path(
        SdkExecutionDiagnostic::invalid_input(sdk_code(code), sdk_message(message)),
        path,
    )
}

fn integrity(
    code: &'static str,
    message: &'static str,
    path: Vec<SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    at_path(
        SdkExecutionDiagnostic::integrity(sdk_code(code), sdk_message(message)),
        path,
    )
}

fn resource_exhausted(
    code: &'static str,
    message: &'static str,
    path: Vec<SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    at_path(
        SdkExecutionDiagnostic::resource_limit(sdk_code(code), sdk_message(message)),
        path,
    )
}

fn resource_limit(
    code: &'static str,
    message: &'static str,
    path: Vec<SdkDiagnosticPathSegment>,
    actual: u64,
    maximum: u64,
    bytes: bool,
) -> SdkExecutionDiagnostic {
    let diagnostic = resource_exhausted(code, message, path);
    if type_bridge_contract::execution_limits::message(diagnostic.code().as_str()).is_some() {
        return type_bridge_contract::execution_limits::with_measurement(
            diagnostic,
            type_bridge_contract::execution_limits::scope::FILTER_INPUT,
            actual,
            maximum,
        );
    }
    let (actual_name, maximum_name, actual, maximum) = if bytes {
        (
            "actual_bytes",
            "maximum_bytes",
            SdkDiagnosticDetailValue::ByteCount(actual),
            SdkDiagnosticDetailValue::ByteCount(maximum),
        )
    } else {
        (
            "actual",
            "maximum",
            SdkDiagnosticDetailValue::Count(actual),
            SdkDiagnosticDetailValue::Count(maximum),
        )
    };
    diagnostic
        .try_with_detail(sdk_name(actual_name), actual)
        .and_then(|diagnostic| diagnostic.try_with_detail(sdk_name(maximum_name), maximum))
        .unwrap_or_else(|_| SdkExecutionDiagnostic::internal_failure())
}

fn at_path(
    mut diagnostic: SdkExecutionDiagnostic,
    path: Vec<SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    for segment in path {
        diagnostic = match diagnostic.try_at(segment) {
            Ok(diagnostic) => diagnostic,
            Err(_) => return SdkExecutionDiagnostic::internal_failure(),
        };
    }
    diagnostic
}

fn sdk_code(value: &'static str) -> SdkDiagnosticCode {
    SdkDiagnosticCode::new(value).expect("static manager-filter code is canonical")
}

fn sdk_message(value: &'static str) -> SdkDiagnosticMessage {
    SdkDiagnosticMessage::new(value).expect("static manager-filter message is canonical")
}

fn sdk_name(value: &'static str) -> SdkDiagnosticName {
    SdkDiagnosticName::new(value).expect("static manager-filter name is canonical")
}

#[cfg(test)]
mod compatibility_lookup_tests {
    use type_bridge_contract::projection::resolve_generated_manager_lookup;

    const FIELDS: &[&str] = &["foo__bar", "score", "score__gte"];

    #[test]
    fn literal_double_underscore_and_lookup_suffixes_resolve_without_ambiguity() {
        for (input, field, lookup) in [
            ("foo__bar", "foo__bar", "eq"),
            ("score__gte", "score", "gte"),
            ("score__gte__eq", "score__gte", "eq"),
        ] {
            let resolved =
                resolve_generated_manager_lookup(input, |candidate| FIELDS.contains(&candidate));
            assert_eq!(resolved.field_name(), field);
            assert_eq!(resolved.lookup(), lookup);
        }
    }

    #[test]
    fn unknown_fields_and_lookups_remain_available_for_boundary_diagnostics() {
        let unknown = resolve_generated_manager_lookup("missing__gte", |candidate| {
            FIELDS.contains(&candidate)
        });
        assert_eq!(unknown.field_name(), "missing");
        assert_eq!(unknown.lookup(), "gte");

        let unsupported = resolve_generated_manager_lookup("score__unsupported", |candidate| {
            FIELDS.contains(&candidate)
        });
        assert_eq!(unsupported.field_name(), "score");
        assert_eq!(unsupported.lookup(), "unsupported");
    }
}

#[cfg(test)]
mod invocation_control_tests {
    use super::*;

    #[test]
    fn connection_ceiling_tightens_resources_and_the_captured_deadline() {
        let requested = QueryExecutionResourceLimits::default();
        let control = ProjectedManagerFilterInvocationControl::from_parts(
            requested,
            QueryExecutionDeadline::for_limits(requested),
            AnswerCancellation::default(),
        );
        let ceiling = QueryExecutionResourceLimits {
            timeout_milliseconds: crate::QueryTimeout::from_milliseconds(1),
            items: 3,
            ..QueryExecutionResourceLimits::default()
        };
        let model = TypeId::new(TypeKind::Entity, "person").unwrap();

        assert!(control.checkpoint(&model).is_ok());
        let original_deadline = control.deadline.instant();
        let control = control.constrained_by(Some(ceiling));
        assert_eq!(control.limits, requested.constrained_by(ceiling));
        assert!(control.deadline.instant() < original_deadline);
    }
}

#[cfg(test)]
mod target_tests {
    use super::*;
    use crate::plan_authority::QueryAuthority;
    use type_bridge_contract::capability::CapabilityId;
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::limits::QueryLimits;
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
    use type_bridge_contract::query_remote::{
        CAP_QUERY_REMOTE_ANSWER_DIMENSIONS, CAP_QUERY_REMOTE_STAGED, StagedRequest,
    };
    use type_bridge_contract::query_remote::{
        RemoteCapabilities, RemoteExecutorBinding, RemoteSigningPublicKey,
    };
    use type_bridge_contract::schema::DocumentId;

    #[test]
    fn equal_policy_filter_terminals_share_direct_and_proxy_plan_bytes() {
        let documents = type_bridge_schema::SchemaDocumentSet::parse([(
            DocumentId::new("filter-target.yaml").unwrap(),
            "format: typebridge.schema/v2\nattributes:\n  filter-key: { value: string }\nentities:\n  filter-person:\n    owns:\n      filter-key: { key: true }\n",
        )]).unwrap();
        let declared = type_bridge_schema::normalize_documents(&documents).unwrap();
        let profile = SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
        let resolved = type_bridge_schema::resolve(&declared, &profile).unwrap();
        let installed = InstalledRuntimeProjection::try_new(
            type_bridge_schema::project(
                &resolved,
                BindingTarget::Rust,
                &ProjectionConfig::rust(),
                &[ProjectionHandler::rust_v1()],
                &[],
            )
            .unwrap(),
        )
        .unwrap();
        let context = type_bridge_schema::ManagedDeltaContext::new(
            type_bridge_contract::managed_scope::ManagedScopeId::new("filter-target").unwrap(),
            profile.clone(),
            type_bridge_schema::schema_authority_capability_vocabulary(),
        );
        let verified = type_bridge_schema::build_schema_authority(
            &declared,
            declared.required_capabilities(),
            &context,
        )
        .unwrap();
        let installed = installed.with_schema_authority(&verified);
        let authority = Arc::new(
            QueryAuthority::from_declared_bytes(
                &type_bridge_contract::schema::encode_declared_schema(&declared).unwrap(),
                "filter-target",
                profile.as_str(),
            )
            .unwrap()
            .with_limits(QueryLimits::PLAN),
        );
        let cached = authority.adapter_authority();
        assert!(Arc::ptr_eq(&cached, &authority.adapter_authority()));
        assert!(Arc::ptr_eq(
            &cached,
            &authority
                .rebound_with_limits(QueryLimits::PLAN)
                .adapter_authority()
        ));
        let mut caps = type_bridge_contract::query_plan::query_plan_capability_vocabulary();
        for capability in [CAP_QUERY_REMOTE_STAGED, CAP_QUERY_REMOTE_ANSWER_DIMENSIONS] {
            caps.insert(CapabilityId::new(capability).unwrap());
        }
        let advertisement = RemoteCapabilities::new(
            caps,
            RemoteExecutorBinding::new("filter-target-executor", "epoch-filter-target").unwrap(),
            RemoteSigningPublicKey::from_bytes([7; 32]),
        )
        .with_query_limits(QueryLimits::PLAN)
        .unwrap();
        let policy = QueryExecutionResourceLimits {
            items: 100,
            ..QueryExecutionResourceLimits::default()
        };
        let proxy = crate::ProxyQueryConnection::with_exchange(
            advertisement.encode().unwrap(),
            Arc::clone(&authority),
            policy,
        )
        .unwrap();
        let model = TypeId::new(TypeKind::Entity, "filter-person").unwrap();
        let field = OwnsFactId::new(
            model.clone(),
            type_bridge_contract::id::AttributeId::new("filter-key").unwrap(),
        )
        .unwrap();
        let value = ProjectedAttributeValue::try_new(
            &installed,
            TypeId::new(TypeKind::Attribute, "filter-key").unwrap(),
            CanonicalValue::String(
                type_bridge_contract::value::CanonicalString::new("alice").unwrap(),
            ),
        )
        .unwrap();
        let filter = ProjectedManagerFilter::try_new(&installed, model.clone())
            .unwrap()
            .try_and(
                &installed,
                &ProjectedTokenIdentity::Field {
                    owner: model,
                    field,
                },
                ProjectedManagerComparison::Eq,
                &value,
            )
            .unwrap();
        let executor = ProjectedManagerFilterExecutor::new(&installed);
        let control =
            ProjectedManagerFilterInvocationControl::capture(policy, AnswerCancellation::default());
        let empty = ProjectedManagerFilter::try_new(&installed, filter.model().clone()).unwrap();
        let iid = Iid::new("0xAbCd").unwrap();
        let iid_filter = empty
            .try_and_iids(&installed, std::slice::from_ref(&iid))
            .unwrap();
        let iid_set_filter = empty
            .try_and_iids(&installed, &[iid.clone(), Iid::new("0x1234").unwrap()])
            .unwrap();
        assert!(empty.is_empty());
        assert!(iid_filter.require_first_identity(&installed).is_ok());
        assert_eq!(
            iid_set_filter
                .require_first_identity(&installed)
                .unwrap_err()
                .code()
                .as_str(),
            "manager_first_requires_identity"
        );
        let no_matches = empty.try_and_iids(&installed, &[]).unwrap();
        // This proxy has no transport exchange: inspecting any terminal must
        // succeed from captured policy without contacting the server.
        for terminal in [
            ProjectedManagerReadTerminal::All,
            ProjectedManagerReadTerminal::First,
            ProjectedManagerReadTerminal::Count,
            ProjectedManagerReadTerminal::Exists,
        ] {
            assert!(
                executor
                    .explain_on_target(
                        crate::QueryTarget::Proxy(&proxy),
                        &no_matches,
                        terminal,
                        ProjectedManagerFilterInvocationControl::capture(
                            policy,
                            Default::default()
                        ),
                    )
                    .unwrap()
                    .steps
                    .is_empty()
            );
        }
        let refusal = executor
            .explain_on_target(
                crate::QueryTarget::Proxy(&proxy),
                &iid_set_filter,
                ProjectedManagerReadTerminal::First,
                ProjectedManagerFilterInvocationControl::capture(policy, Default::default()),
            )
            .unwrap_err()
            .into_diagnostic(SdkProviderOperation::Read);
        assert_eq!(refusal.code().as_str(), "manager_first_requires_identity");
        assert!(no_matches.matches_none());
        assert_eq!(no_matches.resource_measure().items(), 1);
        assert!(!empty.matches_none());
        let mut bounded_empty = empty.clone();
        for _ in 0..MAX_MANAGER_FILTER_PREDICATES {
            bounded_empty = bounded_empty.try_and_iids(&installed, &[]).unwrap();
        }
        assert_eq!(
            bounded_empty
                .try_and_iids(&installed, &[])
                .unwrap_err()
                .code()
                .as_str(),
            "manager_filter_predicate_limit"
        );
        assert_eq!(
            empty
                .try_and_iids(&installed, &vec![iid; MAX_MANAGER_FILTER_PREDICATES + 1])
                .unwrap()
                .require_boolean_predicates()
                .unwrap_err()
                .code()
                .as_str(),
            "manager_filter_predicate_limit"
        );
        assert_eq!(iid_set_filter.resource_measure().items(), 2);
        let mixed = filter
            .try_and_iids(&installed, &[Iid::new("0xabc").unwrap()])
            .unwrap();
        assert_eq!(mixed.resource_measure().items(), 2);
        assert_eq!(mixed.resource_measure().attribute_values(), 1);
        assert_eq!(
            mixed.resource_measure().bytes(),
            filter.resource_measure().bytes() + 5
        );
        assert!(
            mixed
                .check_terminal_resources(QueryExecutionResourceLimits { items: 1, ..policy })
                .is_err()
        );
        for filter in [&filter, &iid_filter, &iid_set_filter, &mixed] {
            let (_, count) = executor
                .build_request(filter, ManagerTerminal::Count)
                .unwrap();
            let restored =
                ProjectedManagerFilter::try_from_validated_exact_query(&installed, &count).unwrap();
            let (_, rebuilt) = executor
                .build_request(&restored, ManagerTerminal::Count)
                .unwrap();
            assert_eq!(count.request(), rebuilt.request());
            for scoped in [filter.clone(), filter.clone().including_subtypes()] {
                for terminal in [
                    ManagerTerminal::all(&control, None),
                    ManagerTerminal::first(),
                    ManagerTerminal::Count,
                    ManagerTerminal::Exists,
                ] {
                    let (registry, request) = executor.build_request(&scoped, terminal).unwrap();
                    assert_eq!(
                        request.request().plan.bindings[0].match_mode,
                        scoped.match_mode
                    );
                    let direct = crate::match_request::plan_adapter::adapt_match_request(
                        &registry, &request,
                    )
                    .unwrap();
                    let pending = proxy
                        .prepare(
                            &registry,
                            request,
                            policy,
                            &control.cancellation,
                            control.deadline,
                        )
                        .unwrap();
                    let staged =
                        StagedRequest::decode(pending.request_bytes(), &declared, &advertisement)
                            .unwrap();
                    assert_eq!(staged.plans().len(), 1);
                    assert_eq!(direct.plans.len(), 1);
                    assert_eq!(
                        staged.plans()[0].plan().canonical_bytes().unwrap(),
                        direct.plans[0].canonical_bytes().unwrap()
                    );
                }
            }
        }
        // A binding's implicit proxy execution default must not author a
        // smaller manager window than the same direct caller policy.
        for (caller_items, requested_items, expected_window) in [
            (None, 100_000, 100_000),
            (Some(100), 100_000, 100),
            (Some(65_536), 100_000, 65_536),
            (Some(100), 50, 50),
        ] {
            let requested = QueryExecutionResourceLimits {
                items: requested_items,
                ..Default::default()
            };
            let control = ProjectedManagerFilterInvocationControl::capture(
                requested,
                AnswerCancellation::default(),
            );
            let proxy = crate::ProxyQueryConnection::with_exchange(
                advertisement.encode().unwrap(),
                Arc::clone(&authority),
                QueryExecutionResourceLimits {
                    items: caller_items.unwrap_or(65_536),
                    ..QueryExecutionResourceLimits::default_for(crate::AnswerTransport::Proxy)
                },
            )
            .unwrap()
            .with_caller_item_limit(caller_items);
            let target = crate::QueryTarget::Proxy(&proxy);
            let terminal = ManagerTerminal::all(&control, target.manager_item_limit());
            assert!(
                matches!(terminal, ManagerTerminal::Rows { limit } if limit == expected_window)
            );
            let execution = target.constrain(requested);
            assert_eq!(
                execution.items,
                requested_items.min(caller_items.unwrap_or(65_536))
            );
            let (registry, direct_request) = executor
                .build_request(&filter, ManagerTerminal::all(&control, caller_items))
                .unwrap();
            let direct =
                crate::match_request::plan_adapter::adapt_match_request(&registry, &direct_request)
                    .unwrap();
            let (_, request) = executor.build_request(&filter, terminal).unwrap();
            let pending = proxy
                .prepare(
                    &registry,
                    request,
                    execution,
                    &control.cancellation,
                    control.deadline,
                )
                .unwrap();
            let staged =
                StagedRequest::decode(pending.request_bytes(), &declared, &advertisement).unwrap();
            assert_eq!(
                staged.plans()[0].plan().canonical_bytes().unwrap(),
                direct.plans[0].canonical_bytes().unwrap()
            );
            assert_eq!(staged.limits().max_items, execution.items);
        }
    }
}
