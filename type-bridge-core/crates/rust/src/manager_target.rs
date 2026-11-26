//! Connection-selected execution context shared by generated CRUD managers.

use type_bridge_orm::{InstalledRuntimeProjection, QueryTarget};

use crate::__codegen::CompleteModel;
use crate::error::{Error, ModelValidationPhase};
use crate::hooks::{CrudOperation, ModelKind};
use crate::{Result, WriteResult};

#[derive(Clone, Copy)]
pub(crate) struct ManagerTarget<'target> {
    pub(crate) installed: &'target InstalledRuntimeProjection,
    pub(crate) target: QueryTarget<'target>,
}

impl ManagerTarget<'_> {
    pub(crate) async fn write<M: CompleteModel>(
        self,
        create: type_bridge_orm::ProjectedCreate,
        operation: CrudOperation,
        iid: Option<&str>,
        kind: ModelKind,
    ) -> Result<WriteResult<M>> {
        if let QueryTarget::Database(database) = self.target {
            if kind == ModelKind::Relation {
                type_bridge_orm::ProjectedCrudExecutor::new(self.installed)
                    .preflight_relation_create_for_database_with_compatibility(database, &create)
                    .map_err(|error| Error::from_projected_crud(error, kind, Some(operation)))?;
            }
            let tx = database
                .transaction_context(type_bridge_orm::session::backend::TxType::Write)
                .await
                .map_err(Error::from_orm)?;
            let value = match crate::projected_batch::execute_transaction_single(
                &tx,
                self.installed,
                create,
                operation,
                iid,
                kind,
            )
            .await
            {
                Ok(value) => value,
                Err(error) => {
                    let _ = tx.rollback().await;
                    return Err(error);
                }
            };
            tx.commit_classified()
                .await
                .map_err(|error| Error::from_orm(error.into_orm_error()))?;
            return Ok(value);
        }
        crate::projected_batch::execute_target_single(
            self.target,
            self.installed,
            create,
            operation,
            iid,
        )
        .await
    }
}

impl ManagerTarget<'_> {
    /// Explain [`Self::write`] with its relation preflight, without opening a transaction.
    pub(crate) fn explain_write(
        self,
        create: type_bridge_orm::ProjectedCreate,
        operation: CrudOperation,
        iid: Option<&str>,
        kind: ModelKind,
    ) -> Result<crate::plan::ExecutionProgramExplanation> {
        if let QueryTarget::Database(database) = self.target
            && kind == ModelKind::Relation
        {
            type_bridge_orm::ProjectedCrudExecutor::new(self.installed)
                .preflight_relation_create_for_database_with_compatibility(database, &create)
                .map_err(|error| Error::from_projected_crud(error, kind, Some(operation)))?;
        }
        crate::projected_batch::explain_target_single(
            self.target,
            self.installed,
            create,
            operation,
            iid,
        )
    }

    /// Count the exact `model` through the shared manager read.
    pub(crate) async fn count(self, model: &type_bridge_contract::id::TypeId) -> Result<u64> {
        type_bridge_orm::ProjectedManagerFilterExecutor::new(self.installed)
            .compatibility_count_on_target(
                self.target,
                model,
                &[],
                crate::projected_filter::manager_read_control(self.target),
            )
            .await
            .map_err(crate::remote::target_error)
    }

    /// Read every exact `model` through the shared manager read.
    pub(crate) async fn all<M: CompleteModel>(
        self,
        model: &type_bridge_contract::id::TypeId,
    ) -> Result<Vec<M>> {
        type_bridge_orm::ProjectedManagerFilterExecutor::new(self.installed)
            .compatibility_all_on_target(
                self.target,
                model,
                &[],
                crate::projected_filter::manager_read_control(self.target),
            )
            .await
            .map_err(crate::remote::target_error)?
            .into_iter()
            .map(|thing| crate::projected_codec::materialize_projected(thing, self.installed))
            .collect()
    }

    /// Explain one keyword-free manager read over `model` in `mode`.
    pub(crate) fn explain_read(
        self,
        model: &type_bridge_contract::id::TypeId,
        mode: type_bridge_orm::MatchMode,
        terminal: type_bridge_orm::ProjectedManagerReadTerminal,
    ) -> Result<crate::plan::ExecutionProgramExplanation> {
        type_bridge_orm::ProjectedManagerFilterExecutor::new(self.installed)
            .explain_compatibility_on_target(
                self.target,
                model,
                &[],
                mode,
                terminal,
                crate::projected_filter::manager_read_control(self.target),
            )
            .map_err(crate::remote::target_error)
    }
}

