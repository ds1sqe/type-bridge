//! Model registry and hydration layouts for the generated Pydantic model family.
use super::*;
use crate::step_runtime::{PyStepThing, PyStepValue};

type RecordRow = (Vec<(String, PyStepValue)>, Vec<(String, PyStepThing)>);

impl ModelRegistry {
    fn attribute_tag(
        &self,
        py: Python<'_>,
        model: &Py<PyType>,
    ) -> PyResult<type_bridge_contract::value::ValueTypeTag> {
        let package = &self.codec.package;
        let id = package.model_id_for_class(py, model)?;
        package
            .projection
            .projection()
            .models()
            .get(&id)
            .and_then(|model| model.declaration().value_type())
            .ok_or_else(|| py_type_error("expected an exact attribute class"))
    }
}

/// Kept separate from the manager registry: the latter requires callback-free
/// plain slots when publishing the result of a committed batch.
#[pyclass(name = "_ModelRegistry", frozen)]
pub(super) struct ModelRegistry {
    pub(super) codec: PyRuntimeProjection,
}

#[pymethods]
impl ModelRegistry {
    #[new]
    #[allow(clippy::too_many_arguments)]
    fn new(
        py: Python<'_>,
        projection: &str,
        semantic: &str,
        fingerprint: &str,
        models: Vec<(Py<PyType>, Option<Py<PyType>>)>,
        authority: &Bound<'_, PyBytes>,
        structs: Vec<Py<PyType>>,
        direct_fill: bool,
    ) -> PyResult<Self> {
        let package = install_projection_with_structs(
            py,
            projection,
            semantic,
            fingerprint,
            models,
            structs,
            Some(authority.as_bytes()),
            Some(direct_fill),
        )?;
        Ok(Self {
            codec: PyRuntimeProjection { package },
        })
    }

    fn validate_attribute_value(
        &self,
        py: Python<'_>,
        model: Py<PyType>,
        value: Bound<'_, PyAny>,
    ) -> PyResult<()> {
        self.codec.validate_attribute_value(py, model, value)
    }

    fn attribute_native_value(
        &self,
        py: Python<'_>,
        model: &Bound<'_, PyAny>,
        value: Bound<'_, PyAny>,
    ) -> PyResult<Py<PyAny>> {
        self.codec.attribute_native_value(py, model, value)
    }

    fn attribute_canonical_text(
        &self,
        py: Python<'_>,
        model: &Bound<'_, PyAny>,
        value: Bound<'_, PyAny>,
    ) -> PyResult<Option<String>> {
        self.codec.attribute_canonical_text(py, model, value)
    }

