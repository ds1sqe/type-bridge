//! Controlled single writes retain the common single-plan compiler.

use super::*;
use crate::plan_builders::BuiltPlan;
use crate::projected_batch::PreparedProjectedBatchInvocation;
use crate::projected_batch_executor::{ExecutionLedger, native_request_bytes};
use type_bridge_contract::error_code::ErrorCode;

/// Direct target for one controlled single-input write.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub enum WriteTarget<'a> {
    /// Own and complete one write transaction.
    Database(&'a Database),
    /// Reuse the caller's write transaction.
    Transaction(&'a TransactionContext),
}

pub(crate) enum WriteModel {
    Entity(PreparedEntityCreate),
    Relation(PreparedRelationCreate),
}

pub(crate) struct SingleWrite {
    model: WriteModel,
    pub(crate) plan: BuiltPlan,
}

struct PreparedProxySingle {
    single: SingleWrite,
    diagnostic: Option<BuiltPlan>,
    entries: Vec<type_bridge_contract::query_remote::StagedPlan>,
    ledger: ExecutionLedger,
}

impl SingleWrite {
    pub(crate) fn keys(&self) -> &[(OwnsFactId, CanonicalValue)] {
        match &self.model {
            WriteModel::Entity(model) => &model.plan_write.keys,
            WriteModel::Relation(model) => &model.plan_write.keys,
        }
    }
}

fn native_single_query_ledger(
    prepared: &PreparedProjectedBatchInvocation<'_>,
    query: &crate::session::staged::StagedQuery,
) -> Result<ExecutionLedger, SdkExecutionDiagnostic> {
    let mut ledger = ExecutionLedger::new(
        prepared.limits(),
        prepared.batch().resource_measure().bytes(),
    );
    ledger.charge_preflight(native_request_bytes(query)?, 1)?;
    Ok(ledger)
}

impl ProjectedCrudExecutor<'_> {
    fn prepare_proxy_single_input<'a>(
        &self,
        proxy: &crate::ProxyQueryConnection,
        batch: &'a ProjectedBatch,
        control: ProjectedBatchInvocationControl,
    ) -> Result<(PreparedProjectedBatchInvocation<'a>, WriteModel), SdkExecutionDiagnostic> {
        let invocation = PreparedProjectedBatchInvocation::try_new(
            self.installed,
            batch,
            control.constrained_by(Some(proxy.answer_limits())),
        )?;
        invocation.check_control()?;
        let replacement = single_write_replacement(batch)?;
        crate::projected_batch_executor::validate_provider_write_inputs(&[batch
            .row_at(0)
            .expect("one checked single write row")])?;
        let model =
            self.prepare_write_model(batch.model(), replacement, proxy.execution_identity())?;
        Ok((invocation, model))
    }

    fn prepare_proxy_single_program(
        &self,
        invocation: &PreparedProjectedBatchInvocation<'_>,
        model: WriteModel,
        query_limits: Option<&Arc<type_bridge_contract::limits::QueryLimits>>,
    ) -> Result<Option<PreparedProxySingle>, SdkExecutionDiagnostic> {
        let batch = invocation.batch();
        let authority = self
            .installed
            .plan_authority_with_query_limits(query_limits)
            .map_err(|error| plan_build_failure(&error, batch.model()))?;
        let Some(single) = self.compile_controlled_write(
            batch,
            single_write_replacement(batch)?,
            model,
            &authority,
        )?
        else {
            return Ok(None);
        };
        let entry = |plan: &BuiltPlan| {
            type_bridge_contract::query_remote::StagedPlan::new(
                plan.local(),
                plan.local().given_rows().unwrap_or_default().to_vec(),
                authority.declared(),
            )
            .map_err(|error| plan_build_failure(&error, batch.model()))
        };
        let mut entries = vec![entry(&single.plan)?];
        let diagnostic = self.single_update_diagnostic(&authority, batch, &single)?;
        if let Some(diagnostic) = &diagnostic {
            entries.push(entry(diagnostic)?);
        }
        let ledger = ExecutionLedger::for_inline_proxy_mutation(
            invocation.limits(),
            batch.resource_measure().bytes(),
            diagnostic.is_some(),
        )?;
        Ok(Some(PreparedProxySingle {
            single,
            diagnostic,
            entries,
            ledger,
        }))
    }

    fn prepare_native_single_input<'a>(
        &self,
        target: WriteTarget<'_>,
        batch: &'a ProjectedBatch,
        control: ProjectedBatchInvocationControl,
    ) -> Result<PreparedProjectedBatchInvocation<'a>, SdkExecutionDiagnostic> {
        if batch.len() != 1 {
            return Err(crate::projected_batch_executor::diagnostic_at_type(
                ErrorCode::PROJECTED_CRUD_SINGLE_ROW_REQUIRED,
                "Single-write execution requires exactly one input row",
                batch.model(),
            ));
        }
        let ceiling = match target {
            WriteTarget::Database(database) => database.answer_limits(),
            WriteTarget::Transaction(transaction) => transaction.answer_limits(),
        };
        let invocation = PreparedProjectedBatchInvocation::try_new(
            self.installed,
            batch,
            control.constrained_by(ceiling),
        )?;
        if let WriteTarget::Transaction(transaction) = target
            && transaction.tx_type() != TxType::Write
        {
            return Err(crate::projected_batch_executor::diagnostic_at_type(
                ErrorCode::TRANSACTION_TYPE_MISMATCH,
                "Projected batch execution requires a borrowed write transaction",
                batch.model(),
            ));
        }
        invocation.check_control()?;
        Ok(invocation)
    }

    fn prepare_native_single_program(
        &self,
        target: WriteTarget<'_>,
        invocation: &PreparedProjectedBatchInvocation<'_>,
        identity: &DatabaseExecutionIdentity,
        given: bool,
        record_lowering: bool,
    ) -> Result<
        Option<(
            SingleWrite,
            crate::session::staged::StagedQuery,
            ExecutionLedger,
        )>,
        SdkExecutionDiagnostic,
    > {
        let (version, query_limits) = match target {
            WriteTarget::Database(database) => {
                (database.server_version(), database.shared_query_limits())
            }
            WriteTarget::Transaction(transaction) => (
                transaction.server_version(),
                transaction.shared_query_limits(),
            ),
        };
        let options = crate::execution_program::LowerOptions::for_server(given, version.as_ref());
        crate::projected_batch_executor::require_native_provider(version)?;
        let Some(single) =
            self.prepare_controlled_write(invocation.batch(), identity, query_limits)?
        else {
            return Ok(None);
        };
        let query = crate::query_plan_exec::prepare_statement(
            single.plan.local(),
            options,
            record_lowering,
        )
        .map_err(|error| plan_build_failure(&error, invocation.batch().model()))?;
        let ledger = native_single_query_ledger(invocation, &query)?;
        invocation.check_control()?;
        Ok(Some((single, query, ledger)))
    }

    fn finish_native_single_preparation(
        target: WriteTarget<'_>,
        plan: &BuiltPlan,
        mode: ExecutionMode<'_>,
        invocation: &PreparedProjectedBatchInvocation<'_>,
        ledger: &ExecutionLedger,
    ) -> Result<crate::session::backend::AnswerLimits, SdkExecutionDiagnostic> {
        let model = invocation.batch().model();
        let version = match target {
            WriteTarget::Database(database) => database.server_version(),
            WriteTarget::Transaction(transaction) => {
                transaction
                    .require_mutation_transaction()
                    .map_err(|error| mode.orm_at_type(error, SdkProviderOperation::Write, model))?;
                transaction.server_version()
            }
        };
        crate::query_plan_exec::check_provider(plan.local(), version)
            .map_err(crate::query_plan_exec::plan_diagnostic_error)
            .map_err(|error| mode.orm_at_type(error, SdkProviderOperation::Write, model))?;
        invocation.check_control()?;
        let mut policy = invocation.limits();
        policy.items = ledger.remaining_items();
        policy.bytes = ledger.remaining_bytes();
        crate::query_plan_exec::plan_answer_limits(
            policy,
            invocation.cancellation(),
            invocation.deadline(),
        )
        .map_err(|error| mode.orm_at_type(error, SdkProviderOperation::Write, model))
    }

    /// Validate and retain the one input of a controlled write before dispatch.
    #[doc(hidden)]
    pub fn single_controlled_write_batch(
        &self,
        model: &TypeId,
        operation: ProjectedBatchOperation,
        row: ProjectedBatchRow,
        control: &ProjectedBatchInvocationControl,
    ) -> Result<ProjectedBatch, SdkExecutionDiagnostic> {
        ProjectedBatch::try_single_write(self.installed, model.clone(), operation, row, control)
    }

    /// Execute one single write on its connection-selected target.
    ///
    /// Direct targets materialize and map before commit. Proxy targets receive
    /// an already committed reply before hydration, the final control check,
    /// and mapping; failures there use `CommitError::proxy_projection_failure`
    /// to preserve the remote commit outcome.
    #[doc(hidden)]
    pub async fn execute_single_write_on_target<T, F>(
        &self,
        target: crate::QueryTarget<'_>,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
        mapper: F,
    ) -> Result<T, crate::QueryTargetError>
    where
        F: FnOnce(WriteResult<ProjectedThing>) -> Result<T, SdkExecutionDiagnostic>,
    {
        if !batch.is_single_write() || batch.len() != 1 {
            return Err(single_batch_result_invalid(batch.model()).into());
        }
        match target {
            crate::QueryTarget::Database(database) => self
                .execute_controlled_single_write(
                    WriteTarget::Database(database),
                    batch,
                    control,
                    mapper,
                )
                .await
                .map_err(Into::into),
            crate::QueryTarget::Transaction(transaction) => self
                .execute_controlled_single_write(
                    WriteTarget::Transaction(transaction),
                    batch,
                    control,
                    mapper,
                )
                .await
                .map_err(Into::into),
            crate::QueryTarget::Proxy(proxy) => {
                self.execute_proxy_single_write(proxy, batch, control, mapper)
                    .await
            }
        }
    }

    async fn execute_proxy_single_write<T, F>(
        &self,
        proxy: &crate::ProxyQueryConnection,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
        mapper: F,
    ) -> Result<T, crate::QueryTargetError>
    where
        F: FnOnce(WriteResult<ProjectedThing>) -> Result<T, SdkExecutionDiagnostic>,
    {
        let (prepared, model) = self.prepare_proxy_single_input(proxy, batch, control)?;
        let identity = proxy.execution_identity();
        // Proxy policy requires I/O. Inspection calls the same final preparation
        // with its captured/provisional policy; neither path skips staged admission.
        let query_limits = proxy
            .manager_write_query_limits(prepared.deadline(), prepared.cancellation())
            .await?;
        let Some(PreparedProxySingle {
            single,
            diagnostic,
            entries,
            mut ledger,
        }) = self.prepare_proxy_single_program(&prepared, model, query_limits.as_ref())?
        else {
            return Box::pin(
                ProjectedBatchExecutor::new(self.installed).execute_single_on_proxy_mapped(
                    proxy,
                    batch,
                    prepared.into_control(),
                    mapper,
                ),
            )
            .await;
        };
        let statement_count = entries.len();
        crate::execution_program::trace_program(|| {
            crate::execution_program::explain_mutation_program(
                crate::QueryTarget::Proxy(proxy),
                &single.plan,
                diagnostic.as_ref(),
            )
            .map_err(|error| error.code().as_str().to_owned())
        });
        proxy
            .execute_write_stack_mapped(
                entries,
                prepared.limits(),
                prepared.cancellation(),
                prepared.deadline(),
                |mut answers| {
                    if answers.len() != statement_count {
                        return Err(write_plan_invalid(batch.model()));
                    }
                    let mismatch = diagnostic.as_ref().map(|_| answers.pop().unwrap());
                    let Some(PlanAnswer::Documents(documents)) = answers.pop() else {
                        return Err(write_plan_invalid(batch.model()));
                    };
                    if documents.is_empty() && matches!(mismatch, Some(PlanAnswer::Exists(true))) {
                        return Ok(Err(key_update_refused(batch.model())));
                    }
                    let things = self.hydrate_controlled_documents(
                        identity,
                        batch,
                        &single,
                        &documents,
                        ExecutionMode::default(),
                    )?;
                    ledger.charge_projected(things.items())?;
                    prepared.check_control()?;
                    mapper(things).map(Ok)
                },
            )
            .await
            .map_err(|error| crate::QueryTargetError::Commit(Box::new(error)))?
            .map_err(Into::into)
    }

    /// Execute one direct write and map its complete answer before committing.
    ///
    /// Binding compatibility adapters use this boundary to retain their result
    /// shape without moving policy preflight or materialization after commit.
    /// Proxy targets use `execute_single_write_on_target` and map after the
    /// server commits.
    #[doc(hidden)]
    pub async fn execute_controlled_single_write<T, F>(
        &self,
        target: WriteTarget<'_>,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
        mapper: F,
    ) -> Result<T, SdkExecutionDiagnostic>
    where
        F: FnOnce(WriteResult<ProjectedThing>) -> Result<T, SdkExecutionDiagnostic>,
    {
        self.execute_controlled_single_write_with_mode(
            target,
            batch,
            control,
            ExecutionMode::default(),
            mapper,
        )
        .await
    }

    /// Map a borrowed single write while retaining the Rust facade's original
    /// provider cause and compatibility phase under the mutation lease.
    #[doc(hidden)]
    pub async fn execute_single_write_in_transaction_with_compatibility<T, F>(
        &self,
        transaction: &TransactionContext,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
        mapper: F,
    ) -> Result<T, ProjectedCrudCompatibilityFailure>
    where
        F: FnOnce(WriteResult<ProjectedThing>) -> Result<T, SdkExecutionDiagnostic>,
    {
        let capture = CompatibilityCapture::default();
        let result = self
            .execute_controlled_single_write_with_mode(
                WriteTarget::Transaction(transaction),
                batch,
                control,
                ExecutionMode::compatibility(&capture),
                mapper,
            )
            .await;
        compatibility_result(result, &capture)
    }

    async fn execute_controlled_single_write_with_mode<T, F>(
        &self,
        target: WriteTarget<'_>,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
        mode: ExecutionMode<'_>,
        mapper: F,
    ) -> Result<T, SdkExecutionDiagnostic>
    where
        F: FnOnce(WriteResult<ProjectedThing>) -> Result<T, SdkExecutionDiagnostic>,
    {
        let prepared = self.prepare_native_single_input(target, batch, control)?;
        let identity = match target {
            WriteTarget::Database(database) => database.execution_identity(),
            WriteTarget::Transaction(transaction) => transaction.execution_identity().clone(),
        };
        let given = match target {
            WriteTarget::Database(database) => database.supports_given_stage(),
            WriteTarget::Transaction(transaction) => await_crud_controlled(
                transaction.supports_given_stage(),
                prepared.deadline(),
                prepared.cancellation(),
            )
            .await
            .map_err(|error| {
                mode.controlled_crud_orm(error, SdkProviderOperation::Write, batch.model())
            })?,
        };
        let Some((single, query, mut ledger)) =
            self.prepare_native_single_program(target, &prepared, &identity, given, true)?
        else {
            return Box::pin(self.execute_forced_single_write(target, batch, prepared, mapper))
                .await;
        };
        match target {
            WriteTarget::Database(database) => {
                let transaction = await_crud_controlled(
                    database.transaction_context(TxType::Write),
                    prepared.deadline(),
                    prepared.cancellation(),
                )
                .await
                .map_err(|error| {
                    mode.controlled_crud_orm(
                        error,
                        SdkProviderOperation::OpenWriteTransaction,
                        batch.model(),
                    )
                })?;
                let result = self
                    .run_controlled_write(
                        &transaction,
                        &prepared,
                        &single,
                        query,
                        &mut ledger,
                        mapper,
                        mode,
                    )
                    .await;
                match result.and_then(|thing| prepared.check_control().map(|()| thing)) {
                    Ok(thing) => {
                        transaction.commit_sdk().await.map_err(|error| {
                            append_path(
                                error,
                                [SdkDiagnosticPathSegment::Type(batch.model().clone())],
                            )
                        })?;
                        Ok(thing)
                    }
                    Err(primary) => {
                        let _ = await_crud_controlled(
                            transaction.rollback(),
                            prepared.deadline(),
                            prepared.cancellation(),
                        )
                        .await;
                        Err(primary)
                    }
                }
            }
            WriteTarget::Transaction(transaction) => {
                self.run_controlled_write(
                    transaction,
                    &prepared,
                    &single,
                    query,
                    &mut ledger,
                    mapper,
                    mode,
                )
                .await
            }
        }
    }

    async fn execute_forced_single_write<T, F>(
        &self,
        target: WriteTarget<'_>,
        batch: &ProjectedBatch,
        prepared: PreparedProjectedBatchInvocation<'_>,
        mapper: F,
    ) -> Result<T, SdkExecutionDiagnostic>
    where
        F: FnOnce(WriteResult<ProjectedThing>) -> Result<T, SdkExecutionDiagnostic>,
    {
        let mapper = |result| {
            single_batch_write_result(result, batch.model())
                .and_then(mapper)
                .map(Some)
        };
        let control = prepared.into_control();
        let executor = ProjectedBatchExecutor::new(self.installed);
        let result = match target {
            WriteTarget::Database(database) => {
                executor
                    .execute_mapped(database, batch, control, None, mapper)
                    .await
            }
            WriteTarget::Transaction(transaction) => {
                executor
                    .execute_in_transaction_mapped(transaction, batch, control, None, mapper)
                    .await
            }
        }?;
        result.ok_or_else(|| single_batch_result_invalid(batch.model()))
    }

    /// Inspect one manager write through its inline compiler or normal batch fallback.
    /// Uses captured policy without opening a transaction or fetching capabilities.
    pub fn explain_single_write_on_target(
        &self,
        target: crate::QueryTarget<'_>,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
    ) -> Result<crate::execution_program::ExecutionProgramExplanation, crate::QueryTargetError>
    {
        if !batch.is_single_write() || batch.len() != 1 {
            return Err(single_batch_result_invalid(batch.model()).into());
        }
        let limits = target.captured_manager_query_limits();
        if let crate::QueryTarget::Proxy(proxy) = target {
            let (invocation, model) = self.prepare_proxy_single_input(proxy, batch, control)?;
            let Some(prepared) =
                self.prepare_proxy_single_program(&invocation, model, limits.as_ref())?
            else {
                return ProjectedBatchExecutor::new(self.installed)
                    .explain_on_target(target, batch, invocation.into_control())
                    .map_err(Into::into);
            };
            return crate::execution_program::explain_mutation_program(
                target,
                &prepared.single.plan,
                prepared.diagnostic.as_ref(),
            )
            .map(|program| limits.annotate(program))
            .map_err(|error| {
                crate::QueryTargetError::Direct(crate::plan_builders::manager::diagnostic(error))
            });
        }
        let native = match target {
            crate::QueryTarget::Database(database) => WriteTarget::Database(database),
            crate::QueryTarget::Transaction(transaction) => WriteTarget::Transaction(transaction),
            crate::QueryTarget::Proxy(_) => unreachable!(),
        };
        let invocation = self.prepare_native_single_input(native, batch, control)?;
        let identity = match native {
            WriteTarget::Database(database) => database.execution_identity(),
            WriteTarget::Transaction(transaction) => transaction.execution_identity().clone(),
        };
        let given = match native {
            WriteTarget::Database(database) => database.supports_given_stage(),
            WriteTarget::Transaction(transaction) => transaction.captured_given_stage(),
        };
        let Some((single, query, ledger)) =
            self.prepare_native_single_program(native, &invocation, &identity, given, false)?
        else {
            return ProjectedBatchExecutor::new(self.installed)
                .explain_on_target(target, batch, invocation.into_control())
                .map_err(Into::into);
        };
        Self::finish_native_single_preparation(
            native,
            &single.plan,
            ExecutionMode::default(),
            &invocation,
            &ledger,
        )?;
        let authority = self
            .installed
            .plan_authority_with_query_limits(limits.as_ref())
            .map_err(|error| plan_build_failure(&error, batch.model()))?;
        let diagnostic = self.single_update_diagnostic(&authority, batch, &single)?;
        crate::execution_program::describe_mutation_program(
            target,
            &single.plan,
            &query,
            diagnostic.as_ref(),
        )
        .map(|program| {
            limits.annotate(program.with_statement_limit(invocation.limits().statements))
        })
        .map_err(|error| {
            crate::QueryTargetError::Direct(crate::plan_builders::manager::diagnostic(error))
        })
    }

    fn single_update_diagnostic(
        &self,
        authority: &PlanAuthority,
        batch: &ProjectedBatch,
        single: &SingleWrite,
    ) -> Result<Option<BuiltPlan>, SdkExecutionDiagnostic> {
        if let Some((_, ProjectedBatchRow::Update { iid, .. })) = batch.row_at(0)
            && !single.keys().is_empty()
        {
            return crate::plan_builders::write::mismatched_keys(
                authority,
                ValueTransport::Given,
                batch.model(),
                UpdateSelection::Iid(iid),
                single.keys(),
            )
            .map(Some)
            .map_err(|error| plan_build_failure(&error, batch.model()));
        }
        Ok(None)
    }

    pub(crate) fn prepare_controlled_write(
        &self,
        batch: &ProjectedBatch,
        identity: &DatabaseExecutionIdentity,
        query_limits: Option<&Arc<type_bridge_contract::limits::QueryLimits>>,
    ) -> Result<Option<SingleWrite>, SdkExecutionDiagnostic> {
        let replacement = single_write_replacement(batch)?;
        crate::projected_batch_executor::validate_provider_write_inputs(&[batch
            .row_at(0)
            .expect("one validated write row")])?;
        let authority = self
            .installed
            .plan_authority_with_query_limits(query_limits)
            .map_err(|error| plan_build_failure(&error, batch.model()))?;
        let model = self.prepare_write_model(batch.model(), replacement, identity)?;
        self.compile_controlled_write(batch, replacement, model, &authority)
    }

    pub(crate) fn prepare_write_model(
        &self,
        model: &TypeId,
        replacement: &ProjectedCreate,
        identity: &DatabaseExecutionIdentity,
    ) -> Result<WriteModel, SdkExecutionDiagnostic> {
        match model.kind() {
            TypeKind::Entity => Ok(WriteModel::Entity(self.prepare_entity_create(replacement)?)),
            TypeKind::Relation => {
                let prepared = self.prepare_relation_create(replacement)?;
                require_role_player_database_identity(&prepared, identity)?;
                Ok(WriteModel::Relation(prepared))
            }
            _ => Err(single_batch_result_invalid(model)),
        }
    }

    pub(crate) fn prepare_filtered_update_with_diagnostic(
        &self,
        filter: &crate::ProjectedManagerFilter,
        model: WriteModel,
        authority: &PlanAuthority,
    ) -> Result<(SingleWrite, Option<BuiltPlan>), crate::QueryTargetError> {
        let prepared = self.prepare_filtered_update(filter, model, authority)?;
        let diagnostic = if prepared.keys().is_empty() {
            None
        } else {
            Some(
                crate::plan_builders::write::mismatched_keys(
                    authority,
                    ValueTransport::Given,
                    filter.model(),
                    UpdateSelection::Filter(filter),
                    prepared.keys(),
                )
                .map_err(crate::plan_builders::manager::diagnostic)?,
            )
        };
        Ok((prepared, diagnostic))
    }

    pub(crate) fn prepare_filtered_update(
        &self,
        filter: &crate::ProjectedManagerFilter,
        model: WriteModel,
        authority: &PlanAuthority,
    ) -> Result<SingleWrite, SdkExecutionDiagnostic> {
        let (write, players, roles) = match &model {
            WriteModel::Entity(prepared) => (&prepared.plan_write, Vec::new(), Vec::new()),
            WriteModel::Relation(prepared) => (
                &prepared.plan_write,
                plan_references(prepared)?,
                self.document_roles(prepared)?,
            ),
        };
        let plan = update(
            authority,
            ValueTransport::Given,
            ThingUpdate {
                type_id: filter.model(),
                selection: UpdateSelection::Filter(filter),
                keys: &write.keys,
                cleared_fields: &write.cleared_fields,
                fields: &write.fields,
                cleared_roles: &write.cleared_roles,
                players: &players,
                document_roles: roles,
            },
        )
        .map_err(|error| plan_build_failure(&error, filter.model()))?;
        Ok(SingleWrite { model, plan })
    }

    pub(crate) fn hydrate_filtered_update(
        &self,
        single: &SingleWrite,
        identity: &DatabaseExecutionIdentity,
        documents: &[serde_json::Value],
    ) -> Result<WriteResult<ProjectedThing>, SdkExecutionDiagnostic> {
        self.hydrate_write_documents(identity, single, documents, ExecutionMode::default())
    }

    fn compile_controlled_write(
        &self,
        batch: &ProjectedBatch,
        replacement: &ProjectedCreate,
        model: WriteModel,
        authority: &PlanAuthority,
    ) -> Result<Option<SingleWrite>, SdkExecutionDiagnostic> {
        let (write, players, roles) = match &model {
            WriteModel::Entity(prepared) => (&prepared.plan_write, Vec::new(), Vec::new()),
            WriteModel::Relation(prepared) => (
                &prepared.plan_write,
                plan_references(prepared)?,
                self.document_roles(prepared)?,
            ),
        };
        let relation_put = if batch.operation() == ProjectedBatchOperation::Put
            && matches!(&model, WriteModel::Relation(_))
        {
            self.lower_keyed_put(replacement)?
        } else {
            None
        };
        let keyless =
            batch.operation() == ProjectedBatchOperation::Put && self.is_keyless(batch.model());
        let plan = if let Some((_, ProjectedBatchRow::Update { iid, .. })) = batch.row_at(0) {
            update(
                authority,
                ValueTransport::Given,
                ThingUpdate {
                    type_id: batch.model(),
                    selection: UpdateSelection::Iid(iid),
                    keys: &write.keys,
                    cleared_fields: &write.cleared_fields,
                    fields: &write.fields,
                    cleared_roles: &write.cleared_roles,
                    players: &players,
                    document_roles: roles,
                },
            )
        } else if batch.operation() == ProjectedBatchOperation::Put
            && let Some(put) = match &model {
                WriteModel::Entity(model) => model.keyed_put.as_ref(),
                WriteModel::Relation(_) => relation_put.as_ref(),
            }
        {
            let put = KeyedPut {
                include_subtypes: false,
                return_document: true,
                type_id: batch.model(),
                keys: &put.keys,
                fields: &put.fields,
                cleared: &put.cleared,
                attached: &put.attached,
            };
            match &model {
                WriteModel::Entity(_) => keyed_entity_put(authority, ValueTransport::Given, &put),
                WriteModel::Relation(_) => keyed_relation_put(
                    authority,
                    ValueTransport::Given,
                    &put,
                    RelationPut {
                        players: &players,
                        cleared_roles: &write.cleared_roles,
                        document_roles: roles,
                    },
                ),
            }
        } else if keyless {
            // Never pieces: an over-budget row keeps its limit diagnostic.
            Ok::<_, Diagnostic>(
                keyless_put(
                    authority,
                    ValueTransport::Given,
                    batch.model(),
                    &write.created,
                    &players,
                    roles,
                    None,
                )
                .map_err(|error| keyless_put_build_failure(&error, batch.model()))?,
            )
        } else {
            match &model {
                WriteModel::Entity(_) => entity_insert(
                    authority,
                    ValueTransport::Given,
                    batch.model(),
                    &write.created,
                ),
                WriteModel::Relation(prepared) => relation_insert(
                    authority,
                    ValueTransport::Given,
                    batch.model(),
                    &prepared.plan_write.created,
                    &players,
                    roles,
                ),
            }
        };
        let plan = match plan {
            Ok(plan) => plan,
            Err(error) if crate::plan_builders::bulk_write::forces_pieces(&error) => {
                return Ok(None);
            }
            Err(error) => return Err(plan_build_failure(&error, batch.model())),
        };
        Ok(Some(SingleWrite { model, plan }))
    }

    fn hydrate_write_documents(
        &self,
        identity: &DatabaseExecutionIdentity,
        single: &SingleWrite,
        documents: &[serde_json::Value],
        mode: ExecutionMode<'_>,
    ) -> Result<WriteResult<ProjectedThing>, SdkExecutionDiagnostic> {
        let thing = match &single.model {
            WriteModel::Entity(model) => self.hydrate_entity_documents(
                identity,
                &model.type_id,
                &model.descriptor,
                documents,
                mode,
            )?,
            WriteModel::Relation(model) => self.hydrate_relation_documents(
                identity,
                &model.type_id,
                &model.descriptor,
                documents,
                mode,
            )?,
        };
        Ok(thing)
    }

    fn hydrate_controlled_documents(
        &self,
        identity: &DatabaseExecutionIdentity,
        batch: &ProjectedBatch,
        single: &SingleWrite,
        documents: &[serde_json::Value],
        mode: ExecutionMode<'_>,
    ) -> Result<WriteResult<ProjectedThing>, SdkExecutionDiagnostic> {
        let thing = self.hydrate_write_documents(identity, single, documents, mode)?;
        if let Some((_, ProjectedBatchRow::Update { iid, .. })) = batch.row_at(0) {
            for item in thing.items() {
                require_update_iid(item.iid(), iid, batch.model())?;
            }
        }
        Ok(thing)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "Compatibility capture follows the controlled mutation lease"
    )]
    async fn run_controlled_write<T, F>(
        &self,
        transaction: &TransactionContext,
        prepared: &PreparedProjectedBatchInvocation<'_>,
        single: &SingleWrite,
        query: crate::session::staged::StagedQuery,
        ledger: &mut ExecutionLedger,
        mapper: F,
        mode: ExecutionMode<'_>,
    ) -> Result<T, SdkExecutionDiagnostic>
    where
        F: FnOnce(WriteResult<ProjectedThing>) -> Result<T, SdkExecutionDiagnostic>,
    {
        let type_id = prepared.batch().model();
        let mut lease = await_crud_controlled(
            transaction.acquire_mutation_lease(),
            prepared.deadline(),
            prepared.cancellation(),
        )
        .await
        .map_err(|error| mode.controlled_crud_orm(error, SdkProviderOperation::Write, type_id))?;
        // The lifecycle lease requires I/O; request/byte admission above precedes it.
        // Inspection uses this same final admission with captured provider state.
        let limits = Self::finish_native_single_preparation(
            WriteTarget::Transaction(transaction),
            &single.plan,
            mode,
            prepared,
            ledger,
        )?;
        crate::execution_program::trace_program(|| {
            (|| {
                let authority = self
                    .installed
                    .plan_authority_with_query_limits(transaction.shared_query_limits())
                    .map_err(|error| plan_build_failure(&error, type_id))?;
                let diagnostic =
                    self.single_update_diagnostic(&authority, prepared.batch(), single)?;
                crate::execution_program::describe_mutation_program(
                    crate::QueryTarget::Transaction(transaction),
                    &single.plan,
                    &query,
                    diagnostic.as_ref(),
                )
                .map(|program| program.with_statement_limit(prepared.limits().statements))
                .map_err(|error| plan_build_failure(&error, type_id))
            })()
            .map_err(|error| error.code().as_str().to_owned())
        });
        let result = async {
            let (answer, stats) = await_crud_controlled(
                lease.dispatch_plan_counted(query, limits.clone(), Some(single.plan.local())),
                prepared.deadline(),
                prepared.cancellation(),
            )
            .await
            .map_err(|error| {
                mode.controlled_crud_orm(error, SdkProviderOperation::Write, type_id)
            })?;
            ledger.record_reply(stats)?;
            prepared.check_control()?;
            let answer = TransactionContext::resolve_plan(single.plan.local(), answer)
                .map_err(|error| mode.orm_at_type(error, SdkProviderOperation::Write, type_id))?;
            let PlanAnswer::Documents(documents) = answer else {
                return Err(write_plan_invalid(type_id));
            };

            if documents.is_empty()
                && !single.keys().is_empty()
                && let Some((_, ProjectedBatchRow::Update { .. })) = prepared.batch().row_at(0)
            {
                let authority = self
                    .installed
                    .plan_authority_with_query_limits(transaction.shared_query_limits())
                    .map_err(|error| plan_build_failure(&error, type_id))?;
                let diagnostic = self
                    .single_update_diagnostic(&authority, prepared.batch(), single)?
                    .expect("checked update keys");
                let query = lease.prepare_plan(diagnostic.local()).map_err(|error| {
                    mode.orm_at_type(error, SdkProviderOperation::Read, type_id)
                })?;
                ledger.admit_additional_statements(1, prepared.limits())?;
                let limits = ledger.proof_answer_limits(&query, limits)?;
                let (answer, stats) = lease
                    .dispatch_plan_counted(query, limits, Some(diagnostic.local()))
                    .await
                    .map_err(|error| {
                        mode.orm_at_type(error, SdkProviderOperation::Read, type_id)
                    })?;
                ledger.record_reply(stats)?;
                if matches!(
                    TransactionContext::resolve_plan(diagnostic.local(), answer).map_err(
                        |error| mode.orm_at_type(error, SdkProviderOperation::Read, type_id)
                    )?,
                    PlanAnswer::Exists(true)
                ) {
                    return Err(key_update_refused(type_id));
                }
            }
            let thing = self.hydrate_controlled_documents(
                transaction.execution_identity(),
                prepared.batch(),
                single,
                &documents,
                mode,
            )?;
            ledger.charge_projected(thing.items())?;
            prepared.check_control()?;
            let mapped = mapper(thing)?;
            prepared.check_control()?;
            Ok(mapped)
        }
        .await;
        match result {
            Ok(thing) => {
                lease.complete_success();
                Ok(thing)
            }
            Err(diagnostic) => {
                lease.record_failure(&diagnostic);
                Err(diagnostic)
            }
        }
    }
}

