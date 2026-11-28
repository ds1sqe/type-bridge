//! Filter mutations retain the transaction lease through answer validation.

use super::*;
use crate::_dynamic::{DynamicComparisonOp, DynamicExpr};
use crate::execution_diagnostic::lower_orm_error;
use crate::plan_builders::manager::{ManagerPlans, ManagerSelection};
use crate::projected_batch_executor::{ExecutionLedger, native_request_bytes};
use crate::query_plan_exec::PlanAnswer;
use crate::session::staged::bounded;
use crate::{QueryTarget, QueryTargetError, TxType};
use type_bridge_contract::error_code::ErrorCode;

enum FilteredUpdateInput {
    Iid(crate::ProjectedBatch),
    Empty,
    Filter {
        model: crate::projected_crud::WriteModel,
        identity: crate::session::database::DatabaseExecutionIdentity,
        bytes: u64,
    },
}

struct PreparedFilteredUpdateInput {
    control: ProjectedManagerFilterInvocationControl,
    input_control: crate::ProjectedBatchInvocationControl,
    input: FilteredUpdateInput,
}

impl ProjectedManagerFilter {
    fn require_exact_mutation(&self) -> Result<(), SdkExecutionDiagnostic> {
        if self.match_mode != MatchMode::Exact {
            return Err(diagnostic_at(
                ErrorCode::MANAGER_FILTER_WRITE_REQUIRES_EXACT_MODEL,
                "Filtered mutations require an exact model scope",
                type_path(self.model()),
            ));
        }
        Ok(())
    }

    pub(crate) fn append_write_predicates(
        &self,
        draft: &mut crate::plan_builders::PlanDraft,
        root: type_bridge_contract::migration_assertion::BindingId,
        patterns: &mut Vec<type_bridge_contract::query_plan::Pattern>,
    ) -> Result<(), type_bridge_contract::diagnostic::Diagnostic> {
        use type_bridge_contract::migration_assertion::ValueComparator;
        use type_bridge_contract::query_plan::Pattern;
        use type_bridge_contract::query_plan::{QueryOperand, QueryPattern};
        for predicate in self.predicates.iter() {
            match predicate {
                ProjectedManagerPredicate::Iid(iid) => {
                    draft.mark_iid_binding(root, false);
                    patterns.push(Pattern::Iid {
                        binding: root,
                        iid: iid.as_str().to_owned(),
                    });
                }
                ProjectedManagerPredicate::Iids(iids) => {
                    draft.mark_iid_binding(root, false);
                    if let [iid] = iids.as_ref() {
                        patterns.push(Pattern::Iid {
                            binding: root,
                            iid: iid.as_str().to_owned(),
                        });
                    } else {
                        patterns.push(QueryPattern::Or { branches: iids.iter().map(|iid| Ok(vec![QueryPattern::Iid {
                            binding: root,
                            iid: QueryOperand::Literal { value: CanonicalValue::String(type_bridge_contract::value::CanonicalString::new(iid.as_str())?) },
                        }])).collect::<Result<_, type_bridge_contract::diagnostic::Diagnostic>>()? }.into());
                    }
                }
                ProjectedManagerPredicate::Field(field) => {
                    let attribute = draft.bind("field")?;
                    draft.mark_literal_comparison(attribute, "filter_value")?;
                    patterns.push(
                        QueryPattern::Has {
                            owner: root,
                            attribute,
                            attribute_id: field.field.attribute().clone(),
                        }
                        .into(),
                    );
                    patterns.push(
                        QueryPattern::Value {
                            comparator: match field.comparison {
                                ProjectedManagerComparison::Eq => ValueComparator::Equal,
                                ProjectedManagerComparison::Ne => ValueComparator::NotEqual,
                                ProjectedManagerComparison::Lt => ValueComparator::Less,
                                ProjectedManagerComparison::Le => ValueComparator::LessOrEqual,
                                ProjectedManagerComparison::Gt => ValueComparator::Greater,
                                ProjectedManagerComparison::Ge => ValueComparator::GreaterOrEqual,
                            },
                            left: QueryOperand::Binding { binding: attribute },
                            right: draft.value(field.value.value().clone())?,
                        }
                        .into(),
                    );
                }
            }
        }
        Ok(())
    }

