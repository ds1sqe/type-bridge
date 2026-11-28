//! The Python exceptions: one `TypeBridgeError` hierarchy, built here only.
//!
//! The classes live in `type_bridge_core._errors`. This module builds an
//! instance from the core's error JSON and picks the class from the core's
//! commit-failure classification, so every refusal raises the same type
//! from every call.

use pyo3::prelude::*;
use pyo3::types::{PyDict, PyString};
use pythonize::pythonize;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::{CommitFailure, ErrorCode};
use type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic;

/// The exception for an SDK execution diagnostic.
pub(crate) fn sdk_error(diagnostic: &SdkExecutionDiagnostic) -> PyErr {
    raise(
        commit_class(diagnostic.commit_failure_kind(), "TypeBridgeError"),
        sdk_json(diagnostic),
    )
}

/// The exception for a contract diagnostic.
pub(crate) fn contract_error(diagnostic: &Diagnostic) -> PyErr {
    raise("TypeBridgeError", diagnostic.error_json())
}

/// The exception for a raw query failure: a commit failure class, or
/// `RawQueryError`.
pub(crate) fn raw_error(error: &type_bridge_orm::session::raw::RawQueryError) -> PyErr {
    raise(
        commit_class(error.commit_failure(), "RawQueryError"),
        error.error_json(),
    )
}

/// `VersionError` for a version-gate refusal. The message is the gate's own
/// text, which names the detected versions and a remedy.
pub(crate) fn version_error(code: ErrorCode, message: &str) -> PyErr {
    raise("VersionError", table_json(code, Some(message)))
}

/// `VersionError` for a connection the version gate refused.
pub(crate) fn sdk_version_error(diagnostic: &SdkExecutionDiagnostic, message: &str) -> PyErr {
    let mut json = sdk_json(diagnostic);
    json["message"] = message.into();
    raise("VersionError", json)
}

/// The exception for a table code, with its table text.
pub(crate) fn table_error(code: ErrorCode) -> PyErr {
    raise("TypeBridgeError", table_json(code, None))
}

/// The exception for a table code with the site's own text.
pub(crate) fn coded_error(code: ErrorCode, message: &str) -> PyErr {
    raise("TypeBridgeError", table_json(code, Some(message)))
}

/// The error for a table code, for host code to raise; `message` replaces
/// the table text when the site has a more specific one.
#[pyfunction]
#[pyo3(signature = (code, message = None))]
fn _error(py: Python<'_>, code: &str, message: Option<&str>) -> PyResult<Py<PyAny>> {
    let known = ErrorCode::find(code).ok_or_else(|| {
        pyo3::exceptions::PyValueError::new_err(format!("{code} is not a TypeBridge error code"))
    })?;
    Ok(raise("TypeBridgeError", table_json(known, message))
        .into_value(py)
        .into_any())
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(_error, module)?)
}

fn sdk_json(diagnostic: &SdkExecutionDiagnostic) -> serde_json::Value {
    serde_json::to_value(diagnostic.error_json()).expect("the error form encodes")
}

fn table_json(code: ErrorCode, message: Option<&str>) -> serde_json::Value {
    serde_json::json!({
        "category": code.category().as_str(),
        "code": code.as_str(),
        "message": message.unwrap_or(code.message()),
        "path": [],
        "details": {},
        "failure": null,
        "retry_safe": true,
    })
}

