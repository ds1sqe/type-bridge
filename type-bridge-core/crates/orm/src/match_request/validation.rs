//! Fail-closed validation for canonical match requests.
//!
//! This module is the only constructor of [`ValidatedMatchRequest`]. It turns
//! serializable, forgeable input into an invocation-bound proof after checking
//! structural limits, descriptor ownership, expression topology, result shape,
//! stable ordering, and the request-relevant schema fingerprint.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};
use type_bridge_contract::id::is_canonical_thing_iid;
use type_bridge_contract::id::{TypeId, TypeKind};
use type_bridge_contract::projection::{FunctionReturnProjection, ProjectedTypeRef};
use type_bridge_contract::temporal::{CanonicalDate, CanonicalDateTime, CanonicalDateTimeTz};
use type_bridge_contract::value::{CanonicalValue, ValueTypeTag};
use type_bridge_core_lib::decimal::parse_decimal;

use crate::_attribute::ValueType;
use crate::_descriptor::{OwnedAttributeDescriptor, TypeDescriptorRef};
use crate::_entity::Annotation;
use crate::_registry::{DescriptorFingerprintRoot, DescriptorRegistry};
use crate::value::AttributeValue;

use super::capability::{CapabilitySet, derive_required_capabilities};
use super::diagnostic::UnvalidatedMatchRequest;
use super::error::{MatchError, MatchErrorCategory, MatchErrorPath, MatchErrorPathSegment};
use super::ids::{
    BindingId, BoundFieldId, DescriptorId, RequestToken, ResultShapeId, RoleEdgeId,
    SchemaFingerprint,
};
use super::limits::StructuralLimits;
use super::model::{
    ComparisonOp, FetchShape, FetchSlot, MatchExpr, MatchFunctionArgument, MatchFunctionCall,
    MatchMode, MatchOperation, MatchOrder, MatchRequest, MatchRequestVersion, MatchScalarOperand,
    RowCardinality, SortDirection, ThingKind,
};
use type_bridge_contract::limits::QueryLimits;

static NEXT_REQUEST_TOKEN: AtomicU64 = AtomicU64::new(1);

/// Construction authority held exclusively by canonical request validation.
///
/// The type is visible to the token implementation, but its field is private
/// so sibling modules cannot mint invocation evidence.
pub(super) struct RequestTokenIssuanceSeal(());

/// Whether a stable-order term was supplied publicly or synthesized from a
/// present unique scalar descriptor field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StableOrderOrigin {
    /// Caller-visible order term.
    Public,
    /// Canonical unique-key tie breaker.
    UniqueTieBreaker,
}

/// One term in the total order proven by request validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StableOrderTerm {
    order: MatchOrder,
    origin: StableOrderOrigin,
}

impl StableOrderTerm {
    /// Return the canonical field, direction, and missing-value behavior.
    pub fn order(&self) -> &MatchOrder {
        &self.order
    }

    /// Return how this term entered the total order.
    pub const fn origin(&self) -> StableOrderOrigin {
        self.origin
    }
}

/// Complete stable row/root order derived during validation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StableOrderSpec {
    terms: Vec<StableOrderTerm>,
}

impl StableOrderSpec {
    /// Return total-order terms in execution order.
    pub fn terms(&self) -> &[StableOrderTerm] {
        &self.terms
    }

    /// Return whether this operation has no ordering contract.
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }
}

/// A canonical request proven valid for one registry snapshot and invocation.
///
/// This value is deliberately non-serializable and has no public constructor.
#[derive(Debug)]
pub struct ValidatedMatchRequest {
    request: MatchRequest,
    request_token: RequestToken,
    schema_fingerprint: SchemaFingerprint,
    result_shape_id: ResultShapeId,
    stable_order: StableOrderSpec,
    collection_orders: BTreeMap<BindingId, StableOrderSpec>,
    required_capabilities: CapabilitySet,
    limits: QueryLimits,
}

impl ValidatedMatchRequest {
    /// Return the limits this request was validated under.
    #[must_use]
    pub const fn limits(&self) -> QueryLimits {
        self.limits
    }

    /// Return the immutable canonical request.
    pub fn request(&self) -> &MatchRequest {
        &self.request
    }

    /// Return the request-relevant descriptor fingerprint proven at validation.
    pub fn schema_fingerprint(&self) -> &SchemaFingerprint {
        &self.schema_fingerprint
    }

    /// Return the exact validated result-shape identity.
    pub fn shape_id(&self) -> &ResultShapeId {
        &self.result_shape_id
    }

    /// Return the total stable order required by the operation.
    pub fn stable_order(&self) -> &StableOrderSpec {
        &self.stable_order
    }

    /// Return the validator-derived total order for one collected binding.
    ///
    /// The map is empty for row, count, and exists operations. Page executors
    /// must use this proof rather than inventing provider-side tie breakers.
    pub fn collection_order(&self, binding: BindingId) -> Option<&StableOrderSpec> {
        self.collection_orders.get(&binding)
    }

    /// Return the provider features derived by the normative capability matrix.
    pub fn capabilities(&self) -> &CapabilitySet {
        &self.required_capabilities
    }

    /// Recompute the request-relevant fingerprint immediately before execution.
    pub fn recheck_schema(&self, registry: &DescriptorRegistry) -> Result<(), MatchError> {
        let actual = fingerprint_for_request(registry, &self.request)?;
        if actual == self.schema_fingerprint {
            return Ok(());
        }
        Err(match_error(
            MatchErrorCategory::StaleSchema,
            "stale_schema",
            "request-relevant descriptors changed after request validation",
        )
        .at(MatchErrorPathSegment::Request)
        .with_detail("expected", self.schema_fingerprint.as_str())
        .with_detail("actual", actual.as_str()))
    }

    /// Fail provider preflight if any canonically required capability is absent.
    pub fn require_capabilities(&self, available: &CapabilitySet) -> Result<(), MatchError> {
        let missing = self.required_capabilities.missing_from(available);
        if missing.is_empty() {
            return Ok(());
        }
        Err(match_error(
            MatchErrorCategory::UnsupportedCapability,
            "missing_provider_capability",
            "provider does not advertise every capability required by this request",
        )
        .at(MatchErrorPathSegment::Operation)
        .with_detail(
            "missing",
            missing
                .iter()
                .map(|capability| format!("{capability:?}"))
                .collect::<Vec<_>>(),
        ))
    }

    /// Return the invocation token only to trusted ORM executor/result code.
    pub(crate) const fn request_token(&self) -> RequestToken {
        self.request_token
    }
}

/// Validate one diagnostic-decoded request against the current registry.
impl UnvalidatedMatchRequest {
    /// Consume untrusted diagnostic input and run the complete canonical validator.
    pub fn validate(
        self,
        registry: &DescriptorRegistry,
    ) -> Result<ValidatedMatchRequest, MatchError> {
        validate_match_request(registry, self.into_parts().0)
    }
}

impl MatchRequest {
    /// Consume this forgeable request and run canonical validation.
    pub fn validate(
        self,
        registry: &DescriptorRegistry,
    ) -> Result<ValidatedMatchRequest, MatchError> {
        validate_match_request(registry, self)
    }
}

/// Validate one untrusted match request and issue an invocation-local proof.
pub fn validate_match_request(
    registry: &DescriptorRegistry,
    request: MatchRequest,
) -> Result<ValidatedMatchRequest, MatchError> {
    validate_match_request_with_limits(registry, request, QueryLimits::CANONICAL)
}

/// Validate one request under a session's own limits.
///
/// The validated request keeps `query_limits`; adaptation, encoding, and
/// execution read them from it, so every later stage applies the limits
/// validation ran under.
pub fn validate_match_request_with_limits(
    registry: &DescriptorRegistry,
    request: MatchRequest,
    query_limits: QueryLimits,
) -> Result<ValidatedMatchRequest, MatchError> {
    let limits = query_limits.structural;
    validate_version_and_structure(limits, &request)?;
    let bindings = resolve_bindings(registry, &request)?;
    validate_expression(registry, &request, &bindings)?;
    validate_topology(&request)?;
    let (stable_order, collection_orders) = validate_operation(registry, &request, &bindings)?;
    let schema_fingerprint = fingerprint_for_request(registry, &request)?;
    let required_capabilities = derive_required_capabilities(&request);
    let result_shape_id = result_shape_id(&request)?;

    Ok(ValidatedMatchRequest {
        request,
        request_token: next_request_token(),
        schema_fingerprint,
        result_shape_id,
        stable_order,
        collection_orders,
        required_capabilities,
        limits: query_limits,
    })
}

fn validate_version_and_structure(
    limits: StructuralLimits,
    request: &MatchRequest,
) -> Result<(), MatchError> {
    if request.version != MatchRequestVersion::V1 {
        return Err(invalid(
            "unsupported_request_version",
            "unsupported match request version",
        )
        .at(MatchErrorPathSegment::Request)
        .with_detail("actual", u64::from(request.version.get()))
        .with_detail("supported", u64::from(MatchRequestVersion::V1.get())));
    }

    let binding_count = request.plan.bindings.len();
    if binding_count == 0 {
        return Err(invalid(
            "empty_bindings",
            "match plan must declare at least one binding",
        )
        .at(MatchErrorPathSegment::Plan));
    }
    check_limit(
        "bindings",
        binding_count,
        limits.bindings,
        MatchErrorPathSegment::Plan,
    )?;
    check_limit(
        "allowed_cross_joins",
        request.plan.allowed_cross_joins.len(),
        limits.allowed_cross_joins,
        MatchErrorPathSegment::Plan,
    )?;

    for (index, binding) in request.plan.bindings.iter().enumerate() {
        let expected = u16::try_from(index).map_err(|_| {
            resource(
                "too_many_bindings",
                "binding ordinal exceeds the canonical ID range",
            )
        })?;
        if binding.id != BindingId::new(expected) {
            return Err(invalid(
                "non_canonical_binding_id",
                "binding IDs must be contiguous in canonical plan order",
            )
            .at(MatchErrorPathSegment::Binding(binding.id))
            .with_detail("expected", u64::from(expected))
            .with_detail("actual", u64::from(binding.id.get())));
        }
        validate_semantic_id(limits, "descriptor", binding.descriptor.as_str())?;
    }

    for pair in &request.plan.allowed_cross_joins {
        if pair.left >= pair.right {
            return Err(invalid(
                "non_canonical_cross_join",
                "cross-join pairs must contain two distinct bindings in ascending order",
            )
            .at(MatchErrorPathSegment::Plan));
        }
        require_binding(request, pair.left)?;
        require_binding(request, pair.right)?;
    }

    if let Some(predicate) = &request.plan.predicate {
        let mut stats = PredicateStats::default();
        inspect_predicate_structure(limits, predicate, 1, true, &mut stats)?;
        check_limit(
            "predicate_nodes",
            stats.nodes,
            limits.predicate_nodes,
            MatchErrorPathSegment::Predicate,
        )?;
        check_limit(
            "predicate_depth",
            stats.max_depth,
            limits.predicate_depth,
            MatchErrorPathSegment::Predicate,
        )?;
        let expected: Vec<_> = (0..stats.role_edge_ids.len())
            .map(|index| RoleEdgeId::new(u16::try_from(index).unwrap_or(u16::MAX)))
            .collect();
        if stats.role_edge_ids != expected {
            return Err(invalid(
                "non_canonical_role_edge_ids",
                "role-edge IDs must be unique and contiguous from zero",
            )
            .at(MatchErrorPathSegment::Predicate));
        }
    }

    validate_operation_structure(limits, request)?;
    Ok(())
}

