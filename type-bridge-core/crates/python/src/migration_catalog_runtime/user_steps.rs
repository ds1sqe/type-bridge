//! Python callback marshalling; transaction and migration semantics stay in Rust.
use pyo3::prelude::*;
use std::collections::BTreeMap;
use std::sync::Arc;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::migration::MigrationStepId;
use type_bridge_orm::ProviderRuntimeOwner;
use type_bridge_schema_migration_typedb::MigrationUserSteps;

type Callback = Arc<Py<PyAny>>;

#[derive(Clone, Default)]
pub(super) struct UserSteps {
    callbacks: BTreeMap<MigrationStepId, (Callback, Option<Callback>)>,
    registry: Option<Arc<Py<PyAny>>>,
}
impl UserSteps {
    pub(super) fn new(registry: Option<Py<PyAny>>) -> Self {
        Self {
            callbacks: BTreeMap::new(),
            registry: registry.map(Arc::new),
        }
    }

    pub(super) fn register(
        &mut self,
        py: Python<'_>,
        id: &str,
        forward: Py<PyAny>,
        reverse: Option<Py<PyAny>>,
    ) -> PyResult<()> {
        let id = MigrationStepId::new(id).map_err(super::py_catalog_diagnostic)?;
        if self.callbacks.contains_key(&id) {
            return Err(super::py_catalog_code(
                ErrorCode::MIGRATION_USER_STEP_DUPLICATE,
                String::new(),
            ));
        }
        if !forward.bind(py).is_callable()
            || reverse
                .as_ref()
                .is_some_and(|value| !value.bind(py).is_callable())
        {
            return Err(pyo3::exceptions::PyTypeError::new_err(
                "migration callbacks must be callable",
            ));
        }
        self.callbacks
            .insert(id, (Arc::new(forward), reverse.map(Arc::new)));
        Ok(())
    }

    pub(super) fn bind(&self, runtime: &Arc<ProviderRuntimeOwner>) -> PyResult<MigrationUserSteps> {
        if self.callbacks.is_empty() {
            return Ok(Default::default());
        }
        let bind = |callback: &Arc<Py<PyAny>>| {
            let callback = Arc::clone(callback);
            let runtime = Arc::clone(runtime);
            let registry = self.registry.clone();
            move |tx| {
                let registry = registry.clone();
                let callback = Arc::clone(&callback);
                let runtime = Arc::clone(&runtime);
                async move {
                    tokio::task::spawn_blocking(move || {
                        Python::attach(|py| -> PyResult<()> {
                            let native = crate::orm_runtime::PyTransactionContext::from_borrowed(
                                tx, runtime,
                            );
                            let wrapper = py
                                .import("type_bridge.migration")?
                                .getattr("MigrationTransaction")?
                                .call1((native, registry.as_deref()))?;
                            let result = callback.bind(py).call1((wrapper,))?;
                            if !result.is_none() {
                                return Err(pyo3::exceptions::PyTypeError::new_err(
                                    "synchronous migration callbacks must return None",
                                ));
                            }
                            Ok(())
                        })
                    })
                    .await
                    .map_err(failed)?
                    .map_err(failed)
                }
            }
        };
        let mut result = MigrationUserSteps::default();
        for (id, (forward, reverse)) in &self.callbacks {
            match reverse {
                Some(reverse) => {
                    result.register_with_reverse(id.clone(), bind(forward), bind(reverse))
                }
                None => result.register(id.clone(), bind(forward)),
            }
            .map_err(super::py_catalog_diagnostic)?;
        }
        Ok(result)
    }
}
fn failed(error: impl std::fmt::Display) -> type_bridge_contract::diagnostic::Diagnostic {
    let cause = error.to_string();
    use type_bridge_contract::diagnostic::*;
    Diagnostic::new(
        ErrorCode::MIGRATION_USER_STEP_FAILED,
        format!("Python migration callback failed; its transaction will be rolled back: {cause}"),
    )
    .with_detail("cause", cause)
}
