//! Forward Rust debug records through Python logging without blocking the GIL.

use pyo3::prelude::*;
use pyo3::types::PyAnyMethods;
use std::cell::Cell;
use std::sync::{Arc, OnceLock, mpsc};

use type_bridge_orm::debug::DebugEvent;

enum Message {
    Record(DebugEvent),
    /// Answered once every message queued before it has been delivered.
    Flush(mpsc::SyncSender<()>),
}

/// The record queue; `None` when the logging thread could not start.
static QUEUE: OnceLock<Option<mpsc::SyncSender<Message>>> = OnceLock::new();

thread_local! {
    static LOGGING_THREAD: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn install() {
    // Perf-stages builds keep subscriber ownership with their stage recorder.
    if cfg!(feature = "perf-stages") {
        return;
    }
    QUEUE.get_or_init(|| {
        // Logging must never hold up a transaction or await a GIL held by its caller.
        let (send, receive) = mpsc::sync_channel::<Message>(1024);
        std::thread::Builder::new()
            .name("type-bridge-logging".into())
            .spawn(move || {
                LOGGING_THREAD.with(|flag| flag.set(true));
                while let Ok(message) = receive.recv() {
                    match message {
                        Message::Flush(done) => {
                            let _ = done.send(());
                        }
                        Message::Record(event) => {
                            if !deliver(&event) {
                                break;
                            }
                        }
                    }
                }
            })
            .ok()?;
        let records = send.clone();
        type_bridge_orm::debug::set_listener(Some(Arc::new(move |event| {
            let _ = records.try_send(Message::Record(event.clone()));
        })));
        Some(send)
    });
}

/// Hand one record to `logging`; false once the interpreter is gone.
fn deliver(event: &DebugEvent) -> bool {
    Python::try_attach(|py| {
        let result = (|| -> PyResult<()> {
            let logger = py
                .import("logging")?
                .call_method1("getLogger", (&event.target,))?;
            let level = match event.level.as_str() {
                "ERROR" => 40,
                "WARN" => 30,
                "INFO" => 20,
                "TRACE" => 5,
                _ => 10,
            };
            let json = serde_json::to_string(event).unwrap_or_default();
            if !logger.call_method0("hasHandlers")?.extract::<bool>()?
                && std::env::var_os("RUST_LOG").is_some()
            {
                eprintln!("{json}");
            } else {
                logger.call_method1("log", (level, json))?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            error.write_unraisable(py, None);
        }
    })
    .is_some()
}

/// `type_bridge_core._debug_flush()`: return once every debug record queued
/// before the call has been handed to `logging`. `type_bridge.debug.flush`
/// is its public surface.
#[pyfunction]
fn _debug_flush(py: Python<'_>) -> PyResult<()> {
    if LOGGING_THREAD.with(Cell::get) {
        return Err(pyo3::exceptions::PyRuntimeError::new_err(
            "type_bridge.debug.flush() cannot run in a handler of a TypeBridge debug record",
        ));
    }
    let Some(Some(queue)) = QUEUE.get() else {
        return Ok(());
    };
    let (done, finished) = mpsc::sync_channel(1);
    py.detach(move || {
        // A stopped logging thread drops the marker unanswered: nothing is left to deliver.
        if queue.send(Message::Flush(done)).is_ok() {
            let _ = finished.recv();
        }
    });
    Ok(())
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(_debug_flush, module)?)
}