#[derive(Default)]
struct PredicateStats {
    nodes: usize,
    max_depth: usize,
    role_edge_ids: Vec<RoleEdgeId>,
    seen_role_edge_ids: BTreeSet<RoleEdgeId>,
}

fn inspect_predicate_structure(
    limits: StructuralLimits,
    expression: &MatchExpr,
    depth: usize,
    reachable_allowed: bool,
    stats: &mut PredicateStats,
) -> Result<(), MatchError> {
    stats.nodes = stats.nodes.saturating_add(1);
    stats.max_depth = stats.max_depth.max(depth);
    if stats.nodes > limits.predicate_nodes || depth > limits.predicate_depth {
        return Err(resource(
            "predicate_limit_exceeded",
            "predicate tree exceeds canonical size or depth limits",
        )
        .at(MatchErrorPathSegment::Predicate));
    }
    match expression {
        MatchExpr::RoleEdge { id, role, .. } => {
            if !stats.seen_role_edge_ids.insert(*id) {
                return Err(
                    invalid("duplicate_role_edge_id", "role-edge IDs must be unique")
                        .at(MatchErrorPathSegment::RoleEdge(*id)),
                );
            }
            stats.role_edge_ids.push(*id);
            validate_qualified_member(limits, "role", role.owner.as_str(), &role.name)?;
        }
        MatchExpr::FieldValue { field, value, .. } => {
            validate_bound_field_id(limits, field)?;
            validate_safe_value(value)?;
        }
        MatchExpr::FieldComparison { left, right, .. } => {
            validate_bound_field_id(limits, left)?;
            validate_bound_field_id(limits, right)?;
        }
        MatchExpr::ScalarComparison { left, right, .. } => {
            if !reachable_allowed {
                return Err(invalid(
                    "function_not_root",
                    "schema-function calls are admitted only in the root conjunction",
                )
                .at(MatchErrorPathSegment::Predicate));
            }
            inspect_scalar_operand_structure(limits, left, depth, stats)?;
            inspect_scalar_operand_structure(limits, right, depth, stats)?;
        }
        MatchExpr::FieldPresence { field, .. } => validate_bound_field_id(limits, field)?,
        MatchExpr::BindingIid { iid, .. } => {
            if !is_canonical_thing_iid(iid) {
                return Err(invalid(
                    "invalid_iid",
                    "IID predicates require a canonical TypeDB thing IID",
                )
                .at(MatchErrorPathSegment::Predicate));
            }
        }
        MatchExpr::Reachable {
            relation,
            role_from,
            role_to,
            min_depth,
            max_depth,
            ..
        } => {
            if !reachable_allowed {
                return Err(invalid(
                    "reachable_not_root",
                    "bounded reachability is admitted only in the root conjunction",
                )
                .at(MatchErrorPathSegment::Predicate));
            }
            validate_semantic_id(limits, "relation descriptor", relation.as_str())?;
            validate_qualified_member(limits, "role", role_from.owner.as_str(), &role_from.name)?;
            validate_qualified_member(limits, "role", role_to.owner.as_str(), &role_to.name)?;
            if min_depth > max_depth {
                return Err(invalid(
                    "reachable_bounds",
                    "reachability minimum depth must not exceed its maximum depth",
                )
                .at(MatchErrorPathSegment::Predicate));
            }
            if usize::from(*max_depth) > limits.predicate_depth {
                return Err(resource(
                    "reachable_depth_limit",
                    "reachability maximum depth exceeds the canonical predicate-depth ceiling",
                )
                .at(MatchErrorPathSegment::Predicate));
            }
            let first_positive = usize::from((*min_depth).max(1));
            let maximum = usize::from(*max_depth);
            let expanded_hops = if first_positive <= maximum {
                (first_positive..=maximum).fold(0_usize, usize::saturating_add)
            } else {
                0
            };
            let expanded = expanded_hops.saturating_add(usize::from(*min_depth == 0));
            stats.nodes = stats.nodes.saturating_add(expanded.saturating_sub(1));
            if stats.nodes > limits.predicate_nodes {
                return Err(resource(
                    "reachable_expansion_limit",
                    "reachability expansion exceeds the canonical predicate-node ceiling",
                )
                .at(MatchErrorPathSegment::Predicate));
            }
        }
        MatchExpr::And { expressions } => {
            if expressions.is_empty() {
                return Err(invalid(
                    "empty_boolean_expression",
                    "and/or expressions must contain at least one child",
                )
                .at(MatchErrorPathSegment::Predicate));
            }
            check_limit(
                "boolean_terms",
                expressions.len(),
                limits.boolean_terms,
                MatchErrorPathSegment::Predicate,
            )?;
            for child in expressions {
                inspect_predicate_structure(limits, child, depth + 1, reachable_allowed, stats)?;
            }
        }
        MatchExpr::Or { expressions } => {
            if expressions.is_empty() {
                return Err(invalid(
                    "empty_boolean_expression",
                    "and/or expressions must contain at least one child",
                )
                .at(MatchErrorPathSegment::Predicate));
            }
            check_limit(
                "boolean_terms",
                expressions.len(),
                limits.boolean_terms,
                MatchErrorPathSegment::Predicate,
            )?;
            for child in expressions {
                inspect_predicate_structure(limits, child, depth + 1, false, stats)?;
            }
        }
        MatchExpr::Not { expression } => {
            inspect_predicate_structure(limits, expression, depth + 1, false, stats)?
        }
    }
    Ok(())
}

fn inspect_scalar_operand_structure(
    limits: StructuralLimits,
    operand: &MatchScalarOperand,
    depth: usize,
    stats: &mut PredicateStats,
) -> Result<(), MatchError> {
    match operand {
        MatchScalarOperand::Field { field } => validate_bound_field_id(limits, field),
        MatchScalarOperand::Value { .. } => Ok(()),
        MatchScalarOperand::Function { call } => {
            inspect_function_call_structure(limits, call, depth, stats)
        }
    }
}

fn inspect_function_call_structure(
    limits: StructuralLimits,
    call: &MatchFunctionCall,
    depth: usize,
    stats: &mut PredicateStats,
) -> Result<(), MatchError> {
    validate_semantic_id(limits, "function", call.function.label().as_str())?;
    stats.nodes = stats.nodes.saturating_add(1);
    stats.max_depth = stats.max_depth.max(depth.saturating_add(1));
    if stats.nodes > limits.predicate_nodes || depth >= limits.predicate_depth {
        return Err(resource(
            "function_call_limit_exceeded",
            "schema-function call graph exceeds canonical size or depth limits",
        )
        .at(MatchErrorPathSegment::Predicate));
    }
    check_limit(
        "function_arguments",
        call.arguments.len(),
        limits.boolean_terms,
        MatchErrorPathSegment::Predicate,
    )?;
    for argument in &call.arguments {
        match argument {
            MatchFunctionArgument::Binding { .. } => {}
            MatchFunctionArgument::Value { .. } => {
                stats.nodes = stats.nodes.saturating_add(1);
            }
            MatchFunctionArgument::Call { call } => {
                inspect_function_call_structure(limits, call, depth.saturating_add(1), stats)?;
            }
        }
    }
    Ok(())
}

fn validate_operation_structure(
    limits: StructuralLimits,
    request: &MatchRequest,
) -> Result<(), MatchError> {
    let (output, order, window) = match &request.operation {
        MatchOperation::FetchRows {
            output,
            order,
            window,
            cardinality,
        } => {
            if *cardinality == RowCardinality::ExactlyOne
                && (window.offset != 0 || window.limit != 1)
            {
                return Err(invalid(
                    "invalid_exactly_one_window",
                    "exactly-one fetches require offset zero and limit one",
                )
                .at(MatchErrorPathSegment::Operation));
            }
            if *cardinality == RowCardinality::Complete && (window.offset != 0 || !order.is_empty())
            {
                return Err(invalid(
                    "invalid_complete_rows",
                    "complete fetches require offset zero and no row order",
                )
                .at(MatchErrorPathSegment::Operation));
            }
            (Some(output), Some(order), Some(window))
        }
        MatchOperation::PageBy {
            output,
            order,
            window,
            ..
        } => (Some(output), Some(order), Some(window)),
        MatchOperation::CountBy { root } | MatchOperation::ExistsBy { root } => {
            require_binding(request, *root)?;
            (None, None, None)
        }
        MatchOperation::ReduceBy {
            root,
            group,
            reducers,
        } => {
            require_binding(request, *root)?;
            if let Some(group) = group {
                require_binding(request, *group)?;
                if group == root {
                    return Err(invalid(
                        "reduce_group_is_root",
                        "the reduction group binding must differ from the reduced root",
                    )
                    .at(MatchErrorPathSegment::Operation));
                }
            }
            validate_reducer_structure(limits, reducers)?;
            (None, None, None)
        }
        MatchOperation::ReduceByField {
            root,
            group,
            reducers,
        } => {
            require_binding(request, *root)?;
            validate_bound_field_id(limits, group)?;
            validate_reducer_structure(limits, reducers)?;
            (None, None, None)
        }
        MatchOperation::ReduceByFields {
            root,
            groups,
            reducers,
        } => {
            require_binding(request, *root)?;
            if groups.len() < 2 {
                return Err(invalid(
                    "field_group_tuple_too_short",
                    "tuple-field reductions require at least two group fields",
                )
                .at(MatchErrorPathSegment::Operation));
            }
            validate_field_group_count(limits, groups.len())?;
            let mut unique = BTreeSet::new();
            for group in groups {
                validate_bound_field_id(limits, group)?;
                if !unique.insert(group) {
                    return Err(invalid(
                        "duplicate_field_group",
                        "tuple-field reductions require distinct group fields",
                    )
                    .at(MatchErrorPathSegment::Field(group.field.clone())));
                }
            }
            validate_reducer_structure(limits, reducers)?;
            (None, None, None)
        }
    };

    if let Some(window) = window {
        if window.limit == 0 {
            return Err(
                invalid("zero_window_limit", "row and page limits must be positive")
                    .at(MatchErrorPathSegment::Operation),
            );
        }
        window.offset.checked_add(window.limit).ok_or_else(|| {
            invalid(
                "window_overflow",
                "window offset plus limit exceeds the canonical unsigned range",
            )
            .at(MatchErrorPathSegment::Operation)
        })?;
    }
    if let Some(order) = order {
        validate_order_term_count(order.len(), limits)?;
        for term in order {
            validate_bound_field_id(limits, &term.field)?;
        }
    }
    if let Some(output) = output {
        let count = output.slot_count();
        if count == 0 {
            return Err(invalid(
                "empty_output",
                "fetch output must select at least one binding",
            )
            .at(MatchErrorPathSegment::Output));
        }
        validate_selection_count(limits, count)?;
        let mut selected = BTreeSet::new();
        output.for_each_slot(|slot| {
            selected.insert(slot.binding());
        });
        if selected.len() != count {
            return Err(invalid(
                "duplicate_selection",
                "one binding cannot occupy more than one output slot",
            )
            .at(MatchErrorPathSegment::Output));
        }
        output.for_each_slot(|slot| {
            if let FetchSlot::Collect { order, .. } = slot {
                // The actual failure is produced in the fallible pass below.
                let _ = order;
            }
        });
        for (index, slot) in output_slots(output).enumerate() {
            require_binding(request, slot.binding())
                .map_err(|error| error.at(MatchErrorPathSegment::OutputSlot(index)))?;
            if let FetchSlot::Collect { order, .. } = slot {
                check_limit(
                    "collection_order_terms",
                    order.len(),
                    limits.collection_order_terms,
                    MatchErrorPathSegment::OutputSlot(index),
                )?;
                for term in order {
                    validate_bound_field_id(limits, &term.field)?;
                }
            }
        }
        if let FetchShape::Named { slots } = output {
            let mut names = BTreeSet::new();
            for (index, named) in slots.iter().enumerate() {
                if named.name.is_empty()
                    || named.name.len() > limits.output_name_bytes
                    || named.name.chars().any(char::is_control)
                {
                    return Err(invalid(
                        "invalid_output_name",
                        "named output members must be non-empty and within the byte ceiling",
                    )
                    .at(MatchErrorPathSegment::OutputSlot(index)));
                }
                if !names.insert(named.name.as_str()) {
                    return Err(invalid(
                        "duplicate_output_name",
                        "named output members must be unique",
                    )
                    .at(MatchErrorPathSegment::OutputName(named.name.clone())));
                }
            }
        }
    }
    Ok(())
}

