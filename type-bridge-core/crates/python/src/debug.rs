//! Forward Rust debug records through Python logging without blocking the GIL.

use pyo3::prelude::*;
use pyo3::types::{PyAnyMethods, PyDict};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, TrySendError};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use type_bridge_orm::debug::DebugEvent;

enum Message {
    Record(DebugEvent),
    /// Answered once every message queued before it has been delivered.
    Flush(mpsc::SyncSender<()>),
}

/// This process's record queue; `None` before install, in perf-stages builds
/// and when the logging thread could not start. Only taken with the GIL held,
/// so a fork never copies it locked.
static QUEUE: Mutex<Option<mpsc::SyncSender<Message>>> = Mutex::new(None);

/// How long a flush waits with the GIL released before it checks for signals.
const FLUSH_SLICE: Duration = Duration::from_millis(100);

thread_local! {
    static LOGGING_THREAD: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn install(module: &Bound<'_, PyModule>) -> PyResult<()> {
    // Perf-stages builds keep subscriber ownership with their stage recorder.
    if cfg!(feature = "perf-stages") {
        return Ok(());
    }
    // Module init reruns on re-import; one logging thread serves the process.
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if INSTALLED.swap(true, Ordering::Relaxed) {
        return Ok(());
    }
    start();
    // The logging thread does not survive fork, so a child starts its own.
    // Windows has no fork and no hook for it.
    let os = module.py().import("os")?;
    let Some(register) = os.getattr_opt("register_at_fork")? else {
        return Ok(());
    };
    let hooks = PyDict::new(module.py());
    hooks.set_item(
        "after_in_child",
        wrap_pyfunction!(_debug_restart_after_fork, module)?,
    )?;
    register.call((), Some(&hooks))?;
    Ok(())
}

/// Start a logging thread and route records to it; called with the GIL held.
fn start() {
    // Logging must never hold up a transaction or await a GIL held by its caller.
    let (send, receive) = mpsc::sync_channel::<Message>(1024);
    let started = std::thread::Builder::new()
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
        .is_ok();
    let send = started.then_some(send);
    type_bridge_orm::debug::set_listener(send.clone().map(|records| {
        Arc::new(move |event: &DebugEvent| {
            let _ = records.try_send(Message::Record(event.clone()));
        }) as type_bridge_orm::debug::DebugListener
    }));
    *QUEUE.lock().unwrap_or_else(PoisonError::into_inner) = send;
}

/// `os.register_at_fork(after_in_child=...)`: the child has only the forking
/// thread, so the queue copied from the parent has no consumer.
#[pyfunction]
fn _debug_restart_after_fork() {
    LOGGING_THREAD.with(|flag| flag.set(false));
    start();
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
    let Some(queue) = QUEUE.lock().unwrap_or_else(PoisonError::into_inner).clone() else {
        return Ok(());
    };
    let (done, finished) = mpsc::sync_channel(1);
    py.detach(move || {
        let mut marker = Some(Message::Flush(done));
        // Wait in slices so a signal such as Ctrl-C interrupts between them.
        while !flush_slice(&queue, &mut marker, &finished) {
            Python::attach(|py| py.check_signals())?;
        }
        Ok(())
    })
}

/// Queue the marker unless already queued, then wait for its answer, for at
/// most one slice; true once the flush is complete.
fn flush_slice(
    queue: &mpsc::SyncSender<Message>,
    marker: &mut Option<Message>,
    finished: &mpsc::Receiver<()>,
) -> bool {
    let deadline = Instant::now() + FLUSH_SLICE;
    while let Some(message) = marker.take() {
        match queue.try_send(message) {
            Ok(()) => {}
            // A stopped logging thread leaves nothing to deliver.
            Err(TrySendError::Disconnected(_)) => return true,
            // Never dropped: wait for room instead.
            Err(TrySendError::Full(message)) => {
                *marker = Some(message);
                if Instant::now() >= deadline {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
    // Answered, or disconnected: the logging thread stopped with it unanswered.
    !matches!(
        finished.recv_timeout(deadline.saturating_duration_since(Instant::now())),
        Err(RecvTimeoutError::Timeout)
    )
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(_debug_flush, module)?)
}
