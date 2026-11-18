//! Native plan execution retains the common batch lease, event matrix and consumers.

use super::*;
use crate::plan_builders::{
    BuiltPlan,
    batch_native::{self as build, BatchDraft},
};
use crate::query_plan_exec::{self, remote_value};
use crate::session::backend::QueryResult;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::query_plan::QueryPattern;
use type_bridge_contract::query_plan::{DeleteItem, DocumentRole, Stage};
use type_bridge_contract::query_remote::RemoteValue;

fn diagnostic(error: Diagnostic) -> SdkExecutionDiagnostic {
    lower_orm_error(
        &crate::plan_builders::manager::diagnostic(error),
        SdkProviderOperation::Write,
    )
}

impl BatchPlan<'_> {
    fn delete_chunks(&self) -> Result<Vec<GivenRowsSpec>, SdkExecutionDiagnostic> {
        input_chunks_with_row_limit(
            self.delete_rows()?,
            false,
            0,
            self.authority
                .query_limits()
                .structural
                .input_rows
                .min(crate::plan_builders::bulk_write::INDEXED_IID_ROWS),
        )
    }

    pub(super) fn complete_write_plans(
        &self,
    ) -> std::result::Result<crate::plan_builders::bulk_write::WriteProgram, SdkExecutionDiagnostic>
    {
        use crate::plan_builders::bulk_write::{WriteKind, WriteRow, WriteShape};
        use crate::plan_builders::reference::{Reference, ReferenceIdentity};
        let authority = self.authority.as_ref();
        let fields = self
            .rows
            .iter()
            .map(|(_, row)| {
                let create =
                    row_create(row).ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                let mut fields = Vec::new();
                for (field, values) in create.fields() {
                    let declaring = self.declaring_field(field)?;
                    fields.extend(
                        values
                            .iter()
                            .map(|value| (declaring.clone(), value.value().clone())),
                    );
                }
                Ok(fields)
            })
            .collect::<std::result::Result<Vec<_>, SdkExecutionDiagnostic>>()?;
        let routes = self
            .reference_routes
            .iter()
            .map(|route| (route.key.clone(), &route.candidate_types))
            .collect::<BTreeMap<_, _>>();
        let mut references = (0..self.row_count).map(|_| Vec::new()).collect::<Vec<_>>();
        for reference in &self.role_references {
            let route_key = if reference.reference.iid().is_some() {
                ReferenceRouteKey::Iid(
                    reference.role.clone(),
                    reference.reference.type_id().clone(),
                )
            } else {
                ReferenceRouteKey::Key(
                    reference.role.clone(),
                    reference.reference.type_id().clone(),
                    reference
                        .reference
                        .keys()
                        .first_key_value()
                        .ok_or_else(SdkExecutionDiagnostic::internal_failure)?
                        .0
                        .clone(),
                )
            };
            let candidates = routes
                .get(&route_key)
                .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
            let identity = if let Some(iid) = reference.reference.iid() {
                ReferenceIdentity::Iid(iid)
            } else {
                let (field, value) = reference
                    .reference
                    .keys()
                    .first_key_value()
                    .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                ReferenceIdentity::Key {
                    attribute: field.attribute(),
                    value: value.value().clone(),
                }
            };
            references[reference.owner_ordinal].push((
                reference.role.clone(),
                Reference {
                    candidates,
                    identity,
                },
            ));
        }
        let rows = self
            .rows
            .iter()
            .zip(&fields)
            .zip(&references)
            .map(|(((_, row), fields), players)| WriteRow {
                iid: row_iid(row),
                fields,
                players,
            })
            .collect::<Vec<_>>();
        let keys = self
            .model
            .reference_read()
            .key_fields()
            .iter()
            .map(|key| self.declaring_field(key).cloned())
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let cleared_fields = self
            .field_routes
            .iter()
            .map(|route| self.declaring_field(&route.field).cloned())
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let cleared_roles = self
            .model
            .complete_read()
            .roles()
            .iter()
            .filter(|(_, projection)| projection.multiplicity().collection_mode().is_unordered())
            .map(|(role, _)| role.clone())
            .collect::<Vec<_>>();
        let document_roles: Vec<DocumentRole> = self
            .model
            .complete_read()
            .roles()
            .iter()
            .map(|(role, projection)| {
                if projection.multiplicity().collection_mode().is_unordered() {
                    DocumentRole::collected(role.clone())
                } else {
                    DocumentRole::new(role.clone(), false)
                }
            })
            .collect();
        if self.operation == ProjectedBatchOperation::Put && keys.is_empty() {
            // Keyless rows are TypeQL puts with the answers of sequential
            // single-row puts, in one transaction.
            let rows = self
                .rows
                .iter()
                .zip(&rows)
                .map(
                    |((ordinal, _), row)| crate::plan_builders::put::KeylessRow {
                        ordinal: *ordinal,
                        fields: row.fields,
                        players: row.players,
                    },
                )
                .collect::<Vec<_>>();
            return crate::plan_builders::put::keyless_put_many(
                authority,
                self.model.id(),
                &rows,
                &document_roles,
            )
            .map(crate::plan_builders::bulk_write::WriteProgram::compact)
            .map_err(|error| {
                crate::projected_crud::keyless_put_build_failure(&error, self.model.id())
            });
        }
        let kind = match self.operation {
            ProjectedBatchOperation::Insert => WriteKind::Insert,
            ProjectedBatchOperation::Put => WriteKind::Put,
            ProjectedBatchOperation::Update => WriteKind::Update,
            ProjectedBatchOperation::Delete => {
                return Err(SdkExecutionDiagnostic::internal_failure());
            }
        };
        crate::plan_builders::bulk_write::write_many(
            authority,
            kind,
            WriteShape {
                references_see_prior_writes: false,
                single_input: self.single_input,
                include_subtypes: false,
                return_documents: true,
                type_id: self.model.id(),
                keys: &keys,
                cleared_fields: &cleared_fields,
                cleared_roles: &cleared_roles,
                document_roles,
            },
            &rows,
        )
        .map_err(diagnostic)
    }

    fn declaring_field(
        &self,
        field: &OwnsFactId,
    ) -> std::result::Result<&OwnsFactId, SdkExecutionDiagnostic> {
        self.model
            .query_tokens()
            .fields()
            .get(field)
            .map(|token| token.declaring_id())
            .ok_or_else(SdkExecutionDiagnostic::internal_failure)
    }

    pub(super) fn native_delete(
        &self,
        rows: GivenRowsSpec,
    ) -> std::result::Result<BuiltPlan, SdkExecutionDiagnostic> {
        // Public single deletes retain the native literal-IID plan for ordered models.
        // Compiled field routes already exclude ordered ownership.
        if self.single_input
            && (self.field_routes.len() != self.model.create().fields().len()
                || self
                    .model
                    .query_tokens()
                    .roles()
                    .values()
                    .any(|role| !role.multiplicity().collection_mode().is_unordered()))
        {
            let [row] = rows.rows.as_slice() else {
                return Err(SdkExecutionDiagnostic::internal_failure());
            };
            let Some(GivenValue::String(iid)) = row.get(1) else {
                return Err(SdkExecutionDiagnostic::internal_failure());
            };
            let registry = self
                .installed
                .manager_registry()
                .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Write))?;
            let manager = crate::plan_builders::manager::ManagerPlans::new(registry)
                .with_query_limits(self.authority.shared_query_limits());
            return manager
                .delete(self.model.id().label().as_str(), iid, true, false)
                .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Write));
        }
        let columns = [(ValueTypeTag::Long, false), (ValueTypeTag::String, false)];
        let mut draft = BatchDraft::new(&self.authority, rows, &columns).map_err(diagnostic)?;
        let mut patterns = Vec::new();
        let ordinal = draft
            .bind_input(0, "ordinal", &mut patterns)
            .map_err(diagnostic)?;
        let thing = draft.draft.bind("thing").map_err(diagnostic)?;
        patterns.push(build::isa(thing, self.model.id()).into());
        patterns.push(
            QueryPattern::Iid {
                binding: thing,
                iid: draft.inputs[1].clone(),
            }
            .into(),
        );
        draft
            .finish(
                self.authority.as_ref(),
                vec![
                    Stage::Match { patterns },
                    Stage::Delete {
                        items: vec![DeleteItem::Thing { binding: thing }],
                    },
                ],
                true,
                vec![ordinal],
            )
            .map_err(diagnostic)
    }
}

struct PreparedProxyWrite {
    ledger: ExecutionLedger,
    program: crate::plan_builders::bulk_write::WriteProgram,
    entries: Vec<type_bridge_contract::query_remote::StagedPlan>,
    key_guard: Option<super::key_guard::KeyGuard>,
    prefix: usize,
    postflight: bool,
}

struct PreparedProxyDelete {
    ledger: ExecutionLedger,
    plans: Vec<BuiltPlan>,
    iids: Option<Vec<String>>,
    entries: Vec<type_bridge_contract::query_remote::StagedPlan>,
    resources: QueryExecutionResourceLimits,
}

struct PreparedReturningBatch {
    plans: crate::plan_builders::manager::ManagerPlans,
    iids: Vec<String>,
    policy: QueryExecutionResourceLimits,
}