fn validate_reducer_structure(
    limits: StructuralLimits,
    reducers: &[super::model::ReduceTerm],
) -> Result<(), MatchError> {
    validate_reducer_count(limits, reducers.len())?;
    for term in reducers {
        match (&term.input, term.reduction.requires_input()) {
            (Some(_), false) => {
                return Err(invalid(
                    "reduce_input_unexpected",
                    "count reduces the distinct root stream and forbids a field input",
                )
                .at(MatchErrorPathSegment::Operation));
            }
            (Some(field), true) => validate_bound_field_id(limits, field)?,
            (None, true) => {
                return Err(invalid(
                    "reduce_input_required",
                    "this reducer requires a bound scalar field input",
                )
                .at(MatchErrorPathSegment::Operation));
            }
            (None, false) => {}
        }
    }
    Ok(())
}

pub(super) fn validate_binding_mode(
    descriptor: &TypeDescriptorRef,
    mode: MatchMode,
) -> Result<(), MatchError> {
    if mode == MatchMode::Exact && descriptor.is_abstract() {
        return Err(invalid(
            "query_plan_abstract_exact_read",
            "an abstract type has no direct instances; use subtypes",
        ));
    }
    Ok(())
}

fn resolve_bindings(
    registry: &DescriptorRegistry,
    request: &MatchRequest,
) -> Result<BTreeMap<BindingId, TypeDescriptorRef>, MatchError> {
    request
        .plan
        .bindings
        .iter()
        .map(|binding| {
            let descriptor = resolve_descriptor(registry, &binding.descriptor)
                .map_err(|error| error.at(MatchErrorPathSegment::Binding(binding.id)))?;
            let actual_kind = descriptor_kind(&descriptor);
            if actual_kind != binding.thing_kind {
                return Err(invalid(
                    "descriptor_kind_mismatch",
                    "binding kind does not match its registered descriptor",
                )
                .at(MatchErrorPathSegment::Binding(binding.id)));
            }
            validate_binding_mode(&descriptor, binding.match_mode)
                .map_err(|error| error.at(MatchErrorPathSegment::Binding(binding.id)))?;
            Ok((binding.id, descriptor))
        })
        .collect()
}

fn validate_expression(
    registry: &DescriptorRegistry,
    request: &MatchRequest,
    bindings: &BTreeMap<BindingId, TypeDescriptorRef>,
) -> Result<(), MatchError> {
    let Some(predicate) = &request.plan.predicate else {
        return Ok(());
    };
    validate_expr_node(registry, request, predicate, bindings)?;
    validate_or_exports(predicate)?;
    Ok(())
}

fn validate_expr_node(
    registry: &DescriptorRegistry,
    request: &MatchRequest,
    expression: &MatchExpr,
    bindings: &BTreeMap<BindingId, TypeDescriptorRef>,
) -> Result<(), MatchError> {
    match expression {
        MatchExpr::FieldValue {
            field,
            operator,
            value,
        } => {
            let attribute = resolve_bound_field(registry, field, bindings)?;
            if attribute.value_type.as_str() != value.value_type_name() {
                return Err(invalid(
                    "literal_type_mismatch",
                    "typed comparisons require the same scalar value type, including numeric types; use the generic Plan builder or raw TypeQL for TypeDB cross-numeric-type semantics",
                )
                .at(MatchErrorPathSegment::Field(field.field.clone())));
            }
            validate_operator(*operator, attribute.value_type, true)
                .map_err(|error| error.at(MatchErrorPathSegment::Field(field.field.clone())))?;
            if *operator == ComparisonOp::Regex {
                let AttributeValue::String(pattern) = value else {
                    unreachable!("value-type validation requires a string regex literal")
                };
                regex::Regex::new(pattern).map_err(|error| {
                    invalid(
                        "invalid_regex",
                        "regex predicate must contain a syntactically valid regular expression",
                    )
                    .at(MatchErrorPathSegment::Field(field.field.clone()))
                    .with_detail("cause", error.to_string())
                })?;
            }
        }
        MatchExpr::FieldComparison {
            left,
            operator,
            right,
        } => {
            let left_attr = resolve_bound_field(registry, left, bindings)?;
            let right_attr = resolve_bound_field(registry, right, bindings)?;
            if left_attr.value_type != right_attr.value_type {
                return Err(invalid(
                    "field_type_mismatch",
                    "typed comparisons require the same scalar value type, including numeric types; use the generic Plan builder or raw TypeQL for TypeDB cross-numeric-type semantics",
                )
                .at(MatchErrorPathSegment::Field(right.field.clone())));
            }
            validate_operator(*operator, left_attr.value_type, false)
                .map_err(|error| error.at(MatchErrorPathSegment::Field(left.field.clone())))?;
        }
        MatchExpr::ScalarComparison {
            left,
            operator,
            right,
        } => {
            if !matches!(left, MatchScalarOperand::Function { .. })
                && !matches!(right, MatchScalarOperand::Function { .. })
            {
                return Err(invalid(
                    "function_comparison_missing_call",
                    "schema-function scalar comparisons require at least one function result",
                )
                .at(MatchErrorPathSegment::Predicate));
            }
            if matches!(
                operator,
                ComparisonOp::Contains
                    | ComparisonOp::StartsWith
                    | ComparisonOp::EndsWith
                    | ComparisonOp::Regex
            ) {
                return Err(invalid(
                    "function_comparison_operator_unsupported",
                    "schema-function comparisons admit only equality and scalar ordering operators",
                )
                .at(MatchErrorPathSegment::Predicate));
            }
            let left_type = validate_scalar_operand(registry, left, bindings)?;
            let right_type = validate_scalar_operand(registry, right, bindings)?;
            if left_type != right_type {
                return Err(invalid(
                    "function_comparison_type_mismatch",
                    "schema-function scalar comparison requires identical operand domains",
                )
                .at(MatchErrorPathSegment::Predicate));
            }
            validate_operator(*operator, ValueType::from(left_type), true)
                .map_err(|error| error.at(MatchErrorPathSegment::Predicate))?;
        }
        MatchExpr::FieldPresence { field, .. } => {
            resolve_bound_field(registry, field, bindings)?;
        }
        MatchExpr::BindingIid { binding, iid } => {
            if !bindings.contains_key(binding) {
                return Err(invalid(
                    "unknown_binding",
                    "IID predicate references an undeclared binding",
                )
                .at(MatchErrorPathSegment::Binding(*binding)));
            }
            if !is_canonical_thing_iid(iid) {
                return Err(invalid(
                    "invalid_iid",
                    "IID predicates require a canonical TypeDB thing IID",
                )
                .at(MatchErrorPathSegment::Binding(*binding)));
            }
        }
        MatchExpr::RoleEdge {
            id,
            relation,
            role,
            player,
        } => {
            let relation_descriptor = bindings.get(relation).ok_or_else(|| {
                invalid(
                    "unknown_binding",
                    "role edge references an undeclared relation binding",
                )
                .at(MatchErrorPathSegment::RoleEdge(*id))
            })?;
            let TypeDescriptorRef::Relation(relation_descriptor) = relation_descriptor else {
                return Err(invalid(
                    "role_owner_not_relation",
                    "role-edge owner binding must target a relation",
                )
                .at(MatchErrorPathSegment::RoleEdge(*id)));
            };
            let relation_id = registry
                .descriptor_id(&relation_descriptor.type_name)
                .expect("resolved descriptor remains registered");
            if !registry.is_same_or_subtype(&relation_id, &role.owner) {
                return Err(invalid(
                    "cross_owner_role",
                    "role identity is not owned by the relation binding descriptor or one of its ancestors",
                )
                .at(MatchErrorPathSegment::Role(role.clone())));
            }
            let canonical_role = registry.role_id(&role.owner, &role.name).ok_or_else(|| {
                invalid(
                    "unknown_role",
                    "role is not present on the relation descriptor",
                )
                .at(MatchErrorPathSegment::Role(role.clone()))
            })?;
            if canonical_role != *role {
                return Err(
                    invalid("non_canonical_role", "role identity is not canonical")
                        .at(MatchErrorPathSegment::Role(role.clone())),
                );
            }
            if !registry.role_reference_is_compatible(&relation_id, &role.owner, &role.name) {
                return Err(invalid(
                    "cross_owner_role",
                    "role identity does not denote an effective inherited role on the relation binding descriptor",
                )
                .at(MatchErrorPathSegment::Role(role.clone())));
            }
            let player_descriptor = bindings.get(player).ok_or_else(|| {
                invalid(
                    "unknown_binding",
                    "role edge references an undeclared player binding",
                )
                .at(MatchErrorPathSegment::RoleEdge(*id))
            })?;
            let player_name = player_descriptor.type_name();
            let player_binding = request
                .plan
                .bindings
                .iter()
                .find(|binding| binding.id == *player)
                .expect("resolved player binding remains declared");
            let descriptor_role = relation_descriptor.role(&role.name).expect("resolved role");
            if !role_accepts_binding(
                registry,
                player_name,
                player_binding.match_mode,
                &descriptor_role.player_type_names,
            ) {
                return Err(invalid(
                    "incompatible_role_player",
                    "player binding is not compatible with the relation role",
                )
                .at(MatchErrorPathSegment::RoleEdge(*id)));
            }
        }
        MatchExpr::Reachable {
            relation,
            role_from,
            role_to,
            source,
            target,
            ..
        } => {
            let relation_descriptor = resolve_descriptor(registry, relation)
                .map_err(|error| error.at(MatchErrorPathSegment::Predicate))?;
            let TypeDescriptorRef::Relation(relation_descriptor) = relation_descriptor else {
                return Err(invalid(
                    "reachable_relation_not_relation",
                    "bounded reachability requires an exact relation descriptor",
                )
                .at(MatchErrorPathSegment::Predicate));
            };
            let canonical_relation = registry
                .descriptor_id(&relation_descriptor.type_name)
                .expect("resolved descriptor remains registered");
            if canonical_relation != *relation {
                return Err(invalid(
                    "non_canonical_reachable_relation",
                    "bounded reachability relation identity is not canonical",
                )
                .at(MatchErrorPathSegment::Predicate));
            }
            for (role, endpoint, endpoint_name) in
                [(role_from, source, "source"), (role_to, target, "target")]
            {
                if role.owner != *relation {
                    return Err(invalid(
                        "reachable_role_owner_mismatch",
                        "bounded reachability roles must be owned by its exact relation descriptor",
                    )
                    .at(MatchErrorPathSegment::Role(role.clone())));
                }
                let canonical_role = registry.role_id(relation, &role.name).ok_or_else(|| {
                    invalid(
                        "unknown_role",
                        "bounded reachability role is not present on the relation descriptor",
                    )
                    .at(MatchErrorPathSegment::Role(role.clone()))
                })?;
                if canonical_role != *role {
                    return Err(
                        invalid("non_canonical_role", "role identity is not canonical")
                            .at(MatchErrorPathSegment::Role(role.clone())),
                    );
                }
                let endpoint_descriptor = bindings.get(endpoint).ok_or_else(|| {
                    invalid(
                        "unknown_binding",
                        "bounded reachability references an undeclared endpoint binding",
                    )
                    .at(MatchErrorPathSegment::Binding(*endpoint))
                })?;
                let endpoint_binding = request
                    .plan
                    .bindings
                    .iter()
                    .find(|binding| binding.id == *endpoint)
                    .expect("resolved endpoint binding remains declared");
                let descriptor_role = relation_descriptor
                    .role(&role.name)
                    .expect("registry-resolved role remains present");
                if !role_accepts_binding(
                    registry,
                    endpoint_descriptor.type_name(),
                    endpoint_binding.match_mode,
                    &descriptor_role.player_type_names,
                ) {
                    return Err(invalid(
                        "incompatible_reachable_endpoint",
                        "bounded reachability endpoint binding is not compatible with its relation role",
                    )
                    .at(MatchErrorPathSegment::Role(role.clone()))
                    .with_detail("endpoint", endpoint_name));
                }
            }
        }
        MatchExpr::And { expressions } | MatchExpr::Or { expressions } => {
            for child in expressions {
                validate_expr_node(registry, request, child, bindings)?;
            }
        }
        MatchExpr::Not { expression } => {
            validate_expr_node(registry, request, expression, bindings)?
        }
    }
    Ok(())
}

