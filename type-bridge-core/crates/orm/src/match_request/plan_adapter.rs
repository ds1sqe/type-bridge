//! Native plan construction for the released typed-read algebra.

use std::collections::{BTreeMap, BTreeSet};
use type_bridge_contract::error_code::ErrorCode;

use super::descriptor_plan::{
    MatchRequestAdapterAuthority, constructible_closure, descriptor_role_id, descriptor_type,
    registered_attribute,
};
use super::{
    BoundFieldId, ComparisonOp, MatchExpr, MatchFunctionArgument, MatchFunctionCall, MatchMode,
    MatchScalarOperand, ValidatedMatchRequest,
};
use crate::_registry::DescriptorRegistry;
use crate::AttributeValue;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::id::{AttributeId, TypeId};
use type_bridge_contract::migration_assertion::{BindingId, ValueComparator};
use type_bridge_contract::query_plan::{
    ArithOp, Builtin, Expr, Operation, PlanBuilder, PlanSpec, QueryPlan, Site, Stage,
};
use type_bridge_contract::query_plan::{QueryOperand, QueryOutput, QueryPattern};
use type_bridge_contract::value::{CanonicalString, CanonicalValue};

/// One typed read's plan stack under construction. Every plan is built by
/// one [`PlanBuilder`]: the plans of a stack extend one shared leading
/// match, each from its own copy of the recording.
struct Draft<'a> {
    registry: &'a DescriptorRegistry,
    request: &'a ValidatedMatchRequest,
    authority: &'a MatchRequestAdapterAuthority,
    plan: PlanBuilder,
    iids: BTreeMap<super::BindingId, BindingId>,
}

impl<'a> Draft<'a> {
    fn new(
        registry: &'a DescriptorRegistry,
        request: &'a ValidatedMatchRequest,
        authority: &'a MatchRequestAdapterAuthority,
    ) -> Result<Self, Diagnostic> {
        let mut limits = request.limits();
        limits.structural.selected_slots = limits.structural.bindings;
        let mut draft = Self {
            registry,
            request,
            authority,
            plan: PlanBuilder::with_limits(limits),
            iids: BTreeMap::new(),
        };
        for binding in &request.request().plan.bindings {
            let type_id = descriptor_type(binding.descriptor.as_str(), binding.thing_kind)?;
            let id = if binding.match_mode == MatchMode::Subtypes {
                draft.plan.subtypes(type_id)
            } else {
                draft.plan.exact(type_id)
            };
            if id.get() != binding.id.get() {
                return Err(Diagnostic::new(
                    ErrorCode::QUERY_PLAN_ADAPTER_BINDING,
                    "match bindings are not dense",
                ));
            }
        }
        for pair in &request.request().plan.allowed_cross_joins {
            draft.plan.cross(
                BindingId::new(pair.left.get())?,
                BindingId::new(pair.right.get())?,
            );
        }
        if let Some(predicate) = &request.request().plan.predicate {
            draft.bind_predicate_iids(predicate)?;
            draft.expression(predicate)?;
        }
        Ok(draft)
    }

    /// A request value as a literal; the builder transports it as a
    /// parameter.
    fn value(&self, value: &AttributeValue) -> Result<QueryOperand, Diagnostic> {
        let value = super::result_validation::canonicalize_provider_attribute_value(value.clone())
            .map_err(|_| {
                Diagnostic::new(
                    ErrorCode::QUERY_PLAN_ADAPTER_LITERAL,
                    "validated literal cannot be canonicalized",
                )
            })?;
        let canonical = match &value {
            AttributeValue::String(value) => {
                CanonicalString::new_with_limits(value, self.request.limits().codec)
                    .map(CanonicalValue::String)?
            }
            AttributeValue::Duration(value) => super::result_validation::native_duration(value)
                .map(CanonicalValue::Duration)
                .ok_or_else(|| {
                    Diagnostic::new(
                        ErrorCode::QUERY_PLAN_ADAPTER_LITERAL,
                        "validated duration exceeds the native scalar domain",
                    )
                })?,
            _ => crate::runtime_projection::canonical_attribute_value(&value).map_err(|_| {
                Diagnostic::new(
                    ErrorCode::QUERY_PLAN_ADAPTER_LITERAL,
                    "validated literal is outside its canonical scalar domain",
                )
            })?,
        };
        Ok(QueryOperand::Literal { value: canonical })
    }

    fn field(&mut self, field: &BoundFieldId) -> Result<BindingId, Diagnostic> {
        let attribute = registered_attribute(self.registry, &field.field)?;
        Ok(self.plan.field(
            BindingId::new(field.binding.get())?,
            AttributeId::new(attribute.attr_name)?,
        ))
    }

    // Match requests introduce all their things at the root. An IID can
    // serve multiple arms, a negation and the final ordering, so assign
    // each once before opening any nested scope.
    fn bind_predicate_iids(&mut self, predicate: &MatchExpr) -> Result<(), Diagnostic> {
        match predicate {
            MatchExpr::BindingIid { binding, .. } => {
                self.iid(*binding)?;
            }
            MatchExpr::And { expressions } | MatchExpr::Or { expressions } => {
                for child in expressions {
                    self.bind_predicate_iids(child)?;
                }
            }
            MatchExpr::Not { expression } => self.bind_predicate_iids(expression)?,
            _ => {}
        }
        Ok(())
    }

