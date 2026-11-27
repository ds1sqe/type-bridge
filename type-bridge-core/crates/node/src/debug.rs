//! Thread-safe host logging callback and its flush barrier.
use napi::bindgen_prelude::*;
use napi::threadsafe_function::{
    ThreadsafeCallContext, ThreadsafeFunction, ThreadsafeFunctionCallMode,
};
use napi_derive::napi;
use std::sync::{Arc, Mutex, PoisonError};

type Flushed = napi::JsDeferred<(), fn(Env) -> napi::Result<()>>;

/// A pending flush promise, settled by whichever comes first: its marker
/// running, a refused marker, or the listener's env exiting with it queued.
type Slot = Arc<Mutex<Option<Flushed>>>;

fn settle(slot: &Slot) {
    let flushed = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(flushed) = flushed {
        flushed.resolve(|_| Ok(()));
    }
}

enum Item {
    Record(String),
    /// Settled on the JS thread once every item queued before it has run.
    Flush(Slot),
}

struct Listener {
    /// The JS callback receives `null` for a flush marker.
    queue: ThreadsafeFunction<Item, (), Option<String>, Status, false, true>,
    /// Flushes queued on `queue`; an exiting env drops its queue unrun.
    flushes: Mutex<Vec<Slot>>,
}

/// The listener `flushDebug` marks; changed only together with the ORM
/// listener, under this lock.
static CURRENT: Mutex<Option<Arc<Listener>>> = Mutex::new(None);

/// Set the debug listener, receiving structured JSON records (`null` marks a
/// flush and carries no record); null clears it.
#[napi(js_name = "setDebugListener")]
pub fn set_debug_listener(
    env: Env,
    callback: Option<Function<'_, Option<String>, ()>>,
) -> napi::Result<()> {
    let listener = match callback {
        Some(callback) => {
            let listener = Arc::new(Listener {
                queue: callback
                    .build_threadsafe_function::<Item>()
                    .callee_handled::<false>()
                    .weak::<true>()
                    // Synchronous JS calls cannot drain callbacks until native work returns.
                    .max_queue_size::<0>()
                    .build_callback(|context: ThreadsafeCallContext<Item>| {
                        Ok(match context.value {
                            Item::Record(json) => Some(json),
                            Item::Flush(slot) => {
                                settle(&slot);
                                None
                            }
                        })
                    })?,
                flushes: Mutex::new(Vec::new()),
            });
            // ponytail: one hook per call lives until its env exits; remove it
            // on replacement if listeners ever churn.
            env.add_env_cleanup_hook(Arc::clone(&listener), |listener| retire(&listener))?;
            Some(listener)
        }
        None => None,
    };
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    type_bridge_orm::debug::set_listener(listener.clone().map(|listener| {
        Arc::new(move |event: &type_bridge_orm::debug::DebugEvent| {
            if let Ok(json) = serde_json::to_string(event) {
                let _ = listener
                    .queue
                    .call(Item::Record(json), ThreadsafeFunctionCallMode::NonBlocking);
            }
        }) as type_bridge_orm::debug::DebugListener
    }));
    *current = listener;
    Ok(())
}

/// The listener's env (a worker, say) is exiting and will never run its
/// queue: stop forwarding to it and settle the flushes waiting on it.
fn retire(listener: &Arc<Listener>) {
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    if current
        .as_ref()
        .is_some_and(|current| Arc::ptr_eq(current, listener))
    {
        type_bridge_orm::debug::set_listener(None);
        *current = None;
    }
    drop(current);
    let flushes = std::mem::take(
        &mut *listener
            .flushes
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    );
    flushes.iter().for_each(settle);
}

/// Resolve once every debug record queued before the call has reached the
/// current listener; at once without a listener. The pending promise keeps
/// the event loop alive, which the weak record queue does not.
#[napi(js_name = "flushDebug", ts_return_type = "Promise<void>")]
pub fn flush_debug(env: Env) -> napi::Result<Object<'static>> {
    let (deferred, promise) = env.create_deferred::<(), fn(Env) -> napi::Result<()>>()?;
    let slot: Slot = Arc::new(Mutex::new(Some(deferred)));
    let current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    let queued = current.as_ref().is_some_and(|listener| {
        let mut flushes = listener
            .flushes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        flushes.retain(|slot| {
            slot.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some()
        });
        flushes.push(Arc::clone(&slot));
        drop(flushes);
        // A closing queue refuses the marker and will run nothing more.
        listener.queue.call(
            Item::Flush(Arc::clone(&slot)),
            ThreadsafeFunctionCallMode::NonBlocking,
        ) == Status::Ok
    });
    drop(current);
    if !queued {
        settle(&slot);
    }
    Ok(Object::from_raw(env.raw(), promise.raw()))
}

#[napi_derive::module_init]
fn initialize_debug_fallback() {
    type_bridge_orm::debug::init();
}