fn validate_scalar_operand(
    registry: &DescriptorRegistry,
    operand: &MatchScalarOperand,
    bindings: &BTreeMap<BindingId, TypeDescriptorRef>,
) -> Result<ValueTypeTag, MatchError> {
    match operand {
        MatchScalarOperand::Field { field } => Ok(ValueTypeTag::from(
            resolve_bound_field(registry, field, bindings)?.value_type,
        )),
        MatchScalarOperand::Value { value } => Ok(value.value_type()),
        MatchScalarOperand::Function { call } => validate_function_call(registry, call, bindings),
    }
}

fn validate_function_call(
    registry: &DescriptorRegistry,
    call: &MatchFunctionCall,
    bindings: &BTreeMap<BindingId, TypeDescriptorRef>,
) -> Result<ValueTypeTag, MatchError> {
    let projection = registry.projected_function(&call.function).ok_or_else(|| {
        invalid(
            "unknown_projected_function",
            "function token is absent from the verified generated projection",
        )
        .at(MatchErrorPathSegment::Predicate)
    })?;
    if projection.parameters().len() != call.arguments.len() {
        return Err(invalid(
            "function_argument_arity",
            "function call argument count does not match the projected signature",
        )
        .at(MatchErrorPathSegment::Predicate));
    }
    for (parameter, argument) in projection.parameters().iter().zip(&call.arguments) {
        validate_function_argument(registry, parameter.type_ref(), argument, bindings)?;
    }
    let FunctionReturnProjection::Scalar(result) = projection.returns() else {
        return Err(invalid(
            "function_return_shape_unsupported",
            "generated match functions require one scalar return",
        )
        .at(MatchErrorPathSegment::Predicate));
    };
    if result.optional() {
        return Err(invalid(
            "optional_function_return_unsupported",
            "generated match functions require a non-optional scalar return",
        )
        .at(MatchErrorPathSegment::Predicate));
    }
    let ProjectedTypeRef::Scalar(value_type) = result.type_ref() else {
        return Err(invalid(
            "function_return_domain_unsupported",
            "generated match functions require a built-in scalar return",
        )
        .at(MatchErrorPathSegment::Predicate));
    };
    Ok(*value_type)
}

fn validate_function_argument(
    registry: &DescriptorRegistry,
    expected: &ProjectedTypeRef,
    argument: &MatchFunctionArgument,
    bindings: &BTreeMap<BindingId, TypeDescriptorRef>,
) -> Result<(), MatchError> {
    let valid = match (expected, argument) {
        (ProjectedTypeRef::Scalar(expected), MatchFunctionArgument::Value { value }) => {
            *expected == value.value_type()
        }
        (ProjectedTypeRef::Scalar(expected), MatchFunctionArgument::Call { call }) => {
            *expected == validate_function_call(registry, call, bindings)?
        }
        (ProjectedTypeRef::Model(expected), MatchFunctionArgument::Binding { binding }) => {
            let actual = bindings.get(binding).ok_or_else(|| {
                invalid(
                    "unknown_binding",
                    "function argument references an undeclared binding",
                )
                .at(MatchErrorPathSegment::Binding(*binding))
            })?;
            let actual_id = registry
                .descriptor_id(actual.type_name())
                .expect("resolved descriptor remains registered");
            descriptor_id_from_type(expected.id())
                .is_some_and(|expected_id| registry.is_same_or_subtype(&actual_id, &expected_id))
        }
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(invalid(
            "function_argument_type",
            "function argument does not match the exact projected signature",
        )
        .at(MatchErrorPathSegment::Predicate))
    }
}

fn descriptor_id_from_type(id: &TypeId) -> Option<DescriptorId> {
    let prefix = match id.kind() {
        TypeKind::Entity => "entity",
        TypeKind::Relation => "relation",
        TypeKind::Attribute | TypeKind::Struct => return None,
    };
    Some(DescriptorId::new(format!("{prefix}:{}", id.label())))
}

fn validate_or_exports(expression: &MatchExpr) -> Result<BTreeSet<BindingId>, MatchError> {
    match expression {
        MatchExpr::FieldValue { field, .. } => Ok(BTreeSet::from([field.binding])),
        MatchExpr::FieldPresence { field, .. } => Ok(BTreeSet::from([field.binding])),
        MatchExpr::BindingIid { binding, .. } => Ok(BTreeSet::from([*binding])),
        MatchExpr::FieldComparison { left, right, .. } => {
            Ok(BTreeSet::from([left.binding, right.binding]))
        }
        MatchExpr::ScalarComparison { left, right, .. } => {
            let mut bindings = BTreeSet::new();
            collect_scalar_operand_bindings(left, &mut bindings);
            collect_scalar_operand_bindings(right, &mut bindings);
            Ok(bindings)
        }
        MatchExpr::RoleEdge {
            relation, player, ..
        } => Ok(BTreeSet::from([*relation, *player])),
        MatchExpr::Reachable { source, target, .. } => Ok(BTreeSet::from([*source, *target])),
        MatchExpr::And { expressions } => {
            let mut definite = BTreeSet::new();
            for child in expressions {
                definite.extend(validate_or_exports(child)?);
            }
            Ok(definite)
        }
        MatchExpr::Or { expressions } => {
            let mut children = expressions.iter();
            let first = validate_or_exports(children.next().expect("structure checked"))?;
            for child in children {
                let branch = validate_or_exports(child)?;
                if branch != first {
                    return Err(invalid(
                        "partial_or_binding",
                        "every OR branch must definitely bind the same variables",
                    )
                    .at(MatchErrorPathSegment::Predicate));
                }
            }
            Ok(first)
        }
        MatchExpr::Not { expression } => {
            validate_or_exports(expression)?;
            Ok(BTreeSet::new())
        }
    }
}

fn validate_topology(request: &MatchRequest) -> Result<(), MatchError> {
    if request.plan.bindings.len() <= 1 {
        return Ok(());
    }
    let mut adjacency: BTreeMap<BindingId, BTreeSet<BindingId>> = request
        .plan
        .bindings
        .iter()
        .map(|binding| (binding.id, BTreeSet::new()))
        .collect();
    if let Some(predicate) = &request.plan.predicate {
        for (left, right) in definite_positive_edges(predicate, false) {
            adjacency.entry(left).or_default().insert(right);
            adjacency.entry(right).or_default().insert(left);
        }
    }
    for pair in &request.plan.allowed_cross_joins {
        adjacency.entry(pair.left).or_default().insert(pair.right);
        adjacency.entry(pair.right).or_default().insert(pair.left);
    }

    let start = request.plan.bindings[0].id;
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::from([start]);
    while let Some(binding) = queue.pop_front() {
        if visited.insert(binding) {
            queue.extend(adjacency[&binding].iter().copied());
        }
    }
    if visited.len() != request.plan.bindings.len() {
        return Err(invalid(
            "disconnected_plan",
            "positive match graph is disconnected without explicit cross-join permission",
        )
        .at(MatchErrorPathSegment::Plan)
        .with_detail(
            "unreachable_bindings",
            request
                .plan
                .bindings
                .iter()
                .filter(|binding| !visited.contains(&binding.id))
                .map(|binding| binding.id.to_string())
                .collect::<Vec<_>>(),
        ));
    }
    Ok(())
}

fn definite_positive_edges(
    expression: &MatchExpr,
    negated: bool,
) -> BTreeSet<(BindingId, BindingId)> {
    if negated {
        return BTreeSet::new();
    }
    match expression {
        MatchExpr::FieldValue { .. }
        | MatchExpr::FieldPresence { .. }
        | MatchExpr::BindingIid { .. } => BTreeSet::new(),
        MatchExpr::FieldComparison { left, right, .. } => {
            BTreeSet::from([canonical_edge(left.binding, right.binding)])
        }
        MatchExpr::ScalarComparison { left, right, .. } => {
            let mut bindings = BTreeSet::new();
            collect_scalar_operand_bindings(left, &mut bindings);
            collect_scalar_operand_bindings(right, &mut bindings);
            let bindings = bindings.into_iter().collect::<Vec<_>>();
            let mut edges = BTreeSet::new();
            for (index, left) in bindings.iter().enumerate() {
                for right in &bindings[index + 1..] {
                    edges.insert(canonical_edge(*left, *right));
                }
            }
            edges
        }
        MatchExpr::RoleEdge {
            relation, player, ..
        } => BTreeSet::from([canonical_edge(*relation, *player)]),
        MatchExpr::Reachable { source, target, .. } => {
            BTreeSet::from([canonical_edge(*source, *target)])
        }
        MatchExpr::And { expressions } => expressions
            .iter()
            .flat_map(|child| definite_positive_edges(child, false))
            .collect(),
        MatchExpr::Or { expressions } => {
            let mut children = expressions.iter();
            let Some(first) = children.next() else {
                return BTreeSet::new();
            };
            children.fold(definite_positive_edges(first, false), |common, child| {
                common
                    .intersection(&definite_positive_edges(child, false))
                    .copied()
                    .collect()
            })
        }
        MatchExpr::Not { expression } => definite_positive_edges(expression, true),
    }
}

