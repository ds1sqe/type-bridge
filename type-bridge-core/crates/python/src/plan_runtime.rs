//! Shared Python plan authority, diagnostics and bounded host values.

use pyo3::types::{PyBool, PyFloat, PyList, PyTuple};
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::value::{CanonicalValue, CanonicalVector, ValueTypeTag};
use type_bridge_orm::plan_scalar::{
    PlanScalarInput, plan_scalar, plan_scalar_host_type_error, plan_scalar_integer_range_error,
    plan_scalar_unicode_error,
};

use std::sync::Arc;

use pyo3::exceptions::{PyTypeError, PyUnicodeEncodeError};
use pyo3::ffi;
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyByteArray, PyBytes, PyInt, PyString};
use type_bridge_contract::codec::{from_canonical_json, to_canonical_json};
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::fingerprint::{Fingerprint, MAX_FINGERPRINT_IDENTIFIER_BYTES};
use type_bridge_contract::limits::{MAX_CANONICAL_BYTES, MAX_CANONICAL_STRING_BYTES};
use type_bridge_orm::plan_authority::QueryAuthority;
use type_bridge_orm::plan_scalar::host_string_unicode_error;
use type_bridge_schema::{
    MAX_SCHEMA_AUTHORITY_BYTES, SchemaAuthorityError, SchemaAuthorityErrorCode,
    decode_schema_authority, schema_authority_capability_vocabulary,
};

/// Opaque prepared-query schema authority handle.
#[pyclass(name = "PlanAuthority", frozen)]
pub struct PyPlanAuthority {
    pub(crate) authority: Arc<QueryAuthority>,
}

impl PyPlanAuthority {
    pub(crate) fn authority(&self) -> Arc<QueryAuthority> {
        Arc::clone(&self.authority)
    }
}

#[pymethods]
impl PyPlanAuthority {
    /// Derive an authority over the same schema whose plans are authored,
    /// decoded, and validated under `query_limits`.
    fn with_query_limits(&self, query_limits: &crate::match_runtime::PyQueryLimits) -> Self {
        Self {
            authority: Arc::new(self.authority.rebound_with_limits(query_limits.inner())),
        }
    }

    /// Build one authority from canonical schema-authority bytes, such as a
    /// proxy's `schema_authority()` downloads, verified against
    /// `fingerprint`, the 64-hex digest of those bytes. No generated package
    /// is needed; plans carry the same semantics as the package's would.
    #[staticmethod]
    fn from_schema_authority(
        py: Python<'_>,
        schema_authority: &Bound<'_, PyAny>,
        fingerprint: &Bound<'_, PyAny>,
    ) -> PyResult<Self> {
        let schema_authority = PythonBytes::extract(schema_authority, "schema_authority")?
            .bounded_snapshot(MAX_SCHEMA_AUTHORITY_BYTES.saturating_add(1));
        let fingerprint = PythonString::extract(fingerprint, "fingerprint")?
            .bounded_snapshot(MAX_FINGERPRINT_IDENTIFIER_BYTES)?;
        let authority = py
            .detach(move || QueryAuthority::from_schema_authority(&schema_authority, &fingerprint))
            .map_err(|diagnostic| crate::errors::contract_error(&diagnostic))?;
        Ok(Self {
            authority: Arc::new(authority),
        })
    }

    /// The 64-hex digest of the schema-authority bytes this authority was
    /// verified from, comparable with a proxy's `authority_fingerprint()`;
    /// `None` when it was built from declared-schema bytes alone.
    #[getter]
    fn authority_fingerprint(&self) -> Option<String> {
        self.authority.authority_fingerprint().map(str::to_owned)
    }

    /// Build one authority from canonical declared-schema bytes.
    #[new]
    fn new(
        py: Python<'_>,
        declared_schema: &Bound<'_, PyAny>,
        scope: &Bound<'_, PyAny>,
        profile: &Bound<'_, PyAny>,
    ) -> PyResult<Self> {
        build_plan_authority(py, declared_schema, scope, profile)
    }
}

