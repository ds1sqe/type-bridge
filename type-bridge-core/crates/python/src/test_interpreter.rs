//! Start a test binary's interpreter as the Python it links.
//!
//! Left alone, an embedded CPython takes its prefix and stdlib from
//! `PYTHONHOME`, else from the first `python3` on `PATH` and the `pyvenv.cfg`
//! beside it. That need not be the Python whose libpython the binary links:
//! with a virtualenv first on `PATH`, the stdlib of one build meets the
//! library of another and imports fail (`No module named '_opcode'`). The
//! build script records the linked interpreter; it starts here instead,
//! whatever `PATH`, `VIRTUAL_ENV` or `PYTHONHOME` say.
//!
//! The unit tests include this file as a module, the integration tests by
//! path.

use std::ffi::CString;
use std::sync::Once;

use pyo3::{Python, ffi};

/// Start the interpreter once and run `prepare` under the GIL before any
/// test uses it. Every test starts Python through this function.
pub(crate) fn initialize(prepare: fn(Python<'_>)) {
    static START: Once = Once::new();
    START.call_once(|| {
        configure();
        Python::initialize();
        Python::attach(prepare);
    });
}

// The limited API has no `PyConfig`; the legacy setters are its way to name
// the program and home before start-up.
// ponytail: deprecated since 3.11; if removed, use `PyConfig` once the tests build without abi3.
#[allow(deprecated)]
fn configure() {
    let (Some(python), Some(home)) = (
        option_env!("TYPE_BRIDGE_CORE_TEST_PYTHON"),
        option_env!("TYPE_BRIDGE_CORE_TEST_PYTHON_HOME"),
    ) else {
        return;
    };
    let python = CString::new(python).expect("the interpreter path has no NUL");
    let home = CString::new(home).expect("the interpreter home has no NUL");
    // SAFETY: nothing has started the interpreter (asserted), so the setters
    // apply. CPython keeps both decoded strings for the life of the process,
    // so they are never freed.
    unsafe {
        assert_eq!(
            ffi::Py_IsInitialized(),
            0,
            "Python started before test_interpreter::initialize",
        );
        let program = ffi::Py_DecodeLocale(python.as_ptr(), std::ptr::null_mut());
        let home = ffi::Py_DecodeLocale(home.as_ptr(), std::ptr::null_mut());
        assert!(
            !program.is_null() && !home.is_null(),
            "the interpreter paths should decode"
        );
        // An absolute program name skips the `PATH` search; an explicit home
        // overrides `PYTHONHOME`.
        ffi::Py_SetProgramName(program);
        ffi::Py_SetPythonHome(home);
    }
}