    fn mutation_expressions(&self) -> Vec<DynamicExpr> {
        self.predicates
            .iter()
            .map(|predicate| match predicate {
                ProjectedManagerPredicate::Field(field) => DynamicExpr::Compare {
                    attr_name: field.field.attribute().label().as_str().to_owned(),
                    operator: match field.comparison {
                        ProjectedManagerComparison::Eq => DynamicComparisonOp::Eq,
                        ProjectedManagerComparison::Ne => DynamicComparisonOp::Neq,
                        ProjectedManagerComparison::Lt => DynamicComparisonOp::Lt,
                        ProjectedManagerComparison::Le => DynamicComparisonOp::Lte,
                        ProjectedManagerComparison::Gt => DynamicComparisonOp::Gt,
                        ProjectedManagerComparison::Ge => DynamicComparisonOp::Gte,
                    },
                    value: field.value.to_attribute_value(),
                },
                ProjectedManagerPredicate::Iid(iid) => DynamicExpr::Iid {
                    iid: iid.as_str().to_owned(),
                },
                ProjectedManagerPredicate::Iids(iids) => {
                    let iid = |iid: &Iid| DynamicExpr::Iid {
                        iid: iid.as_str().to_owned(),
                    };
                    if let [value] = iids.as_ref() {
                        iid(value)
                    } else {
                        DynamicExpr::Or {
                            exprs: iids.iter().map(iid).collect(),
                        }
                    }
                }
            })
            .collect()
    }
}