pub(crate) enum PythonBytes<'py> {
    Bytes(Bound<'py, PyBytes>),
    ByteArray(Bound<'py, PyByteArray>),
}

impl<'py> PythonBytes<'py> {
    pub(crate) fn extract(value: &Bound<'py, PyAny>, argument: &'static str) -> PyResult<Self> {
        if let Ok(bytes) = value.cast::<PyBytes>() {
            Ok(Self::Bytes(bytes.to_owned()))
        } else if let Ok(bytes) = value.cast::<PyByteArray>() {
            Ok(Self::ByteArray(bytes.to_owned()))
        } else {
            Err(PyTypeError::new_err(format!(
                "argument '{argument}' must be bytes or bytearray"
            )))
        }
    }

    pub(crate) fn bounded_snapshot(&self, snapshot_limit: usize) -> Vec<u8> {
        match self {
            Self::Bytes(bytes) => {
                let bytes = bytes.as_bytes();
                bytes[..bytes.len().min(snapshot_limit)].to_vec()
            }
            Self::ByteArray(bytes) => {
                // SAFETY: the GIL remains held and the borrowed slice is used
                // only for this immediate bounded copy. It is never retained
                // across `allow_threads` or another call into Python.
                let bytes = unsafe { bytes.as_bytes() };
                bytes[..bytes.len().min(snapshot_limit)].to_vec()
            }
        }
    }
}

pub(crate) struct PythonString<'py>(Bound<'py, PyString>);

impl<'py> PythonString<'py> {
    pub(crate) fn extract(value: &Bound<'py, PyAny>, argument: &'static str) -> PyResult<Self> {
        value
            .cast::<PyString>()
            .map(|value| Self(value.to_owned()))
            .map_err(|_| PyTypeError::new_err(format!("argument '{argument}' must be str")))
    }

    /// Copy at most the accepted byte ceiling, or one deterministic byte
    /// beyond it so the Rust-owned semantic engine emits its canonical limit
    /// diagnostic before parsing.
    pub(crate) fn bounded_snapshot(&self, max_bytes: usize) -> PyResult<String> {
        self.bounded_snapshot_with_unicode_error(max_bytes, host_string_unicode_error)
    }

    pub(crate) fn bounded_snapshot_with_unicode_error(
        &self,
        max_bytes: usize,
        invalid_unicode: impl FnOnce() -> Diagnostic,
    ) -> PyResult<String> {
        // `PyUnicode_AsUTF8AndSize` may materialize CPython's cached UTF-8
        // representation. Reject obviously oversized Unicode values first so
        // even that host-owned cache is bounded by four bytes per admitted
        // code point.
        let code_points = unsafe { ffi::PyUnicode_GetLength(self.0.as_ptr()) };
        if code_points < 0 {
            return Err(PyErr::fetch(self.0.py()));
        }
        if usize::try_from(code_points).unwrap_or(usize::MAX) > max_bytes {
            return Ok(" ".repeat(max_bytes.saturating_add(1)));
        }

        let value = self.0.to_str().map_err(|error| {
            if error.is_instance_of::<PyUnicodeEncodeError>(self.0.py()) {
                crate::errors::contract_error(&invalid_unicode())
            } else {
                error
            }
        })?;
        if value.len() > max_bytes {
            Ok(" ".repeat(max_bytes.saturating_add(1)))
        } else {
            Ok(value.to_owned())
        }
    }
}

fn build_plan_authority(
    py: Python<'_>,
    declared_schema: &Bound<'_, PyAny>,
    scope: &Bound<'_, PyAny>,
    profile: &Bound<'_, PyAny>,
) -> PyResult<PyPlanAuthority> {
    let declared_schema = PythonBytes::extract(declared_schema, "declared_schema")?;
    let scope = PythonString::extract(scope, "scope")?;
    let profile = PythonString::extract(profile, "profile")?;
    let declared_schema = declared_schema.bounded_snapshot(MAX_CANONICAL_BYTES.saturating_add(1));
    let scope = scope.bounded_snapshot(MAX_CANONICAL_STRING_BYTES)?;
    let profile = profile.bounded_snapshot(MAX_FINGERPRINT_IDENTIFIER_BYTES)?;
    let authority = py
        .detach(move || QueryAuthority::from_declared_bytes(&declared_schema, &scope, &profile))
        .map_err(|diagnostic| crate::errors::contract_error(&diagnostic))?;
    Ok(PyPlanAuthority {
        authority: Arc::new(authority),
    })
}