    fn iid(&mut self, binding: super::BindingId) -> Result<BindingId, Diagnostic> {
        if let Some(id) = self.iids.get(&binding) {
            return Ok(*id);
        }
        let thing = BindingId::new(binding.get())?;
        let id = self
            .plan
            .let_value(Site::new(thing, "iid"), Expr::Iid { binding: thing });
        self.iids.insert(binding, id);
        Ok(id)
    }

    fn scalar(&mut self, value: &MatchScalarOperand) -> Result<QueryOperand, Diagnostic> {
        Ok(match value {
            MatchScalarOperand::Field { field } => QueryOperand::Binding {
                binding: self.field(field)?,
            },
            MatchScalarOperand::Value { value } => QueryOperand::Literal {
                value: value.clone(),
            },
            MatchScalarOperand::Function { call } => QueryOperand::Binding {
                binding: self.call(call)?,
            },
        })
    }

    fn call(&mut self, call: &MatchFunctionCall) -> Result<BindingId, Diagnostic> {
        if self.registry.projected_function(&call.function).is_none() {
            return Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_ADAPTER_FUNCTION,
                "schema function is absent from the registry authority",
            ));
        }
        let mut arguments = Vec::with_capacity(call.arguments.len());
        for argument in &call.arguments {
            arguments.push(match argument {
                MatchFunctionArgument::Binding { binding } => QueryOperand::Binding {
                    binding: BindingId::new(binding.get())?,
                },
                MatchFunctionArgument::Value { value } => QueryOperand::Literal {
                    value: value.clone(),
                },
                MatchFunctionArgument::Call { call } => QueryOperand::Binding {
                    binding: self.call(call)?,
                },
            });
        }
        Ok(self.plan.function_call(call.function.clone(), arguments))
    }

    fn expression(&mut self, expression: &MatchExpr) -> Result<(), Diagnostic> {
        match expression {
            MatchExpr::FieldValue {
                field,
                operator,
                value,
            } => {
                let binding = self.field(field)?;
                let right = self.value(value)?;
                self.plan.compare(
                    QueryOperand::Binding { binding },
                    comparator(*operator),
                    right,
                );
            }
            MatchExpr::FieldComparison {
                left,
                operator,
                right,
            } => {
                let left = self.field(left)?;
                let right = self.field(right)?;
                self.plan.compare(
                    QueryOperand::Binding { binding: left },
                    comparator(*operator),
                    QueryOperand::Binding { binding: right },
                );
            }
            MatchExpr::ScalarComparison {
                left,
                operator,
                right,
            } => {
                let left = self.scalar(left)?;
                let right = self.scalar(right)?;
                self.plan.compare(left, comparator(*operator), right);
            }
            MatchExpr::FieldPresence { field, present } => {
                if !*present {
                    self.plan.not();
                }
                self.field(field)?;
                if !*present {
                    self.plan.end();
                }
            }
            MatchExpr::BindingIid { binding, iid } => {
                let binding = self.iid(*binding)?;
                let right = QueryOperand::Literal {
                    value: CanonicalValue::String(CanonicalString::new(iid)?),
                };
                self.plan.compare(
                    QueryOperand::Binding { binding },
                    ValueComparator::Equal,
                    right,
                );
            }
            MatchExpr::RoleEdge {
                relation,
                role,
                player,
                ..
            } => {
                let binding = &self.request.request().plan.bindings[usize::from(relation.get())];
                let declared = descriptor_type(binding.descriptor.as_str(), binding.thing_kind)?;
                let concrete = constructible_closure(
                    self.authority.context().resolved_schema(),
                    &declared,
                    binding.match_mode == MatchMode::Subtypes,
                )?;
                let relation = BindingId::new(relation.get())?;
                let role = descriptor_role_id(role.owner.as_str(), &role.name)?;
                let player = BindingId::new(player.get())?;
                if concrete.is_empty() {
                    // Nothing matches; the edge still relates the two, as
                    // typed validation counts it.
                    self.plan.not().isa(relation, declared, true).end();
                    self.plan.cross(relation, player);
                } else {
                    let branches = concrete.len() > 1;
                    if branches {
                        self.plan.or();
                    }
                    for (index, relation_id) in concrete.into_iter().enumerate() {
                        if index > 0 {
                            self.plan.or_branch();
                        }
                        self.plan
                            .links_as(relation, relation_id, role.clone(), player);
                    }
                    if branches {
                        self.plan.end();
                    }
                }
            }
            MatchExpr::Reachable {
                relation,
                role_from,
                role_to,
                source,
                target,
                min_depth,
                max_depth,
            } => {
                self.plan.reachable(
                    BindingId::new(source.get())?,
                    BindingId::new(target.get())?,
                    descriptor_type(relation.as_str(), super::ThingKind::Relation)?,
                    descriptor_role_id(role_from.owner.as_str(), &role_from.name)?,
                    descriptor_role_id(role_to.owner.as_str(), &role_to.name)?,
                    *min_depth..=*max_depth,
                );
            }
            MatchExpr::And { expressions } => {
                for child in expressions {
                    self.expression(child)?;
                }
            }
            MatchExpr::Or { expressions } => {
                self.plan.or();
                for (index, child) in expressions.iter().enumerate() {
                    if index > 0 {
                        self.plan.or_branch();
                    }
                    self.expression(child)?;
                }
                self.plan.end();
            }
            MatchExpr::Not { expression } => {
                self.plan.not();
                self.expression(expression)?;
                self.plan.end();
            }
        }
        Ok(())
    }

    /// Build one plan of the stack: `extend` adds its own patterns and
    /// stages to a copy of the shared recording and returns its columns.
    fn plan_of(
        &mut self,
        extend: impl FnOnce(&mut Self) -> Result<Vec<BindingId>, Diagnostic>,
    ) -> Result<QueryPlan, Diagnostic> {
        let shared = (self.plan.clone(), self.iids.clone());
        let built = extend(self).and_then(|columns| {
            self.plan.returning(columns).build(
                self.authority.declared(),
                self.authority
                    .context()
                    .managed_state()
                    .managed_semantic_schema()
                    .clone(),
            )
        });
        (self.plan, self.iids) = shared;
        built
    }
}