fn collect_scalar_operand_bindings(
    operand: &MatchScalarOperand,
    bindings: &mut BTreeSet<BindingId>,
) {
    match operand {
        MatchScalarOperand::Field { field } => {
            bindings.insert(field.binding);
        }
        MatchScalarOperand::Value { .. } => {}
        MatchScalarOperand::Function { call } => collect_function_call_bindings(call, bindings),
    }
}

fn collect_function_call_bindings(call: &MatchFunctionCall, bindings: &mut BTreeSet<BindingId>) {
    for argument in &call.arguments {
        match argument {
            MatchFunctionArgument::Binding { binding } => {
                bindings.insert(*binding);
            }
            MatchFunctionArgument::Value { .. } => {}
            MatchFunctionArgument::Call { call } => collect_function_call_bindings(call, bindings),
        }
    }
}

fn validate_operation(
    registry: &DescriptorRegistry,
    request: &MatchRequest,
    bindings: &BTreeMap<BindingId, TypeDescriptorRef>,
) -> Result<(StableOrderSpec, BTreeMap<BindingId, StableOrderSpec>), MatchError> {
    match &request.operation {
        MatchOperation::FetchRows {
            output,
            order,
            cardinality,
            ..
        } => {
            for (index, slot) in output_slots(output).enumerate() {
                if slot.is_collection() {
                    return Err(invalid(
                        "collection_requires_page_root",
                        "collected output is valid only for distinct-root page operations",
                    )
                    .at(MatchErrorPathSegment::OutputSlot(index)));
                }
            }
            let selected: BTreeSet<_> = output_slots(output).map(FetchSlot::binding).collect();
            validate_order_scope(registry, order, bindings, &selected, "selected")?;
            // Only a window that cuts rows off needs a total order to say
            // which rows it keeps.
            if *cardinality == RowCardinality::BoundedMany {
                Ok((
                    derive_stable_order(registry, order, bindings, selected.iter().copied())?,
                    BTreeMap::new(),
                ))
            } else {
                Ok((StableOrderSpec::default(), BTreeMap::new()))
            }
        }
        MatchOperation::PageBy {
            root,
            output,
            order,
            ..
        } => {
            let mut root_slots = 0;
            let mut collection_orders = BTreeMap::new();
            for (index, slot) in output_slots(output).enumerate() {
                if slot.binding() == *root {
                    if slot.is_collection() {
                        return Err(invalid(
                            "collected_page_root",
                            "page root must be a singular output slot",
                        )
                        .at(MatchErrorPathSegment::OutputSlot(index)));
                    }
                    root_slots += 1;
                } else if !slot.is_collection() {
                    return Err(invalid(
                        "singular_non_root_page_slot",
                        "every non-root page output must be collected",
                    )
                    .at(MatchErrorPathSegment::OutputSlot(index)));
                }
                if let FetchSlot::Collect { binding, order, .. } = slot {
                    validate_order_scope(
                        registry,
                        order,
                        bindings,
                        &BTreeSet::from([*binding]),
                        "collection",
                    )?;
                    collection_orders.insert(
                        *binding,
                        derive_stable_order(registry, order, bindings, [*binding])?,
                    );
                }
            }
            if root_slots != 1 {
                return Err(invalid(
                    "missing_page_root",
                    "page root must appear exactly once as a singular output slot",
                )
                .at(MatchErrorPathSegment::Output));
            }
            validate_order_scope(registry, order, bindings, &BTreeSet::from([*root]), "root")?;
            Ok((
                derive_stable_order(registry, order, bindings, [*root])?,
                collection_orders,
            ))
        }
        MatchOperation::CountBy { .. } | MatchOperation::ExistsBy { .. } => {
            Ok((StableOrderSpec::default(), BTreeMap::new()))
        }
        MatchOperation::ReduceBy { reducers, .. }
        | MatchOperation::ReduceByField { reducers, .. }
        | MatchOperation::ReduceByFields { reducers, .. } => {
            match &request.operation {
                MatchOperation::ReduceByField { group, .. } => {
                    resolve_bound_field(registry, group, bindings)?;
                }
                MatchOperation::ReduceByFields { groups, .. } => {
                    for group in groups {
                        resolve_bound_field(registry, group, bindings)?;
                    }
                }
                _ => {}
            }
            for term in reducers {
                let Some(field) = &term.input else { continue };
                let attribute = resolve_bound_field(registry, field, bindings)?;
                if attribute.is_ordered
                    || attribute
                        .cardinality()
                        .is_some_and(|(_, max)| max != Some(1))
                {
                    return Err(invalid(
                        "non_scalar_reduce_field",
                        "reducer inputs must be scalar descriptor ownerships",
                    )
                    .at(MatchErrorPathSegment::Field(field.field.clone())));
                }
                if term.reduction.requires_input()
                    && !matches!(attribute.value_type.as_str(), "long" | "integer" | "double")
                {
                    return Err(invalid(
                        "reduce_input_domain",
                        "this reducer requires a uniform numeric scalar input",
                    )
                    .at(MatchErrorPathSegment::Field(field.field.clone())));
                }
            }
            Ok((StableOrderSpec::default(), BTreeMap::new()))
        }
    }
}

fn validate_order_scope(
    registry: &DescriptorRegistry,
    order: &[MatchOrder],
    bindings: &BTreeMap<BindingId, TypeDescriptorRef>,
    allowed: &BTreeSet<BindingId>,
    scope: &'static str,
) -> Result<(), MatchError> {
    let mut fields = BTreeSet::new();
    for term in order {
        if !allowed.contains(&term.field.binding) {
            return Err(invalid(
                "order_scope_mismatch",
                "order field is outside the operation's permitted binding scope",
            )
            .at(MatchErrorPathSegment::Field(term.field.field.clone()))
            .with_detail("scope", scope));
        }
        let attribute = resolve_bound_field(registry, &term.field, bindings)?;
        if attribute.is_ordered
            || attribute
                .cardinality()
                .is_some_and(|(_, max)| max != Some(1))
        {
            return Err(invalid(
                "non_scalar_order_field",
                "order fields must be scalar descriptor ownerships",
            )
            .at(MatchErrorPathSegment::Field(term.field.field.clone())));
        }
        if !fields.insert(term.field.clone()) {
            return Err(invalid(
                "duplicate_order_field",
                "one order field cannot appear twice",
            )
            .at(MatchErrorPathSegment::Field(term.field.field.clone())));
        }
    }
    Ok(())
}

fn derive_stable_order(
    registry: &DescriptorRegistry,
    public: &[MatchOrder],
    bindings: &BTreeMap<BindingId, TypeDescriptorRef>,
    identity_bindings: impl IntoIterator<Item = BindingId>,
) -> Result<StableOrderSpec, MatchError> {
    let mut terms: Vec<_> = public
        .iter()
        .cloned()
        .map(|order| StableOrderTerm {
            order,
            origin: StableOrderOrigin::Public,
        })
        .collect();
    let public_fields: BTreeSet<_> = public.iter().map(|term| term.field.clone()).collect();

    for binding in identity_bindings {
        let descriptor = bindings.get(&binding).expect("operation binding resolved");
        let mut candidates: Vec<_> = descriptor_attributes(descriptor)
            .iter()
            .filter(|attribute| is_stable_unique_scalar(attribute))
            .collect();
        candidates.sort_by(|left, right| left.field_name.cmp(&right.field_name));
        // The plan adapter always appends the selected concept IIDs.
        let Some(candidate) = candidates.first() else {
            continue;
        };
        let descriptor_id = registry
            .descriptor_id(descriptor.type_name())
            .expect("resolved descriptor remains registered");
        let bound = BoundFieldId::new(
            binding,
            registry
                .field_id(&descriptor_id, &candidate.field_name)
                .expect("candidate belongs to descriptor"),
        );
        if !public_fields.contains(&bound) {
            terms.push(StableOrderTerm {
                order: MatchOrder {
                    field: bound,
                    direction: SortDirection::Ascending,
                    missing: super::model::MissingOrder::Reject,
                },
                origin: StableOrderOrigin::UniqueTieBreaker,
            });
        }
    }
    Ok(StableOrderSpec { terms })
}

fn resolve_bound_field<'a>(
    registry: &DescriptorRegistry,
    field: &BoundFieldId,
    bindings: &'a BTreeMap<BindingId, TypeDescriptorRef>,
) -> Result<&'a OwnedAttributeDescriptor, MatchError> {
    let descriptor = bindings.get(&field.binding).ok_or_else(|| {
        invalid("unknown_binding", "field references an undeclared binding")
            .at(MatchErrorPathSegment::Field(field.field.clone()))
    })?;
    let descriptor_id = registry
        .descriptor_id(descriptor.type_name())
        .expect("resolved descriptor remains registered");
    if !registry.is_same_or_subtype(&descriptor_id, &field.field.owner) {
        return Err(invalid(
            "cross_owner_field",
            "field identity is not owned by its bound descriptor or one of its ancestors",
        )
        .at(MatchErrorPathSegment::Field(field.field.clone())));
    }
    let canonical = registry
        .field_id(&field.field.owner, &field.field.name)
        .ok_or_else(|| {
            invalid(
                "unknown_field",
                "field is not present on its reference owner descriptor",
            )
            .at(MatchErrorPathSegment::Field(field.field.clone()))
        })?;
    if canonical != field.field {
        return Err(
            invalid("non_canonical_field", "field identity is not canonical")
                .at(MatchErrorPathSegment::Field(field.field.clone())),
        );
    }
    if !registry.field_reference_is_compatible(
        &descriptor_id,
        &field.field.owner,
        &field.field.name,
    ) {
        return Err(invalid(
            "cross_owner_field",
            "field identity does not denote an effective inherited field on its bound descriptor",
        )
        .at(MatchErrorPathSegment::Field(field.field.clone())));
    }
    descriptor_attributes(descriptor)
        .iter()
        .find(|attribute| attribute.field_name == field.field.name)
        .ok_or_else(|| invalid("unknown_field", "canonical field lookup failed closed"))
}

fn resolve_descriptor(
    registry: &DescriptorRegistry,
    id: &DescriptorId,
) -> Result<TypeDescriptorRef, MatchError> {
    let Some((kind, type_name)) = id.as_str().split_once(':') else {
        return Err(invalid(
            "malformed_descriptor_id",
            "descriptor identity must contain a kind-qualified type name",
        ));
    };
    if type_name.is_empty() || !matches!(kind, "entity" | "relation") {
        return Err(invalid(
            "malformed_descriptor_id",
            "descriptor identity has an unsupported kind or empty type name",
        ));
    }
    let descriptor = registry.get(type_name).ok_or_else(|| {
        invalid(
            "unknown_descriptor",
            "binding descriptor is not registered in the current schema",
        )
        .with_detail("descriptor", id.as_str())
    })?;
    if registry.descriptor_id(type_name).as_ref() != Some(id) {
        return Err(invalid(
            "descriptor_kind_mismatch",
            "descriptor identity kind does not match the registered descriptor",
        ));
    }
    Ok(descriptor)
}

