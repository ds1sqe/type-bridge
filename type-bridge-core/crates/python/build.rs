//! Bind the test binaries' embedded interpreter to the Python PyO3 links.
//!
//! PyO3 resolves one interpreter at build time (`PYO3_PYTHON`, the active
//! virtualenv, or `python` on `PATH`) and links its libpython. At run time
//! the loader and CPython each look for Python again: the loader by soname,
//! CPython from `PYTHONHOME` or the first `python3` on `PATH`. This script
//! records that interpreter so `src/test_interpreter.rs` starts the tests on
//! it, and adds an rpath so the loader finds its library.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    pyo3_build_config::add_libpython_rpath_link_args();
    // Extension builds carry no executable; only linked test binaries embed
    // an interpreter.
    let Some(python) = pyo3_build_config::get().executable() else {
        return;
    };
    let output = Command::new(python)
        .args(["-I", "-c", "import sys; print(sys.base_prefix, end='')"])
        .output()
        .unwrap_or_else(|error| panic!("{python} should report its base prefix: {error}"));
    assert!(
        output.status.success(),
        "{python} should report its base prefix: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let home = String::from_utf8(output.stdout).expect("the base prefix should be UTF-8");
    println!("cargo:rustc-env=TYPE_BRIDGE_CORE_TEST_PYTHON={python}");
    println!("cargo:rustc-env=TYPE_BRIDGE_CORE_TEST_PYTHON_HOME={home}");
}