impl ProjectedBatchExecutor<'_> {
    fn prepare_returning_batch(
        &self,
        plan: &BatchPlan<'_>,
        prepared: &PreparedProjectedBatchInvocation<'_>,
    ) -> std::result::Result<PreparedReturningBatch, SdkExecutionDiagnostic> {
        let registry = plan.installed.manager_registry().map_err(|error| {
            at_type(
                lower_orm_error(&error, SdkProviderOperation::Read),
                plan.model.id(),
            )
        })?;
        let plans = crate::plan_builders::manager::ManagerPlans::new(registry)
            .with_query_limits(plan.authority.shared_query_limits());
        let iids = plan
            .rows
            .iter()
            .map(|(_, row)| row_iid(row).expect("normalized delete IID").to_owned())
            .collect::<Vec<_>>();
        let input_bytes = prepared.batch().resource_measure().bytes();
        let mut deletion_policy = prepared.limits();
        if input_bytes > deletion_policy.bytes {
            return Err(resource_limit(
                "projected_batch_transport_byte_limit",
                "Deletion input exceeds the byte ceiling",
                "bytes",
                input_bytes,
                deletion_policy.bytes,
            ));
        }
        deletion_policy.bytes -= input_bytes;
        Ok(PreparedReturningBatch {
            plans,
            iids,
            policy: deletion_policy,
        })
    }

    /// Explain a normalized manager batch without opening a transaction or
    /// fetching proxy capabilities. Uses the target's already captured limits.
    /// Native and proxy schedules retain their existing guard and snapshot order.
    pub fn explain_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
    ) -> std::result::Result<
        crate::execution_program::ExecutionProgramExplanation,
        SdkExecutionDiagnostic,
    > {
        use crate::projected_crud::ProjectedWriteTarget;
        let limits = target.captured_manager_query_limits();
        let native = match target {
            crate::QueryTarget::Database(database) => {
                Some(ProjectedWriteTarget::Database(database))
            }
            crate::QueryTarget::Transaction(transaction) => {
                Some(ProjectedWriteTarget::Transaction(transaction))
            }
            crate::QueryTarget::Proxy(_) => None,
        };
        let explanation = if let Some(native) = native {
            let PreparedNativeBatch {
                invocation,
                program,
            } = self.prepare_native_batch(native, batch, control)?;
            if let Some((plan, _)) = program {
                self.explain_native_plan(&plan, &invocation, target.captured_plan_inspector())?
            } else {
                crate::execution_program::ExecutionProgramExplanation::from_steps(vec![])
                    .map_err(diagnostic)?
            }
        } else {
            if self.return_deleted && batch.operation() != ProjectedBatchOperation::Delete {
                return Err(invalid_at_type(
                    "delete_returning_operation",
                    "Deletion snapshots require a delete batch",
                    batch.model(),
                ));
            }
            let invocation = PreparedProjectedBatchInvocation::try_new(
                self.installed,
                batch,
                control.constrained_by(target.answer_limits()),
            )?;
            let crate::QueryTarget::Proxy(proxy) = target else {
                unreachable!()
            };
            self.explain_prepared_proxy(&invocation, proxy.execution_identity(), limits.as_ref())?
        };
        Ok(limits.annotate(explanation))
    }

    fn prepare_proxy_write(
        plan: &mut BatchPlan<'_>,
        prepared: &PreparedProjectedBatchInvocation<'_>,
    ) -> std::result::Result<PreparedProxyWrite, SdkExecutionDiagnostic> {
        let (program, mut ledger) = plan
            .write_program
            .take()
            .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
        let mut entries = program
            .staged_entries(&plan.authority)
            .map_err(diagnostic)?
            .ok_or_else(|| {
                SdkExecutionDiagnostic::unsupported_capability(
                    SdkDiagnosticCode::new("manager_proxy_dynamic_dependencies")
                        .expect("static code"),
                    SdkDiagnosticMessage::new(
                        "The effective proxy query limits require an unsupported write dependency graph",
                    )
                    .expect("static message"),
                )
            })?;
        let key_guard = if prepared.batch().operation() == ProjectedBatchOperation::Update {
            super::key_guard::build(&plan.authority, plan.model, &plan.rows)?
        } else {
            None
        };
        let prefix = key_guard
            .as_ref()
            .filter(|_| !prepared.batch().is_single_write())
            .map_or(0, |guard| guard.entries.len());
        let postflight = key_guard.is_some() && prepared.batch().is_single_write();
        if let Some(key_guard) = &key_guard {
            if postflight {
                let (proof, _) = key_guard
                    .proofs()
                    .next()
                    .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                entries.push(proof.clone());
            } else {
                let mut guarded = key_guard.entries.clone();
                for entry in entries {
                    let mut refs = entry.result_refs().to_vec();
                    for reference in &mut refs {
                        reference.source_plan += prefix as u32;
                    }
                    guarded.push(
                        type_bridge_contract::query_remote::StagedPlan::new_with_result_refs(
                            entry.plan(),
                            entry.rows().to_vec(),
                            refs,
                            plan.authority.declared(),
                        )
                        .map_err(diagnostic)?,
                    );
                }
                entries = guarded;
            }
            ledger.limits = prepared.limits().for_adapter_statements(entries.len());
            ledger.charge_preflight(0, entries.len() as u32)?;
        }
        Ok(PreparedProxyWrite {
            ledger,
            program,
            entries,
            key_guard,
            prefix,
            postflight,
        })
    }

    /// Explain the actual staged proxy program without provider I/O.
    ///
    /// Effective query limits must already be captured by the caller. This
    /// method uses the same dependency admission and key-guard ordering as
    /// proxy execution, including its per-plan snapshot/mutation pairing.
    fn explain_prepared_proxy(
        &self,
        prepared: &PreparedProjectedBatchInvocation<'_>,
        identity: &DatabaseExecutionIdentity,
        query_limits: Option<&Arc<type_bridge_contract::limits::QueryLimits>>,
    ) -> std::result::Result<
        crate::execution_program::ExecutionProgramExplanation,
        SdkExecutionDiagnostic,
    > {
        use crate::execution_program::{ExecutionProgram, ExecutionProgramExplanation};
        if self.return_deleted && prepared.batch().operation() != ProjectedBatchOperation::Delete {
            return Err(invalid_at_type(
                "delete_returning_operation",
                "Deletion snapshots require a delete batch",
                prepared.batch().model(),
            ));
        }
        prepared.batch().validate_for(self.installed)?;
        if prepared.batch().is_empty() {
            return ExecutionProgramExplanation::from_steps(vec![]).map_err(diagnostic);
        }
        prepared.check_control()?;
        let mut plan = BatchPlan::compile(
            self.installed,
            prepared,
            identity,
            self.return_deleted,
            query_limits,
        )?;
        if prepared.batch().operation() == ProjectedBatchOperation::Delete {
            let staged = self.prepare_proxy_delete(&plan, prepared)?;
            return ExecutionProgram::Staged {
                entries: &staged.entries,
                schema: plan.authority.declared(),
            }
            .explain()
            .map_err(diagnostic);
        }
        let staged = Self::prepare_proxy_write(&mut plan, prepared)?;
        Self::explain_proxy_write(&staged, &plan.authority).map_err(diagnostic)
    }

    fn explain_proxy_write(
        staged: &PreparedProxyWrite,
        authority: &crate::plan_builders::authority::PlanAuthority,
    ) -> Result<crate::execution_program::ExecutionProgramExplanation, Diagnostic> {
        use crate::execution_program::{
            ExecutionProgram, ExecutionProgramExplanation, ExplainedStep,
        };
        let mut explanation = ExecutionProgram::Staged {
            entries: &staged.entries,
            schema: authority.declared(),
        }
        .explain()?;
        for (index, step) in explanation.steps.iter_mut().enumerate() {
            if index < staged.prefix || staged.postflight && index + 1 == staged.entries.len() {
                *step = ExplainedStep::Guard {
                    condition: serde_json::json!({"kind":"unchanged_update_keys","on_failure":"refuse_changed_update_keys"}),
                    known: None,
                    step: Box::new(step.clone()),
                };
            }
        }
        ExecutionProgramExplanation::from_steps(explanation.steps)
    }

    /// Explain a prepared native manager invocation without provider I/O.
    ///
    /// Uses the same batch compiler, deletion chunks, returning-delete phases,
    /// and key-guard projection as owned/borrowed native execution. Given payloads
    /// are omitted; embedded literal operands retain their existing rendering. `query_limits` are the target's already captured
    /// limits; this method does not negotiate with a provider.
    #[cfg(test)]
    fn explain_prepared_native(
        &self,
        prepared: &PreparedProjectedBatchInvocation<'_>,
        identity: &DatabaseExecutionIdentity,
        query_limits: Option<&Arc<type_bridge_contract::limits::QueryLimits>>,
        inspector: crate::execution_program::PlanInspector,
    ) -> std::result::Result<
        crate::execution_program::ExecutionProgramExplanation,
        SdkExecutionDiagnostic,
    > {
        use crate::execution_program::ExecutionProgramExplanation;
        if self.return_deleted && prepared.batch().operation() != ProjectedBatchOperation::Delete {
            return Err(invalid_at_type(
                "delete_returning_operation",
                "Deletion snapshots require a delete batch",
                prepared.batch().model(),
            ));
        }
        prepared.batch().validate_for(self.installed)?;
        if prepared.batch().is_empty() {
            return ExecutionProgramExplanation::from_steps(vec![]).map_err(diagnostic);
        }
        prepared.check_control()?;
        let plan = BatchPlan::compile(
            self.installed,
            prepared,
            identity,
            self.return_deleted,
            query_limits,
        )?;
        self.explain_native_plan(&plan, prepared, inspector)
    }

    fn explain_native_plan(
        &self,
        plan: &BatchPlan<'_>,
        prepared: &PreparedProjectedBatchInvocation<'_>,
        inspector: crate::execution_program::PlanInspector,
    ) -> std::result::Result<
        crate::execution_program::ExecutionProgramExplanation,
        SdkExecutionDiagnostic,
    > {
        use crate::execution_program::{ExecutionProgramExplanation, ExplainedStep};
        if let Some((program, _)) = &plan.write_program {
            let mut explanation = program.explain_for(inspector).map_err(diagnostic)?;
            if plan.operation == ProjectedBatchOperation::Update
                && let Some(guard) =
                    super::key_guard::explain_postflight(&plan.authority, plan.model, &plan.rows)
            {
                explanation = ExecutionProgramExplanation::from_steps(vec![
                    ExplainedStep::Scope {
                        steps: explanation.steps,
                    },
                    guard,
                ])
                .map_err(diagnostic)?;
            }
            return Ok(explanation);
        }
        if self.return_deleted {
            let returning = self.prepare_returning_batch(plan, prepared)?;
            let map_error = |error: crate::error::OrmError| {
                at_type(
                    lower_orm_error(&error, SdkProviderOperation::Write),
                    plan.model.id(),
                )
            };
            let (_, deletions, mut remaining) = crate::_manager::returning::prepare_deletion(
                &returning.plans,
                plan.model.id().label().as_str(),
                &crate::_manager::returning::DeleteSelection::Iids(&returning.iids),
                true,
                returning.policy,
            )
            .map_err(map_error)?;
            let chunks = deletions
                .into_vec()
                .into_iter()
                .map(|deletion| {
                    let mut mutation = inspector
                        .query(deletion.local())
                        .map_err(crate::query_plan_exec::plan_diagnostic_error)
                        .map_err(map_error)?;
                    let capture =
                        crate::_manager::returning::prepare_capture(&mut mutation, &mut remaining)
                            .map_err(map_error)?;
                    Ok((deletion, capture, mutation))
                })
                .collect::<std::result::Result<Vec<_>, SdkExecutionDiagnostic>>()?;
            return crate::execution_program::explain_returning_chunks(
                chunks
                    .iter()
                    .map(|(plan, capture, mutation)| (plan.local(), capture, mutation)),
            )
            .map_err(diagnostic);
        }
        let steps = plan
            .delete_chunks()?
            .into_iter()
            .map(|rows| {
                let deletion = plan.native_delete(rows)?;
                ExplainedStep::bound_for(deletion.local(), inspector).map_err(diagnostic)
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        ExecutionProgramExplanation::from_steps(steps).map_err(diagnostic)
    }

    pub(crate) async fn execute_single_on_proxy_mapped<T, F>(
        &self,
        proxy: &crate::ProxyQueryConnection,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
        mapper: F,
    ) -> std::result::Result<T, crate::QueryTargetError>
    where
        F: FnOnce(
            crate::WriteResult<ProjectedThing>,
        ) -> std::result::Result<T, SdkExecutionDiagnostic>,
    {
        if !batch.is_single_write()
            || batch.len() != 1
            || batch.operation() == ProjectedBatchOperation::Delete
        {
            return Err(invalid_at_type(
                "projected_crud_single_row_required",
                "Single-write execution requires one create or update input",
                batch.model(),
            )
            .into());
        }
        self.execute_on_proxy_mapped(proxy, batch, control, None, |result| {
            let ProjectedBatchResult::Things(things) = result else {
                return Err(SdkExecutionDiagnostic::internal_failure());
            };
            mapper(crate::WriteResult::new(things.into_items())).map(Some)
        })
        .await?
        .ok_or_else(|| SdkExecutionDiagnostic::internal_failure().into())
    }

    pub(super) async fn execute_on_proxy_mapped<T, F>(
        &self,
        proxy: &crate::ProxyQueryConnection,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
        empty: T,
        mapper: F,
    ) -> std::result::Result<T, crate::QueryTargetError>
    where
        F: FnOnce(ProjectedBatchResult) -> std::result::Result<T, SdkExecutionDiagnostic>,
    {
        if self.return_deleted && batch.operation() != ProjectedBatchOperation::Delete {
            return Err(invalid_at_type(
                "delete_returning_operation",
                "Deletion snapshots require a delete batch",
                batch.model(),
            )
            .into());
        }
        let prepared = PreparedProjectedBatchInvocation::try_new(
            self.installed,
            batch,
            control.constrained_by(Some(proxy.answer_limits())),
        )?;
        if batch.is_empty() {
            return Ok(empty);
        }
        prepared.check_control()?;
        let identity = proxy.execution_identity();
        let query_limits = proxy
            .manager_write_query_limits(prepared.deadline(), prepared.cancellation())
            .await?;
        let mut plan = BatchPlan::compile(
            self.installed,
            &prepared,
            identity,
            self.return_deleted,
            query_limits.as_ref(),
        )?;
        if batch.operation() == ProjectedBatchOperation::Delete {
            return self
                .execute_proxy_delete(proxy, &prepared, &plan, identity, mapper)
                .await;
        }
        // Keep one preparation aggregate instead of duplicating fields across await.
        let mut staged = Self::prepare_proxy_write(&mut plan, &prepared)?;
        crate::execution_program::trace_program(|| {
            Self::explain_proxy_write(&staged, &plan.authority)
                .map_err(|error| error.code().as_str().to_owned())
        });
        let guard_contexts = staged.program.guard_contexts();
        prepared.check_control()?;
        proxy
            .execute_write_stack_mapped(
                std::mem::take(&mut staged.entries),
                prepared.limits(),
                prepared.cancellation(),
                prepared.deadline(),
                |mut answers| {
                    let proof = if staged.postflight {
                        answers.pop()
                    } else {
                        None
                    };
                    let mut consumer = HydrationConsumer::new(self, &plan, identity)?;
                    for (_, row) in &plan.rows {
                        consumer
                            .targets
                            .push(row_iid(row).unwrap_or_default().to_owned());
                    }
                    for answer in answers.into_iter().skip(staged.prefix) {
                        let step = staged
                            .program
                            .next()
                            .map_err(diagnostic)?
                            .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                        if plan.capture_role_snapshots
                            && let Some(snapshots) = staged.program.take_reference_snapshots()
                        {
                            consumer.resolved_references = Some(snapshots);
                        }
                        let records_answers = staged.program.records_answers();
                        staged
                            .program
                            .record_answer(&step, &answer)
                            .map_err(diagnostic)?;
                        if let Some(guard) = step
                            .reference_resolution
                            .as_ref()
                            .and_then(|resolution| resolution.guard.as_ref())
                        {
                            let iids = step.reference_iids(&answer).map_err(diagnostic)?;
                            guard.validate(&iids, |role, reference_ordinal| {
                                plan.role_references
                                    .iter()
                                    .filter(|reference| {
                                        reference.owner_ordinal == step.ordinal
                                            && reference.role == *role
                                    })
                                    .nth(reference_ordinal)
                                    .map(|reference| {
                                        (
                                            reference.reference_ordinal,
                                            reference.reference.type_id().clone(),
                                        )
                                    })
                            })?;
                        }
                        if step
                            .reference_resolution
                            .as_ref()
                            .is_some_and(|resolution| resolution.guard.is_none())
                        {
                            let iids = step.reference_iids(&answer).map_err(diagnostic)?;
                            staged
                                .program
                                .accept_reference_iids(&step, iids)
                                .map_err(diagnostic)?;
                        }
                        if step.complete {
                            accept_hydration_answer(step.plan.local(), answer, &mut consumer)?;
                        } else if !records_answers {
                            let iid = step.identity(&answer).map_err(diagnostic)?;
                            staged
                                .program
                                .accept_identity(&step, iid)
                                .map_err(diagnostic)?;
                        }
                    }
                    if staged.program.next().map_err(diagnostic)?.is_some() {
                        return Err(SdkExecutionDiagnostic::internal_failure());
                    }
                    let snapshots = consumer.resolved_references.take();
                    let things = consumer.finish()?;
                    if things.items().is_empty()
                        && let Some(proof) = proof
                    {
                        let guard = staged.key_guard.as_ref().expect("postflight has a proof");
                        let (entry, expected) = guard
                            .proofs()
                            .next()
                            .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                        let proof = proof.to_staged(entry.plan()).map_err(diagnostic)?;
                        if let type_bridge_contract::query_remote::StagedAnswer::Rows { rows } =
                            proof
                            && rows.iter().any(|row| {
                                matches!(row.get(1), Some(RemoteValue::Thing { .. }))
                                    && matches!(row.get(2), Some(RemoteValue::Absent))
                            })
                        {
                            let (row, iid) = expected
                                .first()
                                .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                            return Ok(Err(crate::projected_crud::key_update_refused_at_row(
                                batch.model(),
                                *row,
                                iid,
                                false,
                            )));
                        }
                    }
                    staged.ledger.charge_projected(things.items())?;
                    for (thing, &index) in things.items().iter().zip(things.input_indexes()) {
                        validate_written_role_identities(
                            self.installed,
                            &plan,
                            thing,
                            index,
                            snapshots
                                .as_ref()
                                .and_then(|snapshots| snapshots.get(&index)),
                        )?;
                    }
                    prepared.check_control()?;
                    mapper(ProjectedBatchResult::Things(things)).map(Ok)
                },
            )
            .await
            .map_err(|error| {
                let error = error.map_remote_diagnostic(|diagnostic| {
                    use type_bridge_contract::sdk_diagnostic::{
                        SdkDiagnosticDetailValue, SdkDiagnosticName,
                    };
                    if diagnostic.code().as_str() != "query_stage_result_ref_missing" {
                        return None;
                    }
                    let coordinate = |name| match diagnostic
                        .details()
                        .get(&SdkDiagnosticName::new(name).ok()?)?
                    {
                        SdkDiagnosticDetailValue::Signed(value) => usize::try_from(*value).ok(),
                        SdkDiagnosticDetailValue::Count(value) => usize::try_from(*value).ok(),
                        _ => None,
                    };
                    if staged.prefix > 0
                        && coordinate("source_plan")? < staged.prefix
                        && coordinate("source_column")? == 2
                    {
                        let guard = staged.key_guard.as_ref()?;
                        let (_, expected) = guard.proof(coordinate("source_plan")?)?;
                        let (row, iid) = expected.get(coordinate("source_row").unwrap_or(0))?;
                        return Some(crate::projected_crud::key_update_refused_at_row(
                            batch.model(),
                            *row,
                            iid,
                            true,
                        ));
                    }
                    let context = guard_contexts.get(&(
                        coordinate("source_plan")?.checked_sub(staged.prefix)?,
                        u16::try_from(coordinate("source_column")?).ok()?,
                    ))?;
                    match context {
                        crate::plan_builders::bulk_write::ReferenceContext::Guard(context) => {
                            context
                                .validate(&[], |role, reference_ordinal| {
                                    plan.role_references
                                        .iter()
                                        .filter(|reference| {
                                            reference.owner_ordinal == context.row()
                                                && reference.role == *role
                                        })
                                        .nth(reference_ordinal)
                                        .map(|reference| {
                                            (
                                                reference.reference_ordinal,
                                                reference.reference.type_id().clone(),
                                            )
                                        })
                                })
                                .err()
                        }
                        crate::plan_builders::bulk_write::ReferenceContext::Snapshot(ordinal) => {
                            let mut references = plan.role_references.iter().collect::<Vec<_>>();
                            references.sort_by_key(|reference| reference.owner_ordinal);
                            let reference = references.get(*ordinal)?;
                            Some(integrity_at_reference(
                                "projected_batch_reference_missing",
                                "A projected role-player reference did not resolve exactly once",
                                plan.model.id(),
                                &reference.role,
                                reference.owner_ordinal,
                                reference.reference_ordinal,
                                reference.reference.type_id(),
                            ))
                        }
                    }
                });
                let diagnostic = error.diagnostic();
                if diagnostic.code().as_str() == "query_plan_key_update" {
                    crate::QueryTargetError::from(diagnostic)
                } else {
                    crate::QueryTargetError::Commit(Box::new(error))
                }
            })?
            .map_err(Into::into)
    }

    fn prepare_proxy_delete(
        &self,
        plan: &BatchPlan<'_>,
        prepared: &PreparedProjectedBatchInvocation<'_>,
    ) -> std::result::Result<PreparedProxyDelete, SdkExecutionDiagnostic> {
        let iids = self.return_deleted.then(|| {
            plan.rows
                .iter()
                .map(|(_, row)| row_iid(row).expect("normalized deletion IID").to_owned())
                .collect::<Vec<_>>()
        });
        let plans = if let Some(iids) = &iids {
            let registry = self.installed.manager_registry().map_err(|error| {
                at_type(
                    lower_orm_error(&error, SdkProviderOperation::Write),
                    plan.model.id(),
                )
            })?;
            let manager = crate::plan_builders::manager::ManagerPlans::new(registry)
                .with_query_limits(plan.authority.shared_query_limits());
            crate::_manager::returning::DeleteSelection::Iids(iids)
                .plans(&manager, plan.model.id().label().as_str(), true)
                .map_err(|error| {
                    at_type(
                        lower_orm_error(&error, SdkProviderOperation::Write),
                        plan.model.id(),
                    )
                })?
                .into_vec()
        } else {
            plan.delete_chunks()?
                .into_iter()
                .map(|rows| plan.native_delete(rows))
                .collect::<Result<Vec<_>, _>>()?
        };
        let statements = plans
            .len()
            .checked_mul(if self.return_deleted { 2 } else { 1 })
            .ok_or_else(complexity_overflow)?;
        let resources = prepared.limits().for_adapter_statements(statements);
        let mut ledger =
            ExecutionLedger::new(resources, prepared.batch().resource_measure().bytes());
        ledger.charge_preflight(
            plan.preflight_bytes,
            u32::try_from(statements).map_err(|_| complexity_overflow())?,
        )?;
        let entries = plans
            .iter()
            .map(|native| {
                type_bridge_contract::query_remote::StagedPlan::new(
                    native.local(),
                    native.local().given_rows().unwrap_or_default().to_vec(),
                    plan.authority.declared(),
                )
                .map_err(diagnostic)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PreparedProxyDelete {
            ledger,
            plans,
            iids,
            entries,
            resources,
        })
    }

    async fn execute_proxy_delete<T, F>(
        &self,
        proxy: &crate::ProxyQueryConnection,
        prepared: &PreparedProjectedBatchInvocation<'_>,
        plan: &BatchPlan<'_>,
        identity: &DatabaseExecutionIdentity,
        mapper: F,
    ) -> Result<T, crate::QueryTargetError>
    where
        F: FnOnce(ProjectedBatchResult) -> Result<T, SdkExecutionDiagnostic>,
    {
        let mut staged = self.prepare_proxy_delete(plan, prepared)?;
        crate::execution_program::trace_program(|| {
            crate::execution_program::ExecutionProgram::Staged {
                entries: &staged.entries,
                schema: plan.authority.declared(),
            }
            .explain()
            .map_err(|error| error.code().as_str().to_owned())
        });
        prepared.check_control()?;
        proxy
            .execute_write_stack_mapped(
                std::mem::take(&mut staged.entries),
                staged.resources,
                prepared.cancellation(),
                prepared.deadline(),
                |answers| {
                    if answers.len() != staged.plans.len() {
                        return Err(SdkExecutionDiagnostic::internal_failure());
                    }
                    let result = if let Some(iids) = &staged.iids {
                        let registry = self
                            .installed
                            .manager_registry()
                            .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Read))?;
                        let descriptor = registry
                            .descriptor_id(plan.model.id().label().as_str())
                            .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                        let rows = staged
                            .plans
                            .iter()
                            .zip(answers)
                            .map(|(plan, answer)| {
                                let crate::query_plan_exec::PlanAnswer::Documents(documents) =
                                    answer
                                else {
                                    return Err(SdkExecutionDiagnostic::internal_failure());
                                };
                                crate::_manager::returning::capture_rows(
                                    &registry,
                                    plan.local(),
                                    &documents,
                                    &descriptor,
                                    staged.resources,
                                )
                                .map_err(|error| {
                                    lower_orm_error(&error, SdkProviderOperation::Read)
                                })
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        let ordered =
                            crate::_manager::returning::ordered_things(rows.iter().flatten(), iids)
                                .map_err(|error| {
                                    lower_orm_error(&error, SdkProviderOperation::Read)
                                })?;
                        let rows = lower_deleted_rows(&registry, plan.model.id().kind(), &ordered)
                            .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Read))?;
                        let things = self.project_deleted_rows(plan, rows, identity)?;
                        staged.ledger.charge_projected(things.items())?;
                        ProjectedBatchResult::Things(things)
                    } else {
                        let mut identities = DeleteIdentityConsumer::new(plan.row_count)?;
                        for (native, answer) in staged.plans.iter().zip(answers) {
                            accept_native_answer(
                                native.local(),
                                answer,
                                deletion_reply(native.local()),
                                &mut identities,
                            )?;
                        }
                        identities.finish(plan)?;
                        ProjectedBatchResult::Deleted
                    };
                    prepared.check_control()?;
                    mapper(result)
                },
            )
            .await
            .map_err(|error| crate::QueryTargetError::Commit(Box::new(error)))
    }

    fn project_deleted_rows(
        &self,
        plan: &BatchPlan<'_>,
        rows: Vec<(usize, DeletedRow)>,
        identity: &DatabaseExecutionIdentity,
    ) -> Result<crate::BatchWriteResult<ProjectedThing>, SdkExecutionDiagnostic> {
        let mut things = crate::BatchWriteResult::try_with_capacity(rows.len())
            .map_err(|_| allocation_failure())?;
        for (index, row) in rows {
            let mut thing = match row {
                DeletedRow::Entity(row) => {
                    let iid = row
                        .iid
                        .clone()
                        .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                    self.project_entity(row, plan.model.id(), &iid, identity)?
                }
                DeletedRow::Relation(row) => {
                    let iid = row
                        .iid
                        .clone()
                        .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                    self.project_relation(row, plan.model.id(), &iid, identity)?
                }
            };
            thing.mark_deleted()?;
            things
                .try_push(index, thing)
                .map_err(|_| allocation_failure())?;
        }
        Ok(things)
    }

    pub(super) async fn run_native(
        &self,
        lease: &mut TransactionContextMutationLease,
        prepared: &PreparedProjectedBatchInvocation<'_>,
        plan: &mut BatchPlan<'_>,
        identity: &DatabaseExecutionIdentity,
    ) -> std::result::Result<ProjectedBatchResult, SdkExecutionDiagnostic> {
        if plan.operation == ProjectedBatchOperation::Delete && plan.return_deleted {
            let returning = self.prepare_returning_batch(plan, prepared)?;
            let rows = crate::_manager::returning::delete_on_lease(
                lease,
                &returning.plans,
                plan.model.id().label().as_str(),
                crate::_manager::returning::DeleteSelection::Iids(&returning.iids),
                true,
                returning.policy,
                prepared.cancellation(),
                prepared.deadline(),
                |registry, things, _, remaining| {
                    let rows = lower_deleted_rows(registry, plan.model.id().kind(), things)?;
                    Ok((rows, remaining))
                },
            )
            .await
            .map_err(|error| {
                at_type(
                    lower_orm_error(&error, SdkProviderOperation::Write),
                    plan.model.id(),
                )
            })?;
            let (rows, remaining) = rows;
            let things = self.project_deleted_rows(plan, rows, identity)?;
            let mut ledger = ExecutionLedger::new(remaining, 0);
            ledger.charge_projected(things.items())?;
            prepared.check_control()?;
            return Ok(ProjectedBatchResult::Things(things));
        }
        crate::execution_program::trace_program(|| {
            self.explain_native_plan(plan, prepared, lease.plan_inspector())
                .map_err(|error| error.code().as_str().to_owned())
        });
        if plan.operation != ProjectedBatchOperation::Delete {
            let (mut program, mut ledger) = plan
                .write_program
                .take()
                .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
            let authority = Arc::clone(&plan.authority);
            let mut consumer = HydrationConsumer::new(self, plan, identity)?;
            for (_, row) in &plan.rows {
                consumer
                    .targets
                    .push(row_iid(row).unwrap_or_default().to_owned());
            }
            let mut reference_order = None;
            while let Some(step) = program.next().map_err(diagnostic)? {
                let records_answers = program.records_answers();
                let mut recorded = Vec::new();
                if plan.capture_role_snapshots
                    && let Some(snapshots) = program.take_reference_snapshots()
                {
                    consumer.resolved_references = Some(snapshots);
                }
                if let Some(guard) = step
                    .reference_resolution
                    .as_ref()
                    .and_then(|resolution| resolution.guard.as_ref())
                {
                    let mut returned = Vec::new();
                    let mut capture = |item: AnswerItem| {
                        let AnswerItem::Document(document) = item else {
                            return Err(OrmError::ExecutionDiagnostic(Box::new(
                                SdkExecutionDiagnostic::internal_failure(),
                            )));
                        };
                        let ordinal = document_index(&document, "ordinal", usize::MAX)
                            .map_err(|error| OrmError::ExecutionDiagnostic(Box::new(error)))?;
                        let iid = document_string(&document, "iid")
                            .map_err(|error| OrmError::ExecutionDiagnostic(Box::new(error)))?;
                        step.check_identity(&iid).map_err(evidence)?;
                        returned.push((ordinal, iid));
                        Ok(AnswerControl::Continue)
                    };
                    dispatch(
                        lease,
                        &step.plan,
                        Reply::ReferenceResolution,
                        prepared,
                        &mut capture,
                        &mut ledger,
                        true,
                        &authority,
                        &mut |item: &AnswerItem| {
                            if records_answers {
                                recorded.push(item.clone());
                            }
                        },
                    )
                    .await?;
                    guard.validate(&returned, |role, ordinal| {
                        plan.role_references
                            .iter()
                            .filter(|reference| {
                                reference.owner_ordinal == step.ordinal && reference.role == *role
                            })
                            .nth(ordinal)
                            .map(|reference| {
                                (
                                    reference.reference_ordinal,
                                    reference.reference.type_id().clone(),
                                )
                            })
                    })?;
                    record_static_answer(&mut program, &step, recorded, records_answers)?;
                    continue;
                }
                if let Some(resolution) = &step.reference_resolution {
                    let order = reference_order.get_or_insert_with(|| {
                        let mut references = plan.role_references.iter().collect::<Vec<_>>();
                        references.sort_by_key(|reference| reference.owner_ordinal);
                        Box::new(ReferenceOrder { references })
                    });
                    let mut returned = Vec::with_capacity(resolution.ordinals.len());
                    let mut seen = BTreeSet::new();
                    let mut capture = |item: AnswerItem| {
                        let AnswerItem::Document(document) = item else {
                            return Err(OrmError::ExecutionDiagnostic(Box::new(
                                SdkExecutionDiagnostic::internal_failure(),
                            )));
                        };
                        let ordinal = document_index(&document, "ordinal", order.references.len())
                            .map_err(|error| OrmError::ExecutionDiagnostic(Box::new(error)))?;
                        let reference = order.references[ordinal];
                        if resolution.ordinals.binary_search(&ordinal).is_err() {
                            return Err(OrmError::ExecutionDiagnostic(Box::new(
                                integrity_at_type(
                                    "provider_identity_mismatch",
                                    "Reference lookup returned an unexpected ordinal",
                                    plan.model.id(),
                                ),
                            )));
                        }
                        if !seen.insert(ordinal) {
                            return Err(OrmError::ExecutionDiagnostic(Box::new(
                                integrity_at_reference(
                                    "projected_batch_reference_ambiguous",
                                    "A projected role-player reference resolved more than one exact thing",
                                    plan.model.id(),
                                    &reference.role,
                                    reference.owner_ordinal,
                                    reference.reference_ordinal,
                                    reference.reference.type_id(),
                                ),
                            )));
                        }
                        let iid = document_string(&document, "iid")
                            .map_err(|error| OrmError::ExecutionDiagnostic(Box::new(error)))?;
                        if reference
                            .reference
                            .iid()
                            .is_some_and(|expected| !expected.eq_ignore_ascii_case(&iid))
                        {
                            return Err(OrmError::ExecutionDiagnostic(Box::new(
                                integrity_at_reference(
                                    "provider_identity_mismatch",
                                    "The provider prerequisite returned a different requested IID",
                                    plan.model.id(),
                                    &reference.role,
                                    reference.owner_ordinal,
                                    reference.reference_ordinal,
                                    reference.reference.type_id(),
                                ),
                            )));
                        }
                        returned.push((ordinal, iid));
                        Ok(AnswerControl::Continue)
                    };
                    dispatch(
                        lease,
                        &step.plan,
                        Reply::ReferenceResolution,
                        prepared,
                        &mut capture,
                        &mut ledger,
                        true,
                        &authority,
                        &mut |item: &AnswerItem| {
                            if records_answers {
                                recorded.push(item.clone());
                            }
                        },
                    )
                    .await?;
                    if let Some(missing) = resolution
                        .ordinals
                        .iter()
                        .find(|ordinal| !seen.contains(ordinal))
                    {
                        let reference = order.references[*missing];
                        return Err(integrity_at_reference(
                            "projected_batch_reference_missing",
                            "A projected role-player reference did not resolve exactly once",
                            plan.model.id(),
                            &reference.role,
                            reference.owner_ordinal,
                            reference.reference_ordinal,
                            reference.reference.type_id(),
                        ));
                    }
                    program
                        .accept_reference_iids(&step, returned)
                        .map_err(diagnostic)?;
                    record_static_answer(&mut program, &step, recorded, records_answers)?;
                    continue;
                }
                if !step.complete {
                    let mut returned = None;
                    let mut capture = |item: AnswerItem| {
                        let AnswerItem::Document(document) = item else {
                            return Err(OrmError::ExecutionDiagnostic(Box::new(
                                SdkExecutionDiagnostic::internal_failure(),
                            )));
                        };
                        let ordinal = document_index(&document, "ordinal", plan.row_count)
                            .map_err(|error| OrmError::ExecutionDiagnostic(Box::new(error)))?;
                        let iid =
                            if step.missing_iid_noop && document.get("iid").is_none() {
                                None
                            } else {
                                Some(document_string(&document, "iid").map_err(|error| {
                                    OrmError::ExecutionDiagnostic(Box::new(error))
                                })?)
                            };
                        if ordinal != step.ordinal || (returned.is_some() && !records_answers) {
                            return Err(OrmError::ExecutionDiagnostic(Box::new(integrity_at_row(
                                "provider_identity_mismatch",
                                "A write piece repeated or changed its input ordinal",
                                plan.model.id(),
                                step.ordinal,
                            ))));
                        }
                        if let Some(iid) = &iid {
                            step.check_identity(iid).map_err(evidence)?;
                        }
                        returned = Some(iid);
                        Ok(AnswerControl::Continue)
                    };
                    dispatch(
                        lease,
                        &step.plan,
                        Reply::Mutation,
                        prepared,
                        &mut capture,
                        &mut ledger,
                        false,
                        &authority,
                        &mut |item: &AnswerItem| {
                            if records_answers {
                                recorded.push(item.clone());
                            }
                        },
                    )
                    .await?;
                    if records_answers {
                        record_static_answer(&mut program, &step, recorded, true)?;
                        continue;
                    }
                    let iid = returned.ok_or_else(|| {
                        integrity_at_row(
                            "provider_identity_mismatch",
                            "A write piece omitted its model identity",
                            plan.model.id(),
                            step.ordinal,
                        )
                    })?;
                    record_static_answer(&mut program, &step, recorded, records_answers)?;
                    program.accept_identity(&step, iid).map_err(diagnostic)?;
                    continue;
                }
                dispatch(
                    lease,
                    &step.plan,
                    Reply::Hydration,
                    prepared,
                    &mut consumer,
                    &mut ledger,
                    false,
                    &authority,
                    &mut |item: &AnswerItem| {
                        if records_answers {
                            recorded.push(item.clone());
                        }
                    },
                )
                .await
                .map_err(|later| consumer.take_deferred().unwrap_or(later))?;
                record_static_answer(&mut program, &step, recorded, records_answers)?;
            }
            let reference_snapshots = consumer.resolved_references.take();
            let things = consumer.finish()?;
            ledger.charge_projected(things.items())?;
            for (thing, &ordinal) in things.items().iter().zip(things.input_indexes()) {
                validate_written_role_identities(
                    self.installed,
                    plan,
                    thing,
                    ordinal,
                    reference_snapshots
                        .as_ref()
                        .and_then(|snapshots| snapshots.get(&ordinal)),
                )?;
            }

            prepared.check_control()?;
            return Ok(ProjectedBatchResult::Things(things));
        }
        let authority = Arc::clone(&plan.authority);
        let mut ledger = ExecutionLedger::new(
            prepared.limits(),
            prepared.batch().resource_measure().bytes(),
        );
        let mut preflight = ExecutionLedger::new(
            prepared.limits(),
            prepared.batch().resource_measure().bytes(),
        );
        preflight.charge_preflight(plan.preflight_bytes, plan.statement_count)?;
        let mutations = plan
            .delete_chunks()?
            .into_iter()
            .map(|rows| plan.native_delete(rows))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let statement_count = mutations.len();
        ledger.limits = prepared.limits().for_adapter_statements(statement_count);
        ledger.charge_preflight(
            0,
            u32::try_from(statement_count).map_err(|_| complexity_overflow())?,
        )?;
        let mut identities = DeleteIdentityConsumer::new(plan.row_count)?;
        for native in mutations {
            dispatch(
                lease,
                &native,
                deletion_reply(native.local()),
                prepared,
                &mut identities,
                &mut ledger,
                false,
                &authority,
                &mut |_: &AnswerItem| {},
            )
            .await
            .map_err(|later| identities.take_deferred().unwrap_or(later))?;
        }
        identities.finish(plan)?;
        prepared.check_control()?;
        Ok(ProjectedBatchResult::Deleted)
    }
}

