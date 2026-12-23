//! Canonical native read/write plans.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::*;
use crate::codec::from_canonical_json_with_limits;
use crate::id::TypeKind;
use crate::migration_assertion_wire::{FingerprintWire, RoleIdWire, TypeIdWire};
use crate::query_plan_wire::{
    InputColumnWire, LocalFunctionWire as CommonLocalFunctionWire, QueryBindingWire,
    QueryOperandWire as CommonOperandWire, rebuild_output, rebuild_read_stage,
};
use crate::query_plan_wire::{PlanScalarWire, WireScalar, rebuild_pattern};
type QueryOperandWire = CommonOperandWire<PlanScalarWire>;
type LocalFunctionWire = CommonLocalFunctionWire<PlanScalarWire>;

use crate::schema::{
    AnnotationFactId, AnnotationKindId, AnnotationSubjectId, DeclaredSchema, OwnsFactId,
    PlaysFactId, RelatesFactId, SchemaFact, SchemaFactId,
};

/// Exact discriminator of the additive write-plan format.
pub const QUERY_PLAN_FORMAT: &str = "typebridge.query-plan/v3";
/// Canonicalization version separating staged fingerprints from the removed
/// V2 format.
pub const QUERY_PLAN_CANONICALIZATION: &str = "typebridge.query-plan-c14n/v3";
/// Domain for diagnostic plan shapes, excluding transported caller values.
pub const QUERY_PLAN_SHAPE_FINGERPRINT_DOMAIN: &str = "typebridge.query.plan-shape";
/// A match over retained bindings after selection, a read-only reduction or a final write.
pub const CAP_QUERY_PIPELINE_REMATCH: &str = "query.pipeline.rematch";
/// Nonliteral IID predicates under negation; TypeDB 3.12 cannot safely execute them.
pub const CAP_NEGATED_GIVEN_IID: &str = "query.pattern.negated-given-iid";

/// Whether a frozen semantic profile admits nonliteral IID filters under negation.
#[must_use]
pub fn supports_negated_given_iid(profile: Option<&str>) -> bool {
    profile == Some("typedb-3.13.6/v1")
}

/// String scalar values above the default one-MiB byte ceiling.
pub const CAP_QUERY_INPUT_WIDE_STRINGS: &str = "query.input.wide-strings";

#[path = "query_plan_document.rs"]
mod document;
#[path = "query_plan_expr.rs"]
mod expression;
pub use document::FetchDocumentShape;
pub use expression::{ArithOp, Builtin, Expr};
use expression::{ExprWire, numeric, operand_type};

#[path = "query_plan_builder.rs"]
mod builder;
pub(crate) use builder::FieldRead;
pub use builder::{BuildSelection, PlanBuilder, Site};

/// How a newly bound thing is created or matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum Creation {
    Insert,
    Put,
    PutExact,
}
#[path = "query_plan_bulk.rs"]
mod bulk;
#[path = "query_plan_lint.rs"]
pub mod lint;
use bulk::BulkChunk;
pub use bulk::{
    BuiltPlans, BulkCorrelation, BulkRowSlice, BulkRows, group_bulk_columns, group_bulk_rows,
};

/// A closed match pattern, including a fresh scalar expression assignment.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Pattern {
    /// Assign a fresh value binding in source order.
    Let {
        /// Fresh declared scalar binding.
        binding: BindingId,
        /// Typed expression over present bindings, literals and inputs.
        expr: Expr,
    },
    /// Identify a thing binding, typed by a positive pattern of the same
    /// match, by its canonical provider IID. Root-match only.
    Iid {
        /// Entity or relation binding established by this match.
        binding: BindingId,
        /// Canonical TypeDB thing IID.
        iid: String,
    },
    /// A closed read pattern already carries its wire tag.
    #[serde(untagged)]
    Read(QueryPattern),
}
impl From<QueryPattern> for Pattern {
    fn from(pattern: QueryPattern) -> Self {
        Self::Read(pattern)
    }
}
/// The terminal operation is part of staged plan identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    /// Project read rows.
    Rows,
    /// Count matched read rows.
    Count,
    /// Whether any read row matched.
    Exists,
    /// Execute at least one write stage.
    Write {
        /// Resolve a match count or the same pipeline's projection.
        returns: WriteReturns,
    },
}

/// A write plan's result category.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteReturns {
    /// Number of rows matched by the write pipeline.
    Matched,
    /// Project rows after the writes, in the same pipeline.
    Rows,
}

/// Every capability derivable from closed staged syntax that a staged
/// endpoint advertises.
///
#[must_use]
pub fn query_plan_capability_vocabulary() -> CapabilitySet {
    [
        "query.plan",
        "query.pattern.isa",
        "query.pattern.isa-subtypes",
        "query.pattern.has",
        "query.pattern.links",
        "query.pattern.value",
        "query.pattern.negation",
        "query.input.columns",
        "query.stage.select",
        "query.stage.require",
        "query.stage.distinct",
        "query.stage.sort",
        "query.stage.offset",
        "query.stage.limit",
        "query.output.rows",
        "query.pattern.function-call",
        "query.stage.reduce",
        "query.pattern.try",
        "query.output.documents",
        "query.function.local",
        "query.pattern.reachable",
        "query.plan.v2",
        "query.pattern.disjunction",
        "query.pattern.string-operators",
        "query.pattern.links-subtypes",
        "query.pattern.iid",
        "query.topology.cross-join",
        "query.output.named",
        "query.output.collect",
        "query.output.collect-distinct",
        "query.output.hydrated",
        "query.operation.exactly-one",
        "query.operation.complete-rows",
        "query.operation.page",
        "query.operation.distinct-count",
        "query.operation.distinct-exists",
        "query.execution.same-snapshot-hydration",
        "query.execution.batch-identity-rebind",
        "query.input.given-rows",
        "query.plan.v3",
        CAP_QUERY_PIPELINE_REMATCH,
        CAP_NEGATED_GIVEN_IID,
        CAP_QUERY_INPUT_WIDE_STRINGS,
        "query.write.insert",
        "query.write.update",
        "query.write.delete",
        "query.write.delete-snapshot",
        "query.write.put",
        "query.fetch.thing",
        "query.fetch.scalar-fields",
        "query.fetch.role-lists",
        "query.fetch.collections",
        "query.pipeline.write-projection",
        "query.write.attach",
        "query.let",
        "query.expr.add",
        "query.expr.sub",
        "query.expr.mul",
        "query.expr.div",
        "query.expr.mod",
        "query.expr.pow",
        "query.expr.abs",
        "query.expr.ceil",
        "query.expr.floor",
        "query.expr.round",
        "query.expr.min",
        "query.expr.max",
        "query.expr.length",
        "query.expr.iid",
        "query.pattern.nested-iid",
        "query.pattern.optional-assignment",
        "query.pattern.branch-let",
        "query.write.put-subtypes",
        "query.write.optional-attach",
        "query.write.attach-key",
    ]
    .into_iter()
    .map(|name| CapabilityId::new(name).expect("static capability"))
    .collect()
}

/// A thing created or matched by insert/put. Field and player order is retained.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct InsertThing {
    /// Fresh dense binding assigned by this stage.
    pub binding: BindingId,
    /// Concrete entity or relation type.
    pub type_id: TypeId,
    /// Declared ownerships and their scalar operands.
    pub fields: Vec<(OwnsFactId, QueryOperand)>,
    /// Declared roles and player bindings.
    pub players: Vec<(RoleId, BindingId)>,
}

/// One update assignment, evaluated inside the same pipeline.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Set {
    /// Replace an ownership value.
    Field {
        /// Run only in the rows where the item's optional bindings are present.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        /// Bound owner.
        owner: BindingId,
        /// Declared ownership.
        field: OwnsFactId,
        /// New scalar value.
        operand: QueryOperand,
    },
    /// Assign a player to a declared role.
    Link {
        /// Bound relation.
        relation: BindingId,
        /// Declared role.
        role: RoleId,
        /// Bound player.
        player: BindingId,
    },
}

/// One deletion within a pipeline.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum DeleteItem {
    /// Delete a thing and end its binding's lifetime.
    Thing {
        /// Run only in the rows where the thing is present.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        /// Thing to delete.
        binding: BindingId,
    },
    /// Delete an ownership without deleting the owner.
    Has {
        /// Run only in the rows where the item's optional bindings are present.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        /// Bound owner.
        owner: BindingId,
        /// Declared ownership.
        field: OwnsFactId,
    },
    /// Remove only the ownership of an earlier bound attribute.
    HasValue {
        /// Run only in the rows where the item's optional bindings are present.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        /// Bound owner.
        owner: BindingId,
        /// Declared ownership.
        field: OwnsFactId,
        /// Bound attribute whose ownership is removed.
        value: BindingId,
    },
    /// Remove one role player.
    Links {
        /// Run only in the rows where the item's optional bindings are present.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        /// Bound relation.
        relation: BindingId,
        /// Declared role.
        role: RoleId,
        /// Bound player.
        player: BindingId,
    },
    /// Remove every player of one declared role, leaving the relation alive.
    Players {
        /// Bound relation.
        relation: BindingId,
        /// Declared role.
        role: RoleId,
    },
}

/// One addition to an already bound thing.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum AttachItem {
    /// Add one ownership value; existing values stay.
    Has {
        /// Skip this attachment when its operand is absent.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        /// Bound owner.
        owner: BindingId,
        /// Declared ownership; key additions carry their own capability.
        field: OwnsFactId,
        /// Value to add.
        operand: QueryOperand,
    },
    /// Add one player to a declared role; existing players stay.
    Links {
        /// Skip this attachment when its player is absent.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        /// Bound relation.
        relation: BindingId,
        /// Declared role.
        role: RoleId,
        /// Bound player.
        player: BindingId,
    },
}

/// One present typed scalar included in a thing document.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct DocumentScalar {
    /// Named output field, distinct from the hydration keys.
    pub key: QueryVariable,
    /// Scalar binding, or an entity/relation whose IID is emitted. An
    /// optional thing binding omits this field when absent.
    pub binding: BindingId,
}

/// The hydration document of one thing: its IID, exact type label, every
/// owned attribute and, for a relation, the players of the listed roles.
///
/// Each incoming row yields one document with `_iid`, `_type` and `attributes`.
/// The role at position `N` adds `_role_N_players`, a list of documents with
/// those same three keys. An unfilled role adds an empty list. Use an explicit
/// links pattern in the match to require a player.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ThingDocument {
    /// Additional typed scalar fields, such as a batch ordinal.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scalars: Vec<DocumentScalar>,
    /// Entity or relation binding to describe.
    pub thing: BindingId,
    /// Listed roles, in key order.
    pub roles: Vec<RoleId>,
}

impl ThingDocument {
    /// Describe one thing and the players of `roles`.
    #[must_use]
    pub const fn new(thing: BindingId, roles: Vec<RoleId>) -> Self {
        Self {
            thing,
            roles,
            scalars: Vec::new(),
        }
    }
}

/// Ordered staged pipeline vocabulary, in any order TypeQL accepts.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Stage {
    /// Initial closed match conjunction.
    Match {
        /// Typed read patterns.
        patterns: Vec<Pattern>,
    },
    /// Create fresh things.
    Insert {
        /// Things created together, in source order.
        things: Vec<InsertThing>,
    },
    /// Replace fields or role players.
    Update {
        /// Assignments in source order.
        sets: Vec<Set>,
    },
    /// Delete things, ownerships or role players.
    Delete {
        /// Deletions in source order.
        items: Vec<DeleteItem>,
    },
    /// Add ownerships or role players to bound things, keeping existing
    /// ones (for multi-valued fields and roles, where `update` replaces).
    Attach {
        /// Additions in source order.
        items: Vec<AttachItem>,
    },
    /// Match or create things.
    Put {
        /// Reuse matching subtype instances; absent/false keeps exact matching.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        include_subtypes: bool,
        /// Things matched or created together.
        things: Vec<InsertThing>,
    },
    /// Restrict the visible row environment.
    Select {
        /// Strictly ascending binding set.
        bindings: Vec<BindingId>,
    },
    /// Require visible bindings.
    Require {
        /// Strictly ascending binding set.
        bindings: Vec<BindingId>,
    },
    /// Deduplicate visible rows.
    Distinct,
    /// Group and reduce rows.
    Reduce {
        /// Fresh reducer assignments.
        assignments: Vec<ReduceAssignment>,
        /// Strictly ascending group keys.
        groups: Vec<BindingId>,
    },
    /// Impose a total order.
    Sort {
        /// Ordered sort terms.
        terms: Vec<OrderTerm>,
    },
    /// Skip sorted rows.
    Offset {
        /// Number of rows to skip.
        rows: u64,
    },
    /// Limit sorted rows.
    Limit {
        /// Maximum number of rows.
        rows: u64,
    },
    /// Return each trailing optional match as a separate list on its
    /// incoming row. Terminal on a write returning rows.
    Collect {
        /// Thing bindings in the order of the final match's `try` blocks.
        bindings: Vec<BindingId>,
    },
    /// Fetch one thing document per row. Terminal; the plan's output is then
    /// empty rows and its answer is the documents.
    Fetch(ThingDocument),
}

impl From<ReadStage> for Stage {
    fn from(stage: ReadStage) -> Self {
        match stage {
            ReadStage::Match { patterns } => Self::Match {
                patterns: patterns.into_iter().map(Pattern::Read).collect(),
            },
            ReadStage::Select { bindings } => Self::Select { bindings },
            ReadStage::Require { bindings } => Self::Require { bindings },
            ReadStage::Distinct => Self::Distinct,
            ReadStage::Reduce {
                assignments,
                groups,
            } => Self::Reduce {
                assignments,
                groups,
            },
            ReadStage::Sort { terms } => Self::Sort { terms },
            ReadStage::Offset { rows } => Self::Offset { rows },
            ReadStage::Limit { rows } => Self::Limit { rows },
        }
    }
}

impl Stage {
    /// Whether this stage mutates provider data.
    #[must_use]
    pub const fn is_write(&self) -> bool {
        matches!(
            self,
            Self::Insert { .. }
                | Self::Update { .. }
                | Self::Delete { .. }
                | Self::Put { .. }
                | Self::Attach { .. }
        )
    }

    fn read_stage(&self) -> Option<ReadStage> {
        Some(match self {
            Self::Match { patterns } => ReadStage::Match {
                patterns: patterns
                    .iter()
                    .filter_map(|pattern| match pattern {
                        Pattern::Read(pattern) => Some(pattern.clone()),
                        Pattern::Let { .. } | Pattern::Iid { .. } => None,
                    })
                    .collect(),
            },
            Self::Select { bindings } => ReadStage::Select {
                bindings: bindings.clone(),
            },
            Self::Require { bindings } => ReadStage::Require {
                bindings: bindings.clone(),
            },
            Self::Distinct => ReadStage::Distinct,
            Self::Reduce {
                assignments,
                groups,
            } => ReadStage::Reduce {
                assignments: assignments.clone(),
                groups: groups.clone(),
            },
            Self::Sort { terms } => ReadStage::Sort {
                terms: terms.clone(),
            },
            Self::Offset { rows } => ReadStage::Offset { rows: *rows },
            Self::Limit { rows } => ReadStage::Limit { rows: *rows },
            _ => return None,
        })
    }
}

/// Untrusted constructor inputs; QueryPlan validates them against authority.
#[derive(Clone, Debug)]
pub struct PlanSpec {
    /// Dense ordered binding declarations.
    pub bindings: Vec<AssertionBinding>,
    /// Typed invocation columns.
    pub inputs: Vec<InputColumn>,
    /// Bound rows, or None for an invocation-free reusable template.
    pub given_rows: Option<Vec<InputRow>>,
    /// Terminal read or write operation.
    pub operation: Operation,
    /// Ordered read/write pipeline.
    pub pipeline: Vec<Stage>,
    /// Final projection. A write without a projection uses empty row columns.
    pub output: QueryOutput,
    /// Expected managed schema semantics.
    pub managed_semantics: ManagedSemanticSchemaFingerprint,
    /// Plan-local read functions.
    pub functions: Vec<LocalFunction>,
}

#[path = "query_plan_parameters.rs"]
mod parameters;
use parameters::ParameterPosition;

/// A trusted canonical staged plan. Decoding always rebuilds through validation.
#[derive(Clone, Eq, Serialize)]
pub struct QueryPlan {
    bindings: Vec<AssertionBinding>,
    format: String,
    functions: Vec<LocalFunction>,
    inputs: Vec<InputColumn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    given_rows: Option<Vec<InputRow>>,
    operation: Operation,
    #[serde(skip)]
    limits: QueryLimits,
    #[serde(skip)]
    predicate_nodes: usize,
    #[serde(skip)]
    optional_output: Box<[BindingId]>,
    managed_semantics: ManagedSemanticSchemaFingerprint,
    output: QueryOutput,
    pipeline: Vec<Stage>,
    required_capabilities: CapabilitySet,
    #[serde(skip)]
    fetch_document_shape: Option<FetchDocumentShape>,
    #[serde(skip)]
    binding_types: BTreeMap<BindingId, BTreeSet<TypeId>>,
    #[serde(skip)]
    subtyped_attributes: BTreeSet<AttributeId>,
    #[serde(skip)]
    role_families: BTreeMap<RoleId, RoleId>,
    #[serde(skip)]
    #[expect(
        clippy::box_collection,
        reason = "optional scalar metadata must not enlarge manager futures"
    )]
    scalar_types: Option<Box<BTreeMap<BindingId, ValueTypeTag>>>,
    #[serde(skip)]
    standalone_scalar_entity: bool,
    #[serde(skip)]
    literal_parameters: BTreeMap<ParameterPosition, String>,
    #[serde(skip)]
    remote_inspection: bool,
    #[serde(skip)]
    inspection_domains: Option<Box<parameters::InspectionDomains>>,
    /// The statement's lints, found where it was built; absent on the
    /// plans the library derives from it, which report none.
    #[serde(skip)]
    lints: Option<Box<[lint::Lint]>>,
}