fn descriptor_kind(descriptor: &TypeDescriptorRef) -> ThingKind {
    match descriptor {
        TypeDescriptorRef::Entity(_) => ThingKind::Entity,
        TypeDescriptorRef::Relation(_) => ThingKind::Relation,
    }
}

fn descriptor_attributes(descriptor: &TypeDescriptorRef) -> &[OwnedAttributeDescriptor] {
    match descriptor {
        TypeDescriptorRef::Entity(descriptor) => &descriptor.owned_attributes,
        TypeDescriptorRef::Relation(descriptor) => &descriptor.owned_attributes,
    }
}

fn role_accepts_binding(
    registry: &DescriptorRegistry,
    binding_type: &str,
    match_mode: MatchMode,
    allowed_types: &[String],
) -> bool {
    let Some(binding) = registry.descriptor_id(binding_type) else {
        return false;
    };
    allowed_types.iter().any(|allowed| {
        let Some(allowed) = registry.descriptor_id(allowed) else {
            return false;
        };
        registry.is_same_or_subtype(&binding, &allowed)
            || (match_mode == MatchMode::Subtypes
                && registry.is_same_or_subtype(&allowed, &binding))
    })
}

fn validate_operator(
    operator: ComparisonOp,
    value_type: ValueType,
    literal_rhs: bool,
) -> Result<(), MatchError> {
    let valid = match value_type {
        ValueType::String if literal_rhs => true,
        ValueType::String => !matches!(
            operator,
            ComparisonOp::Contains
                | ComparisonOp::StartsWith
                | ComparisonOp::EndsWith
                | ComparisonOp::Regex
        ),
        ValueType::Boolean => matches!(operator, ComparisonOp::Equal | ComparisonOp::NotEqual),
        _ => !matches!(
            operator,
            ComparisonOp::Contains
                | ComparisonOp::StartsWith
                | ComparisonOp::EndsWith
                | ComparisonOp::Regex
        ),
    };
    if valid {
        Ok(())
    } else {
        Err(invalid(
            "invalid_operator_for_type",
            "comparison operator is not supported by the descriptor value type",
        ))
    }
}

fn validate_safe_value(value: &AttributeValue) -> Result<(), MatchError> {
    let valid = match value {
        AttributeValue::Double(value) => value.is_finite(),
        AttributeValue::Date(value) => valid_date(value),
        AttributeValue::DateTime(value) => valid_datetime(value, false),
        AttributeValue::DateTimeTZ(value) => valid_datetime(value, true),
        AttributeValue::Decimal(value) => parse_decimal(value).is_some(),
        AttributeValue::Duration(value) => valid_duration(value),
        AttributeValue::String(_) | AttributeValue::Long(_) | AttributeValue::Boolean(_) => true,
    };
    if valid {
        Ok(())
    } else {
        Err(invalid(
            "unsafe_literal",
            "literal contains a non-finite number or malformed canonical temporal/decimal value",
        )
        .at(MatchErrorPathSegment::Predicate))
    }
}

fn valid_date(value: &str) -> bool {
    value
        .parse::<CanonicalDate>()
        .is_ok_and(|parsed| parsed.to_string() == value)
        || released_valid_date(value)
}

fn released_valid_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let Ok(year) = value[0..4].parse::<u32>() else {
        return false;
    };
    let Ok(month) = value[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(day) = value[8..10].parse::<u32>() else {
        return false;
    };
    if year == 0 || !(1..=12).contains(&month) {
        return false;
    }
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    day >= 1 && day <= days[(month - 1) as usize]
}

fn valid_datetime(value: &str, timezone_required: bool) -> bool {
    if timezone_required && value.ends_with(']') {
        return type_bridge_schema::parse_provider_datetime_tz_evidence(value).is_ok_and(
            |parsed| {
                matches!(
                    crate::runtime_projection::attribute_value_from_canonical(
                        &CanonicalValue::DateTimeTz(parsed)
                    ),
                    AttributeValue::DateTimeTZ(canonical) if canonical == value
                )
            },
        );
    }
    let canonical = if timezone_required {
        value
            .parse::<CanonicalDateTimeTz>()
            .is_ok_and(|parsed| parsed.to_string() == value)
    } else {
        value
            .parse::<CanonicalDateTime>()
            .is_ok_and(|parsed| parsed.to_string() == value)
    };
    canonical || released_valid_datetime(value, timezone_required)
}

// Preserve the released four-digit lexical path; new forms must be canonical above.
fn released_valid_datetime(value: &str, timezone_required: bool) -> bool {
    let Some((date, time)) = value.split_once('T') else {
        return false;
    };
    if !released_valid_date(date) {
        return false;
    }
    let (clock, has_timezone) = if let Some(clock) = time.strip_suffix('Z') {
        (clock, true)
    } else if let Some(index) = time
        .char_indices()
        .skip(1)
        .find_map(|(index, character)| matches!(character, '+' | '-').then_some(index))
    {
        let (clock, offset) = time.split_at(index);
        (clock, valid_clock(&offset[1..]))
    } else {
        (time, false)
    };
    valid_clock(clock) && has_timezone == timezone_required
}

fn valid_clock(value: &str) -> bool {
    let main = value.split_once('.').map_or(value, |(main, fraction)| {
        if fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
            ""
        } else {
            main
        }
    });
    let parts: Vec<_> = main.split(':').collect();
    if parts.len() != 3 && parts.len() != 2 {
        return false;
    }
    let Ok(hour) = parts[0].parse::<u32>() else {
        return false;
    };
    let Ok(minute) = parts[1].parse::<u32>() else {
        return false;
    };
    let second = if parts.len() == 3 {
        let Ok(second) = parts[2].parse::<u32>() else {
            return false;
        };
        second
    } else {
        0
    };
    hour <= 23 && minute <= 59 && second <= 59
}

fn valid_duration(value: &str) -> bool {
    value.starts_with('P')
        && value.len() > 1
        && value.bytes().skip(1).all(|byte| {
            byte.is_ascii_digit() || matches!(byte, b'Y' | b'M' | b'D' | b'T' | b'H' | b'S' | b'.')
        })
        && value.bytes().skip(1).any(|byte| byte.is_ascii_digit())
}

fn is_stable_unique_scalar(attribute: &OwnedAttributeDescriptor) -> bool {
    let unique = attribute
        .annotations
        .iter()
        .any(|annotation| matches!(annotation, Annotation::Key | Annotation::Unique));
    let scalar = !attribute.is_ordered
        && attribute
            .cardinality()
            .map_or(!attribute.is_optional, |(minimum, maximum)| {
                minimum >= 1 && maximum == Some(1)
            });
    unique && scalar && !attribute.is_optional
}

fn fingerprint_for_request(
    registry: &DescriptorRegistry,
    request: &MatchRequest,
) -> Result<SchemaFingerprint, MatchError> {
    let mut root_specs = request
        .plan
        .bindings
        .iter()
        .map(|binding| {
            (
                binding.descriptor.clone(),
                binding.match_mode == MatchMode::Subtypes,
            )
        })
        .collect::<BTreeSet<_>>();
    if let Some(predicate) = &request.plan.predicate {
        collect_reachability_descriptors(predicate, &mut root_specs);
    }
    let roots = root_specs
        .into_iter()
        .map(|(descriptor, include_subtypes)| {
            DescriptorFingerprintRoot::new(descriptor, include_subtypes)
        })
        .collect::<Vec<_>>();
    let descriptor_fingerprint =
        registry
            .request_relevant_fingerprint(&roots)
            .map_err(|error| {
                invalid(
                    "schema_fingerprint_failed",
                    "request-relevant descriptor closure could not be fingerprinted",
                )
                .at(MatchErrorPathSegment::Request)
                .with_detail("cause", error.to_string())
            })?;
    let function_bound = request
        .plan
        .predicate
        .as_ref()
        .is_some_and(expression_contains_function);
    if !function_bound {
        return Ok(descriptor_fingerprint);
    }
    let semantic = registry
        .projected_function_schema_fingerprint()
        .ok_or_else(|| {
            invalid(
                "function_authority_unavailable",
                "schema-function request has no generated semantic authority",
            )
            .at(MatchErrorPathSegment::Request)
        })?;
    let mut hasher = Sha256::new();
    hasher.update(b"typebridge.match.function-schema/v1\0");
    hasher.update(descriptor_fingerprint.as_str().as_bytes());
    hasher.update(semantic.as_fingerprint().digest().bytes());
    let digest = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(SchemaFingerprint::new(format!(
        "schema-function-sha256-v1:{digest}"
    )))
}

fn expression_contains_function(expression: &MatchExpr) -> bool {
    match expression {
        MatchExpr::ScalarComparison { .. } => true,
        MatchExpr::And { expressions } | MatchExpr::Or { expressions } => {
            expressions.iter().any(expression_contains_function)
        }
        MatchExpr::Not { expression } => expression_contains_function(expression),
        MatchExpr::FieldValue { .. }
        | MatchExpr::FieldComparison { .. }
        | MatchExpr::FieldPresence { .. }
        | MatchExpr::BindingIid { .. }
        | MatchExpr::RoleEdge { .. }
        | MatchExpr::Reachable { .. } => false,
    }
}

fn collect_reachability_descriptors(
    expression: &MatchExpr,
    roots: &mut BTreeSet<(DescriptorId, bool)>,
) {
    match expression {
        MatchExpr::Reachable { relation, .. } => {
            roots.insert((relation.clone(), false));
        }
        MatchExpr::And { expressions } | MatchExpr::Or { expressions } => {
            for expression in expressions {
                collect_reachability_descriptors(expression, roots);
            }
        }
        MatchExpr::Not { expression } => collect_reachability_descriptors(expression, roots),
        MatchExpr::FieldValue { .. }
        | MatchExpr::FieldComparison { .. }
        | MatchExpr::ScalarComparison { .. }
        | MatchExpr::FieldPresence { .. }
        | MatchExpr::BindingIid { .. }
        | MatchExpr::RoleEdge { .. } => {}
    }
}

fn result_shape_id(request: &MatchRequest) -> Result<ResultShapeId, MatchError> {
    let encoded = serde_json::to_vec(&request.operation).map_err(|error| {
        invalid(
            "shape_encode_failed",
            "validated result shape could not be canonically encoded",
        )
        .with_detail("cause", error.to_string())
    })?;
    let digest = Sha256::digest(encoded);
    let digest = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(ResultShapeId::new(format!("shape-sha256-v1:{digest}")))
}

fn next_request_token() -> RequestToken {
    let ordinal = NEXT_REQUEST_TOKEN.fetch_add(1, Ordering::Relaxed);
    let mut bytes = [0_u8; 16];
    bytes[8..].copy_from_slice(&ordinal.to_be_bytes());
    RequestToken::issue(bytes, RequestTokenIssuanceSeal(()))
}

#[cfg(test)]
pub(super) const fn request_token_for_test(bytes: [u8; 16]) -> RequestToken {
    RequestToken::issue(bytes, RequestTokenIssuanceSeal(()))
}