fn record_static_answer(
    program: &mut crate::plan_builders::bulk_write::WriteProgram,
    step: &crate::plan_builders::bulk_write::WriteStep,
    recorded: Vec<AnswerItem>,
    required: bool,
) -> std::result::Result<(), SdkExecutionDiagnostic> {
    if !required {
        return Ok(());
    }
    let rows = !matches!(step.plan.local().pipeline().last(), Some(Stage::Fetch(_)));
    let values = recorded
        .into_iter()
        .map(|item| match (rows, item) {
            (true, AnswerItem::Row(value)) | (false, AnswerItem::Document(value)) => Ok(value),
            _ => Err(SdkExecutionDiagnostic::internal_failure()),
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let result = if rows {
        QueryResult::Rows(values)
    } else {
        QueryResult::Documents(values)
    };
    let answer = TransactionContext::resolve_plan(step.plan.local(), result)
        .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Write))?;
    program.record_answer(step, &answer).map_err(diagnostic)
}

fn input_row_upper_bound(row: &[GivenValue]) -> usize {
    row.iter().fold(2_usize, |total, value| {
        let text = match value {
            GivenValue::String(value)
            | GivenValue::Date(value)
            | GivenValue::Datetime(value)
            | GivenValue::DatetimeTz(value)
            | GivenValue::Decimal(value) => value.len(),
            GivenValue::DatetimeTzExact {
                local, named_zone, ..
            } => local
                .len()
                .saturating_add(named_zone.as_ref().map_or(0, String::len)),
            _ => 0,
        };
        total
            .saturating_add(512)
            .saturating_add(text.saturating_mul(6))
    })
}

