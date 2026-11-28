//! The interpreter the unit tests run on.

use pyo3::prelude::*;

/// Start Python for a unit test.
pub(crate) fn initialize() {
    crate::test_interpreter::initialize(|_| {});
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
fn the_interpreter_is_the_linked_python() {
    initialize();
    Python::attach(|py| {
        let sys = py.import("sys").unwrap();
        if let Some(home) = option_env!("TYPE_BRIDGE_CORE_TEST_PYTHON_HOME") {
            let base: String = sys.getattr("base_prefix").unwrap().extract().unwrap();
            assert_eq!(base, home);
        }
        // Modules that need a stdlib of the same build as libpython.
        for module in ["dataclasses", "decimal", "datetime"] {
            py.import(module).unwrap();
        }
    });
}