impl ProjectedManagerFilterExecutor<'_> {
    fn prepare_filtered_update_input(
        &self,
        target: QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        replacement: crate::ProjectedCreate,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<PreparedFilteredUpdateInput, QueryTargetError> {
        let control = control.constrained_by(target.answer_limits());
        self.preflight(filter, &control, false)?;
        filter.require_exact_mutation()?;
        filter.require_boolean_predicates()?;
        let input_control = crate::ProjectedBatchInvocationControl::from_parts(
            control.limits,
            control.deadline,
            control.cancellation.clone(),
        );
        let executor = crate::ProjectedCrudExecutor::new(self.installed);
        if let [ProjectedManagerPredicate::Iid(iid)] = filter.predicates.as_ref() {
            let batch = executor.single_controlled_write_batch(
                filter.model(),
                crate::ProjectedBatchOperation::Update,
                crate::ProjectedBatchRow::Update {
                    iid: iid.as_str().to_owned(),
                    replacement,
                },
                &input_control,
            )?;
            return Ok(PreparedFilteredUpdateInput {
                control,
                input_control,
                input: FilteredUpdateInput::Iid(batch),
            });
        }
        crate::projected_batch::validate_filtered_replacement(
            self.installed,
            filter.model(),
            &replacement,
            &input_control,
        )?;
        let bytes = (filter.resource_measure().bytes() as u64)
            .saturating_add(replacement.resource_measure().bytes() as u64);
        ExecutionLedger::new(control.limits, bytes).charge_preflight(0, 1)?;
        let identity = match target {
            QueryTarget::Database(database) => database.execution_identity(),
            QueryTarget::Transaction(transaction) => transaction.execution_identity().clone(),
            QueryTarget::Proxy(proxy) => proxy.execution_identity().clone(),
        };
        crate::projected_batch_executor::validate_provider_create_input(&replacement, 0)?;
        let model = executor.prepare_write_model(filter.model(), &replacement, &identity)?;
        let input = if filter.matches_none {
            FilteredUpdateInput::Empty
        } else {
            FilteredUpdateInput::Filter {
                model,
                identity,
                bytes,
            }
        };
        Ok(PreparedFilteredUpdateInput {
            control,
            input_control,
            input,
        })
    }

    fn prepare_filtered_delete_input(
        &self,
        target: QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<
        (
            ProjectedManagerFilterInvocationControl,
            crate::ProjectedBatchInvocationControl,
            Option<crate::ProjectedBatch>,
        ),
        QueryTargetError,
    > {
        let control = control.constrained_by(target.answer_limits());
        self.preflight(filter, &control, false)?;
        filter.require_exact_mutation()?;
        let input_control = crate::ProjectedBatchInvocationControl::from_parts(
            control.limits,
            control.deadline,
            control.cancellation.clone(),
        );
        let batch = self.prepare_iid_delete(filter, &input_control)?;
        Ok((control, input_control, batch))
    }

    fn prepare_iid_delete(
        &self,
        filter: &ProjectedManagerFilter,
        input_control: &crate::ProjectedBatchInvocationControl,
    ) -> Result<Option<crate::ProjectedBatch>, QueryTargetError> {
        let Some(iids) = filter
            .exact_iids()
            .or_else(|| filter.matches_none.then_some(&[]))
        else {
            return Ok(None);
        };
        let batch = if matches!(
            filter.predicates.as_ref(),
            [ProjectedManagerPredicate::Iid(_)]
        ) {
            crate::ProjectedBatch::try_single_delete(
                self.installed,
                filter.model().clone(),
                iids[0].as_str().to_owned(),
                input_control,
            )?
        } else {
            crate::ProjectedBatch::try_new_for_invocation(
                self.installed,
                filter.model().clone(),
                crate::ProjectedBatchOperation::Delete,
                iids.iter()
                    .map(|iid| crate::ProjectedBatchRow::Delete {
                        iid: iid.as_str().to_owned(),
                    })
                    .collect(),
                input_control,
            )?
        };
        Ok(Some(batch))
    }

    fn prepare_filter_delete(
        &self,
        filter: &ProjectedManagerFilter,
        query_limits: Option<&Arc<type_bridge_contract::limits::QueryLimits>>,
    ) -> Result<crate::plan_builders::BuiltPlan, QueryTargetError> {
        let registry = self.installed.manager_registry()?;
        let plans = ManagerPlans::new(registry).with_query_limits(query_limits);
        let expressions = filter.mutation_expressions();
        Ok(plans.delete_matching(
            filter.model().label().as_str(),
            ManagerSelection::Filter(&expressions),
            true,
            false,
        )?)
    }

    /// Inspect filtered deletion using the same IID batch or filter plan owner.
    pub fn explain_delete_on_target(
        &self,
        target: QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<crate::execution_program::ExecutionProgramExplanation, QueryTargetError> {
        let (control, input_control, iid_batch) =
            self.prepare_filtered_delete_input(target, filter, control)?;
        if let Some(batch) = iid_batch {
            return crate::ProjectedBatchExecutor::new(self.installed)
                .explain_on_target(target, &batch, input_control)
                .map_err(Into::into);
        }
        let limits = target.captured_manager_query_limits();
        let plan = self.prepare_filter_delete(filter, limits.as_ref())?;
        self.prepare_filter_program_description(
            target,
            filter,
            &plan,
            None,
            &control,
            filter.resource_measure().bytes() as u64,
        )
        .map(|program| limits.annotate(program))
    }

    /// Inspect filtered replacement and its native conditional or proxy key check.
    /// No transaction, binding hook or capability fetch is performed.
    pub fn explain_update_on_target(
        &self,
        target: QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        replacement: crate::ProjectedCreate,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<crate::execution_program::ExecutionProgramExplanation, QueryTargetError> {
        let PreparedFilteredUpdateInput {
            control,
            input_control,
            input,
        } = self.prepare_filtered_update_input(target, filter, replacement, control)?;
        let executor = crate::ProjectedCrudExecutor::new(self.installed);
        let limits = target.captured_manager_query_limits();
        let (model, input_bytes) = match input {
            FilteredUpdateInput::Iid(batch) => {
                return executor.explain_single_write_on_target(target, &batch, input_control);
            }
            FilteredUpdateInput::Empty => {
                return crate::execution_program::ExecutionProgramExplanation::from_steps(vec![])
                    .map(|program| limits.annotate(program))
                    .map_err(|error| {
                        QueryTargetError::Direct(crate::plan_builders::manager::diagnostic(error))
                    });
            }
            FilteredUpdateInput::Filter { model, bytes, .. } => (model, bytes),
        };
        let authority = self
            .installed
            .plan_authority_with_query_limits(limits.as_ref())
            .map_err(crate::plan_builders::manager::diagnostic)?;
        let (prepared, diagnostic) =
            executor.prepare_filtered_update_with_diagnostic(filter, model, &authority)?;
        self.prepare_filter_program_description(
            target,
            filter,
            &prepared.plan,
            diagnostic.as_ref(),
            &control,
            input_bytes,
        )
        .map(|program| limits.annotate(program))
    }

    fn native_mutation_ledger(
        limits: QueryExecutionResourceLimits,
        input_bytes: u64,
        query: &crate::session::staged::StagedQuery,
    ) -> Result<ExecutionLedger, SdkExecutionDiagnostic> {
        let mut ledger = ExecutionLedger::new(limits, input_bytes);
        ledger.charge_preflight(native_request_bytes(query)?, 1)?;
        Ok(ledger)
    }

    fn prepare_native_filter_program(
        inspector: crate::execution_program::PlanInspector,
        plan: &crate::plan_builders::BuiltPlan,
        control: &ProjectedManagerFilterInvocationControl,
        input_bytes: u64,
        record_lowering: bool,
    ) -> Result<
        (
            crate::session::staged::StagedQuery,
            ExecutionLedger,
            crate::session::backend::AnswerLimits,
        ),
        QueryTargetError,
    > {
        crate::query_plan_exec::plan_answer_limits(
            control.limits,
            &control.cancellation,
            control.deadline,
        )?;
        let query = inspector
            .prepare_query(plan.local(), record_lowering)
            .map_err(crate::query_plan_exec::plan_diagnostic_error)?;
        let ledger = Self::native_mutation_ledger(control.limits, input_bytes, &query)?;
        let mut policy = control.limits;
        policy.bytes = ledger.remaining_bytes();
        let limits = crate::query_plan_exec::plan_answer_limits(
            policy,
            &control.cancellation,
            control.deadline,
        )?;
        Ok((query, ledger, limits))
    }

    fn prepare_proxy_filter_program(
        &self,
        plan: &crate::plan_builders::BuiltPlan,
        diagnostic: Option<&crate::plan_builders::BuiltPlan>,
        limits: QueryExecutionResourceLimits,
        input_bytes: u64,
    ) -> Result<
        (
            Vec<type_bridge_contract::query_remote::StagedPlan>,
            ExecutionLedger,
        ),
        QueryTargetError,
    > {
        let ledger =
            ExecutionLedger::for_inline_proxy_mutation(limits, input_bytes, diagnostic.is_some())?;
        let authority = self
            .installed
            .plan_authority()
            .map_err(crate::plan_builders::manager::diagnostic)?;
        let entry = |plan: &crate::plan_builders::BuiltPlan| {
            type_bridge_contract::query_remote::StagedPlan::new(
                plan.local(),
                plan.local().given_rows().unwrap_or_default().to_vec(),
                authority.declared(),
            )
            .map_err(crate::plan_builders::manager::diagnostic)
        };
        let mut entries = vec![entry(plan)?];
        if let Some(diagnostic) = diagnostic {
            entries.push(entry(diagnostic)?);
        }
        Ok((entries, ledger))
    }

    fn prepare_filter_program_description(
        &self,
        target: QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        plan: &crate::plan_builders::BuiltPlan,
        diagnostic: Option<&crate::plan_builders::BuiltPlan>,
        control: &ProjectedManagerFilterInvocationControl,
        input_bytes: u64,
    ) -> Result<crate::execution_program::ExecutionProgramExplanation, QueryTargetError> {
        control.checkpoint(filter.model())?;
        Self::require_mutation_target(target, filter)?;
        let program = if matches!(target, QueryTarget::Proxy(_)) {
            // Staged admission is shared with execution before describing any steps.
            self.prepare_proxy_filter_program(plan, diagnostic, control.limits, input_bytes)?;
            crate::execution_program::explain_mutation_program(target, plan, diagnostic)
        } else {
            // Execution obtains its mutation lease first; that requires I/O.
            // Captured inspection runs the exact same query/capability/byte admission.
            let (query, _, _) = Self::prepare_native_filter_program(
                target.captured_plan_inspector(),
                plan,
                control,
                input_bytes,
                false,
            )?;
            crate::execution_program::describe_mutation_program(target, plan, &query, diagnostic)
                .map(|program| program.with_statement_limit(control.limits.statements))
        };
        program.map_err(|error| {
            QueryTargetError::Direct(crate::plan_builders::manager::diagnostic(error))
        })
    }

    fn require_mutation_target(
        target: QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
    ) -> Result<(), QueryTargetError> {
        if let QueryTarget::Transaction(transaction) = target
            && transaction.tx_type() != TxType::Write
        {
            return Err(diagnostic_at(
                ErrorCode::TRANSACTION_TYPE_MISMATCH,
                "Filtered mutations require a borrowed write transaction",
                type_path(filter.model()),
            )
            .into());
        }
        Ok(())
    }

    /// Delete every exact model matched by this filter in one transaction.
    /// Borrowed targets retain transaction ownership; owned targets commit once.
    #[doc(hidden)]
    pub async fn delete_on_target(
        &self,
        target: QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<(), QueryTargetError> {
        self.delete_on_target_with_pre_execute(target, filter, control, || async { Ok(()) })
            .await
    }

    /// Run a binding callback after input preparation and before executing a delete.
    /// The callback value is returned only after the mutation succeeds.
    #[doc(hidden)]
    pub async fn delete_on_target_with_pre_execute<T, F>(
        &self,
        target: QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        control: ProjectedManagerFilterInvocationControl,
        before_execute: impl FnOnce() -> F,
    ) -> Result<T, QueryTargetError>
    where
        F: std::future::Future<Output = Result<T, QueryTargetError>>,
    {
        let (control, input_control, iid_batch) =
            self.prepare_filtered_delete_input(target, filter, control)?;
        // Borrow the optional payload instead of retaining another batch across await.
        {
            if let Some(batch) = &iid_batch {
                let state = before_execute().await?;
                crate::ProjectedBatchExecutor::new(self.installed)
                    .execute_on_target_mapped(target, batch, input_control, (), |result| {
                        match result {
                            crate::ProjectedBatchResult::Deleted => Ok(()),
                            _ => Err(SdkExecutionDiagnostic::internal_failure()),
                        }
                    })
                    .await?;
                return Ok(state);
            }
        }
        let state = before_execute().await?;
        let query_limits = target
            .manager_query_limits(control.deadline, &control.cancellation)
            .await?;
        let plan = self.prepare_filter_delete(filter, query_limits.as_ref())?;
        self.execute_mutation(
            target,
            filter,
            &plan,
            None,
            &control,
            filter.resource_measure().bytes() as u64,
            |answer, _ledger| match answer {
                PlanAnswer::Matched(_) => Ok(()),
                _ => Err(SdkExecutionDiagnostic::internal_failure()),
            },
        )
        .await?;
        Ok(state)
    }

    /// Replace every exact model matched by this filter and return its new snapshot.
    /// Direct targets hydrate before commit or releasing the borrowed mutation lease.
    #[doc(hidden)]
    pub async fn update_on_target(
        &self,
        target: QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        replacement: crate::ProjectedCreate,
        control: ProjectedManagerFilterInvocationControl,
    ) -> Result<crate::WriteResult<crate::ProjectedThing>, QueryTargetError> {
        self.update_on_target_mapped(target, filter, replacement, control, Ok)
            .await
    }

    /// Materialize binding results before direct commit or releasing the write lease.
    /// A mapper failure after proxy commit retains the remote commit outcome.
    #[doc(hidden)]
    pub async fn update_on_target_mapped<T, F>(
        &self,
        target: QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        replacement: crate::ProjectedCreate,
        control: ProjectedManagerFilterInvocationControl,
        mapper: F,
    ) -> Result<T, QueryTargetError>
    where
        F: FnOnce(crate::WriteResult<crate::ProjectedThing>) -> Result<T, SdkExecutionDiagnostic>,
    {
        self.update_on_target_mapped_with_pre_execute(
            target,
            filter,
            replacement,
            control,
            || async { Ok(()) },
            mapper,
        )
        .await
        .map(|(output, ())| output)
    }

    /// Prepare and validate an update before invoking binding hooks.
    #[doc(hidden)]
    pub async fn update_on_target_mapped_with_pre_execute<T, S, F, H>(
        &self,
        target: QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        replacement: crate::ProjectedCreate,
        control: ProjectedManagerFilterInvocationControl,
        before_execute: impl FnOnce() -> H,
        mapper: F,
    ) -> Result<(T, S), QueryTargetError>
    where
        F: FnOnce(crate::WriteResult<crate::ProjectedThing>) -> Result<T, SdkExecutionDiagnostic>,
        H: std::future::Future<Output = Result<S, QueryTargetError>>,
    {
        let PreparedFilteredUpdateInput {
            control,
            input_control,
            input,
        } = self.prepare_filtered_update_input(target, filter, replacement, control)?;
        let executor = crate::ProjectedCrudExecutor::new(self.installed);
        let (model, identity, input_bytes) = match input {
            FilteredUpdateInput::Iid(batch) => {
                let state = before_execute().await?;
                return executor
                    .execute_single_write_on_target(target, &batch, input_control, mapper)
                    .await
                    .map(|output| (output, state));
            }
            FilteredUpdateInput::Empty => {
                let state = before_execute().await?;
                return mapper(crate::WriteResult::new(Vec::new()))
                    .map(|output| (output, state))
                    .map_err(Into::into);
            }
            FilteredUpdateInput::Filter {
                model,
                identity,
                bytes,
            } => (model, identity, bytes),
        };
        // Proxy policy resolution and binding callbacks require I/O. Both paths
        // complete preparation through the same compiler and transport admission.
        let query_limits = target
            .manager_query_limits(control.deadline, &control.cancellation)
            .await?;
        let authority = self
            .installed
            .plan_authority_with_query_limits(query_limits.as_ref())
            .map_err(crate::plan_builders::manager::diagnostic)?;
        let (prepared, diagnostic) =
            executor.prepare_filtered_update_with_diagnostic(filter, model, &authority)?;
        let state = before_execute().await?;
        self.execute_mutation(
            target,
            filter,
            &prepared.plan,
            diagnostic.as_ref(),
            &control,
            input_bytes,
            |answer, ledger| {
                let PlanAnswer::Documents(documents) = answer else {
                    return Err(SdkExecutionDiagnostic::internal_failure());
                };
                let result = executor.hydrate_filtered_update(&prepared, &identity, &documents)?;
                for predicate in filter.predicates.iter() {
                    let iids = match predicate {
                        ProjectedManagerPredicate::Iid(iid) => std::slice::from_ref(iid),
                        ProjectedManagerPredicate::Iids(iids) => iids,
                        _ => continue,
                    };
                    {
                        for item in result.items() {
                            if !iids
                                .iter()
                                .any(|iid| item.iid().eq_ignore_ascii_case(iid.as_str()))
                            {
                                return Err(crate::projected_batch_executor::stored_value_at_row(
                                    ErrorCode::PROJECTED_BATCH_UPDATE_IDENTITY_CHANGED,
                                    "A projected update returned a different exact target IID",
                                    filter.model(),
                                    0,
                                ));
                            }
                        }
                    }
                }
                ledger.charge_projected(result.items())?;
                mapper(result)
            },
        )
        .await
        .map(|output| (output, state))
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "The optional diagnostic shares the mutation transaction and limits"
    )]
    async fn execute_mutation<T, F>(
        &self,
        target: QueryTarget<'_>,
        filter: &ProjectedManagerFilter,
        plan: &crate::plan_builders::BuiltPlan,
        diagnostic: Option<&crate::plan_builders::BuiltPlan>,
        control: &ProjectedManagerFilterInvocationControl,
        input_bytes: u64,
        mapper: F,
    ) -> Result<T, QueryTargetError>
    where
        F: FnOnce(PlanAnswer, &mut ExecutionLedger) -> Result<T, SdkExecutionDiagnostic>,
    {
        control.checkpoint(filter.model())?;
        match target {
            QueryTarget::Proxy(proxy) => {
                let (entries, mut ledger) = self.prepare_proxy_filter_program(
                    plan,
                    diagnostic,
                    control.limits,
                    input_bytes,
                )?;
                let statement_count = entries.len();
                crate::execution_program::trace_program(|| {
                    crate::execution_program::explain_mutation_program(target, plan, diagnostic)
                        .map_err(|error| error.code().as_str().to_owned())
                });
                proxy
                    .execute_write_stack_mapped(
                        entries,
                        control.limits,
                        &control.cancellation,
                        control.deadline,
                        |mut answers| {
                            control.checkpoint(filter.model())?;
                            if answers.len() != statement_count {
                                return Err(SdkExecutionDiagnostic::internal_failure());
                            }
                            let mismatch = diagnostic.map(|_| answers.pop().unwrap());
                            let answer = answers.pop().expect("one checked mutation answer");
                            if matches!(&answer, PlanAnswer::Documents(documents) if documents.is_empty())
                                && matches!(mismatch, Some(PlanAnswer::Exists(true))) {
                                return Ok(Err(crate::projected_crud::key_update_refused(filter.model())));
                            }
                            mapper(answer, &mut ledger).map(Ok)
                        },
                    )
                    .await
                    .map_err(|error| QueryTargetError::Commit(Box::new(error)))?
                    .map_err(Into::into)
            }
            QueryTarget::Database(database) => {
                let limits = crate::query_plan_exec::plan_answer_limits(
                    control.limits,
                    &control.cancellation,
                    control.deadline,
                )?;
                let transaction =
                    bounded(&limits.answer, database.transaction_context(TxType::Write)).await?;
                let result = Self::run_mutation(
                    &transaction,
                    filter,
                    plan,
                    diagnostic,
                    control,
                    input_bytes,
                    mapper,
                )
                .await;
                match result {
                    Ok(value) => {
                        transaction.commit_sdk().await?;
                        Ok(value)
                    }
                    Err(error) => {
                        let _ = bounded(&limits.answer, transaction.rollback()).await;
                        Err(error)
                    }
                }
            }
            QueryTarget::Transaction(transaction) => {
                Self::run_mutation(
                    transaction,
                    filter,
                    plan,
                    diagnostic,
                    control,
                    input_bytes,
                    mapper,
                )
                .await
            }
        }
    }

    async fn run_mutation<T, F>(
        transaction: &TransactionContext,
        filter: &ProjectedManagerFilter,
        plan: &crate::plan_builders::BuiltPlan,
        diagnostic: Option<&crate::plan_builders::BuiltPlan>,
        control: &ProjectedManagerFilterInvocationControl,
        input_bytes: u64,
        mapper: F,
    ) -> Result<T, QueryTargetError>
    where
        F: FnOnce(PlanAnswer, &mut ExecutionLedger) -> Result<T, SdkExecutionDiagnostic>,
    {
        Self::require_mutation_target(QueryTarget::Transaction(transaction), filter)?;
        let limits = crate::query_plan_exec::plan_answer_limits(
            control.limits,
            &control.cancellation,
            control.deadline,
        )?;
        let mut lease = bounded(&limits.answer, transaction.acquire_mutation_lease()).await?;
        let (query, mut ledger, limits) = Self::prepare_native_filter_program(
            lease.plan_inspector(),
            plan,
            control,
            input_bytes,
            true,
        )?;
        crate::execution_program::trace_program(|| {
            crate::execution_program::describe_mutation_program(
                QueryTarget::Transaction(transaction),
                plan,
                &query,
                diagnostic,
            )
            .map(|program| program.with_statement_limit(control.limits.statements))
            .map_err(|error| error.code().as_str().to_owned())
        });
        let result = async {
            control.checkpoint(filter.model())?;
            let (answer, stats) = lease
                .dispatch_plan_counted(query, limits.clone(), Some(plan.local()))
                .await
                .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Write))?;
            ledger.record_reply(stats)?;
            let answer = TransactionContext::resolve_plan(plan.local(), answer)
                .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Write))?;
            if matches!(&answer, PlanAnswer::Documents(documents) if documents.is_empty())
                && let Some(diagnostic) = diagnostic
            {
                let query = lease
                    .prepare_plan(diagnostic.local())
                    .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Read))?;
                ledger.admit_additional_statements(1, control.limits)?;
                let limits = ledger.proof_answer_limits(&query, limits)?;
                let (checked, stats) = lease
                    .dispatch_plan_counted(query, limits, Some(diagnostic.local()))
                    .await
                    .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Read))?;
                ledger.record_reply(stats)?;
                if matches!(
                    TransactionContext::resolve_plan(diagnostic.local(), checked)
                        .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Read))?,
                    PlanAnswer::Exists(true)
                ) {
                    return Err(crate::projected_crud::key_update_refused(filter.model()));
                }
            }
            let value = mapper(answer, &mut ledger)?;
            control.checkpoint(filter.model())?;
            Ok::<_, SdkExecutionDiagnostic>(value)
        }
        .await;
        match result {
            Ok(value) => {
                lease.complete_success();
                Ok(value)
            }
            Err(error) => {
                lease.record_failure(&error);
                Err(error.into())
            }
        }
    }
}