pub(crate) fn schema_authority_diagnostic(error: &SchemaAuthorityError) -> Diagnostic {
    if let Some(contract) = error.contract() {
        return contract.clone();
    }
    let (code, message) = match error.code() {
        SchemaAuthorityErrorCode::Contract => (
            ErrorCode::GENERATED_SCHEMA_AUTHORITY_INVALID,
            "generated schema authority is not a valid canonical contract",
        ),
        SchemaAuthorityErrorCode::Schema => (
            ErrorCode::GENERATED_SCHEMA_AUTHORITY_SCHEMA_INVALID,
            "generated schema authority cannot reconstruct its declared schema",
        ),
        SchemaAuthorityErrorCode::UnsupportedVersion => (
            ErrorCode::GENERATED_SCHEMA_AUTHORITY_UNSUPPORTED_VERSION,
            "generated schema authority uses an unsupported version",
        ),
        SchemaAuthorityErrorCode::UnsupportedCapability => (
            ErrorCode::GENERATED_SCHEMA_AUTHORITY_UNSUPPORTED_CAPABILITY,
            "generated schema authority requires an unsupported capability",
        ),
        SchemaAuthorityErrorCode::ResourceLimit => (
            ErrorCode::GENERATED_SCHEMA_AUTHORITY_RESOURCE_LIMIT,
            "generated schema authority exceeds a structural limit",
        ),
        SchemaAuthorityErrorCode::IntegrityMismatch => (
            ErrorCode::GENERATED_SCHEMA_AUTHORITY_INTEGRITY_MISMATCH,
            "generated schema authority contains stale or mismatched evidence",
        ),
    };
    Diagnostic::new(code, message)
}

fn build_plan_authority_from_schema_authority(
    schema_authority: &[u8],
    semantic_fingerprint: &[u8],
) -> Result<PyPlanAuthority, Diagnostic> {
    let verified =
        decode_schema_authority(schema_authority, &schema_authority_capability_vocabulary())
            .map_err(|error| schema_authority_diagnostic(&error))?;
    let expected: Fingerprint = from_canonical_json(semantic_fingerprint)?;
    if &expected
        != verified
            .resolved_schema()
            .semantic_fingerprint()
            .as_fingerprint()
    {
        return Err(Diagnostic::new(
            ErrorCode::GENERATED_SCHEMA_AUTHORITY_SEMANTIC_MISMATCH,
            "generated schema authority does not belong to the installed runtime projection",
        ));
    }
    if to_canonical_json(verified.resolved_schema().semantic_fingerprint())? != semantic_fingerprint
    {
        return Err(Diagnostic::new(
            ErrorCode::GENERATED_SCHEMA_AUTHORITY_SEMANTIC_NONCANONICAL,
            "generated semantic fingerprint is not canonical",
        ));
    }
    let authority = QueryAuthority::from_verified_schema_authority(&verified)?;
    Ok(PyPlanAuthority {
        authority: Arc::new(authority),
    })
}

/// Build one authority from canonical declared-schema bytes.
#[pyfunction]
pub fn plan_authority(
    py: Python<'_>,
    declared_schema: &Bound<'_, PyAny>,
    scope: &Bound<'_, PyAny>,
    profile: &Bound<'_, PyAny>,
) -> PyResult<PyPlanAuthority> {
    build_plan_authority(py, declared_schema, scope, profile)
}