fn comparator(operator: ComparisonOp) -> ValueComparator {
    match operator {
        ComparisonOp::Equal => ValueComparator::Equal,
        ComparisonOp::NotEqual => ValueComparator::NotEqual,
        ComparisonOp::LessThan => ValueComparator::Less,
        ComparisonOp::LessThanOrEqual => ValueComparator::LessOrEqual,
        ComparisonOp::GreaterThan => ValueComparator::Greater,
        ComparisonOp::GreaterThanOrEqual => ValueComparator::GreaterOrEqual,
        ComparisonOp::Contains => ValueComparator::Contains,
        ComparisonOp::StartsWith => ValueComparator::StartsWith,
        ComparisonOp::EndsWith => ValueComparator::EndsWith,
        ComparisonOp::Regex => ValueComparator::Like,
    }
}

pub(crate) struct AdaptedMatchRequest {
    pub(crate) plans: Vec<QueryPlan>,
    pub(crate) layout: Layout,
    pub(crate) hydration: type_bridge_contract::query_plan::HydrationProjection,
    pub(crate) predicate: Option<type_bridge_contract::query_plan::ModelPredicate>,
}

pub(crate) struct PreparedHydration {
    pub(super) entries: Vec<type_bridge_contract::query_remote::StagedPlan>,
    pub(super) authority: MatchRequestAdapterAuthority,
}

impl PreparedHydration {
    pub(crate) fn program(&self) -> crate::execution_program::ExecutionProgram<'_> {
        crate::execution_program::ExecutionProgram::Staged {
            entries: &self.entries,
            schema: self.authority.declared(),
        }
    }
}

impl AdaptedMatchRequest {
    pub(crate) fn hydration_partitions(&self) -> usize {
        match &self.layout {
            Layout::WitnessReduction { inner, .. } => inner.hydration_partitions(),
            Layout::Fetch {
                mapping: Some(_),
                hydration,
                ..
            } => hydration.len(),
            _ => 0,
        }
    }

    pub(crate) fn prepare_hydration(
        &self,
        registry: &DescriptorRegistry,
        provider_bytes: u64,
    ) -> Result<Option<PreparedHydration>, Diagnostic> {
        if self.hydration_partitions() == 0 {
            return Ok(None);
        }
        let authority = MatchRequestAdapterAuthority::from_registry(registry)?;
        let entries = self.staged_entries(authority.declared(), provider_bytes, true)?;
        type_bridge_contract::query_remote::validate_staged_result_refs(
            &entries,
            authority.declared(),
        )?;
        Ok(Some(PreparedHydration { entries, authority }))
    }

    /// Build a proxy stack against the peer's advertised hydration capability.
    pub(crate) fn staged_entries(
        &self,
        schema: &type_bridge_contract::schema::DeclaredSchema,
        provider_bytes: u64,
        hydration_supported: bool,
    ) -> Result<Vec<type_bridge_contract::query_remote::StagedPlan>, Diagnostic> {
        let layout = match &self.layout {
            Layout::WitnessReduction { inner, .. } => {
                return inner.staged_entries(schema, provider_bytes, hydration_supported);
            }
            layout => layout,
        };
        let partitions = match layout {
            Layout::Fetch {
                mapping: Some(mapping),
                hydration,
                ..
            } if hydration_supported => Some((*mapping, hydration.as_slice())),
            _ => None,
        };
        staged_fetch_entries(&self.plans, partitions, schema, provider_bytes)
    }
}

pub(crate) type HydrationPartition = (usize, BindingId, Vec<TypeId>);

pub(crate) fn staged_fetch_entries(
    plans: &[QueryPlan],
    partitions: Option<(usize, &[HydrationPartition])>,
    schema: &type_bridge_contract::schema::DeclaredSchema,
    provider_bytes: u64,
) -> Result<Vec<type_bridge_contract::query_remote::StagedPlan>, Diagnostic> {
    let sources: Vec<HydrationSource> = partitions
        .into_iter()
        .flat_map(|(mapping, hydration)| {
            hydration.iter().map(move |(index, binding, concrete)| {
                (*index, *binding, concrete.clone(), mapping)
            })
        })
        .collect();
    staged_hydration_entries(plans, &sources, schema, provider_bytes)
}