impl ProjectedCrudExecutor<'_> {
    fn prepare_controlled_delete_plan(
        &self,
        batch: &ProjectedBatch,
    ) -> Result<BuiltPlan, SdkExecutionDiagnostic> {
        let Some((_, ProjectedBatchRow::Delete { iid })) = batch.row_at(0) else {
            return Err(single_batch_result_invalid(batch.model()));
        };
        let plans = ManagerPlans::new(
            self.installed
                .manager_registry()
                .map_err(|error| orm_at_type(error, SdkProviderOperation::Write, batch.model()))?,
        );
        let plan = plans
            .delete(batch.model().label().as_str(), iid, true, false)
            .map_err(|error| orm_at_type(error, SdkProviderOperation::Write, batch.model()))?;
        Ok(plan)
    }

    fn prepare_native_delete_program<'a>(
        &self,
        target: WriteTarget<'_>,
        batch: &'a ProjectedBatch,
        control: ProjectedBatchInvocationControl,
        record_lowering: bool,
    ) -> Result<
        (
            PreparedProjectedBatchInvocation<'a>,
            BuiltPlan,
            crate::session::staged::StagedQuery,
            ExecutionLedger,
        ),
        SdkExecutionDiagnostic,
    > {
        let ceiling = match target {
            WriteTarget::Database(database) => database.answer_limits(),
            WriteTarget::Transaction(transaction) => transaction.answer_limits(),
        };
        let prepared = PreparedProjectedBatchInvocation::try_new(
            self.installed,
            batch,
            control.constrained_by(ceiling),
        )?;
        if let WriteTarget::Transaction(transaction) = target
            && transaction.tx_type() != TxType::Write
        {
            return Err(crate::projected_batch_executor::diagnostic_at_type(
                ErrorCode::TRANSACTION_TYPE_MISMATCH,
                "Projected batch execution requires a borrowed write transaction",
                batch.model(),
            ));
        }
        let version = match target {
            WriteTarget::Database(database) => database.server_version(),
            WriteTarget::Transaction(transaction) => transaction.server_version(),
        };
        let options = crate::execution_program::LowerOptions::for_server(true, version.as_ref());
        crate::projected_batch_executor::require_native_provider(version)?;
        prepared.check_control()?;
        let plan = self.prepare_controlled_delete_plan(batch)?;
        let query =
            crate::query_plan_exec::prepare_statement(plan.local(), options, record_lowering)
                .map_err(|error| plan_build_failure(&error, batch.model()))?;
        let ledger = native_single_query_ledger(&prepared, &query)?;
        prepared.check_control()?;
        Ok((prepared, plan, query, ledger))
    }

    pub(super) async fn execute_controlled_delete(
        &self,
        target: WriteTarget<'_>,
        batch: &ProjectedBatch,
        control: ProjectedBatchInvocationControl,
    ) -> Result<(), SdkExecutionDiagnostic> {
        let (prepared, plan, query, mut ledger) =
            self.prepare_native_delete_program(target, batch, control, true)?;
        match target {
            WriteTarget::Database(database) => {
                let transaction = await_crud_controlled(
                    database.transaction_context(TxType::Write),
                    prepared.deadline(),
                    prepared.cancellation(),
                )
                .await
                .map_err(|error| {
                    controlled_crud_orm(
                        error,
                        SdkProviderOperation::OpenWriteTransaction,
                        batch.model(),
                    )
                })?;
                let result = self
                    .run_controlled_delete(&transaction, &prepared, &plan, query, &mut ledger)
                    .await;
                match result.and_then(|()| prepared.check_control()) {
                    Ok(()) => transaction.commit_sdk().await.map_err(|error| {
                        append_path(
                            error,
                            [SdkDiagnosticPathSegment::Type(batch.model().clone())],
                        )
                    }),
                    Err(primary) => {
                        let _ = await_crud_controlled(
                            transaction.rollback(),
                            prepared.deadline(),
                            prepared.cancellation(),
                        )
                        .await;
                        Err(primary)
                    }
                }
            }
            WriteTarget::Transaction(transaction) => {
                self.run_controlled_delete(transaction, &prepared, &plan, query, &mut ledger)
                    .await
            }
        }
    }

    async fn run_controlled_delete(
        &self,
        transaction: &TransactionContext,
        prepared: &PreparedProjectedBatchInvocation<'_>,
        plan: &BuiltPlan,
        query: crate::session::staged::StagedQuery,
        ledger: &mut ExecutionLedger,
    ) -> Result<(), SdkExecutionDiagnostic> {
        let type_id = prepared.batch().model();
        let mut lease = await_crud_controlled(
            transaction.acquire_mutation_lease(),
            prepared.deadline(),
            prepared.cancellation(),
        )
        .await
        .map_err(|error| controlled_crud_orm(error, SdkProviderOperation::Write, type_id))?;
        let limits = Self::finish_native_single_preparation(
            WriteTarget::Transaction(transaction),
            plan,
            ExecutionMode::default(),
            prepared,
            ledger,
        )?;
        crate::execution_program::trace_program(|| {
            crate::execution_program::describe_mutation_program(
                crate::QueryTarget::Transaction(transaction),
                plan,
                &query,
                None,
            )
            .map_err(|error| error.code().as_str().to_owned())
        });
        let result = async {
            let (answer, stats) = await_crud_controlled(
                lease.dispatch_plan_counted(query, limits, Some(plan.local())),
                prepared.deadline(),
                prepared.cancellation(),
            )
            .await
            .map_err(|error| controlled_crud_orm(error, SdkProviderOperation::Write, type_id))?;
            ledger.record_reply(stats)?;
            let answer = TransactionContext::resolve_plan(plan.local(), answer)
                .map_err(|error| orm_at_type(error, SdkProviderOperation::Write, type_id))?;
            if !matches!(answer, PlanAnswer::Matched(0 | 1)) {
                return Err(single_batch_result_invalid(type_id));
            }
            prepared.check_control()
        }
        .await;
        match result {
            Ok(()) => {
                lease.complete_success();
                Ok(())
            }
            Err(error) => {
                lease.record_failure(&error);
                Err(error)
            }
        }
    }
}