/// Verify one generated package's complete schema-authority envelope.
#[pyfunction]
pub fn plan_authority_from_schema_authority(
    py: Python<'_>,
    schema_authority: &Bound<'_, PyAny>,
    semantic_fingerprint: &Bound<'_, PyAny>,
) -> PyResult<PyPlanAuthority> {
    let schema_authority = PythonBytes::extract(schema_authority, "schema_authority")?
        .bounded_snapshot(MAX_SCHEMA_AUTHORITY_BYTES.saturating_add(1));
    let semantic_fingerprint = PythonBytes::extract(semantic_fingerprint, "semantic_fingerprint")?
        .bounded_snapshot(MAX_CANONICAL_BYTES.saturating_add(1));
    py.detach(move || {
        build_plan_authority_from_schema_authority(&schema_authority, &semantic_fingerprint)
    })
    .map_err(|diagnostic| crate::errors::contract_error(&diagnostic))
}

/// Register shared plan authority and diagnostics on the native module.
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyPlanAuthority>()?;
    m.add_function(wrap_pyfunction!(plan_authority, m)?)?;
    m.add_function(wrap_pyfunction!(plan_authority_from_schema_authority, m)?)?;
    Ok(())
}

/// Read a list or tuple of `float` (or `int`) elements as float32 values,
/// each rounded to its nearest float32 as TypeDB rounds it. `None` when the
/// value is not such a sequence; finiteness and length are the core's
/// checks, made by `CanonicalVector`.
pub(crate) fn python_vector_elements(value: &Bound<'_, PyAny>) -> Option<Vec<f32>> {
    let elements = if let Ok(list) = value.cast_exact::<PyList>() {
        list.iter().collect::<Vec<_>>()
    } else {
        value.cast_exact::<PyTuple>().ok()?.iter().collect()
    };
    elements
        .iter()
        .map(|element| {
            if let Ok(number) = element.cast_exact::<PyFloat>() {
                Some(number.value() as f32)
            } else {
                element
                    .cast_exact::<PyInt>()
                    .ok()?
                    .extract::<i64>()
                    .ok()
                    .map(|number| number as f32)
            }
        })
        .collect()
}

/// A vector value of the elements' own length: the plan compares that
/// length with the attribute's, the one length check.
pub(crate) fn python_vector(value: &Bound<'_, PyAny>) -> PyResult<CanonicalValue> {
    let elements = python_vector_elements(value)
        .ok_or_else(|| crate::errors::contract_error(&plan_scalar_host_type_error()))?;
    CanonicalVector::new(elements)
        .map(CanonicalValue::Vector)
        .map_err(|error| crate::errors::contract_error(&error))
}

pub(crate) fn python_scalar(
    value_type: ValueTypeTag,
    value: &Bound<'_, PyAny>,
) -> PyResult<CanonicalValue> {
    let input = match value_type {
        ValueTypeTag::Vector { .. } => return python_vector(value),
        ValueTypeTag::String
        | ValueTypeTag::Date
        | ValueTypeTag::DateTime
        | ValueTypeTag::DateTimeTz
        | ValueTypeTag::Decimal
        | ValueTypeTag::Duration => {
            let value = PythonString::extract(value, "value")
                .map_err(|_| crate::errors::contract_error(&plan_scalar_host_type_error()))?
                .bounded_snapshot_with_unicode_error(
                    MAX_CANONICAL_STRING_BYTES,
                    plan_scalar_unicode_error,
                )?;
            PlanScalarInput::Text(value)
        }
        ValueTypeTag::Long => {
            let integer = value
                .cast_exact::<PyInt>()
                .map_err(|_| crate::errors::contract_error(&plan_scalar_host_type_error()))?;
            let integer = integer
                .extract::<i64>()
                .map_err(|_| crate::errors::contract_error(&plan_scalar_integer_range_error()))?;
            PlanScalarInput::Long(integer)
        }
        ValueTypeTag::Double => {
            let number = value
                .cast_exact::<PyFloat>()
                .map_err(|_| crate::errors::contract_error(&plan_scalar_host_type_error()))?;
            PlanScalarInput::Double(number.extract::<f64>()?)
        }
        ValueTypeTag::Boolean => {
            let boolean = value
                .cast_exact::<PyBool>()
                .map_err(|_| crate::errors::contract_error(&plan_scalar_host_type_error()))?;
            PlanScalarInput::Boolean(boolean.extract::<bool>()?)
        }
    };
    plan_scalar(value_type, input).map_err(|error| crate::errors::contract_error(&error))
}