/// A hydration partition and the plan whose selected column it reads:
/// (partition plan, binding, concrete types, source plan).
pub(crate) type HydrationSource = (usize, BindingId, Vec<TypeId>, usize);

/// Stage `plans`, each partition of `sources` as a literal-IID hydration of
/// its binding's column in its source plan.
pub(crate) fn staged_hydration_entries(
    plans: &[QueryPlan],
    sources: &[HydrationSource],
    schema: &type_bridge_contract::schema::DeclaredSchema,
    provider_bytes: u64,
) -> Result<Vec<type_bridge_contract::query_remote::StagedPlan>, Diagnostic> {
    use type_bridge_contract::query_remote::{StagedHydration, StagedPlan};
    plans
        .iter()
        .enumerate()
        .map(|(index, plan)| {
            if let Some((_, binding, concrete, source)) =
                sources.iter().find(|(partition, ..)| *partition == index)
            {
                let mapping = *source;
                let QueryOutput::Rows { columns } = plans[mapping].output() else {
                    return Err(Diagnostic::new(
                        ErrorCode::QUERY_STAGE_HYDRATION_SOURCE,
                        "hydration mapping requires selected columns",
                    ));
                };
                let source_column = columns
                    .iter()
                    .position(|column| column == binding)
                    .and_then(|position| u16::try_from(position).ok())
                    .ok_or_else(|| {
                        Diagnostic::new(
                            ErrorCode::QUERY_STAGE_HYDRATION_COLUMN,
                            "mapping omits the document root",
                        )
                    })?;
                let Some(Stage::Fetch(document)) = plan.pipeline().last() else {
                    return Err(Diagnostic::new(
                        ErrorCode::QUERY_STAGE_HYDRATION_TEMPLATE,
                        "partition requires a terminal fetch",
                    ));
                };
                let mut types = concrete
                    .iter()
                    .map(|type_id| QueryPattern::Isa {
                        binding: *binding,
                        type_id: type_id.clone(),
                        include_subtypes: false,
                    })
                    .collect::<Vec<_>>();
                let pattern = if types.len() == 1 {
                    types.pop().expect("one type")
                } else {
                    QueryPattern::Or {
                        branches: types.into_iter().map(|pattern| vec![pattern]).collect(),
                    }
                };
                let fetch = QueryPlan::new_with_limits(
                    PlanSpec {
                        bindings: plan.bindings().to_vec(),
                        inputs: vec![],
                        given_rows: None,
                        operation: Operation::Rows,
                        output: QueryOutput::Rows { columns: vec![] },
                        functions: vec![],
                        managed_semantics: plan.managed_semantics().clone(),
                        pipeline: vec![
                            Stage::Match {
                                patterns: vec![pattern.into()],
                            },
                            Stage::Fetch(document.clone()),
                        ],
                    },
                    schema,
                    plan.limits(),
                )?;
                return StagedPlan::new_with_hydration(
                    &fetch,
                    StagedHydration {
                        source_plan: u32::try_from(mapping).map_err(|_| {
                            Diagnostic::new(
                                ErrorCode::QUERY_STAGE_HYDRATION_SOURCE,
                                "mapping index exceeds the staged range",
                            )
                        })?,
                        source_column,
                        provider_bytes: Some(provider_bytes),
                    },
                    schema,
                );
            }
            StagedPlan::new(plan, plan.given_rows().unwrap_or_default().to_vec(), schema)
        })
        .collect()
}

pub(crate) const LONG_SUM_BASE: i64 = 1_i64 << 32;
pub(crate) const LONG_SUM_MAX_INPUTS: u64 = 1_u64 << 31;

#[derive(Clone, Copy)]
pub(crate) struct ReductionInput {
    pub(crate) plan: usize,
    pub(crate) value: usize,
    pub(crate) count: usize,
    pub(crate) optional: bool,
    pub(crate) sum_high: Option<usize>,
}

pub(crate) enum Layout {
    Count {
        root: super::BindingId,
        answer: usize,
    },
    Exists {
        root: super::BindingId,
        answer: usize,
    },
    WitnessReduction {
        inner: Box<AdaptedMatchRequest>,
        request: Box<ValidatedMatchRequest>,
    },
    Reduction {
        root: BindingId,
        group: Option<type_bridge_contract::query_plan::ModelReductionKey>,
        reducers: Vec<type_bridge_contract::query_plan::ModelReductionTerm>,
        anchor: usize,
        terms: Vec<Option<ReductionInput>>,
        hydration: Vec<HydrationPartition>,
    },
    Fetch {
        selection: Option<usize>,
        mapping: Option<usize>,
        hydration: Vec<HydrationPartition>,
        total: Option<usize>,
        witnesses: Vec<(type_bridge_contract::query_plan::ModelField, BindingId)>,
        output: type_bridge_contract::query_plan::ModelOutput,
        order: type_bridge_contract::query_plan::ModelStableOrder,
    },
}