fn single_write_replacement(
    batch: &ProjectedBatch,
) -> Result<&ProjectedCreate, SdkExecutionDiagnostic> {
    match batch.row_at(0) {
        Some((_, ProjectedBatchRow::Update { replacement, .. })) => Ok(replacement),
        Some((_, ProjectedBatchRow::Create(create)))
            if matches!(
                batch.operation(),
                ProjectedBatchOperation::Insert | ProjectedBatchOperation::Put,
            ) =>
        {
            Ok(create)
        }
        _ => Err(single_batch_result_invalid(batch.model())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use type_bridge_contract::error_code::ErrorCategory;
    use type_bridge_contract::error_code::ErrorCode;
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
    use type_bridge_contract::schema::DocumentId;
    use type_bridge_contract::value::CanonicalString;
    use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

    fn wide_single_projection() -> InstalledRuntimeProjection {
        wide_single_projection_with_ordered(false)
    }

    fn wide_single_projection_with_ordered(ordered: bool) -> InstalledRuntimeProjection {
        wide_single_projection_for_target(ordered, BindingTarget::Python)
    }

    fn wide_single_projection_for_target(
        ordered: bool,
        target: BindingTarget,
    ) -> InstalledRuntimeProjection {
        wide_single_projection_for_target_and_minimum(ordered, target, 0)
    }

    fn wide_single_projection_for_target_and_minimum(
        ordered: bool,
        target: BindingTarget,
        minimum: usize,
    ) -> InstalledRuntimeProjection {
        let (config, handler) = match target {
            BindingTarget::Python => (ProjectionConfig::python(), ProjectionHandler::python_v2()),
            BindingTarget::TypeScript => (
                ProjectionConfig::typescript(),
                ProjectionHandler::typescript_v2(),
            ),
            BindingTarget::Rust => (ProjectionConfig::rust(), ProjectionHandler::rust_v2()),
            _ => unreachable!(),
        };
        let source = "format: typebridge.schema/v2\nattributes:\n  item-key: { value: string }\n  item-tag: { value: string }\nentities:\n  wide-item:\n    owns:\n      item-key: { key: true }\n      item-tag: { card: { min: 0 } }\nrelations:\n  wide-edge:\n    owns:\n      item-key: { key: true }\n      item-tag: { card: { min: 0 } }\n    relates:\n      member: { card: { min: 0, max: 4 } }\nplays:\n  wide-item:\n    wide-edge: [member]\n  wide-edge:\n    wide-edge: [member]\n";
        let source = source.replace(
            "item-tag: { card: { min: 0 } }",
            &format!(
                "item-tag: {{ card: {{ min: {minimum} }}{} }}",
                if minimum > 0 { ", unique: true" } else { "" }
            ),
        );
        let source = if ordered {
            source.replace(
                "item-tag: { card: { min: 0 } }",
                "item-tag: { card: { min: 0 }, ordered: true }",
            )
        } else {
            source.to_owned()
        };
        let declared = normalize_documents(
            &SchemaDocumentSet::parse([(
                DocumentId::new("single-wide.yaml").unwrap(),
                source.as_str(),
            )])
            .unwrap(),
        )
        .unwrap();
        let resolved = resolve(
            &declared,
            &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        )
        .unwrap();
        InstalledRuntimeProjection::try_new(
            project(&resolved, target, &config, &[handler], &[]).unwrap(),
        )
        .unwrap()
    }

    struct SingleProxyTransport {
        schema: type_bridge_contract::schema::DeclaredSchema,
        advertisement: type_bridge_contract::query_remote::RemoteCapabilities,
        signer: crate::remote_signing::RemoteReplySigningKey,
        model: TypeId,
        roots: usize,
        tags: usize,
        required_tags: bool,
        input_indexes: std::sync::Mutex<Option<Vec<usize>>>,
        allow_either_mutation_width: std::sync::atomic::AtomicBool,
        mutation_columns: std::sync::atomic::AtomicUsize,
        missing_guard_ordinal: std::sync::atomic::AtomicUsize,
        mismatched_key: std::sync::atomic::AtomicBool,
        mismatched_key_row: std::sync::atomic::AtomicUsize,
        dispatched_writes: std::sync::atomic::AtomicUsize,
        seen: std::sync::Mutex<Vec<type_bridge_contract::query_remote::StagedRequest>>,
    }
    impl crate::session::staged_proxy::StagedTransport for SingleProxyTransport {
        fn staged_capabilities(
            &self,
        ) -> crate::session::backend::BoxFuture<'_, Result<Vec<u8>, crate::QueryTargetError>>
        {
            panic!("the fixture pins its staged advertisement")
        }
        fn exchange_staged<'a>(
            &'a self,
            bytes: &'a [u8],
        ) -> crate::session::backend::BoxFuture<'a, Result<Vec<u8>, crate::QueryTargetError>>
        {
            use type_bridge_contract::query_remote::RemoteValue;
            use type_bridge_contract::query_remote::{
                StagedAnswer, StagedOutcome, StagedReply, StagedRequest,
            };
            Box::pin(async move {
                let request = StagedRequest::decode_with_limits(
                    bytes,
                    &self.schema,
                    &self.advertisement,
                    self.advertisement.query_limits(),
                )
                .unwrap();
                let self_player = request.plans().iter().any(|entry| {
                    !entry.plan().writes()
                        && match entry.plan().output() {
                            type_bridge_contract::query_plan::QueryOutput::Rows { columns }
                                if columns.len() >= 2
                                    && !entry.plan().bindings()[usize::from(columns[1].get())]
                                        .variable()
                                        .as_str()
                                        .starts_with("actual") =>
                            {
                                entry
                                    .plan()
                                    .binding_types(columns[1])
                                    .is_some_and(|types| types.contains(&self.model))
                            }
                            _ => false,
                        }
                });
                let input_indexes = self.input_indexes.lock().unwrap().clone();
                let mut answers = Vec::new();
                for entry in request.plans() {
                    let plan = match entry.bind_results(&answers, &self.schema) {
                        Ok(plan) => plan,
                        Err(error) => {
                            let reply = StagedReply::new(
                                &request,
                                StagedOutcome::Failed {
                                    diagnostic:
                                        crate::execution_diagnostic::lower_remote_query_diagnostic(
                                            error,
                                        ),
                                },
                                vec![],
                            )
                            .unwrap()
                            .encode_signed(&request, &self.advertisement, &self.signer)
                            .unwrap();
                            self.seen.lock().unwrap().push(request);
                            return Ok(reply);
                        }
                    };
                    if plan.writes() {
                        self.dispatched_writes
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                    if !plan.writes()
                        && let type_bridge_contract::query_plan::QueryOutput::Rows { columns } =
                            plan.output()
                        && let [root] = columns.as_slice()
                        && plan
                            .binding_types(*root)
                            .is_some_and(|types| types.contains(&self.model))
                    {
                        answers.push(StagedAnswer::Rows {
                            rows: ["0x20", "0x22", "0x24"]
                                .iter()
                                .take(self.roots)
                                .map(|iid| {
                                    vec![RemoteValue::Thing {
                                        iid: (*iid).to_owned(),
                                        type_id: self.model.clone(),
                                    }]
                                })
                                .collect(),
                        });
                        continue;
                    }
                    if let type_bridge_contract::query_plan::QueryOutput::Rows { columns } =
                        plan.output()
                        && columns.first().is_some_and(|column| {
                            plan.bindings()[usize::from(column.get())]
                                .variable()
                                .as_str()
                                .starts_with("reference_ordinal")
                        })
                    {
                        let mut cells = Vec::new();
                        for &[ordinal_binding, identity_binding] in columns.as_chunks::<2>().0 {
                            let ordinal = plan.pipeline().iter().find_map(|stage| {
                                let type_bridge_contract::query_plan::Stage::Match { patterns } = stage else { return None; };
                                patterns.iter().find_map(|pattern| match pattern {
                                    type_bridge_contract::query_plan::Pattern::Let { binding, expr: type_bridge_contract::query_plan::Expr::Operand(type_bridge_contract::query_plan::QueryOperand::Literal { value: CanonicalValue::Long(ordinal) }) } if *binding == ordinal_binding => Some(*ordinal),
                                    _ => None,
                                })
                            }).unwrap();
                            cells.push(RemoteValue::Value {
                                value: CanonicalValue::Long(ordinal),
                            });
                            cells.push(
                                if usize::try_from(ordinal).unwrap()
                                    == self
                                        .missing_guard_ordinal
                                        .load(std::sync::atomic::Ordering::Relaxed)
                                {
                                    RemoteValue::Absent
                                } else {
                                    RemoteValue::Thing {
                                        iid: if self_player {
                                            "0x20".into()
                                        } else {
                                            format!("0x{:02x}", 0x10 + ordinal)
                                        },
                                        type_id: plan
                                            .binding_types(identity_binding)
                                            .unwrap()
                                            .iter()
                                            .next()
                                            .unwrap()
                                            .clone(),
                                    }
                                },
                            );
                        }
                        answers.push(StagedAnswer::Rows { rows: vec![cells] });
                        continue;
                    }
                    if let type_bridge_contract::query_plan::QueryOutput::Rows { columns } =
                        plan.output()
                    {
                        if columns.len() == 3
                            && plan.bindings()[usize::from(columns[1].get())]
                                .variable()
                                .as_str()
                                .starts_with("actual")
                        {
                            let rows = plan.given_rows().unwrap().iter().enumerate().map(|(position, row)| {
                                let ordinal = row.values()[0].as_ref().unwrap().clone();
                                let CanonicalValue::String(iid) = row.values()[1].as_ref().unwrap() else { panic!("IID"); };
                                let actual = if input_indexes.as_ref().map_or(position < self.roots, |indexes| matches!(&ordinal, CanonicalValue::Long(ordinal) if indexes.contains(&(*ordinal as usize)))) { RemoteValue::Thing { iid: iid.as_str().to_owned(), type_id: self.model.clone() } } else { RemoteValue::Absent };
                                let matched = if self.mismatched_key.load(std::sync::atomic::Ordering::Relaxed)
                                    || position == self.mismatched_key_row.load(std::sync::atomic::Ordering::Relaxed) { RemoteValue::Absent } else { actual.clone() };
                                vec![RemoteValue::Value { value: ordinal }, actual, matched]
                            }).collect();
                            answers.push(StagedAnswer::Rows { rows });
                            continue;
                        }
                        if columns.len() == 1
                            && plan.bindings()[usize::from(columns[0].get())]
                                .variable()
                                .as_str()
                                .starts_with("guard")
                        {
                            answers.push(StagedAnswer::Rows {
                                rows: plan
                                    .given_rows()
                                    .unwrap()
                                    .iter()
                                    .map(|row| {
                                        vec![RemoteValue::Value {
                                            value: row.values()[0].as_ref().unwrap().clone(),
                                        }]
                                    })
                                    .collect(),
                            });
                            continue;
                        }
                    }
                    if plan.operation() == type_bridge_contract::query_plan::Operation::Exists {
                        answers.push(StagedAnswer::Exists {
                            value: self
                                .mismatched_key
                                .load(std::sync::atomic::Ordering::Relaxed),
                        });
                        continue;
                    }
                    let answer = if let Some(fetch) =
                        plan.pipeline().iter().find_map(|stage| match stage {
                            type_bridge_contract::query_plan::Stage::Fetch(fetch) => Some(fetch),
                            _ => None,
                        }) {
                        let mut documents = Vec::new();
                        for (position, iid) in
                            ["0x20", "0x22", "0x24"].iter().take(self.roots).enumerate()
                        {
                            let input_index = input_indexes
                                .as_ref()
                                .map_or(0, |indexes| indexes[position]);
                            let mut document = serde_json::json!({
                                "_iid": iid, "_type": self.model.label().as_str(),
                                "attributes": {"item-key":"key", "item-tag": (0..self.tags).map(|index| format!("tag-{index}")).collect::<Vec<_>>()}
                            });
                            for scalar in &fetch.scalars {
                                document[scalar.key.as_str()] = serde_json::json!(input_index);
                            }
                            for (index, role) in fetch.roles.iter().enumerate() {
                                let mut player = if self_player {
                                    serde_json::json!({"_iid":"0x20", "_type":self.model.label().as_str(), "attributes":{"item-key":"key"}})
                                } else {
                                    serde_json::json!({"_iid":"0x10", "_type":"wide-item", "attributes":{"item-key":"player"}})
                                };
                                if self.required_tags {
                                    player["attributes"]["item-tag"] =
                                        serde_json::json!(["player-tag"]);
                                }
                                if role.collect {
                                    document[format!("_role_{index}_players")] =
                                        serde_json::json!([player]);
                                } else {
                                    document[format!("_role_{index}_iid")] = player["_iid"].clone();
                                    document[format!("_role_{index}_type")] =
                                        player["_type"].clone();
                                    document[format!("_role_{index}_attributes")] =
                                        player["attributes"].clone();
                                }
                            }
                            documents.push(
                                crate::query_plan_exec::remote_document(&document, &plan).unwrap(),
                            );
                        }
                        StagedAnswer::Documents { documents }
                    } else if matches!(
                        plan.operation(),
                        type_bridge_contract::query_plan::Operation::Write {
                            returns: type_bridge_contract::query_plan::WriteReturns::Matched,
                        }
                    ) {
                        StagedAnswer::Matched {
                            value: self.roots as u64,
                        }
                    } else {
                        let type_bridge_contract::query_plan::QueryOutput::Rows { columns } =
                            plan.output()
                        else {
                            panic!("identity output")
                        };
                        let expected = self
                            .mutation_columns
                            .load(std::sync::atomic::Ordering::Relaxed);
                        if self
                            .allow_either_mutation_width
                            .load(std::sync::atomic::Ordering::Relaxed)
                        {
                            assert!(matches!(columns.len(), 1 | 2));
                        } else {
                            assert_eq!(columns.len(), expected);
                        }
                        StagedAnswer::Rows {
                            rows: ["0x20", "0x22", "0x24"]
                                .iter()
                                .take(self.roots)
                                .enumerate()
                                .map(|(position, iid)| {
                                    let index = input_indexes.as_ref().map_or_else(
                                        || {
                                            entry
                                                .rows()
                                                .first()
                                                .and_then(|row| row.values().first())
                                                .and_then(Option::as_ref)
                                                .and_then(|value| {
                                                    if let CanonicalValue::Long(index) = value {
                                                        usize::try_from(*index).ok()
                                                    } else {
                                                        None
                                                    }
                                                })
                                                .unwrap_or(0)
                                        },
                                        |indexes| indexes[position],
                                    );
                                    let mut row = vec![RemoteValue::Value {
                                        value: CanonicalValue::Long(index as i64),
                                    }];
                                    if columns.len() == 2 {
                                        row.push(RemoteValue::Thing {
                                            iid: (*iid).into(),
                                            type_id: self.model.clone(),
                                        });
                                    }
                                    row
                                })
                                .collect(),
                        }
                    };
                    answers.push(answer);
                }
                let success = StagedReply::new(&request, StagedOutcome::Committed, answers)
                    .and_then(|reply| {
                        reply.encode_signed(&request, &self.advertisement, &self.signer)
                    });
                let reply = match success {
                    Ok(bytes) => bytes,
                    Err(error)
                        if error.category()
                            == type_bridge_contract::error_code::ErrorCategory::ResourceLimit =>
                    {
                        let diagnostic =
                            crate::execution_diagnostic::lower_remote_query_diagnostic(error);
                        StagedReply::new(&request, StagedOutcome::Failed { diagnostic }, Vec::new())
                            .unwrap()
                            .encode_signed(&request, &self.advertisement, &self.signer)
                            .unwrap()
                    }
                    Err(error) => panic!("unexpected fixture reply failure: {error:?}"),
                };
                self.seen.lock().unwrap().push(request);
                Ok(reply)
            })
        }
    }
    #[tokio::test]
    async fn proxy_manager_read_inspection_matches_sent_staged_rows() {
        use crate::{
            MatchMode, ProjectedManagerFilter, ProjectedManagerFilterExecutor,
            ProjectedManagerFilterInvocationControl, ProjectedManagerReadTerminal, QueryTarget,
        };
        use tracing::instrument::WithSubscriber;
        use type_bridge_contract::id::Iid;
        for iid_first in [false, true] {
            let model = TypeId::new(TypeKind::Entity, "wide-item").unwrap();
            let (installed, proxy, transport) = single_proxy_fixture(model.clone(), 1, 1);
            let executor = ProjectedManagerFilterExecutor::new(&installed);
            let target = QueryTarget::Proxy(&proxy);
            let control = || {
                ProjectedManagerFilterInvocationControl::capture(
                    Default::default(),
                    Default::default(),
                )
            };
            let expressions = [crate::_dynamic::DynamicExpr::Compare {
                attr_name: "item-key".into(),
                operator: crate::_dynamic::DynamicComparisonOp::Eq,
                value: AttributeValue::String("private-filter-marker".into()),
            }];
            let (events, dispatch) = crate::debug::capture_events();
            let mut filter = ProjectedManagerFilter::try_new(&installed, model.clone()).unwrap();
            if iid_first {
                filter = filter
                    .try_and_iid(&installed, &Iid::new("0x20").unwrap())
                    .unwrap();
            }
            let explanation = tracing::dispatcher::with_default(&dispatch, || {
                if iid_first {
                    executor.explain_on_target(
                        target,
                        &filter,
                        ProjectedManagerReadTerminal::First,
                        control(),
                    )
                } else {
                    executor.explain_compatibility_on_target(
                        target,
                        &model,
                        &expressions,
                        MatchMode::Exact,
                        ProjectedManagerReadTerminal::All,
                        control(),
                    )
                }
            })
            .unwrap();
            assert!(events.lock().unwrap().is_empty());
            assert!(transport.seen.lock().unwrap().is_empty());
            let description = String::from_utf8(explanation.canonical_bytes().unwrap()).unwrap();
            assert!(
                !description.contains("0x20") && !description.contains("private-filter-marker")
            );
            if iid_first {
                assert!(
                    executor
                        .first_on_target(target, &filter, control())
                        .with_subscriber(dispatch.clone())
                        .await
                        .unwrap()
                        .is_some()
                );
            } else {
                assert_eq!(
                    executor
                        .compatibility_all_on_target(target, &model, &expressions, control())
                        .with_subscriber(dispatch.clone())
                        .await
                        .unwrap()
                        .len(),
                    1
                );
            }
            let trace = format!("{:?}", events.lock().unwrap());
            assert!(!trace.contains("private-filter-marker") && !trace.contains("0x20"));
            let requests = transport.seen.lock().unwrap();
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].plans().len(), explanation.steps.len());
            if !iid_first {
                assert!(
                    requests[0]
                        .plans()
                        .iter()
                        .any(|entry| !entry.rows().is_empty())
                );
            }
            for (entry, step) in requests[0].plans().iter().zip(&explanation.steps) {
                let crate::execution_program::ExplainedStep::Bound { plan, .. } = step else {
                    panic!("bound manager read");
                };
                assert_eq!(plan.given.row_count, entry.rows().len());
                let bound = entry.bound_plan(&transport.schema).unwrap();
                let decoded = crate::plan_explain::explain(&bound).unwrap();
                if iid_first {
                    let json = String::from_utf8(plan.canonical_bytes().unwrap()).unwrap();
                    assert!(!json.contains("0x20"));
                    let statements = plan
                        .statements
                        .iter()
                        .map(|text| text.replace("{root_iid_0}", "0x20"))
                        .collect::<Vec<_>>();
                    let wire = crate::query_plan_exec::staged_query(&bound, true).unwrap();
                    assert_eq!(statements, [wire.typeql]);
                    assert!(!decoded.statements.join("\n").contains("0x20"));
                } else {
                    assert_eq!(plan, &decoded);
                }
            }
        }
    }

    #[tokio::test]
    async fn proxy_single_delete_inspection_matches_execution_refusal() {
        let model = TypeId::new(TypeKind::Entity, "wide-item").unwrap();
        let (installed, proxy, transport) = single_proxy_fixture(model.clone(), 1, 1);
        let control =
            || ProjectedBatchInvocationControl::capture(Default::default(), Default::default());
        let executor = ProjectedCrudExecutor::new(&installed);
        let batch = executor
            .single_controlled_write_batch(
                &model,
                ProjectedBatchOperation::Delete,
                ProjectedBatchRow::Delete { iid: "0x20".into() },
                &control(),
            )
            .unwrap();
        let inspected = executor
            .explain_single_write_on_target(crate::QueryTarget::Proxy(&proxy), &batch, control())
            .unwrap_err()
            .into_diagnostic(SdkProviderOperation::Write);
        let executed = executor
            .execute_single_write_on_target(
                crate::QueryTarget::Proxy(&proxy),
                &batch,
                control(),
                Ok,
            )
            .await
            .unwrap_err()
            .into_diagnostic(SdkProviderOperation::Write);
        assert_eq!(inspected, executed);
        assert!(transport.seen.lock().unwrap().is_empty());
    }

    fn single_proxy_fixture(
        model: TypeId,
        roots: usize,
        tags: usize,
    ) -> (
        InstalledRuntimeProjection,
        crate::ProxyQueryConnection,
        Arc<SingleProxyTransport>,
    ) {
        single_proxy_fixture_with_limits(
            model,
            roots,
            tags,
            type_bridge_contract::limits::QueryLimits::PLAN,
        )
    }

    fn single_proxy_fixture_with_limits(
        model: TypeId,
        roots: usize,
        tags: usize,
        server_limits: type_bridge_contract::limits::QueryLimits,
    ) -> (
        InstalledRuntimeProjection,
        crate::ProxyQueryConnection,
        Arc<SingleProxyTransport>,
    ) {
        single_proxy_fixture_with_projection(
            model,
            roots,
            tags,
            server_limits,
            wide_single_projection(),
        )
    }

    fn single_proxy_fixture_with_projection(
        model: TypeId,
        roots: usize,
        tags: usize,
        server_limits: type_bridge_contract::limits::QueryLimits,
        installed: InstalledRuntimeProjection,
    ) -> (
        InstalledRuntimeProjection,
        crate::ProxyQueryConnection,
        Arc<SingleProxyTransport>,
    ) {
        use type_bridge_contract::query_remote::{RemoteCapabilities, RemoteExecutorBinding};
        let schema = installed.plan_authority().unwrap().declared().clone();
        let profile = SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
        let context = type_bridge_schema::ManagedDeltaContext::new(
            type_bridge_contract::managed_scope::ManagedScopeId::new("single-proxy").unwrap(),
            profile.clone(),
            type_bridge_schema::schema_authority_capability_vocabulary(),
        );
        let verified = type_bridge_schema::build_schema_authority(
            &schema,
            schema.required_capabilities(),
            &context,
        )
        .unwrap();
        let installed = installed.with_schema_authority(&verified);
        let authority = crate::plan_authority::QueryAuthority::from_declared_bytes(
            &type_bridge_contract::schema::encode_declared_schema(&schema).unwrap(),
            "single-proxy",
            profile.as_str(),
        )
        .unwrap();
        let signer = crate::remote_signing::RemoteReplySigningKey::from_secret_bytes([0x52; 32]);
        let mut caps = type_bridge_contract::query_plan::query_plan_capability_vocabulary();
        for name in [
            type_bridge_contract::query_remote::CAP_QUERY_REMOTE_STAGED,
            type_bridge_contract::query_remote::CAP_QUERY_REMOTE_WRITE,
            type_bridge_contract::query_remote::CAP_QUERY_REMOTE_ANSWER_DIMENSIONS,
            type_bridge_contract::query_remote::CAP_QUERY_STAGE_RESULT_REF,
        ] {
            caps.insert(type_bridge_contract::capability::CapabilityId::new(name).unwrap());
        }
        let advertisement = RemoteCapabilities::new(
            caps,
            RemoteExecutorBinding::new("single-proxy-executor", "epoch-single-proxy").unwrap(),
            signer.public_key(),
        )
        .with_query_limits(server_limits)
        .unwrap();
        let proxy = crate::ProxyQueryConnection::with_exchange(
            advertisement.encode().unwrap(),
            Arc::new(authority),
            Default::default(),
        )
        .unwrap();
        let required_tags = installed
            .projection()
            .models()
            .get(&model)
            .unwrap()
            .query_tokens()
            .fields()
            .iter()
            .any(|(field, token)| {
                field.attribute().label().as_str() == "item-tag"
                    && token.multiplicity().cardinality().min() > 0
            });
        let transport = Arc::new(SingleProxyTransport {
            schema,
            required_tags,
            advertisement,
            signer,
            model,
            roots,
            tags,
            input_indexes: std::sync::Mutex::new(None),
            allow_either_mutation_width: std::sync::atomic::AtomicBool::new(false),
            mutation_columns: std::sync::atomic::AtomicUsize::new(2),
            missing_guard_ordinal: std::sync::atomic::AtomicUsize::new(usize::MAX),
            mismatched_key: std::sync::atomic::AtomicBool::new(false),
            mismatched_key_row: std::sync::atomic::AtomicUsize::new(usize::MAX),
            dispatched_writes: std::sync::atomic::AtomicUsize::new(0),
            seen: std::sync::Mutex::new(vec![]),
        });
        (
            installed,
            proxy.with_staged_transport(transport.clone()),
            transport,
        )
    }

    fn proxy_single_input(
        installed: &InstalledRuntimeProjection,
        model: &TypeId,
        tags: usize,
    ) -> ProjectedCreate {
        proxy_batch_input(installed, model, tags, "key")
    }

    fn proxy_batch_input(
        installed: &InstalledRuntimeProjection,
        model: &TypeId,
        tags: usize,
        key: &str,
    ) -> ProjectedCreate {
        let kind = model.kind();
        let scalar = |attribute: &str, value: String| {
            ProjectedAttributeValue::try_new(
                installed,
                TypeId::new(TypeKind::Attribute, attribute).unwrap(),
                CanonicalValue::String(CanonicalString::new(value).unwrap()),
            )
            .unwrap()
        };
        ProjectedCreate::try_new(
            installed,
            model.clone(),
            vec![
                (
                    OwnsFactId::new(model.clone(), AttributeId::new("item-key").unwrap()).unwrap(),
                    vec![scalar("item-key", key.to_owned())],
                ),
                (
                    OwnsFactId::new(model.clone(), AttributeId::new("item-tag").unwrap()).unwrap(),
                    (0..tags)
                        .map(|index| scalar("item-tag", format!("tag-{index}")))
                        .collect(),
                ),
            ],
            if kind == TypeKind::Relation {
                vec![(
                    RoleId::new("wide-edge", "member").unwrap(),
                    vec![
                        ProjectedReference::try_new(
                            installed,
                            TypeId::new(TypeKind::Entity, "wide-item").unwrap(),
                            Some("0x10".into()),
                            vec![],
                        )
                        .unwrap(),
                    ],
                )]
            } else {
                vec![]
            },
        )
        .unwrap()
    }

    #[test]
    fn native_and_proxy_write_explanations_hide_root_player_and_field_values() {
        let model = TypeId::new(TypeKind::Relation, "wide-edge").unwrap();
        let (installed, proxy, _) = single_proxy_fixture(model.clone(), 1, 300);
        let native = super::super::tests::inspection_database();
        let make_control =
            || ProjectedBatchInvocationControl::capture(Default::default(), Default::default());
        for target in [
            crate::QueryTarget::Database(&native),
            crate::QueryTarget::Proxy(&proxy),
        ] {
            for op in [
                ProjectedBatchOperation::Insert,
                ProjectedBatchOperation::Put,
                ProjectedBatchOperation::Update,
                ProjectedBatchOperation::Delete,
            ] {
                for single in [true, false] {
                    let value = proxy_batch_input(&installed, &model, 300, "private-key-marker");
                    let row = match op {
                        ProjectedBatchOperation::Update => ProjectedBatchRow::Update {
                            iid: "0xaabb".into(),
                            replacement: value,
                        },
                        ProjectedBatchOperation::Delete => ProjectedBatchRow::Delete {
                            iid: "0xaabb".into(),
                        },
                        _ => ProjectedBatchRow::Create(value),
                    };
                    let control = make_control();
                    let batch = if single && op == ProjectedBatchOperation::Delete {
                        ProjectedBatch::try_single_delete(
                            &installed,
                            model.clone(),
                            "0xaabb".into(),
                            &control,
                        )
                    } else if single {
                        ProjectedBatch::try_single_write(
                            &installed,
                            model.clone(),
                            op,
                            row,
                            &control,
                        )
                    } else {
                        ProjectedBatch::try_new_for_invocation(
                            &installed,
                            model.clone(),
                            op,
                            vec![row],
                            &control,
                        )
                    }
                    .unwrap();
                    let explanation = if single && op != ProjectedBatchOperation::Delete {
                        ProjectedCrudExecutor::new(&installed)
                            .explain_single_write_on_target(target, &batch, control)
                            .unwrap()
                    } else {
                        ProjectedBatchExecutor::new(&installed)
                            .explain_on_target(target, &batch, control)
                            .unwrap()
                    };
                    let json = String::from_utf8(explanation.canonical_bytes().unwrap()).unwrap();
                    for marker in ["private-key-marker", "0xaabb", "0x10", "tag-299"] {
                        assert!(
                            !json.contains(marker),
                            "{op:?} single={single} exposed {marker}"
                        );
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn proxy_wide_updates_freeze_self_key_references_in_one_exchange() {
        use tracing::instrument::WithSubscriber;
        for missing in [false, true] {
            let model = TypeId::new(TypeKind::Relation, "wide-edge").unwrap();
            let role = RoleId::new("wide-edge", "member").unwrap();
            let key =
                OwnsFactId::new(model.clone(), AttributeId::new("item-key").unwrap()).unwrap();
            let (installed, proxy, transport) = single_proxy_fixture(model.clone(), 1, 300);
            if missing {
                transport
                    .missing_guard_ordinal
                    .store(0, std::sync::atomic::Ordering::Relaxed);
            }
            let base = proxy_single_input(&installed, &model, 300);
            let reference = ProjectedReference::try_new(
                &installed,
                model.clone(),
                None,
                vec![(
                    key.clone(),
                    ProjectedAttributeValue::try_new(
                        &installed,
                        TypeId::new(TypeKind::Attribute, "item-key").unwrap(),
                        CanonicalValue::String(CanonicalString::new("key").unwrap()),
                    )
                    .unwrap(),
                )],
            )
            .unwrap();
            let create = ProjectedCreate::try_new(
                &installed,
                model.clone(),
                base.fields()
                    .iter()
                    .map(|(field, values)| (field.clone(), values.clone()))
                    .collect(),
                vec![(role.clone(), vec![reference])],
            )
            .unwrap();
            let control =
                ProjectedBatchInvocationControl::capture(Default::default(), Default::default());
            let batch = ProjectedBatch::try_new_for_invocation(
                &installed,
                model.clone(),
                ProjectedBatchOperation::Update,
                vec![ProjectedBatchRow::Update {
                    iid: "0x20".into(),
                    replacement: create,
                }],
                &control,
            )
            .unwrap();
            let explained = ProjectedBatchExecutor::new(&installed)
                .explain_on_target(
                    crate::QueryTarget::Proxy(&proxy),
                    &batch,
                    ProjectedBatchInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    ),
                )
                .unwrap();
            let text = String::from_utf8(explained.canonical_bytes().unwrap()).unwrap();
            assert!(!text.contains("0x20"));
            let (events, dispatch) = crate::debug::capture_events();
            let result = ProjectedBatchExecutor::new(&installed)
                .execute_on_target_mapped(
                    crate::QueryTarget::Proxy(&proxy),
                    &batch,
                    control,
                    None,
                    |result| Ok(Some(result)),
                )
                .with_subscriber(dispatch)
                .await;
            assert!(!format!("{:?}", events.lock().unwrap()).contains("0x20"));
            if missing {
                let crate::QueryTargetError::Commit(error) = result.unwrap_err() else {
                    panic!("signed refusal");
                };
                let expected = crate::projected_batch_executor::stored_value_at_reference(
                    ErrorCode::PROJECTED_BATCH_REFERENCE_MISSING,
                    "A projected role-player reference did not resolve exactly once",
                    &model,
                    &role,
                    0,
                    0,
                    &model,
                );
                assert_eq!(error.diagnostic().code(), expected.code());
                assert_eq!(error.diagnostic().path(), expected.path());
                assert_eq!(
                    error.error.commit_failure_certainty(),
                    Some(crate::CommitFailureCertainty::DefinitelyAborted)
                );
                assert_eq!(
                    transport
                        .dispatched_writes
                        .load(std::sync::atomic::Ordering::Relaxed),
                    0
                );
            } else {
                let Some(ProjectedBatchResult::Things(things)) = result.unwrap() else {
                    panic!("written root");
                };
                assert_eq!(things.count(), 1);
                assert_eq!(things.input_indexes(), [0]);
                assert_eq!(things.items()[0].iid(), "0x20");
                let player = &things.items()[0].roles()[&role][0];
                assert_eq!(player.iid(), "0x20");
                assert_eq!(
                    player.keys()[&key].value(),
                    &CanonicalValue::String(CanonicalString::new("key").unwrap())
                );
            }
            let seen = transport.seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert_eq!(seen[0].plans().len(), 5);
            assert!(!seen[0].plans()[0].plan().writes());
            assert!(
                seen[0].plans()[2..]
                    .iter()
                    .flat_map(|entry| entry.result_refs())
                    .all(|reference| reference.source_plan == 0 || reference.source_plan == 2)
            );
        }
    }

    #[tokio::test]
    async fn proxy_update_snapshot_frames_keep_one_exchange_and_original_missing_coordinates() {
        for missing in [false, true] {
            let model = TypeId::new(TypeKind::Relation, "wide-edge").unwrap();
            let role = RoleId::new("wide-edge", "member").unwrap();
            let key =
                OwnsFactId::new(model.clone(), AttributeId::new("item-key").unwrap()).unwrap();
            let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
            limits.structural.selected_slots = 4;
            let (installed, proxy, transport) =
                single_proxy_fixture_with_limits(model.clone(), 1, 300, limits);
            if missing {
                transport
                    .missing_guard_ordinal
                    .store(3, std::sync::atomic::Ordering::Relaxed);
            }
            let base = proxy_single_input(&installed, &model, 300);
            let references = (0..4)
                .map(|index| {
                    ProjectedReference::try_new(
                        &installed,
                        model.clone(),
                        None,
                        vec![(
                            key.clone(),
                            ProjectedAttributeValue::try_new(
                                &installed,
                                TypeId::new(TypeKind::Attribute, "item-key").unwrap(),
                                CanonicalValue::String(
                                    CanonicalString::new(if index == 0 {
                                        "key".to_owned()
                                    } else {
                                        format!("key-{index}")
                                    })
                                    .unwrap(),
                                ),
                            )
                            .unwrap(),
                        )],
                    )
                    .unwrap()
                })
                .collect();
            let create = ProjectedCreate::try_new(
                &installed,
                model.clone(),
                base.fields()
                    .iter()
                    .map(|(field, values)| (field.clone(), values.clone()))
                    .collect(),
                vec![(role.clone(), references)],
            )
            .unwrap();
            let control =
                ProjectedBatchInvocationControl::capture(Default::default(), Default::default());
            let executor = ProjectedCrudExecutor::new(&installed);
            let batch = executor
                .single_controlled_write_batch(
                    &model,
                    ProjectedBatchOperation::Update,
                    ProjectedBatchRow::Update {
                        iid: "0x20".into(),
                        replacement: create,
                    },
                    &control,
                )
                .unwrap();
            let result = executor
                .execute_single_write_on_target(
                    crate::QueryTarget::Proxy(&proxy),
                    &batch,
                    control,
                    Ok,
                )
                .await;
            if missing {
                let crate::QueryTargetError::Commit(error) = result.unwrap_err() else {
                    panic!("signed refusal");
                };
                let expected = crate::projected_batch_executor::stored_value_at_reference(
                    ErrorCode::PROJECTED_BATCH_REFERENCE_MISSING,
                    "A projected role-player reference did not resolve exactly once",
                    &model,
                    &role,
                    0,
                    3,
                    &model,
                );
                assert_eq!(error.diagnostic().code(), expected.code());
                assert_eq!(error.diagnostic().path(), expected.path());
                assert_eq!(
                    error.error.commit_failure_certainty(),
                    Some(crate::CommitFailureCertainty::DefinitelyAborted)
                );
                assert_eq!(
                    transport
                        .dispatched_writes
                        .load(std::sync::atomic::Ordering::Relaxed),
                    0
                );
            } else {
                let things = result.unwrap();
                assert_eq!(things.count(), 1);
                assert_eq!(things.items()[0].iid(), "0x20");
                let player = &things.items()[0].roles()[&role][0];
                assert_eq!(player.iid(), "0x20");
                assert_eq!(
                    player.keys()[&key].value(),
                    &CanonicalValue::String(CanonicalString::new("key").unwrap())
                );
            }
            let seen = transport.seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            let plans = seen[0].plans();
            let lookups = plans
                .iter()
                .take_while(|entry| !entry.plan().writes())
                .count();
            assert_eq!(lookups, 3);
            assert!(plans[lookups..].iter().all(|entry| {
                entry
                    .result_refs()
                    .iter()
                    .map(|reference| reference.source_plan)
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    <= 1
            }));
        }
    }

    #[tokio::test]
    async fn proxy_insert_and_keyed_put_prove_invocation_start_references_before_writes() {
        use tracing::instrument::WithSubscriber;
        for operation in [
            ProjectedBatchOperation::Insert,
            ProjectedBatchOperation::Put,
        ] {
            let model = TypeId::new(TypeKind::Relation, "wide-edge").unwrap();
            let role = RoleId::new("wide-edge", "member").unwrap();
            let key =
                OwnsFactId::new(model.clone(), AttributeId::new("item-key").unwrap()).unwrap();
            let (installed, proxy, transport) = single_proxy_fixture(model.clone(), 1, 300);
            transport
                .missing_guard_ordinal
                .store(1, std::sync::atomic::Ordering::Relaxed);
            let base = proxy_single_input(&installed, &model, 300);
            let reference = ProjectedReference::try_new(
                &installed,
                model.clone(),
                None,
                vec![(
                    key,
                    ProjectedAttributeValue::try_new(
                        &installed,
                        TypeId::new(TypeKind::Attribute, "item-key").unwrap(),
                        CanonicalValue::String(CanonicalString::new("prior-key").unwrap()),
                    )
                    .unwrap(),
                )],
            )
            .unwrap();
            let create = ProjectedCreate::try_new(
                &installed,
                model.clone(),
                base.fields()
                    .iter()
                    .map(|(field, values)| (field.clone(), values.clone()))
                    .collect(),
                vec![(role.clone(), vec![reference])],
            )
            .unwrap();
            let second_base = proxy_batch_input(&installed, &model, 300, "second-key");
            let second = ProjectedCreate::try_new(
                &installed,
                model.clone(),
                second_base
                    .fields()
                    .iter()
                    .map(|(field, values)| (field.clone(), values.clone()))
                    .collect(),
                create
                    .roles()
                    .iter()
                    .map(|(role, players)| (role.clone(), players.clone()))
                    .collect(),
            )
            .unwrap();
            let batch = ProjectedBatch::try_new(
                &installed,
                model.clone(),
                operation,
                vec![
                    ProjectedBatchRow::Create(create),
                    ProjectedBatchRow::Create(second),
                ],
            )
            .unwrap();
            let inspection = ProjectedBatchExecutor::new(&installed)
                .explain_on_target(
                    crate::QueryTarget::Proxy(&proxy),
                    &batch,
                    ProjectedBatchInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    ),
                )
                .unwrap();
            let json = String::from_utf8(inspection.canonical_bytes().unwrap()).unwrap();
            for marker in ["prior-key", "second-key"] {
                assert!(
                    !json.contains(marker),
                    "static write explanation exposed a caller key"
                );
            }
            let (events, dispatch) = crate::debug::capture_events();
            let result = ProjectedBatchExecutor::new(&installed)
                .execute_on_target_mapped(
                    crate::QueryTarget::Proxy(&proxy),
                    &batch,
                    ProjectedBatchInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    ),
                    None,
                    |result| Ok(Some(result)),
                )
                .with_subscriber(dispatch)
                .await;
            let trace = format!("{:?}", events.lock().unwrap());
            assert!(!trace.contains("prior-key") && !trace.contains("second-key"));
            let crate::QueryTargetError::Commit(error) = result.unwrap_err() else {
                panic!("signed refusal")
            };
            let error_text = format!("{error:?} {error}");
            assert!(!error_text.contains("prior-key") && !error_text.contains("second-key"));
            let expected = crate::projected_batch_executor::stored_value_at_reference(
                ErrorCode::PROJECTED_BATCH_REFERENCE_MISSING,
                "A projected role-player reference did not resolve exactly once",
                &model,
                &role,
                1,
                1,
                &model,
            );
            assert_eq!(error.diagnostic().code(), expected.code());
            assert_eq!(error.diagnostic().path(), expected.path());
            assert_eq!(
                error.error.commit_failure_certainty(),
                Some(crate::CommitFailureCertainty::DefinitelyAborted)
            );
            assert_eq!(
                transport
                    .dispatched_writes
                    .load(std::sync::atomic::Ordering::Relaxed),
                0
            );
            let seen = transport.seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert_eq!(seen[0].plans().len(), 5);
            assert!(!seen[0].plans()[0].plan().writes());
            assert_eq!(seen[0].plans()[2].result_refs()[0].source_plan, 1);
        }
    }

    #[tokio::test]
    async fn proxy_guard_after_an_earlier_row_reports_the_batch_reference_ordinal() {
        let model = TypeId::new(TypeKind::Relation, "wide-edge").unwrap();
        let player = TypeId::new(TypeKind::Entity, "wide-item").unwrap();
        let role = RoleId::new("wide-edge", "member").unwrap();
        let (installed, proxy, transport) = single_proxy_fixture(model.clone(), 1, 300);
        transport
            .missing_guard_ordinal
            .store(1, std::sync::atomic::Ordering::Relaxed);
        let first = proxy_batch_input(&installed, &model, 1, "first");
        let base = proxy_batch_input(&installed, &model, 300, "second");
        let mut players = base.roles()[&role].clone();
        players.push(
            ProjectedReference::try_new(&installed, player.clone(), Some("0x11".into()), vec![])
                .unwrap(),
        );
        let second = ProjectedCreate::try_new(
            &installed,
            model.clone(),
            base.fields()
                .iter()
                .map(|(field, values)| (field.clone(), values.clone()))
                .collect(),
            vec![(role.clone(), players)],
        )
        .unwrap();
        let batch = ProjectedBatch::try_new(
            &installed,
            model.clone(),
            ProjectedBatchOperation::Insert,
            vec![
                ProjectedBatchRow::Create(first),
                ProjectedBatchRow::Create(second),
            ],
        )
        .unwrap();
        let result = ProjectedBatchExecutor::new(&installed)
            .execute_on_target_mapped(
                crate::QueryTarget::Proxy(&proxy),
                &batch,
                ProjectedBatchInvocationControl::capture(Default::default(), Default::default()),
                None,
                |result| Ok(Some(result)),
            )
            .await;
        let crate::QueryTargetError::Commit(error) = result.unwrap_err() else {
            panic!("signed refusal")
        };
        let expected = crate::projected_batch_executor::stored_value_at_reference(
            ErrorCode::PROJECTED_BATCH_REFERENCE_MISSING,
            "A projected role-player reference did not resolve exactly once",
            &model,
            &role,
            1,
            2,
            &player,
        );
        assert_eq!(error.diagnostic().code(), expected.code());
        assert_eq!(error.diagnostic().path(), expected.path());
        assert_eq!(
            error.error.commit_failure_certainty(),
            Some(crate::CommitFailureCertainty::DefinitelyAborted)
        );
        assert_eq!(
            transport
                .dispatched_writes
                .load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        let seen = transport.seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].plans().len(), 4);
        assert!(seen[0].plans()[0].plan().writes());
        assert!(!seen[0].plans()[1].plan().writes());
    }

    #[tokio::test]
    async fn proxy_wide_guard_maps_signed_missing_cell_before_any_write() {
        let model = TypeId::new(TypeKind::Relation, "wide-edge").unwrap();
        let player = TypeId::new(TypeKind::Entity, "wide-item").unwrap();
        let role = RoleId::new("wide-edge", "member").unwrap();
        let (installed, proxy, transport) = single_proxy_fixture(model.clone(), 1, 300);
        transport
            .missing_guard_ordinal
            .store(2, std::sync::atomic::Ordering::Relaxed);
        let base = proxy_single_input(&installed, &model, 300);
        let create = ProjectedCreate::try_new(
            &installed,
            model.clone(),
            base.fields()
                .iter()
                .map(|(field, values)| (field.clone(), values.clone()))
                .collect(),
            vec![(
                role.clone(),
                (0..3)
                    .map(|index| {
                        ProjectedReference::try_new(
                            &installed,
                            player.clone(),
                            Some(format!("0x{:02x}", 0x10 + index)),
                            vec![],
                        )
                        .unwrap()
                    })
                    .collect(),
            )],
        )
        .unwrap();
        let control =
            ProjectedBatchInvocationControl::capture(Default::default(), Default::default());
        let batch = ProjectedBatch::try_new_for_invocation(
            &installed,
            model.clone(),
            ProjectedBatchOperation::Insert,
            vec![ProjectedBatchRow::Create(create)],
            &control,
        )
        .unwrap();
        let error = ProjectedBatchExecutor::new(&installed)
            .execute_on_target_mapped(
                crate::QueryTarget::Proxy(&proxy),
                &batch,
                control,
                (),
                |_| panic!("a refused graph cannot publish roots"),
            )
            .await
            .unwrap_err();
        let crate::QueryTargetError::Commit(error) = error else {
            panic!("classified signed refusal");
        };
        let expected = crate::projected_batch_executor::stored_value_at_reference(
            ErrorCode::PROJECTED_BATCH_REFERENCE_MISSING,
            "A projected role-player reference did not resolve exactly once",
            &model,
            &role,
            0,
            2,
            &player,
        );
        let actual = error.diagnostic();
        assert_eq!(actual.code(), expected.code());
        assert_eq!(actual.category(), expected.category());
        assert_eq!(actual.path(), expected.path());
        assert_eq!(
            error.error.commit_failure_certainty(),
            Some(crate::CommitFailureCertainty::DefinitelyAborted)
        );
        assert!(std::error::Error::source(error.as_ref()).is_some());
        assert_eq!(
            transport
                .dispatched_writes
                .load(std::sync::atomic::Ordering::Relaxed),
            0
        );
        let seen = transport.seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(seen[0].plans().len() > 1);
        assert_eq!(seen[0].plans()[1].result_refs().len(), 2);
        use type_bridge_contract::sdk_diagnostic::{SdkDiagnosticDetailValue, SdkDiagnosticName};
        assert_eq!(
            actual
                .details()
                .get(&SdkDiagnosticName::new("source_column").unwrap()),
            Some(&SdkDiagnosticDetailValue::Signed(3))
        );
    }

    #[tokio::test]
    async fn batch_proxy_writes_keep_sparse_plural_indexes_and_one_exchange() {
        for kind in [TypeKind::Entity, TypeKind::Relation] {
            for operation in [
                ProjectedBatchOperation::Insert,
                ProjectedBatchOperation::Put,
                ProjectedBatchOperation::Update,
            ] {
                let model = TypeId::new(
                    kind,
                    if kind == TypeKind::Entity {
                        "wide-item"
                    } else {
                        "wide-edge"
                    },
                )
                .unwrap();
                let update = operation == ProjectedBatchOperation::Update;
                let indexes = if update { vec![0, 2] } else { vec![1, 1, 2] };
                let (installed, proxy, transport) =
                    single_proxy_fixture(model.clone(), indexes.len(), 1);
                *transport.input_indexes.lock().unwrap() = Some(indexes.clone());
                let control = ProjectedBatchInvocationControl::capture(
                    Default::default(),
                    Default::default(),
                );
                let rows = (0..3)
                    .map(|index| {
                        let input =
                            proxy_batch_input(&installed, &model, 1, &format!("key-{index}"));
                        if update {
                            ProjectedBatchRow::Update {
                                iid: ["0x20", "0x21", "0x22"][index].into(),
                                replacement: input,
                            }
                        } else {
                            ProjectedBatchRow::Create(input)
                        }
                    })
                    .collect();
                let batch = ProjectedBatch::try_new_for_invocation(
                    &installed, model, operation, rows, &control,
                )
                .unwrap();
                let mapped = std::sync::atomic::AtomicUsize::new(0);
                let direct = crate::projected_batch_executor::inline_batch_plan_bytes_for_test(
                    &installed,
                    &batch,
                    proxy.execution_identity(),
                    false,
                )
                .unwrap();
                let result = ProjectedBatchExecutor::new(&installed)
                    .execute_on_target_mapped(
                        crate::QueryTarget::Proxy(&proxy),
                        &batch,
                        control,
                        None,
                        |result| {
                            mapped.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            Ok(Some(result))
                        },
                    )
                    .await;
                if update {
                    let error = result
                        .unwrap_err()
                        .into_diagnostic(SdkProviderOperation::Write);
                    assert_eq!(error.code().as_str(), "query_plan_key_update");
                    assert!(error.path().contains(&SdkDiagnosticPathSegment::Index(1)));
                    assert_eq!(
                        transport
                            .dispatched_writes
                            .load(std::sync::atomic::Ordering::Relaxed),
                        0
                    );
                    continue;
                }
                let result = result.unwrap();
                let Some(ProjectedBatchResult::Things(things)) = result else {
                    panic!("expected mapped batch");
                };
                assert_eq!(things.count(), indexes.len());
                assert_eq!(things.input_indexes(), indexes);
                assert_eq!(mapped.load(std::sync::atomic::Ordering::Relaxed), 1);
                let seen = transport.seen.lock().unwrap();
                assert_eq!(seen.len(), 1);
                assert_eq!(seen[0].plans().len(), 1);
                assert_eq!(
                    seen[0].plans()[0]
                        .bound_plan(&transport.schema)
                        .unwrap()
                        .canonical_bytes()
                        .unwrap(),
                    direct
                );
            }
        }
    }

    #[tokio::test]
    async fn batch_proxy_empty_inputs_are_validated_without_exchange_or_mapper() {
        let model = TypeId::new(TypeKind::Entity, "wide-item").unwrap();
        let (installed, proxy, transport) = single_proxy_fixture(model.clone(), 0, 0);
        for operation in [
            ProjectedBatchOperation::Insert,
            ProjectedBatchOperation::Put,
            ProjectedBatchOperation::Update,
            ProjectedBatchOperation::Delete,
        ] {
            let control =
                ProjectedBatchInvocationControl::capture(Default::default(), Default::default());
            let batch = ProjectedBatch::try_new_for_invocation(
                &installed,
                model.clone(),
                operation,
                vec![],
                &control,
            )
            .unwrap();
            let value = ProjectedBatchExecutor::new(&installed)
                .execute_on_target_mapped(
                    crate::QueryTarget::Proxy(&proxy),
                    &batch,
                    control,
                    7,
                    |_| panic!("empty mapper invoked"),
                )
                .await
                .unwrap();
            assert_eq!(value, 7);
            assert!(transport.seen.lock().unwrap().is_empty());
        }
    }

    fn explained_bound_text(steps: &[crate::execution_program::ExplainedStep]) -> Vec<String> {
        use crate::execution_program::ExplainedStep;
        steps
            .iter()
            .flat_map(|step| match step {
                ExplainedStep::Bound { plan, .. }
                | ExplainedStep::ProviderStatement { plan, .. } => plan.statements.clone(),
                ExplainedStep::Guard { step, .. } => {
                    explained_bound_text(std::slice::from_ref(step.as_ref()))
                }
                ExplainedStep::Scope { steps } => explained_bound_text(steps),
                step => panic!("expected bound proxy program: {step:?}"),
            })
            .collect()
    }

    fn staged_bound_text(
        request: &type_bridge_contract::query_remote::StagedRequest,
        schema: &type_bridge_contract::schema::DeclaredSchema,
    ) -> Vec<String> {
        request
            .plans()
            .iter()
            .flat_map(|entry| {
                let plan = entry.bound_plan(schema).unwrap();
                let wire = crate::query_plan_exec::staged_query(&plan, true).unwrap();
                wire.snapshot
                    .into_iter()
                    .map(|snapshot| snapshot.0)
                    .chain(std::iter::once(wire.typeql))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[tokio::test]
    async fn field_filter_update_hydrates_every_match_in_one_staged_write() {
        use crate::{
            ProjectedManagerComparison, ProjectedManagerFilter, ProjectedManagerFilterExecutor,
            ProjectedManagerFilterInvocationControl,
        };
        use type_bridge_contract::projection::ProjectedTokenIdentity;
        for (kind, label) in [
            (TypeKind::Entity, "wide-item"),
            (TypeKind::Relation, "wide-edge"),
        ] {
            for roots in [0, 1, 3] {
                let model = TypeId::new(kind, label).unwrap();
                let (installed, proxy, transport) = single_proxy_fixture(model.clone(), roots, 2);
                let replacement = proxy_single_input(&installed, &model, 2);
                let field =
                    OwnsFactId::new(model.clone(), AttributeId::new("item-tag").unwrap()).unwrap();
                let token = ProjectedTokenIdentity::Field {
                    owner: model.clone(),
                    field,
                };
                let value = ProjectedAttributeValue::try_new(
                    &installed,
                    TypeId::new(TypeKind::Attribute, "item-tag").unwrap(),
                    CanonicalValue::String(CanonicalString::new("before").unwrap()),
                )
                .unwrap();
                let filter = ProjectedManagerFilter::try_new(&installed, model)
                    .unwrap()
                    .try_and(&installed, &token, ProjectedManagerComparison::Eq, &value)
                    .unwrap();
                let explanation = ProjectedManagerFilterExecutor::new(&installed)
                    .explain_update_on_target(
                        crate::QueryTarget::Proxy(&proxy),
                        &filter,
                        replacement.clone(),
                        ProjectedManagerFilterInvocationControl::capture(
                            Default::default(),
                            Default::default(),
                        ),
                    )
                    .unwrap();
                assert!(transport.seen.lock().unwrap().is_empty());
                let result = ProjectedManagerFilterExecutor::new(&installed)
                    .update_on_target(
                        crate::QueryTarget::Proxy(&proxy),
                        &filter,
                        replacement.clone(),
                        ProjectedManagerFilterInvocationControl::capture(
                            Default::default(),
                            Default::default(),
                        ),
                    )
                    .await
                    .unwrap();
                assert_eq!(result.count(), roots);
                let seen = transport.seen.lock().unwrap();
                assert_eq!(seen.len(), 1);
                assert_eq!(seen[0].plans().len(), 2);
                assert_eq!(
                    explained_bound_text(&explanation.steps)
                        .iter()
                        .map(|statement| statement
                            .replace("{player_iid_0}", "0x10")
                            .replace("{root_iid_0}", "0x20")
                            .replace("{probe_iid_0}", "0x20"))
                        .collect::<Vec<_>>(),
                    staged_bound_text(&seen[0], &transport.schema)
                );
                assert_eq!(
                    transport
                        .dispatched_writes
                        .load(std::sync::atomic::Ordering::Relaxed),
                    1
                );
            }
        }
    }

    #[tokio::test]
    async fn field_filter_delete_uses_one_staged_write_for_every_match() {
        use crate::{
            ProjectedManagerComparison, ProjectedManagerFilter, ProjectedManagerFilterExecutor,
            ProjectedManagerFilterInvocationControl,
        };
        use type_bridge_contract::projection::ProjectedTokenIdentity;
        for (kind, label) in [
            (TypeKind::Entity, "wide-item"),
            (TypeKind::Relation, "wide-edge"),
        ] {
            let model = TypeId::new(kind, label).unwrap();
            let (installed, proxy, transport) = single_proxy_fixture(model.clone(), 3, 0);
            let field =
                OwnsFactId::new(model.clone(), AttributeId::new("item-tag").unwrap()).unwrap();
            let token = ProjectedTokenIdentity::Field {
                owner: model.clone(),
                field,
            };
            let value = ProjectedAttributeValue::try_new(
                &installed,
                TypeId::new(TypeKind::Attribute, "item-tag").unwrap(),
                CanonicalValue::String(
                    type_bridge_contract::value::CanonicalString::new("tag-0").unwrap(),
                ),
            )
            .unwrap();
            let filter = ProjectedManagerFilter::try_new(&installed, model.clone())
                .unwrap()
                .try_and(&installed, &token, ProjectedManagerComparison::Eq, &value)
                .unwrap();
            let explanation = ProjectedManagerFilterExecutor::new(&installed)
                .explain_delete_on_target(
                    crate::QueryTarget::Proxy(&proxy),
                    &filter,
                    ProjectedManagerFilterInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    ),
                )
                .unwrap();
            assert!(transport.seen.lock().unwrap().is_empty());
            ProjectedManagerFilterExecutor::new(&installed)
                .delete_on_target(
                    crate::QueryTarget::Proxy(&proxy),
                    &filter,
                    ProjectedManagerFilterInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    ),
                )
                .await
                .unwrap();
            let seen = transport.seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert_eq!(seen[0].plans().len(), 1);
            assert_eq!(
                explained_bound_text(&explanation.steps),
                staged_bound_text(&seen[0], &transport.schema)
            );
            let expressions = [crate::_dynamic::DynamicExpr::Compare {
                attr_name: "item-tag".into(),
                operator: crate::_dynamic::DynamicComparisonOp::Eq,
                value: AttributeValue::String("tag-0".into()),
            }];
            let expected = ManagerPlans::new(installed.manager_registry().unwrap())
                .delete_matching(
                    label,
                    crate::plan_builders::manager::ManagerSelection::Filter(&expressions),
                    true,
                    false,
                )
                .unwrap();
            assert_eq!(
                seen[0].plans()[0].plan().canonical_bytes().unwrap(),
                expected.local().canonical_bytes().unwrap()
            );
            assert_eq!(
                transport
                    .dispatched_writes
                    .load(std::sync::atomic::Ordering::Relaxed),
                1
            );
        }
    }

    #[tokio::test]
    async fn scalar_iid_filter_first_keeps_lookup_plan_bytes() {
        use crate::{
            ProjectedManagerFilter, ProjectedManagerFilterExecutor,
            ProjectedManagerFilterInvocationControl,
        };
        for target in [
            BindingTarget::Python,
            BindingTarget::TypeScript,
            BindingTarget::Rust,
        ] {
            for (kind, label) in [
                (TypeKind::Entity, "wide-item"),
                (TypeKind::Relation, "wide-edge"),
            ] {
                for subtypes in [false, true] {
                    let model = TypeId::new(kind, label).unwrap();
                    let (installed, proxy, transport) = single_proxy_fixture_with_projection(
                        model.clone(),
                        1,
                        1,
                        type_bridge_contract::limits::QueryLimits::PLAN,
                        wide_single_projection_for_target(false, target),
                    );
                    let original = if subtypes {
                        ProjectedManagerFilterExecutor::new(&installed)
                            .get_by_iid_including_subtypes_on_target(
                                crate::QueryTarget::Proxy(&proxy),
                                &model,
                                "0x20",
                                ProjectedManagerFilterInvocationControl::capture(
                                    Default::default(),
                                    Default::default(),
                                ),
                            )
                            .await
                            .unwrap()
                            .unwrap()
                    } else {
                        ProjectedCrudExecutor::new(&installed)
                            .get_by_iid_on_target(
                                crate::QueryTarget::Proxy(&proxy),
                                &model,
                                "0x20",
                                None,
                            )
                            .await
                            .unwrap()
                            .unwrap()
                            .into()
                    };
                    let filter = ProjectedManagerFilter::try_new(&installed, model)
                        .unwrap()
                        .try_and_iid(
                            &installed,
                            &type_bridge_contract::id::Iid::new("0x20").unwrap(),
                        )
                        .unwrap();
                    let filter = if subtypes {
                        filter.including_subtypes()
                    } else {
                        filter
                    };
                    let filtered = ProjectedManagerFilterExecutor::new(&installed)
                        .first_on_target(
                            crate::QueryTarget::Proxy(&proxy),
                            &filter,
                            ProjectedManagerFilterInvocationControl::capture(
                                Default::default(),
                                Default::default(),
                            ),
                        )
                        .await
                        .unwrap()
                        .unwrap();
                    assert_eq!(original.iid(), filtered.iid());
                    let seen = transport.seen.lock().unwrap();
                    assert_eq!(seen.len(), 2);
                    assert_eq!(seen[0].plans().len(), seen[1].plans().len());
                    for (left, right) in seen[0].plans().iter().zip(seen[1].plans()) {
                        assert_eq!(
                            left.plan().canonical_bytes().unwrap(),
                            right.plan().canonical_bytes().unwrap()
                        );
                        assert_eq!(left.rows(), right.rows());
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn scalar_iid_filter_update_keeps_inline_and_wide_write_stack_bytes() {
        use crate::{
            ProjectedManagerFilter, ProjectedManagerFilterExecutor,
            ProjectedManagerFilterInvocationControl,
        };
        for target in [
            BindingTarget::Python,
            BindingTarget::TypeScript,
            BindingTarget::Rust,
        ] {
            for (kind, label) in [
                (TypeKind::Entity, "wide-item"),
                (TypeKind::Relation, "wide-edge"),
            ] {
                for tags in [1, 300] {
                    let model = TypeId::new(kind, label).unwrap();
                    let (installed, proxy, transport) = single_proxy_fixture_with_projection(
                        model.clone(),
                        1,
                        tags,
                        type_bridge_contract::limits::QueryLimits::PLAN,
                        wide_single_projection_for_target(false, target),
                    );
                    let input = proxy_single_input(&installed, &model, tags);
                    let executor = ProjectedCrudExecutor::new(&installed);
                    let control = ProjectedBatchInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    );
                    let batch = executor
                        .single_controlled_write_batch(
                            &model,
                            ProjectedBatchOperation::Update,
                            ProjectedBatchRow::Update {
                                iid: "0x20".into(),
                                replacement: input.clone(),
                            },
                            &control,
                        )
                        .unwrap();
                    let original = executor
                        .execute_single_write_on_target(
                            crate::QueryTarget::Proxy(&proxy),
                            &batch,
                            control,
                            Ok,
                        )
                        .await
                        .unwrap();
                    let filter = ProjectedManagerFilter::try_new(&installed, model)
                        .unwrap()
                        .try_and_iid(
                            &installed,
                            &type_bridge_contract::id::Iid::new("0x20").unwrap(),
                        )
                        .unwrap();
                    let filtered = ProjectedManagerFilterExecutor::new(&installed)
                        .update_on_target(
                            crate::QueryTarget::Proxy(&proxy),
                            &filter,
                            input,
                            ProjectedManagerFilterInvocationControl::capture(
                                Default::default(),
                                Default::default(),
                            ),
                        )
                        .await
                        .unwrap();
                    assert_eq!(original.count(), filtered.count());
                    let seen = transport.seen.lock().unwrap();
                    assert_eq!(seen.len(), 2);
                    let original_wire: serde_json::Value =
                        serde_json::from_slice(&seen[0].encode().unwrap()).unwrap();
                    let filtered_wire: serde_json::Value =
                        serde_json::from_slice(&seen[1].encode().unwrap()).unwrap();
                    assert!(original_wire["plans"].is_array());
                    assert!(filtered_wire["plans"].is_array());
                    assert_eq!(
                        type_bridge_contract::codec::to_canonical_json(&original_wire["plans"])
                            .unwrap(),
                        type_bridge_contract::codec::to_canonical_json(&filtered_wire["plans"])
                            .unwrap()
                    );
                    assert_eq!(seen[0].plans().len() == 2, tags == 1);
                }
            }
        }
    }

    #[tokio::test]
    async fn ordered_proxy_single_and_many_deletes_preserve_call_plan_and_one_exchange() {
        for target in [
            BindingTarget::Python,
            BindingTarget::TypeScript,
            BindingTarget::Rust,
        ] {
            for kind in [TypeKind::Entity, TypeKind::Relation] {
                for (single, count) in [(true, 1_usize), (false, 1), (false, 2), (false, 257)] {
                    for roots in [0, 1] {
                        let model = TypeId::new(
                            kind,
                            if kind == TypeKind::Entity {
                                "wide-item"
                            } else {
                                "wide-edge"
                            },
                        )
                        .unwrap();
                        let (installed, proxy, transport) = single_proxy_fixture_with_projection(
                            model.clone(),
                            roots,
                            0,
                            type_bridge_contract::limits::QueryLimits::PLAN,
                            wide_single_projection_for_target(true, target),
                        );
                        transport
                            .mutation_columns
                            .store(1, std::sync::atomic::Ordering::Relaxed);
                        let control = ProjectedBatchInvocationControl::capture(
                            Default::default(),
                            Default::default(),
                        );
                        let batch = if single {
                            ProjectedBatch::try_single_delete(
                                &installed,
                                model,
                                "0x20".into(),
                                &control,
                            )
                        } else {
                            ProjectedBatch::try_new_for_invocation(
                                &installed,
                                model,
                                ProjectedBatchOperation::Delete,
                                (0..count)
                                    .map(|index| ProjectedBatchRow::Delete {
                                        iid: format!("0x{:x}", 0x20 + index),
                                    })
                                    .collect(),
                                &control,
                            )
                        }
                        .unwrap();
                        let direct =
                            crate::projected_batch_executor::inline_batch_plan_bytes_for_test(
                                &installed,
                                &batch,
                                proxy.execution_identity(),
                                false,
                            )
                            .unwrap();
                        let output = ProjectedBatchExecutor::new(&installed)
                            .execute_on_target_mapped(
                                crate::QueryTarget::Proxy(&proxy),
                                &batch,
                                control,
                                None,
                                |result| Ok(Some(result)),
                            )
                            .await
                            .unwrap();
                        assert!(matches!(output, Some(ProjectedBatchResult::Deleted)));
                        {
                            let seen = transport.seen.lock().unwrap();
                            assert_eq!(seen.len(), 1);
                            assert_eq!(seen[0].plans().len(), count.div_ceil(64));
                            if count <= 64 {
                                assert_eq!(
                                    seen[0].plans()[0].plan().canonical_bytes().unwrap(),
                                    direct
                                );
                            }
                            assert!(seen[0].plans().iter().all(|plan| plan.rows().len() <= 64));
                            assert_eq!(
                                transport
                                    .dispatched_writes
                                    .load(std::sync::atomic::Ordering::Relaxed),
                                count.div_ceil(64)
                            );
                        }
                        let iids = (0..count)
                            .map(|index| {
                                type_bridge_contract::id::Iid::new(format!("0x{:x}", 0x20 + index))
                                    .unwrap()
                            })
                            .collect::<Vec<_>>();
                        let filter = crate::ProjectedManagerFilter::try_new(
                            &installed,
                            batch.model().clone(),
                        )
                        .unwrap();
                        let filter = if single {
                            filter.try_and_iid(&installed, &iids[0])
                        } else {
                            filter.try_and_iids(&installed, &iids)
                        }
                        .unwrap();
                        crate::ProjectedManagerFilterExecutor::new(&installed)
                            .delete_on_target(
                                crate::QueryTarget::Proxy(&proxy),
                                &filter,
                                crate::ProjectedManagerFilterInvocationControl::capture(
                                    Default::default(),
                                    Default::default(),
                                ),
                            )
                            .await
                            .unwrap();
                        let seen = transport.seen.lock().unwrap();
                        assert_eq!(seen.len(), 2);
                        assert_eq!(
                            seen[1]
                                .plans()
                                .iter()
                                .map(|plan| plan.plan().canonical_bytes().unwrap())
                                .collect::<Vec<_>>(),
                            seen[0]
                                .plans()
                                .iter()
                                .map(|plan| plan.plan().canonical_bytes().unwrap())
                                .collect::<Vec<_>>()
                        );
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn batch_proxy_deletes_and_snapshots_share_one_plan_and_original_iid_indexes() {
        for kind in [TypeKind::Entity, TypeKind::Relation] {
            for returning in [false, true] {
                for roots in [0, 2] {
                    let model = TypeId::new(
                        kind,
                        if kind == TypeKind::Entity {
                            "wide-item"
                        } else {
                            "wide-edge"
                        },
                    )
                    .unwrap();
                    let (installed, proxy, transport) =
                        single_proxy_fixture(model.clone(), roots, 1);
                    *transport.input_indexes.lock().unwrap() = Some(vec![0, 2]);
                    transport
                        .mutation_columns
                        .store(1, std::sync::atomic::Ordering::Relaxed);
                    let control = ProjectedBatchInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    );
                    let batch = ProjectedBatch::try_new_for_invocation(
                        &installed,
                        model,
                        ProjectedBatchOperation::Delete,
                        ["0x20", "0x21", "0x22"]
                            .into_iter()
                            .map(|iid| ProjectedBatchRow::Delete { iid: iid.into() })
                            .collect(),
                        &control,
                    )
                    .unwrap();
                    let executor = ProjectedBatchExecutor::new(&installed);
                    let executor = if returning {
                        executor.returning_deleted()
                    } else {
                        executor
                    };
                    let target = crate::QueryTarget::Proxy(&proxy);
                    let inspection = executor
                        .explain_on_target(
                            target,
                            &batch,
                            ProjectedBatchInvocationControl::capture(
                                Default::default(),
                                Default::default(),
                            ),
                        )
                        .unwrap();
                    let json = String::from_utf8(inspection.canonical_bytes().unwrap()).unwrap();
                    let text = explained_bound_text(&inspection.steps);
                    assert!(text.iter().any(|statement| statement.contains("delete")));
                    assert_eq!(
                        text.iter().any(|statement| statement.contains("fetch")),
                        returning
                    );
                    for marker in ["0x20", "0x21", "0x22"] {
                        assert!(
                            !json.contains(marker)
                                && text.iter().all(|statement| !statement.contains(marker))
                        );
                    }
                    assert!(transport.seen.lock().unwrap().is_empty());
                    let direct = crate::projected_batch_executor::inline_batch_plan_bytes_for_test(
                        &installed,
                        &batch,
                        proxy.execution_identity(),
                        returning,
                    )
                    .unwrap();
                    let output = executor
                        .execute_on_target_mapped(
                            crate::QueryTarget::Proxy(&proxy),
                            &batch,
                            control,
                            None,
                            |result| Ok(Some(result)),
                        )
                        .await
                        .unwrap();
                    if returning {
                        let Some(ProjectedBatchResult::Things(things)) = output else {
                            panic!("expected snapshots");
                        };
                        assert_eq!(things.count(), roots);
                        assert_eq!(
                            things.input_indexes(),
                            if roots == 0 { &[][..] } else { &[0, 2][..] }
                        );
                        assert!(things.items().iter().all(ProjectedThing::is_deleted));
                    } else {
                        assert!(matches!(output, Some(ProjectedBatchResult::Deleted)));
                    }
                    let seen = transport.seen.lock().unwrap();
                    assert_eq!(seen.len(), 1);
                    assert_eq!(seen[0].plans().len(), 1);
                    assert_eq!(
                        seen[0].plans()[0]
                            .bound_plan(&transport.schema)
                            .unwrap()
                            .canonical_bytes()
                            .unwrap(),
                        direct
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn batch_proxy_mapping_failure_preserves_commit_outcome_and_original_diagnostic() {
        let model = TypeId::new(TypeKind::Entity, "wide-item").unwrap();
        let (installed, proxy, transport) = single_proxy_fixture(model.clone(), 1, 1);
        let control =
            ProjectedBatchInvocationControl::capture(Default::default(), Default::default());
        let batch = ProjectedBatch::try_new_for_invocation(
            &installed,
            model.clone(),
            ProjectedBatchOperation::Insert,
            vec![ProjectedBatchRow::Create(proxy_single_input(
                &installed, &model, 1,
            ))],
            &control,
        )
        .unwrap();
        let expected = ProjectedBatchExecutor::binding_materialization_failure(0);
        let error = ProjectedBatchExecutor::new(&installed)
            .execute_on_target_mapped(
                crate::QueryTarget::Proxy(&proxy),
                &batch,
                control,
                (),
                |_| Err(expected.clone()),
            )
            .await
            .unwrap_err();
        let crate::QueryTargetError::Commit(error) = error else {
            panic!("expected staged failure");
        };
        assert_eq!(error.diagnostic().code().as_str(), "commit_outcome_unknown");
        let source = std::error::Error::source(error.as_ref()).unwrap();
        let original = std::error::Error::source(source)
            .unwrap()
            .downcast_ref::<SdkExecutionDiagnostic>()
            .unwrap();
        assert_eq!(*original, expected);
        assert_eq!(transport.seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn single_proxy_writes_share_inline_bytes_and_materialize_all_roots_or_zero() {
        for kind in [TypeKind::Entity, TypeKind::Relation] {
            for tags in [1, 300] {
                for operation in [
                    ProjectedBatchOperation::Insert,
                    ProjectedBatchOperation::Put,
                    ProjectedBatchOperation::Update,
                ] {
                    for roots in 0..=if tags == 300 || operation == ProjectedBatchOperation::Update
                    {
                        1
                    } else {
                        2
                    } {
                        let model = TypeId::new(
                            kind,
                            if kind == TypeKind::Entity {
                                "wide-item"
                            } else {
                                "wide-edge"
                            },
                        )
                        .unwrap();
                        let (installed, proxy, transport) =
                            single_proxy_fixture(model.clone(), roots, tags);
                        let input = proxy_single_input(&installed, &model, tags);
                        let control = ProjectedBatchInvocationControl::capture(
                            Default::default(),
                            AnswerCancellation::default(),
                        );
                        let executor = ProjectedCrudExecutor::new(&installed);
                        let row = if operation == ProjectedBatchOperation::Update {
                            ProjectedBatchRow::Update {
                                iid: "0x20".into(),
                                replacement: input,
                            }
                        } else {
                            ProjectedBatchRow::Create(input)
                        };
                        let batch = executor
                            .single_controlled_write_batch(&model, operation, row, &control)
                            .unwrap();
                        let explanation = executor
                            .explain_single_write_on_target(
                                crate::QueryTarget::Proxy(&proxy),
                                &batch,
                                ProjectedBatchInvocationControl::capture(
                                    Default::default(),
                                    Default::default(),
                                ),
                            )
                            .unwrap();
                        assert!(transport.seen.lock().unwrap().is_empty());
                        let inline = executor
                            .prepare_controlled_write(&batch, proxy.execution_identity(), None)
                            .unwrap()
                            .map(|single| single.plan.local().canonical_bytes().unwrap());
                        assert_eq!(inline.is_some(), tags == 1);
                        let result = executor.execute_single_write_on_target(crate::QueryTarget::Proxy(&proxy), &batch, control, Ok).await
                            .unwrap_or_else(|error| panic!("kind={kind:?} tags={tags} operation={operation:?} roots={roots}: {error:?}"));
                        assert_eq!(result.count(), roots);
                        assert_eq!(result.item().is_some(), roots == 1);
                        let tag =
                            OwnsFactId::new(model.clone(), AttributeId::new("item-tag").unwrap())
                                .unwrap();
                        assert!(
                            result
                                .items()
                                .iter()
                                .all(|thing| thing.fields()[&tag].len() == tags)
                        );
                        let seen = transport.seen.lock().unwrap();
                        assert_eq!(seen.len(), 1);
                        if let Some(bytes) = inline {
                            assert_eq!(
                                explained_bound_text(&explanation.steps)
                                    .iter()
                                    .map(|statement| statement
                                        .replace("{player_iid_0}", "0x10")
                                        .replace("{root_iid_0}", "0x20")
                                        .replace("{probe_iid_0}", "0x20"))
                                    .collect::<Vec<_>>(),
                                staged_bound_text(&seen[0], &transport.schema)
                            );
                            assert_eq!(
                                seen[0].plans().len(),
                                1 + usize::from(operation == ProjectedBatchOperation::Update)
                            );
                            assert_eq!(
                                seen[0].plans()[0]
                                    .bound_plan(&transport.schema)
                                    .unwrap()
                                    .canonical_bytes()
                                    .unwrap(),
                                bytes
                            );
                        } else {
                            assert!(seen[0].plans().len() > 1);
                            assert!(
                                seen[0]
                                    .plans()
                                    .iter()
                                    .any(|entry| !entry.result_refs().is_empty())
                            );
                        }
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn proxy_single_write_accepts_a_well_formed_missing_key_postflight() {
        let model = TypeId::new(TypeKind::Entity, "wide-item").unwrap();
        let (installed, proxy, transport) = single_proxy_fixture(model.clone(), 0, 300);
        let control =
            ProjectedBatchInvocationControl::capture(Default::default(), Default::default());
        let executor = ProjectedCrudExecutor::new(&installed);
        let batch = executor
            .single_controlled_write_batch(
                &model,
                ProjectedBatchOperation::Update,
                ProjectedBatchRow::Update {
                    iid: "0x20".into(),
                    replacement: proxy_single_input(&installed, &model, 300),
                },
                &control,
            )
            .unwrap();
        let result = executor
            .execute_single_write_on_target(crate::QueryTarget::Proxy(&proxy), &batch, control, Ok)
            .await
            .unwrap();
        assert_eq!(result.count(), 0);
        let seen = transport.seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        let proof = seen[0]
            .plans()
            .last()
            .unwrap()
            .bound_plan(&transport.schema)
            .unwrap();
        assert!(
            matches!(proof.output(), type_bridge_contract::query_plan::QueryOutput::Rows { columns } if columns.len() == 3)
        );
        assert_eq!(
            proof.given_rows().unwrap()[0].values()[0],
            Some(CanonicalValue::Long(0))
        );
    }

    #[tokio::test]
    async fn proxy_batch_key_gate_aborts_before_writes_and_names_the_input_row() {
        for missing in [false, true] {
            let model = TypeId::new(TypeKind::Entity, "wide-item").unwrap();
            let (installed, proxy, transport) =
                single_proxy_fixture(model.clone(), if missing { 1 } else { 2 }, 1);
            if !missing {
                transport
                    .mismatched_key_row
                    .store(1, std::sync::atomic::Ordering::Relaxed);
            }
            let batch = ProjectedBatch::try_new(
                &installed,
                model.clone(),
                ProjectedBatchOperation::Update,
                vec![
                    ProjectedBatchRow::Update {
                        iid: "0x20".into(),
                        replacement: proxy_batch_input(&installed, &model, 1, "first"),
                    },
                    ProjectedBatchRow::Update {
                        iid: "0x22".into(),
                        replacement: proxy_batch_input(&installed, &model, 1, "second"),
                    },
                ],
            )
            .unwrap();
            let (events, dispatch) = crate::debug::capture_events();
            use tracing::instrument::WithSubscriber;
            let executor = ProjectedBatchExecutor::new(&installed);
            let error = executor
                .execute_on_target_mapped(
                    crate::QueryTarget::Proxy(&proxy),
                    &batch,
                    ProjectedBatchInvocationControl::capture(
                        Default::default(),
                        Default::default(),
                    ),
                    (),
                    |_| Ok(()),
                )
                .with_subscriber(dispatch.clone())
                .await
                .unwrap_err()
                .into_diagnostic(SdkProviderOperation::Write);
            let explanation = tracing::dispatcher::with_default(&dispatch, || {
                executor
                    .explain_on_target(
                        crate::QueryTarget::Proxy(&proxy),
                        &batch,
                        ProjectedBatchInvocationControl::capture(
                            Default::default(),
                            Default::default(),
                        ),
                    )
                    .unwrap()
            });
            let events = events.lock().unwrap();
            let programs = events
                .iter()
                .filter(|event| event.name == "type_bridge.plan.program")
                .collect::<Vec<_>>();
            assert_eq!(programs.len(), 1);
            assert_eq!(
                programs[0].fields["program"],
                String::from_utf8(explanation.canonical_bytes().unwrap()).unwrap()
            );
            assert_eq!(error.code().as_str(), "query_plan_key_update");
            assert_eq!(error.message().as_str(), "IID not found or key differs");
            assert!(error.path().contains(&SdkDiagnosticPathSegment::Index(1)));
            assert_eq!(
                transport
                    .dispatched_writes
                    .load(std::sync::atomic::Ordering::Relaxed),
                0
            );
            let seen = transport.seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert!(!seen[0].plans()[0].plan().writes());
            assert!(!seen[0].plans()[1].plan().writes());
            assert_eq!(seen[0].plans()[1].result_refs()[0].source_column, 2);
        }
    }

    #[tokio::test]
    async fn proxy_mutation_inspection_matches_guard_statement_admission() {
        use crate::{ProjectedManagerFilterExecutor, ProjectedManagerFilterInvocationControl};
        for filtered in [false, true] {
            let model = TypeId::new(TypeKind::Entity, "wide-item").unwrap();
            let (installed, proxy, transport) = single_proxy_fixture(model.clone(), 0, 1);
            let replacement = proxy_single_input(&installed, &model, 1);
            let limits = crate::QueryExecutionResourceLimits {
                statements: Some(1),
                ..Default::default()
            };
            let (inspected, executed) = if filtered {
                let filter = crate::ProjectedManagerFilter::try_new(&installed, model.clone())
                    .unwrap()
                    .try_and(
                        &installed,
                        &type_bridge_contract::projection::ProjectedTokenIdentity::Field {
                            owner: model.clone(),
                            field: OwnsFactId::new(
                                model.clone(),
                                AttributeId::new("item-tag").unwrap(),
                            )
                            .unwrap(),
                        },
                        crate::ProjectedManagerComparison::Eq,
                        &ProjectedAttributeValue::try_new(
                            &installed,
                            TypeId::new(TypeKind::Attribute, "item-tag").unwrap(),
                            CanonicalValue::String(CanonicalString::new("before").unwrap()),
                        )
                        .unwrap(),
                    )
                    .unwrap();
                let executor = ProjectedManagerFilterExecutor::new(&installed);
                let control =
                    || ProjectedManagerFilterInvocationControl::capture(limits, Default::default());
                (
                    executor.explain_update_on_target(
                        crate::QueryTarget::Proxy(&proxy),
                        &filter,
                        replacement.clone(),
                        control(),
                    ),
                    executor
                        .update_on_target(
                            crate::QueryTarget::Proxy(&proxy),
                            &filter,
                            replacement,
                            control(),
                        )
                        .await
                        .map(|_| ()),
                )
            } else {
                let executor = ProjectedCrudExecutor::new(&installed);
                let control =
                    || ProjectedBatchInvocationControl::capture(limits, Default::default());
                let batch = executor
                    .single_controlled_write_batch(
                        &model,
                        ProjectedBatchOperation::Update,
                        ProjectedBatchRow::Update {
                            iid: "0x20".into(),
                            replacement,
                        },
                        &control(),
                    )
                    .unwrap();
                (
                    executor.explain_single_write_on_target(
                        crate::QueryTarget::Proxy(&proxy),
                        &batch,
                        control(),
                    ),
                    executor
                        .execute_single_write_on_target(
                            crate::QueryTarget::Proxy(&proxy),
                            &batch,
                            control(),
                            |_| Ok(()),
                        )
                        .await,
                )
            };
            let executed = executed
                .unwrap_err()
                .into_diagnostic(SdkProviderOperation::Write);
            // Native learns that the same second statement is needed after the write.
            let mut native = ExecutionLedger::new(limits, 0);
            native.charge_preflight(0, 1).unwrap();
            assert_eq!(
                native.admit_additional_statements(1, limits).unwrap_err(),
                executed
            );
            assert_eq!(
                executed.code().as_str(),
                type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT.as_str()
            );
            assert_eq!(
                inspected
                    .unwrap_err()
                    .into_diagnostic(SdkProviderOperation::Write),
                executed,
                "filtered={filtered}"
            );
            assert!(transport.seen.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn proxy_key_update_classifies_only_zero_row_writes_in_the_same_stack() {
        for (roots, mismatch) in [(0, false), (0, true), (1, true)] {
            let model = TypeId::new(TypeKind::Entity, "wide-item").unwrap();
            let (installed, proxy, transport) = single_proxy_fixture(model.clone(), roots, 1);
            transport
                .mismatched_key
                .store(mismatch, std::sync::atomic::Ordering::Relaxed);
            let control =
                ProjectedBatchInvocationControl::capture(Default::default(), Default::default());
            let executor = ProjectedCrudExecutor::new(&installed);
            let batch = executor
                .single_controlled_write_batch(
                    &model,
                    ProjectedBatchOperation::Update,
                    ProjectedBatchRow::Update {
                        iid: "0x20".into(),
                        replacement: proxy_single_input(&installed, &model, 1),
                    },
                    &control,
                )
                .unwrap();
            let (events, dispatch) = crate::debug::capture_events();
            let _provisional = tracing::dispatcher::with_default(&dispatch, || {
                executor
                    .explain_single_write_on_target(
                        crate::QueryTarget::Proxy(&proxy),
                        &batch,
                        ProjectedBatchInvocationControl::capture(
                            Default::default(),
                            Default::default(),
                        ),
                    )
                    .unwrap()
            });
            assert!(
                events.lock().unwrap().is_empty(),
                "inspection must be silent"
            );
            use tracing::instrument::WithSubscriber;
            let result = executor
                .execute_single_write_on_target(
                    crate::QueryTarget::Proxy(&proxy),
                    &batch,
                    control,
                    Ok,
                )
                .with_subscriber(dispatch.clone())
                .await;
            let explanation = tracing::dispatcher::with_default(&dispatch, || {
                executor
                    .explain_single_write_on_target(
                        crate::QueryTarget::Proxy(&proxy),
                        &batch,
                        ProjectedBatchInvocationControl::capture(
                            Default::default(),
                            Default::default(),
                        ),
                    )
                    .unwrap()
            });
            let events = events.lock().unwrap();
            let programs = events
                .iter()
                .filter(|event| event.name == "type_bridge.plan.program")
                .collect::<Vec<_>>();
            assert_eq!(programs.len(), 1);
            assert_eq!(
                programs[0].fields["program"],
                String::from_utf8(explanation.canonical_bytes().unwrap()).unwrap()
            );
            if roots == 0 && mismatch {
                assert_eq!(
                    result
                        .unwrap_err()
                        .into_diagnostic(SdkProviderOperation::Write)
                        .code()
                        .as_str(),
                    "query_plan_key_update"
                );
            } else {
                assert_eq!(result.unwrap().count(), roots);
            }
            let seen = transport.seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert_eq!(seen[0].plans().len(), 2);
            assert_eq!(
                seen[0].plans()[1].plan().operation(),
                type_bridge_contract::query_plan::Operation::Exists
            );
        }
    }

    #[tokio::test]
    async fn single_proxy_write_negotiates_query_limits_before_selecting_pieces() {
        let mut raised = type_bridge_contract::limits::QueryLimits::PLAN;
        raised.structural.bindings = 1024;
        raised.structural.boolean_terms = 512;
        for client_raised in [false, true] {
            for server_raised in [false, true] {
                let model = TypeId::new(TypeKind::Entity, "wide-item").unwrap();
                let (installed, proxy, transport) = single_proxy_fixture_with_limits(
                    model.clone(),
                    1,
                    300,
                    if server_raised {
                        raised
                    } else {
                        type_bridge_contract::limits::QueryLimits::PLAN
                    },
                );
                let proxy = proxy
                    .with_query_limits(if client_raised {
                        raised
                    } else {
                        type_bridge_contract::limits::QueryLimits::PLAN
                    })
                    .unwrap();
                let input = proxy_single_input(&installed, &model, 300);
                let executor = ProjectedCrudExecutor::new(&installed);
                let control = ProjectedBatchInvocationControl::capture(
                    Default::default(),
                    AnswerCancellation::default(),
                );
                let batch = executor
                    .single_controlled_write_batch(
                        &model,
                        ProjectedBatchOperation::Insert,
                        ProjectedBatchRow::Create(input),
                        &control,
                    )
                    .unwrap();
                let result = executor
                    .execute_single_write_on_target(
                        crate::QueryTarget::Proxy(&proxy),
                        &batch,
                        control,
                        Ok,
                    )
                    .await
                    .unwrap();
                assert_eq!(result.count(), 1);
                let seen = transport.seen.lock().unwrap();
                assert_eq!(seen.len(), 1);
                assert_eq!(seen[0].plans().len() == 1, client_raised && server_raised);
                assert_eq!(
                    proxy.query_limits(),
                    if client_raised && server_raised {
                        raised
                    } else {
                        type_bridge_contract::limits::QueryLimits::PLAN
                    }
                );
            }
        }
    }

    #[tokio::test]
    async fn single_proxy_update_keeps_the_exact_iid_fence_after_remote_commit() {
        let model = TypeId::new(TypeKind::Entity, "wide-item").unwrap();
        let (installed, proxy, transport) = single_proxy_fixture(model.clone(), 2, 1);
        let input = proxy_single_input(&installed, &model, 1);
        let control = ProjectedBatchInvocationControl::capture(
            Default::default(),
            AnswerCancellation::default(),
        );
        let executor = ProjectedCrudExecutor::new(&installed);
        let batch = executor
            .single_controlled_write_batch(
                &model,
                ProjectedBatchOperation::Update,
                ProjectedBatchRow::Update {
                    iid: "0x20".into(),
                    replacement: input,
                },
                &control,
            )
            .unwrap();
        let error = executor
            .execute_single_write_on_target(crate::QueryTarget::Proxy(&proxy), &batch, control, Ok)
            .await
            .unwrap_err();
        let crate::QueryTargetError::Commit(error) = error else {
            panic!("atomic proxy failure")
        };
        assert_eq!(error.diagnostic().code().as_str(), "commit_outcome_unknown");
        let source = std::error::Error::source(error.as_ref()).unwrap();
        let diagnostic = std::error::Error::source(source)
            .unwrap()
            .downcast_ref::<SdkExecutionDiagnostic>()
            .unwrap();
        assert_eq!(
            diagnostic.code().as_str(),
            "projected_batch_update_identity_changed"
        );
        assert_eq!(transport.seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn single_proxy_write_refuses_foreign_player_origins_before_dispatch() {
        let model = TypeId::new(TypeKind::Relation, "wide-edge").unwrap();
        let (installed, proxy, transport) = single_proxy_fixture(model.clone(), 1, 1);
        let input = proxy_single_input(&installed, &model, 1);
        let foreign = ProjectedReference::try_new_for_database(
            &installed,
            TypeId::new(TypeKind::Entity, "wide-item").unwrap(),
            Some("0x10".into()),
            vec![],
            DatabaseExecutionIdentity::isolated("another-proxy"),
        )
        .unwrap();
        let input = ProjectedCreate::try_new(
            &installed,
            model.clone(),
            input
                .fields()
                .iter()
                .map(|(field, values)| (field.clone(), values.clone()))
                .collect(),
            vec![(RoleId::new("wide-edge", "member").unwrap(), vec![foreign])],
        )
        .unwrap();
        let control = ProjectedBatchInvocationControl::capture(
            Default::default(),
            AnswerCancellation::default(),
        );
        let executor = ProjectedCrudExecutor::new(&installed);
        let batch = executor
            .single_controlled_write_batch(
                &model,
                ProjectedBatchOperation::Insert,
                ProjectedBatchRow::Create(input),
                &control,
            )
            .unwrap();
        let error = executor
            .execute_single_write_on_target(crate::QueryTarget::Proxy(&proxy), &batch, control, Ok)
            .await
            .unwrap_err();
        assert_eq!(
            error
                .into_diagnostic(SdkProviderOperation::Write)
                .code()
                .as_str(),
            "reference_database_mismatch"
        );
        assert!(transport.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn canonical_single_cuts_keep_the_captured_control_and_leave_small_plans_inline() {
        let installed = wide_single_projection();
        let executor = ProjectedCrudExecutor::new(&installed);
        let model = TypeId::new(TypeKind::Entity, "wide-item").unwrap();
        let key = AttributeId::new("item-key").unwrap();
        let tag = AttributeId::new("item-tag").unwrap();
        let scalar = |attribute: &AttributeId, value: String| {
            ProjectedAttributeValue::try_new(
                &installed,
                TypeId::new(TypeKind::Attribute, attribute.label().as_str()).unwrap(),
                CanonicalValue::String(CanonicalString::new(value).unwrap()),
            )
            .unwrap()
        };
        for (count, bytes, cut) in [(1, 1, false), (300, 1, true), (5, 900_000, true)] {
            let input = ProjectedCreate::try_new(
                &installed,
                model.clone(),
                vec![
                    (
                        OwnsFactId::new(model.clone(), key.clone()).unwrap(),
                        vec![scalar(&key, "key".into())],
                    ),
                    (
                        OwnsFactId::new(model.clone(), tag.clone()).unwrap(),
                        (0..count)
                            .map(|index| scalar(&tag, format!("{}-{index}", "x".repeat(bytes))))
                            .collect(),
                    ),
                ],
                vec![],
            )
            .unwrap();
            let cancellation = AnswerCancellation::default();
            let control = ProjectedBatchInvocationControl::capture(
                QueryExecutionResourceLimits::default(),
                cancellation.clone(),
            );
            let deadline = control.deadline().instant();
            let batch = executor
                .single_controlled_write_batch(
                    &model,
                    ProjectedBatchOperation::Put,
                    ProjectedBatchRow::Create(input),
                    &control,
                )
                .unwrap();
            let prepared = executor
                .prepare_controlled_write(
                    &batch,
                    &DatabaseExecutionIdentity::isolated("single-wide"),
                    None,
                )
                .unwrap();
            assert_eq!(prepared.is_none(), cut, "count={count} bytes={bytes}");
            if count == 300 {
                let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
                limits.structural.bindings = 1024;
                limits.structural.boolean_terms = 512;
                let limits = Arc::new(limits);
                let raised = executor
                    .prepare_controlled_write(
                        &batch,
                        &DatabaseExecutionIdentity::isolated("single-wide"),
                        Some(&limits),
                    )
                    .unwrap()
                    .expect("raised query dimensions keep the full write in one plan");
                assert_eq!(raised.plan.local().limits(), *limits);
            }
            let carried = PreparedProjectedBatchInvocation::try_new(&installed, &batch, control)
                .unwrap()
                .into_control();
            assert_eq!(carried.deadline().instant(), deadline);
            cancellation.cancel();
            assert_eq!(
                carried.checkpoint().unwrap_err().code().as_str(),
                "provider_cancelled"
            );
        }
    }

    #[test]
    fn an_over_budget_keyless_single_put_keeps_the_limit_error_not_pieces() {
        let source = "format: typebridge.schema/v2\nattributes:\n  score: { value: integer }\nentities:\n  counter:\n    owns:\n      score: { card: 1 }\nrelations:\n  event:\n    relates:\n      member: { card: 1 }\n    owns:\n      score: { card: 1 }\nplays:\n  counter:\n    event: [member]\n";
        let declared = normalize_documents(
            &SchemaDocumentSet::parse([(DocumentId::new("keyless-budget.yaml").unwrap(), source)])
                .unwrap(),
        )
        .unwrap();
        let resolved = resolve(
            &declared,
            &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        )
        .unwrap();
        let installed = InstalledRuntimeProjection::try_new(
            project(
                &resolved,
                BindingTarget::Python,
                &ProjectionConfig::python(),
                &[ProjectionHandler::python_v2()],
                &[],
            )
            .unwrap(),
        )
        .unwrap();
        let model = TypeId::new(TypeKind::Relation, "event").unwrap();
        let input = ProjectedCreate::try_new(
            &installed,
            model.clone(),
            vec![(
                OwnsFactId::new(model.clone(), AttributeId::new("score").unwrap()).unwrap(),
                vec![
                    ProjectedAttributeValue::try_new(
                        &installed,
                        TypeId::new(TypeKind::Attribute, "score").unwrap(),
                        CanonicalValue::Long(11),
                    )
                    .unwrap(),
                ],
            )],
            vec![(
                RoleId::new("event", "member").unwrap(),
                vec![
                    ProjectedReference::try_new(
                        &installed,
                        TypeId::new(TypeKind::Entity, "counter").unwrap(),
                        Some("0x01".into()),
                        vec![],
                    )
                    .unwrap(),
                ],
            )],
        )
        .unwrap();
        // The relation and its player need two bindings; allow one.
        let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
        limits.structural.bindings = 1;
        limits.structural.selected_slots = 1;
        let limits = Arc::new(limits);
        let control = || {
            ProjectedBatchInvocationControl::capture(
                QueryExecutionResourceLimits::default(),
                AnswerCancellation::default(),
            )
        };
        let executor = ProjectedCrudExecutor::new(&installed);
        let identity = DatabaseExecutionIdentity::isolated("keyless-budget");
        let batch = |operation| {
            executor
                .single_controlled_write_batch(
                    &model,
                    operation,
                    ProjectedBatchRow::Create(input.clone()),
                    &control(),
                )
                .unwrap()
        };
        // An insert falls back to dependency pieces; a keyless put cannot.
        assert!(
            executor
                .prepare_controlled_write(
                    &batch(ProjectedBatchOperation::Insert),
                    &identity,
                    Some(&limits)
                )
                .unwrap()
                .is_none()
        );
        let Err(error) = executor.prepare_controlled_write(
            &batch(ProjectedBatchOperation::Put),
            &identity,
            Some(&limits),
        ) else {
            panic!("an over-budget keyless put must be refused");
        };
        assert_eq!(error.code().as_str(), "query_plan_binding_limit");
        assert_eq!(error.category(), ErrorCategory::ResourceLimit);
    }

    #[test]
    fn controlled_single_entity_and_relation_writes_pin_the_uncontrolled_plan_bytes() {
        let source = "format: typebridge.schema/v2\nattributes:\n  score: { value: integer }\nentities:\n  counter:\n    owns:\n      score: { card: 1 }\nrelations:\n  event:\n    relates:\n      member: { card: 1 }\n    owns:\n      score: { card: 1 }\nplays:\n  counter:\n    event: [member]\n";
        let declared = normalize_documents(
            &SchemaDocumentSet::parse([(DocumentId::new("single-update.yaml").unwrap(), source)])
                .unwrap(),
        )
        .unwrap();
        let profile = SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
        let resolved = resolve(&declared, &profile).unwrap();
        let projection = project(
            &resolved,
            BindingTarget::Python,
            &ProjectionConfig::python(),
            &[ProjectionHandler::python_v2()],
            &[],
        )
        .unwrap();
        let installed = InstalledRuntimeProjection::try_new(projection).unwrap();
        let executor = ProjectedCrudExecutor::new(&installed);
        for (kind, label) in [(TypeKind::Entity, "counter"), (TypeKind::Relation, "event")] {
            let model = TypeId::new(kind, label).unwrap();
            let field = OwnsFactId::new(model.clone(), AttributeId::new("score").unwrap()).unwrap();
            let value = ProjectedAttributeValue::try_new(
                &installed,
                TypeId::new(TypeKind::Attribute, "score").unwrap(),
                CanonicalValue::Long(11),
            )
            .unwrap();
            let input = ProjectedCreate::try_new(
                &installed,
                model.clone(),
                vec![(field, vec![value])],
                if kind == TypeKind::Relation {
                    vec![(
                        RoleId::new("event", "member").unwrap(),
                        vec![
                            ProjectedReference::try_new(
                                &installed,
                                TypeId::new(TypeKind::Entity, "counter").unwrap(),
                                Some("0x01".into()),
                                vec![],
                            )
                            .unwrap(),
                        ],
                    )]
                } else {
                    vec![]
                },
            )
            .unwrap();
            let control = ProjectedBatchInvocationControl::capture(
                QueryExecutionResourceLimits::default(),
                AnswerCancellation::default(),
            );
            let batch = executor
                .single_controlled_batch(
                    &model,
                    ProjectedBatchOperation::Update,
                    ProjectedBatchRow::Update {
                        iid: "0x10".into(),
                        replacement: input.clone(),
                    },
                    &control,
                )
                .unwrap();
            let actual = executor
                .prepare_controlled_write(
                    &batch,
                    &DatabaseExecutionIdentity::isolated("single-update"),
                    None,
                )
                .unwrap()
                .expect("ordinary input stays one plan");
            let write = executor.lower_plan_write(&input).unwrap();
            let authority = installed.plan_authority().unwrap();
            let expected = update(
                &authority,
                ValueTransport::Given,
                ThingUpdate {
                    type_id: &model,
                    selection: UpdateSelection::Iid("0x10"),
                    keys: &write.keys,
                    cleared_fields: &write.cleared_fields,
                    fields: &write.fields,
                    cleared_roles: &write.cleared_roles,
                    players: &match &actual.model {
                        WriteModel::Entity(_) => vec![],
                        WriteModel::Relation(prepared) => plan_references(prepared).unwrap(),
                    },
                    document_roles: match &actual.model {
                        WriteModel::Entity(_) => vec![],
                        WriteModel::Relation(prepared) => {
                            executor.document_roles(prepared).unwrap()
                        }
                    },
                },
            )
            .unwrap();
            let iid_filter = crate::ProjectedManagerFilter::try_new(&installed, model.clone())
                .unwrap()
                .try_and_iids(
                    &installed,
                    &[type_bridge_contract::id::Iid::new("0x10").unwrap()],
                )
                .unwrap();
            let filtered = executor
                .prepare_filtered_update(
                    &iid_filter,
                    executor
                        .prepare_write_model(
                            &model,
                            &input,
                            &DatabaseExecutionIdentity::isolated("single-update"),
                        )
                        .unwrap(),
                    &authority,
                )
                .unwrap();
            assert_eq!(
                filtered.plan.local().canonical_bytes().unwrap(),
                actual.plan.local().canonical_bytes().unwrap()
            );
            let bytes = actual.plan.local().canonical_bytes().unwrap();
            assert_eq!(bytes, expected.local().canonical_bytes().unwrap());
            assert_eq!(
                format!("{:x}", Sha256::digest(&bytes)),
                if kind == TypeKind::Entity {
                    "2a37300e6b848335825eb98ae80a38d7d2c3ae536335ede95e4d95e83d2b8ab3"
                } else {
                    "02af9a5869968f713d26d1af2b98d8ceee7c3d70e551163c64d68b2001f92f84"
                },
            );
            let insert_batch = executor
                .single_controlled_write_batch(
                    &model,
                    ProjectedBatchOperation::Insert,
                    ProjectedBatchRow::Create(input),
                    &control,
                )
                .unwrap();
            assert_eq!(insert_batch.resource_measure().statements(), 1);
            let inserted = executor
                .prepare_controlled_write(
                    &insert_batch,
                    &DatabaseExecutionIdentity::isolated("single-insert"),
                    None,
                )
                .unwrap()
                .expect("ordinary input stays one plan");
            let expected_insert = match &inserted.model {
                WriteModel::Entity(prepared) => entity_insert(
                    &authority,
                    ValueTransport::Given,
                    &model,
                    &prepared.plan_write.created,
                ),
                WriteModel::Relation(prepared) => relation_insert(
                    &authority,
                    ValueTransport::Given,
                    &model,
                    &prepared.plan_write.created,
                    &plan_references(prepared).unwrap(),
                    executor.document_roles(prepared).unwrap(),
                ),
            }
            .unwrap();
            assert_eq!(
                inserted.plan.local().canonical_bytes().unwrap(),
                expected_insert.local().canonical_bytes().unwrap()
            );
        }
    }
    #[cfg(feature = "typedb")]
    include!("projected_crud_key_proxy_live.rs");
    #[tokio::test]
    async fn required_wide_updates_and_puts_keep_proof_when_proxy_rows_are_unbound() {
        for kind in [TypeKind::Entity, TypeKind::Relation] {
            let model = TypeId::new(
                kind,
                if kind == TypeKind::Entity {
                    "wide-item"
                } else {
                    "wide-edge"
                },
            )
            .unwrap();
            for count in [254, 300, 1000] {
                for operation in [
                    ProjectedBatchOperation::Put,
                    ProjectedBatchOperation::Update,
                ] {
                    let installed = wide_single_projection_for_target_and_minimum(
                        false,
                        BindingTarget::Python,
                        1,
                    );
                    let mut limits = type_bridge_contract::limits::QueryLimits::PLAN;
                    limits.structural.selected_slots = 4;
                    let (installed, proxy, transport) = single_proxy_fixture_with_projection(
                        model.clone(),
                        1,
                        count,
                        limits,
                        installed,
                    );
                    let replacement = proxy_single_input(&installed, &model, count);
                    let row = if operation == ProjectedBatchOperation::Update {
                        ProjectedBatchRow::Update {
                            iid: "0x20".into(),
                            replacement,
                        }
                    } else {
                        ProjectedBatchRow::Create(replacement)
                    };
                    let batch =
                        ProjectedBatch::try_new(&installed, model.clone(), operation, vec![row])
                            .unwrap();
                    let result = ProjectedBatchExecutor::new(&installed)
                        .execute_on_target_mapped(
                            crate::QueryTarget::Proxy(&proxy),
                            &batch,
                            ProjectedBatchInvocationControl::capture(
                                Default::default(),
                                Default::default(),
                            ),
                            0usize,
                            |result| {
                                let ProjectedBatchResult::Things(things) = result else {
                                    panic!("things")
                                };
                                Ok(things.items()[0]
                                    .fields()
                                    .values()
                                    .map(Vec::len)
                                    .sum::<usize>())
                            },
                        )
                        .await
                        .unwrap_or_else(|error| {
                            panic!("{kind:?} {operation:?} {count}: {error:?}")
                        });
                    assert_eq!(result, count + 1);
                    assert_eq!(transport.seen.lock().unwrap().len(), 1);
                }
            }
        }
    }

    #[tokio::test]
    async fn execution_diagnostic_matrix_proxy_budgets() {
        let mut actual = Vec::new();
        use crate::{
            ProjectedManagerFilter, ProjectedManagerFilterExecutor,
            ProjectedManagerFilterInvocationControl, QueryTarget,
        };
        let model = TypeId::new(TypeKind::Entity, "wide-item").unwrap();
        for case in [
            "inline-insert",
            "inline-update",
            "batch-insert",
            "batch-update",
            "batch-delete",
            "returning-delete",
            "filter-update",
            "filter-delete",
            "typed-all",
            "keyword-all",
        ] {
            for (label, limits) in [
                (
                    "statement",
                    crate::QueryExecutionResourceLimits {
                        statements: Some(0),
                        ..Default::default()
                    },
                ),
                (
                    "request-byte",
                    crate::QueryExecutionResourceLimits {
                        bytes: 1,
                        ..Default::default()
                    },
                ),
                (
                    "reply-byte",
                    crate::QueryExecutionResourceLimits {
                        bytes: 8_192,
                        ..Default::default()
                    },
                ),
                (
                    "reply-item",
                    crate::QueryExecutionResourceLimits {
                        items: 1,
                        ..Default::default()
                    },
                ),
            ] {
                let roots = if label == "reply-item" { 2 } else { 1 };
                let tags = if label == "reply-byte" { 300 } else { 1 };
                let (installed, proxy, transport) =
                    single_proxy_fixture(model.clone(), roots, tags);
                transport
                    .allow_either_mutation_width
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                let target = QueryTarget::Proxy(&proxy);
                let replacement = || proxy_single_input(&installed, &model, 1);
                let (operation, row) = match case {
                    "inline-update" | "batch-update" => (
                        ProjectedBatchOperation::Update,
                        ProjectedBatchRow::Update {
                            iid: "0x20".into(),
                            replacement: replacement(),
                        },
                    ),
                    "batch-delete" | "returning-delete" => (
                        ProjectedBatchOperation::Delete,
                        ProjectedBatchRow::Delete { iid: "0x20".into() },
                    ),
                    _ => (
                        ProjectedBatchOperation::Insert,
                        ProjectedBatchRow::Create(replacement()),
                    ),
                };
                let crud = ProjectedCrudExecutor::new(&installed);
                let control =
                    || ProjectedBatchInvocationControl::capture(limits, Default::default());
                let batch = if case.starts_with("inline") {
                    crud.single_controlled_write_batch(
                        &model,
                        operation,
                        row,
                        &ProjectedBatchInvocationControl::capture(
                            Default::default(),
                            Default::default(),
                        ),
                    )
                    .unwrap()
                } else {
                    ProjectedBatch::try_new(&installed, model.clone(), operation, vec![row])
                        .unwrap()
                };
                let executor = if case == "returning-delete" {
                    ProjectedBatchExecutor::new(&installed).returning_deleted()
                } else {
                    ProjectedBatchExecutor::new(&installed)
                };
                let manager = ProjectedManagerFilterExecutor::new(&installed);
                let filter = ProjectedManagerFilter::try_new(&installed, model.clone()).unwrap();
                let filter_control =
                    || ProjectedManagerFilterInvocationControl::capture(limits, Default::default());
                let result = match case {
                    "inline-insert" | "inline-update" => crud
                        .execute_single_write_on_target(target, &batch, control(), Ok)
                        .await
                        .map(|_| ()),
                    "filter-update" => manager
                        .update_on_target(target, &filter, replacement(), filter_control())
                        .await
                        .map(|_| ()),
                    "filter-delete" => {
                        manager
                            .delete_on_target(target, &filter, filter_control())
                            .await
                    }
                    "typed-all" => manager
                        .all_on_target(target, &filter, filter_control())
                        .await
                        .map(|_| ()),
                    "keyword-all" => manager
                        .compatibility_all_on_target(target, &model, &[], filter_control())
                        .await
                        .map(|_| ()),
                    _ => {
                        executor
                            .execute_on_target_mapped(target, &batch, control(), (), |_| Ok(()))
                            .await
                    }
                };
                let error = result
                    .err()
                    .map(|error| error.into_diagnostic(SdkProviderOperation::Write));
                let row = format!(
                    "matrix proxy {case} {label}: {} exchanges={} writes={}",
                    error.as_ref().map_or("ok", |error| error.code().as_str()),
                    transport.seen.lock().unwrap().len(),
                    transport
                        .dispatched_writes
                        .load(std::sync::atomic::Ordering::Relaxed),
                );
                println!("{row}");
                actual.push(row);
            }
        }
        // Recorded from execution at db17b0bc. Changing a row changes the recorded
        // execution contract and requires review. To regenerate, port this test and
        // its recording fixture into a clean db17b0bc checkout, then run there from
        // type-bridge-core (capture stdout even if comparing with an older snapshot):
        // cargo test -p type-bridge-orm --lib execution_diagnostic_matrix_proxy_budgets -- --nocapture | grep '^matrix proxy '
        // Use only baseline output. These native rows reflect fixture answers:
        // owned inline insert/update and filter-update reply-item: migration_assertion_result_value_malformed;
        // inline-delete reply-byte: projected_crud_batch_result_invalid;
        // batch-delete reply-byte: projected_batch_ordinal_invalid.
        assert_eq!(
            actual.join("\n") + "\n",
            include_str!("../tests/support/execution_diagnostic_proxy_budgets.txt")
        );
    }
}