fn validate_bound_field_id(
    limits: StructuralLimits,
    field: &BoundFieldId,
) -> Result<(), MatchError> {
    validate_qualified_member(
        limits,
        "field",
        field.field.owner.as_str(),
        &field.field.name,
    )
}

fn validate_qualified_member(
    limits: StructuralLimits,
    label: &'static str,
    owner: &str,
    member: &str,
) -> Result<(), MatchError> {
    validate_semantic_id(limits, "member_owner", owner)?;
    validate_semantic_id(limits, label, member)?;
    let actual = owner
        .len()
        .checked_add(1)
        .and_then(|length| length.checked_add(member.len()))
        .unwrap_or(usize::MAX);
    if actual > limits.semantic_id_bytes {
        return Err(invalid(
            "invalid_semantic_id",
            "qualified semantic identity exceeds the canonical byte ceiling",
        )
        .with_detail("identity_kind", label)
        .with_detail("actual_bytes", usize_detail(actual)));
    }
    Ok(())
}

fn validate_semantic_id(
    limits: StructuralLimits,
    label: &'static str,
    value: &str,
) -> Result<(), MatchError> {
    if value.is_empty()
        || value.len() > limits.semantic_id_bytes
        || value.chars().any(char::is_control)
    {
        return Err(invalid(
            "invalid_semantic_id",
            "semantic identities must be non-empty, bounded UTF-8 without control characters",
        )
        .with_detail("identity_kind", label)
        .with_detail("actual_bytes", usize_detail(value.len())));
    }
    Ok(())
}

fn require_binding(request: &MatchRequest, binding: BindingId) -> Result<(), MatchError> {
    if request
        .plan
        .bindings
        .iter()
        .any(|candidate| candidate.id == binding)
    {
        Ok(())
    } else {
        Err(invalid(
            "unknown_binding",
            "request references an undeclared binding",
        )
        .at(MatchErrorPathSegment::Binding(binding)))
    }
}

fn output_slots(output: &FetchShape) -> Box<dyn Iterator<Item = &FetchSlot> + '_> {
    match output {
        FetchShape::Positional { slots } => Box::new(slots.iter()),
        FetchShape::Named { slots } => Box::new(slots.iter().map(|named| &named.slot)),
    }
}

fn canonical_edge(left: BindingId, right: BindingId) -> (BindingId, BindingId) {
    if left <= right {
        (left, right)
    } else {
        (right, left)
    }
}

/// Validate a public terminal's order count before a language binding
/// materializes an untrusted foreign sequence.
///
/// Request validation calls the same preflight so raw FFI callers and
/// already-materialized requests receive one stable structured diagnostic.
pub fn validate_public_order_term_count(actual: usize) -> Result<(), MatchError> {
    validate_order_term_count(actual, StructuralLimits::CANONICAL)
}

/// [`validate_public_order_term_count`] under one session's limits.
pub fn validate_order_term_count(
    actual: usize,
    limits: StructuralLimits,
) -> Result<(), MatchError> {
    check_limit(
        "order_terms",
        actual,
        limits.order_terms,
        MatchErrorPathSegment::Operation,
    )
}

/// Validate a projected schema-function arity before a binding materializes
/// its positional argument graph.
///
/// Function calls are predicate nodes, so they share the canonical boolean
/// term ceiling across every generated binding and the neutral request form.
pub fn validate_public_function_argument_count(actual: usize) -> Result<(), MatchError> {
    validate_function_argument_count(actual, StructuralLimits::CANONICAL)
}

/// [`validate_public_function_argument_count`] under one session's limits.
pub fn validate_function_argument_count(
    actual: usize,
    limits: StructuralLimits,
) -> Result<(), MatchError> {
    check_limit(
        "function_arguments",
        actual,
        limits.boolean_terms,
        MatchErrorPathSegment::Predicate,
    )
}

/// Refuse an output shape wider than the session's `selected_slots`.
///
/// Handle composition and request validation both call this, so a shape is
/// refused with one diagnostic whichever stage sees it first.
pub fn validate_selection_count(limits: StructuralLimits, count: usize) -> Result<(), MatchError> {
    selected_slot_cap(
        limits,
        count,
        "selection_cap_exceeded",
        "fetch output exceeds the selected-slot ceiling",
        MatchErrorPathSegment::Output,
    )
}

/// Refuse more reduction group fields than the session's `selected_slots`.
///
/// The group-by composition call and request validation share this check.
pub fn validate_field_group_count(
    limits: StructuralLimits,
    count: usize,
) -> Result<(), MatchError> {
    selected_slot_cap(
        limits,
        count,
        "field_group_tuple_cap_exceeded",
        "tuple-field reductions exceed the selected-slot ceiling",
        MatchErrorPathSegment::Operation,
    )
}

/// Refuse an empty reducer list or more reducer terms than the session's
/// `selected_slots`.
///
/// Request validation and the C terminal descriptor share this check.
pub fn validate_reducer_count(limits: StructuralLimits, count: usize) -> Result<(), MatchError> {
    if count == 0 {
        return Err(invalid(
            "empty_reducers",
            "typed reductions require at least one reducer term",
        )
        .at(MatchErrorPathSegment::Operation));
    }
    selected_slot_cap(
        limits,
        count,
        "reducer_cap_exceeded",
        "typed reductions exceed the selected-slot ceiling",
        MatchErrorPathSegment::Operation,
    )
}

fn selected_slot_cap(
    limits: StructuralLimits,
    count: usize,
    code: &'static str,
    message: &'static str,
    path: MatchErrorPathSegment,
) -> Result<(), MatchError> {
    let maximum = limits
        .selected_slots
        .min(type_bridge_contract::limits::MAX_SELECTED_SLOTS);
    if count <= maximum {
        return Ok(());
    }
    Err(invalid(code, message)
        .at(path)
        .with_detail("actual", usize_detail(count))
        .with_detail("maximum", usize_detail(maximum))
        .with_detail("limit", "selected_slots")
        .with_detail("source", limit_source("selected_slots", maximum)))
}

fn check_limit(
    label: &'static str,
    actual: usize,
    maximum: usize,
    path: MatchErrorPathSegment,
) -> Result<(), MatchError> {
    if actual <= maximum {
        return Ok(());
    }
    Err(resource(
        "structural_limit_exceeded",
        "request structure exceeds a canonical protocol ceiling",
    )
    .with_path(MatchErrorPath::from_segments([path]))
    .with_detail("limit", label)
    .with_detail("actual", usize_detail(actual))
    .with_detail("maximum", usize_detail(maximum))
    .with_detail("source", limit_source(label, maximum)))
}

/// Report whether a refused limit still has its released default value.
fn limit_source(label: &str, maximum: usize) -> &'static str {
    // Schema-function arity shares the boolean-term ceiling.
    let name = if label == "function_arguments" {
        "boolean_terms"
    } else {
        label
    };
    if QueryLimits::CANONICAL.get(name) == Some(maximum) {
        type_bridge_contract::limits::LIMIT_SOURCE_DEFAULT
    } else {
        type_bridge_contract::limits::LIMIT_SOURCE_CONFIGURED
    }
}

fn invalid(code: &'static str, message: &'static str) -> MatchError {
    match_error(MatchErrorCategory::InvalidPlan, code, message)
}

fn resource(code: &'static str, message: &'static str) -> MatchError {
    match_error(MatchErrorCategory::ResourceLimit, code, message)
}

fn match_error(
    category: MatchErrorCategory,
    code: &'static str,
    message: &'static str,
) -> MatchError {
    MatchError::new(category, code, message)
}