impl Draft<'_> {
    fn count(&mut self, root: super::BindingId) -> Result<QueryPlan, Diagnostic> {
        let root = BindingId::new(root.get())?;
        // This session counts distinct root identities; a count counts the
        // rows that reach it, so the session writes the `distinct`.
        self.plan_of(|draft| {
            draft.plan.select(vec![root]).distinct().count();
            Ok(vec![])
        })
    }

    /// Record the window's order fields and stages. A page or bounded read
    /// (`stable`) is ordered by its order fields, then by the IIDs of the
    /// selected bindings they do not order totally; any other window keeps
    /// TypeDB's order.
    fn window(
        &mut self,
        selected: &[super::BindingId],
        order: &super::StableOrderSpec,
        window: super::Window,
        stable: bool,
    ) -> Result<(), Diagnostic> {
        use type_bridge_contract::query_plan::{OrderDirection, OrderTerm};
        let mut retained = selected
            .iter()
            .map(|binding| BindingId::new(binding.get()))
            .collect::<Result<Vec<_>, _>>()?;
        let mut terms = Vec::new();
        // A selected binding ordered by one of its own present unique scalars
        // is already totally ordered; its IID cannot break a tie. Only value
        // types whose distinct values never compare equal qualify: the client
        // compares datetime-tz by instant and doubles by `partial_cmp`, so
        // distinct `@unique` values such as one instant in two offsets, or
        // `0.0` and `-0.0`, would tie.
        let mut keyed = BTreeSet::new();
        if stable {
            for term in order.terms() {
                let field = &term.order().field;
                let attribute = registered_attribute(self.registry, &field.field)?;
                if selected.contains(&field.binding)
                    && super::validation::is_stable_unique_scalar(&attribute)
                    && matches!(
                        attribute.value_type,
                        crate::ValueType::String
                            | crate::ValueType::Long
                            | crate::ValueType::Boolean
                            | crate::ValueType::Date
                            | crate::ValueType::DateTime
                            | crate::ValueType::Decimal
                    )
                {
                    keyed.insert(field.binding);
                }
                let binding = self.field(&term.order().field)?;
                retained.push(binding);
                terms.push(OrderTerm::new(
                    binding,
                    match term.order().direction {
                        super::SortDirection::Ascending => OrderDirection::Ascending,
                        super::SortDirection::Descending => OrderDirection::Descending,
                    },
                ));
            }
        }
        if stable {
            for selected in selected.iter().filter(|binding| !keyed.contains(binding)) {
                let binding = self.iid(*selected)?;
                retained.push(binding);
                terms.push(OrderTerm::new(binding, OrderDirection::Ascending));
            }
        }
        self.plan.select(retained).distinct();
        if !terms.is_empty() {
            self.plan.sort(terms);
        }
        if window.offset > 0 {
            self.plan.offset(window.offset);
        }
        self.plan.limit(window.limit);
        Ok(())
    }
}

pub(crate) fn adapt_match_request(
    registry: &DescriptorRegistry,
    request: &ValidatedMatchRequest,
) -> Result<AdaptedMatchRequest, Diagnostic> {
    let authority = MatchRequestAdapterAuthority::from_registry(registry)?;
    adapt_match_request_under_authority(registry, request, &authority)
}