impl PartialEq for QueryPlan {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            bindings,
            format,
            functions,
            inputs,
            given_rows,
            operation,
            limits,
            managed_semantics,
            output,
            pipeline,
            required_capabilities,
            fetch_document_shape,
            binding_types,
            subtyped_attributes,
            role_families,
            scalar_types,
            standalone_scalar_entity,
            literal_parameters: _,
            remote_inspection: _,
            inspection_domains: _,
            lints: _,
            predicate_nodes: _,
            optional_output: _,
        } = self;
        bindings == &other.bindings
            && format == &other.format
            && functions == &other.functions
            && inputs == &other.inputs
            && given_rows == &other.given_rows
            && operation == &other.operation
            && limits == &other.limits
            && managed_semantics == &other.managed_semantics
            && output == &other.output
            && pipeline == &other.pipeline
            && required_capabilities == &other.required_capabilities
            && fetch_document_shape == &other.fetch_document_shape
            && binding_types == &other.binding_types
            && subtyped_attributes == &other.subtyped_attributes
            && role_families == &other.role_families
            && scalar_types == &other.scalar_types
            && standalone_scalar_entity == &other.standalone_scalar_entity
    }
}

impl std::fmt::Debug for QueryPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueryPlan")
            .field("operation", &self.operation)
            .field("stage_count", &self.pipeline.len())
            .field("binding_count", &self.bindings.len())
            .field("input_count", &self.inputs.len())
            .field("row_count", &self.given_rows.as_ref().map(Vec::len))
            .finish_non_exhaustive()
    }
}

impl QueryPlan {
    /// Predicate nodes charged during contract admission of this plan.
    #[doc(hidden)]
    pub const fn predicate_nodes(&self) -> usize {
        self.predicate_nodes
    }

    /// Whether this output binding can be absent in a returned row.
    pub fn output_is_optional(&self, binding: BindingId) -> bool {
        self.optional_output.contains(&binding)
    }

    /// Output columns returned as lists by this plan, in fetch order.
    #[must_use]
    pub fn collected_bindings(&self) -> &[BindingId] {
        match self.pipeline.last() {
            Some(Stage::Collect { bindings }) => bindings,
            _ => &[],
        }
    }

    /// The statement's lints, in stage order: found where it was built
    /// (a step program, a builder, a decoded wire plan), empty on the plans
    /// the library derives from it.
    pub fn lints(&self) -> &[lint::Lint] {
        self.lints.as_deref().unwrap_or_default()
    }

    /// Carry `lints`, found on the statement this plan runs.
    pub fn set_lints(&mut self, lints: Vec<lint::Lint>) {
        self.lints = Some(lints.into_boxed_slice());
    }

    /// Schema-derived possible types observed for a binding across the pipeline.
    pub fn binding_types(&self, binding: BindingId) -> Option<&BTreeSet<TypeId>> {
        self.binding_types.get(&binding)
    }

    /// Whether a matched attribute type has declared subtypes, so `has A $v`
    /// alone also binds subtype instances and an exact read needs `isa! A`.
    pub fn attribute_has_subtypes(&self, attribute: &AttributeId) -> bool {
        self.subtyped_attributes.contains(attribute)
    }

    /// The most general role a linked role specializes (`relates b as a`
    /// gives `a` for `b`), or the role itself. Two roles of one family can
    /// be played through one edge.
    pub fn role_family<'a>(&'a self, role: &'a RoleId) -> &'a RoleId {
        self.role_families.get(role).unwrap_or(role)
    }

    /// Schema-derived evidence for a terminal thing fetch; absent on other plans.
    pub fn fetch_document_shape(&self) -> Option<&FetchDocumentShape> {
        self.fetch_document_shape.as_ref()
    }

    /// Validate one program against declared schema authority and fixed limits.
    pub fn new(spec: PlanSpec, schema: &DeclaredSchema) -> Result<Self, Diagnostic> {
        Self::new_with_limits(spec, schema, QueryLimits::PLAN)
    }

    /// Validate with caller-selected limits, which never enter canonical bytes.
    pub fn new_with_limits(
        mut spec: PlanSpec,
        schema: &DeclaredSchema,
        limits: QueryLimits,
    ) -> Result<Self, Diagnostic> {
        for stage in &mut spec.pipeline {
            if let Stage::Match { patterns } = stage {
                for pattern in patterns {
                    if let Pattern::Read(QueryPattern::Iid {
                        binding,
                        iid:
                            QueryOperand::Literal {
                                value: crate::value::CanonicalValue::String(iid),
                            },
                    }) = pattern
                    {
                        *pattern = Pattern::Iid {
                            binding: *binding,
                            iid: iid.as_str().to_owned(),
                        };
                    }
                }
            }
        }
        limits.validate_plan().map_err(|error| {
            let mut diagnostic = Diagnostic::new(
                crate::error_code::ErrorCode::QUERY_PLAN_INVALID_LIMITS,
                "plan limits are outside the supported protocol range",
            )
            .with_detail("limit", error.limit())
            .with_detail("source", crate::limits::LIMIT_SOURCE_CONFIGURED);
            if let crate::limits::QueryLimitsError::OutOfRange { maximum, .. } = error {
                diagnostic =
                    diagnostic.with_detail("maximum", i64::try_from(maximum).unwrap_or(i64::MAX));
            }
            diagnostic
        })?;
        Self::build(spec, schema, limits).map_err(|diagnostic| limits.annotate(diagnostic))
    }

    fn build(
        spec: PlanSpec,
        schema: &DeclaredSchema,
        limits: QueryLimits,
    ) -> Result<Self, Diagnostic> {
        validate_declarations(&spec.bindings, &spec.inputs, limits.structural)?;
        validate_operation(&spec)?;
        if let Some(rows) = &spec.given_rows {
            if spec.inputs.is_empty() {
                return Err(invalid(
                    ErrorCode::QUERY_INVOCATION_UNEXPECTED_INPUTS,
                    "given rows require declared input columns",
                ));
            }
            validate_input_rows(&spec.inputs, rows, limits.structural)?;
        }
        let mut nodes = 0;
        validate_local_functions(&spec.functions, limits.structural, &mut nodes)?;
        let mut binding_types = BTreeMap::new();
        let ValidatedRows {
            fetch_document_shape,
            scalar_types,
            optional,
        } = validate_stages(&spec, schema, limits, &mut nodes, &mut binding_types, None)?;
        fn extra_zero_hop_nodes(
            pattern: &QueryPattern,
            domains: &BTreeMap<BindingId, BTreeSet<TypeId>>,
        ) -> usize {
            match pattern {
                QueryPattern::Reachable {
                    min_depth: 0,
                    source,
                    ..
                } => domains
                    .get(source)
                    .map_or(0, |types| types.len().saturating_sub(1)),
                QueryPattern::Or { branches } => {
                    branches.iter().flatten().fold(0usize, |total, pattern| {
                        total.saturating_add(extra_zero_hop_nodes(pattern, domains))
                    })
                }
                QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
                    patterns.iter().fold(0usize, |total, pattern| {
                        total.saturating_add(extra_zero_hop_nodes(pattern, domains))
                    })
                }
                _ => 0,
            }
        }
        for stage in &spec.pipeline {
            if let Stage::Match { patterns } = stage {
                for pattern in patterns {
                    if let Pattern::Read(pattern) = pattern {
                        nodes = nodes.saturating_add(extra_zero_hop_nodes(pattern, &binding_types));
                        if nodes > limits.structural.predicate_nodes {
                            return Err(Diagnostic::new(
                                crate::error_code::ErrorCode::QUERY_PLAN_REACHABLE_EXPANSION_LIMIT,
                                "schema-derived zero-hop branches exceed the predicate-node ceiling",
                            ));
                        }
                    }
                }
            }
        }
        let reads: Vec<_> = spec.pipeline.iter().filter_map(Stage::read_stage).collect();
        let mut required_capabilities =
            derive_capabilities(&reads, &spec.functions, &spec.inputs, &spec.output)?;
        insert_capability(&mut required_capabilities, "query.plan.v3")?;
        if has_wide_strings(&spec) {
            insert_capability(&mut required_capabilities, CAP_QUERY_INPUT_WIDE_STRINGS)?;
        }
        if spec
            .pipeline
            .iter()
            .skip(1)
            .any(|stage| matches!(stage, Stage::Match { .. }))
        {
            insert_capability(&mut required_capabilities, CAP_QUERY_PIPELINE_REMATCH)?;
        }
        add_read_given_capability(
            &spec.pipeline,
            &spec.functions,
            &spec.inputs,
            &mut required_capabilities,
        )?;
        for stage in &spec.pipeline {
            if let Stage::Match { patterns } = stage {
                for pattern in patterns {
                    match pattern {
                        Pattern::Let { expr, .. } => {
                            insert_capability(&mut required_capabilities, "query.let")?;
                            expr.capabilities(&mut required_capabilities)?;
                        }
                        Pattern::Iid { .. } => {
                            insert_capability(&mut required_capabilities, "query.pattern.iid")?;
                        }
                        Pattern::Read(_) => {}
                    }
                }
            }
            let operands: Vec<&QueryOperand> = match stage {
                Stage::Insert { things } | Stage::Put { things, .. } => things
                    .iter()
                    .flat_map(|thing| thing.fields.iter().map(|(_, operand)| operand))
                    .collect(),
                Stage::Update { sets } => sets
                    .iter()
                    .filter_map(|set| match set {
                        Set::Field { operand, .. } => Some(operand),
                        _ => None,
                    })
                    .collect(),
                Stage::Attach { items } => items
                    .iter()
                    .filter_map(|item| match item {
                        AttachItem::Has { operand, .. } => Some(operand),
                        AttachItem::Links { .. } => None,
                    })
                    .collect(),
                _ => vec![],
            };
            if operands.iter().any(|operand| {
                matches!(
                    operand,
                    QueryOperand::Literal { .. } | QueryOperand::Input { .. }
                )
            }) {
                insert_capability(&mut required_capabilities, "query.input.given-rows")?;
            }
        }
        for stage in &spec.pipeline {
            let capability = match stage {
                Stage::Insert { .. } => "query.write.insert",
                Stage::Update { .. } => "query.write.update",
                Stage::Delete { .. } => "query.write.delete",
                Stage::Put {
                    include_subtypes, ..
                } => {
                    if *include_subtypes {
                        insert_capability(&mut required_capabilities, "query.write.put-subtypes")?;
                    }
                    "query.write.put"
                }
                Stage::Collect { .. } => "query.fetch.collections",
                Stage::Fetch(document) => {
                    if !document.scalars.is_empty() {
                        insert_capability(&mut required_capabilities, "query.fetch.scalar-fields")?;
                    }
                    if !document.roles.is_empty() {
                        insert_capability(&mut required_capabilities, "query.fetch.role-lists")?;
                    }
                    "query.fetch.thing"
                }
                Stage::Attach { items } => {
                    for item in items {
                        match item {
                            AttachItem::Has {
                                field, optional, ..
                            } => {
                                if *optional {
                                    insert_capability(
                                        &mut required_capabilities,
                                        "query.write.optional-attach",
                                    )?;
                                }
                                let key = AnnotationFactId::new(
                                    AnnotationSubjectId::Owns(field.clone()),
                                    AnnotationKindId::Key,
                                );
                                if schema.fact(&SchemaFactId::Annotation(key)).is_some() {
                                    insert_capability(
                                        &mut required_capabilities,
                                        "query.write.attach-key",
                                    )?;
                                }
                            }
                            AttachItem::Links { optional: true, .. } => insert_capability(
                                &mut required_capabilities,
                                "query.write.optional-attach",
                            )?,
                            _ => {}
                        }
                    }
                    "query.write.attach"
                }
                _ => continue,
            };
            insert_capability(&mut required_capabilities, capability)?;
        }
        if spec
            .pipeline
            .windows(2)
            .any(|pair| matches!(pair, [Stage::Fetch(_), Stage::Delete { .. }]))
        {
            insert_capability(&mut required_capabilities, "query.write.delete-snapshot")?;
        }
        // Any read stage before a write: an older executor runs only
        // `select; distinct` there, so it refuses the plan up front.
        if spec.pipeline.windows(2).any(|stages| {
            matches!(
                stages[0],
                Stage::Select { .. }
                    | Stage::Require { .. }
                    | Stage::Distinct
                    | Stage::Sort { .. }
                    | Stage::Offset { .. }
                    | Stage::Limit { .. }
            ) && stages[1].is_write()
        }) {
            insert_capability(
                &mut required_capabilities,
                "query.pipeline.write-projection",
            )?;
        }
        let standalone_scalar_entity = bulk::standalone_scalar_entity(&spec, schema);
        let scalar_types = match &spec.output {
            QueryOutput::Rows { columns } => scalar_types
                .into_iter()
                .filter(|(binding, _)| columns.contains(binding))
                .collect::<BTreeMap<_, _>>(),
            _ => BTreeMap::new(),
        };
        let scalar_types = (!scalar_types.is_empty()).then(|| Box::new(scalar_types));
        let subtyped_attributes = subtyped_attributes(&spec.pipeline, schema);
        let role_families = role_families(&spec.pipeline, schema);
        let plan = Self {
            bindings: spec.bindings,

            format: QUERY_PLAN_FORMAT.into(),
            functions: spec.functions,
            inputs: spec.inputs,
            given_rows: spec.given_rows,
            operation: spec.operation,
            limits,
            predicate_nodes: nodes,
            managed_semantics: spec.managed_semantics,
            optional_output: match &spec.output {
                QueryOutput::Rows { columns } => {
                    let called = function_results(&spec.pipeline);
                    columns
                        .iter()
                        .copied()
                        .filter(|c| optional.contains(c) || called.contains(c))
                        .collect()
                }
                _ => Box::default(),
            },
            output: spec.output,
            pipeline: spec.pipeline,
            required_capabilities,
            fetch_document_shape,
            binding_types,
            subtyped_attributes,
            role_families,
            scalar_types,
            standalone_scalar_entity,
            literal_parameters: BTreeMap::new(),
            remote_inspection: false,
            inspection_domains: None,
            lints: None,
        };
        plan.canonical_bytes()?;
        Ok(plan)
    }

    /// Exact format discriminator.
    #[must_use]
    pub fn format(&self) -> &str {
        &self.format
    }
    /// Provider read/write statements charged to a staged request's budgets.
    /// A deletion snapshot adds a capture read before its write statement.
    #[must_use]
    pub fn statement_counts(&self) -> (usize, usize) {
        let writes = usize::from(self.writes());
        let capture = usize::from(
            self.pipeline
                .windows(2)
                .any(|pair| matches!(pair, [Stage::Fetch(_), Stage::Delete { .. }])),
        );
        (1 - writes + capture, writes)
    }

    /// Receiver-owned limits retained during trusted construction.
    #[must_use]
    pub const fn limits(&self) -> QueryLimits {
        self.limits
    }
    /// Dense binding declarations.
    #[must_use]
    pub fn bindings(&self) -> &[AssertionBinding] {
        &self.bindings
    }

    /// Schema-derived scalar domain for a selected row value binding.
    #[must_use]
    pub fn scalar_value_type(&self, binding: BindingId) -> Option<ValueTypeTag> {
        self.scalar_types.as_deref()?.get(&binding).copied()
    }
    /// Typed invocation columns.
    #[must_use]
    pub fn inputs(&self) -> &[InputColumn] {
        &self.inputs
    }
    /// The inputs the stages after `stage` read, each once: a `select` at
    /// `stage` keeps them, named as the given variables.
    #[doc(hidden)]
    pub fn inputs_read_after(&self, stage: usize) -> BTreeSet<InputColumnId> {
        self.pipeline
            .iter()
            .skip(stage + 1)
            .flat_map(inputs_read)
            .collect()
    }
    /// Ordered pipeline.
    #[must_use]
    pub fn pipeline(&self) -> &[Stage] {
        &self.pipeline
    }
    /// Plan-local read functions.
    #[must_use]
    pub fn functions(&self) -> &[LocalFunction] {
        &self.functions
    }
    /// The thing the plan's fetch describes, if it fetches.
    #[must_use]
    pub fn fetched_thing(&self) -> Option<BindingId> {
        self.pipeline.iter().find_map(|stage| match stage {
            Stage::Fetch(document) => Some(document.thing),
            _ => None,
        })
    }
    /// Whether the fetched root is deleted by this validated plan.
    #[must_use]
    pub fn fetched_thing_is_deleted(&self) -> bool {
        self.pipeline.windows(2).any(|pair| matches!(pair,
            [Stage::Fetch(document), Stage::Delete { items }]
                if items.iter().any(|item| matches!(item, DeleteItem::Thing { binding, .. } if *binding == document.thing))
        ))
    }

    /// Bound given rows, absent for a reusable template.
    #[must_use]
    pub fn given_rows(&self) -> Option<&[InputRow]> {
        self.given_rows.as_deref()
    }
    /// Terminal operation.
    #[must_use]
    pub const fn operation(&self) -> Operation {
        self.operation
    }
    /// Whether the plan writes, and therefore needs a write transaction.
    #[must_use]
    pub const fn writes(&self) -> bool {
        matches!(self.operation, Operation::Write { .. })
    }
    /// Bind values to a reusable plan; rows participate in its staged fingerprint.
    pub fn with_given_rows(
        &self,
        rows: Vec<InputRow>,
        schema: &DeclaredSchema,
    ) -> Result<Self, Diagnostic> {
        let mut spec = self.spec();
        spec.given_rows = Some(rows);
        let mut bound = self.rebuild_keeping_parameters(spec, schema)?;
        // A derived plan stays unlinted: its statement reports once.
        if let Some(lints) = &self.lints {
            bound.set_lints(lint::rebound_lints(lints, &bound, schema)?);
        }
        Ok(bound)
    }
    /// Candidate types of selected things after the last pipeline stage.
    pub fn selected_thing_types(
        &self,
        schema: &DeclaredSchema,
    ) -> Result<BTreeMap<BindingId, BTreeSet<TypeId>>, Diagnostic> {
        let mut output = BTreeMap::new();
        let mut nodes = 0;
        validate_stages(
            &self.spec(),
            schema,
            self.limits,
            &mut nodes,
            &mut BTreeMap::new(),
            Some(&mut output),
        )?;
        Ok(output)
    }

    pub(crate) fn without_given_rows(&self, schema: &DeclaredSchema) -> Result<Self, Diagnostic> {
        let mut spec = self.spec();
        spec.given_rows = None;
        self.rebuild_keeping_parameters(spec, schema)
    }

    /// Select the operation of an invocation.
    pub fn with_operation(
        &self,
        operation: Operation,
        schema: &DeclaredSchema,
    ) -> Result<Self, Diagnostic> {
        let mut spec = self.spec();
        spec.operation = operation;
        self.rebuild_keeping_parameters(spec, schema)
    }
    /// Revalidate a derived plan whose marked stages and operands retain their positions.
    #[doc(hidden)]
    pub fn derive_with_parameters(
        &self,
        spec: PlanSpec,
        schema: &DeclaredSchema,
        first_match_copy: Option<(usize, &[(usize, usize)])>,
    ) -> Result<Self, Diagnostic> {
        let mut rebuilt = self.rebuild_keeping_parameters(spec, schema)?;
        if let Some((stage, indices)) = first_match_copy {
            rebuilt.remap_first_match_parameters(self, stage, indices);
        } else if rebuilt.pipeline.len() == self.pipeline.len() + 1
            && let Some(index) = rebuilt
                .pipeline
                .iter()
                .zip(&self.pipeline)
                .position(|(new, old)| new != old)
            && matches!(rebuilt.pipeline[index], Stage::Select { .. })
            && rebuilt.pipeline[index + 1..] == self.pipeline[index..]
        {
            rebuilt.shift_parameter_stages(index);
        }
        Ok(rebuilt)
    }
    fn rebuild_keeping_parameters(
        &self,
        spec: PlanSpec,
        schema: &DeclaredSchema,
    ) -> Result<Self, Diagnostic> {
        let mut rebuilt = Self::new_with_limits(spec, schema, self.limits)?;
        rebuilt.inherit_inspection(self);
        Ok(rebuilt)
    }
    pub(crate) fn inherit_inspection(&mut self, source: &Self) {
        self.remote_inspection = source.remote_inspection;
        self.inspection_domains
            .clone_from(&source.inspection_domains);
        self.literal_parameters
            .clone_from(&source.literal_parameters);
        if let Some(seal) = &mut self.inspection_domains {
            seal.authored_literals &=
                self.pipeline == source.pipeline && self.functions == source.functions;
        }
    }
    /// Rebuild this program against another schema, bound to its managed
    /// semantics. Every schema reference is validated again under the
    /// plan's limits; the program itself is unchanged.
    pub fn rebind(
        &self,
        managed_semantics: ManagedSemanticSchemaFingerprint,
        schema: &DeclaredSchema,
    ) -> Result<Self, Diagnostic> {
        let mut spec = self.spec();
        spec.managed_semantics = managed_semantics;
        Self::new_with_limits(spec, schema, self.limits)
    }
    fn spec(&self) -> PlanSpec {
        PlanSpec {
            bindings: self.bindings.clone(),
            inputs: self.inputs.clone(),
            given_rows: self.given_rows.clone(),
            operation: self.operation,
            pipeline: self.pipeline.clone(),
            output: self.output.clone(),
            managed_semantics: self.managed_semantics.clone(),

            functions: self.functions.clone(),
        }
    }
    /// Final projection.
    #[must_use]
    pub const fn output(&self) -> &QueryOutput {
        &self.output
    }
    /// Managed schema semantics.
    #[must_use]
    pub const fn managed_semantics(&self) -> &ManagedSemanticSchemaFingerprint {
        &self.managed_semantics
    }
    /// Capabilities derived exclusively from syntax.
    #[must_use]
    pub const fn required_capabilities(&self) -> &CapabilitySet {
        &self.required_capabilities
    }
    /// Encode with the bounded common canonical JSON codec.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, Diagnostic> {
        to_canonical_json_with_limits(self, self.limits.codec)
    }
    /// Fingerprint under the staged canonicalization version and common plan domain.
    pub fn fingerprint(&self) -> Result<QueryPlanFingerprint, Diagnostic> {
        Ok(QueryPlanFingerprint(Fingerprint::compute(
            FingerprintDomain::new(QUERY_PLAN_FINGERPRINT_DOMAIN)?,
            CanonicalizationVersion::new(QUERY_PLAN_CANONICALIZATION)?,
            None,
            &self.canonical_bytes()?,
        )))
    }
}

