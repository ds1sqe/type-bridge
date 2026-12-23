//! Static model projection for authored native read plans.

use super::descriptor_plan::{MatchRequestAdapterAuthority, build_hydration, descriptor_id_type};
use super::{
    DescriptorId, FetchShape, MatchBinding, MatchMode, MatchOperation, MatchPlan, MatchRequest,
    RowCardinality, ThingKind, Window,
};
use crate::_registry::DescriptorRegistry;
use std::collections::{BTreeMap, BTreeSet};
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{TypeId, TypeKind};
use type_bridge_contract::migration_assertion::{AssertionBinding, BindingId, QueryVariable};
use type_bridge_contract::query_plan::{HydrationProjection, QueryOutput, QueryPattern};
use type_bridge_contract::query_plan::{
    Operation, Pattern, PlanSpec, QueryPlan, Stage, ThingDocument,
};

/// A validated selection and its static, complete model hydration plans.
///
/// Execute `plans()` in order in one transaction, then call `resolve()` before
/// publishing any model or scalar result.
pub struct PlanFetchStack {
    pub(crate) plans: Vec<QueryPlan>,
    prepared: Option<Box<super::plan_adapter::PreparedHydration>>,
    bulk: Option<Box<type_bridge_contract::query_plan::BuiltPlans>>,
    pub(crate) selection: Option<usize>,
    pub(crate) mapping: Option<usize>,
    pub(crate) partitions: Vec<super::plan_adapter::HydrationPartition>,
    pub(crate) hydration: HydrationProjection,
    pub(crate) model_slots: Vec<(BindingId, DescriptorId)>,
    /// The rows the caller accepts, proved with the models: before the
    /// provider commits on a direct target, so a write answering too few
    /// or too many rows is rolled back.
    pub(crate) rows: Option<type_bridge_contract::query_remote::StagedAnswerRows>,
    /// Collected columns, each with the plan of its members and their
    /// own model proof; the selection answers the rows of the others.
    pub(crate) collected: Vec<CollectedColumn>,
    /// Model columns absent in rows where their `try` does not match;
    /// each is proved on its own, beside the required columns.
    pub(crate) optional: Vec<BindingId>,
    schema_proof: Option<(
        Vec<crate::_registry::DescriptorFingerprintRoot>,
        super::SchemaFingerprint,
    )>,
}

impl PlanFetchStack {
    /// Select once over the unique manager root. The manager proof consumes
    /// only this root, even when filters have helper bindings.
    pub(crate) fn prepare_manager_hydration(
        &mut self,
        registry: &DescriptorRegistry,
        provider_bytes: u64,
    ) -> Result<(), Diagnostic> {
        if self.prepared.is_some() || self.mapping.is_none() {
            return Ok(());
        }
        let [(root, _)] = self.model_slots.as_slice() else {
            return Err(Diagnostic::new(
                ErrorCode::MANAGER_HYDRATION_LAYOUT,
                "expected one manager root",
            ));
        };
        if self.selection != Some(0)
            || self.mapping != Some(1)
            || !matches!(self.plans[0].output(), QueryOutput::Rows { columns } if columns.as_slice() == [*root])
            || self
                .partitions
                .iter()
                .any(|(index, binding, _)| *index < 2 || binding != root)
        {
            return Err(Diagnostic::new(
                ErrorCode::MANAGER_HYDRATION_LAYOUT,
                "manager partitions require a unique selected root",
            ));
        }
        self.prepare_select_once(registry, provider_bytes)
    }

    /// Select once, as typed reads do: the selection is also the mapping,
    /// and every model column hydrates by literal IID from its column of
    /// the selection (a collected column's members from their own plan),
    /// so the selection's match runs once. Keeps the plans when the stack
    /// has no mapping of its own to drop.
    pub(crate) fn prepare_select_once(
        &mut self,
        registry: &DescriptorRegistry,
        provider_bytes: u64,
    ) -> Result<(), Diagnostic> {
        if self.prepared.is_some() || self.bulk.is_some() {
            return Ok(());
        }
        let (Some(selection), Some(mapping)) = (self.selection, self.mapping) else {
            return Ok(());
        };
        let QueryOutput::Rows { columns } = self.plans[selection].output() else {
            return Ok(());
        };
        if self
            .partitions
            .iter()
            .any(|(_, binding, _)| !columns.contains(binding))
        {
            return Ok(());
        }
        // Drop the mapping, then point every index past it one back.
        let shift = |index: usize| index - usize::from(selection != mapping && index > mapping);
        let mut plans = self.plans.clone();
        if selection != mapping {
            plans.remove(mapping);
        }
        let selection = shift(selection);
        let partitions: Vec<_> = self
            .partitions
            .iter()
            .map(|(index, binding, concrete)| (shift(*index), *binding, concrete.clone()))
            .collect();
        let mut sources: Vec<super::plan_adapter::HydrationSource> = partitions
            .iter()
            .map(|(index, binding, concrete)| (*index, *binding, concrete.clone(), selection))
            .collect();
        for column in &self.collected {
            for (index, binding, concrete) in &column.partitions {
                sources.push((
                    shift(*index),
                    *binding,
                    concrete.clone(),
                    shift(column.members),
                ));
            }
        }
        let authority = MatchRequestAdapterAuthority::from_registry(registry)?;
        let entries = super::plan_adapter::staged_hydration_entries(
            &plans,
            &sources,
            authority.declared(),
            provider_bytes,
        )?;
        type_bridge_contract::query_remote::validate_staged_result_refs(
            &entries,
            authority.declared(),
        )?;
        self.plans = plans;
        self.selection = Some(selection);
        self.mapping = Some(selection);
        self.partitions = partitions;
        for column in &mut self.collected {
            column.members = shift(column.members);
            for (index, _, _) in &mut column.partitions {
                *index = shift(*index);
            }
        }
        self.prepared = Some(Box::new(super::plan_adapter::PreparedHydration {
            entries,
            authority,
        }));
        Ok(())
    }

    /// The staged entries of a prepared stack, one per plan: the plan, or
    /// a literal-IID hydration of its column.
    pub(crate) fn hydration_entries(
        &self,
    ) -> Option<(
        &[type_bridge_contract::query_remote::StagedPlan],
        std::sync::Arc<type_bridge_contract::schema::DeclaredSchema>,
    )> {
        self.prepared.as_ref().map(|prepared| {
            (
                prepared.entries.as_slice(),
                prepared.authority.shared_declared(),
            )
        })
    }

    /// Whether this is a bulk stack, which only a staged group correlates.
    pub(crate) fn is_bulk(&self) -> bool {
        self.bulk.is_some()
    }

    pub(crate) fn execution_program(&self) -> crate::execution_program::ExecutionProgram<'_> {
        self.prepared.as_ref().map_or(
            crate::execution_program::ExecutionProgram::Bound(self.plans()),
            |prepared| prepared.program(),
        )
    }

    /// Executed selection metadata for native scalar decoding.
    pub fn selection_plan(&self) -> &QueryPlan {
        self.bulk.as_ref().map_or_else(
            || &self.plans[self.selection.unwrap_or(0)],
            |plans| plans.projection_plan(),
        )
    }
    /// Ordered read-only plans sharing one selection prefix.
    pub fn plans(&self) -> &[QueryPlan] {
        self.bulk
            .as_ref()
            .map_or(self.plans.as_slice(), |plans| plans.plans())
    }
    /// Whether the authored group writes, including an empty model bulk.
    pub fn writes(&self) -> bool {
        self.bulk.as_ref().map_or_else(
            || self.plans.iter().any(QueryPlan::writes),
            |plans| plans.writes(),
        )
    }
}

/// Split a native read selection into a static complete model-fetch stack.
///
/// `model_slots` identifies every selected thing binding and its declared model
/// descriptor. Scalar columns retain the authored plan's ordering and multiplicity.
/// Unsupported shapes are refused before provider execution.
pub fn build_plan_fetch_stack(
    registry: &DescriptorRegistry,
    plan: &QueryPlan,
    model_slots: &[(BindingId, DescriptorId)],
) -> Result<PlanFetchStack, Diagnostic> {
    build_fetch_stack(registry, plan, model_slots, |authority| {
        build_under_authority(
            registry,
            plan,
            model_slots,
            authority,
            false,
            &[],
            FetchProof::CompleteModel,
        )
    })
}

/// As [`build_plan_fetch_stack`], with collected columns. A read has
/// member plans after its window. A write returns the member identities
/// in its selection, so it runs once. Each row answers the members
/// of each collected column beside it, proved as models of their own.
/// With an empty collection list, hydrate the models from the selected
/// rows directly, including when a later match supplies scalar columns.
///
/// # Errors
///
/// Refuses a plan of another shape (`plan_returning_models_shape`).
pub fn build_collected_plan_fetch_stack(
    registry: &DescriptorRegistry,
    plan: &QueryPlan,
    model_slots: &[(BindingId, DescriptorId)],
    collected: &[BindingId],
) -> Result<PlanFetchStack, Diagnostic> {
    let mut stack = build_fetch_stack(registry, plan, model_slots, |authority| {
        if plan.writes() && plan.collected_bindings() != collected {
            let code = ErrorCode::QUERY_PLAN_STEP_COLLECT_SCOPE;
            return Err(Diagnostic::new(code, code.message()));
        }
        if plan.writes() || collected.is_empty() {
            build_selected_rows(registry, plan, model_slots, authority)
        } else {
            build_collected(registry, plan, model_slots, authority, collected)
        }
    })?;
    stack.prepare_select_once(registry, u64::MAX)?;
    Ok(stack)
}

/// Manager selections already collapse roots before sorting and windowing.
pub(crate) fn build_unique_plan_fetch_stack(
    registry: &DescriptorRegistry,
    plan: &QueryPlan,
    model_slots: &[(BindingId, DescriptorId)],
) -> Result<PlanFetchStack, Diagnostic> {
    build_fetch_stack(registry, plan, model_slots, |authority| {
        build_under_authority(
            registry,
            plan,
            model_slots,
            authority,
            true,
            &[],
            FetchProof::CompleteModel,
        )
    })
}

