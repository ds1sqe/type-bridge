//! Thread-safe host logging callback and its flush barrier.
use napi::bindgen_prelude::*;
use napi::threadsafe_function::{
    ThreadsafeCallContext, ThreadsafeFunction, ThreadsafeFunctionCallMode,
};
use napi_derive::napi;
use std::sync::{Arc, Mutex, PoisonError};

type Flushed = napi::JsDeferred<(), fn(Env) -> napi::Result<()>>;

enum Item {
    Record(String),
    /// Resolved on the JS thread once every item queued before it has run.
    /// `JsDeferred` is `Send` only; the mutex makes the shared listener `Sync`.
    Flush(Mutex<Flushed>),
}

/// The JS callback receives `null` for a flush marker.
type Listener = ThreadsafeFunction<Item, (), Option<String>, Status, false, true>;

/// The listener `flushDebug` marks, replaced together with the ORM listener.
static CURRENT: Mutex<Option<Arc<Listener>>> = Mutex::new(None);

/// Set the debug listener, receiving structured JSON records (`null` marks a
/// flush and carries no record); null clears it.
#[napi(js_name = "setDebugListener")]
pub fn set_debug_listener(callback: Option<Function<'_, Option<String>, ()>>) -> napi::Result<()> {
    let listener = match callback {
        Some(callback) => Some(Arc::new(
            callback
                .build_threadsafe_function::<Item>()
                .callee_handled::<false>()
                .weak::<true>()
                // Synchronous JS calls cannot drain callbacks until native work returns.
                .max_queue_size::<0>()
                .build_callback(|context: ThreadsafeCallContext<Item>| {
                    Ok(match context.value {
                        Item::Record(json) => Some(json),
                        Item::Flush(flushed) => {
                            flushed
                                .into_inner()
                                .unwrap_or_else(PoisonError::into_inner)
                                .resolve(|_| Ok(()));
                            None
                        }
                    })
                })?,
        )),
        None => None,
    };
    type_bridge_orm::debug::set_listener(listener.clone().map(|listener| {
        Arc::new(move |event: &type_bridge_orm::debug::DebugEvent| {
            if let Ok(json) = serde_json::to_string(event) {
                let _ = listener.call(Item::Record(json), ThreadsafeFunctionCallMode::NonBlocking);
            }
        }) as type_bridge_orm::debug::DebugListener
    }));
    *CURRENT.lock().unwrap_or_else(PoisonError::into_inner) = listener;
    Ok(())
}

/// Resolve once every debug record queued before the call has reached the
/// current listener; at once without a listener. The pending promise keeps
/// the event loop alive, which the weak record queue does not.
#[napi(js_name = "flushDebug", ts_return_type = "Promise<void>")]
pub fn flush_debug(env: Env) -> napi::Result<Object<'static>> {
    let (deferred, promise) = env.create_deferred::<(), fn(Env) -> napi::Result<()>>()?;
    match CURRENT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        Some(listener) => {
            // A closing environment drops the marker; its promise no longer matters.
            let _ = listener.call(
                Item::Flush(Mutex::new(deferred)),
                ThreadsafeFunctionCallMode::NonBlocking,
            );
        }
        None => deferred.resolve(|_| Ok(())),
    }
    Ok(Object::from_raw(env.raw(), promise.raw()))
}

#[napi_derive::module_init]
fn initialize_debug_fallback() {
    type_bridge_orm::debug::init();
}
