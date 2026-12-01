//! Nominal Python IID values backed by the shared validated identifier.

use std::hash::{Hash, Hasher};

use pyo3::prelude::*;

/// A validated provider Thing IID; plain strings are not IID values.
#[pyclass(name = "Iid", module = "type_bridge", frozen)]
#[derive(Clone)]
pub struct PyIid {
    pub(crate) inner: type_bridge_contract::id::Iid,
}

#[pymethods]
impl PyIid {
    #[new]
    fn new(value: String) -> PyResult<Self> {
        Ok(Self {
            inner: type_bridge_contract::id::Iid::new(value)
                .map_err(|error| crate::errors::contract_error(&error))?,
        })
    }

    fn __str__(&self) -> &str {
        self.inner.as_str()
    }

    fn __repr__(&self) -> String {
        format!("Iid({:?})", self.inner.as_str())
    }

    #[getter]
    fn _attribute_type<'py>(slf: &Bound<'py, Self>) -> Bound<'py, pyo3::types::PyType> {
        slf.get_type()
    }

    #[getter]
    fn _nullable_attribute_type<'py>(slf: &Bound<'py, Self>) -> Bound<'py, pyo3::types::PyType> {
        slf.get_type()
    }

    #[getter]
    fn value(slf: Py<Self>) -> Py<Self> {
        slf
    }

    fn __eq__(&self, other: &Self) -> bool {
        self.inner == other.inner
    }

    fn __ne__(&self, other: &Self) -> bool {
        self.inner != other.inner
    }

    fn desc(&self) -> PyResult<()> {
        Err(crate::errors::table_error(
            type_bridge_contract::error_code::ErrorCode::QUERY_PLAN_STEP_VALUE_UNBOUND,
        ))
    }

    fn __copy__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    fn __deepcopy__(slf: Py<Self>, _memo: &Bound<'_, PyAny>) -> Py<Self> {
        slf
    }

    fn __hash__(&self) -> u64 {
        let mut state = std::collections::hash_map::DefaultHasher::new();
        self.inner.hash(&mut state);
        state.finish()
    }
}