fn build_fetch_stack(
    registry: &DescriptorRegistry,
    plan: &QueryPlan,
    model_slots: &[(BindingId, DescriptorId)],
    build: impl FnOnce(&MatchRequestAdapterAuthority) -> Result<PlanFetchStack, Diagnostic>,
) -> Result<PlanFetchStack, Diagnostic> {
    if model_slots.len() > type_bridge_contract::limits::MAX_SELECTED_SLOTS {
        return Err(Diagnostic::new(
            ErrorCode::PLAN_RETURNING_MODELS_SLOT_LIMIT,
            "model projection exceeds the supported model slot count",
        ));
    }
    let authority = MatchRequestAdapterAuthority::from_registry(registry)?;
    let mut stack = build(&authority)?;
    let roots = model_slots
        .iter()
        .map(|(binding, descriptor)| {
            let declared = descriptor_id_type(descriptor.as_str())?;
            let exact = plan
                .binding_types(*binding)
                .is_some_and(|types| types.len() == 1 && types.contains(&declared));
            Ok(crate::_registry::DescriptorFingerprintRoot::new(
                descriptor.clone(),
                !exact,
            ))
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let fingerprint = registry.request_relevant_fingerprint(&roots).map_err(|_| {
        Diagnostic::new(
            ErrorCode::PLAN_RETURNING_MODELS_DESCRIPTOR,
            "model descriptors cannot be fingerprinted",
        )
    })?;
    stack.schema_proof = Some((roots, fingerprint));
    Ok(stack)
}

/// Prepare complete authored bulk model results for precommit group publication.
/// The core merges all chunks before issuing one model proof. Stage this
/// with Transaction::stage_plan_fetch.
pub fn build_bulk_plan_fetch_stack(
    registry: &DescriptorRegistry,
    plans: type_bridge_contract::query_plan::BuiltPlans,
    model_slot: (BindingId, DescriptorId),
) -> Result<PlanFetchStack, Diagnostic> {
    plans.validate_model_projection()?;
    let mut stack = build_plan_fetch_stack(registry, plans.projection_plan(), &[model_slot])?;
    if plans.bulk_rows().is_some() {
        stack.plans.clear();
        stack.bulk = Some(Box::new(plans));
    }
    Ok(stack)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FetchProof {
    /// Proves complete models against the authored selection baseline.
    CompleteModel,
    /// Proves selected models and their correlated hidden witnesses.
    CorrelatedMatch,
}

pub(crate) fn build_under_authority(
    registry: &DescriptorRegistry,
    plan: &QueryPlan,
    model_slots: &[(BindingId, DescriptorId)],
    authority: &MatchRequestAdapterAuthority,
    unique_selection: bool,
    witness_columns: &[BindingId],
    proof: FetchProof,
) -> Result<PlanFetchStack, Diagnostic> {
    let refusal = || {
        Diagnostic::new(
            ErrorCode::PLAN_RETURNING_MODELS_SHAPE,
            "the authored plan cannot be split into a complete static model projection",
        )
    };
    if plan.fetch_document_shape().is_some() {
        return build_single_fetch(registry, plan, model_slots, authority);
    }
    if plan.operation()
        == (Operation::Write {
            returns: type_bridge_contract::query_plan::WriteReturns::Rows,
        })
    {
        return build_selected_rows(registry, plan, model_slots, authority);
    }
    if plan.writes() {
        return Err(Diagnostic::new(
            ErrorCode::PLAN_RETURNING_MODELS_AFTER_WRITE,
            "model projection after writes requires one complete model-only terminal fetch",
        ));
    }
    if plan.operation() != Operation::Rows
        || model_slots.is_empty()
        || plan.managed_semantics()
            != authority
                .context()
                .managed_state()
                .managed_semantic_schema()
    {
        return Err(refusal());
    }
    let QueryOutput::Rows { columns } = plan.output() else {
        return Err(refusal());
    };
    if plan
        .pipeline()
        .iter()
        .any(|stage| matches!(stage, Stage::Fetch(_) | Stage::Reduce { .. }))
    {
        return Err(refusal());
    }
    let mut slots = model_slots.to_vec();
    slots.sort_by_key(|(binding, _)| *binding);
    if slots.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(refusal());
    }
    let hydration = slot_hydration(registry, plan, &slots, authority)?;
    let descriptor = |id: &TypeId| {
        hydration
            .descriptors()
            .iter()
            .find(|descriptor| descriptor.descriptor() == id)
            .ok_or_else(refusal)
    };
    let first = hydration
        .bindings()
        .first()
        .and_then(|binding| binding.concrete_descriptors().first());
    let first_roles = first
        .map(|id| super::descriptor_plan::document_roles(descriptor(id)?, authority))
        .transpose()?;
    let shared_roles = hydration.bindings().first().is_some_and(|binding| {
        binding.concrete_descriptors().iter().all(|id| {
            descriptor(id)
                .and_then(|model| {
                    let fields_match = first.is_some_and(|first| {
                        descriptor(first).is_ok_and(|first| same_hydration_fields(first, model))
                    });
                    Ok((
                        super::descriptor_plan::document_roles(model, authority)?,
                        fields_match,
                    ))
                })
                .is_ok_and(|(roles, fields)| fields && Some(&roles) == first_roles.as_ref())
        })
    });
    let identity_columns = plan
        .bindings()
        .iter()
        .filter(|binding| {
            plan.binding_types(binding.id()).is_some_and(|types| {
                types
                    .iter()
                    .any(|id| matches!(id.kind(), TypeKind::Entity | TypeKind::Relation))
            })
        })
        .map(|binding| binding.id())
        .collect::<Vec<_>>();
    let one_fetch = unique_selection
        && (proof == FetchProof::CompleteModel || identity_columns.len() == 1)
        && slots.len() == 1
        && columns == &[slots[0].0]
        && shared_roles
        && first_roles.is_some();
    if one_fetch {
        let binding = slots[0].0;
        let mut pipeline = plan.pipeline().to_vec();
        pipeline.push(Stage::Fetch(ThingDocument::new(
            binding,
            first_roles.unwrap(),
        )));
        match rebuild(plan, pipeline, vec![], authority, None) {
            Ok(fetch) => {
                return Ok(PlanFetchStack {
                    plans: vec![fetch],
                    selection: None,
                    mapping: None,
                    partitions: vec![(
                        0,
                        binding,
                        hydration.bindings()[0].concrete_descriptors().to_vec(),
                    )],
                    hydration,
                    model_slots: slots,
                    schema_proof: None,
                    prepared: None,
                    rows: None,
                    collected: Vec::new(),
                    optional: Vec::new(),
                    bulk: None,
                });
            }
            Err(error) if error.code().as_str() == "query_plan_write_term_limit" => {}
            Err(error) => return Err(error),
        }
    }
    let mut source = plan.clone();
    let mut prefix = source.pipeline().to_vec();
    if !prefix
        .iter()
        .any(|stage| matches!(stage, Stage::Select { .. }))
    {
        let mut retained = columns.clone();
        for stage in &prefix {
            if let Stage::Sort { terms } = stage {
                retained.extend(terms.iter().map(|term| term.binding()));
            }
        }
        retained.sort();
        retained.dedup();
        prefix.insert(1, Stage::Select { bindings: retained });
        source = rebuild(&source, prefix.clone(), columns.clone(), authority, None)?;
    }
    let Stage::Match { patterns: original } = prefix.first().ok_or_else(refusal)? else {
        return Err(refusal());
    };
    if prefix
        .iter()
        .skip(1)
        .any(|stage| matches!(stage, Stage::Match { .. }))
    {
        return Err(refusal());
    }
    let retained = prefix
        .iter()
        .rev()
        .find_map(|stage| match stage {
            Stage::Select { bindings } => Some(bindings.clone()),
            _ => None,
        })
        .unwrap_or_else(|| {
            source
                .bindings()
                .iter()
                .map(|binding| binding.id())
                .collect()
        });
    let retained_patterns = original
        .iter()
        .enumerate()
        .filter(|(_, pattern)| match pattern {
            Pattern::Let { binding, .. } => !retained.contains(binding),
            Pattern::Read(QueryPattern::FunctionCall { assigned, .. }) => {
                !retained.contains(assigned)
            }
            _ => true,
        })
        .collect::<Vec<_>>();
    let retained_patterns = if proof == FetchProof::CorrelatedMatch {
        let mut kept = identity_columns.clone();
        kept.extend(witness_columns);
        without_window_proven(retained_patterns, columns, &kept)
    } else {
        retained_patterns
    };
    let origins: Vec<_> = retained_patterns
        .iter()
        .enumerate()
        .map(|(new, (old, _))| (*old, new))
        .collect();
    let rematch: Vec<_> = retained_patterns
        .into_iter()
        .map(|(_, p)| p.clone())
        .collect();
    let mut plans = Vec::new();
    let (selection, mapping, partitions) = {
        // A lone thing's independent fetch is also its selection baseline.
        let baseline = (unique_selection
            && columns.len() == 1
            && slots.iter().any(|(binding, _)| binding == &columns[0]))
        .then_some(columns[0]);
        let selection = if !unique_selection || proof == FetchProof::CompleteModel {
            plans.push(source.clone());
            Some(0)
        } else {
            None
        };
        let mut pipeline = prefix.clone();
        if !pipeline
            .iter()
            .any(|stage| matches!(stage, Stage::Distinct))
        {
            pipeline.push(Stage::Distinct);
        }
        let rematch_stage = pipeline.len();
        pipeline.push(Stage::Match {
            patterns: rematch.clone(),
        });
        let mut mapping_columns = columns.clone();
        mapping_columns.extend(&identity_columns);
        mapping_columns.extend(witness_columns);
        mapping_columns.sort();
        mapping_columns.dedup();
        pipeline.push(Stage::Select {
            bindings: mapping_columns.clone(),
        });
        pipeline.push(Stage::Distinct);
        let mapping = plans.len();
        plans.push(rebuild(
            &source,
            pipeline,
            mapping_columns,
            authority,
            Some((rematch_stage, &origins)),
        )?);
        refuse_given_window(plan, &plans[mapping])?;
        let partitions = append_hydration_partitions(
            FetchPrefix {
                source: &source,
                stages: &prefix,
                rematch: &rematch,
                origins: &origins,
                baseline,
            },
            hydration.bindings(),
            &hydration,
            authority,
            &mut plans,
        )?;
        (selection, Some(mapping), partitions)
    };
    Ok(PlanFetchStack {
        plans,
        selection,
        mapping,
        partitions,
        hydration,
        model_slots: slots,
        schema_proof: None,
        prepared: None,
        rows: None,
        collected: Vec::new(),
        optional: Vec::new(),
        bulk: None,
    })
}

/// Read the selected rows once and hydrate each model by its IID in that
/// selection. Scalar cells and row order come directly from the selection.
fn build_selected_rows(
    registry: &DescriptorRegistry,
    plan: &QueryPlan,
    model_slots: &[(BindingId, DescriptorId)],
    authority: &MatchRequestAdapterAuthority,
) -> Result<PlanFetchStack, Diagnostic> {
    let refusal = || {
        Diagnostic::new(
            if plan.writes() {
                ErrorCode::PLAN_RETURNING_MODELS_AFTER_WRITE
            } else {
                ErrorCode::PLAN_RETURNING_MODELS_SHAPE
            },
            "model slots must be unique columns of the selection",
        )
    };
    if plan.managed_semantics()
        != authority
            .context()
            .managed_state()
            .managed_semantic_schema()
    {
        return Err(refusal());
    }
    let QueryOutput::Rows { columns } = plan.output() else {
        return Err(refusal());
    };
    let mut slots = model_slots.to_vec();
    slots.sort_by_key(|(binding, _)| *binding);
    if slots.is_empty()
        || slots.windows(2).any(|pair| pair[0].0 == pair[1].0)
        || slots.iter().any(|(binding, _)| !columns.contains(binding))
    {
        return Err(refusal());
    }
    let hydration = slot_hydration(registry, plan, &slots, authority)?;
    // The partitions' plans are their hydrations' own: a match of the
    // column's concrete types and its fetch, reading no input.
    let selected_types = plan.selected_thing_types(authority.declared())?;
    let template = QueryPlan::new_with_limits(
        PlanSpec {
            bindings: plan.bindings().to_vec(),
            inputs: vec![],
            given_rows: None,
            operation: Operation::Rows,
            output: QueryOutput::Rows {
                columns: slots.iter().map(|(binding, _)| *binding).collect(),
            },
            functions: vec![],
            managed_semantics: plan.managed_semantics().clone(),
            pipeline: vec![Stage::Match {
                patterns: slots
                    .iter()
                    .map(|(binding, descriptor)| {
                        Ok(QueryPattern::Isa {
                            binding: *binding,
                            type_id: descriptor_id_type(descriptor.as_str())?,
                            include_subtypes: true,
                        }
                        .into())
                    })
                    .collect::<Result<_, Diagnostic>>()?,
            }],
        },
        authority.declared(),
        plan.limits(),
    )?;
    let mut plans = vec![plan.clone()];
    let mut partitions = Vec::new();
    for binding in hydration.bindings() {
        let selected = selected_types.get(&binding.binding()).ok_or_else(refusal)?;
        let binding = type_bridge_contract::query_plan::HydrationBinding::new(
            binding.binding(),
            binding.declared_descriptor().clone(),
            binding
                .concrete_descriptors()
                .iter()
                .filter(|ty| selected.contains(*ty))
                .cloned()
                .collect(),
        );
        partitions.extend(append_hydration_partitions(
            FetchPrefix {
                source: &template,
                stages: &[],
                rematch: &[],
                origins: &[],
                baseline: Some(binding.binding()),
            },
            std::slice::from_ref(&binding),
            &hydration,
            authority,
            &mut plans,
        )?);
    }
    // With an inline list, partition its members by the same selected
    // column. Keep a separate proof for the members, as for a read.
    let mut collected = Vec::new();
    for member in plan.collected_bindings() {
        let slot = slots
            .iter()
            .position(|(id, _)| id == member)
            .ok_or_else(refusal)?;
        let hydration = slot_hydration(registry, plan, &slots[slot..=slot], authority)?;
        let (binding, descriptor) = slots.remove(slot);
        collected.push(CollectedColumn {
            binding,
            descriptor,
            hydration,
            members: 0,
            partitions: partitions
                .extract_if(.., |(_, id, _)| *id == binding)
                .collect(),
        });
    }
    Ok(PlanFetchStack {
        plans,
        selection: Some(0),
        mapping: Some(0),
        partitions,
        hydration,
        model_slots: slots,
        schema_proof: None,
        prepared: None,
        rows: None,
        collected,
        optional: Vec::new(),
        bulk: None,
    })
}

/// Split a read whose window is followed by one match of `try` blocks,
/// each binding one output column: the collected columns. The selection
/// answers the window's rows over the other columns, as any authored
/// read; each collected column adds the plan of its members beside each
/// row and their hydration, re-matched positively after the window.
fn build_collected(
    registry: &DescriptorRegistry,
    plan: &QueryPlan,
    model_slots: &[(BindingId, DescriptorId)],
    authority: &MatchRequestAdapterAuthority,
    collected: &[BindingId],
) -> Result<PlanFetchStack, Diagnostic> {
    let refusal = || {
        Diagnostic::new(
            ErrorCode::PLAN_RETURNING_MODELS_SHAPE,
            "the authored plan cannot be split into a complete static model projection",
        )
    };
    if plan.writes() || plan.operation() != Operation::Rows {
        return Err(refusal());
    }
    let pipeline = plan.pipeline();
    let later = pipeline
        .iter()
        .rposition(|stage| matches!(stage, Stage::Match { .. }))
        .ok_or_else(refusal)?;
    let QueryOutput::Rows { columns } = plan.output() else {
        return Err(refusal());
    };
    let Some(Stage::Match { patterns }) = pipeline.get(later) else {
        return Err(refusal());
    };
    if !matches!(
        &pipeline[later + 1..],
        [Stage::Select { .. }, Stage::Distinct]
    ) {
        return Err(refusal());
    }
    let mut values = Vec::new();
    let mut members = Vec::with_capacity(collected.len());
    for pattern in patterns {
        let Pattern::Read(QueryPattern::Try { patterns: inner }) = pattern else {
            values.push(pattern.clone());
            continue;
        };
        let bound: Vec<BindingId> = collected
            .iter()
            .filter(|column| {
                columns.contains(column)
                    && inner.iter().any(|pattern| {
                        matches!(pattern, QueryPattern::Isa { binding, .. } if binding == *column)
                    })
            })
            .copied()
            .collect();
        if bound.is_empty() {
            values.push(pattern.clone());
            continue;
        }
        let [member] = bound.as_slice() else {
            return Err(refusal());
        };
        let descriptor = model_slots
            .iter()
            .find(|(binding, _)| binding == member)
            .map(|(_, descriptor)| descriptor.clone())
            .ok_or_else(refusal)?;
        members.push((*member, descriptor, pattern.clone()));
    }
    // Every collected column is one `try` block's, and nothing else is.
    if members.len() != collected.len()
        || collected
            .iter()
            .any(|column| !members.iter().any(|(member, ..)| member == column))
    {
        return Err(refusal());
    }
    let outer: Vec<BindingId> = columns
        .iter()
        .filter(|column| !members.iter().any(|(member, ..)| member == *column))
        .copied()
        .collect();
    let outer_slots: Vec<_> = model_slots
        .iter()
        .filter(|(binding, _)| outer.contains(binding))
        .cloned()
        .collect();
    // Members belong to the things their `try` joins, not to the row's
    // values: those things the row does not show join the selection and
    // the members' rows as trailing columns no answer shape reads, so
    // rows with equal values keep their own members.
    let mut owners = BTreeSet::new();
    for (_, _, pattern) in &members {
        if let Pattern::Read(QueryPattern::Try { patterns }) = pattern {
            free_bindings(patterns, &mut owners);
        }
    }
    let keyed: Vec<BindingId> = outer
        .iter()
        .copied()
        .chain(
            owners
                .into_iter()
                .filter(|owner| !outer.contains(owner) && !collected.contains(owner)),
        )
        .collect();
    let window = &pipeline[..later];
    let mut selection = window.to_vec();
    if !values.is_empty() {
        selection.push(Stage::Match {
            patterns: values.clone(),
        });
    }
    let mut selection = rebuild(plan, selection, keyed.clone(), authority, None)?;
    // The selection is staged first: it carries the statement's lints.
    selection.set_lints(plan.lints().to_vec());
    let mut stack = if outer_slots.is_empty() {
        // A row of values only: the selection answers its cells, and the
        // members join each row by them.
        PlanFetchStack {
            hydration: slot_hydration(registry, &selection, &[], authority)?,
            plans: vec![selection],
            selection: Some(0),
            mapping: Some(0),
            partitions: Vec::new(),
            model_slots: Vec::new(),
            schema_proof: None,
            prepared: None,
            rows: None,
            collected: Vec::new(),
            optional: Vec::new(),
            bulk: None,
        }
    } else {
        build_selected_rows(registry, &selection, &outer_slots, authority)?
    };
    for (member, descriptor, pattern) in members {
        let mut row = keyed.clone();
        row.push(member);
        let mut selected = row.clone();
        selected.sort();
        let mut stages = window.to_vec();
        stages.extend([
            Stage::Match {
                patterns: values.iter().cloned().chain([pattern]).collect(),
            },
            Stage::Select { bindings: selected },
            Stage::Distinct,
        ]);
        let index = stack.plans.len();
        let selection = rebuild(plan, stages, row, authority, None)?;
        let member_stack = build_selected_rows(
            registry,
            &selection,
            &[(member, descriptor.clone())],
            authority,
        )?;
        stack.plans.extend(member_stack.plans);
        stack.collected.push(CollectedColumn {
            binding: member,
            descriptor,
            members: index,
            hydration: member_stack.hydration,
            partitions: member_stack
                .partitions
                .into_iter()
                .map(|(i, b, types)| (index + i, b, types))
                .collect(),
        });
    }
    Ok(stack)
}

/// The bindings `patterns` read but do not bind: what a collected
/// column's `try` joins from its row.
fn free_bindings(patterns: &[QueryPattern], out: &mut BTreeSet<BindingId>) {
    let mut bound = BTreeSet::new();
    let mut read = BTreeSet::new();
    fn operand(
        operand: &type_bridge_contract::query_plan::QueryOperand,
        read: &mut BTreeSet<BindingId>,
    ) {
        if let type_bridge_contract::query_plan::QueryOperand::Binding { binding } = operand {
            read.insert(*binding);
        }
    }
    fn walk(
        patterns: &[QueryPattern],
        bound: &mut BTreeSet<BindingId>,
        read: &mut BTreeSet<BindingId>,
    ) {
        for pattern in patterns {
            match pattern {
                QueryPattern::Let { binding, expr } => {
                    bound.insert(*binding);
                    expr.visit_bindings(&mut |binding| {
                        read.insert(binding);
                    });
                }
                QueryPattern::Isa { binding, .. } => {
                    bound.insert(*binding);
                }
                QueryPattern::Iid { binding, iid } => {
                    read.insert(*binding);
                    operand(iid, read);
                }
                QueryPattern::Has {
                    attribute, owner, ..
                }
                | QueryPattern::HasType {
                    attribute, owner, ..
                } => {
                    bound.insert(*attribute);
                    read.insert(*owner);
                }
                QueryPattern::Links {
                    players, relation, ..
                } => {
                    read.insert(*relation);
                    read.extend(players.iter().map(|player| player.player()));
                }
                QueryPattern::Value { left, right, .. } => {
                    operand(left, read);
                    operand(right, read);
                }
                QueryPattern::Or { branches } => {
                    for branch in branches {
                        walk(branch, bound, read);
                    }
                }
                QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
                    walk(patterns, bound, read)
                }
                QueryPattern::Reachable { source, target, .. } => {
                    read.extend([*source, *target]);
                }
                QueryPattern::FunctionCall {
                    arguments,
                    assigned,
                    ..
                } => {
                    bound.insert(*assigned);
                    for argument in arguments {
                        operand(argument, read);
                    }
                }
            }
        }
    }
    walk(patterns, &mut bound, &mut read);
    out.extend(read.difference(&bound));
}

/// The complete-model hydration of `slots` (sorted by binding), refused
/// when a slot's matched types fall outside its descriptor's concrete
/// types. A matched type that can have no instances of its own (abstract,
/// or a relation that declares an abstract role) answers no rows of
/// itself, so only its constructible subtypes need a descriptor; TypeDB
/// answers the same read with those subtypes' instances.
fn slot_hydration(
    registry: &DescriptorRegistry,
    plan: &QueryPlan,
    slots: &[(BindingId, DescriptorId)],
    authority: &MatchRequestAdapterAuthority,
) -> Result<HydrationProjection, Diagnostic> {
    let refusal = || {
        Diagnostic::new(
            ErrorCode::PLAN_RETURNING_MODELS_SHAPE,
            "the authored plan cannot be split into a complete static model projection",
        )
    };
    let mut bindings = Vec::new();
    for (binding, descriptor) in slots {
        let declared = descriptor_id_type(descriptor.as_str())?;
        let mode = match plan.binding_types(*binding) {
            Some(types) if types.len() == 1 && types.contains(&declared) => MatchMode::Exact,
            Some(types) if !types.is_empty() => MatchMode::Subtypes,
            _ => return Err(refusal()),
        };
        bindings.push(MatchBinding {
            id: super::BindingId::new(binding.get()),
            descriptor: descriptor.clone(),
            thing_kind: match declared.kind() {
                TypeKind::Entity => ThingKind::Entity,
                TypeKind::Relation => ThingKind::Relation,
                _ => return Err(refusal()),
            },
            match_mode: mode,
        });
    }
    let metadata = MatchRequest::v1(
        MatchPlan {
            bindings,
            predicate: None,
            allowed_cross_joins: BTreeSet::new(),
        },
        MatchOperation::FetchRows {
            output: FetchShape::Positional { slots: vec![] },
            order: vec![],
            window: Window {
                offset: 0,
                limit: 1,
            },
            cardinality: RowCardinality::Complete,
        },
    );
    let hydration = build_hydration(&metadata, registry, authority.context().resolved_schema())?;
    for binding in hydration.bindings() {
        if plan.binding_types(binding.binding()).is_none_or(|types| {
            !types.iter().all(|id| {
                binding.concrete_descriptors().contains(id)
                    || authority
                        .context()
                        .resolved_schema()
                        .types()
                        .get(id)
                        .is_some_and(|model| !model.is_constructible())
            })
        }) {
            return Err(refusal());
        }
    }
    Ok(hydration)
}

/// Drop rematch conjuncts the window already proved for every selected row.
///
/// Patterns are grouped by the non-selected bindings they share. A group
/// that binds no hidden thing, witness or `let` mentions only selected
/// bindings and its own local values, so it holds for each selected tuple
/// independently of the hidden bindings the rematch enumerates; omitting it
/// leaves the rematch's selected columns and their `distinct` rows unchanged.
fn without_window_proven<'a>(
    patterns: Vec<(usize, &'a Pattern)>,
    selected: &[BindingId],
    kept: &[BindingId],
) -> Vec<(usize, &'a Pattern)> {
    let mentions = patterns
        .iter()
        .map(|(_, pattern)| {
            let mut bindings = BTreeSet::new();
            match pattern {
                Pattern::Read(pattern) => {
                    crate::query_plan_exec::referenced_bindings(pattern, &mut bindings)
                }
                Pattern::Let { binding, expr } => {
                    bindings.insert(*binding);
                    crate::query_plan_exec::expr_bindings(expr, &mut bindings);
                }
                Pattern::Iid { binding, .. } => {
                    bindings.insert(*binding);
                }
            }
            bindings.retain(|binding| !selected.contains(binding));
            bindings
        })
        .collect::<Vec<_>>();
    // Union patterns that share a non-selected binding.
    let mut group = (0..patterns.len()).collect::<Vec<_>>();
    fn root(group: &mut [usize], index: usize) -> usize {
        let mut index = index;
        while group[index] != index {
            group[index] = group[group[index]];
            index = group[index];
        }
        index
    }
    for left in 0..patterns.len() {
        for right in left + 1..patterns.len() {
            if !mentions[left].is_disjoint(&mentions[right]) {
                let (left, right) = (root(&mut group, left), root(&mut group, right));
                group[right] = left;
            }
        }
    }
    let mut needed = BTreeSet::new();
    for (index, (_, pattern)) in patterns.iter().enumerate() {
        let required = matches!(pattern, Pattern::Let { .. } | Pattern::Iid { .. })
            || matches!(pattern, Pattern::Read(QueryPattern::Isa { .. }))
            || mentions[index].iter().any(|binding| kept.contains(binding));
        if required {
            needed.insert(root(&mut group, index));
        }
    }
    patterns
        .into_iter()
        .enumerate()
        .filter(|(index, _)| needed.contains(&root(&mut group, *index)))
        .map(|(_, pattern)| pattern)
        .collect()
}

fn rebuild(
    plan: &QueryPlan,
    pipeline: Vec<Stage>,
    columns: Vec<BindingId>,
    authority: &MatchRequestAdapterAuthority,
    first_match_copy: Option<(usize, &[(usize, usize)])>,
) -> Result<QueryPlan, Diagnostic> {
    rebuild_with_bindings(
        plan,
        plan.bindings().to_vec(),
        pipeline,
        columns,
        authority,
        first_match_copy,
    )
}

fn rebuild_with_bindings(
    plan: &QueryPlan,
    bindings: Vec<AssertionBinding>,
    pipeline: Vec<Stage>,
    columns: Vec<BindingId>,
    authority: &MatchRequestAdapterAuthority,
    first_match_copy: Option<(usize, &[(usize, usize)])>,
) -> Result<QueryPlan, Diagnostic> {
    plan.derive_with_parameters(
        PlanSpec {
            bindings,
            inputs: plan.inputs().to_vec(),
            given_rows: plan.given_rows().map(<[_]>::to_vec),
            operation: Operation::Rows,
            pipeline,
            output: QueryOutput::Rows { columns },
            managed_semantics: plan.managed_semantics().clone(),
            functions: plan.functions().to_vec(),
        },
        authority.declared(),
        first_match_copy,
    )
}

/// The library's own limit, not TypeDB's: when the split selection's
/// rematch reads a given column, the window's `select` names it (see the
/// lowering), so the `distinct` there keeps rows of different given rows
/// apart that the authored plan's `distinct` merges. Only that shape would
/// answer differently; a rematch that reads no given column merges rows as
/// the authored plan does.
fn refuse_given_window(plan: &QueryPlan, mapping: &QueryPlan) -> Result<(), Diagnostic> {
    let rematch = mapping
        .pipeline()
        .iter()
        .rposition(|stage| matches!(stage, Stage::Match { .. }));
    if plan.given_rows().is_some_and(|rows| rows.len() > 1)
        && plan
            .pipeline()
            .iter()
            .any(|stage| matches!(stage, Stage::Distinct))
        && rematch
            .and_then(|stage| stage.checked_sub(1))
            .is_some_and(|before| !mapping.inputs_read_after(before).is_empty())
    {
        return Err(Diagnostic::new(
            ErrorCode::PLAN_RETURNING_MODELS_GIVEN_WINDOW,
            "splitting distinct model selections across multiple given rows is unsupported",
        ));
    }
    Ok(())
}

/// A collected column of an authored selection: the plan answering its
/// members beside each row, and their model hydration.
pub(crate) struct CollectedColumn {
    /// The collected binding, an output column of the authored plan.
    binding: BindingId,
    descriptor: DescriptorId,
    /// The member plan for a read, or the selection itself for a write.
    members: usize,
    hydration: HydrationProjection,
    partitions: Vec<super::plan_adapter::HydrationPartition>,
}

/// The models of one column proved on their own: a collected column's
/// members, or an optional column's model where the row has one.
pub struct ColumnModels {
    binding: BindingId,
    request: super::ValidatedMatchRequest,
    result: super::ValidatedMatchResult,
    /// Per selection row, the proof rows of its members, in IID order.
    rows: Vec<Vec<usize>>,
}

impl ColumnModels {
    /// The column's binding.
    pub fn binding(&self) -> BindingId {
        self.binding
    }
    /// The models' request proof.
    pub fn request(&self) -> &super::ValidatedMatchRequest {
        &self.request
    }
    /// The complete model result, one row per distinct model.
    pub fn result(&self) -> &super::ValidatedMatchResult {
        &self.result
    }
    /// The proof rows of one selection row's models, in IID order: an
    /// optional column has none where it is absent.
    pub fn members(&self, row: usize) -> &[usize] {
        self.rows.get(row).map_or(&[], Vec::as_slice)
    }
}

/// One sealed model-tuple proof and core-produced references for selection rows.
pub struct PlanFetchResult<'a> {
    selection: &'a crate::query_plan_exec::PlanAnswer,
    request: super::ValidatedMatchRequest,
    result: super::ValidatedMatchResult,
    model_bindings: Vec<BindingId>,
    model_rows: Vec<usize>,
    collections: Vec<ColumnModels>,
    optionals: Vec<ColumnModels>,
    #[cfg(test)]
    validation_count: usize,
}
/// One cell selected by an authored model/scalar tuple, borrowed from its proof.
pub enum PlanFetchCell<'a> {
    /// Already validated model proof row and slot.
    Model {
        /// Row of the shared complete-model proof.
        row: usize,
        /// Slot of that proof row.
        slot: usize,
    },
    /// Canonical scalar retained in the validated selection evidence.
    Scalar(&'a type_bridge_contract::value::CanonicalValue),
}