/// The terminals of one generated manager, explained instead of executed:
/// `manager.explain().insert(input)?`.
///
/// Each method takes its terminal's arguments and returns the ordered program
/// that terminal would send on the manager's target. It performs no provider
/// I/O and runs no lifecycle hook.
pub struct ManagerExplain<'m, Manager>(pub(crate) &'m Manager);

/// The terminals of one generated filter, explained instead of executed:
/// `filter.explain().delete()?`. Same contract as [`ManagerExplain`].
pub struct FilterExplain<'f, Filter>(pub(crate) &'f Filter);

pub(crate) fn schema_not_bound() -> Error {
    Error::model_validation(
        ModelValidationPhase::Input,
        "schema_not_bound",
        vec![],
        "database is not schema-bound",
        None,
    )
}

/// One explain view per exact manager kind; expanded in the manager's own
/// module so it reads the same `manager_target()` as the executing methods.
macro_rules! exact_manager_explain {
    ($manager:ident, $model:ident, $resolve:path, $kind:expr) => {
        impl<'db, S, M> $manager<'db, S, M>
        where
            S: Schema,
            M: $model<Schema = S> + CompleteModel,
        {
            /// Explain this manager's terminals: `manager.explain().insert(input)?`.
            #[must_use]
            pub fn explain(&self) -> $crate::manager_target::ManagerExplain<'_, Self> {
                $crate::manager_target::ManagerExplain(self)
            }

            fn explain_context(
                &self,
            ) -> Result<(
                $crate::manager_target::ManagerTarget<'db>,
                type_bridge_contract::id::TypeId,
            )> {
                let context = self.manager_target()?;
                let (id, _) = $resolve(
                    M::TYPE_ID_JSON,
                    context.installed,
                    ModelValidationPhase::Input,
                    true,
                )?;
                Ok((context, id))
            }

            fn explain_write(
                &self,
                input: M::Create,
                operation: CrudOperation,
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                let (context, id) = self.explain_context()?;
                let create = project_create(input, &id, context.installed)?;
                create.validate_native_write().map_err(|error| {
                    Error::from_sdk_execution(error, ModelValidationPhase::Input)
                })?;
                context.explain_write(create, operation, None, $kind)
            }

            fn explain_batch(
                &self,
                operation: ProjectedBatchOperation,
                rows: impl FnOnce(
                    &type_bridge_orm::InstalledRuntimeProjection,
                    &type_bridge_contract::id::TypeId,
                ) -> Result<Vec<ProjectedBatchRow>>,
                deleted: bool,
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                let (context, id) = self.explain_context()?;
                let rows = rows(context.installed, &id)?;
                let batch = prepare_batch(context.installed, id, operation, rows)?;
                $crate::projected_batch::explain_owned_batch(
                    context.target,
                    context.installed,
                    &batch,
                    deleted,
                )
            }
        }

        impl<S, M> $crate::manager_target::ManagerExplain<'_, $manager<'_, S, M>>
        where
            S: Schema,
            M: $model<Schema = S> + CompleteModel,
        {
            /// Explain `insert`.
            pub fn insert(
                &self,
                input: impl WriteInputFor<M::Create>,
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                self.0
                    .explain_write(input.into_write_input(), CrudOperation::Insert)
            }

            /// Explain `put`.
            pub fn put(
                &self,
                input: impl WriteInputFor<M::Create>,
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                self.0
                    .explain_write(input.into_write_input(), CrudOperation::Put)
            }

            /// Explain `insert_many`.
            pub fn insert_many(
                &self,
                inputs: Vec<impl WriteInputFor<M::Create>>,
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                self.write_many(inputs, false)
            }

            /// Explain `put_many`.
            pub fn put_many(
                &self,
                inputs: Vec<impl WriteInputFor<M::Create>>,
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                self.write_many(inputs, true)
            }

            fn write_many(
                &self,
                inputs: Vec<impl WriteInputFor<M::Create>>,
                put: bool,
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                validate_binding_row_count(inputs.len())?;
                let inputs: Vec<M::Create> = inputs
                    .into_iter()
                    .map(WriteInputFor::into_write_input)
                    .collect();
                self.0.explain_batch(
                    create_operation(put),
                    |installed, id| create_rows(installed, id, inputs),
                    false,
                )
            }

            /// Explain `update`.
            pub fn update(
                &self,
                iid: &crate::Iid,
                input: impl WriteInputFor<M::Create>,
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                self.0.filter()?.iid(iid)?.explain().update(input)
            }

            /// Explain `update_many`.
            pub fn update_many(
                &self,
                inputs: Vec<(crate::Iid, M::Create)>,
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                validate_binding_row_count(inputs.len())?;
                self.0.explain_batch(
                    ProjectedBatchOperation::Update,
                    |installed, id| crate::projected_batch::update_rows(installed, id, inputs),
                    false,
                )
            }

            /// Explain `delete`.
            pub fn delete(
                &self,
                iid: &crate::Iid,
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                self.0.filter()?.iid(iid)?.explain().delete()
            }

            /// Explain `delete_many`.
            pub fn delete_many(
                &self,
                iids: &[crate::Iid],
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                self.0.filter()?.iids(iids)?.explain().delete()
            }

            /// Explain `delete_returning`.
            pub fn delete_returning(
                &self,
                iid: &crate::Iid,
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                self.delete_many_returning(std::slice::from_ref(iid))
            }

            /// Explain `delete_many_returning`.
            pub fn delete_many_returning(
                &self,
                iids: &[crate::Iid],
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                validate_binding_row_count(iids.len())?;
                self.0.explain_batch(
                    ProjectedBatchOperation::Delete,
                    |_, _| delete_rows(iids),
                    true,
                )
            }

            /// Explain `get_by_iid`.
            pub fn get_by_iid(
                &self,
                iid: &crate::Iid,
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                self.0.filter()?.iid(iid)?.explain().first()
            }

            /// Explain `all`.
            pub fn all(&self) -> Result<$crate::plan::ExecutionProgramExplanation> {
                let (context, id) = self.0.explain_context()?;
                context.explain_read(
                    &id,
                    type_bridge_orm::MatchMode::Exact,
                    type_bridge_orm::ProjectedManagerReadTerminal::All,
                )
            }

            /// Explain `count`.
            pub fn count(&self) -> Result<$crate::plan::ExecutionProgramExplanation> {
                let (context, id) = self.0.explain_context()?;
                context.explain_read(
                    &id,
                    type_bridge_orm::MatchMode::Exact,
                    type_bridge_orm::ProjectedManagerReadTerminal::Count,
                )
            }
        }
    };
}
pub(crate) use exact_manager_explain;