fn read_has_operand(pattern: &QueryPattern, test: &mut impl FnMut(&QueryOperand) -> bool) -> bool {
    match pattern {
        QueryPattern::Iid { iid, .. } => test(iid),
        QueryPattern::Let { expr, .. } => expr.any_operand(test),
        QueryPattern::Value { left, right, .. } => test(left) || test(right),
        QueryPattern::FunctionCall { arguments, .. } => arguments.iter().any(test),
        QueryPattern::Or { branches } => {
            branches.iter().flatten().any(|p| read_has_operand(p, test))
        }
        QueryPattern::Try { patterns } | QueryPattern::Not { patterns } => {
            patterns.iter().any(|p| read_has_operand(p, test))
        }
        _ => false,
    }
}

fn stage_has_operand(stage: &Stage, test: &mut impl FnMut(&QueryOperand) -> bool) -> bool {
    match stage {
        Stage::Match { patterns } => patterns.iter().any(|p| match p {
            Pattern::Read(p) => read_has_operand(p, test),
            Pattern::Let { expr, .. } => expr.any_operand(test),
            Pattern::Iid { .. } => false,
        }),
        Stage::Insert { things } | Stage::Put { things, .. } => things
            .iter()
            .flat_map(|t| &t.fields)
            .any(|(_, value)| test(value)),
        Stage::Update { sets } => sets
            .iter()
            .any(|s| matches!(s, Set::Field { operand, .. } if test(operand))),
        Stage::Attach { items } => items
            .iter()
            .any(|i| matches!(i, AttachItem::Has { operand, .. } if test(operand))),
        _ => false,
    }
}

fn has_wide_strings(spec: &PlanSpec) -> bool {
    let wide = |value: &CanonicalValue| matches!(value, CanonicalValue::String(s) if s.as_str().len() > crate::limits::MAX_CANONICAL_STRING_BYTES);
    let mut literal =
        |o: &QueryOperand| matches!(o, QueryOperand::Literal { value } if wide(value));
    spec.given_rows
        .iter()
        .flatten()
        .flat_map(|r| r.values())
        .flatten()
        .any(wide)
        || spec
            .functions
            .iter()
            .flat_map(|f| f.body())
            .any(|p| read_has_operand(p, &mut literal))
        || spec
            .pipeline
            .iter()
            .any(|s| stage_has_operand(s, &mut literal))
}

fn inputs_read(stage: &Stage) -> BTreeSet<InputColumnId> {
    let mut read = BTreeSet::new();
    stage_has_operand(stage, &mut |operand| {
        if let QueryOperand::Input { column } = operand {
            read.insert(*column);
        }
        false
    });
    read
}

fn require_unordered_write(mode: crate::schema::CollectionMode) -> Result<(), Diagnostic> {
    if mode.is_unordered() {
        Ok(())
    } else {
        Err(Diagnostic::new(
            crate::error_code::ErrorCode::QUERY_PLAN_ORDERED_COLLECTION_UNSUPPORTED,
            "Supported TypeDB providers do not implement ordered list DML",
        ))
    }
}

fn invalid(code: ErrorCode, message: &'static str) -> Diagnostic {
    Diagnostic::new(code, message)
}

fn operand_is_present(
    spec: &PlanSpec,
    operand: &QueryOperand,
    mandatory: &BTreeSet<BindingId>,
) -> bool {
    match operand {
        QueryOperand::Literal { .. } => true,
        QueryOperand::Binding { binding } => mandatory.contains(binding),
        QueryOperand::Input { column } => {
            let index = usize::from(column.get());
            spec.inputs
                .get(index)
                .is_some_and(|input| !input.optional())
                || spec.given_rows.as_ref().is_some_and(|rows| {
                    rows.iter()
                        .all(|row| row.values().get(index).is_some_and(Option::is_some))
                })
        }
    }
}

struct ValidatedRows {
    fetch_document_shape: Option<FetchDocumentShape>,
    scalar_types: BTreeMap<BindingId, ValueTypeTag>,
    optional: BTreeSet<BindingId>,
}

fn plan_profile(
    semantics: &ManagedSemanticSchemaFingerprint,
) -> Result<crate::semantic_profile::SemanticProfile, Diagnostic> {
    crate::semantic_profile::SemanticProfile::resolve(
        semantics
            .as_fingerprint()
            .semantic_profile()
            .expect("managed schema fingerprints carry a profile"),
    )
}