/// Owned proof published once for one committed authored model projection.
pub struct OwnedPlanFetchResult {
    evidence: Option<std::sync::Arc<type_bridge_contract::query_remote::StagedAnswer>>,
    columns: Vec<BindingId>,
    selection: std::sync::Arc<crate::query_plan_exec::PlanAnswer>,
    request: super::ValidatedMatchRequest,
    result: super::ValidatedMatchResult,
    model_bindings: Vec<BindingId>,
    model_rows: Vec<usize>,
    collections: Vec<ColumnModels>,
    optionals: Vec<ColumnModels>,
}
impl OwnedPlanFetchResult {
    /// The collected columns' members, in authored column order.
    pub fn collections(&self) -> &[ColumnModels] {
        &self.collections
    }
    /// The optional model columns, in authored column order. Their cells
    /// are absent from [`Self::cell`]; each row has none or one model.
    pub fn optionals(&self) -> &[ColumnModels] {
        &self.optionals
    }
    /// Original selection, preserving scalar values and duplicate rows.
    pub fn selection(&self) -> &crate::query_plan_exec::PlanAnswer {
        &self.selection
    }
    /// Share the original selection without copying rows or scalar values.
    pub fn shared_selection(&self) -> std::sync::Arc<crate::query_plan_exec::PlanAnswer> {
        std::sync::Arc::clone(&self.selection)
    }
    /// Selected bindings in authored tuple order.
    pub fn columns(&self) -> &[BindingId] {
        &self.columns
    }
    /// Number of authored row occurrences, including duplicates.
    pub fn row_count(&self) -> usize {
        self.model_rows.len()
    }
    /// Borrow a scalar or obtain a model ordinal without rejoining provider rows.
    pub fn cell(&self, row: usize, binding: BindingId) -> Option<PlanFetchCell<'_>> {
        if let Some((row, slot)) = self.model_ordinal(row, binding) {
            return Some(PlanFetchCell::Model { row, slot });
        }
        let type_bridge_contract::query_remote::StagedAnswer::Rows { rows } =
            self.evidence.as_deref()?
        else {
            return None;
        };
        let column = self
            .columns
            .iter()
            .position(|candidate| *candidate == binding)?;
        // The proof's own columns exclude lists. The staged answer of
        // a write has the lists interleaved with the scalar cells.
        match rows
            .get(row)?
            .iter()
            .filter(|cell| {
                !matches!(
                    cell,
                    type_bridge_contract::query_remote::RemoteValue::Collection { .. }
                )
            })
            .nth(column)?
        {
            type_bridge_contract::query_remote::RemoteValue::Value { value }
            | type_bridge_contract::query_remote::RemoteValue::Attribute { value, .. } => {
                Some(PlanFetchCell::Scalar(value))
            }
            _ => None,
        }
    }
    /// Shared request proof for projected model mapping.
    pub fn request(&self) -> &super::ValidatedMatchRequest {
        &self.request
    }
    /// Complete model result proof.
    pub fn result(&self) -> &super::ValidatedMatchResult {
        &self.result
    }
    /// Authored model bindings in proof-slot order.
    pub fn model_bindings(&self) -> &[BindingId] {
        &self.model_bindings
    }
    /// Selection row to proof row, including duplicate occurrences.
    pub fn model_rows(&self) -> &[usize] {
        &self.model_rows
    }
    /// Proof row and slot for one selected model occurrence.
    pub fn model_ordinal(&self, row: usize, binding: BindingId) -> Option<(usize, usize)> {
        Some((
            *self.model_rows.get(row)?,
            self.model_bindings.binary_search(&binding).ok()?,
        ))
    }
}
impl PlanFetchResult<'_> {
    pub(crate) fn into_owned(
        self,
        selection: std::sync::Arc<crate::query_plan_exec::PlanAnswer>,
    ) -> OwnedPlanFetchResult {
        debug_assert!(std::ptr::eq(self.selection, selection.as_ref()));
        OwnedPlanFetchResult {
            evidence: None,
            columns: self.model_bindings.clone(),
            selection,
            request: self.request,
            result: self.result,
            model_bindings: self.model_bindings,
            model_rows: self.model_rows,
            collections: self.collections,
            optionals: self.optionals,
        }
    }
}
impl AsRef<[QueryPlan]> for PlanFetchStack {
    fn as_ref(&self) -> &[QueryPlan] {
        self.plans()
    }
}
impl AsRef<PlanFetchStack> for PlanFetchStack {
    fn as_ref(&self) -> &PlanFetchStack {
        self
    }
}
impl PlanFetchResult<'_> {
    /// The collected columns' members, in authored column order.
    pub fn collections(&self) -> &[ColumnModels] {
        &self.collections
    }
    /// The optional model columns, in authored column order.
    pub fn optionals(&self) -> &[ColumnModels] {
        &self.optionals
    }
    /// Original scalar selection, preserving order and duplicate occurrences.
    pub fn selection(&self) -> &crate::query_plan_exec::PlanAnswer {
        self.selection
    }
    /// Dense model-tuple request proof consumed by the shared projected mapper.
    pub fn request(&self) -> &super::ValidatedMatchRequest {
        &self.request
    }
    /// Complete model tuples, validated once under the shared request proof.
    pub fn result(&self) -> &super::ValidatedMatchResult {
        &self.result
    }
    /// Authored model bindings in proof-slot order.
    pub fn model_bindings(&self) -> &[BindingId] {
        &self.model_bindings
    }
    /// Selection row to shared proof row, including repeated occurrences.
    pub fn model_rows(&self) -> &[usize] {
        &self.model_rows
    }
    #[cfg(test)]
    pub(crate) fn validation_count(&self) -> usize {
        self.validation_count
    }
    /// Core-owned proof row and slot for one selected model occurrence.
    pub fn model_ordinal(&self, row: usize, binding: BindingId) -> Option<(usize, usize)> {
        Some((
            *self.model_rows.get(row)?,
            self.model_bindings.binary_search(&binding).ok()?,
        ))
    }
}