#[cfg(test)]
fn input_upper_bound(rows: &GivenRowsSpec) -> usize {
    rows.rows.iter().fold(2_usize, |total, row| {
        total.saturating_add(input_row_upper_bound(row))
    })
}

#[cfg(test)]
fn input_chunks(
    rows: GivenRowsSpec,
    lookup: bool,
) -> std::result::Result<Vec<GivenRowsSpec>, SdkExecutionDiagnostic> {
    input_chunks_reserved(rows, lookup, 0)
}

#[cfg(test)]
fn input_chunks_reserved(
    rows: GivenRowsSpec,
    lookup: bool,
    reserved_bytes_per_row: usize,
) -> std::result::Result<Vec<GivenRowsSpec>, SdkExecutionDiagnostic> {
    input_chunks_with_row_limit(
        rows,
        lookup,
        reserved_bytes_per_row,
        type_bridge_contract::limits::MAX_INPUT_ROWS,
    )
}

fn input_chunks_with_row_limit(
    rows: GivenRowsSpec,
    lookup: bool,
    reserved_bytes_per_row: usize,
    max_rows: usize,
) -> Result<Vec<GivenRowsSpec>, SdkExecutionDiagnostic> {
    let GivenRowsSpec { variables, rows } = rows;
    crate::plan_builders::input::chunks_with_row_limit(
        rows,
        max_rows,
        reserved_bytes_per_row,
        |row| input_row_upper_bound(row),
        |row| {
            let canonical = type_bridge_contract::query_plan::InputRow::new(
                row.iter()
                    .cloned()
                    .map(build::canonical)
                    .collect::<std::result::Result<_, _>>()
                    .map_err(diagnostic)?,
            );
            usize::try_from(given_rows_bytes(&canonical)?).map_err(|_| complexity_overflow())
        },
        |previous, row| !lookup && previous.first() == row.first(),
    )
    .map(|chunks| {
        chunks
            .into_iter()
            .map(|rows| GivenRowsSpec {
                variables: variables.clone(),
                rows,
            })
            .collect()
    })
}