fn validate_stages(
    spec: &PlanSpec,
    schema: &DeclaredSchema,
    limits: QueryLimits,
    nodes: &mut usize,
    binding_types: &mut BTreeMap<BindingId, BTreeSet<TypeId>>,
    output_types: Option<&mut BTreeMap<BindingId, BTreeSet<TypeId>>>,
) -> Result<ValidatedRows, Diagnostic> {
    let Some(first) = spec.pipeline.first() else {
        return Err(invalid(
            ErrorCode::QUERY_PLAN_EMPTY_PIPELINE,
            "a plan requires at least one stage",
        ));
    };
    let profile = plan_profile(&spec.managed_semantics)?;
    let index = SchemaIndex::new(schema);
    let mut mandatory = BTreeSet::new();
    let mut optional = BTreeSet::new();
    let mut referenced = BTreeSet::new();
    let mut types = BTreeMap::<BindingId, BTreeSet<TypeId>>::new();
    let mut scalar_types = BTreeMap::new();
    let mut read_tail = Vec::new();
    let mut reading = false;
    let mut reduced_dropped = BTreeSet::new();
    // A branch assignment cannot supply operands to a later match.
    let mut branch_locals = BTreeSet::new();
    let mut categories = BTreeMap::new();
    let mut fetched: Option<&ThingDocument> = None;
    let mut captured_environment = None;
    let mut deleted_ownership_values = BTreeSet::new();
    if !matches!(
        first,
        Stage::Match { .. } | Stage::Insert { .. } | Stage::Put { .. }
    ) {
        return Err(invalid(
            ErrorCode::QUERY_PLAN_MATCH_NOT_FIRST,
            "a plan starts with match, insert or put",
        ));
    }
    // A reduce drops every input with every variable it does not output
    // (TypeDB `REP44`): no stage after it reads one. A `select` keeps the
    // inputs the stages after it read: the lowering names them in it.
    if let Some(reduce) = spec
        .pipeline
        .iter()
        .position(|stage| matches!(stage, Stage::Reduce { .. }))
        && spec.pipeline[reduce..]
            .iter()
            .any(|stage| !inputs_read(stage).is_empty())
    {
        return Err(invalid(
            ErrorCode::QUERY_PLAN_INPUT_AFTER_REDUCE,
            "a stage after a reduce reads a plan input, which the reduce dropped",
        ));
    }
    for (stage_index, stage) in spec.pipeline.iter().enumerate() {
        *nodes += 1;
        if *nodes > limits.structural.predicate_nodes {
            return Err(Diagnostic::new(
                crate::error_code::ErrorCode::QUERY_PLAN_STAGE_LIMIT,
                "plan stages exceed the structural ceiling",
            ));
        }
        // Each write and each later match closes the read tail before it:
        // the stages in it shape the rows the next stage runs over, in the
        // order written, as TypeQL runs them.
        if reading && stage.is_write() || stage_index > 0 && matches!(stage, Stage::Match { .. }) {
            let reduced = read_tail
                .iter()
                .any(|stage| matches!(stage, ReadStage::Reduce { .. }));
            let visible = validate_read_tail(
                &read_tail,
                std::mem::take(&mut mandatory),
                std::mem::take(&mut optional),
                spec.bindings.len(),
                limits.structural,
                &scalar_types,
            )?;
            if reduced {
                reduced_dropped.extend(
                    referenced
                        .iter()
                        .filter(|binding| {
                            !visible.0.contains(binding) && !visible.1.contains(binding)
                        })
                        .copied(),
                );
                reduced_scalar_types(
                    &read_tail,
                    &index,
                    &mut types,
                    &mut scalar_types,
                    &mut categories,
                )?;
            }
            read_tail.clear();
            types.retain(|binding, _| visible.0.contains(binding) || visible.1.contains(binding));
            scalar_types
                .retain(|binding, _| visible.0.contains(binding) || visible.1.contains(binding));
            (mandatory, optional) = visible;
            reading = false;
        }
        match stage {
            Stage::Match { patterns } => {
                let retained = (stage_index > 0).then(|| {
                    (
                        std::mem::take(&mut mandatory),
                        std::mem::take(&mut optional),
                    )
                });
                reading = false;
                nonempty(patterns.len(), limits, nodes)?;
                let reads: Vec<_> = patterns
                    .iter()
                    .filter_map(|pattern| match pattern {
                        Pattern::Read(pattern) => Some(pattern.clone()),
                        _ => None,
                    })
                    .collect();
                let mut declared = BTreeSet::new();
                for pattern in &reads {
                    collect_produced_bindings(pattern, true, &mut declared);
                }
                if !reduced_dropped.is_empty() {
                    // A match binds a name a reduce dropped afresh, as TypeDB
                    // does; reading one without binding it is `REP44`.
                    let mut used = BTreeSet::new();
                    for pattern in &reads {
                        collect_pattern_bindings(pattern, &mut used);
                    }
                    let mut bound_here = declared.clone();
                    for pattern in patterns {
                        if let Pattern::Iid { binding, .. } | Pattern::Let { binding, .. } = pattern
                        {
                            bound_here.insert(*binding);
                        }
                    }
                    if used.iter().any(|binding| {
                        reduced_dropped.contains(binding) && !bound_here.contains(binding)
                    }) {
                        return Err(invalid(
                            ErrorCode::QUERY_PLAN_REDUCE_DROPPED_BINDING,
                            "match reads a binding a reduce dropped without binding it again",
                        ));
                    }
                    reduced_dropped.retain(|binding| !bound_here.contains(binding));
                }
                *nodes -= reads.len();
                let carried: BTreeSet<_> = retained
                    .as_ref()
                    .map(|(required, optional)| required.union(optional).copied().collect())
                    .unwrap_or_default();
                // TypeDB `REP35`: a visible value binding (a reduce output, a
                // let or a call that returns a value) is not declared again as
                // a thing or an attribute, here or inside a negation.
                if declared.iter().any(|binding| {
                    carried.contains(binding) && categories.get(binding) == Some(&Category::Value)
                }) {
                    return Err(invalid(
                        ErrorCode::QUERY_PLAN_REDUCE_ASSIGNED_BOUND,
                        "match declares a visible value binding as a thing or attribute",
                    ));
                }
                // As a `let` (below) and a call in a `try` body: a call
                // assigns a fresh binding, not a visible one.
                if reads.iter().any(|pattern| assigns_any(pattern, &carried)) {
                    return Err(invalid(
                        ErrorCode::QUERY_PLAN_LET_BINDING_NOT_FRESH,
                        "an assignment requires a fresh binding",
                    ));
                }
                if !reads.is_empty() {
                    (mandatory, optional) = validate_native_pipeline(
                        &[ReadStage::Match {
                            patterns: reads.clone(),
                        }],
                        spec.bindings.len(),
                        spec.inputs.len(),
                        limits.structural,
                        nodes,
                        &carried,
                    )?;
                }
                // A later positive binding can introduce its own witness.
                if !branch_locals.is_empty() {
                    branch_locals.retain(|binding| !declared.contains(binding));
                    if stage_has_operand(
                        stage,
                        &mut |operand| matches!(operand, QueryOperand::Binding { binding } if branch_locals.contains(binding)),
                    ) {
                        return Err(invalid(
                            ErrorCode::QUERY_PLAN_EXPRESSION_BINDING,
                            "a match cannot read a local expression from an earlier branch",
                        ));
                    }
                }
                let mut locals = BTreeSet::new();
                collect_branch_lets(&reads, false, &mut locals)?;
                // One nonempty arm may remain after an empty set was removed.
                // Its local assignments still belong only to the branch.
                if !locals.is_empty() {
                    mandatory.retain(|binding| !locals.contains(binding));
                }
                if let Some(Stage::Collect { bindings }) = spec.pipeline.get(stage_index + 1) {
                    validate_collections(spec, patterns, bindings, &carried)?;
                }
                // A top-level `let` reads an earlier stage's optional binding
                // as present: TypeDB keeps only the rows where it is set.
                let mut present = BTreeSet::new();
                if let Some((retained_mandatory, retained_optional)) = retained {
                    mandatory.extend(retained_mandatory);
                    present.extend(retained_optional.iter().copied());
                    optional.extend(retained_optional);
                    optional.retain(|binding| !mandatory.contains(binding));
                }
                for pattern in &reads {
                    collect_pattern_bindings(pattern, &mut referenced);
                    index.pattern_types(pattern, &mut types)?;
                }
                for (binding, domains) in &types {
                    if mandatory.contains(binding)
                        && let Some(domain) = index.scalar_domain(domains)
                    {
                        scalar_types.insert(*binding, domain);
                    }
                }
                index.function_values(&reads, &spec.functions, &mandatory, &mut scalar_types)?;
                for pattern in patterns {
                    if let Pattern::Let { binding, expr } = pattern {
                        check_binding(*binding, spec.bindings.len())?;
                        if declared.contains(binding)
                            || mandatory.contains(binding)
                            || optional.contains(binding)
                        {
                            return Err(invalid(
                                ErrorCode::QUERY_PLAN_LET_BINDING_NOT_FRESH,
                                "let requires a fresh value binding",
                            ));
                        }
                        present.extend(mandatory.iter().copied());
                        let domain = index.expression_type(
                            expr,
                            &present,
                            &types,
                            &scalar_types,
                            spec,
                            limits,
                            nodes,
                        )?;
                        mandatory.insert(*binding);
                        referenced.insert(*binding);
                        scalar_types.insert(*binding, domain);
                    }
                }
                let mut outside = mandatory.clone();
                outside.extend(carried.iter().copied());
                for pattern in &reads {
                    if let QueryPattern::Try { patterns } = pattern {
                        index.optional_assignments(
                            patterns,
                            outside.clone(),
                            &types,
                            &mut scalar_types,
                            spec,
                            limits,
                            nodes,
                            &mut BTreeSet::new(),
                        )?;
                    }
                }
                let attribute_bindings = types
                    .iter()
                    .filter_map(|(binding, domains)| {
                        domains
                            .iter()
                            .any(|id| id.kind() == TypeKind::Attribute)
                            .then_some(*binding)
                    })
                    .collect();
                // Branch domains are only for the comparisons inside this match.
                let mut comparisons;
                let domains = if locals.is_empty() {
                    &scalar_types
                } else {
                    comparisons = scalar_types.clone();
                    index.check_branch_lets(
                        &reads,
                        &mandatory,
                        &types,
                        &mut comparisons,
                        &locals,
                        spec,
                        limits,
                        nodes,
                    )?;
                    &comparisons
                };
                validate_comparisons(&reads, domains, &attribute_bindings, &spec.inputs, &index)?;
                branch_locals.extend(locals);
                if reads.iter().any(contains_nested_iid) {
                    validate_nested_iids(
                        &reads,
                        &types,
                        &mandatory,
                        &index,
                        &spec.inputs,
                        spec.given_rows.as_deref(),
                        &mut BTreeSet::new(),
                    )?;
                }
                for pattern in patterns {
                    if let Pattern::Iid { binding, iid } = pattern {
                        check_binding(*binding, spec.bindings.len())?;
                        if !crate::id::is_canonical_thing_iid(iid) {
                            return Err(invalid(
                                ErrorCode::QUERY_PLAN_INVALID_IID,
                                "IID patterns require a canonical TypeDB thing IID",
                            ));
                        }
                        let thing = mandatory.contains(binding)
                            && types.get(binding).is_some_and(|types| {
                                !types.is_empty()
                                    && types.iter().all(|type_id| {
                                        matches!(
                                            type_id.kind(),
                                            TypeKind::Entity | TypeKind::Relation
                                        )
                                    })
                            });
                        if !thing {
                            return Err(invalid(
                                ErrorCode::QUERY_PLAN_IID_UNTYPED_THING,
                                "IID patterns require a positively typed thing binding",
                            ));
                        }
                    }
                }
                for (binding, domains) in &types {
                    if carried.contains(binding) || domains.is_empty() {
                        binding_types
                            .entry(*binding)
                            .or_default()
                            .extend(domains.iter().cloned());
                    }
                }
                // Every binding the match declares, at any depth, visible or
                // not. A name bound only inside a negation is local to it, as
                // in TypeDB: not a declaration.
                let mut declarations = Vec::new();
                for pattern in patterns {
                    match pattern {
                        Pattern::Read(pattern) => {
                            index.declarations(pattern, &spec.functions, &mut declarations);
                        }
                        Pattern::Let { binding, .. } => {
                            declarations.push((*binding, Category::Value, None));
                        }
                        Pattern::Iid { .. } => {}
                    }
                }
                let mut rebound = BTreeMap::new();
                for (binding, category, returned) in declarations {
                    categorize(binding, category, &mut categories)?;
                    if !carried.contains(&binding) {
                        rebound
                            .entry(binding)
                            .or_insert_with(|| types.get(&binding).cloned().unwrap_or_default())
                            .extend(returned);
                    }
                }
                for (binding, stated) in &rebound {
                    declare(
                        *binding,
                        Some(stated).filter(|s| !s.is_empty()),
                        binding_types,
                    )?;
                }
            }
            Stage::Insert { things } | Stage::Put { things, .. } => {
                nonempty(things.len(), limits, nodes)?;
                for thing in things {
                    check_binding(thing.binding, spec.bindings.len())?;
                    if !mandatory.insert(thing.binding)
                        || optional.contains(&thing.binding)
                        || referenced.contains(&thing.binding)
                    {
                        return Err(invalid(
                            ErrorCode::QUERY_PLAN_WRITE_BINDING_NOT_FRESH,
                            "insert and put assign fresh declared bindings",
                        ));
                    }
                    if thing.type_id.kind() == TypeKind::Attribute {
                        return Err(invalid(
                            ErrorCode::QUERY_PLAN_INSERT_ATTRIBUTE_TYPE,
                            "insert and put require an entity or relation type",
                        ));
                    }
                    let mut candidates = BTreeSet::from([thing.type_id.clone()]);
                    if matches!(
                        stage,
                        Stage::Put {
                            include_subtypes: true,
                            ..
                        }
                    ) {
                        index.exists(&thing.type_id)?;
                        for fact in index.schema.facts() {
                            if let SchemaFact::Type(fact) = fact
                                && index.ancestors(fact.id()).contains(&thing.type_id)
                            {
                                candidates.insert(fact.id().clone());
                            }
                        }
                    } else {
                        index.concrete(&thing.type_id)?;
                    }
                    // A name an insert or put binds has its types for the
                    // whole plan, as a match-bound one.
                    categorize(thing.binding, Category::Object, &mut categories)?;
                    declare(thing.binding, Some(&candidates), binding_types)?;
                    types.insert(thing.binding, candidates);
                    referenced.insert(thing.binding);
                }
                for thing in things {
                    for (field, operand) in &thing.fields {
                        index.ownership(thing.binding, field, &types)?;
                        validate_operand(operand, &mandatory, &optional, spec.inputs.len())?;
                        index.field_value(field, operand, &scalar_types, &spec.inputs)?;
                    }
                    for (role, player) in &thing.players {
                        bound(*player, &mandatory)?;
                        index.role(thing.binding, role, *player, &types)?;
                    }
                    nonempty(thing.fields.len() + thing.players.len() + 1, limits, nodes)?;
                }
            }
            Stage::Update { sets } => {
                nonempty(sets.len(), limits, nodes)?;
                for set in sets {
                    match set {
                        Set::Field {
                            optional: allow_absent,
                            owner,
                            field,
                            operand,
                        } => {
                            bound_item(*owner, *allow_absent, &mandatory, &optional)?;
                            index.ownership(*owner, field, &types)?;
                            if index
                                .ownership_bounds(*owner, field, &types, &profile)
                                .1
                                .is_none_or(|max| max > 1)
                            {
                                return Err(invalid(
                                    ErrorCode::QUERY_PLAN_UPDATE_CARDINALITY,
                                    "update requires a single-valued ownership; clear and attach collection values instead",
                                ));
                            }
                            write_value(
                                &index,
                                field,
                                operand,
                                *allow_absent,
                                (&mandatory, &optional),
                                (&types, &scalar_types),
                                &spec.inputs,
                            )?;
                        }
                        Set::Link {
                            relation,
                            role,
                            player,
                        } => {
                            bound(*relation, &mandatory)?;
                            bound(*player, &mandatory)?;
                            index.role(*relation, role, *player, &types)?;
                        }
                    }
                }
            }
            Stage::Attach { items } => {
                nonempty(items.len(), limits, nodes)?;
                for item in items {
                    match item {
                        AttachItem::Has {
                            owner,
                            field,
                            operand,
                            optional: allow_absent,
                        } => {
                            bound_item(*owner, *allow_absent, &mandatory, &optional)?;
                            index.ownership(*owner, field, &types)?;
                            if let QueryOperand::Input { column } = operand
                                && *allow_absent
                            {
                                validate_operand(
                                    operand,
                                    &mandatory,
                                    &optional,
                                    spec.inputs.len(),
                                )?;
                                if index.attribute_domain(field.attribute())
                                    != Some(spec.inputs[usize::from(column.get())].value_type())
                                {
                                    return Err(invalid(
                                        ErrorCode::QUERY_PLAN_WRITE_VALUE_TYPE,
                                        "write operand differs from the ownership scalar domain",
                                    ));
                                }
                            } else {
                                write_value(
                                    &index,
                                    field,
                                    operand,
                                    *allow_absent,
                                    (&mandatory, &optional),
                                    (&types, &scalar_types),
                                    &spec.inputs,
                                )?;
                            }
                        }
                        AttachItem::Links {
                            relation,
                            role,
                            player,
                            optional: allow_absent,
                        } => {
                            bound_item(*relation, *allow_absent, &mandatory, &optional)?;
                            bound_item(*player, *allow_absent, &mandatory, &optional)?;
                            index.role(*relation, role, *player, &types)?;
                        }
                    }
                }
            }
            Stage::Delete { items } => {
                nonempty(items.len(), limits, nodes)?;
                // Every deletion reads the incoming environment. Lifetimes end
                // together at this stage's boundary, not by item list order.
                for item in items {
                    match item {
                        DeleteItem::Thing {
                            optional: allow_absent,
                            binding,
                        } => {
                            bound_item(*binding, *allow_absent, &mandatory, &optional)?;
                            if !types.contains_key(binding) {
                                return Err(invalid(
                                    ErrorCode::QUERY_PLAN_DELETE_UNTYPED_THING,
                                    "thing deletion requires a typed thing binding",
                                ));
                            }
                        }
                        DeleteItem::Has {
                            optional: allow_absent,
                            owner,
                            field,
                        } => {
                            bound_item(*owner, *allow_absent, &mandatory, &optional)?;
                            index.ownership(*owner, field, &types)?;
                            let minimum = index.ownership_bounds(*owner, field, &types, &profile).0;
                            if minimum > 0 {
                                let replacement_values = spec.pipeline[stage_index + 1..]
                                    .iter()
                                    .flat_map(|stage| match stage {
                                        Stage::Attach { items } => items.as_slice(),
                                        _ => &[],
                                    })
                                    .filter(|item| match item {
                                        AttachItem::Has {
                                            optional,
                                            owner: target,
                                            field: replaced,
                                            operand,
                                        } if target == owner && replaced == field => {
                                            !optional
                                                || operand_is_present(spec, operand, &mandatory)
                                        }
                                        _ => false,
                                    })
                                    .count()
                                    as u64;
                                let deleting_owner = spec.pipeline[stage_index + 1..].iter().any(|stage| matches!(stage, Stage::Delete { items } if items.iter().any(|item| matches!(item, DeleteItem::Thing { binding, .. } if binding == owner))));
                                if replacement_values < minimum && !deleting_owner {
                                    return Err(invalid(
                                        ErrorCode::QUERY_PLAN_REQUIRED_FIELD_DELETE,
                                        "required ownerships must be replaced in the same plan",
                                    ));
                                }
                            }
                        }
                        DeleteItem::HasValue {
                            optional: allow_absent,
                            owner,
                            field,
                            value,
                        } => {
                            bound_item(*owner, *allow_absent, &mandatory, &optional)?;
                            bound_item(*value, *allow_absent, &mandatory, &optional)?;
                            index.ownership(*owner, field, &types)?;

                            let attribute = TypeId::new(
                                TypeKind::Attribute,
                                field.attribute().label().as_str(),
                            )?;
                            if !types.get(value).is_some_and(|candidates| {
                                !candidates.is_empty()
                                    && candidates.iter().all(|candidate| {
                                        index.ancestors(candidate).contains(&attribute)
                                    })
                            }) {
                                return Err(invalid(
                                    ErrorCode::QUERY_PLAN_DELETE_OWNERSHIP_VALUE_TYPE,
                                    "selective ownership deletion requires a bound attribute of the field type or a subtype",
                                ));
                            }
                            if !deleted_ownership_values.insert((*owner, field.clone(), *value)) {
                                return Err(invalid(
                                    ErrorCode::QUERY_PLAN_DUPLICATE_OWNERSHIP_DELETE,
                                    "an ownership value cannot be deleted twice",
                                ));
                            }
                        }
                        DeleteItem::Links {
                            optional: allow_absent,
                            relation,
                            role,
                            player,
                        } => {
                            bound_item(*relation, *allow_absent, &mandatory, &optional)?;
                            bound_item(*player, *allow_absent, &mandatory, &optional)?;
                            index.role(*relation, role, *player, &types)?;
                        }
                        DeleteItem::Players { relation, role } => {
                            bound(*relation, &mandatory)?;
                            index.relation_role(*relation, role, &types)?;
                        }
                    }
                }
                for item in items {
                    if let DeleteItem::Thing { binding, .. } = item {
                        mandatory.remove(binding);
                        optional.remove(binding);
                    }
                }
            }
            Stage::Fetch(document) => {
                let snapshot = matches!(&spec.pipeline[stage_index+1..],
                    [Stage::Delete { .. }, tail @ ..] if tail.iter().all(|s| matches!(s, Stage::Sort {..} | Stage::Offset {..} | Stage::Limit {..})));
                if stage_index + 1 != spec.pipeline.len() && !snapshot {
                    return Err(invalid(
                        ErrorCode::QUERY_PLAN_FETCH_NOT_LAST,
                        "a thing fetch is terminal or immediately precedes a terminal delete",
                    ));
                }
                if snapshot {
                    // Replaying a write prefix would apply mutations twice.
                    if spec.pipeline[..stage_index].iter().any(|stage| {
                        matches!(
                            stage,
                            Stage::Insert { .. }
                                | Stage::Put { .. }
                                | Stage::Update { .. }
                                | Stage::Attach { .. }
                                | Stage::Delete { .. }
                        )
                    }) {
                        return Err(invalid(
                            ErrorCode::QUERY_PLAN_FETCH_DELETE_PREFIX,
                            "a deletion snapshot requires a read-only prefix",
                        ));
                    }
                    let Some(Stage::Delete { items }) = spec.pipeline.get(stage_index + 1) else {
                        unreachable!()
                    };
                    if !matches!(items.as_slice(), [DeleteItem::Thing { binding, .. }] if *binding == document.thing)
                    {
                        return Err(invalid(
                            ErrorCode::QUERY_PLAN_FETCH_DELETE_TARGET,
                            "a deletion snapshot captures exactly the thing being deleted",
                        ));
                    }
                    // The answer retains authority from before its root is deleted.
                    captured_environment = Some((mandatory.clone(), optional.clone()));
                }
                if !matches!(
                    spec.operation,
                    Operation::Rows
                        | Operation::Write {
                            returns: WriteReturns::Rows
                        }
                ) || !matches!(&spec.output, QueryOutput::Rows { columns } if columns.is_empty())
                {
                    return Err(invalid(
                        ErrorCode::QUERY_PLAN_FETCH_OUTPUT,
                        "a thing fetch answers rows with an empty declared output",
                    ));
                }
                check_binding(document.thing, spec.bindings.len())?;
                nonempty(
                    document.roles.len() + document.scalars.len() + 1,
                    limits,
                    nodes,
                )?;
                let mut keys = BTreeSet::new();
                for scalar in &document.scalars {
                    check_binding(scalar.binding, spec.bindings.len())?;
                    let key = scalar.key.as_str();
                    if key.starts_with('_') || key == "attributes" || !keys.insert(key) {
                        return Err(invalid(
                            ErrorCode::QUERY_PLAN_FETCH_SCALAR_KEY,
                            "scalar fetch keys must be unique and distinct from hydration keys",
                        ));
                    }
                }
                for (index, role) in document.roles.iter().enumerate() {
                    if document.roles[..index].contains(role) {
                        return Err(invalid(
                            ErrorCode::QUERY_PLAN_FETCH_DUPLICATE_ROLE,
                            "a thing fetch lists each role once",
                        ));
                    }
                }
                fetched = Some(document);
            }
            Stage::Collect { bindings } => {
                // Nested fetch returns a plain JSON value, including for
                // optional attributes. Keep its schema domain for decoding.
                if let QueryOutput::Rows { columns } = &spec.output {
                    for id in columns {
                        if let Some(domain) = types.get(id).and_then(|t| index.scalar_domain(t)) {
                            scalar_types.insert(*id, domain);
                        } else if !scalar_types.contains_key(id)
                            && !types.get(id).is_some_and(|t| {
                                !t.is_empty()
                                    && t.iter().all(|ty| {
                                        matches!(ty.kind(), TypeKind::Entity | TypeKind::Relation)
                                    })
                            })
                        {
                            return Err(collect_scope());
                        }
                    }
                }
                if stage_index + 1 != spec.pipeline.len()
                    || !matches!(
                        spec.pipeline[..stage_index].last(),
                        Some(Stage::Match { .. })
                    )
                    || bindings.iter().any(|id| {
                        !optional.contains(id)
                            || !types.get(id).is_some_and(|domains| {
                                !domains.is_empty()
                                    && domains.iter().all(|ty| {
                                        matches!(ty.kind(), TypeKind::Entity | TypeKind::Relation)
                                    })
                            })
                    })
                {
                    return Err(collect_scope());
                }
            }
            _ => {
                reading = true;
                read_tail.push(stage.read_stage().expect("read stage"));
            }
        }
    }
    let (mandatory, optional) = validate_read_tail(
        &read_tail,
        mandatory,
        optional,
        spec.bindings.len(),
        limits.structural,
        &scalar_types,
    )?;
    reduced_scalar_types(
        &read_tail,
        &index,
        &mut types,
        &mut scalar_types,
        &mut categories,
    )?;
    for (binding, domains) in &types {
        binding_types
            .entry(*binding)
            .or_default()
            .extend(domains.iter().cloned());
    }
    if let Some(output_types) = output_types
        && let QueryOutput::Rows { columns } = &spec.output
    {
        for binding in columns {
            if let Some(domains) = types.get(binding)
                && !domains.is_empty()
                && domains
                    .iter()
                    .all(|domain| matches!(domain.kind(), TypeKind::Entity | TypeKind::Relation))
            {
                output_types.insert(*binding, domains.clone());
            }
        }
    }
    if let Some(document) = fetched {
        let (answer_mandatory, answer_optional) = captured_environment
            .as_ref()
            .map_or((&mandatory, &optional), |(mandatory, optional)| {
                (mandatory, optional)
            });
        index.thing_document(document, answer_mandatory, answer_optional, &types)?;
        for scalar in &document.scalars {
            let present_scalar = answer_mandatory.contains(&scalar.binding)
                && !answer_optional.contains(&scalar.binding)
                && scalar_types.contains_key(&scalar.binding);
            let thing_iid = (answer_mandatory.contains(&scalar.binding)
                || answer_optional.contains(&scalar.binding))
                && types.get(&scalar.binding).is_some_and(|domains| {
                    !domains.is_empty()
                        && domains.iter().all(|domain| {
                            matches!(domain.kind(), TypeKind::Entity | TypeKind::Relation)
                        })
                });
            if !present_scalar && !thing_iid {
                return Err(invalid(
                    ErrorCode::QUERY_PLAN_FETCH_SCALAR_BINDING,
                    "scalar fetch fields require a present scalar or bound entity/relation IID",
                ));
            }
        }
        return Ok(ValidatedRows {
            fetch_document_shape: Some(FetchDocumentShape::new(
                &index,
                document,
                &types,
                &scalar_types,
                answer_optional,
                &profile,
            )),
            scalar_types,
            optional,
        });
    } else if !matches!(&spec.output, QueryOutput::Rows { columns } if columns.is_empty() && matches!(spec.operation,Operation::Count|Operation::Exists|Operation::Write{returns:WriteReturns::Matched}))
    {
        validate_output(&spec.output, &mandatory, &optional, limits.structural)?;
    }
    Ok(ValidatedRows {
        fetch_document_shape: None,
        scalar_types,
        optional,
    })
}

