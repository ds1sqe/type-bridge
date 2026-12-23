//! Decode the shared positional step-row format into the typed Python answer.
use super::*;
use type_bridge_contract::query_steps::{ResultColumn, StepResult};

/// A model has no scalar slot. A literal group key has a domain and
/// no wrapper class. Counts answer a Python `int`.
pub(crate) type StepSlot = Option<(String, Option<Py<PyType>>)>;

/// How many leading cells of a row are group keys, then one slot per cell.
pub(crate) type StepLayout = (usize, Vec<StepSlot>);

/// Retain the same installed model classes for compilation and result hydration.
#[derive(Clone)]
pub(crate) struct StepProjection(Arc<InstalledPackage>, Arc<Py<PyAny>>);

impl StepProjection {
    pub(crate) fn from_schema(schema: &Bound<'_, PyAny>) -> PyResult<Self> {
        let package = if let Ok(projection) = schema.cast::<PyRuntimeProjection>() {
            Arc::clone(&projection.borrow().package)
        } else {
            let registry = schema
                .cast::<pydantic_models::ModelRegistry>()
                .map_err(|_| {
                    py_type_error(
                        "a step program requires a plan authority or an installed model registry",
                    )
                })?;
            Arc::clone(&registry.borrow().codec.package)
        };
        Ok(Self(package, Arc::new(schema.clone().unbind())))
    }

    pub(crate) fn registry(&self) -> PyResult<Arc<DescriptorRegistry>> {
        self.0
            .projection
            .shared_match_registry()
            .map_err(py_orm_error)
    }

    pub(crate) fn result(
        &self,
        py: Python<'_>,
        program: &type_bridge_orm::step_program::StepProgram,
        outcome: &type_bridge_orm::step_program::StepOutcome,
        origin: type_bridge_orm::ProjectedQueryOrigin,
        limits: type_bridge_orm::QueryExecutionResourceLimits,
        layout: Option<&StepLayout>,
    ) -> PyResult<Py<PyAny>> {
        use type_bridge_orm::step_rows::{RowModels, step_rows_with_limits};
        let registry = self.registry()?;
        let proof = RowModels {
            installed: &self.0.projection,
            registry: &registry,
            origin,
        };
        let wire = step_rows_with_limits(program, outcome, Some(proof), limits.projected())
            .map_err(py_sdk_diagnostic)?;
        if matches!(program.result(), StepResult::Count | StepResult::Exists) {
            return Ok(pythonize(py, wire.get("value").ok_or_else(step_cell_shape)?)?.unbind());
        }
        let mut rows = wire["rows"]
            .as_array()
            .ok_or_else(step_cell_shape)?
            .iter()
            .map(|row| self.row(py, program.result(), row, layout));
        match program.result() {
            StepResult::Optional(_) => Ok(rows.next().transpose()?.unwrap_or_else(|| py.None())),
            StepResult::One(_) | StepResult::Values { groups: 0, .. } => {
                rows.next().ok_or_else(step_cell_shape)?
            }
            _ => Ok(PyList::new(py, rows.collect::<PyResult<Vec<_>>>()?)?
                .into_any()
                .unbind()),
        }
    }

    fn row(
        &self,
        py: Python<'_>,
        result: &StepResult,
        row: &serde_json::Value,
        layout: Option<&StepLayout>,
    ) -> PyResult<Py<PyAny>> {
        let cells = row.as_array().ok_or_else(step_cell_shape)?;
        let (groups, slots) = layout.map_or((0, &[None][..]), |(groups, slots)| (*groups, slots));
        if cells.len() != slots.len() {
            return Err(step_cell_shape());
        }
        let columns = match result {
            StepResult::Rows(cols) | StepResult::Optional(cols) | StepResult::One(cols) => {
                cols.as_slice()
            }
            _ => &[],
        };
        let mut values = Vec::with_capacity(cells.len());
        for (i, (cell, slot)) in cells.iter().zip(slots).enumerate() {
            let value = if cell.is_null() {
                py.None()
            } else if let Some((domain, _)) = slot
                && domain == "count"
            {
                let count: i64 = cell
                    .as_str()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(step_cell_shape)?;
                count.into_pyobject(py)?.into_any().unbind()
            } else if let Some((domain, class)) = slot {
                let value = self.0.step_scalar(py, cell, domain, class.as_ref())?;
                // Schema functions return domain classes with no class-level registry.
                if let Some(class) = class
                    && matches!(
                        domain.as_str(),
                        "date" | "datetime" | "datetime_tz" | "duration"
                    )
                    && !class.bind(py).hasattr("__tb_registry__")?
                {
                    value.bind(py).setattr("__tb_registry__", self.1.bind(py))?;
                }
                value
            } else if matches!(columns.get(i), Some(ResultColumn::Collect { .. })) {
                let members = cell
                    .as_array()
                    .ok_or_else(step_cell_shape)?
                    .iter()
                    .map(|c| self.0.hydrate_step_model(py, c, None))
                    .collect::<PyResult<Vec<_>>>()?;
                PyList::new(py, members)?.into_any().unbind()
            } else {
                self.0.hydrate_step_model(py, cell, None)?
            };
            values.push(value);
        }
        if layout.is_none() {
            return values.pop().ok_or_else(step_cell_shape);
        }
        // A grouped reduction answers (key, reductions). The core answers
        // values for value keys and rows for a model key; the layout says
        // how many keys either has.
        if groups > 0 {
            if groups >= values.len() {
                return Err(step_cell_shape());
            }
            let reduced = PyTuple::new(py, values.split_off(groups))?
                .into_any()
                .unbind();
            let key = if groups == 1 {
                values.pop().ok_or_else(step_cell_shape)?
            } else {
                PyTuple::new(py, values)?.into_any().unbind()
            };
            return Ok(PyTuple::new(py, [key, reduced])?.into_any().unbind());
        }
        Ok(PyTuple::new(py, values)?.into_any().unbind())
    }
}

