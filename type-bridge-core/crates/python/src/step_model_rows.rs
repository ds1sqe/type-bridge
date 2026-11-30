//! Hydrate single-model reads from the shared positional step-row format.
use super::*;

/// Retain the same installed model classes for compilation and result hydration.
#[derive(Clone)]
pub(crate) struct StepProjection(Arc<InstalledPackage>);

impl StepProjection {
    pub(crate) fn from_schema(schema: &Bound<'_, PyAny>) -> PyResult<Self> {
        if let Ok(projection) = schema.cast::<PyRuntimeProjection>() {
            return Ok(Self(Arc::clone(&projection.borrow().package)));
        }
        let registry = schema
            .cast::<pydantic_models::ModelRegistry>()
            .map_err(|_| {
                py_type_error(
                    "a step program requires a plan authority or an installed model registry",
                )
            })?;
        Ok(Self(Arc::clone(&registry.borrow().codec.package)))
    }

    pub(crate) fn registry(&self) -> PyResult<Arc<DescriptorRegistry>> {
        self.0
            .projection
            .shared_match_registry()
            .map_err(py_orm_error)
    }

    pub(crate) fn read_models(
        &self,
        py: Python<'_>,
        program: &type_bridge_orm::step_program::StepProgram,
        outcome: &type_bridge_orm::step_program::StepOutcome,
        origin: type_bridge_orm::ProjectedQueryOrigin,
    ) -> PyResult<Vec<Py<PyAny>>> {
        use type_bridge_orm::step_rows::{RowModels, step_rows};
        let registry = self.registry()?;
        let models = RowModels {
            installed: &self.0.projection,
            registry: &registry,
            origin,
        };
        let result = step_rows(program, outcome, Some(models)).map_err(py_sdk_diagnostic)?;
        let rows = result["rows"].as_array().ok_or_else(step_cell_shape)?;
        rows.iter()
            .map(|row| {
                let [cell] = row.as_array().ok_or_else(step_cell_shape)?.as_slice() else {
                    return Err(step_cell_shape());
                };
                self.0.hydrate_step_model(py, cell, None)
            })
            .collect()
    }
}

fn step_cell_shape() -> PyErr {
    py_sdk_diagnostic(SdkExecutionDiagnostic::internal_failure())
}

impl InstalledPackage {
    /// A top-level model carries a concrete label, IID and deletion flag. A
    /// player carries a label and IID and its form comes from the role read.
    fn hydrate_step_model(
        &self,
        py: Python<'_>,
        cell: &serde_json::Value,
        players: Option<&BTreeSet<ProjectedModelUse>>,
    ) -> PyResult<Py<PyAny>> {
        let mut items = cell.as_array().ok_or_else(step_cell_shape)?.iter();
        let label = items
            .next()
            .and_then(serde_json::Value::as_str)
            .ok_or_else(step_cell_shape)?;
        let id = self.types_by_label.get(label).ok_or_else(step_cell_shape)?;
        let iid = items
            .next()
            .and_then(serde_json::Value::as_str)
            .ok_or_else(step_cell_shape)?;
        let form = if let Some(players) = players {
            players
                .iter()
                .find(|p| p.id() == id)
                .ok_or_else(step_cell_shape)?
                .form()
        } else {
            if items.next().and_then(serde_json::Value::as_bool) != Some(false) {
                return Err(step_cell_shape());
            }
            ProjectedModelForm::Complete
        };
        let model = self
            .projection
            .projection()
            .models()
            .get(id)
            .ok_or_else(step_cell_shape)?;
        let values = PyDict::new(py);
        for field in model.complete_read().fields() {
            if form == ProjectedModelForm::Reference
                && !model.reference_read().key_fields().contains(field.token())
            {
                continue;
            }
            let token = &model.query_tokens().fields()[field.token()];
            let attribute = self.type_by_label(
                field.token().attribute().label().as_str(),
                TypeKind::Attribute,
            )?;
            let class = self.class(attribute, ProjectedModelForm::Complete)?;
            let domain = self.projection.projection().models()[attribute]
                .declaration()
                .value_type()
                .ok_or_else(step_cell_shape)?;
            let cell = items.next().ok_or_else(step_cell_shape)?;
            let value = step_member(py, cell, field.multiplicity(), |scalar| {
                let scalar = match domain {
                    ValueTypeTag::Long => scalar
                        .as_str()
                        .and_then(|s| s.parse::<i64>().ok())
                        .ok_or_else(step_cell_shape)?
                        .into_pyobject(py)?
                        .into_any()
                        .unbind(),
                    ValueTypeTag::Double if scalar.as_str() == Some("-0") => {
                        (-0.0_f64).into_pyobject(py)?.into_any().unbind()
                    }
                    ValueTypeTag::Decimal => py
                        .import("decimal")?
                        .getattr("Decimal")?
                        .call1((scalar.as_str().ok_or_else(step_cell_shape)?,))?
                        .unbind(),
                    _ => pythonize(py, scalar)?.unbind(),
                };
                materialize_attribute(py, self, class, scalar)
            })?;
            values.set_item(token.target_name().as_str(), value)?;
        }
        if players.is_none() {
            for (role, read) in model.complete_read().roles() {
                let cell = items.next().ok_or_else(step_cell_shape)?;
                let value = step_member(py, cell, read.multiplicity(), |player| {
                    self.hydrate_step_model(py, player, Some(read.players()))
                })?;
                values.set_item(
                    model.query_tokens().roles()[role].target_name().as_str(),
                    value,
                )?;
            }
        }
        if items.next().is_some() {
            return Err(step_cell_shape());
        }
        match form {
            ProjectedModelForm::Complete => allocate_projected_complete(py, self, id, &values, iid),
            ProjectedModelForm::Reference => {
                allocate_projected_reference(py, self, id, &values, iid)
            }
        }
    }
}

fn step_member(
    py: Python<'_>,
    cell: &serde_json::Value,
    multiplicity: ProjectedMultiplicity,
    decode: impl Fn(&serde_json::Value) -> PyResult<Py<PyAny>>,
) -> PyResult<Py<PyAny>> {
    if multiplicity.container() == ProjectedContainer::Sequence {
        let items = cell
            .as_array()
            .ok_or_else(step_cell_shape)?
            .iter()
            .map(decode)
            .collect::<PyResult<Vec<_>>>()?;
        return Ok(PyTuple::new(py, items)?.into_any().unbind());
    }
    if cell.is_null() {
        Ok(py.None())
    } else {
        decode(cell)
    }
}