pub(crate) fn adapt_match_request_under_authority(
    registry: &DescriptorRegistry,
    request: &ValidatedMatchRequest,
    authority: &MatchRequestAdapterAuthority,
) -> Result<AdaptedMatchRequest, Diagnostic> {
    use super::descriptor_plan::{
        adapt_compatibility_expression, adapt_output, adapt_stable_order, build_hydration,
        output_slots, validate_match_literal_limits,
    };
    use super::{MatchOperation, RowCardinality};
    validate_match_literal_limits(request.request().plan.predicate.as_ref(), request.limits())?;
    let hydration = build_hydration(
        request.request(),
        registry,
        authority.context().resolved_schema(),
    )?;
    let predicate = request
        .request()
        .plan
        .predicate
        .as_ref()
        .map(|predicate| adapt_compatibility_expression(predicate, request.request(), registry))
        .transpose()?
        .flatten();
    let mut draft = Draft::new(registry, request, authority)?;
    let mut plans = Vec::new();
    let layout = match &request.request().operation {
        MatchOperation::CountBy { root } => {
            plans.push(draft.count(*root)?);
            Layout::Count {
                root: *root,
                answer: 0,
            }
        }
        MatchOperation::ExistsBy { root } => {
            let selected = BindingId::new(root.get())?;
            plans.push(draft.plan_of(|draft| {
                draft.plan.select(vec![selected]).exists();
                Ok(vec![])
            })?);
            Layout::Exists {
                root: *root,
                answer: 0,
            }
        }
        operation @ (MatchOperation::FetchRows { output, window, .. }
        | MatchOperation::PageBy { output, window, .. }) => {
            let total = if let MatchOperation::PageBy {
                root,
                include_total: true,
                ..
            } = operation
            {
                plans.push(draft.count(*root)?);
                Some(0)
            } else {
                None
            };
            let mut selected = match operation {
                MatchOperation::PageBy { root, .. } => vec![*root],
                _ => output_slots(output).map(|slot| slot.binding()).collect(),
            };
            selected.sort();
            selected.dedup();
            let stable = matches!(
                operation,
                MatchOperation::PageBy { .. }
                    | MatchOperation::FetchRows {
                        cardinality: RowCardinality::BoundedMany,
                        ..
                    }
            );
            let actual_window = super::Window {
                offset: window.offset,
                limit: match operation {
                    MatchOperation::FetchRows {
                        cardinality: RowCardinality::ExactlyOne,
                        ..
                    } => 2,
                    MatchOperation::FetchRows {
                        cardinality: RowCardinality::Complete,
                        ..
                    } => window.limit.saturating_add(1),
                    _ => window.limit,
                },
            };
            let mut hydrated = output_slots(output)
                .map(|slot| slot.binding().get())
                .collect::<BTreeSet<_>>();
            hydrated.extend(selected.iter().map(|binding| binding.get()));
            let mut fields = Vec::new();
            if let Some(predicate) = &predicate {
                hidden_predicate_fields(predicate, &hydrated, &mut fields);
            }
            fields.sort_by_key(|field| (field.binding(), field.attribute().clone()));
            fields.dedup();
            for field in &fields {
                draft.plan.optional();
                draft.plan.field(field.binding(), field.attribute().clone());
                draft.plan.end();
            }
            let model_output = adapt_output(output, request, registry, request.request())?;
            let order = adapt_stable_order(
                request.stable_order(),
                selected
                    .iter()
                    .map(|binding| BindingId::new(binding.get()))
                    .collect::<Result<_, _>>()?,
                registry,
                request.request(),
            )?;
            let columns = selected
                .iter()
                .map(|binding| BindingId::new(binding.get()))
                .collect::<Result<_, _>>()?;
            let source = draft.plan_of(|draft| {
                draft.window(&selected, request.stable_order(), actual_window, stable)?;
                Ok(columns)
            })?;
            let witnesses = fields
                .into_iter()
                .map(|field| {
                    let binding = witness(&source, &field)?;
                    Ok((field, binding))
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            let model_slots = request
                .request()
                .plan
                .bindings
                .iter()
                .filter(|binding| hydrated.contains(&binding.id.get()))
                .map(|binding| {
                    Ok((
                        BindingId::new(binding.id.get())?,
                        binding.descriptor.clone(),
                    ))
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            let stack = super::plan_fetch_stack::build_under_authority(
                registry,
                &source,
                &model_slots,
                authority,
                true,
                &witnesses
                    .iter()
                    .map(|(_, binding)| *binding)
                    .collect::<Vec<_>>(),
                super::plan_fetch_stack::FetchProof::CorrelatedMatch,
            )?;
            let offset = plans.len();
            plans.extend(stack.plans);
            Layout::Fetch {
                selection: stack.selection.map(|index| offset + index),
                mapping: stack.mapping.map(|index| offset + index),
                hydration: stack
                    .partitions
                    .into_iter()
                    .map(|(index, binding, concrete)| (offset + index, binding, concrete))
                    .collect(),
                total,
                witnesses,
                output: model_output,
                order,
            }
        }

        operation @ (MatchOperation::ReduceBy { root, reducers, .. }
        | MatchOperation::ReduceByField { root, reducers, .. }
        | MatchOperation::ReduceByFields { root, reducers, .. }) => {
            use super::descriptor_plan::{adapt_field, adapt_reducers};
            use type_bridge_contract::query_plan::ModelReductionKey;
            let group = match operation {
                MatchOperation::ReduceBy { group, .. } => group
                    .map(|binding| BindingId::new(binding.get()).map(ModelReductionKey::binding))
                    .transpose()?,
                MatchOperation::ReduceByField { group, .. } => Some(ModelReductionKey::field(
                    adapt_field(group, request.request(), registry)?,
                )),
                MatchOperation::ReduceByFields { groups, .. } => Some(ModelReductionKey::fields(
                    groups
                        .iter()
                        .map(|field| adapt_field(field, request.request(), registry))
                        .collect::<Result<_, _>>()?,
                )),
                _ => unreachable!(),
            };
            let witness_dependent =
                reducers
                    .iter()
                    .filter_map(|term| term.input.as_ref())
                    .any(|input| {
                        input.binding != *root
                            && match operation {
                                MatchOperation::ReduceBy { group, .. } => {
                                    *group != Some(input.binding)
                                }
                                MatchOperation::ReduceByField { group, .. } => input != group,
                                MatchOperation::ReduceByFields { groups, .. } => {
                                    !groups.contains(input)
                                }
                                _ => unreachable!(),
                            }
                    });
            if witness_dependent {
                let mut inner_request = request.request().clone();
                inner_request.operation = MatchOperation::FetchRows {
                    output: super::FetchShape::Positional {
                        slots: inner_request
                            .plan
                            .bindings
                            .iter()
                            .map(|binding| super::FetchSlot::One {
                                binding: binding.id,
                            })
                            .collect(),
                    },
                    order: vec![],
                    window: super::Window {
                        offset: 0,
                        limit: i64::MAX as u64 - 1,
                    },
                    cardinality: super::RowCardinality::Complete,
                };
                let inner_request = super::validate_match_request_with_limits(
                    registry,
                    inner_request,
                    request.limits(),
                )
                .map_err(|_| {
                    Diagnostic::new(
                        ErrorCode::QUERY_PLAN_ADAPTER_REDUCTION,
                        "witness reduction evidence request cannot be validated",
                    )
                })?;
                let inner =
                    adapt_match_request_under_authority(registry, &inner_request, authority)?;
                return Ok(AdaptedMatchRequest {
                    plans: inner.plans.clone(),
                    layout: Layout::WitnessReduction {
                        inner: Box::new(inner),
                        request: Box::new(inner_request),
                    },
                    hydration,
                    predicate,
                });
            }
            let root = BindingId::new(root.get())?;
            let anchor = plans.len();
            plans.push(draft.plan_of(|draft| draft.reduction(root, group.as_ref(), &[], false))?);
            let mut terms = vec![None; reducers.len()];
            let mut inputs = BTreeMap::<_, Vec<_>>::new();
            for (index, term) in reducers.iter().enumerate() {
                if let Some(input) = &term.input {
                    inputs.entry(input.clone()).or_default().push((index, term));
                }
            }
            let width = match &group {
                None => 0,
                Some(ModelReductionKey::Fields { fields }) => fields.len(),
                Some(_) => 1,
            };
            for (input, input_terms) in inputs {
                let index = plans.len();
                let attribute = registered_attribute(registry, &input.field)?;
                let optional = attribute.is_optional
                    || attribute.cardinality().is_some_and(|(min, _)| min == 0);
                let long_input = attribute.value_type == crate::_attribute::ValueType::Long;
                let exact_terms = input_terms
                    .iter()
                    .filter(|(_, term)| {
                        long_input
                            && matches!(
                                term.reduction,
                                super::Reduction::Sum | super::Reduction::Mean
                            )
                    })
                    .count();
                let count_column = width + input_terms.len() - exact_terms.saturating_sub(1);
                let mut next_column = width;
                let mut exact_column = None;
                for (term, reduction) in &input_terms {
                    let exact = long_input
                        && matches!(
                            reduction.reduction,
                            super::Reduction::Sum | super::Reduction::Mean
                        );
                    let column = if exact {
                        *exact_column.get_or_insert_with(|| {
                            let column = next_column;
                            next_column += 1;
                            column
                        })
                    } else {
                        let column = next_column;
                        next_column += 1;
                        column
                    };
                    terms[*term] = Some(ReductionInput {
                        plan: index,
                        value: column,
                        count: count_column,
                        optional,
                        sum_high: exact.then_some(count_column + 1),
                    });
                }
                let input_terms: Vec<_> = input_terms.iter().map(|(_, term)| *term).collect();
                plans.push(draft.plan_of(|draft| {
                    draft.reduction(root, group.as_ref(), &input_terms, long_input)
                })?);
            }
            let mut document_plans = Vec::new();
            if let Some(ModelReductionKey::Binding { binding }) = &group {
                let metadata = hydration
                    .bindings()
                    .iter()
                    .find(|item| item.binding() == *binding)
                    .ok_or_else(|| {
                        Diagnostic::new(
                            ErrorCode::QUERY_PLAN_ADAPTER_REDUCTION,
                            "group binding has no hydration authority",
                        )
                    })?;
                let source = draft.plan_of(|draft| {
                    draft.plan.select(vec![*binding]).distinct();
                    Ok(vec![*binding])
                })?;
                document_plans = super::plan_fetch_stack::append_hydration_partitions(
                    super::plan_fetch_stack::FetchPrefix {
                        source: &source,
                        stages: source.pipeline(),
                        rematch: &[],
                        origins: &[],
                        baseline: Some(*binding),
                    },
                    std::slice::from_ref(metadata),
                    &hydration,
                    authority,
                    &mut plans,
                )?;
            }
            Layout::Reduction {
                root,
                group,
                reducers: adapt_reducers(reducers, request.request(), registry)?,
                anchor,
                terms,
                hydration: document_plans,
            }
        }
    };
    Ok(AdaptedMatchRequest {
        plans,
        layout,
        hydration,
        predicate,
    })
}

impl Draft<'_> {
    /// Record one reduction's input fields and stages; returns its columns.
    fn reduction(
        &mut self,
        root: BindingId,
        group: Option<&type_bridge_contract::query_plan::ModelReductionKey>,
        terms: &[&super::ReduceTerm],
        long_input: bool,
    ) -> Result<Vec<BindingId>, Diagnostic> {
        use type_bridge_contract::query_plan::Reducer;
        let mut groups = Vec::new();
        let mut group_fields = Vec::new();
        match group {
            Some(type_bridge_contract::query_plan::ModelReductionKey::Binding { binding }) => {
                groups.push(*binding)
            }
            Some(type_bridge_contract::query_plan::ModelReductionKey::Field { field }) => {
                group_fields.push(field)
            }
            Some(type_bridge_contract::query_plan::ModelReductionKey::Fields { fields }) => {
                group_fields.extend(fields)
            }
            None => {}
        }
        for field in group_fields {
            groups.push(self.plan.field(field.binding(), field.attribute().clone()));
        }
        let input = match terms.first().and_then(|term| term.input.as_ref()) {
            Some(field) => Some(self.field(field)?),
            None => None,
        };
        let exact_sum = long_input
            && terms.iter().any(|term| {
                matches!(
                    term.reduction,
                    super::Reduction::Sum | super::Reduction::Mean
                )
            });
        let halves = if exact_sum {
            let value = |binding| Expr::Operand(QueryOperand::Binding { binding });
            let base = || {
                Expr::Operand(QueryOperand::Literal {
                    value: CanonicalValue::Long(LONG_SUM_BASE),
                })
            };
            let low = self.plan.let_value(
                Site::new(root, "low"),
                Expr::Arith {
                    op: ArithOp::Mod,
                    lhs: Box::new(value(input.expect("sum input"))),
                    rhs: Box::new(base()),
                },
            );
            // TypeDB uses floored modulo and Double division; the multiple of 2^32 stays exact before floor returns Long.
            let high = self.plan.let_value(
                Site::new(root, "high"),
                Expr::Call {
                    func: Builtin::Floor,
                    args: vec![Expr::Arith {
                        op: ArithOp::Div,
                        lhs: Box::new(Expr::Arith {
                            op: ArithOp::Sub,
                            lhs: Box::new(value(input.expect("sum input"))),
                            rhs: Box::new(value(low)),
                        }),
                        rhs: Box::new(base()),
                    }],
                },
            );
            Some((low, high))
        } else {
            None
        };
        let floating_input = if long_input
            && terms.iter().any(|term| {
                matches!(
                    term.reduction,
                    super::Reduction::Std | super::Reduction::Median
                )
            }) {
            Some(
                self.plan.let_value(
                    Site::new(root, "double"),
                    Expr::Arith {
                        op: ArithOp::Mul,
                        lhs: Box::new(Expr::Operand(QueryOperand::Binding {
                            binding: input.expect("statistical input"),
                        })),
                        rhs: Box::new(Expr::Operand(QueryOperand::Literal {
                            value: CanonicalValue::Double(
                                type_bridge_contract::value::CanonicalDouble::new(1.0)
                                    .expect("finite constant"),
                            ),
                        })),
                    },
                ),
            )
        } else {
            None
        };
        let mut selected = vec![root];
        selected.extend(&groups);
        selected.extend(input);
        if let Some((low, high)) = halves {
            selected.extend([low, high]);
        }
        selected.extend(floating_input);
        let mut columns = groups.clone();
        let mut reducers = Vec::new();
        let mut exact_assigned = false;
        for term in terms {
            let exact = exact_sum
                && matches!(
                    term.reduction,
                    super::Reduction::Sum | super::Reduction::Mean
                );
            if exact && std::mem::replace(&mut exact_assigned, true) {
                continue;
            }
            let reducer = if exact {
                Reducer::Sum
            } else {
                match term.reduction {
                    super::Reduction::Count => Reducer::Count,
                    super::Reduction::Sum => Reducer::Sum,
                    super::Reduction::Min => Reducer::Min,
                    super::Reduction::Max => Reducer::Max,
                    super::Reduction::Mean => Reducer::Mean,
                    super::Reduction::Median => Reducer::Median,
                    super::Reduction::Std => Reducer::Std,
                }
            };
            let operand = if exact {
                halves.map(|(low, _)| low)
            } else if matches!(
                term.reduction,
                super::Reduction::Std | super::Reduction::Median
            ) {
                floating_input.or(input)
            } else {
                input
            };
            reducers.push((reducer, operand));
        }
        // One shared input count covers emptiness and sample-deviation cardinality.
        reducers.push((Reducer::Count, None));
        if let Some((_, high)) = halves {
            reducers.push((Reducer::Sum, Some(high)));
        }
        columns.extend(
            self.plan
                .select(selected)
                .distinct()
                .reduce(groups, &reducers),
        );
        Ok(columns)
    }
}

/// The binding of a hidden predicate field's optional witness in a built plan.
fn witness(
    plan: &QueryPlan,
    field: &type_bridge_contract::query_plan::ModelField,
) -> Result<BindingId, Diagnostic> {
    use type_bridge_contract::query_plan::Pattern;
    let Some(Stage::Match { patterns }) = plan.pipeline().first() else {
        return Err(Diagnostic::new(
            ErrorCode::QUERY_PLAN_ADAPTER_WITNESS,
            "a selection plan starts with its match",
        ));
    };
    patterns
        .iter()
        .find_map(|pattern| match pattern {
            Pattern::Read(QueryPattern::Try { patterns }) => match patterns.as_slice() {
                [
                    QueryPattern::Has {
                        owner,
                        attribute,
                        attribute_id,
                    },
                ] if *owner == field.binding() && attribute_id == field.attribute() => {
                    Some(*attribute)
                }
                _ => None,
            },
            _ => None,
        })
        .ok_or_else(|| {
            Diagnostic::new(
                ErrorCode::QUERY_PLAN_ADAPTER_WITNESS,
                "a hidden predicate field has no optional witness",
            )
        })
}

fn hidden_predicate_fields(
    pattern: &type_bridge_contract::query_plan::ModelPredicate,
    selected: &BTreeSet<u16>,
    fields: &mut Vec<type_bridge_contract::query_plan::ModelField>,
) {
    use type_bridge_contract::query_plan::ModelPredicate;
    let mut add = |field: &type_bridge_contract::query_plan::ModelField| {
        if !selected.contains(&field.binding().get()) {
            fields.push(field.clone());
        }
    };
    match pattern {
        ModelPredicate::FieldValue { field, .. } | ModelPredicate::FieldPresence { field, .. } => {
            add(field)
        }
        ModelPredicate::FieldComparison { left, right, .. } => {
            add(left);
            add(right);
        }
        ModelPredicate::And { patterns } | ModelPredicate::Or { patterns } => {
            for pattern in patterns {
                hidden_predicate_fields(pattern, selected, fields);
            }
        }
        ModelPredicate::Not { pattern } => hidden_predicate_fields(pattern, selected, fields),
        _ => {}
    }
}