impl PlanFetchStack {
    /// Resolve an unset statement policy to this adapter's actual static need.
    pub fn execution_limits(
        &self,
        limits: crate::QueryExecutionResourceLimits,
    ) -> crate::QueryExecutionResourceLimits {
        limits.for_read_program(
            self.plans().len(),
            self.prepared.as_ref().map_or(0, |prepared| {
                prepared
                    .entries
                    .iter()
                    .filter(|entry| entry.hydration().is_some())
                    .count()
            }),
        )
    }

    /// Validate the entire stack and publish model proofs atomically.
    pub fn resolve<'a>(
        &self,
        registry: &DescriptorRegistry,
        answers: &'a [crate::query_plan_exec::PlanAnswer],
        limits: crate::QueryExecutionResourceLimits,
    ) -> Result<PlanFetchResult<'a>, super::MatchError> {
        if self.bulk.is_some() {
            return Err(super::MatchError::new(
                ErrorCode::PLAN_BATCH_REQUIRES_STAGING,
                "bulk model proofs require the staged group path",
            ));
        }
        let normalized = self
            .plans()
            .iter()
            .zip(answers)
            .map(|(plan, answer)| {
                let wire = answer.to_staged(plan)?;
                if let type_bridge_contract::query_remote::StagedAnswer::Documents { documents } =
                    &wire
                {
                    if let Some(expected) = plan.standalone_entity_rows() {
                        expected.correlate_proof(documents)?;
                    }
                } else {
                    wire.validate_for(plan)?;
                }
                Ok(wire)
            })
            .collect::<Result<Vec<_>, Diagnostic>>()
            .map_err(|error| {
                super::selected_result_executor::released_plan_execution_error(&error)
            })?;
        self.resolve_verified(
            registry,
            &answers.iter().collect::<Vec<_>>(),
            &normalized.iter().collect::<Vec<_>>(),
            limits,
        )
    }

    pub(crate) fn resolve_verified<'a>(
        &self,
        registry: &DescriptorRegistry,
        answers: &[&'a crate::query_plan_exec::PlanAnswer],
        normalized: &[&type_bridge_contract::query_remote::StagedAnswer],
        limits: crate::QueryExecutionResourceLimits,
    ) -> Result<PlanFetchResult<'a>, super::MatchError> {
        let fail = |error| super::selected_result_executor::released_plan_execution_error(&error);
        self.meter_verified(answers, normalized, limits)
            .map_err(fail)?;
        self.check_schema(registry)?;
        if self.mapping.is_none()
            && self.selection.is_none()
            && self.selection_plan().fetch_document_shape().is_some()
        {
            if answers.len() != 1 {
                return Err(super::MatchError::new(
                    ErrorCode::QUERY_PLAN_RESULT_STACK,
                    "single model fetch requires one answer",
                ));
            }
            let crate::query_plan_exec::PlanAnswer::Documents(documents) = &answers[0] else {
                return Err(super::MatchError::new(
                    ErrorCode::QUERY_PLAN_RESULT_DOCUMENTS,
                    "single model fetch did not return documents",
                ));
            };
            return self.resolve_single(registry, answers[0], documents, limits);
        }
        self.resolve_inner(registry, answers, normalized, limits)
            .map_err(|error| super::selected_result_executor::released_plan_execution_error(&error))
    }

    fn check_schema(&self, registry: &DescriptorRegistry) -> Result<(), super::MatchError> {
        if let Some((roots, expected)) = &self.schema_proof {
            let actual = registry.request_relevant_fingerprint(roots).map_err(|_| {
                super::MatchError::new(
                    ErrorCode::STALE_SCHEMA,
                    "model descriptors changed after plan construction",
                )
            })?;
            if &actual != expected {
                return Err(super::MatchError::new(
                    ErrorCode::STALE_SCHEMA,
                    "model descriptors changed after plan construction",
                )
                .with_detail("expected", expected.as_str())
                .with_detail("actual", actual.as_str()));
            }
        }
        Ok(())
    }

    fn resolve_single<'a>(
        &self,
        registry: &DescriptorRegistry,
        answer: &'a crate::query_plan_exec::PlanAnswer,
        documents: &[serde_json::Value],
        limits: crate::QueryExecutionResourceLimits,
    ) -> Result<PlanFetchResult<'a>, super::MatchError> {
        let (request, result) =
            super::result_validation::validated_match_result_from_verified_plan(
                registry,
                self.selection_plan(),
                documents,
                &self.model_slots[0].1,
                limits,
            )?;
        let super::MatchResult::Rows { rows } = result.for_request(&request)? else {
            unreachable!("single fetch model result")
        };
        if documents.len() != rows.len() {
            return Err(super::MatchError::new(
                ErrorCode::QUERY_PLAN_RESULT_DOCUMENTS,
                "single model fetch documents do not match their models",
            ));
        }
        Ok(PlanFetchResult {
            selection: answer,
            request,
            result,
            model_bindings: vec![self.model_slots[0].0],
            model_rows: (0..documents.len()).collect(),
            collections: Vec::new(),
            optionals: Vec::new(),
            #[cfg(test)]
            validation_count: 1,
        })
    }

    pub(crate) fn resolve_group(
        &self,
        registry: &DescriptorRegistry,
        answers: &[std::sync::Arc<crate::query_plan_exec::PlanAnswer>],
        evidence: &[std::sync::Arc<type_bridge_contract::query_remote::StagedAnswer>],
        correlations: &[Option<&type_bridge_contract::query_plan::BulkCorrelation>],
        limits: crate::QueryExecutionResourceLimits,
    ) -> Result<OwnedPlanFetchResult, super::MatchError> {
        let references = answers
            .iter()
            .map(|answer| answer.as_ref())
            .collect::<Vec<_>>();
        let normalized = evidence
            .iter()
            .map(|wire| wire.as_ref())
            .collect::<Vec<_>>();
        if let Some(plans) = &self.bulk {
            let fail =
                |error| super::selected_result_executor::released_plan_execution_error(&error);
            self.meter_verified(&references, &normalized, limits)
                .map_err(fail)?;
            self.check_schema(registry)?;
            let merged = crate::query_plan_exec::merge_plan_answers(plans, answers, correlations)
                .map_err(fail)?;
            let crate::query_plan_exec::PlanAnswer::Documents(documents) = merged.as_ref() else {
                unreachable!("model bulk retains a document projection")
            };
            let proof = self.resolve_single(registry, merged.as_ref(), documents, limits)?;
            return Ok(proof.into_owned(std::sync::Arc::clone(&merged)));
        }
        let proof = self.resolve_verified(registry, &references, &normalized, limits)?;
        let mut owned =
            proof.into_owned(std::sync::Arc::clone(&answers[self.selection.unwrap_or(0)]));
        if let Some(index) = self.selection {
            owned.evidence = Some(std::sync::Arc::clone(&evidence[index]));
            if let QueryOutput::Rows { columns } = self.selection_plan().output() {
                owned.columns = columns
                    .iter()
                    .filter(|id| !self.selection_plan().collected_bindings().contains(id))
                    .copied()
                    .collect();
            }
        }
        if let Some(rows) = &self.rows
            && !(rows.min as usize..=rows.max as usize).contains(&owned.row_count())
        {
            return Err(super::MatchError::new(
                ErrorCode::QUERY_MODEL_EXACTLY_ONE,
                "The query did not select exactly one result",
            )
            .with_detail("actual", owned.row_count() as u64));
        }
        Ok(owned)
    }

    fn meter_verified(
        &self,
        answers: &[&crate::query_plan_exec::PlanAnswer],
        normalized: &[&type_bridge_contract::query_remote::StagedAnswer],
        limits: crate::QueryExecutionResourceLimits,
    ) -> Result<(), Diagnostic> {
        use crate::query_plan_exec::PlanAnswer;
        if answers.len() != self.plans().len() || normalized.len() != answers.len() {
            return Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_RESULT_STACK,
                "model fetch answer count differs from its plans",
            ));
        }
        let cancel = crate::session::backend::AnswerCancellation::default();
        let answer_limits = crate::query_plan_exec::plan_answer_limits(
            limits,
            &cancel,
            crate::QueryExecutionDeadline::for_limits(limits),
        )
        .map_err(|error| budget_failure(error, limits))?;
        let mut bytes = crate::answer_meter::AnswerMeter::new(&answer_limits.answer);
        let mut meter = crate::answer_meter::PlanMeter::new(&answer_limits);
        for (answer, wire) in answers.iter().zip(normalized) {
            if let PlanAnswer::Rows(values) | PlanAnswer::Documents(values) = answer {
                for value in values {
                    bytes
                        .accept_value(value)
                        .map_err(|error| budget_failure(error, limits))?;
                }
            }
            meter
                .accept(wire)
                .map_err(|error| budget_failure(error, limits))?;
        }
        Ok(())
    }

    /// The members of each collected column beside each selection row,
    /// proved as models of their own. The answer meter bounds them: every
    /// cell the stack's plans answer counts against `collection_members`.
    #[allow(clippy::too_many_arguments)]
    fn collections(
        &self,
        registry: &DescriptorRegistry,
        answers: &[&crate::query_plan_exec::PlanAnswer],
        normalized: &[&type_bridge_contract::query_remote::StagedAnswer],
        columns: &[BindingId],
        selected: &[Vec<type_bridge_contract::query_remote::RemoteValue>],
        reply_limits: type_bridge_contract::query_model_limits::ModelReplyDecodeLimits,
        limits: crate::QueryExecutionResourceLimits,
    ) -> Result<Vec<ColumnModels>, Diagnostic> {
        use super::plan_hydration::{
            GraphBuilder, HydrationAuthority, insert_hydration_partitions,
        };
        use type_bridge_contract::query_remote::{RemoteValue, StagedAnswer};
        let fail = || {
            Diagnostic::new(
                ErrorCode::QUERY_PLAN_RESULT_WINDOW,
                "model projection evidence does not match its authored selection",
            )
        };
        let shared = |error| match error {
            crate::error::PlanExecutionError::Validation(error) => error,
            crate::error::PlanExecutionError::Provider(_) => fail(),
        };
        let key = |values: &[RemoteValue]| serde_json::to_string(values).map_err(|_| fail());
        let mut proofs = Vec::with_capacity(self.collected.len());
        for column in &self.collected {
            let StagedAnswer::Rows { rows } = normalized[column.members] else {
                return Err(fail());
            };
            let authority = HydrationAuthority::new(&column.hydration).map_err(shared)?;
            let concrete = authority
                .binding(column.binding.get())
                .map_err(shared)?
                .concrete_descriptors()
                .to_vec();
            // One group of distinct members per row. A list returned
            // directly by the write belongs to that occurrence even if
            // another row has the same scalar values.
            let mut types = BTreeMap::new();
            let mut groups: Vec<BTreeSet<String>> = Vec::new();
            let mut add = |members: &mut BTreeSet<String>, iid: &String, type_id: &TypeId| {
                if !concrete.contains(type_id)
                    || types
                        .insert(iid.clone(), type_id.clone())
                        .is_some_and(|old| old != *type_id)
                {
                    return Err(fail());
                }
                members.insert(iid.clone());
                Ok(())
            };
            let indices = if Some(column.members) == self.selection {
                let at = columns
                    .iter()
                    .position(|id| *id == column.binding)
                    .ok_or_else(fail)?;
                for row in rows {
                    let Some(RemoteValue::Collection { members }) = row.get(at) else {
                        return Err(fail());
                    };
                    let mut group = BTreeSet::new();
                    for member in members {
                        add(&mut group, &member.iid, &member.type_id)?;
                    }
                    groups.push(group);
                }
                (0..groups.len()).collect::<Vec<_>>()
            } else {
                // Separate read plans join the distinct outer cells.
                let mut by_row = BTreeMap::new();
                for row in rows {
                    let (member, cells) = row.split_last().ok_or_else(fail)?;
                    if cells.len() != columns.len() {
                        return Err(fail());
                    }
                    let index = by_row.entry(key(cells)?).or_insert_with(|| {
                        groups.push(BTreeSet::new());
                        groups.len() - 1
                    });
                    match member {
                        RemoteValue::Thing { iid, type_id } => {
                            add(&mut groups[*index], iid, type_id)?
                        }
                        RemoteValue::Absent => {}
                        _ => return Err(fail()),
                    }
                }
                let indices = selected
                    .iter()
                    .map(|row| by_row.get(&key(row)?).copied().ok_or_else(fail))
                    .collect::<Result<Vec<_>, _>>()?;
                if indices.iter().copied().collect::<BTreeSet<_>>().len() != by_row.len() {
                    return Err(fail());
                }
                indices
            };
            let mut graph = GraphBuilder::new(reply_limits);
            for (_, concrete, actual) in insert_hydration_partitions(
                &mut graph,
                &authority,
                &column.partitions,
                self.plans(),
                answers,
            )
            .map_err(shared)?
            {
                let actual = actual.into_iter().collect::<BTreeSet<_>>();
                let fetched = types
                    .iter()
                    .filter(|(_, ty)| concrete.contains(ty))
                    .map(|(iid, _)| iid.clone())
                    .collect::<BTreeSet<_>>();
                if actual != fetched {
                    return Err(fail());
                }
            }
            let tuples = types.keys().map(|iid| vec![iid.clone()]).collect();
            let (request, result) = tuple_proof(
                registry,
                &[(column.binding, column.descriptor.clone())],
                graph,
                &tuples,
                self.selection_plan().limits(),
                limits,
            )?;
            let ordinal: BTreeMap<&String, usize> = types
                .keys()
                .enumerate()
                .map(|(index, iid)| (iid, index))
                .collect();
            let rows = indices
                .into_iter()
                .map(|i| groups[i].iter().map(|iid| ordinal[iid]).collect())
                .collect();
            proofs.push(ColumnModels {
                binding: column.binding,
                request,
                result,
                rows,
            });
        }
        Ok(proofs)
    }

    fn resolve_inner<'a>(
        &self,
        registry: &DescriptorRegistry,
        answers: &[&'a crate::query_plan_exec::PlanAnswer],
        normalized: &[&type_bridge_contract::query_remote::StagedAnswer],
        limits: crate::QueryExecutionResourceLimits,
    ) -> Result<PlanFetchResult<'a>, Diagnostic> {
        use super::plan_hydration::{
            GraphBuilder, HydrationAuthority, insert_hydration_partitions,
        };
        use type_bridge_contract::query_model_limits::ModelReplyDecodeLimits;
        use type_bridge_contract::query_remote::RemoteValue;
        use type_bridge_contract::query_remote::StagedAnswer;
        let fail = || {
            Diagnostic::new(
                ErrorCode::QUERY_PLAN_RESULT_WINDOW,
                "model projection evidence does not match its authored selection",
            )
        };
        let shared = |error| match error {
            crate::error::PlanExecutionError::Validation(error) => error,
            crate::error::PlanExecutionError::Provider(_) => fail(),
        };
        let index = self.selection.ok_or_else(fail)?;
        let selection = answers[index];
        let StagedAnswer::Rows { rows: selected } = &normalized[index] else {
            return Err(fail());
        };
        let QueryOutput::Rows { columns } = self.selection_plan().output() else {
            return Err(fail());
        };
        let mapping_index = self.mapping.ok_or_else(fail)?;
        let mapping_plan = &self.plans()[mapping_index];
        let StagedAnswer::Rows { rows: mapping } = &normalized[mapping_index] else {
            return Err(fail());
        };
        let QueryOutput::Rows {
            columns: mapping_columns,
        } = mapping_plan.output()
        else {
            return Err(fail());
        };
        if mapping_index != index {
            let key = |values: &[RemoteValue]| serde_json::to_string(values).map_err(|_| fail());
            let expected = selected
                .iter()
                .map(|row| key(row))
                .collect::<Result<BTreeSet<_>, _>>()?;
            let actual = mapping
                .iter()
                .map(|row| {
                    columns
                        .iter()
                        .map(|column| {
                            mapping_columns
                                .iter()
                                .position(|candidate| candidate == column)
                                .and_then(|index| row.get(index))
                                .cloned()
                                .ok_or_else(fail)
                        })
                        .collect::<Result<Vec<_>, _>>()
                        .and_then(|values| key(&values))
                })
                .collect::<Result<BTreeSet<_>, _>>()?;
            if expected != actual {
                return Err(fail());
            }
        }
        let authority = HydrationAuthority::new(&self.hydration).map_err(shared)?;
        let reply_limits = ModelReplyDecodeLimits {
            max_bytes: limits.bytes,
            max_items: limits.items,
            max_graph_nodes: limits.graph_nodes,
            max_attribute_values: limits.attribute_values,
            max_collection_members: limits.collection_members,
            max_role_players: limits.role_players,
        };
        let optional = &self.optional;
        // The rows' IIDs of `binding`, checked against its partitions'
        // documents; an optional column may be absent in a row.
        let check = |binding: BindingId,
                     concrete: &[TypeId],
                     actual: Vec<String>|
         -> Result<(), Diagnostic> {
            let expected = mapping
                .iter()
                .map(|row| {
                    let position = mapping_columns
                        .iter()
                        .position(|candidate| *candidate == binding)
                        .ok_or_else(fail)?;
                    match row.get(position) {
                        Some(RemoteValue::Thing { iid, type_id }) if concrete.contains(type_id) => {
                            Ok(Some(iid.clone()))
                        }
                        Some(RemoteValue::Thing { type_id, .. })
                            if authority
                                .binding(binding.get())
                                .map_err(shared)?
                                .concrete_descriptors()
                                .contains(type_id) =>
                        {
                            Ok(None)
                        }
                        Some(RemoteValue::Absent) if optional.contains(&binding) => Ok(None),
                        _ => Err(fail()),
                    }
                })
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .flatten()
                .collect::<BTreeSet<_>>();
            if expected != actual.into_iter().collect::<BTreeSet<_>>() {
                return Err(fail());
            }
            Ok(())
        };
        let partitions_of = |optional_binding: Option<BindingId>| {
            self.partitions
                .iter()
                .filter(|(_, binding, _)| match optional_binding {
                    Some(column) => *binding == column,
                    None => !optional.contains(binding),
                })
                .cloned()
                .collect::<Vec<_>>()
        };
        let mut graph = GraphBuilder::new(reply_limits);
        let required_partitions = partitions_of(None);
        for (binding, concrete, actual) in insert_hydration_partitions(
            &mut graph,
            &authority,
            &required_partitions,
            self.plans(),
            answers,
        )
        .map_err(shared)?
        {
            check(binding, concrete, actual)?;
        }
        let required: Vec<(BindingId, DescriptorId)> = self
            .model_slots
            .iter()
            .filter(|(binding, _)| !optional.contains(binding))
            .cloned()
            .collect();
        let positions = required
            .iter()
            .map(|(binding, _)| {
                columns
                    .iter()
                    .position(|candidate| candidate == binding)
                    .ok_or_else(fail)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let selected_tuples = selected
            .iter()
            .map(|row| {
                positions
                    .iter()
                    .zip(&required)
                    .map(|(position, (binding, _))| match row.get(*position) {
                        Some(RemoteValue::Thing { iid, type_id })
                            if authority
                                .binding(binding.get())
                                .map_err(shared)?
                                .concrete_descriptors()
                                .contains(type_id) =>
                        {
                            Ok(iid.clone())
                        }
                        _ => Err(fail()),
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        let tuples = selected_tuples.iter().cloned().collect::<BTreeSet<_>>();
        // Rows of optional models or values alone share no model: their
        // proof is an empty one over the first optional or collected
        // column, as a proof needs a slot, and each row's cells come from
        // the selection and the columns' own proofs.
        let (request, result) = if required.is_empty() {
            let anchor = self
                .model_slots
                .first()
                .cloned()
                .or_else(|| {
                    let column = self.collected.first()?;
                    Some((column.binding, column.descriptor.clone()))
                })
                .ok_or_else(fail)?;
            tuple_proof(
                registry,
                &[anchor],
                GraphBuilder::new(reply_limits),
                &BTreeSet::new(),
                self.selection_plan().limits(),
                limits,
            )?
        } else {
            tuple_proof(
                registry,
                &required,
                graph,
                &tuples,
                self.selection_plan().limits(),
                limits,
            )?
        };
        // Each optional column: its model per row, or none, proved alone.
        let mut optionals = Vec::with_capacity(optional.len());
        for (binding, descriptor) in self
            .model_slots
            .iter()
            .filter(|(binding, _)| optional.contains(binding))
        {
            let position = columns
                .iter()
                .position(|candidate| candidate == binding)
                .ok_or_else(fail)?;
            let present = selected
                .iter()
                .map(|row| match row.get(position) {
                    Some(RemoteValue::Thing { iid, type_id })
                        if authority
                            .binding(binding.get())
                            .map_err(shared)?
                            .concrete_descriptors()
                            .contains(type_id) =>
                    {
                        Ok(Some(iid.clone()))
                    }
                    Some(RemoteValue::Absent) => Ok(None),
                    _ => Err(fail()),
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            let mut graph = GraphBuilder::new(reply_limits);
            for (binding, concrete, actual) in insert_hydration_partitions(
                &mut graph,
                &authority,
                &partitions_of(Some(*binding)),
                self.plans(),
                answers,
            )
            .map_err(shared)?
            {
                check(binding, concrete, actual)?;
            }
            let iids: BTreeSet<String> = present.iter().flatten().cloned().collect();
            let tuples = iids.iter().map(|iid| vec![iid.clone()]).collect();
            let (request, result) = tuple_proof(
                registry,
                &[(*binding, descriptor.clone())],
                graph,
                &tuples,
                self.selection_plan().limits(),
                limits,
            )?;
            let ordinal: BTreeMap<&String, usize> = iids
                .iter()
                .enumerate()
                .map(|(index, iid)| (iid, index))
                .collect();
            optionals.push(ColumnModels {
                binding: *binding,
                request,
                result,
                rows: present
                    .iter()
                    .map(|iid| iid.iter().map(|iid| ordinal[iid]).collect())
                    .collect(),
            });
        }
        let collections = self.collections(
            registry,
            answers,
            normalized,
            columns,
            selected,
            reply_limits,
            limits,
        )?;
        let ordinals = tuples
            .into_iter()
            .enumerate()
            .map(|(index, tuple)| (tuple, index))
            .collect::<BTreeMap<_, _>>();
        let model_rows = selected_tuples
            .iter()
            .map(|tuple| ordinals.get(tuple).copied().ok_or_else(fail))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PlanFetchResult {
            selection,
            request,
            result,
            model_bindings: required.iter().map(|(binding, _)| *binding).collect(),
            model_rows,
            collections,
            optionals,
            #[cfg(test)]
            validation_count: normalized.len(),
        })
    }
}

/// The shared model proof of distinct IID `tuples` over `model_slots`,
/// hydrated from `graph`.
fn tuple_proof(
    registry: &DescriptorRegistry,
    model_slots: &[(BindingId, DescriptorId)],
    graph: super::plan_hydration::GraphBuilder,
    tuples: &BTreeSet<Vec<String>>,
    plan_limits: type_bridge_contract::limits::QueryLimits,
    limits: crate::QueryExecutionResourceLimits,
) -> Result<(super::ValidatedMatchRequest, super::ValidatedMatchResult), Diagnostic> {
    use type_bridge_contract::query_model_evidence::ModelOutcome;
    use type_bridge_contract::query_model_evidence::{HydratedRow, HydrationSlot};
    let fail = || {
        Diagnostic::new(
            ErrorCode::QUERY_PLAN_RESULT_WINDOW,
            "model projection evidence does not match its authored selection",
        )
    };
    let shared = |error| match error {
        crate::error::PlanExecutionError::Validation(error) => error,
        crate::error::PlanExecutionError::Provider(_) => fail(),
    };
    let roots = tuples.iter().flatten().cloned().collect::<BTreeSet<_>>();
    let finished = graph.finish(&roots).map_err(shared)?;
    let declared = model_slots
        .iter()
        .map(|(_, descriptor)| descriptor_id_type(descriptor.as_str()))
        .collect::<Result<Vec<_>, _>>()?;
    let rows = tuples
        .iter()
        .map(|tuple| {
            tuple
                .iter()
                .zip(&declared)
                .map(|(iid, declared)| {
                    finished
                        .reference(declared, iid)
                        .map(|value| HydrationSlot::Singular { value })
                })
                .collect::<Result<Vec<_>, _>>()
                .map(HydratedRow::new)
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(shared)?;
    let dense =
        |index| super::BindingId::new(u16::try_from(index).expect("validated model slot range"));
    let mut cross_joins = BTreeSet::new();
    for left in 0..model_slots.len() {
        for right in left + 1..model_slots.len() {
            cross_joins.insert(super::BindingPair::new(dense(left), dense(right)));
        }
    }
    let bindings = model_slots
        .iter()
        .zip(&declared)
        .enumerate()
        .map(|(index, ((_, descriptor), declared))| MatchBinding {
            id: dense(index),
            descriptor: descriptor.clone(),
            thing_kind: if declared.kind() == TypeKind::Entity {
                ThingKind::Entity
            } else {
                ThingKind::Relation
            },
            match_mode: MatchMode::Subtypes,
        })
        .collect();
    let request = super::validate_match_request_with_limits(
        registry,
        MatchRequest::v1(
            MatchPlan {
                bindings,
                predicate: None,
                allowed_cross_joins: cross_joins,
            },
            MatchOperation::FetchRows {
                output: FetchShape::Positional {
                    slots: (0..model_slots.len())
                        .map(|index| super::FetchSlot::One {
                            binding: dense(index),
                        })
                        .collect(),
                },
                order: vec![],
                window: Window {
                    offset: 0,
                    limit: limits.items.max(1),
                },
                cardinality: RowCardinality::Complete,
            },
        ),
        plan_limits,
    )
    .map_err(|_| fail())?;
    let result = super::result_validation::validated_match_result_from_outcome(
        registry,
        &request,
        ModelOutcome::HydratedRows {
            graph: finished.graph,
            rows,
        },
    )
    .map_err(|_| fail())?;
    Ok((request, result))
}

fn build_single_fetch(
    registry: &DescriptorRegistry,
    plan: &QueryPlan,
    model_slots: &[(BindingId, DescriptorId)],
    authority: &MatchRequestAdapterAuthority,
) -> Result<PlanFetchStack, Diagnostic> {
    let failure = || {
        Diagnostic::new(
            if plan.writes() {
                ErrorCode::PLAN_RETURNING_MODELS_AFTER_WRITE
            } else {
                ErrorCode::PLAN_RETURNING_MODELS_SHAPE
            },
            "model projection requires one complete model-only terminal fetch",
        )
    };
    let [(binding, descriptor)] = model_slots else {
        return Err(failure());
    };
    if plan.managed_semantics()
        != authority
            .context()
            .managed_state()
            .managed_semantic_schema()
    {
        return Err(failure());
    }
    let document = plan
        .pipeline()
        .iter()
        .find_map(|stage| match stage {
            Stage::Fetch(document) => Some(document),
            _ => None,
        })
        .ok_or_else(failure)?;
    if document.thing != *binding {
        return Err(failure());
    }
    let declared = descriptor_id_type(descriptor.as_str())?;
    let metadata = MatchRequest::v1(
        MatchPlan {
            bindings: vec![MatchBinding {
                id: super::BindingId::new(binding.get()),
                descriptor: descriptor.clone(),
                thing_kind: match declared.kind() {
                    TypeKind::Entity => ThingKind::Entity,
                    TypeKind::Relation => ThingKind::Relation,
                    _ => return Err(failure()),
                },
                match_mode: MatchMode::Subtypes,
            }],
            predicate: None,
            allowed_cross_joins: BTreeSet::new(),
        },
        MatchOperation::FetchRows {
            output: FetchShape::Positional { slots: vec![] },
            order: vec![],
            window: Window {
                offset: 0,
                limit: 1,
            },
            cardinality: RowCardinality::Complete,
        },
    );
    let hydration = build_hydration(&metadata, registry, authority.context().resolved_schema())?;
    let shape = plan.fetch_document_shape().ok_or_else(failure)?;
    if shape.type_labels().next().is_none()
        && plan.binding_types(*binding).is_none_or(|types| {
            types.iter().any(|id| {
                id != &declared && !hydration.bindings()[0].concrete_descriptors().contains(id)
            })
        })
    {
        return Err(failure());
    }
    for label in shape.type_labels() {
        let concrete = hydration.bindings()[0]
            .concrete_descriptors()
            .iter()
            .find(|id| id.label().as_str() == label)
            .ok_or_else(failure)?;
        let descriptor = hydration
            .descriptors()
            .iter()
            .find(|descriptor| descriptor.descriptor() == concrete)
            .ok_or_else(failure)?;
        if let Some(role) = descriptor.roles().iter().find(|role| {
            !document
                .roles
                .iter()
                .any(|actual| super::plan_hydration::answers_role(role, actual))
        }) {
            if plan.writes()
                && !role
                    .reference_roles()
                    .iter()
                    .any(|reference| reference.declaring_relation() == declared.label())
            {
                return Err(Diagnostic::new(
                    ErrorCode::PLAN_RETURNING_MODELS_AFTER_WRITE,
                    format!(
                        "relation subtype '{label}' has role '{}' outside the fetch through '{}'. Count the write or read the models in the next statement of the transaction",
                        role.role().label().as_str(),
                        declared.label().as_str(),
                    ),
                ));
            }
            return Err(failure());
        }
        // A single fetch can include lists for several relation types.
        // Each concrete model still needs exactly one list per effective role.
        if shape.role_count_for(label) != descriptor.roles().len() {
            return Err(failure());
        }
    }
    Ok(PlanFetchStack {
        plans: vec![plan.clone()],
        selection: None,
        mapping: None,
        partitions: vec![],
        hydration,
        model_slots: model_slots.to_vec(),
        schema_proof: None,
        prepared: None,
        rows: None,
        collected: Vec::new(),
        optional: Vec::new(),
        bulk: None,
    })
}

/// Fetch the declared roles plus the effective roles added by
/// concrete subtypes still in scope when a step returns a relation.
pub(crate) fn model_document_roles(
    registry: &DescriptorRegistry,
    authority: &MatchRequestAdapterAuthority,
    declared: &TypeId,
    builder: &type_bridge_contract::query_plan::PlanBuilder,
    binding: BindingId,
) -> Result<Vec<type_bridge_contract::id::RoleId>, Diagnostic> {
    let thing_kind = match declared.kind() {
        TypeKind::Entity => return Ok(Vec::new()),
        TypeKind::Relation => ThingKind::Relation,
        _ => {
            return Err(Diagnostic::new(
                ErrorCode::PLAN_RETURNING_MODELS_SHAPE,
                "the written thing has no complete model in the registry",
            ));
        }
    };
    let candidates = builder.step_model_types(authority.declared(), binding)?;
    let include_subtypes = candidates.iter().any(|id| id != declared);
    let metadata = MatchRequest::v1(
        MatchPlan {
            bindings: vec![MatchBinding {
                id: super::BindingId::new(0),
                descriptor: crate::step_program::descriptor(declared),
                thing_kind,
                match_mode: if include_subtypes {
                    MatchMode::Subtypes
                } else {
                    MatchMode::Exact
                },
            }],
            predicate: None,
            allowed_cross_joins: BTreeSet::new(),
        },
        MatchOperation::FetchRows {
            output: FetchShape::Positional { slots: vec![] },
            order: vec![],
            window: Window {
                offset: 0,
                limit: 1,
            },
            cardinality: RowCardinality::Complete,
        },
    );
    let hydration = build_hydration(&metadata, registry, authority.context().resolved_schema())?;
    let descriptor = |id: &TypeId| {
        hydration
            .descriptors()
            .iter()
            .find(|model| model.descriptor() == id)
            .ok_or_else(|| {
                Diagnostic::new(
                    ErrorCode::PLAN_RETURNING_MODELS_AFTER_WRITE,
                    "a write through an abstract relation cannot return models",
                )
            })
    };
    let mut listed = super::descriptor_plan::document_roles(descriptor(declared)?, authority)?;
    // The role subquery is scoped to its declaring type. A subtype can add
    // a role or specialize an inherited one, which the parent token already reads.
    for id in hydration.bindings()[0].concrete_descriptors() {
        if id == declared || !candidates.contains(id) {
            continue;
        }
        let model = descriptor(id)?;
        let roles = super::descriptor_plan::document_roles(model, authority)?;
        for (role, token) in model.roles().iter().zip(roles) {
            if !listed
                .iter()
                .any(|actual| super::plan_hydration::answers_role(role, actual))
            {
                listed.push(token);
            }
        }
    }
    Ok(listed)
}

pub(crate) struct FetchPrefix<'a> {
    pub(crate) source: &'a QueryPlan,
    pub(crate) stages: &'a [Stage],
    pub(crate) rematch: &'a [Pattern],
    pub(crate) origins: &'a [(usize, usize)],
    pub(crate) baseline: Option<BindingId>,
}
fn unique_partition_iids(
    source: &QueryPlan,
    pipeline: &mut Vec<Stage>,
    binding: BindingId,
) -> Result<Vec<AssertionBinding>, Diagnostic> {
    use type_bridge_contract::query_plan::{ReduceAssignment, Reducer};
    let exhausted = || {
        Diagnostic::new(
            ErrorCode::PLAN_RETURNING_MODELS_BINDING_LIMIT,
            "partition IID grouping exceeds the native binding ceiling",
        )
    };
    if source.bindings().len() >= source.limits().structural.bindings {
        return Err(exhausted());
    }
    let count = u16::try_from(source.bindings().len())
        .ok()
        .and_then(|id| BindingId::new(id).ok())
        .ok_or_else(exhausted)?;
    let mut name = "model_partition_count".to_owned();
    while source
        .bindings()
        .iter()
        .any(|binding| binding.variable().as_str() == name)
        || source
            .inputs()
            .iter()
            .any(|input| input.public_name().as_str() == name)
    {
        name.push('x');
    }
    let mut bindings = source.bindings().to_vec();
    bindings.push(AssertionBinding::new(count, QueryVariable::new(name)?));
    // On TypeDB 3.16.0-rc0 a second distinct before fetch can keep all
    // four pairs in a window over given inputs even after selecting one
    // side. Grouping by that side returns one document per IID.
    pipeline.push(Stage::Reduce {
        assignments: vec![ReduceAssignment::new(count, Reducer::Count, None)],
        groups: vec![binding],
    });
    Ok(bindings)
}

fn same_hydration_fields(
    left: &type_bridge_contract::query_plan::HydrationDescriptor,
    right: &type_bridge_contract::query_plan::HydrationDescriptor,
) -> bool {
    left.fields().len() == right.fields().len()
        && left
            .fields()
            .iter()
            .zip(right.fields())
            .all(|(left, right)| {
                left.alias() == right.alias()
                    && left.attribute() == right.attribute()
                    && left.value_type() == right.value_type()
                    && left.cardinality() == right.cardinality()
                    && left.ordered() == right.ordered()
                    && left.distinct() == right.distinct()
                    && left.unique() == right.unique()
            })
}

pub(crate) fn append_hydration_partitions(
    prefix: FetchPrefix<'_>,
    bindings: &[type_bridge_contract::query_plan::HydrationBinding],
    hydration: &HydrationProjection,
    authority: &MatchRequestAdapterAuthority,
    plans: &mut Vec<QueryPlan>,
) -> Result<Vec<super::plan_adapter::HydrationPartition>, Diagnostic> {
    let mut partitions = Vec::new();
    for binding in bindings {
        let mut groups: Vec<(
            Vec<TypeId>,
            &type_bridge_contract::query_plan::HydrationDescriptor,
            Vec<type_bridge_contract::id::RoleId>,
        )> = Vec::new();
        for concrete in binding.concrete_descriptors() {
            if prefix
                .source
                .binding_types(binding.binding())
                .is_some_and(|types| !types.contains(concrete))
            {
                continue;
            }
            let descriptor = hydration
                .descriptors()
                .iter()
                .find(|descriptor| descriptor.descriptor() == concrete)
                .ok_or_else(|| {
                    Diagnostic::new(
                        ErrorCode::PLAN_RETURNING_MODELS_DESCRIPTOR,
                        "fetch partition has no descriptor authority",
                    )
                })?;
            let roles = super::descriptor_plan::document_roles(descriptor, authority)?;
            if let Some((types, _, _)) = groups.iter_mut().find(|(_, other, listed)| {
                listed.as_slice() == roles.as_slice() && same_hydration_fields(other, descriptor)
            }) {
                types.push(concrete.clone());
            } else {
                groups.push((vec![concrete.clone()], descriptor, roles));
            }
        }
        for (concretes, _, roles) in groups {
            let mut pipeline = prefix.stages.to_vec();
            if !pipeline.is_empty()
                && !pipeline
                    .iter()
                    .any(|stage| matches!(stage, Stage::Distinct))
            {
                pipeline.push(Stage::Distinct);
            }
            let mut patterns = if prefix.baseline == Some(binding.binding()) {
                vec![]
            } else {
                prefix.rematch.to_vec()
            };
            let mut types = concretes
                .iter()
                .map(|concrete| QueryPattern::Isa {
                    binding: binding.binding(),
                    type_id: concrete.clone(),
                    include_subtypes: false,
                })
                .collect::<Vec<_>>();
            patterns.push(
                if types.len() == 1 {
                    types.pop().unwrap()
                } else {
                    QueryPattern::Or {
                        branches: types.into_iter().map(|pattern| vec![pattern]).collect(),
                    }
                }
                .into(),
            );
            let rematch_stage = pipeline.len();
            pipeline.push(Stage::Match { patterns });
            let bindings = if prefix.baseline != Some(binding.binding()) {
                unique_partition_iids(prefix.source, &mut pipeline, binding.binding())?
            } else {
                prefix.source.bindings().to_vec()
            };
            let build = |roles: &[type_bridge_contract::id::RoleId]| {
                let mut stages = pipeline.clone();
                stages.push(Stage::Fetch(ThingDocument::new(
                    binding.binding(),
                    roles.to_vec(),
                )));
                let copy = (prefix.baseline != Some(binding.binding()))
                    .then_some((rematch_stage, prefix.origins));
                rebuild_with_bindings(
                    prefix.source,
                    bindings.clone(),
                    stages,
                    vec![],
                    authority,
                    copy,
                )
            };
            let mut remaining = roles.as_slice();
            loop {
                let (fetch, count) = match build(remaining) {
                    Ok(fetch) => (fetch, remaining.len()),
                    Err(error)
                        if error.code().as_str() == "query_plan_write_term_limit"
                            && remaining.len() > 1 =>
                    {
                        // Validation measures all effective limits; pack the longest valid prefix.
                        let mut best = build(&remaining[..1])?;
                        let (mut low, mut high) = (1, remaining.len());
                        while low + 1 < high {
                            let middle = low + (high - low) / 2;
                            match build(&remaining[..middle]) {
                                Ok(fetch) => {
                                    best = fetch;
                                    low = middle;
                                }
                                Err(error)
                                    if error.code().as_str() == "query_plan_write_term_limit" =>
                                {
                                    high = middle
                                }
                                Err(error) => return Err(error),
                            }
                        }
                        (best, low)
                    }
                    Err(error) => return Err(error),
                };
                partitions.push((plans.len(), binding.binding(), concretes.clone()));
                plans.push(fetch);
                if count == remaining.len() {
                    break;
                }
                remaining = &remaining[count..];
            }
        }
    }
    Ok(partitions)
}

fn budget_failure(
    error: crate::OrmError,
    limits: crate::QueryExecutionResourceLimits,
) -> Diagnostic {
    use type_bridge_contract::error_code::ErrorCode;

    let crate::OrmError::Match(error) = error else {
        return Diagnostic::new(
            ErrorCode::QUERY_PLAN_RESULT_STATE,
            "plan answer metering failed",
        );
    };
    let mut diagnostic = Diagnostic::new(error.code(), error.message());
    if let Some((limit, maximum, source)) = limits.refusal_details(
        crate::query_execution_limits::AnswerTransport::Direct,
        error.code().as_str(),
    ) {
        diagnostic = diagnostic
            .with_detail("limit", limit)
            .with_detail("maximum", i64::try_from(maximum).unwrap_or(i64::MAX))
            .with_detail("source", source);
    }
    diagnostic
}