#[cfg(test)]
mod tests {
    use pyo3::prelude::*;
    use pyo3::types::{PyByteArray, PyBytes, PyString};
    use pythonize::depythonize;

    use super::{
        MAX_FINGERPRINT_IDENTIFIER_BYTES, PyPlanAuthority, PythonBytes, PythonString,
        build_plan_authority_from_schema_authority,
    };
    use type_bridge_contract::capability::{CapabilityId, CapabilitySet};
    use type_bridge_contract::codec::{FormatVersion, to_canonical_json};
    use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticPathSegment};
    use type_bridge_contract::error_code::ErrorCode;

    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::id::{TypeId, TypeKind};
    use type_bridge_contract::limits::{
        MAX_CANONICAL_STRING_BYTES, MAX_QUERY_INVOCATION_BYTES, MAX_REMOTE_ENVELOPE_BYTES,
    };
    use type_bridge_contract::managed_scope::ManagedScopeId;
    use type_bridge_contract::query_plan::PlanBuilder;
    use type_bridge_contract::schema::{
        DeclaredSchema, DocumentId, SchemaFact, SourceSpan, SourcedSchemaFact, TypeFact,
        encode_declared_schema,
    };
    use type_bridge_schema::{
        BUILTIN_SCHEMA_CAPABILITY_IDS, ManagedDeltaContext, SchemaDocumentSet,
        build_schema_authority, encode_schema_authority, normalize_documents,
    };

    fn build_person_plan(authority: &type_bridge_orm::plan_authority::QueryAuthority) {
        let mut builder = PlanBuilder::new();
        let person = builder.exact(TypeId::new(TypeKind::Entity, "person").unwrap());
        builder.returning(vec![person]);
        builder
            .build(
                authority.declared(),
                authority
                    .context()
                    .managed_state()
                    .managed_semantic_schema()
                    .clone(),
            )
            .expect("verified authority drives the native plan builder");
    }

    fn generated_authority_fixture(source: &str) -> (Vec<u8>, Vec<u8>) {
        let documents = SchemaDocumentSet::parse([(
            DocumentId::new("python-generated-authority").expect("document"),
            source,
        )])
        .expect("schema parses");
        let declared = normalize_documents(&documents).expect("schema normalizes");
        let available: CapabilitySet = BUILTIN_SCHEMA_CAPABILITY_IDS
            .iter()
            .map(|id| CapabilityId::new(*id).expect("capability"))
            .collect();
        let context = ManagedDeltaContext::new(
            ManagedScopeId::new("python-generated-authority").expect("scope"),
            SemanticProfileId::new("typedb-3.13.6/v1").expect("profile"),
            available,
        );
        let authority =
            build_schema_authority(&declared, declared.required_capabilities(), &context)
                .expect("authority builds");
        let semantic =
            to_canonical_json(authority.resolved_schema().semantic_fingerprint()).unwrap();
        (encode_schema_authority(&authority), semantic)
    }

    #[test]
    fn generated_authority_constructor_verifies_envelope_and_projection_binding() {
        let (authority, semantic) =
            generated_authority_fixture("format: typebridge.schema/v2\nentities:\n  person: {}\n");
        let installed = build_plan_authority_from_schema_authority(&authority, &semantic)
            .expect("verified generated authority installs");
        build_person_plan(&installed.authority());

        let (_, foreign_semantic) =
            generated_authority_fixture("format: typebridge.schema/v2\nentities:\n  robot: {}\n");
        assert_eq!(
            build_plan_authority_from_schema_authority(&authority, &foreign_semantic)
                .err()
                .expect("foreign projection fingerprint must fail")
                .code()
                .as_str(),
            "generated_schema_authority_semantic_mismatch",
        );
        assert_eq!(
            build_plan_authority_from_schema_authority(b"{", &semantic)
                .err()
                .expect("malformed envelope must fail")
                .code()
                .as_str(),
            "malformed_canonical_json",
        );
        assert_eq!(
            build_plan_authority_from_schema_authority(
                &vec![b' '; type_bridge_schema::MAX_SCHEMA_AUTHORITY_BYTES + 1],
                &semantic,
            )
            .err()
            .expect("oversized envelope must fail")
            .code()
            .as_str(),
            "canonical_json_too_large",
        );
    }

    #[test]
    fn structured_query_error_preserves_typed_path_and_detail_values() {
        let diagnostic = Diagnostic::new(ErrorCode::QUERY_FIXTURE, "fixture diagnostic")
            .at(DiagnosticPathSegment::Field("patterns".to_owned()))
            .at(DiagnosticPathSegment::Index(2))
            .at(DiagnosticPathSegment::Identifier("person".to_owned()))
            .with_detail("boolean", true)
            .with_detail("long", i64::MIN)
            .with_detail("text", "context")
            .with_detail("text_list", vec!["a".to_owned(), "b".to_owned()]);

        crate::test_python::initialize();
        let error = crate::errors::contract_error(&diagnostic);
        Python::attach(|py| {
            assert!(crate::errors::is_instance(py, &error, "TypeBridgeError"));
            let value = error.value(py);
            assert_eq!(
                value
                    .getattr("category")
                    .expect("category")
                    .extract::<String>()
                    .expect("category string"),
                "invalid_contract",
            );
            assert_eq!(
                value
                    .getattr("code")
                    .expect("code")
                    .extract::<String>()
                    .expect("code string"),
                "query_fixture",
            );
            assert_eq!(
                value
                    .getattr("message")
                    .expect("message")
                    .extract::<String>()
                    .expect("message string"),
                "fixture diagnostic",
            );
            let path: serde_json::Value =
                depythonize(&value.getattr("path").expect("path")).expect("JSON path");
            assert_eq!(
                path,
                serde_json::json!([
                    {"kind": "field", "value": "patterns"},
                    {"kind": "index", "value": 2},
                    {"kind": "identifier", "value": "person"},
                ]),
            );
            let details: serde_json::Value =
                depythonize(&value.getattr("details").expect("details")).expect("JSON details");
            assert_eq!(
                details,
                serde_json::json!({
                    "boolean": {"kind": "boolean", "value": true},
                    "long": {"kind": "long", "value": i64::MIN},
                    "text": {"kind": "text", "value": "context"},
                    "text_list": {"kind": "text_list", "value": ["a", "b"]},
                }),
            );
        });
    }

    #[test]
    fn authority_class_constructor_uses_the_existing_canonical_authority_path() {
        let person = TypeId::new(TypeKind::Entity, "person").expect("person type");
        let fact = SourcedSchemaFact::new(
            SchemaFact::Type(TypeFact::new(person).expect("type fact")),
            SourceSpan::new(
                DocumentId::new("python-authority-constructor").expect("document"),
                0,
                1,
                1,
                1,
                1,
                2,
            )
            .expect("source"),
        );
        let declared = DeclaredSchema::from_facts(FormatVersion::V1, Default::default(), [fact])
            .expect("declared schema");
        let bytes = encode_declared_schema(&declared).expect("declared bytes");

        crate::test_python::initialize();
        Python::attach(|py| {
            let authority = PyPlanAuthority::new(
                py,
                PyBytes::new(py, &bytes).as_any(),
                PyString::new(py, "python-authority-constructor").as_any(),
                PyString::new(py, "typedb-3.13.6/v1").as_any(),
            )
            .expect("public class constructor");
            build_person_plan(&authority.authority());
        });
    }

    #[test]
    fn reply_snapshots_are_bounded_for_bytes_and_bytearrays() {
        crate::test_python::initialize();
        Python::attach(|py| {
            let payload = vec![0x5a; 4_096];
            let bytes = PyBytes::new(py, &payload);
            assert_eq!(
                PythonBytes::extract(bytes.as_any(), "response")
                    .expect("bytes response")
                    .bounded_snapshot(257),
                payload[..257],
            );

            let bytearray = PyByteArray::new(py, &payload);
            assert_eq!(
                PythonBytes::extract(bytearray.as_any(), "response")
                    .expect("bytearray response")
                    .bounded_snapshot(257),
                payload[..257],
            );
        });
    }

    #[test]
    fn reply_snapshot_copies_only_the_hard_ceiling_oversize_marker() {
        crate::test_python::initialize();
        Python::attach(|py| {
            let payload = vec![0x5a; MAX_REMOTE_ENVELOPE_BYTES + 4_096];
            let bytes = PyBytes::new(py, &payload);
            let snapshot = PythonBytes::extract(bytes.as_any(), "response")
                .expect("bytes response")
                .bounded_snapshot(MAX_REMOTE_ENVELOPE_BYTES.saturating_add(1));
            assert_eq!(snapshot.len(), MAX_REMOTE_ENVELOPE_BYTES + 1);
            assert_eq!(snapshot, payload[..MAX_REMOTE_ENVELOPE_BYTES + 1]);
        });
    }

    #[test]
    fn invocation_snapshot_owns_only_the_ceiling_oversize_marker() {
        crate::test_python::initialize();
        Python::attach(|py| {
            let oversized = "x".repeat(MAX_QUERY_INVOCATION_BYTES + 4_096);
            let value = PyString::new(py, &oversized);
            let snapshot = PythonString::extract(value.as_any(), "invocation_json")
                .expect("string input")
                .bounded_snapshot(MAX_QUERY_INVOCATION_BYTES)
                .expect("UTF-8 input");
            assert_eq!(snapshot.len(), MAX_QUERY_INVOCATION_BYTES + 1);
            assert!(snapshot.bytes().all(|byte| byte == b' '));

            let exact = "x".repeat(MAX_QUERY_INVOCATION_BYTES);
            let value = PyString::new(py, &exact);
            let snapshot = PythonString::extract(value.as_any(), "invocation_json")
                .expect("string input")
                .bounded_snapshot(MAX_QUERY_INVOCATION_BYTES)
                .expect("UTF-8 input");
            assert_eq!(snapshot, exact);
        });
    }

    #[test]
    fn authority_strings_are_bounded_before_downstream_identity_validation() {
        crate::test_python::initialize();
        Python::attach(|py| {
            let exact = "x".repeat(MAX_CANONICAL_STRING_BYTES);
            let value = PyString::new(py, &exact);
            let snapshot = PythonString::extract(value.as_any(), "scope")
                .expect("scope string")
                .bounded_snapshot(MAX_CANONICAL_STRING_BYTES)
                .expect("UTF-8 scope");
            assert_eq!(snapshot, exact);

            let oversized = "x".repeat(MAX_CANONICAL_STRING_BYTES + 4_096);
            let value = PyString::new(py, &oversized);
            let scope = PythonString::extract(value.as_any(), "scope")
                .expect("scope string")
                .bounded_snapshot(MAX_CANONICAL_STRING_BYTES)
                .expect("UTF-8 scope");
            assert_eq!(scope.len(), MAX_CANONICAL_STRING_BYTES + 1);
            assert_eq!(
                ManagedScopeId::new(scope)
                    .expect_err("oversized scope marker")
                    .code()
                    .as_str(),
                "malformed_managed_scope_id",
            );

            let exact_profile = format!(
                "{}/v1",
                "a".repeat(MAX_FINGERPRINT_IDENTIFIER_BYTES - "/v1".len())
            );
            let exact_value = PyString::new(py, &exact_profile);
            let profile = PythonString::extract(exact_value.as_any(), "profile")
                .expect("profile string")
                .bounded_snapshot(MAX_FINGERPRINT_IDENTIFIER_BYTES)
                .expect("UTF-8 profile");
            assert_eq!(profile, exact_profile);
            SemanticProfileId::new(profile).expect("exact profile ceiling is valid");

            let profile = PythonString::extract(value.as_any(), "profile")
                .expect("profile string")
                .bounded_snapshot(MAX_FINGERPRINT_IDENTIFIER_BYTES)
                .expect("UTF-8 profile");
            assert_eq!(profile.len(), MAX_FINGERPRINT_IDENTIFIER_BYTES + 1);
            assert_eq!(
                SemanticProfileId::new(profile)
                    .expect_err("oversized profile marker")
                    .code()
                    .as_str(),
                "invalid_fingerprint_identifier",
            );
        });
    }
}
