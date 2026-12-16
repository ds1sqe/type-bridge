//! The interpreter and `type_bridge_core` package the unit tests run on.

use pyo3::prelude::*;
use pyo3::types::{PyList, PyModule};

/// Start Python for a unit test, with the stand-in package installed.
pub(crate) fn initialize() {
    crate::test_interpreter::initialize(install_package);
}

/// Install `type_bridge_core` before any test runs: the source package
/// directory as its `__path__`, so the pure-Python modules import, and the
/// native `Iid` the extension would export. The name is taken from the
/// start, so no test can import the source package's own `__init__` or an
/// extension built into that directory instead.
fn install_package(py: Python<'_>) {
    let package = PyModule::new(py, "type_bridge_core").unwrap();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../python/type_bridge_core");
    package
        .setattr("__path__", PyList::new(py, [path]).unwrap())
        .unwrap();
    package
        .setattr("Iid", py.get_type::<crate::iid::PyIid>())
        .unwrap();
    py.import("sys")
        .unwrap()
        .getattr("modules")
        .unwrap()
        .set_item("type_bridge_core", package)
        .unwrap();
}

#[test]
fn every_test_starts_python_through_the_test_interpreter() {
    fn scan(directory: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                scan(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs")
                && !path.ends_with("test_interpreter.rs")
                && std::fs::read_to_string(&path)
                    .unwrap()
                    .contains(concat!("Python::", "initialize()"))
            {
                found.push(path.display().to_string());
            }
        }
    }
    let mut found = Vec::new();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    scan(&root.join("src"), &mut found);
    scan(&root.join("tests"), &mut found);
    assert!(
        found.is_empty(),
        "start Python with test_python::initialize, not Python::initialize: {found:?}"
    );
}

#[test]
fn the_interpreter_is_the_linked_python_with_the_stand_in_package() {
    initialize();
    Python::attach(|py| {
        let sys = py.import("sys").unwrap();
        if let Some(home) = option_env!("TYPE_BRIDGE_CORE_TEST_PYTHON_HOME") {
            let base: String = sys.getattr("base_prefix").unwrap().extract().unwrap();
            assert_eq!(base, home);
        }
        let package = sys
            .getattr("modules")
            .unwrap()
            .get_item("type_bridge_core")
            .unwrap();
        assert!(
            package.getattr("__file__").is_err(),
            "the real package loaded"
        );
        assert!(
            package
                .getattr("Iid")
                .unwrap()
                .is(py.get_type::<crate::iid::PyIid>())
        );
        // Modules that need a matching stdlib build and the package's own
        // pure-Python modules import.
        for module in [
            "dataclasses",
            "decimal",
            "datetime",
            "type_bridge_core.write_result",
        ] {
            py.import(module).unwrap();
        }
    });
}