#[allow(clippy::too_many_arguments)]
fn validate_read_tail(
    read_tail: &[ReadStage],
    mandatory: BTreeSet<BindingId>,
    optional: BTreeSet<BindingId>,
    binding_count: usize,
    limits: StructuralLimits,
    scalar_types: &BTreeMap<BindingId, ValueTypeTag>,
) -> Result<(BTreeSet<BindingId>, BTreeSet<BindingId>), Diagnostic> {
    let (mandatory, optional) =
        validate_read_stages(read_tail, mandatory, optional, binding_count, limits)?;
    for stage in read_tail {
        // TypeDB orders no vector (QUA20).
        if let ReadStage::Sort { terms } = stage
            && terms.iter().any(|term| {
                matches!(
                    scalar_types.get(&term.binding()),
                    Some(ValueTypeTag::Duration | ValueTypeTag::Vector { .. })
                )
            })
        {
            return Err(invalid(
                ErrorCode::QUERY_PLAN_SORT_UNORDERED_VALUE,
                ErrorCode::QUERY_PLAN_SORT_UNORDERED_VALUE.message(),
            ));
        }
    }
    Ok((mandatory, optional))
}

/// Validate known comparison domains before provider execution, including
/// branch-local ownerships. Numeric scalar domains may compare with each other.
/// Duration ranges remain refused consistently across measured profiles.
/// A nested `let` in an `or` arm or a negation owns one fresh name.
/// Optional assignments have their own visibility rules.
fn collect_branch_lets(
    patterns: &[QueryPattern],
    local: bool,
    bindings: &mut BTreeSet<BindingId>,
) -> Result<(), Diagnostic> {
    for pattern in patterns {
        match pattern {
            QueryPattern::Or { branches } => {
                for branch in branches {
                    collect_branch_lets(branch, true, bindings)?;
                }
            }
            QueryPattern::Not { patterns } => collect_branch_lets(patterns, true, bindings)?,
            QueryPattern::Try { patterns } => collect_branch_lets(patterns, false, bindings)?,
            QueryPattern::Let { binding, .. } if local && !bindings.insert(*binding) => {
                return Err(invalid(
                    ErrorCode::QUERY_PLAN_LET_BINDING_NOT_FRESH,
                    "each branch assignment requires its own binding",
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

fn validate_comparisons(
    patterns: &[QueryPattern],
    scalar_types: &BTreeMap<BindingId, ValueTypeTag>,
    attribute_bindings: &BTreeSet<BindingId>,
    inputs: &[InputColumn],
    index: &SchemaIndex<'_>,
) -> Result<(), Diagnostic> {
    use crate::migration_assertion::ValueComparator;
    let mut scalar_types = scalar_types.clone();
    let mut attribute_bindings = attribute_bindings.clone();
    let mut local_types = BTreeMap::new();
    for pattern in patterns {
        index.pattern_types(pattern, &mut local_types)?;
    }
    for (binding, types) in local_types {
        if types.iter().any(|id| id.kind() == TypeKind::Attribute) {
            attribute_bindings.insert(binding);
        }
        if let Some(domain) = index.scalar_domain(&types) {
            scalar_types.insert(binding, domain);
        }
    }
    let domain = |operand: &QueryOperand| match operand {
        QueryOperand::Literal { value } => Some(value.value_type()),
        QueryOperand::Binding { binding } => scalar_types.get(binding).copied(),
        QueryOperand::Input { column } => inputs
            .get(usize::from(column.get()))
            .map(InputColumn::value_type),
    };
    let duration = |operand| domain(operand) == Some(ValueTypeTag::Duration);
    for pattern in patterns {
        if let QueryPattern::Value {
            left: QueryOperand::Binding { binding: left },
            right: QueryOperand::Binding { binding: right },
            ..
        } = pattern
            && left == right
            && attribute_bindings.contains(left)
        {
            return Err(invalid(
                ErrorCode::QUERY_PLAN_ATTRIBUTE_SELF_COMPARISON,
                "An attribute variable cannot be compared with itself. Compare two independent witnesses or drop the tautology",
            ));
        }
        if let QueryPattern::Value {
            comparator,
            left,
            right,
        } = pattern
            && matches!(
                comparator,
                ValueComparator::Contains
                    | ValueComparator::StartsWith
                    | ValueComparator::EndsWith
                    | ValueComparator::Like
            )
        {
            if matches!(
                comparator,
                ValueComparator::StartsWith | ValueComparator::EndsWith | ValueComparator::Like
            ) && matches!(right, QueryOperand::Binding { .. })
            {
                return Err(invalid(
                    ErrorCode::QUERY_PLAN_COMPARE_REGEX_LITERAL,
                    "like requires a literal or bound string input",
                ));
            }
            for operand in [left, right] {
                if operand_type(operand, &scalar_types, inputs).ok() != Some(ValueTypeTag::String) {
                    return Err(invalid(
                        ErrorCode::QUERY_PLAN_COMPARE_STRING_TYPE,
                        "string comparisons require string operands",
                    ));
                }
            }
        }
        if let QueryPattern::Value { left, right, .. } = pattern
            && let (Ok(left), Ok(right)) = (
                operand_type(left, &scalar_types, inputs),
                operand_type(right, &scalar_types, inputs),
            )
            && left != right
            && !(numeric(left) && numeric(right))
        {
            return Err(invalid(
                ErrorCode::QUERY_PLAN_VALUE_TYPE_MISMATCH,
                "comparison operands belong to incompatible scalar domains",
            ));
        }
        match pattern {
            QueryPattern::Value {
                comparator,
                left,
                right,
            } if matches!(
                comparator,
                ValueComparator::Less
                    | ValueComparator::LessOrEqual
                    | ValueComparator::Greater
                    | ValueComparator::GreaterOrEqual
            ) && (duration(left) || duration(right)) =>
            {
                return Err(invalid(
                    ErrorCode::QUERY_PLAN_DURATION_RANGE,
                    "durations are not totally ordered; compare a derived numeric value or use equality",
                ));
            }
            QueryPattern::Or { branches } => {
                for branch in branches {
                    validate_comparisons(
                        branch,
                        &scalar_types,
                        &attribute_bindings,
                        inputs,
                        index,
                    )?;
                }
            }
            QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
                validate_comparisons(patterns, &scalar_types, &attribute_bindings, inputs, index)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn nonempty(count: usize, limits: QueryLimits, nodes: &mut usize) -> Result<(), Diagnostic> {
    if count == 0 {
        return Err(invalid(
            ErrorCode::QUERY_PLAN_WRITE_EMPTY,
            "a write stage requires at least one term",
        ));
    }
    *nodes = nodes.saturating_add(count);
    // One code for two limits, so the refusal is annotated here.
    let exceeded = if count > limits.structural.boolean_terms {
        "boolean_terms"
    } else if *nodes > limits.structural.predicate_nodes {
        "predicate_nodes"
    } else {
        return Ok(());
    };
    Err(limits.annotate_limit(
        Diagnostic::new(
            ErrorCode::QUERY_PLAN_WRITE_TERM_LIMIT,
            "write terms exceed the structural ceiling",
        ),
        exceeded,
    ))
}

fn bound(binding: BindingId, visible: &BTreeSet<BindingId>) -> Result<(), Diagnostic> {
    if visible.contains(&binding) {
        Ok(())
    } else {
        Err(invalid(
            ErrorCode::QUERY_PLAN_WRITE_UNBOUND_TARGET,
            "write references an unbound or deleted binding",
        ))
    }
}

/// A write item's binding: mandatory, or optional in an optional item
/// (TypeDB runs the item only in the rows where the binding is present).
fn bound_item(
    binding: BindingId,
    optional_item: bool,
    mandatory: &BTreeSet<BindingId>,
    optional: &BTreeSet<BindingId>,
) -> Result<(), Diagnostic> {
    if optional_item && optional.contains(&binding) {
        Ok(())
    } else {
        bound(binding, mandatory)
    }
}

/// A written value: its operand is visible and has the ownership's scalar
/// type. Only an optional item may read an optional binding (TypeDB's
/// REP252 outside the block).
fn write_value(
    index: &SchemaIndex<'_>,
    field: &OwnsFactId,
    operand: &QueryOperand,
    optional_item: bool,
    (mandatory, optional): (&BTreeSet<BindingId>, &BTreeSet<BindingId>),
    (types, scalar_types): (
        &BTreeMap<BindingId, BTreeSet<TypeId>>,
        &BTreeMap<BindingId, ValueTypeTag>,
    ),
    inputs: &[InputColumn],
) -> Result<(), Diagnostic> {
    match operand {
        QueryOperand::Binding { binding } if optional_item && optional.contains(binding) => {
            let domain = scalar_types
                .get(binding)
                .copied()
                .or_else(|| types.get(binding).and_then(|ts| index.scalar_domain(ts)))
                .ok_or_else(|| {
                    invalid(
                        ErrorCode::QUERY_PLAN_ATTACH_OPERAND_TYPE,
                        "an optional write requires a typed scalar",
                    )
                })?;
            index.field_value(
                field,
                operand,
                &BTreeMap::from([(*binding, domain)]),
                inputs,
            )
        }
        _ => {
            validate_operand(operand, mandatory, optional, inputs.len())?;
            index.field_value(field, operand, scalar_types, inputs)
        }
    }
}

/// The scalar types TypeDB gives the reduce outputs of `read_tail`: `count`
/// an integer; `sum`, `min` and `max` their input's type; `mean` and
/// `median` a double, or a decimal for a decimal input; `std` a double.
fn reduced_scalar_types(
    read_tail: &[ReadStage],
    index: &SchemaIndex<'_>,
    types: &mut BTreeMap<BindingId, BTreeSet<TypeId>>,
    scalar_types: &mut BTreeMap<BindingId, ValueTypeTag>,
    categories: &mut BTreeMap<BindingId, Category>,
) -> Result<(), Diagnostic> {
    for stage in read_tail {
        let ReadStage::Reduce { assignments, .. } = stage else {
            continue;
        };
        for assignment in assignments {
            let input = assignment.input().and_then(|input| {
                scalar_types
                    .get(&input)
                    .copied()
                    .or_else(|| types.get(&input).and_then(|ts| index.scalar_domain(ts)))
            });
            if let Some(input) = input
                && !reducer_takes(assignment.reducer(), input)
            {
                // TypeDB refuses it with QUA15 (unsupported value type).
                return Err(invalid(
                    ErrorCode::QUERY_PLAN_REDUCE_INPUT_TYPE,
                    "the reducer does not take the input's value type: sum, mean, median and std take integer, double or decimal; min and max take those, string, date, datetime and datetime-tz",
                ));
            }
            let domain = match assignment.reducer() {
                Reducer::Count => Some(ValueTypeTag::Long),
                Reducer::Sum | Reducer::Min | Reducer::Max => input,
                Reducer::Mean | Reducer::Median => input.map(|input| match input {
                    ValueTypeTag::Decimal => ValueTypeTag::Decimal,
                    _ => ValueTypeTag::Double,
                }),
                Reducer::Std => input.map(|_| ValueTypeTag::Double),
            };
            // A reduce output is a value; its name was dropped, if bound before.
            categorize(assignment.assigned(), Category::Value, categories)?;
            types.remove(&assignment.assigned());
            scalar_types.remove(&assignment.assigned());
            if let Some(domain) = domain {
                scalar_types.insert(assignment.assigned(), domain);
            }
        }
    }
    Ok(())
}

/// The input value types TypeDB takes for each reducer on 3.16.
fn reducer_takes(reducer: Reducer, input: ValueTypeTag) -> bool {
    use ValueTypeTag::{Date, DateTime, DateTimeTz, Decimal, Double, Long, String};
    match reducer {
        Reducer::Count => true,
        Reducer::Sum | Reducer::Mean | Reducer::Median | Reducer::Std => {
            matches!(input, Long | Double | Decimal)
        }
        Reducer::Min | Reducer::Max => matches!(
            input,
            Long | Double | Decimal | String | Date | DateTime | DateTimeTz
        ),
    }
}

/// What a binding is for the whole plan, TypeDB's variable category: an
/// entity or relation, an attribute, or a value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Category {
    Object,
    Attribute,
    Value,
}

impl Category {
    fn of(kind: TypeKind) -> Self {
        match kind {
            TypeKind::Entity | TypeKind::Relation => Self::Object,
            TypeKind::Attribute => Self::Attribute,
            TypeKind::Struct => Self::Value,
        }
    }
}

/// Record the category a declaration gives `binding`; refuse a later
/// declaration, visible or not, of another one. The lowering reads one per
/// name for the whole plan (an object fetches as `iid($x)`, an attribute or
/// value as `$x`), and TypeDB refuses a visible name declared as another
/// (`REP1`, `INF11`). The one place a category is checked.
fn categorize(
    binding: BindingId,
    category: Category,
    categories: &mut BTreeMap<BindingId, Category>,
) -> Result<(), Diagnostic> {
    if *categories.entry(binding).or_insert(category) != category {
        return Err(invalid(
            ErrorCode::QUERY_PLAN_REDUCE_ASSIGNED_BOUND,
            "a binding declared again takes another category than before",
        ));
    }
    Ok(())
}

/// Record the types a stage states for a binding it declares while it is
/// not visible: new, or a name a `select` or `reduce` dropped bound again,
/// its category already checked. An entity or relation may state other
/// types; the record becomes the union. An attribute states the same type
/// set, since its value type decodes the answer. A declaration that states
/// no types, and a value, keep the record.
fn declare(
    binding: BindingId,
    stated: Option<&BTreeSet<TypeId>>,
    binding_types: &mut BTreeMap<BindingId, BTreeSet<TypeId>>,
) -> Result<(), Diagnostic> {
    let Some(stated) = stated else {
        return Ok(());
    };
    let earlier = binding_types.entry(binding).or_default();
    if has_attribute(earlier) && earlier != stated {
        return Err(invalid(
            ErrorCode::QUERY_PLAN_REDUCE_ASSIGNED_BOUND,
            "an attribute bound again takes another type than before",
        ));
    }
    earlier.extend(stated.iter().cloned());
    Ok(())
}

fn has_attribute(types: &BTreeSet<TypeId>) -> bool {
    types.iter().any(|id| id.kind() == TypeKind::Attribute)
}

/// The bindings a match assigns from a schema function call at its top
/// level. TypeDB answers such a cell absent when the function returns no
/// value of a `max`-style reduction (`match let $v = top-score();` with no
/// score stored answers `{v: absent}`), so an answer reads it as optional.
fn function_results(pipeline: &[Stage]) -> BTreeSet<BindingId> {
    pipeline
        .iter()
        .filter_map(|stage| match stage {
            Stage::Match { patterns } => Some(patterns),
            _ => None,
        })
        .flatten()
        .filter_map(|pattern| match pattern {
            Pattern::Read(QueryPattern::FunctionCall { assigned, .. }) => Some(*assigned),
            _ => None,
        })
        .collect()
}

fn validate_operand(
    operand: &QueryOperand,
    mandatory: &BTreeSet<BindingId>,
    optional: &BTreeSet<BindingId>,
    inputs: usize,
) -> Result<(), Diagnostic> {
    match operand {
        // TypeDB's REP252: an optional variable outside an optional block.
        QueryOperand::Binding { binding } if optional.contains(binding) => {
            return Err(invalid(
                ErrorCode::QUERY_PLAN_WRITE_OPTIONAL_OPERAND,
                "write operands require present values",
            ));
        }
        QueryOperand::Binding { binding } => bound(*binding, mandatory)?,
        QueryOperand::Input { column } if usize::from(column.get()) >= inputs => {
            return Err(invalid(
                ErrorCode::QUERY_PLAN_UNKNOWN_INPUT,
                "write references an undeclared input",
            ));
        }
        _ => {}
    }
    Ok(())
}

/// For each linked role that specializes another, its most general role.
fn role_families(pipeline: &[Stage], schema: &DeclaredSchema) -> BTreeMap<RoleId, RoleId> {
    fn visit(pattern: &QueryPattern, roles: &mut BTreeSet<RoleId>) {
        match pattern {
            QueryPattern::Links { players, .. } => {
                roles.extend(players.iter().map(|player| player.role().clone()));
            }
            QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
                patterns.iter().for_each(|pattern| visit(pattern, roles));
            }
            QueryPattern::Or { branches } => {
                branches
                    .iter()
                    .flatten()
                    .for_each(|pattern| visit(pattern, roles));
            }
            _ => {}
        }
    }
    let mut roles = BTreeSet::new();
    for stage in pipeline {
        if let Stage::Match { patterns } = stage {
            for pattern in patterns {
                if let Pattern::Read(pattern) = pattern {
                    visit(pattern, &mut roles);
                }
            }
        }
    }
    let specializes = |role: &RoleId| {
        let relation = TypeId::new(TypeKind::Relation, role.declaring_relation().as_str()).ok()?;
        let id = RelatesFactId::new(relation, role.clone()).ok()?;
        match schema.fact(&SchemaFactId::Relates(id)) {
            Some(SchemaFact::Relates(fact)) => fact.specializes().cloned(),
            _ => None,
        }
    };
    let mut families = BTreeMap::new();
    for role in roles {
        let mut family = role.clone();
        let mut seen = BTreeSet::from([family.clone()]);
        while let Some(parent) = specializes(&family) {
            if !seen.insert(parent.clone()) {
                break;
            }
            family = parent;
        }
        if family != role {
            families.insert(role, family);
        }
    }
    families
}

/// Matched attribute types that have a declared subtype in `schema`.
fn subtyped_attributes(pipeline: &[Stage], schema: &DeclaredSchema) -> BTreeSet<AttributeId> {
    fn visit(
        pattern: &QueryPattern,
        parents: &BTreeSet<&TypeId>,
        found: &mut BTreeSet<AttributeId>,
    ) {
        match pattern {
            QueryPattern::Has { attribute_id, .. } | QueryPattern::HasType { attribute_id, .. } => {
                if TypeId::new(TypeKind::Attribute, attribute_id.label().as_str())
                    .is_ok_and(|id| parents.contains(&id))
                {
                    found.insert(attribute_id.clone());
                }
            }
            QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
                for pattern in patterns {
                    visit(pattern, parents, found);
                }
            }
            QueryPattern::Or { branches } => {
                for pattern in branches.iter().flatten() {
                    visit(pattern, parents, found);
                }
            }
            _ => {}
        }
    }
    let parents = schema
        .supertypes()
        .values()
        .filter(|id| id.kind() == TypeKind::Attribute)
        .collect::<BTreeSet<_>>();
    let mut found = BTreeSet::new();
    if parents.is_empty() {
        return found;
    }
    for stage in pipeline {
        if let Stage::Match { patterns } = stage {
            for pattern in patterns {
                if let Pattern::Read(pattern) = pattern {
                    visit(pattern, &parents, &mut found);
                }
            }
        }
    }
    found
}

struct SchemaIndex<'a> {
    schema: &'a DeclaredSchema,
    parents: &'a BTreeMap<TypeId, TypeId>,
}

impl<'a> SchemaIndex<'a> {
    fn new(schema: &'a DeclaredSchema) -> Self {
        Self {
            schema,
            parents: schema.supertypes(),
        }
    }
    /// Whether `owner` or one of its supertypes directly owns the attribute
    /// labelled like `attribute`: one fact lookup per supertype.
    fn owns_label(&self, owner: &TypeId, attribute: &TypeId) -> bool {
        let Ok(attribute) = AttributeId::new(attribute.label().as_str()) else {
            return false;
        };
        self.ancestors(owner).into_iter().any(|ancestor| {
            OwnsFactId::new(ancestor, attribute.clone())
                .is_ok_and(|id| self.schema.fact(&SchemaFactId::Owns(id)).is_some())
        })
    }
    fn ancestors(&self, type_id: &TypeId) -> Vec<TypeId> {
        let mut result = Vec::new();
        let mut seen = BTreeSet::new();
        let mut current = Some(type_id);
        while let Some(id) = current {
            if !seen.insert(id.clone()) {
                break;
            }
            result.push(id.clone());
            current = self.parents.get(id);
        }
        result
    }
    /// `type_id`, and with `include_subtypes` every declared subtype.
    fn candidates(&self, type_id: &TypeId, include_subtypes: bool) -> BTreeSet<TypeId> {
        let mut candidates = BTreeSet::from([type_id.clone()]);
        if include_subtypes {
            for fact in self.schema.facts() {
                if let SchemaFact::Type(fact) = fact
                    && self.ancestors(fact.id()).contains(type_id)
                {
                    candidates.insert(fact.id().clone());
                }
            }
        }
        candidates
    }
    fn exists(&self, type_id: &TypeId) -> Result<(), Diagnostic> {
        if self
            .schema
            .fact(&SchemaFactId::Type(type_id.clone()))
            .is_none()
        {
            return Err(invalid(
                ErrorCode::QUERY_PLAN_UNKNOWN_TYPE,
                "plan references an undeclared schema type",
            ));
        }
        Ok(())
    }
    fn read_type(&self, type_id: &TypeId, include_subtypes: bool) -> Result<(), Diagnostic> {
        self.exists(type_id)?;
        if !include_subtypes && self.is_abstract(type_id) {
            return Err(Diagnostic::new(
                crate::error_code::ErrorCode::QUERY_PLAN_ABSTRACT_EXACT_READ,
                format!(
                    "exact read of abstract type {} has no direct instances; use subtypes",
                    type_id.label().as_str()
                ),
            )
            .at(crate::diagnostic::DiagnosticPathSegment::Identifier(
                type_id.label().as_str().to_owned(),
            )));
        }
        Ok(())
    }
    fn ownership_mode_label(
        &self,
        attribute: &AttributeId,
        mode: TypeMatchMode,
    ) -> Result<TypeId, Diagnostic> {
        let label = TypeId::new(TypeKind::Attribute, attribute.label().as_str())?;
        self.exists(&label)?;
        if mode == TypeMatchMode::IsaExact && self.is_abstract(&label) {
            return Err(invalid(
                ErrorCode::QUERY_PLAN_ABSTRACT_EXACT_OWNERSHIP,
                "abstract ownership labels require isa, not isa!",
            ));
        }
        Ok(label)
    }
    fn scoped_ownership_labels(&self, pattern: &QueryPattern) -> Result<(), Diagnostic> {
        match pattern {
            QueryPattern::Isa {
                type_id,
                include_subtypes,
                ..
            } => {
                self.read_type(type_id, *include_subtypes)?;
            }
            QueryPattern::HasType {
                attribute_id, mode, ..
            } => {
                self.ownership_mode_label(attribute_id, *mode)?;
            }
            QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
                for pattern in patterns {
                    self.scoped_ownership_labels(pattern)?;
                }
            }
            QueryPattern::Or { branches } => {
                for pattern in branches.iter().flatten() {
                    self.scoped_ownership_labels(pattern)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn annotation(&self, subject: AnnotationSubjectId, kind: AnnotationKindId) -> bool {
        self.schema
            .fact(&SchemaFactId::Annotation(AnnotationFactId::new(
                subject, kind,
            )))
            .is_some()
    }
    fn is_abstract(&self, type_id: &TypeId) -> bool {
        self.annotation(
            AnnotationSubjectId::Type(type_id.clone()),
            AnnotationKindId::Abstract,
        )
    }
    fn concrete(&self, type_id: &TypeId) -> Result<(), Diagnostic> {
        self.exists(type_id)?;
        if self.is_abstract(type_id) {
            return Err(invalid(
                ErrorCode::QUERY_PLAN_ABSTRACT_INSERT,
                "insert and put require concrete types",
            ));
        }
        Ok(())
    }
    fn pattern_types(
        &self,
        pattern: &QueryPattern,
        types: &mut BTreeMap<BindingId, BTreeSet<TypeId>>,
    ) -> Result<(), Diagnostic> {
        let constrain = |types: &mut BTreeMap<BindingId, BTreeSet<TypeId>>,
                         binding,
                         candidates: BTreeSet<TypeId>| {
            if let Some(previous) = types.get_mut(&binding) {
                previous.retain(|candidate| candidates.contains(candidate));
            } else {
                types.insert(binding, candidates);
            }
        };
        match pattern {
            QueryPattern::Isa {
                binding,
                type_id,
                include_subtypes,
            } => {
                self.read_type(type_id, *include_subtypes)?;
                constrain(types, *binding, self.candidates(type_id, *include_subtypes));
            }
            QueryPattern::HasType {
                attribute,
                attribute_id,
                owner,
                mode,
            } => {
                let label = self.ownership_mode_label(attribute_id, *mode)?;
                let mut attributes = self
                    .schema
                    .facts()
                    .filter_map(|fact| match fact {
                        SchemaFact::Type(fact)
                            if !self.is_abstract(fact.id())
                                && (fact.id() == &label
                                    || (*mode == TypeMatchMode::Isa
                                        && self.ancestors(fact.id()).contains(&label))) =>
                        {
                            Some(fact.id().clone())
                        }
                        _ => None,
                    })
                    .collect::<BTreeSet<_>>();
                if let Some(previous) = types.get(attribute) {
                    attributes.retain(|id| previous.contains(id));
                }
                let owns = |owner: &TypeId, attribute: &TypeId| self.owns_label(owner, attribute);
                let mut owners = self
                    .schema
                    .facts()
                    .filter_map(|fact| match fact {
                        SchemaFact::Type(fact)
                            if !self.is_abstract(fact.id())
                                && attributes
                                    .iter()
                                    .any(|attribute| owns(fact.id(), attribute)) =>
                        {
                            Some(fact.id().clone())
                        }
                        _ => None,
                    })
                    .collect::<BTreeSet<_>>();
                if let Some(previous) = types.get(owner) {
                    owners.retain(|id| previous.contains(id));
                }
                attributes.retain(|attribute| owners.iter().any(|owner| owns(owner, attribute)));
                if attributes.is_empty() || owners.is_empty() {
                    return Err(invalid(
                        ErrorCode::QUERY_PLAN_OWNERSHIP_DOMAIN_EMPTY,
                        "ownership mode and schema leave no compatible owner and attribute types",
                    ));
                }
                constrain(types, *owner, owners);
                constrain(types, *attribute, attributes);
            }
            QueryPattern::Has {
                attribute,
                attribute_id,
                ..
            } => {
                let id = TypeId::new(TypeKind::Attribute, attribute_id.label().as_str())?;
                self.exists(&id)?;
                constrain(types, *attribute, BTreeSet::from([id]));
            }
            QueryPattern::Links {
                include_subtypes,
                relation,
                relation_id,
                ..
            } => {
                self.exists(relation_id)?;
                constrain(
                    types,
                    *relation,
                    self.candidates(relation_id, *include_subtypes),
                );
            }
            QueryPattern::Or { branches } => {
                let mut alternatives = BTreeMap::<BindingId, BTreeSet<TypeId>>::new();
                for branch in branches {
                    let mut local = types.clone();
                    for pattern in branch {
                        self.pattern_types(pattern, &mut local)?;
                    }
                    for (binding, candidates) in local {
                        alternatives.entry(binding).or_default().extend(candidates);
                    }
                }
                *types = alternatives;
            }
            QueryPattern::Not { .. } => self.scoped_ownership_labels(pattern)?,
            QueryPattern::Try { patterns } => {
                let mut local = types.clone();
                for pattern in patterns {
                    self.pattern_types(pattern, &mut local)?;
                }
                for (binding, candidates) in local {
                    types.entry(binding).or_insert(candidates);
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn type_owns_key(&self, ty: &TypeId, attribute: &AttributeId) -> bool {
        self.ancestors(ty).into_iter().any(|owner| {
            OwnsFactId::new(owner, attribute.clone()).is_ok_and(|id| {
                self.annotation(AnnotationSubjectId::Owns(id), AnnotationKindId::Key)
            })
        })
    }

    fn ownership_bounds(
        &self,
        owner: BindingId,
        field: &OwnsFactId,
        types: &BTreeMap<BindingId, BTreeSet<TypeId>>,
        profile: &crate::semantic_profile::SemanticProfile,
    ) -> (u64, Option<u64>) {
        let mut minimum = 0;
        let mut maximum = Some(0);
        for candidate in types.get(&owner).into_iter().flatten() {
            let (candidate_minimum, candidate_maximum) = self
                .type_ownership_bounds(candidate, field.attribute(), profile)
                .unwrap_or((0, None));
            minimum = minimum.max(candidate_minimum);
            maximum = match (maximum, candidate_maximum) {
                (Some(left), Some(right)) => Some(std::cmp::max(left, right)),
                _ => None,
            };
        }
        (minimum, maximum)
    }

    fn type_ownership_bounds(
        &self,
        candidate: &TypeId,
        attribute: &AttributeId,
        profile: &crate::semantic_profile::SemanticProfile,
    ) -> Option<(u64, Option<u64>)> {
        let mut minimum = None;
        let mut maximum = None;
        for owner in self.ancestors(candidate) {
            let Ok(id) = OwnsFactId::new(owner, attribute.clone()) else {
                continue;
            };
            if self.schema.fact(&SchemaFactId::Owns(id.clone())).is_none() {
                continue;
            }
            let cardinality = self.ownership_cardinality(&id, profile);
            minimum = Some(minimum.unwrap_or(0).max(cardinality.min()));
            maximum = match (maximum, cardinality.max()) {
                (Some(left), Some(right)) => Some(std::cmp::min(left, right)),
                (left, right) => left.or(right),
            };
        }
        minimum.map(|min| (min, maximum))
    }

    /// The cardinality of `role`: how many players a relation can have in
    /// it.
    fn role_cardinality(
        &self,
        role: &RoleId,
        profile: &crate::semantic_profile::SemanticProfile,
    ) -> crate::value::Cardinality {
        let explicit = TypeId::new(TypeKind::Relation, role.declaring_relation().as_str())
            .and_then(|relation| RelatesFactId::new(relation, role.clone()))
            .ok()
            .and_then(|relates| {
                match self
                    .schema
                    .fact(&SchemaFactId::Annotation(AnnotationFactId::new(
                        AnnotationSubjectId::Relates(relates),
                        AnnotationKindId::Card,
                    ))) {
                    Some(SchemaFact::Annotation(annotation)) => match annotation.value() {
                        crate::schema::SchemaAnnotationValue::Cardinality(value) => Some(*value),
                        _ => None,
                    },
                    _ => None,
                }
            });
        profile.effective_cardinality(
            crate::semantic_profile::InterfaceKind::Relates,
            explicit,
            false,
        )
    }

    fn ownership_cardinality(
        &self,
        field: &OwnsFactId,
        profile: &crate::semantic_profile::SemanticProfile,
    ) -> crate::value::Cardinality {
        let explicit = match self
            .schema
            .fact(&SchemaFactId::Annotation(AnnotationFactId::new(
                AnnotationSubjectId::Owns(field.clone()),
                AnnotationKindId::Card,
            ))) {
            Some(SchemaFact::Annotation(annotation)) => match annotation.value() {
                crate::schema::SchemaAnnotationValue::Cardinality(value) => Some(*value),
                _ => None,
            },
            _ => None,
        };
        profile.effective_cardinality(
            crate::semantic_profile::InterfaceKind::Owns,
            explicit,
            self.annotation(
                AnnotationSubjectId::Owns(field.clone()),
                AnnotationKindId::Key,
            ),
        )
    }

    fn ownership(
        &self,
        owner: BindingId,
        field: &OwnsFactId,
        types: &BTreeMap<BindingId, BTreeSet<TypeId>>,
    ) -> Result<(), Diagnostic> {
        let ownership = self.ancestors(field.owner()).into_iter().find_map(|owner| {
            let id = OwnsFactId::new(owner, field.attribute().clone()).ok()?;
            self.schema.fact(&SchemaFactId::Owns(id))
        });
        match ownership {
            Some(SchemaFact::Owns(fact)) => require_unordered_write(fact.collection_mode())?,
            _ => {
                return Err(invalid(
                    ErrorCode::QUERY_PLAN_UNDECLARED_OWNS,
                    "write ownership is not declared",
                ));
            }
        }
        let candidates = types.get(&owner).ok_or_else(|| {
            invalid(
                ErrorCode::QUERY_PLAN_WRITE_UNTYPED_TARGET,
                "write target has no schema type",
            )
        })?;
        for type_id in candidates {
            let ancestors = self.ancestors(type_id);
            if !ancestors.contains(field.owner()) {
                return Err(invalid(
                    ErrorCode::QUERY_PLAN_WRONG_OWNS_OWNER,
                    "ownership does not belong to the bound owner type",
                ));
            }
        }
        Ok(())
    }
    /// The fetched thing is a present entity or relation; every listed role
    /// is declared by a relation type the thing can be.
    fn thing_document(
        &self,
        document: &ThingDocument,
        mandatory: &BTreeSet<BindingId>,
        optional: &BTreeSet<BindingId>,
        types: &BTreeMap<BindingId, BTreeSet<TypeId>>,
    ) -> Result<(), Diagnostic> {
        let candidates = types
            .get(&document.thing)
            .filter(|candidates| {
                mandatory.contains(&document.thing)
                    && !optional.contains(&document.thing)
                    && !candidates.is_empty()
                    && candidates.iter().all(|type_id| {
                        matches!(type_id.kind(), TypeKind::Entity | TypeKind::Relation)
                    })
            })
            .ok_or_else(|| {
                invalid(
                    ErrorCode::QUERY_PLAN_FETCH_UNTYPED_THING,
                    "a thing fetch requires a present entity or relation binding",
                )
            })?;
        for listed in &document.roles {
            let owner = TypeId::new(TypeKind::Relation, listed.declaring_relation().as_str())?;
            let relates = RelatesFactId::new(owner.clone(), listed.clone())?;
            if self.schema.fact(&SchemaFactId::Relates(relates)).is_none() {
                return Err(invalid(
                    ErrorCode::QUERY_PLAN_UNDECLARED_RELATES,
                    "fetched role is not declared",
                ));
            }
            let belongs = |id: &TypeId| self.ancestors(id).contains(&owner);
            if !candidates.iter().any(belongs) {
                return Err(invalid(
                    ErrorCode::QUERY_PLAN_WRONG_ROLE_OWNER,
                    "role does not belong to the relation type",
                ));
            }
        }
        Ok(())
    }

    /// The role is declared by a relation type the bound relation can be.
    fn relation_role(
        &self,
        relation: BindingId,
        role: &RoleId,
        types: &BTreeMap<BindingId, BTreeSet<TypeId>>,
    ) -> Result<(), Diagnostic> {
        let owner = TypeId::new(TypeKind::Relation, role.declaring_relation().as_str())?;
        let relates = RelatesFactId::new(owner.clone(), role.clone())?;
        match self.schema.fact(&SchemaFactId::Relates(relates)) {
            Some(SchemaFact::Relates(fact)) => require_unordered_write(fact.collection_mode())?,
            _ => {
                return Err(invalid(
                    ErrorCode::QUERY_PLAN_UNDECLARED_RELATES,
                    "write role is not declared",
                ));
            }
        }
        let relations = types.get(&relation).ok_or_else(|| {
            invalid(
                ErrorCode::QUERY_PLAN_WRITE_UNTYPED_TARGET,
                "relation has no schema type",
            )
        })?;
        if relations
            .iter()
            .any(|id| !self.ancestors(id).contains(&owner))
        {
            return Err(invalid(
                ErrorCode::QUERY_PLAN_WRONG_ROLE_OWNER,
                "role does not belong to the relation type",
            ));
        }
        Ok(())
    }

    fn role(
        &self,
        relation: BindingId,
        role: &RoleId,
        player: BindingId,
        types: &BTreeMap<BindingId, BTreeSet<TypeId>>,
    ) -> Result<(), Diagnostic> {
        self.relation_role(relation, role, types)?;
        let players = types.get(&player).ok_or_else(|| {
            invalid(
                ErrorCode::QUERY_PLAN_WRITE_UNTYPED_TARGET,
                "player has no schema type",
            )
        })?;
        let declares = |player: &TypeId| {
            self.ancestors(player).iter().any(|id| {
                PlaysFactId::new(id.clone(), role.clone())
                    .ok()
                    .is_some_and(|id| self.schema.fact(&SchemaFactId::Plays(id)).is_some())
            })
        };
        for player in players {
            // As TypeDB checks a write: an abstract type that does not
            // declare the role plays it when every concrete type under it
            // does, since those are what the variable may hold.
            let concrete: Vec<_> = self
                .candidates(player, true)
                .into_iter()
                .filter(|id| !self.is_abstract(id))
                .collect();
            let plays = declares(player) || (!concrete.is_empty() && concrete.iter().all(declares));
            if !plays {
                return Err(invalid(
                    ErrorCode::QUERY_PLAN_UNDECLARED_PLAYS,
                    "player type does not declare the written role",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PlanWire {
    bindings: Vec<QueryBindingWire>,
    format: String,
    functions: Vec<LocalFunctionWire>,
    inputs: Vec<InputColumnWire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    given_rows: Option<Vec<Vec<Option<PlanScalarWire>>>>,
    operation: Operation,
    managed_semantics: FingerprintWire,
    output: serde_json::Value,
    pipeline: Vec<serde_json::Value>,
    required_capabilities: CapabilitySet,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct OwnsWire {
    owner: TypeIdWire,
    attribute: String,
}
impl OwnsWire {
    fn rebuild(self) -> Result<OwnsFactId, Diagnostic> {
        OwnsFactId::new(self.owner.rebuild()?, AttributeId::new(self.attribute)?)
    }
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ThingWire {
    binding: u16,
    type_id: TypeIdWire,
    fields: Vec<(OwnsWire, QueryOperandWire)>,
    players: Vec<(RoleIdWire, u16)>,
}
impl ThingWire {
    fn rebuild(self, limits: crate::limits::CodecLimits) -> Result<InsertThing, Diagnostic> {
        Ok(InsertThing {
            binding: BindingId::new(self.binding)?,
            type_id: self.type_id.rebuild()?,
            fields: self
                .fields
                .into_iter()
                .map(|(field, value)| Ok((field.rebuild()?, value.rebuild_with_limits(limits)?)))
                .collect::<Result<_, Diagnostic>>()?,
            players: self
                .players
                .into_iter()
                .map(|(role, player)| Ok((role.rebuild()?, BindingId::new(player)?)))
                .collect::<Result<_, Diagnostic>>()?,
        })
    }
}
#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum SetWire {
    Field {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        owner: u16,
        field: OwnsWire,
        operand: QueryOperandWire,
    },
    Link {
        relation: u16,
        role: RoleIdWire,
        player: u16,
    },
}
impl SetWire {
    fn rebuild(self, limits: crate::limits::CodecLimits) -> Result<Set, Diagnostic> {
        Ok(match self {
            Self::Field {
                optional,
                owner,
                field,
                operand,
            } => Set::Field {
                optional,
                owner: BindingId::new(owner)?,
                field: field.rebuild()?,
                operand: operand.rebuild_with_limits(limits)?,
            },
            Self::Link {
                relation,
                role,
                player,
            } => Set::Link {
                relation: BindingId::new(relation)?,
                role: role.rebuild()?,
                player: BindingId::new(player)?,
            },
        })
    }
}
#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum DeleteWire {
    Thing {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        binding: u16,
    },
    Has {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        owner: u16,
        field: OwnsWire,
    },
    HasValue {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        owner: u16,
        field: OwnsWire,
        value: u16,
    },
    Links {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        relation: u16,
        role: RoleIdWire,
        player: u16,
    },
    Players {
        relation: u16,
        role: RoleIdWire,
    },
}
impl DeleteWire {
    fn rebuild(self) -> Result<DeleteItem, Diagnostic> {
        Ok(match self {
            Self::Thing { optional, binding } => DeleteItem::Thing {
                optional,
                binding: BindingId::new(binding)?,
            },
            Self::Has {
                optional,
                owner,
                field,
            } => DeleteItem::Has {
                optional,
                owner: BindingId::new(owner)?,
                field: field.rebuild()?,
            },
            Self::HasValue {
                optional,
                owner,
                field,
                value,
            } => DeleteItem::HasValue {
                optional,
                owner: BindingId::new(owner)?,
                field: field.rebuild()?,
                value: BindingId::new(value)?,
            },
            Self::Links {
                optional,
                relation,
                role,
                player,
            } => DeleteItem::Links {
                optional,
                relation: BindingId::new(relation)?,
                role: role.rebuild()?,
                player: BindingId::new(player)?,
            },
            Self::Players { relation, role } => DeleteItem::Players {
                relation: BindingId::new(relation)?,
                role: role.rebuild()?,
            },
        })
    }
}
#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum AttachWire {
    Has {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        owner: u16,
        field: OwnsWire,
        operand: QueryOperandWire,
    },
    Links {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        optional: bool,
        relation: u16,
        role: RoleIdWire,
        player: u16,
    },
}
impl AttachWire {
    fn rebuild(self, limits: crate::limits::CodecLimits) -> Result<AttachItem, Diagnostic> {
        Ok(match self {
            Self::Has {
                optional,
                owner,
                field,
                operand,
            } => AttachItem::Has {
                optional,
                owner: BindingId::new(owner)?,
                field: field.rebuild()?,
                operand: operand.rebuild_with_limits(limits)?,
            },
            Self::Links {
                optional,
                relation,
                role,
                player,
            } => AttachItem::Links {
                optional,
                relation: BindingId::new(relation)?,
                role: role.rebuild()?,
                player: BindingId::new(player)?,
            },
        })
    }
}
#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum WriteWire {
    Attach {
        items: Vec<AttachWire>,
    },
    Insert {
        things: Vec<ThingWire>,
    },
    Update {
        sets: Vec<SetWire>,
    },
    Delete {
        items: Vec<DeleteWire>,
    },
    Put {
        things: Vec<ThingWire>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        include_subtypes: bool,
    },
}
impl WriteWire {
    fn rebuild(self, limits: crate::limits::CodecLimits) -> Result<Stage, Diagnostic> {
        Ok(match self {
            Self::Attach { items } => Stage::Attach {
                items: items
                    .into_iter()
                    .map(|value| value.rebuild(limits))
                    .collect::<Result<_, _>>()?,
            },
            Self::Insert { things } => Stage::Insert {
                things: things
                    .into_iter()
                    .map(|value| value.rebuild(limits))
                    .collect::<Result<_, _>>()?,
            },
            Self::Put {
                things,
                include_subtypes,
            } => Stage::Put {
                include_subtypes,
                things: things
                    .into_iter()
                    .map(|value| value.rebuild(limits))
                    .collect::<Result<_, _>>()?,
            },
            Self::Update { sets } => Stage::Update {
                sets: sets
                    .into_iter()
                    .map(|value| value.rebuild(limits))
                    .collect::<Result<_, _>>()?,
            },
            Self::Delete { items } => Stage::Delete {
                items: items
                    .into_iter()
                    .map(DeleteWire::rebuild)
                    .collect::<Result<_, _>>()?,
            },
        })
    }
}
pub(crate) fn decode_let(
    value: serde_json::Value,
    limits: crate::limits::CodecLimits,
) -> Result<(BindingId, Expr), Diagnostic> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct LetWire {
        kind: String,
        binding: u16,
        expr: ExprWire,
    }
    let wire: LetWire = serde_json::from_value(value)
        .map_err(|_| invalid(ErrorCode::INVALID_CANONICAL_VALUE, "invalid let pattern"))?;
    debug_assert_eq!(wire.kind, "let");
    Ok((BindingId::new(wire.binding)?, wire.expr.rebuild(limits)?))
}

fn decode_stage(
    value: serde_json::Value,
    limits: crate::limits::CodecLimits,
) -> Result<Stage, Diagnostic> {
    if value.get("kind").and_then(serde_json::Value::as_str) == Some("match") {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct MatchWire {
            kind: String,
            patterns: Vec<serde_json::Value>,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct IidWire {
            kind: String,
            binding: u16,
            iid: String,
        }
        let wire: MatchWire = serde_json::from_value(value)
            .map_err(|_| invalid(ErrorCode::INVALID_CANONICAL_VALUE, "invalid match stage"))?;
        debug_assert_eq!(wire.kind, "match");
        return Ok(Stage::Match {
            patterns: wire
                .patterns
                .into_iter()
                .map(|value| {
                    if value.get("kind").and_then(serde_json::Value::as_str) == Some("let") {
                        let (binding, expr) = decode_let(value, limits)?;
                        Ok(Pattern::Let { binding, expr })
                    } else if value.get("kind").and_then(serde_json::Value::as_str) == Some("iid")
                        && value.get("iid").is_some_and(serde_json::Value::is_string)
                    {
                        let wire: IidWire = serde_json::from_value(value).map_err(|_| {
                            invalid(ErrorCode::INVALID_CANONICAL_VALUE, "invalid iid pattern")
                        })?;
                        debug_assert_eq!(wire.kind, "iid");
                        Ok(Pattern::Iid {
                            binding: BindingId::new(wire.binding)?,
                            iid: wire.iid,
                        })
                    } else {
                        Ok(Pattern::Read(rebuild_pattern(value, limits)?))
                    }
                })
                .collect::<Result<_, Diagnostic>>()?,
        });
    }

    if value.get("kind").and_then(serde_json::Value::as_str) == Some("collect") {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct CollectWire {
            kind: String,
            bindings: Vec<u16>,
        }
        let wire: CollectWire = serde_json::from_value(value).map_err(|_| collect_scope())?;
        debug_assert_eq!(wire.kind, "collect");
        return Ok(Stage::Collect {
            bindings: wire
                .bindings
                .into_iter()
                .map(BindingId::new)
                .collect::<Result<_, _>>()?,
        });
    }

    if value.get("kind").and_then(serde_json::Value::as_str) == Some("fetch") {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct ScalarWire {
            key: String,
            binding: u16,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct FetchWire {
            #[serde(default)]
            scalars: Vec<ScalarWire>,
            kind: String,
            roles: Vec<RoleIdWire>,
            thing: u16,
        }
        let wire: FetchWire = serde_json::from_value(value)
            .map_err(|_| invalid(ErrorCode::INVALID_CANONICAL_VALUE, "invalid fetch stage"))?;
        debug_assert_eq!(wire.kind, "fetch");
        let mut document = ThingDocument::new(
            BindingId::new(wire.thing)?,
            wire.roles
                .into_iter()
                .map(RoleIdWire::rebuild)
                .collect::<Result<_, Diagnostic>>()?,
        );
        document.scalars = wire
            .scalars
            .into_iter()
            .map(|scalar| {
                Ok(DocumentScalar {
                    key: QueryVariable::new(scalar.key)?,
                    binding: BindingId::new(scalar.binding)?,
                })
            })
            .collect::<Result<_, Diagnostic>>()?;
        return Ok(Stage::Fetch(document));
    }
    if matches!(
        value.get("kind").and_then(serde_json::Value::as_str),
        Some("insert" | "update" | "delete" | "put" | "attach")
    ) {
        serde_json::from_value::<WriteWire>(value)
            .map_err(|_| invalid(ErrorCode::INVALID_CANONICAL_VALUE, "invalid write stage"))?
            .rebuild(limits)
    } else {
        Ok(rebuild_read_stage(value)?.into())
    }
}

/// Decode exact canonical staged bytes using local schema authority.
pub fn decode_query_plan(bytes: &[u8], schema: &DeclaredSchema) -> Result<QueryPlan, Diagnostic> {
    decode_query_plan_with_limits(bytes, schema, QueryLimits::PLAN)
}

/// Decode under caller-selected codec and structural ceilings. The plan
/// carries its lints: a wire plan cannot say which things it crosses or
/// which window the library wrote, so every unconnected match and every
/// window is its author's.
pub fn decode_query_plan_with_limits(
    bytes: &[u8],
    schema: &DeclaredSchema,
    limits: QueryLimits,
) -> Result<QueryPlan, Diagnostic> {
    let mut plan = decode_unlinted(bytes, schema, limits)?;
    plan.set_lints(lint::plan_lints(&plan, schema, false, &BTreeSet::new())?);
    Ok(plan)
}

/// Decode a plan that takes its lints from where it was built.
pub(crate) fn decode_unlinted(
    bytes: &[u8],
    schema: &DeclaredSchema,
    limits: QueryLimits,
) -> Result<QueryPlan, Diagnostic> {
    let wire: PlanWire = from_canonical_json_with_limits(bytes, limits.codec)
        .map_err(|error| limits.annotate(error))?;
    if wire.format != QUERY_PLAN_FORMAT {
        return Err(invalid(
            ErrorCode::QUERY_PLAN_FORMAT_UNSUPPORTED,
            "staged decoding requires the exact staged discriminator",
        ));
    }
    let claims = wire.required_capabilities;
    let plan = QueryPlan::new_with_limits(
        PlanSpec {
            bindings: wire
                .bindings
                .into_iter()
                .map(QueryBindingWire::rebuild)
                .collect::<Result<_, _>>()?,
            given_rows: wire
                .given_rows
                .map(|rows| {
                    rows.into_iter()
                        .map(|row| {
                            row.into_iter()
                                .map(|value| {
                                    value.map(|value| value.rebuild(limits.codec)).transpose()
                                })
                                .collect::<Result<Vec<_>, _>>()
                                .map(InputRow::new)
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?,
            operation: wire.operation,
            inputs: wire
                .inputs
                .into_iter()
                .map(InputColumnWire::rebuild)
                .collect::<Result<_, _>>()?,
            pipeline: wire
                .pipeline
                .into_iter()
                .map(|stage| decode_stage(stage, limits.codec))
                .collect::<Result<_, _>>()?,
            output: rebuild_output(wire.output)?,
            managed_semantics: ManagedSemanticSchemaFingerprint::from_wire(
                wire.managed_semantics.rebuild()?,
            )?,

            functions: wire
                .functions
                .into_iter()
                .map(|function| function.rebuild_with_limits(limits.codec))
                .collect::<Result<_, _>>()?,
        },
        schema,
        limits,
    )?;
    if claims != plan.required_capabilities {
        return Err(invalid(
            ErrorCode::QUERY_PLAN_CAPABILITY_CLAIM_MISMATCH,
            "staged capabilities must be syntax-derived",
        ));
    }
    if plan.canonical_bytes()? != bytes {
        return Err(invalid(
            ErrorCode::QUERY_PLAN_WIRE_MISMATCH,
            "staged reconstruction changes canonical bytes",
        ));
    }
    Ok(plan)
}

fn collect_scope() -> Diagnostic {
    let code = ErrorCode::QUERY_PLAN_STEP_COLLECT_SCOPE;
    invalid(code, code.message())
}

// A nested fetch can read outer bindings but cannot introduce a binding
// for another column. A sibling list must never multiply or filter a row.
fn validate_collections(
    spec: &PlanSpec,
    patterns: &[Pattern],
    bindings: &[BindingId],
    carried: &BTreeSet<BindingId>,
) -> Result<(), Diagnostic> {
    let QueryOutput::Rows { columns } = &spec.output else {
        return Err(collect_scope());
    };
    if !matches!(
        spec.operation,
        Operation::Write {
            returns: WriteReturns::Rows
        }
    ) || bindings.is_empty()
        || bindings.len() != patterns.len()
    {
        return Err(collect_scope());
    }
    let mut seen = BTreeSet::new();
    for (pattern, binding) in patterns.iter().zip(bindings) {
        let Pattern::Read(QueryPattern::Try { patterns }) = pattern else {
            return Err(collect_scope());
        };
        if carried.contains(binding)
            || !columns.contains(binding)
            || !patterns
                .iter()
                .any(|pat| matches!(pat, QueryPattern::Isa { binding: id, .. } if id == binding))
        {
            return Err(collect_scope());
        }
        let mut used = BTreeSet::new();
        for child in patterns {
            collect_pattern_bindings(child, &mut used);
        }
        for local in used.difference(carried) {
            if !seen.insert(*local) || (local != binding && columns.contains(local)) {
                return Err(collect_scope());
            }
        }
    }
    Ok(())
}

fn validate_operation(spec: &PlanSpec) -> Result<(), Diagnostic> {
    if matches!(spec.operation, Operation::Rows)
        && matches!(spec.output, QueryOutput::Documents { .. })
    {
        return Err(invalid(
            ErrorCode::QUERY_PLAN_ROWS_DOCUMENT_OUTPUT,
            "row operations require row output; use a native fetch stage for documents",
        ));
    }
    if matches!(
        spec.pipeline.as_slice(),
        [.., Stage::Fetch(_), Stage::Delete { .. }]
    ) && !matches!(
        spec.operation,
        Operation::Write {
            returns: WriteReturns::Rows
        }
    ) {
        return Err(invalid(
            ErrorCode::QUERY_PLAN_FETCH_DELETE_OPERATION,
            "a deletion snapshot requires write returning rows",
        ));
    }
    let writes = spec.pipeline.iter().any(Stage::is_write);
    if writes != matches!(spec.operation, Operation::Write { .. }) {
        return Err(invalid(
            ErrorCode::QUERY_PLAN_OPERATION_WRITE_MISMATCH,
            "read operations require read stages; write requires a write stage",
        ));
    }
    if matches!(
        spec.operation,
        Operation::Write {
            returns: WriteReturns::Matched
        }
    ) && !matches!(&spec.output,QueryOutput::Rows{columns} if columns.is_empty())
    {
        return Err(invalid(
            ErrorCode::QUERY_PLAN_MATCHED_PROJECTION,
            "matched writes have no projected output",
        ));
    }
    Ok(())
}

fn read_uses_given(pattern: &QueryPattern) -> bool {
    match pattern {
        QueryPattern::Value { left, right, .. } => [left, right].iter().any(|operand| {
            matches!(
                operand,
                QueryOperand::Literal { .. } | QueryOperand::Input { .. }
            )
        }),
        QueryPattern::FunctionCall { .. } => true,
        QueryPattern::Or { branches } => branches.iter().flatten().any(read_uses_given),
        QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
            patterns.iter().any(read_uses_given)
        }
        _ => false,
    }
}
fn add_read_given_capability(
    pipeline: &[Stage],
    functions: &[LocalFunction],
    inputs: &[InputColumn],
    capabilities: &mut CapabilitySet,
) -> Result<(), Diagnostic> {
    if !inputs.is_empty() || pipeline.iter().any(|stage|matches!(stage,Stage::Match{patterns} if patterns.iter().any(|pattern|matches!(pattern,Pattern::Read(pattern) if read_uses_given(pattern))))) || functions.iter().any(|function|function.body().iter().any(read_uses_given)) {
        insert_capability(capabilities,"query.input.given-rows")?;
    }
    Ok(())
}

impl SchemaIndex<'_> {
    fn attribute_domain(&self, attribute: &AttributeId) -> Option<ValueTypeTag> {
        let type_id = TypeId::new(TypeKind::Attribute, attribute.label().as_str()).ok()?;
        self.ancestors(&type_id).iter().find_map(|id| {
            let attribute = AttributeId::new(id.label().as_str()).ok()?;
            match self
                .schema
                .fact(&SchemaFactId::Value(crate::schema::ValueFactId::new(
                    attribute,
                ))) {
                Some(SchemaFact::Value(fact)) => Some(fact.value_type()),
                _ => None,
            }
        })
    }
    fn scalar_domain(&self, types: &BTreeSet<TypeId>) -> Option<ValueTypeTag> {
        let mut domain = None;
        for type_id in types {
            if type_id.kind() != TypeKind::Attribute {
                return None;
            }
            let found = self.attribute_domain(&AttributeId::new(type_id.label().as_str()).ok()?)?;
            if domain.is_some_and(|domain| domain != found) {
                return None;
            }
            domain = Some(found);
        }
        domain
    }
    fn field_value(
        &self,
        field: &OwnsFactId,
        operand: &QueryOperand,
        bindings: &BTreeMap<BindingId, ValueTypeTag>,
        inputs: &[InputColumn],
    ) -> Result<(), Diagnostic> {
        let expected = self.attribute_domain(field.attribute()).ok_or_else(|| {
            invalid(
                ErrorCode::QUERY_PLAN_WRITE_VALUE_TYPE,
                "ownership has no unique scalar domain",
            )
        })?;
        let actual = operand_type(operand, bindings, inputs)?;
        if actual != expected {
            return Err(invalid(
                ErrorCode::QUERY_PLAN_WRITE_VALUE_TYPE,
                "write operand differs from the ownership scalar domain",
            ));
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn expression_type(
        &self,
        expr: &Expr,
        visible: &BTreeSet<BindingId>,
        types: &BTreeMap<BindingId, BTreeSet<TypeId>>,
        values: &BTreeMap<BindingId, ValueTypeTag>,
        spec: &PlanSpec,
        limits: QueryLimits,
        nodes: &mut usize,
    ) -> Result<ValueTypeTag, Diagnostic> {
        let mut scalars = BTreeMap::new();
        let mut things = BTreeSet::new();
        expr.visit_bindings(&mut |b| {
            if visible.contains(&b) {
                if let Some(domain) = values
                    .get(&b)
                    .copied()
                    .or_else(|| types.get(&b).and_then(|ts| self.scalar_domain(ts)))
                {
                    scalars.insert(b, domain);
                } else if types.get(&b).is_some_and(|ts| {
                    !ts.is_empty()
                        && ts
                            .iter()
                            .all(|t| matches!(t.kind(), TypeKind::Entity | TypeKind::Relation))
                }) {
                    things.insert(b);
                }
            }
        });
        expr.infer(&scalars, &spec.inputs, &things, limits, 1, nodes)
    }

    /// Infer each local expression with just the inputs visible in its arm.
    /// Nested negations introduce witnesses that the outer types omit.
    #[allow(clippy::too_many_arguments)]
    fn check_branch_lets(
        &self,
        patterns: &[QueryPattern],
        outer: &BTreeSet<BindingId>,
        outer_types: &BTreeMap<BindingId, BTreeSet<TypeId>>,
        domains: &mut BTreeMap<BindingId, ValueTypeTag>,
        locals: &BTreeSet<BindingId>,
        spec: &PlanSpec,
        limits: QueryLimits,
        nodes: &mut usize,
    ) -> Result<(), Diagnostic> {
        let mut visible = outer.clone();
        let mut types = outer_types.clone();
        for pattern in patterns {
            self.pattern_types(pattern, &mut types)?;
            match pattern {
                QueryPattern::Or { branches } => {
                    for branch in branches {
                        self.check_branch_lets(
                            branch, &visible, &types, domains, locals, spec, limits, nodes,
                        )?;
                    }
                    // Even a single surviving arm cannot introduce its
                    // assigned values into the enclosing conjunction.
                    let mut shared = BTreeSet::new();
                    collect_direct_positive_bindings(pattern, &mut shared);
                    visible.extend(shared.difference(locals).copied());
                }
                QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
                    self.check_branch_lets(
                        patterns, &visible, &types, domains, locals, spec, limits, nodes,
                    )?;
                }
                QueryPattern::Let { binding, expr } if locals.contains(binding) => {
                    if visible.contains(binding) || domains.contains_key(binding) {
                        return Err(invalid(
                            ErrorCode::QUERY_PLAN_LET_BINDING_NOT_FRESH,
                            "an assignment requires a fresh binding",
                        ));
                    }
                    let domain =
                        self.expression_type(expr, &visible, &types, domains, spec, limits, nodes)?;
                    domains.insert(*binding, domain);
                    visible.insert(*binding);
                }
                _ => {
                    let mut produced = BTreeSet::new();
                    collect_direct_positive_bindings(pattern, &mut produced);
                    if !locals.is_disjoint(&produced) {
                        return Err(invalid(
                            ErrorCode::QUERY_PLAN_LET_BINDING_NOT_FRESH,
                            "a local expression needs its own binding",
                        ));
                    }
                    let mut used = BTreeSet::new();
                    collect_pattern_bindings(pattern, &mut used);
                    if used.intersection(locals).any(|b| !visible.contains(b)) {
                        return Err(invalid(
                            ErrorCode::QUERY_PLAN_EXPRESSION_BINDING,
                            "a local expression is visible only after its assignment in the same branch",
                        ));
                    }
                    visible.extend(produced);
                }
            }
        }
        Ok(())
    }

    /// A try establishes its assignments in order. Only the body's scalar
    /// domains escape, so a later stage can reduce or sort its optional result.
    #[allow(clippy::too_many_arguments)]
    fn optional_assignments(
        &self,
        patterns: &[QueryPattern],
        mut visible: BTreeSet<BindingId>,
        types: &BTreeMap<BindingId, BTreeSet<TypeId>>,
        values: &mut BTreeMap<BindingId, ValueTypeTag>,
        spec: &PlanSpec,
        limits: QueryLimits,
        nodes: &mut usize,
        assigned: &mut BTreeSet<BindingId>,
    ) -> Result<(), Diagnostic> {
        for pattern in patterns {
            if let QueryPattern::Try { patterns } = pattern {
                self.optional_assignments(
                    patterns,
                    visible.clone(),
                    types,
                    values,
                    spec,
                    limits,
                    nodes,
                    assigned,
                )?;
                continue;
            }
            let output = match pattern {
                QueryPattern::Let { binding, expr } => {
                    let domain =
                        self.expression_type(expr, &visible, types, values, spec, limits, nodes)?;
                    values.insert(*binding, domain);
                    Some(*binding)
                }
                QueryPattern::FunctionCall {
                    assigned: binding,
                    arguments,
                    function,
                } => {
                    if arguments.iter().any(|arg| matches!(arg, QueryOperand::Binding { binding } if !visible.contains(binding))) {
                        return Err(invalid(ErrorCode::QUERY_PLAN_EXPRESSION_BINDING, "function argument must be bound before its call"));
                    }
                    let domain = self
                        .function_domain(function, &spec.functions, arguments.len())?
                        .ok_or_else(|| {
                            invalid(
                                ErrorCode::FUNCTION_RETURN_SHAPE_UNSUPPORTED,
                                "optional calls require a scalar result",
                            )
                        })?;
                    values.insert(*binding, domain);
                    Some(*binding)
                }
                _ => None,
            };
            let mut produced = BTreeSet::new();
            collect_direct_positive_bindings(pattern, &mut produced);
            if !produced.is_disjoint(assigned) || output.is_some_and(|b| visible.contains(&b)) {
                return Err(invalid(
                    ErrorCode::QUERY_PLAN_LET_BINDING_NOT_FRESH,
                    "an assignment requires a fresh binding",
                ));
            }
            assigned.extend(output);
            visible.extend(produced);
        }
        Ok(())
    }

    fn function_domain(
        &self,
        function: &crate::id::FunctionId,
        functions: &[LocalFunction],
        arity: usize,
    ) -> Result<Option<ValueTypeTag>, Diagnostic> {
        use crate::schema::{FunctionReturnMode, TypeReference};
        let check_arity = |expected| {
            if arity == expected {
                Ok(())
            } else {
                Err(invalid(
                    ErrorCode::FUNCTION_ARGUMENT_ARITY,
                    ErrorCode::FUNCTION_ARGUMENT_ARITY.message(),
                ))
            }
        };
        let domain = if let Some(local) = functions.iter().find(|local| local.name() == function) {
            check_arity(local.parameters().len())?;
            Some(local.returns().value_type())
        } else if let Some(SchemaFact::Function(function)) =
            self.schema.fact(&SchemaFactId::Function(function.clone()))
        {
            check_arity(function.signature().parameters().len())?;
            match function.signature().returns() {
                FunctionReturnMode::Scalar(element) if !element.optional() => {
                    match element.type_ref() {
                        TypeReference::Value(domain) => Some(*domain),
                        TypeReference::Schema(label) => {
                            self.attribute_domain(&AttributeId::new(label.as_str())?)
                        }
                    }
                }
                _ => None,
            }
        } else {
            return Err(invalid(
                ErrorCode::QUERY_PLAN_UNKNOWN_FUNCTION,
                "expression references an undeclared function",
            ));
        };
        Ok(domain)
    }

    /// Each binding `pattern` declares, at any depth outside a negation,
    /// with the category the declaration gives it: the schema kind of its
    /// stated type, or, where it states none, its position (a role player,
    /// a relation or an owner is an entity or relation). A call to a schema
    /// function that returns a schema type also states that type, which
    /// `pattern_types` does not record.
    fn declarations(
        &self,
        pattern: &QueryPattern,
        functions: &[LocalFunction],
        declarations: &mut Vec<(BindingId, Category, Option<TypeId>)>,
    ) {
        match pattern {
            QueryPattern::Isa {
                binding, type_id, ..
            } => declarations.push((*binding, Category::of(type_id.kind()), None)),
            QueryPattern::Has {
                owner, attribute, ..
            }
            | QueryPattern::HasType {
                owner, attribute, ..
            } => declarations.extend([
                (*owner, Category::Object, None),
                (*attribute, Category::Attribute, None),
            ]),
            QueryPattern::Links {
                relation, players, ..
            } => {
                declarations.push((*relation, Category::Object, None));
                declarations.extend(
                    players
                        .iter()
                        .map(|player| (player.player(), Category::Object, None)),
                );
            }
            QueryPattern::Reachable { source, target, .. } => declarations.extend([
                (*source, Category::Object, None),
                (*target, Category::Object, None),
            ]),
            QueryPattern::Let { binding, .. } => {
                declarations.push((*binding, Category::Value, None));
            }
            QueryPattern::FunctionCall {
                assigned, function, ..
            } => {
                let returned = self.function_return(function, functions);
                let category = returned
                    .as_ref()
                    .map_or(Category::Value, |id| Category::of(id.kind()));
                declarations.push((*assigned, category, returned));
            }
            QueryPattern::Or { branches } => {
                for pattern in branches.iter().flatten() {
                    self.declarations(pattern, functions, declarations);
                }
            }
            QueryPattern::Try { patterns } => {
                for pattern in patterns {
                    self.declarations(pattern, functions, declarations);
                }
            }
            QueryPattern::Not { .. } | QueryPattern::Iid { .. } | QueryPattern::Value { .. } => {}
        }
    }

    /// The schema type a call returns: `None` for a local function and for
    /// a schema function that returns a value type, whose result is a value.
    fn function_return(
        &self,
        function: &crate::id::FunctionId,
        functions: &[LocalFunction],
    ) -> Option<TypeId> {
        use crate::schema::{FunctionReturnMode, TypeReference};
        if functions.iter().any(|local| local.name() == function) {
            return None;
        }
        let Some(SchemaFact::Function(function)) =
            self.schema.fact(&SchemaFactId::Function(function.clone()))
        else {
            return None;
        };
        let FunctionReturnMode::Scalar(element) = function.signature().returns() else {
            return None;
        };
        let TypeReference::Schema(label) = element.type_ref() else {
            return None;
        };
        [TypeKind::Entity, TypeKind::Relation, TypeKind::Attribute]
            .into_iter()
            .filter_map(|kind| TypeId::new(kind, label.as_str()).ok())
            .find(|id| self.schema.fact(&SchemaFactId::Type(id.clone())).is_some())
    }

    fn function_values(
        &self,
        patterns: &[QueryPattern],
        functions: &[LocalFunction],
        mandatory: &BTreeSet<BindingId>,
        values: &mut BTreeMap<BindingId, ValueTypeTag>,
    ) -> Result<(), Diagnostic> {
        for pattern in patterns {
            match pattern {
                QueryPattern::FunctionCall {
                    assigned,
                    function,
                    arguments,
                } if mandatory.contains(assigned) => {
                    let domain = self.function_domain(function, functions, arguments.len())?;
                    if let Some(domain) = domain
                        && values
                            .insert(*assigned, domain)
                            .is_some_and(|previous| previous != domain)
                    {
                        return Err(invalid(
                            ErrorCode::QUERY_PLAN_EXPRESSION_BINDING,
                            "function binding has inconsistent scalar domains",
                        ));
                    }
                }
                QueryPattern::Or { branches } => {
                    for branch in branches {
                        self.function_values(branch, functions, mandatory, values)?;
                    }
                }
                QueryPattern::Try { patterns } => {
                    self.function_values(patterns, functions, mandatory, values)?
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// The bindings `pattern` binds at any depth; inside a negation only when
/// `negations` is set.
fn collect_produced_bindings(
    pattern: &QueryPattern,
    negations: bool,
    bindings: &mut BTreeSet<BindingId>,
) {
    match pattern {
        QueryPattern::Or { branches } => {
            for branch in branches {
                for pattern in branch {
                    collect_produced_bindings(pattern, negations, bindings);
                }
            }
        }
        QueryPattern::Not { .. } if !negations => {}
        QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
            for pattern in patterns {
                collect_produced_bindings(pattern, negations, bindings);
            }
        }
        _ => collect_direct_positive_bindings(pattern, bindings),
    }
}

/// Whether `pattern` assigns one of `bound` by a call or a `let`, at any
/// depth.
fn assigns_any(pattern: &QueryPattern, bound: &BTreeSet<BindingId>) -> bool {
    match pattern {
        QueryPattern::Let { binding, .. }
        | QueryPattern::FunctionCall {
            assigned: binding, ..
        } => bound.contains(binding),
        QueryPattern::Or { branches } => branches
            .iter()
            .flatten()
            .any(|pattern| assigns_any(pattern, bound)),
        QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
            patterns.iter().any(|pattern| assigns_any(pattern, bound))
        }
        _ => false,
    }
}

impl AsRef<[QueryPlan]> for QueryPlan {
    fn as_ref(&self) -> &[QueryPlan] {
        std::slice::from_ref(self)
    }
}

fn contains_nested_iid(pattern: &QueryPattern) -> bool {
    match pattern {
        QueryPattern::Iid { .. } => true,
        QueryPattern::Or { branches } => branches.iter().flatten().any(contains_nested_iid),
        QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
            patterns.iter().any(contains_nested_iid)
        }
        _ => false,
    }
}

fn validate_nested_iids(
    patterns: &[QueryPattern],
    outer_types: &BTreeMap<BindingId, BTreeSet<TypeId>>,
    outer_bound: &BTreeSet<BindingId>,
    index: &SchemaIndex<'_>,
    inputs: &[InputColumn],
    rows: Option<&[InputRow]>,
    checked_inputs: &mut BTreeSet<InputColumnId>,
) -> Result<(), Diagnostic> {
    let mut types = outer_types.clone();
    let mut bound = outer_bound.clone();
    for pattern in patterns {
        index.pattern_types(pattern, &mut types)?;
        collect_direct_positive_bindings(pattern, &mut bound);
    }
    for pattern in patterns {
        match pattern {
            QueryPattern::Iid { binding, iid } => {
                let domain = match iid {
                    QueryOperand::Literal { value } => Some(value.value_type()),
                    QueryOperand::Input { column } => inputs
                        .get(usize::from(column.get()))
                        .map(InputColumn::value_type),
                    QueryOperand::Binding { binding } if bound.contains(binding) => types
                        .get(binding)
                        .and_then(|types| index.scalar_domain(types)),
                    QueryOperand::Binding { .. } => None,
                };
                if domain != Some(ValueTypeTag::String) {
                    return Err(invalid(
                        ErrorCode::QUERY_PLAN_IID_OPERAND_TYPE,
                        "IID comparisons require a present string operand",
                    ));
                }
                if let QueryOperand::Input { column } = iid
                    && checked_inputs.insert(*column)
                {
                    for row in rows.unwrap_or_default() {
                        if let Some(value) = &row.values()[usize::from(column.get())]
                            && !matches!(value, crate::value::CanonicalValue::String(iid) if crate::id::is_canonical_thing_iid(iid.as_str()))
                        {
                            return Err(invalid(
                                ErrorCode::QUERY_PLAN_INVALID_IID,
                                "IID inputs require canonical TypeDB thing IIDs",
                            ));
                        }
                    }
                }
                if !bound.contains(binding)
                    || !types.get(binding).is_some_and(|types| {
                        !types.is_empty()
                            && types.iter().all(|ty| {
                                matches!(ty.kind(), TypeKind::Entity | TypeKind::Relation)
                            })
                    })
                {
                    return Err(invalid(
                        ErrorCode::QUERY_PLAN_IID_UNTYPED_THING,
                        "IID patterns require a positively typed thing in their lexical scope",
                    ));
                }
            }
            QueryPattern::Or { branches } => {
                for branch in branches {
                    validate_nested_iids(
                        branch,
                        &types,
                        &bound,
                        index,
                        inputs,
                        rows,
                        checked_inputs,
                    )?;
                }
            }
            QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
                validate_nested_iids(
                    patterns,
                    &types,
                    &bound,
                    index,
                    inputs,
                    rows,
                    checked_inputs,
                )?
            }
            _ => {}
        }
    }
    Ok(())
}