fn commit_class(failure: Option<CommitFailure>, otherwise: &'static str) -> &'static str {
    match failure {
        Some(CommitFailure::Rejected) => "CommitRejected",
        Some(CommitFailure::Conflict) => "CommitConflict",
        Some(CommitFailure::OutcomeUnknown) => "CommitOutcomeUnknown",
        None => otherwise,
    }
}

fn raise(class: &str, mut json: serde_json::Value) -> PyErr {
    integer_details(&mut json);
    Python::attach(|py| build(py, class, &json).unwrap_or_else(|error| error))
}

fn build(py: Python<'_>, class: &str, json: &serde_json::Value) -> PyResult<PyErr> {
    #[cfg(test)]
    install_test_package(py);
    let errors = py.import("type_bridge_core._errors")?;
    let kwargs = PyDict::new(py);
    for key in [
        "category",
        "code",
        "message",
        "path",
        "details",
        "retry_safe",
    ] {
        kwargs.set_item(PyString::new(py, key), pythonize(py, &json[key])?)?;
    }
    if let Some(failure) = json.get("failure").filter(|value| !value.is_null()) {
        let fields = pythonize(py, failure)?.cast_into::<PyDict>()?;
        kwargs.set_item(
            "failure",
            errors.getattr("Failure")?.call((), Some(&fields))?,
        )?;
    }
    let value = errors.getattr(class)?.call((), Some(&kwargs))?;
    Ok(PyErr::from_value(value))
}

/// Integer details travel as decimal strings so a JSON number never loses
/// precision; Python ints do not, so they become ints.
fn integer_details(json: &mut serde_json::Value) {
    let Some(details) = json
        .get_mut("details")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return;
    };
    for detail in details.values_mut() {
        let integer = matches!(
            detail.get("kind").and_then(serde_json::Value::as_str),
            Some("count" | "byte_count" | "signed" | "long")
        );
        let Some(text) = detail
            .get("value")
            .and_then(serde_json::Value::as_str)
            .filter(|_| integer)
        else {
            continue;
        };
        let number = text
            .parse::<u64>()
            .map(serde_json::Value::from)
            .or_else(|_| text.parse::<i64>().map(serde_json::Value::from));
        if let Ok(number) = number {
            detail["value"] = number;
        }
    }
}

/// Make `type_bridge_core` importable from this crate's unit tests: the
/// source package directory stands in for the installed package.
#[cfg(test)]
pub(crate) fn install_test_package(py: Python<'_>) {
    let modules = py.import("sys").unwrap().getattr("modules").unwrap();
    if modules.contains("type_bridge_core").unwrap() {
        return;
    }
    let package = PyModule::new(py, "type_bridge_core").unwrap();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../python/type_bridge_core");
    package
        .add("__path__", pyo3::types::PyList::new(py, [path]).unwrap())
        .unwrap();
    modules.set_item("type_bridge_core", package).unwrap();
}

/// Whether `error` is an instance of the `type_bridge_core._errors` class
/// named `class`.
#[cfg(test)]
pub(crate) fn is_instance(py: Python<'_>, error: &PyErr, class: &str) -> bool {
    install_test_package(py);
    let class = py
        .import("type_bridge_core._errors")
        .unwrap()
        .getattr(class)
        .unwrap();
    error.value(py).is_instance(&class).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use type_bridge_contract::sdk_diagnostic::SdkCommitFailureOutcome;

    #[test]
    fn commit_failures_raise_their_class_and_others_the_base() {
        crate::test_python::initialize();
        Python::attach(|py| {
            install_test_package(py);
            let errors = py.import("type_bridge_core._errors").unwrap();
            let unknown = sdk_error(&SdkExecutionDiagnostic::commit_failure(
                SdkCommitFailureOutcome::Unknown,
            ));
            let value = unknown.value(py);
            assert!(
                value
                    .is_instance(&errors.getattr("CommitOutcomeUnknown").unwrap())
                    .unwrap()
            );
            assert_eq!(
                value.getattr("code").unwrap().extract::<String>().unwrap(),
                "commit_outcome_unknown"
            );
            assert!(
                !value
                    .getattr("retry_safe")
                    .unwrap()
                    .extract::<bool>()
                    .unwrap()
            );
            let aborted = sdk_error(&SdkExecutionDiagnostic::commit_failure(
                SdkCommitFailureOutcome::DefinitelyAborted,
            ));
            assert!(
                aborted
                    .value(py)
                    .is_instance(&errors.getattr("CommitRejected").unwrap())
                    .unwrap()
            );
            let internal = sdk_error(&SdkExecutionDiagnostic::internal_failure());
            let value = internal.value(py);
            assert_eq!(value.get_type().name().unwrap(), "TypeBridgeError");
            assert_eq!(
                value
                    .getattr("category")
                    .unwrap()
                    .extract::<String>()
                    .unwrap(),
                "internal"
            );
            assert_eq!(
                value.str().unwrap().to_string(),
                "internal_failure: The operation failed inside the TypeBridge runtime"
            );
        });
    }
}