fn lower_deleted_rows(
    registry: &crate::_registry::DescriptorRegistry,
    kind: TypeKind,
    things: &[(usize, &crate::match_request::HydratedThing)],
) -> crate::Result<Vec<(usize, DeletedRow)>> {
    things
        .iter()
        .map(|(index, thing)| {
            let row = match kind {
                TypeKind::Entity => crate::_manager::dynamic::plan_entity_row(registry, thing)
                    .map(DeletedRow::Entity),
                TypeKind::Relation => crate::_manager::dynamic::plan_relation_row(registry, thing)
                    .map(DeletedRow::Relation),
                _ => Err(crate::plan_builders::manager::invalid(
                    "manager_result_shape",
                    "Deletion requires an entity or relation",
                )),
            }?;
            Ok((*index, row))
        })
        .collect()
}

enum DeletedRow {
    Entity(DynamicEntityRow),
    Relation(DynamicRelationRow),
}

#[derive(Clone, Copy)]
enum Reply {
    ReferenceResolution,
    Mutation,
    MatchedDeletion,
    Hydration,
}

struct ReferenceOrder<'plan, 'schema> {
    references: Vec<&'plan RoleReference<'schema>>,
}

struct Consumer<'a, R> {
    record: &'a mut R,
    inner: &'a mut dyn AnswerConsumer,
    plan: &'a type_bridge_contract::query_plan::QueryPlan,
    reply: Reply,
    deferred: Option<SdkExecutionDiagnostic>,
    documents: crate::query_plan_exec::PutRowDocuments,
}

fn evidence(error: Diagnostic) -> OrmError {
    crate::match_request::MatchError::new(
        crate::match_request::MatchErrorCategory::ResultDecode,
        error.code().as_str(),
        "Native batch returned invalid typed evidence",
    )
    .into()
}
impl<R: FnMut(&AnswerItem) + Send> Consumer<'_, R> {
    fn decode(&mut self, item: AnswerItem) -> crate::Result<AnswerControl> {
        let document = match self.reply {
            Reply::MatchedDeletion => {
                if !matches!(item, AnswerItem::Row(_)) {
                    return Err(crate::match_request::MatchError::new(
                        crate::match_request::MatchErrorCategory::ResultDecode,
                        "query_plan_batch_answer",
                        "Native matched deletion returned documents",
                    )
                    .into());
                }
                return Ok(AnswerControl::Continue);
            }
            Reply::Hydration => {
                let AnswerItem::Document(document) = item else {
                    return Err(crate::match_request::MatchError::new(
                        crate::match_request::MatchErrorCategory::ResultDecode,
                        "query_plan_batch_answer",
                        "Native batch fetch returned rows",
                    )
                    .into());
                };
                // A put row answering a second document matched several instances.
                self.plan
                    .validate_single_row_put_answer(self.documents.count(&document))
                    .map_err(crate::execution_diagnostic::plan_answer_error)?;
                let fields =
                    query_plan_exec::remote_document(&document, self.plan).map_err(evidence)?;
                let mut document = query_plan_exec::document_json(&fields).map_err(evidence)?;
                let fetched = self
                    .plan
                    .pipeline()
                    .iter()
                    .find_map(|stage| {
                        if let Stage::Fetch(document) = stage {
                            Some(document)
                        } else {
                            None
                        }
                    })
                    .expect("fetch shape");
                let mut players = Vec::new();
                for (index, role) in fetched.roles.iter().enumerate() {
                    // Batch fetches leave only ordered roles uncollected.
                    if !role.collect {
                        let object = document.as_object_mut().expect("validated object");
                        let iid = object.remove(&format!("_role_{index}_iid"));
                        object.remove(&format!("_role_{index}_type"));
                        object.remove(&format!("_role_{index}_attributes"));
                        if iid.is_some_and(|value| !value.is_null()) {
                            return Err(crate::match_request::MatchError::new(
                                crate::match_request::MatchErrorCategory::ResultDecode,
                                "query_plan_hydration_ordered_role",
                                "populated ordered roles require provider fetch ordinals",
                            )
                            .into());
                        }
                        continue;
                    }
                    let list = document
                        .as_object_mut()
                        .expect("validated object")
                        .remove(&format!("_role_{index}_players"))
                        .expect("validated role list");
                    let Value::Array(list) = list else {
                        unreachable!("validated list")
                    };
                    for player in list {
                        players.push(serde_json::json!({"role": format!("{}:{}", role.role.declaring_relation(), role.role.label()), "iid": player["_iid"], "type_name": player["_type"], "attributes": player["attributes"]}));
                    }
                }
                if !fetched.roles.is_empty() {
                    document["role_players"] = players.into();
                }
                document
            }
            Reply::Mutation | Reply::ReferenceResolution => {
                let AnswerItem::Row(row) = item else {
                    return Err(crate::match_request::MatchError::new(
                        crate::match_request::MatchErrorCategory::ResultDecode,
                        "query_plan_batch_answer",
                        "Native batch scalar output returned documents",
                    )
                    .into());
                };
                let type_bridge_contract::query_plan::QueryOutput::Rows { columns } =
                    self.plan.output()
                else {
                    unreachable!("row output")
                };
                if matches!(self.reply, Reply::ReferenceResolution) {
                    if columns.len() % 2 != 0 {
                        return Err(OrmError::ExecutionDiagnostic(Box::new(
                            SdkExecutionDiagnostic::internal_failure(),
                        )));
                    }
                    for pair in columns.chunks_exact(2) {
                        let value =
                            |column: type_bridge_contract::migration_assertion::BindingId| {
                                let name = self.plan.bindings()[usize::from(column.get())]
                                    .variable()
                                    .as_str();
                                remote_value(&row, name, self.plan.limits().codec).map_err(evidence)
                            };
                        let RemoteValue::Value {
                            value: type_bridge_contract::value::CanonicalValue::Long(ordinal),
                        } = value(pair[0])?
                        else {
                            return Err(OrmError::ExecutionDiagnostic(Box::new(
                                SdkExecutionDiagnostic::internal_failure(),
                            )));
                        };
                        match value(pair[1])? {
                            RemoteValue::Absent => {}
                            RemoteValue::Thing { iid, type_id } => {
                                if !self
                                    .plan
                                    .binding_types(pair[1])
                                    .is_some_and(|types| types.contains(&type_id))
                                {
                                    return Err(OrmError::ExecutionDiagnostic(Box::new(
                                        integrity_at_type(
                                            "provider_identity_mismatch",
                                            "Reference lookup returned a type outside its declared candidates",
                                            &type_id,
                                        ),
                                    )));
                                }
                                if self.inner.accept(AnswerItem::Document(
                                    serde_json::json!({"ordinal":ordinal,"iid":iid}),
                                ))? == AnswerControl::Stop
                                {
                                    return Ok(AnswerControl::Stop);
                                }
                            }
                            _ => {
                                return Err(OrmError::ExecutionDiagnostic(Box::new(
                                    SdkExecutionDiagnostic::internal_failure(),
                                )));
                            }
                        }
                    }
                    return Ok(AnswerControl::Continue);
                }
                let names = &["ordinal", "iid"];
                let mut document = serde_json::Map::new();
                for (column, key) in columns.iter().zip(names) {
                    let name = self.plan.bindings()[column.get() as usize]
                        .variable()
                        .as_str();
                    let value =
                        remote_value(&row, name, self.plan.limits().codec).map_err(evidence)?;
                    match value {
                        RemoteValue::Thing { iid, type_id } => {
                            if matches!(self.reply, Reply::ReferenceResolution)
                                && !self
                                    .plan
                                    .binding_types(*column)
                                    .is_some_and(|types| types.contains(&type_id))
                            {
                                return Err(OrmError::ExecutionDiagnostic(Box::new(
                                    integrity_at_type(
                                        "provider_identity_mismatch",
                                        "Reference lookup returned a type outside its declared candidates",
                                        &type_id,
                                    ),
                                )));
                            }
                            document.insert("iid".into(), iid.into());
                        }
                        RemoteValue::Absent
                            if matches!(self.reply, Reply::Mutation) && *key == "iid" => {}
                        RemoteValue::Value { value } | RemoteValue::Attribute { value, .. } => {
                            document.insert(
                                (*key).into(),
                                query_plan_exec::scalar_json(&value).map_err(evidence)?,
                            );
                        }
                        _ => {
                            return Err(crate::match_request::MatchError::new(
                                crate::match_request::MatchErrorCategory::ResultDecode,
                                "query_plan_batch_answer",
                                "Native batch scalar output has an invalid concept",
                            )
                            .into());
                        }
                    }
                }
                document.into()
            }
        };
        self.inner.accept(AnswerItem::Document(document))
    }
}