fn step_cell_shape() -> PyErr {
    py_sdk_diagnostic(SdkExecutionDiagnostic::internal_failure())
}

impl InstalledPackage {
    fn step_scalar(
        &self,
        py: Python<'_>,
        cell: &serde_json::Value,
        domain: &str,
        class: Option<&Py<PyType>>,
    ) -> PyResult<Py<PyAny>> {
        if domain == "iid" {
            let text = cell.as_str().ok_or_else(step_cell_shape)?;
            let inner = Iid::new(text.to_owned()).map_err(|_| step_cell_shape())?;
            return Py::new(py, PyIid { inner }).map(Py::into_any);
        }
        // A floating reducer can promote an integer or decimal wire cell.
        let value = match (domain, cell.as_str()) {
            ("double", Some(s)) => s.parse().ok().map(AttributeValue::Double),
            ("datetime_tz", _) => AttributeValue::from_json(cell, "datetime-tz"),
            _ => AttributeValue::from_json(cell, domain),
        }
        .ok_or_else(step_cell_shape)?;
        let Some(class) = class else {
            return attribute_value_to_py(py, &value, self.named_zone_marker.as_ref());
        };
        let storage = attribute_storage_to_py(py, &value, self.named_zone_marker.as_ref())?;
        materialize_attribute(py, self, class, storage)
    }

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
        let mut deleted = false;
        let form = if let Some(players) = players {
            players
                .iter()
                .find(|p| p.id() == id)
                .ok_or_else(step_cell_shape)?
                .form()
        } else {
            deleted = items
                .next()
                .and_then(serde_json::Value::as_bool)
                .ok_or_else(step_cell_shape)?;
            ProjectedModelForm::Complete
        };
        let model = self
            .projection
            .projection()
            .models()
            .get(id)
            .ok_or_else(step_cell_shape)?;
        let values = PyDict::new(py);
        let mut fill_field = |field: &type_bridge_contract::schema::OwnsFactId| -> PyResult<()> {
            let token = &model.query_tokens().fields()[field];
            let attribute =
                self.type_by_label(field.attribute().label().as_str(), TypeKind::Attribute)?;
            let class = self.class(attribute, ProjectedModelForm::Complete)?;
            let domain = self.projection.projection().models()[attribute]
                .declaration()
                .value_type()
                .ok_or_else(step_cell_shape)?;
            let cell = items.next().ok_or_else(step_cell_shape)?;
            let value = step_member(py, cell, token.multiplicity(), |scalar| {
                self.step_scalar(py, scalar, &domain.as_str(), Some(class))
            })?;
            values.set_item(token.target_name().as_str(), value)
        };
        match form {
            ProjectedModelForm::Complete => {
                for field in model.complete_read().fields() {
                    fill_field(field.token())?;
                }
            }
            ProjectedModelForm::Reference => {
                for key in model.reference_read().key_fields() {
                    fill_field(key)?;
                }
            }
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
        let instance = match form {
            ProjectedModelForm::Complete => allocate_projected_complete(py, self, id, &values, iid),
            ProjectedModelForm::Reference => {
                allocate_projected_reference(py, self, id, &values, iid)
            }
        }?;
        if deleted {
            instance.bind(py).setattr("_deleted", true)?;
        }
        Ok(instance)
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
