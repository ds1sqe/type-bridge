//! Model registry and hydration layouts for the generated Pydantic model family.
use super::*;

/// Kept separate from the manager registry: the latter requires callback-free
/// plain slots when publishing the result of a committed batch.
#[pyclass(name = "_ModelRegistry", frozen)]
pub(super) struct ModelRegistry {
    pub(super) codec: PyRuntimeProjection,
}

#[pymethods]
impl ModelRegistry {
    #[new]
    #[pyo3(signature = (projection, semantic, fingerprint, models, authority, structs, direct_fill, decoded_creates=None))]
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
        decoded_creates: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        let package = install_projection_with_structs(
            py,
            projection,
            semantic,
            fingerprint,
            models,
            structs,
            Some(authority.as_bytes()),
            Some((direct_fill, decoded_creates)),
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
        if let Some(owner) = self
            .codec
            .package
            .pydantic_fill
            .as_ref()
            .and_then(|r| r.create_owner(&model))
        {
            let id = self.codec.package.model_id_for_class(py, owner)?;
            if !value.get_type().is(model.bind(py)) {
                return Err(py_sdk_diagnostic(generated_token_package_mismatch_at([
                    SdkDiagnosticPathSegment::Type(id),
                ])));
            }
            return project_create(py, &self.codec.package, &id, &value).map(|_| ());
        }
        self.codec.validate_create(py, model, value)
    }

    fn encode(&self, py: Python<'_>, kind: &str, value: Bound<'_, PyAny>) -> PyResult<Py<PyBytes>> {
        require_loaded(&value)?;
        let class = value.get_type().unbind();
        let owner = self
            .codec
            .package
            .pydantic_fill
            .as_ref()
            .and_then(|r| r.create_owner(&class))
            .filter(|_| kind == "create");
        self.codec
            .encode_record_controlled(
                py,
                kind,
                owner.map_or(class, |c| c.clone_ref(py)),
                value,
                None,
                None,
                None,
                None,
                None,
                None,
            )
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
    create_owners: HashMap<usize, Py<PyType>>,
    create_layouts: BTreeMap<TypeId, FillLayout>,
    pub(super) attribute_new: Py<PyAny>,
}

impl FillRegistry {
    pub(super) fn capture(
        py: Python<'_>,
        projection: &type_bridge_contract::projection::RuntimeProjection,
        models: &BTreeMap<TypeId, RegisteredModel>,
        direct: bool,
        decoded_creates: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        let mut create_owners = HashMap::new();
        let mut create_layouts = BTreeMap::new();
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
            if let Some(decoded) = decoded_creates
                .map(|classes| classes.get_item(model.complete.bind(py)))
                .transpose()?
                .flatten()
            {
                let decoded = decoded.cast_into::<PyType>()?;
                create_owners.insert(decoded.as_ptr() as usize, model.complete.clone_ref(py));
                create_layouts.insert(
                    id.clone(),
                    FillLayout::capture(&decoded, sequences.clone(), direct)?,
                );
            }
            for class in std::iter::once(&model.complete).chain(&model.reference) {
                let layout = FillLayout::capture(class.bind(py), sequences.clone(), direct)?;
                layouts.insert(class.as_ptr() as usize, layout);
            }
        }
        Ok(Self {
            models: layouts,
            create_layouts,
            create_owners,
            attribute_new: py.get_type::<PyAny>().getattr("__new__")?.unbind(),
        })
    }

    pub(super) fn create_owner(&self, class: &Py<PyType>) -> Option<&Py<PyType>> {
        self.create_owners.get(&(class.as_ptr() as usize))
    }

    pub(super) fn fill_create(
        &self,
        py: Python<'_>,
        id: &TypeId,
        class: &Py<PyType>,
        values: &Bound<'_, PyDict>,
    ) -> PyResult<Py<PyAny>> {
        if let Some(layout) = self.create_layouts.get(id) {
            return layout.fill(py, values, None);
        }
        self.fill(py, class, values, None)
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
        // model_construct also supplies defaults for omitted create fields.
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