impl<R: FnMut(&AnswerItem) + Send> AnswerConsumer for Consumer<'_, R> {
    fn accept(&mut self, item: AnswerItem) -> crate::Result<AnswerControl> {
        if self.deferred.is_some() {
            return Ok(AnswerControl::Continue);
        }
        (self.record)(&item);
        match self.decode(item) {
            Ok(control) => Ok(control),
            Err(error) => {
                self.deferred = Some(lower_orm_error(&error, SdkProviderOperation::Read));
                Ok(AnswerControl::Continue)
            }
        }
    }
}

fn accept_hydration_answer(
    plan: &type_bridge_contract::query_plan::QueryPlan,
    answer: crate::query_plan_exec::PlanAnswer,
    inner: &mut dyn AnswerConsumer,
) -> Result<(), SdkExecutionDiagnostic> {
    accept_native_answer(plan, answer, Reply::Hydration, inner)
}

fn accept_native_answer(
    plan: &type_bridge_contract::query_plan::QueryPlan,
    answer: crate::query_plan_exec::PlanAnswer,
    reply: Reply,
    inner: &mut dyn AnswerConsumer,
) -> Result<(), SdkExecutionDiagnostic> {
    let mut consumer = Consumer {
        record: &mut |_: &AnswerItem| {},
        inner,
        plan,
        reply,
        deferred: None,
        documents: Default::default(),
    };
    match (reply, answer) {
        (Reply::MatchedDeletion, crate::query_plan_exec::PlanAnswer::Matched(_))
            if matched_delete(plan) => {}
        (Reply::Hydration, crate::query_plan_exec::PlanAnswer::Documents(documents)) => {
            for document in documents {
                consumer
                    .decode(AnswerItem::Document(document))
                    .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Read))?;
            }
        }
        (
            Reply::Mutation | Reply::ReferenceResolution,
            crate::query_plan_exec::PlanAnswer::Rows(rows),
        ) => {
            for row in rows {
                consumer
                    .decode(AnswerItem::Row(row))
                    .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Write))?;
            }
        }
        _ => return Err(SdkExecutionDiagnostic::internal_failure()),
    }
    Ok(())
}

fn deletion_reply(plan: &type_bridge_contract::query_plan::QueryPlan) -> Reply {
    if matched_delete(plan) {
        Reply::MatchedDeletion
    } else {
        Reply::Mutation
    }
}

fn matched_delete(plan: &type_bridge_contract::query_plan::QueryPlan) -> bool {
    matches!(
        plan.operation(),
        type_bridge_contract::query_plan::Operation::Write {
            returns: type_bridge_contract::query_plan::WriteReturns::Matched,
        }
    )
}

#[allow(clippy::too_many_arguments)]
async fn dispatch<R: FnMut(&AnswerItem) + Send>(
    lease: &mut TransactionContextMutationLease,
    plan: &BuiltPlan,
    reply: Reply,
    prepared: &PreparedProjectedBatchInvocation<'_>,
    consumer: &mut dyn AnswerConsumer,
    ledger: &mut ExecutionLedger,
    lookup: bool,
    authority: &crate::plan_builders::authority::PlanAuthority,
    record: &mut R,
) -> std::result::Result<(), SdkExecutionDiagnostic> {
    let mut query = lease
        .prepare_plan(plan.local())
        .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Write))?;
    preflight_statement_complexity(&query.typeql)?;
    let Some(rows) = query.rows.take() else {
        ledger.charge_bytes(
            source_bytes(&query.typeql)?,
            "projected_batch_transport_byte_limit",
        )?;
        return dispatch_query(
            lease,
            plan.local(),
            query,
            reply,
            prepared,
            consumer,
            ledger,
            record,
        )
        .await;
    };
    ledger.charge_bytes(
        checked_add_u64(source_bytes(&query.typeql)?, given_rows_bytes(&rows)?)?,
        "projected_batch_transport_byte_limit",
    )?;
    let chunks = if lookup {
        split_lookups(&query.typeql, rows, SplitLimits::CANONICAL)?
    } else {
        split_stage(&query.typeql, rows, SplitLimits::CANONICAL)?
    };
    if chunks.len() == 1 {
        query.rows = chunks.into_iter().next();
        return dispatch_query(
            lease,
            plan.local(),
            query,
            reply,
            prepared,
            consumer,
            ledger,
            record,
        )
        .await;
    }
    for chunk in chunks {
        let rows = chunk
            .rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(build::canonical)
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map(type_bridge_contract::query_plan::InputRow::new)
            })
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(diagnostic)?;
        let local = plan
            .local()
            .with_given_rows(rows, authority.declared())
            .map_err(diagnostic)?;
        let query = lease
            .prepare_plan(&local)
            .map_err(|error| lower_orm_error(&error, SdkProviderOperation::Write))?;
        dispatch_query(
            lease, &local, query, reply, prepared, consumer, ledger, record,
        )
        .await?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_query<R: FnMut(&AnswerItem) + Send>(
    lease: &mut TransactionContextMutationLease,
    plan: &type_bridge_contract::query_plan::QueryPlan,
    query: crate::session::staged::StagedQuery,
    reply: Reply,
    prepared: &PreparedProjectedBatchInvocation<'_>,
    consumer: &mut dyn AnswerConsumer,
    ledger: &mut ExecutionLedger,
    record: &mut R,
) -> std::result::Result<(), SdkExecutionDiagnostic> {
    prepared.check_control()?;
    let limits = AnswerLimits {
        answer: BoundedAnswerLimits {
            max_items: ledger.remaining_items(),
            max_bytes: ledger.remaining_bytes(),
            deadline: prepared.deadline().instant(),
            cancellation: prepared.cancellation().clone(),
        },
        max_collection_members: prepared.limits().collection_members,
        ..Default::default()
    };
    let mut consumer = Consumer {
        record,
        inner: consumer,
        plan,
        reply,
        deferred: None,
        documents: Default::default(),
    };
    let mut observed = LocallyBoundedConsumer::new(&mut consumer, limits.answer.clone());
    let future = lease.dispatch_plan_bounded(query, limits, &mut observed);
    let dispatched = await_controlled(future, prepared.deadline(), prepared.cancellation()).await;
    let measured = observed.stats();
    drop(observed);
    if let Some(first) = consumer.deferred {
        return Err(first);
    }
    let mut stats = dispatched.map_err(|error| {
        controlled_orm(
            error,
            if plan.writes() {
                SdkProviderOperation::Write
            } else {
                SdkProviderOperation::Read
            },
            prepared.batch().model(),
        )
    })?;
    stats.processed_items = stats.processed_items.max(measured.processed_items);
    stats.response_bytes = stats.response_bytes.max(measured.response_bytes);
    stats.stopped_early |= measured.stopped_early;
    ledger.record_reply(stats)?;
    Ok(())
}

#[cfg(test)]
mod native_input_tests {
    use super::*;
    use type_bridge_contract::limits::{MAX_CANONICAL_STRING_BYTES, MAX_INPUT_BYTES};