fn usize_detail(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use type_bridge_contract::query_plan::ModelValue;
    use type_bridge_contract::temporal::{CanonicalDateTime, CanonicalDateTimeTz};

    use super::*;
    use crate::_descriptor::{
        EntityDescriptor, OwnedAttributeDescriptor, RelationDescriptor, RoleDescriptor,
    };
    use crate::_entity::Annotation;
    use crate::match_request::ids::FieldId;
    use crate::match_request::model::{FetchSlot, MissingOrder, Window};

    #[test]
    fn public_order_preflight_matches_request_validation_ceiling() {
        validate_public_order_term_count(StructuralLimits::CANONICAL.order_terms)
            .expect("canonical maximum");
        let error = validate_public_order_term_count(StructuralLimits::CANONICAL.order_terms + 1)
            .expect_err("first excess term must fail before FFI materialization");
        assert_eq!(error.category(), MatchErrorCategory::ResourceLimit);
        assert_eq!(error.code().as_str(), "structural_limit_exceeded");
        assert_eq!(error.path().segments(), &[MatchErrorPathSegment::Operation]);
    }

    fn person_registry() -> DescriptorRegistry {
        let registry = DescriptorRegistry::new();
        registry
            .register_entity(EntityDescriptor {
                type_name: "person".into(),
                is_abstract: false,
                parent_type: None,
                owned_attributes: vec![OwnedAttributeDescriptor {
                    field_name: "name".into(),
                    attr_name: "person-name".into(),
                    value_type: ValueType::String,
                    annotations: vec![Annotation::Key],
                    is_optional: false,
                    is_ordered: false,
                    doc: None,
                    meta: Default::default(),
                }],
                doc: None,
                meta: Default::default(),
            })
            .unwrap();
        registry
    }

    fn reachability_registry(role_cardinality: Option<(u32, Option<u32>)>) -> DescriptorRegistry {
        let registry = person_registry();
        registry
            .register_relation(RelationDescriptor {
                type_name: "directed-edge".into(),
                is_abstract: false,
                parent_type: None,
                owned_attributes: vec![],
                roles: vec![
                    RoleDescriptor {
                        role_name: "origin".into(),
                        player_type_names: vec!["person".into()],
                        cardinality: role_cardinality,
                        ..Default::default()
                    },
                    RoleDescriptor {
                        role_name: "destination".into(),
                        player_type_names: vec!["person".into()],
                        ..Default::default()
                    },
                ],
                doc: None,
                meta: Default::default(),
            })
            .unwrap();
        registry
    }

    fn reachability_count_request(registry: &DescriptorRegistry) -> MatchRequest {
        let person = registry.descriptor_id("person").unwrap();
        let relation = registry.descriptor_id("directed-edge").unwrap();
        MatchRequest::v1(
            super::super::model::MatchPlan {
                bindings: vec![
                    super::super::model::MatchBinding {
                        id: BindingId::new(0),
                        descriptor: person.clone(),
                        thing_kind: ThingKind::Entity,
                        match_mode: MatchMode::Exact,
                    },
                    super::super::model::MatchBinding {
                        id: BindingId::new(1),
                        descriptor: person,
                        thing_kind: ThingKind::Entity,
                        match_mode: MatchMode::Exact,
                    },
                ],
                predicate: Some(MatchExpr::Reachable {
                    relation: relation.clone(),
                    role_from: super::super::ids::RoleId::new(relation.clone(), "origin"),
                    role_to: super::super::ids::RoleId::new(relation, "destination"),
                    source: BindingId::new(0),
                    target: BindingId::new(1),
                    min_depth: 0,
                    max_depth: 2,
                }),
                allowed_cross_joins: BTreeSet::new(),
            },
            MatchOperation::CountBy {
                root: BindingId::new(0),
            },
        )
    }

    fn one_person(
        operation: impl FnOnce(BindingId, BoundFieldId) -> MatchOperation,
    ) -> (DescriptorRegistry, MatchRequest) {
        let registry = person_registry();
        let descriptor = registry.descriptor_id("person").unwrap();
        let binding = BindingId::new(0);
        let field = BoundFieldId::new(binding, FieldId::new(descriptor.clone(), "name"));
        let request = MatchRequest::v1(
            super::super::model::MatchPlan {
                bindings: vec![super::super::model::MatchBinding {
                    id: binding,
                    descriptor,
                    thing_kind: ThingKind::Entity,
                    match_mode: MatchMode::Exact,
                }],
                predicate: None,
                allowed_cross_joins: BTreeSet::new(),
            },
            operation(binding, field),
        );
        (registry, request)
    }

    fn v2_datetime_lexical_is_accepted(value: &str, timezone_required: bool) -> bool {
        if timezone_required {
            value.parse::<CanonicalDateTimeTz>().is_ok()
                || ModelValue::released_datetime_tz(value).is_ok()
        } else {
            value.parse::<CanonicalDateTime>().is_ok()
                || ModelValue::released_datetime(value).is_ok()
        }
    }

    #[test]
    fn emitted_canonical_temporal_literals_are_safe_filter_values() {
        for value in ["-0001-01-02", "+10000-01-02", "0000-02-29"] {
            assert!(
                validate_safe_value(&AttributeValue::Date(value.into())).is_ok(),
                "{value}"
            );
        }
        for value in ["-9999-01-02T03:04:05", "+10000-01-02T03:04:05.123456789"] {
            assert!(
                validate_safe_value(&AttributeValue::DateTime(value.into())).is_ok(),
                "{value}"
            );
        }
        for value in [
            "2026-11-01T01:30:00-05:00[America/New_York]",
            "2026-11-01T01:30:00-04:00[America/New_York]",
            "1900-01-01T00:00:00+08:27:52[Asia/Seoul]",
        ] {
            assert!(
                validate_safe_value(&AttributeValue::DateTimeTZ(value.into())).is_ok(),
                "{value}"
            );
        }
        for value in [
            "+010000-01-02",
            "-000001-01-02",
            "-0001-01-02; match $x isa person;",
        ] {
            assert!(
                validate_safe_value(&AttributeValue::Date(value.into())).is_err(),
                "{value}"
            );
        }
        for value in [
            "2026-11-01T01:30:00-03:00[America/New_York]",
            "2024-01-01T00:00:00Z[Not/AZone]",
            "2024-01-01T00:00:00+09:00[Asia/Seoul]; match $x isa person;",
            "2024-01-01T00:00:00+09:00[Asia/Seoul][UTC]",
            "2024-01-01T00:00:00+09:00[Asia/Seoul\"]",
            "2024-01-01T00:00:00+09:00[Asia/[Seoul]]",
            "2024-01-01T00:00:00+09:00[Asia/Seoul\n]",
            "2024-01-01T00:00:00 Asia/Seoul",
        ] {
            assert!(
                validate_safe_value(&AttributeValue::DateTimeTZ(value.into())).is_err(),
                "{value}"
            );
        }
    }

    #[test]
    fn v2_compatibility_datetime_lexicals_match_released_v1_validation() {
        let mut cases = vec![
            ("2024-01-01T12".to_owned(), false),
            ("2024-01-01T12:34".to_owned(), false),
            ("2024-01-01T12:34.".to_owned(), false),
            ("2024-01-01T12:34.1".to_owned(), false),
            ("2024-01-01T12:34:59.1234567891".to_owned(), false),
            ("2024-01-01T12:34:59.1.2".to_owned(), false),
            ("2024-01-01T12:34:59:00".to_owned(), false),
            ("2024-01-01T12:34Z".to_owned(), true),
            ("2024-01-01T12:34".to_owned(), true),
            ("2024-01-01T12:34+05:30".to_owned(), true),
            ("2024-01-01T12:34+05:30.1".to_owned(), true),
            ("2024-01-01T12:34+24:00".to_owned(), true),
            ("2024-01-01T12:34+05:30:00:01".to_owned(), true),
        ];
        for second in [0, 1, 58, 59, 60, 99] {
            cases.extend([
                (format!("2024-01-01T12:34:{second:02}"), false),
                (format!("2024-01-01T12:34:{second:02}:00"), false),
                (format!("2024-01-01T12:34:{second:02}Z"), true),
                (format!("2024-01-01T12:34+05:30:{second:02}"), true),
            ]);
        }

        for (value, timezone_required) in cases {
            assert_eq!(
                v2_datetime_lexical_is_accepted(&value, timezone_required),
                valid_datetime(&value, timezone_required),
                "V2 compatibility lexical acceptance drifted from released V1 for {value:?}",
            );
        }
    }

    #[test]
    fn bounded_rows_append_present_unique_scalar_tie_breaker() {
        let (registry, request) = one_person(|binding, _| MatchOperation::FetchRows {
            output: FetchShape::Positional {
                slots: vec![FetchSlot::One { binding }],
            },
            order: vec![],
            window: Window {
                offset: 0,
                limit: 10,
            },
            cardinality: RowCardinality::BoundedMany,
        });

        let validated = validate_match_request(&registry, request).unwrap();
        assert_eq!(validated.stable_order().terms().len(), 1);
        assert_eq!(
            validated.stable_order().terms()[0].origin(),
            StableOrderOrigin::UniqueTieBreaker
        );
        assert_eq!(
            validated.stable_order().terms()[0].order().field.field.name,
            "name"
        );
        assert!(
            validated
                .shape_id()
                .as_str()
                .starts_with("shape-sha256-v1:")
        );
    }

    #[test]
    fn page_persists_validator_derived_collection_orders() {
        let registry = person_registry();
        let descriptor = registry.descriptor_id("person").unwrap();
        let root = BindingId::new(0);
        let collected = BindingId::new(1);
        let request = MatchRequest::v1(
            super::super::model::MatchPlan {
                bindings: vec![
                    super::super::model::MatchBinding {
                        id: root,
                        descriptor: descriptor.clone(),
                        thing_kind: ThingKind::Entity,
                        match_mode: MatchMode::Exact,
                    },
                    super::super::model::MatchBinding {
                        id: collected,
                        descriptor,
                        thing_kind: ThingKind::Entity,
                        match_mode: MatchMode::Exact,
                    },
                ],
                predicate: None,
                allowed_cross_joins: BTreeSet::from([super::super::model::BindingPair::new(
                    root, collected,
                )]),
            },
            MatchOperation::PageBy {
                root,
                output: FetchShape::Positional {
                    slots: vec![
                        FetchSlot::One { binding: root },
                        FetchSlot::Collect {
                            binding: collected,
                            distinct: true,
                            order: Vec::new(),
                        },
                    ],
                },
                order: Vec::new(),
                window: Window {
                    offset: 0,
                    limit: 10,
                },
                include_total: false,
            },
        );

        let validated = validate_match_request(&registry, request).unwrap();
        let order = validated.collection_order(collected).unwrap();
        assert_eq!(order.terms().len(), 1);
        assert_eq!(
            order.terms()[0].origin(),
            StableOrderOrigin::UniqueTieBreaker
        );
        assert_eq!(order.terms()[0].order().field.binding, collected);
        assert!(validated.collection_order(root).is_none());
    }

    #[test]
    fn schema_recheck_ignores_unrelated_registration() {
        let (registry, request) =
            one_person(|binding, _| MatchOperation::CountBy { root: binding });
        let validated = validate_match_request(&registry, request).unwrap();
        registry
            .register_entity(EntityDescriptor {
                type_name: "skill".into(),
                is_abstract: false,
                parent_type: None,
                owned_attributes: vec![],
                doc: None,
                meta: Default::default(),
            })
            .unwrap();
        validated.recheck_schema(&registry).unwrap();
    }

    #[test]
    fn relevant_subtype_stales_polymorphic_request() {
        let (registry, mut request) =
            one_person(|binding, _| MatchOperation::CountBy { root: binding });
        request.plan.bindings[0].match_mode = MatchMode::Subtypes;
        let validated = validate_match_request(&registry, request).unwrap();
        registry
            .register_entity(EntityDescriptor {
                type_name: "employee".into(),
                is_abstract: false,
                parent_type: Some("person".into()),
                owned_attributes: vec![],
                doc: None,
                meta: Default::default(),
            })
            .unwrap();

        let error = validated.recheck_schema(&registry).unwrap_err();
        assert_eq!(error.category(), MatchErrorCategory::StaleSchema);
        assert_eq!(error.code().as_str(), "stale_schema");
    }

    #[test]
    fn unbound_reachability_relation_participates_in_schema_staleness() {
        let original = reachability_registry(None);
        let request = reachability_count_request(&original);
        let validated = validate_match_request(&original, request).unwrap();
        let changed = reachability_registry(Some((1, Some(1))));

        let error = validated.recheck_schema(&changed).unwrap_err();
        assert_eq!(error.category(), MatchErrorCategory::StaleSchema);
        assert_eq!(error.code().as_str(), "stale_schema");
    }

    #[test]
    fn wrong_owner_and_non_finite_literal_fail_before_validation() {
        let (registry, mut request) = one_person(|binding, field| MatchOperation::FetchRows {
            output: FetchShape::Positional {
                slots: vec![FetchSlot::One { binding }],
            },
            order: vec![MatchOrder {
                field,
                direction: SortDirection::Ascending,
                missing: MissingOrder::Reject,
            }],
            window: Window {
                offset: 0,
                limit: 10,
            },
            cardinality: RowCardinality::BoundedMany,
        });
        let wrong = BoundFieldId::new(
            BindingId::new(0),
            FieldId::new(DescriptorId::new("entity:company"), "name"),
        );
        request.plan.predicate = Some(MatchExpr::FieldValue {
            field: wrong,
            operator: ComparisonOp::Equal,
            value: AttributeValue::String("Alice".into()),
        });
        assert_eq!(
            validate_match_request(&registry, request)
                .unwrap_err()
                .code()
                .as_str(),
            "cross_owner_field"
        );

        let (registry, mut request) =
            one_person(|binding, _| MatchOperation::CountBy { root: binding });
        let descriptor = registry.descriptor_id("person").unwrap();
        request.plan.predicate = Some(MatchExpr::FieldValue {
            field: BoundFieldId::new(BindingId::new(0), FieldId::new(descriptor, "name")),
            operator: ComparisonOp::Equal,
            value: AttributeValue::Double(f64::NAN),
        });
        assert_eq!(
            validate_match_request(&registry, request)
                .unwrap_err()
                .code()
                .as_str(),
            "unsafe_literal"
        );
    }

    #[test]
    fn missing_capability_has_structured_error() {
        let (registry, request) =
            one_person(|binding, _| MatchOperation::CountBy { root: binding });
        let validated = validate_match_request(&registry, request).unwrap();
        let error = validated
            .require_capabilities(&CapabilitySet::new())
            .unwrap_err();
        assert_eq!(error.category(), MatchErrorCategory::UnsupportedCapability);
        assert_eq!(error.code().as_str(), "missing_provider_capability");
    }
}