/// The read-only subtype manager counterpart of [`exact_manager_explain`].
macro_rules! subtype_manager_explain {
    ($manager:ident, $model:ident, $resolve:path) => {
        impl<'db, S, M> $manager<'db, S, M>
        where
            S: Schema,
            M: SubtypeRootModel<Schema = S> + $model<Schema = S>,
        {
            /// Explain this manager's read terminals: `manager.explain().all()?`.
            #[must_use]
            pub fn explain(&self) -> $crate::manager_target::ManagerExplain<'_, Self> {
                $crate::manager_target::ManagerExplain(self)
            }

            fn explain_read(
                &self,
                terminal: type_bridge_orm::ProjectedManagerReadTerminal,
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                let context = self.context.ok_or_else(schema_not_bound)?;
                let (id, _) = $resolve(
                    M::TYPE_ID_JSON,
                    context.installed,
                    ModelValidationPhase::Input,
                    false,
                )?;
                context.explain_read(&id, type_bridge_orm::MatchMode::Subtypes, terminal)
            }
        }

        impl<S, M> $crate::manager_target::ManagerExplain<'_, $manager<'_, S, M>>
        where
            S: Schema,
            M: SubtypeRootModel<Schema = S> + $model<Schema = S>,
        {
            /// Explain `all`.
            pub fn all(&self) -> Result<$crate::plan::ExecutionProgramExplanation> {
                self.0
                    .explain_read(type_bridge_orm::ProjectedManagerReadTerminal::All)
            }

            /// Explain `count`.
            pub fn count(&self) -> Result<$crate::plan::ExecutionProgramExplanation> {
                self.0
                    .explain_read(type_bridge_orm::ProjectedManagerReadTerminal::Count)
            }

            /// Explain `get_by_iid`.
            pub fn get_by_iid(
                &self,
                iid: &crate::Iid,
            ) -> Result<$crate::plan::ExecutionProgramExplanation> {
                self.0.filter()?.iid(iid)?.explain().first()
            }
        }
    };
}
pub(crate) use subtype_manager_explain;