    /// Preserve the registry's zone marker and the instant's effective offset
    /// when a Python datetime becomes a step operand.
    fn zoned_literal_text(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<String> {
        canonical_python_datetime_tz(py, value, self.codec.package.named_zone_marker.as_ref())
            .map_err(|_| {
                crate::errors::contract_error(
                    &type_bridge_orm::plan_scalar::plan_scalar_host_type_error(),
                )
            })
    }

    fn field_literal(
        &self,
        owns_json: &str,
        domain: &str,
        value: &Bound<'_, PyAny>,
    ) -> PyResult<crate::step_runtime::PyStepValue> {
        crate::step_runtime::PyStepValue::field_literal(
            &self.codec.package.projection,
            owns_json,
            domain,
            value,
        )
    }

    /// Read one value of an attribute from the JSON `fetch` prints for it,
    /// through the core's value codec; answers the scalar the class stores.
    fn attribute_from_json(
        &self,
        py: Python<'_>,
        model: Py<PyType>,
        json: String,
    ) -> PyResult<Py<PyAny>> {
        let tag = self.attribute_tag(py, &model)?;
        let raw = serde_json::value::RawValue::from_string(json)
            .map_err(|_| py_value_error("attribute JSON is not one JSON value"))?;
        let value =
            type_bridge_schema_compat::parse_json_value(tag, &raw).map_err(py_diagnostic)?;
        if let Some(text) = canonical_temporal_text(&value) {
            return Ok(PyString::new(py, &text).into_any().unbind());
        }
        let scalar = match value {
            CanonicalValue::String(value) => AttributeValue::String(value.as_str().to_owned()),
            CanonicalValue::Long(value) => AttributeValue::Long(value),
            CanonicalValue::Double(value) => AttributeValue::Double(value.get()),
            CanonicalValue::Boolean(value) => AttributeValue::Boolean(value),
            CanonicalValue::Decimal(value) => AttributeValue::Decimal(value.as_str().to_owned()),
            CanonicalValue::Vector(value) => return python_vector(py, value.elements()),
            _ => unreachable!("temporal values answer their text above"),
        };
        attribute_value_to_py(py, &scalar, None)
    }

    /// Print one value of an attribute as the JSON `fetch` prints for it.
    fn attribute_to_json(
        &self,
        py: Python<'_>,
        model: Py<PyType>,
        value: Bound<'_, PyAny>,
    ) -> PyResult<String> {
        let (_, domain) = self.codec.attribute_domain(py, model.bind(py))?;
        let value = canonical_attribute_value_from_py(
            py,
            &value,
            domain,
            self.codec.package.named_zone_marker.as_ref(),
        )?;
        Ok(type_bridge_schema_compat::print_json_value(
            &canonical_struct_scalar(value)?,
        ))
    }

    fn validate_member_cardinality(
        &self,
        py: Python<'_>,
        model: Py<PyType>,
        name: &str,
        count: usize,
    ) -> PyResult<()> {
        self.codec
            .validate_member_cardinality(py, model, name, count)
    }

    fn validate_create(
        &self,
        py: Python<'_>,
        model: Py<PyType>,
        value: Bound<'_, PyAny>,
    ) -> PyResult<()> {
        require_loaded(&value)?;
        self.codec.validate_create(py, model, value)
    }

    fn player_step(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<PyStepThing> {
        let package = &self.codec.package;
        project_player(py, package, value, None, &[])?
            .step_player(&package.projection)
            .map(PyStepThing)
            .map_err(py_sdk_diagnostic)
    }

    fn record_fields(&self, py: Python<'_>, model: Py<PyType>, json: &str) -> PyResult<RecordRow> {
        let package = &self.codec.package;
        let id = package.model_id_for_class(py, &model)?;
        let row = ProjectedCreate::try_from_json(&package.projection, id, json)
            .and_then(|value| value.step_row(&package.projection))
            .map_err(py_sdk_diagnostic)?;
        let fields = row
            .fields
            .into_iter()
            .map(|(field, value)| Ok((canonical_id(&field)?, PyStepValue(value))))
            .collect::<PyResult<_>>()?;
        let players = row
            .players
            .into_iter()
            .map(|(role, player)| Ok((canonical_id(&role)?, PyStepThing(player))))
            .collect::<PyResult<_>>()?;
        Ok((fields, players))
    }

    fn record_json(&self, py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<String> {
        let package = &self.codec.package;
        let id = package.model_id_for_class(py, value.get_type().as_unbound())?;
        project_create_at(py, package, &id, value, &[])?
            .to_json(&package.projection)
            .map_err(py_sdk_diagnostic)
    }

    /// Validate authored instances once and bind their canonical ownership values
    /// to the declaring fields of the bulk statement.
    #[pyo3(signature = (model, instances, put, *, exact=false))]
    fn bulk_step(
        &self,
        py: Python<'_>,
        model: Py<PyType>,
        instances: &Bound<'_, PyList>,
        put: bool,
        exact: bool,
    ) -> PyResult<crate::step_runtime::PyStep> {
        use type_bridge_contract::query_steps::{insert_many, put_exact_many, put_many};
        let package = &self.codec.package;
        let id = package.model_id_for_class(py, &model)?;
        let mut rows = Vec::with_capacity(instances.len());
        for (index, instance) in instances.iter().enumerate() {
            require_loaded(&instance)?;
            let path = [SdkDiagnosticPathSegment::Index(projected_index(index))];
            let actual = instance.get_type();
            if !actual.is(model.bind(py)) {
                if actual.hasattr("__type_id__")?
                    && package.model_id_for_class(py, actual.as_unbound()).is_err()
                {
                    return Err(py_sdk_diagnostic(generated_token_package_mismatch_at(path)));
                }
                return Err(py_type_error(format!(
                    "list write row {index} must be exactly {}, got {}",
                    model.bind(py).name()?,
                    actual.name()?,
                )));
            }
            let create = project_create_at(py, package, &id, &instance, &path)?;
            rows.push(
                create
                    .step_row(&package.projection)
                    .map_err(py_sdk_diagnostic)?,
            );
        }
        let write = match (put, exact) {
            (false, _) => insert_many,
            (true, false) => put_many,
            (true, true) => put_exact_many,
        };
        Ok(crate::step_runtime::PyStep(write(id, rows)))
    }

    fn encode(&self, py: Python<'_>, kind: &str, value: Bound<'_, PyAny>) -> PyResult<Py<PyBytes>> {
        require_loaded(&value)?;
        let class = value.get_type().unbind();
        self.codec
            .encode_record_controlled(py, kind, class, value, None, None, None, None, None, None)
            .map(Bound::unbind)
    }

    fn decode(
        &self,
        py: Python<'_>,
        kind: &str,
        model: Py<PyType>,
        data: &Bound<'_, PyBytes>,
    ) -> PyResult<Py<PyAny>> {
        self.codec
            .decode_record_controlled(py, kind, model, data, None, None, None, None, None, None)
    }
}

/// Captured after Pydantic resolves forward references. The owning package
/// holds each registered class alive for the lifetime of its layout.
pub(super) struct FillRegistry {
    models: HashMap<usize, FillLayout>,
    pub(super) attribute_new: Py<PyAny>,
}

impl FillRegistry {
    pub(super) fn capture(
        py: Python<'_>,
        projection: &type_bridge_contract::projection::RuntimeProjection,
        models: &BTreeMap<TypeId, RegisteredModel>,
        direct: bool,
    ) -> PyResult<Self> {
        let mut layouts = HashMap::new();
        for (id, model) in models {
            if id.kind() == TypeKind::Attribute {
                continue;
            }
            let tokens = projection.models()[id].query_tokens();
            let sequences = tokens
                .fields()
                .values()
                .map(|t| (t.target_name(), t.multiplicity()))
                .chain(
                    tokens
                        .roles()
                        .values()
                        .map(|t| (t.target_name(), t.multiplicity())),
                )
                .filter(|(_, m)| m.container() == ProjectedContainer::Sequence)
                .map(|(name, _)| name.as_str());
            for class in std::iter::once(&model.complete).chain(&model.reference) {
                let layout = FillLayout::capture(class.bind(py), sequences.clone(), direct)?;
                layouts.insert(class.as_ptr() as usize, layout);
            }
        }
        Ok(Self {
            models: layouts,
            attribute_new: py.get_type::<PyAny>().getattr("__new__")?.unbind(),
        })
    }

    pub(super) fn fill(
        &self,
        py: Python<'_>,
        class: &Py<PyType>,
        values: &Bound<'_, PyDict>,
        iid: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        self.models
            .get(&(class.as_ptr() as usize))
            .ok_or_else(|| py_runtime_error("class has no installed Pydantic fill layout"))?
            .fill(py, values, iid)
    }
}

struct FillLayout {
    class: Py<PyType>,
    allocator: Option<Py<PyAny>>,
    construct: Py<PyAny>,
    field_count: usize,
    aliases: Option<Py<PyDict>>,
    sequences: Vec<Py<PyString>>,
}

impl FillLayout {
    fn capture<'a>(
        class: &Bound<'_, PyType>,
        sequences: impl Iterator<Item = &'a str>,
        direct: bool,
    ) -> PyResult<Self> {
        let py = class.py();
        let aliases = class.getattr("__tb_field_names__")?.cast_into::<PyDict>()?;
        let fields = class.getattr("model_fields")?.cast_into::<PyDict>()?;
        let mut sequence_fields = Vec::new();
        for source in sequences {
            let key = PyString::intern(py, source);
            let host = aliases
                .get_item(&key)?
                .unwrap_or_else(|| key.into_any())
                .cast_into::<PyString>()?;
            // A reference class has only the projected key fields of its owner.
            if fields.contains(&host)? {
                sequence_fields.push(host.unbind());
            }
        }
        Ok(Self {
            class: class.clone().unbind(),
            allocator: direct
                .then(|| class.getattr("__new__"))
                .transpose()?
                .map(Bound::unbind),
            construct: class.getattr("model_construct")?.unbind(),
            field_count: fields.len(),
            aliases: (!aliases.is_empty())
                .then(|| aliases.copy())
                .transpose()?
                .map(Bound::unbind),
            sequences: sequence_fields,
        })
    }

    fn fill(
        &self,
        py: Python<'_>,
        values: &Bound<'_, PyDict>,
        iid: Option<Py<PyAny>>,
    ) -> PyResult<Py<PyAny>> {
        let fields = if let Some(aliases) = &self.aliases {
            let fields = PyDict::new(py);
            for (key, value) in values {
                fields.set_item(aliases.bind(py).get_item(&key)?.unwrap_or(key), value)?;
            }
            fields
        } else {
            values.copy()?
        };
        for key in &self.sequences {
            if let Some(items) = fields.get_item(key)? {
                fields.set_item(key, items.cast_exact::<PyTuple>()?.to_list())?;
            }
        }
        let iid = iid.unwrap_or_else(|| py.None());
        // model_construct also supplies defaults for omitted fields.
        let Some(allocator) = self
            .allocator
            .as_ref()
            .filter(|_| fields.len() == self.field_count)
        else {
            let instance = self.construct.bind(py).call((), Some(&fields))?;
            instance.setattr("_iid", iid)?;
            return Ok(instance.unbind());
        };
        let instance = allocator.bind(py).call1((self.class.bind(py),))?;
        let private = PyDict::new(py);
        private.set_item(pyo3::intern!(py, "_iid"), iid)?;
        private.set_item(pyo3::intern!(py, "_deleted"), false)?;
        // SAFETY: fields is a live dictionary. PySet_New copies its actual keys.
        let supplied =
            unsafe { Bound::from_owned_ptr_or_err(py, pyo3::ffi::PySet_New(fields.as_ptr()))? };
        for (name, value) in [
            (pyo3::intern!(py, "__dict__"), fields.as_any()),
            (pyo3::intern!(py, "__pydantic_fields_set__"), &supplied),
            (pyo3::intern!(py, "__pydantic_extra__"), py.None().bind(py)),
            (pyo3::intern!(py, "__pydantic_private__"), private.as_any()),
        ] {
            // SAFETY: all three references are GIL-bound; generic assignment
            // writes the checked instance slots without invoking BaseModel validation.
            if unsafe {
                pyo3::ffi::PyObject_GenericSetAttr(instance.as_ptr(), name.as_ptr(), value.as_ptr())
            } < 0
            {
                return Err(PyErr::fetch(py));
            }
        }
        Ok(instance.unbind())
    }
}

fn require_loaded(value: &Bound<'_, PyAny>) -> PyResult<()> {
    if value.get_type().hasattr("__tb_query__")? {
        return Err(crate::errors::contract_error(
            &type_bridge_contract::diagnostic::Diagnostic::new(
                type_bridge_contract::error_code::ErrorCode::STEP_BINDING_REQUIRES_LOADED_MODEL,
                "a query binding cannot supply a loaded model",
            ),
        ));
    }
    Ok(())
}