    #[test]
    fn mutation_preparation_does_not_duplicate_state_across_await() {
        // Rust 1.94.1, x86_64-unknown-linux-gnu, test profile: 5648/4520/10976/9976B.
        // Rounded budgets leave about 10–15% for compiler, target and profile layout changes.
        fn future_size<Args, F, R>(_: F) -> usize
        where
            F: FnOnce(Args) -> R,
        {
            std::mem::size_of::<R>()
        }
        let write = future_size(
            |(executor, proxy, batch): (
                &'static ProjectedBatchExecutor<'static>,
                &'static crate::ProxyQueryConnection,
                &'static ProjectedBatch,
            )| {
                executor.execute_on_proxy_mapped(
                    proxy,
                    batch,
                    ProjectedBatchInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    ),
                    (),
                    |_| Ok(()),
                )
            },
        );
        let delete = future_size(
            |(executor, proxy, prepared, plan, identity): (
                &'static ProjectedBatchExecutor<'static>,
                &'static crate::ProxyQueryConnection,
                &'static PreparedProjectedBatchInvocation<'static>,
                &'static BatchPlan<'static>,
                &'static DatabaseExecutionIdentity,
            )| {
                executor.execute_proxy_delete(proxy, prepared, plan, identity, |_| Ok(()))
            },
        );
        let filtered_delete = future_size(
            |(executor, target, filter): (
                &'static crate::ProjectedManagerFilterExecutor<'static>,
                crate::QueryTarget<'static>,
                &'static crate::ProjectedManagerFilter,
            )| {
                executor.delete_on_target(
                    target,
                    filter,
                    crate::ProjectedManagerFilterInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    ),
                )
            },
        );
        let batch = future_size(
            |(executor, target, batch): (
                &'static ProjectedBatchExecutor<'static>,
                crate::QueryTarget<'static>,
                &'static ProjectedBatch,
            )| {
                executor.execute_on_target_mapped(
                    target,
                    batch,
                    ProjectedBatchInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    ),
                    (),
                    |_| Ok(()),
                )
            },
        );
        assert!(
            batch <= 11 * 1024,
            "batch future is {batch} bytes; find returning-query temporaries retained across an await"
        );
        assert!(
            filtered_delete <= 12 * 1024,
            "filtered delete future is {filtered_delete} bytes; find prepared batches duplicated across an await"
        );
        assert!(
            write <= 6400,
            "proxy write future is {write} bytes; find preparation state duplicated across an await"
        );
        assert!(
            delete <= 5120,
            "proxy delete future is {delete} bytes; find preparation state duplicated across an await"
        );
    }

    #[test]
    fn prepared_returning_explanations_preserve_native_and_proxy_chunk_schedules() {
        use crate::execution_program::{ExplainedStep, ProviderStatementKind};
        let installed = super::super::tests::allocation_installed();
        let identity = DatabaseExecutionIdentity::isolated("explain-returning-schedule");
        let model = TypeId::new(TypeKind::Entity, "person").unwrap();
        let batch = ProjectedBatch::try_new(
            &installed,
            model,
            ProjectedBatchOperation::Delete,
            ["0x20", "0x21", "0x22"]
                .into_iter()
                .map(|iid| ProjectedBatchRow::Delete { iid: iid.into() })
                .collect(),
        )
        .unwrap();
        let prepared = PreparedProjectedBatchInvocation::try_new(
            &installed,
            &batch,
            ProjectedBatchInvocationControl::capture(Default::default(), Default::default()),
        )
        .unwrap();
        let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
        limits.structural.input_rows = 2;
        let limits = Arc::new(limits);
        let executor = ProjectedBatchExecutor::new(&installed).returning_deleted();
        let native = executor
            .explain_prepared_native(
                &prepared,
                &identity,
                Some(&limits),
                crate::execution_program::PlanInspector::GIVEN,
            )
            .unwrap();
        let proxy = executor
            .explain_prepared_proxy(&prepared, &identity, Some(&limits))
            .unwrap();
        let native_kinds = native
            .steps
            .iter()
            .map(|step| match step {
                ExplainedStep::ProviderStatement { statement_kind, .. } => *statement_kind,
                _ => panic!("physical native phases"),
            })
            .collect::<Vec<_>>();
        let proxy_kinds = proxy
            .steps
            .iter()
            .flat_map(|step| match step {
                ExplainedStep::Bound {
                    statement_kinds, ..
                } => statement_kinds.clone(),
                _ => panic!("paired proxy plans"),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            native_kinds,
            [
                ProviderStatementKind::Read,
                ProviderStatementKind::Read,
                ProviderStatementKind::Write,
                ProviderStatementKind::Write
            ]
        );
        assert_eq!(
            proxy_kinds,
            [
                ProviderStatementKind::Read,
                ProviderStatementKind::Write,
                ProviderStatementKind::Read,
                ProviderStatementKind::Write
            ]
        );
        let native_text = native
            .steps
            .iter()
            .map(|step| match step {
                ExplainedStep::ProviderStatement { plan, .. } => plan.statements[0].clone(),
                _ => unreachable!(),
            })
            .collect::<Vec<_>>();
        let proxy_text = proxy
            .steps
            .iter()
            .flat_map(|step| match step {
                ExplainedStep::Bound { plan, .. } => plan.statements.clone(),
                _ => unreachable!(),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            native_text,
            [
                proxy_text[0].clone(),
                proxy_text[2].clone(),
                proxy_text[1].clone(),
                proxy_text[3].clone()
            ]
        );
    }

    #[test]
    fn prepared_native_explanation_covers_crud_and_unknown_key_postflight_without_io() {
        use crate::execution_program::{ExplainedStep, ProviderStatementKind};
        let installed = super::super::tests::allocation_installed();
        let identity = DatabaseExecutionIdentity::isolated("explain-native-manager");
        for kind in [TypeKind::Entity, TypeKind::Relation] {
            let template = super::super::tests::allocation_create(&installed, kind);
            let create = ProjectedCreate::try_new(
                &installed,
                template.type_id().clone(),
                template
                    .fields()
                    .keys()
                    .map(|field| {
                        (
                            field.clone(),
                            vec![super::super::tests::allocation_value(
                                &installed,
                                "PRIVATE_EXPLAIN_INPUT",
                            )],
                        )
                    })
                    .collect(),
                template
                    .roles()
                    .iter()
                    .map(|(role, players)| (role.clone(), players.clone()))
                    .collect(),
            )
            .unwrap();
            for operation in [
                ProjectedBatchOperation::Insert,
                ProjectedBatchOperation::Put,
                ProjectedBatchOperation::Update,
                ProjectedBatchOperation::Delete,
            ] {
                let row = match operation {
                    ProjectedBatchOperation::Insert | ProjectedBatchOperation::Put => {
                        ProjectedBatchRow::Create(create.clone())
                    }
                    ProjectedBatchOperation::Update => ProjectedBatchRow::Update {
                        iid: "0x20".into(),
                        replacement: create.clone(),
                    },
                    ProjectedBatchOperation::Delete => {
                        ProjectedBatchRow::Delete { iid: "0x20".into() }
                    }
                };
                let batch = ProjectedBatch::try_new(
                    &installed,
                    create.type_id().clone(),
                    operation,
                    vec![row],
                )
                .unwrap();
                let prepared = PreparedProjectedBatchInvocation::try_new(
                    &installed,
                    &batch,
                    ProjectedBatchInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    ),
                )
                .unwrap();
                let executor = ProjectedBatchExecutor::new(&installed);
                let explanation = executor
                    .explain_prepared_native(
                        &prepared,
                        &identity,
                        None,
                        crate::execution_program::PlanInspector::GIVEN,
                    )
                    .unwrap();
                if operation != ProjectedBatchOperation::Update {
                    assert!(
                        explanation.write_statements.max.unwrap_or(0) >= 1,
                        "{kind:?} {operation:?}"
                    );
                }
                let proxy = executor
                    .explain_prepared_proxy(&prepared, &identity, None)
                    .unwrap();
                assert!(
                    !String::from_utf8(proxy.canonical_bytes().unwrap())
                        .unwrap()
                        .contains("PRIVATE_EXPLAIN_INPUT")
                );
                let encoded = String::from_utf8(explanation.canonical_bytes().unwrap()).unwrap();
                assert!(!encoded.contains("PRIVATE_EXPLAIN_INPUT"));
                if operation == ProjectedBatchOperation::Update {
                    assert!(encoded.contains("missing_update_output_ordinals"));
                    assert!(encoded.contains("\"known\":null"));
                    assert!(
                        explanation.read_statements.max.unwrap() > explanation.read_statements.min
                    );
                }
                if operation == ProjectedBatchOperation::Delete {
                    let returning = executor
                        .returning_deleted()
                        .explain_prepared_native(
                            &prepared,
                            &identity,
                            None,
                            crate::execution_program::PlanInspector::GIVEN,
                        )
                        .unwrap();
                    assert!(matches!(
                        returning.steps.first(),
                        Some(ExplainedStep::ProviderStatement {
                            statement_kind: ProviderStatementKind::Read,
                            ..
                        })
                    ));
                    assert!(matches!(
                        returning.steps.last(),
                        Some(ExplainedStep::ProviderStatement {
                            statement_kind: ProviderStatementKind::Write,
                            ..
                        })
                    ));
                }
            }
        }
    }

    #[test]
    fn ordered_deletes_preserve_frozen_plans_and_matched_answers_in_all_projections() {
        use type_bridge_contract::fingerprint::SemanticProfileId;
        use type_bridge_contract::projection::{
            BindingTarget, CSymbolPrefix, ProjectionConfig, ProjectionHandler,
        };
        use type_bridge_contract::schema::DocumentId;
        use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};
        let source = include_str!("../../../../tests/contracts/sdk_conformance/models/schema.yaml");
        let declared = normalize_documents(
            &SchemaDocumentSet::parse([(DocumentId::new("models.yaml").unwrap(), source)]).unwrap(),
        )
        .unwrap();
        for profile in ["typedb-3.12.1/v1", "typedb-3.13.6/v1"] {
            let resolved = resolve(&declared, &SemanticProfileId::new(profile).unwrap()).unwrap();
            let authority = type_bridge_schema::build_schema_authority(
                &declared,
                declared.required_capabilities(),
                &type_bridge_schema::ManagedDeltaContext::new(
                    type_bridge_contract::managed_scope::ManagedScopeId::new(
                        "schema-codegen-acceptance",
                    )
                    .unwrap(),
                    SemanticProfileId::new(profile).unwrap(),
                    type_bridge_schema::schema_authority_capability_vocabulary(),
                ),
            )
            .unwrap();
            for (target, config, handler) in [
                (
                    BindingTarget::Python,
                    ProjectionConfig::python(),
                    ProjectionHandler::python_v2(),
                ),
                (
                    BindingTarget::TypeScript,
                    ProjectionConfig::typescript(),
                    ProjectionHandler::typescript_v2(),
                ),
                (
                    BindingTarget::Rust,
                    ProjectionConfig::rust(),
                    ProjectionHandler::rust_v2(),
                ),
                (
                    BindingTarget::C,
                    ProjectionConfig::c(CSymbolPrefix::new("ordered_delete").unwrap()),
                    ProjectionHandler::c_v2(),
                ),
            ] {
                let installed = InstalledRuntimeProjection::try_new(
                    project(&resolved, target, &config, &[handler], &[]).unwrap(),
                )
                .unwrap()
                .with_schema_authority(&authority);
                for (kind, label, scenario, record) in [
                    (TypeKind::Entity, "person", "entity_delete", "data-ada"),
                    (
                        TypeKind::Relation,
                        "network-link",
                        "role_delete",
                        "link-forward",
                    ),
                ] {
                    for (single, count) in [(true, 1), (false, 1), (false, 2)] {
                        let batch = if single {
                            ProjectedBatch::try_single_delete(
                                &installed,
                                TypeId::new(kind, label).unwrap(),
                                "0x10".into(),
                                &ProjectedBatchInvocationControl::capture(
                                    Default::default(),
                                    Default::default(),
                                ),
                            )
                        } else {
                            ProjectedBatch::try_new(
                                &installed,
                                TypeId::new(kind, label).unwrap(),
                                ProjectedBatchOperation::Delete,
                                ["0x10", "0x11"]
                                    .into_iter()
                                    .take(count)
                                    .map(|iid| ProjectedBatchRow::Delete { iid: iid.into() })
                                    .collect(),
                            )
                        }
                        .unwrap();
                        let prepared = PreparedProjectedBatchInvocation::try_new(
                            &installed,
                            &batch,
                            ProjectedBatchInvocationControl::capture(
                                Default::default(),
                                Default::default(),
                            ),
                        )
                        .unwrap();
                        let identity = DatabaseExecutionIdentity::isolated("ordered-delete");
                        let plan =
                            BatchPlan::compile(&installed, &prepared, &identity, false, None)
                                .unwrap();
                        let native = plan.native_delete(plan.delete_rows().unwrap()).unwrap();
                        assert_eq!(matched_delete(native.local()), single);
                        if single {
                            assert!(native.local().given_rows().is_none());
                            let mut actual: Value =
                                serde_json::from_slice(&native.local().canonical_bytes().unwrap())
                                    .unwrap();
                            // The twin normalizer only renames this one binding and recorded IID.
                            actual["bindings"][0]["variable"] = serde_json::json!("b0");
                            actual["pipeline"][0]["patterns"][1]["iid"] =
                                serde_json::json!(format!("@record/{record}"));
                            let path = format!(
                                "{}/../../../tests/contracts/sdk_conformance/models/plans/{}/ordered_distinct_collections.{scenario}.json",
                                env!("CARGO_MANIFEST_DIR"),
                                profile.replace('/', "_")
                            );
                            let expected: Value =
                                serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
                            assert_eq!(
                                serde_json::json!([{ "plan": actual, "rows": [] }]),
                                expected
                            );
                        } else {
                            assert_eq!(native.local().given_rows().unwrap().len(), count);
                            assert_eq!(native.local().inputs().len(), 2);
                            assert_eq!(native.local().pipeline().len(), 2);
                            if kind == TypeKind::Relation && count == 2 {
                                let mut actual: Value = serde_json::from_slice(
                                    &native.local().canonical_bytes().unwrap(),
                                )
                                .unwrap();
                                for (index, record) in
                                    ["link-forward", "link-return"].into_iter().enumerate()
                                {
                                    actual["bindings"][index]["variable"] =
                                        serde_json::json!(format!("b{index}"));
                                    actual["given_rows"][index][1]["value"] =
                                        serde_json::json!(format!("@record/{record}"));
                                }
                                let rows = actual["given_rows"].clone();
                                let path = format!(
                                    "{}/../../../tests/contracts/sdk_conformance/models/plans/{}/relation_batch_update_delete_atomic.delete.json",
                                    env!("CARGO_MANIFEST_DIR"),
                                    profile.replace('/', "_")
                                );
                                let expected: Value =
                                    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
                                assert_eq!(
                                    serde_json::json!([{ "plan": actual, "rows": rows }]),
                                    expected
                                );
                            }
                            let mut identities = DeleteIdentityConsumer::new(count).unwrap();
                            accept_native_answer(
                                native.local(),
                                query_plan_exec::PlanAnswer::Rows(vec![]),
                                Reply::Mutation,
                                &mut identities,
                            )
                            .unwrap();
                            assert!(
                                accept_native_answer(
                                    native.local(),
                                    query_plan_exec::PlanAnswer::Matched(0),
                                    Reply::Mutation,
                                    &mut identities
                                )
                                .is_err()
                            );
                            continue;
                        }
                        let mut identities = DeleteIdentityConsumer::new(count).unwrap();
                        for matched in [0, count as u64] {
                            accept_native_answer(
                                native.local(),
                                query_plan_exec::PlanAnswer::Matched(matched),
                                Reply::MatchedDeletion,
                                &mut identities,
                            )
                            .unwrap();
                        }
                        identities.finish(&plan).unwrap();
                        for wrong in [
                            query_plan_exec::PlanAnswer::Rows(vec![]),
                            query_plan_exec::PlanAnswer::Documents(vec![]),
                        ] {
                            assert!(
                                accept_native_answer(
                                    native.local(),
                                    wrong,
                                    Reply::MatchedDeletion,
                                    &mut identities
                                )
                                .is_err()
                            );
                        }
                        let mut consumer = Consumer {
                            record: &mut |_: &AnswerItem| {},
                            inner: &mut identities,
                            plan: native.local(),
                            reply: Reply::MatchedDeletion,
                            deferred: None,
                            documents: Default::default(),
                        };
                        assert_eq!(
                            consumer
                                .decode(AnswerItem::Row(serde_json::json!({})))
                                .unwrap(),
                            AnswerControl::Continue
                        );
                        assert!(
                            consumer
                                .decode(AnswerItem::Document(serde_json::json!({})))
                                .is_err()
                        );
                    }
                }
            }
        }
    }

    fn rows(values: Vec<(i64, String)>) -> GivenRowsSpec {
        GivenRowsSpec {
            variables: vec!["ordinal".into(), "field".into()],
            rows: values
                .into_iter()
                .map(|(ordinal, value)| {
                    vec![GivenValue::Integer(ordinal), GivenValue::String(value)]
                })
                .collect(),
        }
    }
    fn exact(rows: &GivenRowsSpec) -> usize {
        let canonical = rows
            .rows
            .iter()
            .map(|row| {
                type_bridge_contract::query_plan::InputRow::new(
                    row.iter()
                        .cloned()
                        .map(build::canonical)
                        .collect::<std::result::Result<_, _>>()
                        .unwrap(),
                )
            })
            .collect::<Vec<_>>();
        given_rows_bytes(&canonical).unwrap() as usize
    }

    #[test]
    fn streamed_static_source_keeps_its_actual_provider_type() {
        use crate::plan_builders::authority::PlanAuthority;
        use crate::plan_builders::bulk_write::{WriteKind, WriteRow, WriteShape, write_many};
        use type_bridge_contract::fingerprint::SemanticProfileId;
        use type_bridge_contract::id::AttributeId;
        use type_bridge_contract::schema_fingerprint::ManagedSemanticSchemaFingerprint;
        use type_bridge_contract::value::CanonicalValue;

        let account = TypeId::new(TypeKind::Entity, "account").unwrap();
        let balance =
            OwnsFactId::new(account.clone(), AttributeId::new("balance").unwrap()).unwrap();
        let fields = (0..300)
            .map(|value| (balance.clone(), CanonicalValue::Long(value)))
            .collect::<Vec<_>>();
        let authority = PlanAuthority::new(
            crate::query_plan_exec::race::schema(),
            ManagedSemanticSchemaFingerprint::compute(
                SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
                b"streamed-static-source",
            )
            .unwrap(),
        );
        for (single_input, roots) in [(false, 1), (true, 1), (true, 2)] {
            for actual_type in ["account", "wrong-provider-type"] {
                let mut program = write_many(
                    &authority,
                    WriteKind::Insert,
                    WriteShape {
                        type_id: &account,
                        keys: &[],
                        cleared_fields: &[],
                        cleared_roles: &[],
                        document_roles: vec![],
                        include_subtypes: false,
                        return_documents: false,
                        references_see_prior_writes: false,
                        single_input,
                    },
                    &[WriteRow {
                        iid: None,
                        fields: &fields,
                        players: &[],
                    }],
                )
                .unwrap()
                .prepare_static()
                .unwrap();
                assert!(program.records_answers());
                let step = program.next().unwrap().unwrap();
                let type_bridge_contract::query_plan::QueryOutput::Rows { columns } =
                    step.plan.local().output()
                else {
                    panic!("allocation answers ordinal and root")
                };
                let mut row = serde_json::Map::new();
                row.insert(
                    step.plan.local().bindings()[usize::from(columns[0].get())]
                        .variable()
                        .as_str()
                        .into(),
                    serde_json::json!({"kind":"value", "value":CanonicalValue::Long(0)}),
                );
                row.insert(step.plan.local().bindings()[usize::from(columns[1].get())].variable().as_str().into(), serde_json::json!({"kind":"thing", "iid":"0x10", "type_id":{"kind":"entity", "label":actual_type}}));
                let mut answers = vec![AnswerItem::Row(row.clone().into())];
                if roots == 2 {
                    row.insert(step.plan.local().bindings()[usize::from(columns[1].get())].variable().as_str().into(), serde_json::json!({"kind":"thing", "iid":"0x20", "type_id":{"kind":"entity", "label":actual_type}}));
                    answers.push(AnswerItem::Row(row.into()));
                }
                record_static_answer(&mut program, &step, answers, true).unwrap();
                program.accept_identity(&step, Some("0x10".into())).unwrap();
                let next = program.next();
                if roots == 2 {
                    assert_eq!(
                        next.err().unwrap().code().as_str(),
                        "query_stage_result_ref_rows"
                    );
                } else if actual_type == "account" {
                    let next = next.unwrap().unwrap();
                    next.check_identity("0x10").unwrap();
                    assert!(next.check_identity("0xff").is_err());
                } else {
                    assert_eq!(
                        next.err().unwrap().code().as_str(),
                        "query_stage_result_ref_answer"
                    );
                }
            }
        }
        let mut targets = write_many(
            &authority,
            WriteKind::Attach,
            WriteShape {
                type_id: &account,
                keys: &[],
                cleared_fields: &[],
                cleared_roles: &[],
                document_roles: vec![],
                include_subtypes: false,
                return_documents: false,
                references_see_prior_writes: false,
                single_input: false,
            },
            &["0x10", "0x20"].map(|iid| WriteRow {
                iid: Some(iid),
                fields: &[],
                players: &[],
            }),
        )
        .unwrap();
        let step = targets.next().unwrap().unwrap();
        step.check_identity("0x10").unwrap();
        step.check_identity("0x20").unwrap();
        assert_eq!(
            step.check_identity("0xff").unwrap_err().code().as_str(),
            "provider_identity_mismatch"
        );
    }

    #[test]
    fn canonical_input_boundary_uses_a_conservative_fast_guard_and_exact_slow_path() {
        let just_under = rows(
            (0..4)
                .map(|ordinal| (ordinal, "x".repeat(MAX_CANONICAL_STRING_BYTES - 128)))
                .collect(),
        );
        let size = exact(&just_under);
        assert!(
            size < MAX_INPUT_BYTES && size > MAX_INPUT_BYTES - 1024,
            "{size}"
        );
        assert!(input_upper_bound(&just_under) > MAX_INPUT_BYTES);
        assert_eq!(input_chunks(just_under, false).unwrap().len(), 1);

        let escaped = rows(vec![(0, "\0".repeat((MAX_INPUT_BYTES - 1030) / 6))]);
        let size = exact(&escaped);
        assert!(
            size > MAX_INPUT_BYTES - 2048 && size < MAX_INPUT_BYTES,
            "{size}"
        );
        assert!(input_upper_bound(&escaped) >= size);
        assert!(input_upper_bound(&escaped) <= MAX_INPUT_BYTES);
        assert_eq!(input_chunks(escaped, false).unwrap().len(), 1);
    }

    #[test]
    fn attach_input_reserves_target_iids_on_the_exact_size_path() {
        let empty = rows(
            (0..4)
                .map(|ordinal| (ordinal, "x".repeat(MAX_CANONICAL_STRING_BYTES - 128)))
                .collect(),
        );
        let mut attach = GivenRowsSpec {
            variables: vec!["ordinal".into(), "target".into(), "field".into()],
            rows: empty
                .rows
                .into_iter()
                .map(|mut row| {
                    row.insert(1, GivenValue::String(String::new()));
                    row
                })
                .collect(),
        };
        assert!(exact(&attach) < MAX_INPUT_BYTES);
        assert!(exact(&attach) + 4 * MAX_PROVIDER_IID_BYTES as usize > MAX_INPUT_BYTES);
        let chunks =
            input_chunks_reserved(attach.clone(), false, MAX_PROVIDER_IID_BYTES as usize).unwrap();
        assert_eq!(chunks.len(), 2);
        let iid = format!("0x{}", "a".repeat(MAX_PROVIDER_IID_BYTES as usize - 2));
        for mut chunk in chunks {
            for row in &mut chunk.rows {
                row[1] = GivenValue::String(iid.clone());
            }
            assert!(exact(&chunk) <= MAX_INPUT_BYTES);
        }
        // A complete ordinal remains atomic even when its later identities grow.
        for row in &mut attach.rows {
            row[0] = GivenValue::Integer(0);
        }
        assert_eq!(
            input_chunks_reserved(attach, false, MAX_PROVIDER_IID_BYTES as usize)
                .unwrap_err()
                .code()
                .as_str(),
            "projected_batch_input_unit_byte_limit"
        );
    }

    #[test]
    fn canonical_input_split_preserves_whole_ordinals_and_refuses_an_oversized_unit() {
        let text = "x".repeat(MAX_CANONICAL_STRING_BYTES - 128);
        let split = input_chunks(
            rows((0..5).map(|ordinal| (ordinal, text.clone())).collect()),
            false,
        )
        .unwrap();
        assert_eq!(
            split.iter().map(|rows| rows.rows.len()).collect::<Vec<_>>(),
            [4, 1]
        );
        assert!(split.iter().all(|rows| exact(rows) <= MAX_INPUT_BYTES));
        let error =
            input_chunks(rows((0..5).map(|_| (0, text.clone())).collect()), false).unwrap_err();
        assert_eq!(
            error.code().as_str(),
            "projected_batch_input_unit_byte_limit"
        );
    }
}
