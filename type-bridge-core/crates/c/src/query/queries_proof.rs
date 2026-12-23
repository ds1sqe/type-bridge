//! The C leg of the SDK queries proof: cancellation and a signed remote
//! failure, observed on step statements through the public ABI.

use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use sha2::{Digest as _, Sha256};
use type_bridge_contract::capability::CapabilityId;
use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticPath, DiagnosticPathSegment};
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::query_plan::query_plan_capability_vocabulary;
use type_bridge_contract::query_remote::{
    CAP_QUERY_REMOTE_ANSWER_DIMENSIONS, CAP_QUERY_REMOTE_STAGED, RemoteCapabilities,
    RemoteExecutorBinding, StagedAnswer, StagedOutcome, StagedReply, StagedRequest,
};
use type_bridge_contract::schema::DeclaredSchema;
use type_bridge_core_lib::version::Version;
use type_bridge_orm::remote_signing::RemoteReplySigningKey;
use type_bridge_orm::session::StagedTransport;
use type_bridge_orm::session::backend::{
    AnswerLimits, BoundedAnswerReader, BoxFuture, DriverBackend, GivenRowsSpec, QueryResult,
    TransactionOps,
};
use type_bridge_orm::{
    OrmError, ProxyQueryConnection, QueryExecutionResourceLimits, QueryTargetError, TxType,
};

use super::proxy_connection::{
    type_bridge_proxy_connection_close, type_bridge_proxy_connection_with_cancellation,
};
use super::*;
use crate::abi::TypeBridgeSchemaPackage;
use crate::execution_diagnostic::{
    TypeBridgeExecutionDiagnosticCategory, TypeBridgeExecutionDiagnosticDetailViewV1,
    TypeBridgeExecutionDiagnosticPathKind, TypeBridgeExecutionDiagnosticPathViewV1,
    TypeBridgeExecutionDiagnosticViewV1, type_bridge_execution_diagnostics_close,
    type_bridge_execution_diagnostics_detail_get_v1,
    type_bridge_execution_diagnostics_detail_list_count,
    type_bridge_execution_diagnostics_detail_list_get,
    type_bridge_execution_diagnostics_detail_signed, type_bridge_execution_diagnostics_get_v1,
    type_bridge_execution_diagnostics_path_get_v1,
};
use crate::plan_builder::TypeBridgePlanBuilder;
use crate::plan_builder::steps::tests::people;
use crate::plan_builder::steps::{
    TYPE_BRIDGE_PLAN_STEP_COUNT, TypeBridgePlanStep, type_bridge_database_read,
    type_bridge_proxy_connection_read,
};
use crate::plan_results::rows::TypeBridgeRowsResult;
use crate::runtime::TypeBridgeDatabase;
use crate::runtime::{
    type_bridge_cancellation_close, type_bridge_cancellation_open,
    type_bridge_cancellation_request, type_bridge_database_close,
    type_bridge_database_with_cancellation,
};
use crate::test_support::package;

/// What one step COUNT read answered: its status, the first diagnostic's
/// category and code, and whether a result was published.
struct Answer {
    status: TypeBridgeStatus,
    category: &'static str,
    code: String,
    partial_result: bool,
}

fn category(value: TypeBridgeExecutionDiagnosticCategory) -> &'static str {
    match value {
        TypeBridgeExecutionDiagnosticCategory::Cancelled => "cancelled",
        TypeBridgeExecutionDiagnosticCategory::Provider => "provider",
        other => panic!("unexpected proof diagnostic category {other:?}"),
    }
}

unsafe fn text(view: TypeBridgeByteView) -> String {
    // SAFETY: callers pass a view borrowed from a live diagnostics handle.
    let bytes = unsafe { std::slice::from_raw_parts(view.data, view.length) };
    String::from_utf8(bytes.to_vec()).expect("diagnostic text is UTF-8")
}

/// The first diagnostic's view; the handle stays open.
unsafe fn first(
    diagnostics: *const TypeBridgeExecutionDiagnostics,
) -> TypeBridgeExecutionDiagnosticViewV1 {
    let mut view = MaybeUninit::uninit();
    // SAFETY: a live handle and one writable view.
    unsafe {
        assert_eq!(
            type_bridge_execution_diagnostics_get_v1(diagnostics, 0, view.as_mut_ptr()),
            TypeBridgeStatus::Ok
        );
        view.assume_init()
    }
}

/// Read the COUNT of every person through `read`, which fires the step.
fn count_people(
    package: &TypeBridgeSchemaPackage,
    read: impl FnOnce(
        *mut TypeBridgePlanBuilder,
        &TypeBridgePlanStep,
        &mut *mut TypeBridgeRowsResult,
        &mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus,
) -> Answer {
    let (mut builder, rows) = people(package);
    let (mut out, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
    let status = read(&mut *builder, &rows, &mut out, &mut diagnostics);
    let partial_result = !out.is_null();
    // SAFETY: a failed read published a live diagnostics handle, closed here.
    let (category, code) = unsafe {
        let view = first(diagnostics);
        let answer = (category(view.category), text(view.code));
        type_bridge_execution_diagnostics_close(&mut diagnostics);
        answer
    };
    Answer {
        status,
        category,
        code,
        partial_result,
    }
}

fn open_cancellation() -> *mut TypeBridgeCancellation {
    let mut cancellation = ptr::null_mut();
    // SAFETY: one writable slot.
    assert_eq!(
        unsafe { type_bridge_cancellation_open(&mut cancellation) },
        TypeBridgeStatus::Ok
    );
    cancellation
}

/// Request `cancellation` from another thread once `ready` holds.
fn request_when(
    cancellation: *mut TypeBridgeCancellation,
    ready: impl Fn() -> bool + Send + 'static,
) -> std::thread::JoinHandle<TypeBridgeStatus> {
    let signal = cancellation as usize;
    std::thread::spawn(move || {
        while !ready() {
            std::thread::yield_now();
        }
        // SAFETY: the cancellation outlives the requester, which is joined.
        unsafe { type_bridge_cancellation_request(signal as *const TypeBridgeCancellation) }
    })
}

/// A TypeDB provider whose statements stay pending until the call's
/// cancellation wakes them, as a real driver's do.
#[derive(Default)]
struct Provider {
    opens: AtomicUsize,
    queries: AtomicUsize,
}

struct Backend(Arc<Provider>);
struct Transaction(Arc<Provider>);

impl DriverBackend for Backend {
    fn open_transaction(
        &self,
        _database: &str,
        _tx_type: TxType,
    ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
        self.0.opens.fetch_add(1, Ordering::AcqRel);
        let provider = Arc::clone(&self.0);
        Box::pin(async move { Ok(Box::new(Transaction(provider)) as Box<dyn TransactionOps>) })
    }

    fn is_open(&self) -> bool {
        true
    }

    fn server_version(&self) -> Option<Version> {
        Some(Version::new(3, 16, 0))
    }
}

impl TransactionOps for Transaction {
    fn query(&mut self, _typeql: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        panic!("step statements are bounded")
    }

    fn query_materialized_bounded<'a>(
        &'a mut self,
        _typeql: &'a str,
        _rows: Option<GivenRowsSpec>,
        limits: AnswerLimits,
        _canonical: bool,
        _statement_display: Option<&'a str>,
    ) -> BoxFuture<'a, Result<QueryResult, OrmError>> {
        self.0.queries.fetch_add(1, Ordering::AcqRel);
        Box::pin(async move {
            limits.answer.cancellation.cancelled().await;
            BoundedAnswerReader::new(limits.answer)
                .check_before_read()
                .map(|()| unreachable!("the statement was cancelled"))
        })
    }

    fn commit(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        Box::pin(async { Ok(()) })
    }

    fn rollback(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        Box::pin(async { Ok(()) })
    }

    fn close(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        Box::pin(async { Ok(()) })
    }
}

/// A step COUNT read on a database handle derived with `cancellation`.
fn direct_count(
    package: &TypeBridgeSchemaPackage,
    provider: &Arc<Provider>,
    cancellation: *mut TypeBridgeCancellation,
) -> Answer {
    let database = TypeBridgeDatabase::from_test_database(
        Arc::clone(package.state()),
        crate::runtime::test_orm_database(Box::new(Backend(Arc::clone(provider))), "sdk", None),
    );
    let (mut derived, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: live handles and writable slots; the derived handle is closed here.
    unsafe {
        assert_eq!(
            type_bridge_database_with_cancellation(
                &database,
                cancellation,
                &mut derived,
                &mut diagnostics
            ),
            TypeBridgeStatus::Ok
        );
        let answer = count_people(package, |builder, rows, out, diagnostics| {
            type_bridge_database_read(
                derived,
                builder,
                rows,
                1,
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                out,
                diagnostics,
            )
        });
        assert_eq!(
            type_bridge_database_close(&mut derived, &mut diagnostics),
            TypeBridgeStatus::Ok
        );
        answer
    }
}

fn observe_direct_cancellation() -> serde_json::Value {
    let package = package("queryproofdirect");

    let provider = Arc::new(Provider::default());
    let cancellation = open_cancellation();
    // SAFETY: a live cancellation.
    assert_eq!(
        unsafe { type_bridge_cancellation_request(cancellation) },
        TypeBridgeStatus::Ok
    );
    let pre_dispatch = direct_count(&package, &provider, cancellation);
    let provider_calls =
        provider.opens.load(Ordering::Acquire) + provider.queries.load(Ordering::Acquire);
    assert_eq!(pre_dispatch.status, TypeBridgeStatus::Cancelled);
    assert_eq!(provider_calls, 0);

    let provider = Arc::new(Provider::default());
    let mut cancellation = cancellation;
    // SAFETY: the owner slot holds a live cancellation.
    unsafe { type_bridge_cancellation_close(&mut cancellation) };
    let cancellation = open_cancellation();
    let pending = Arc::clone(&provider);
    let requester = request_when(cancellation, move || {
        pending.queries.load(Ordering::Acquire) == 1
    });
    let in_flight = direct_count(&package, &provider, cancellation);
    let provider_await_woken = requester.join().unwrap() == TypeBridgeStatus::Ok
        && in_flight.status == TypeBridgeStatus::Cancelled;
    assert_eq!(provider.opens.load(Ordering::Acquire), 1);
    let mut cancellation = cancellation;
    // SAFETY: the owner slot holds a live cancellation.
    unsafe { type_bridge_cancellation_close(&mut cancellation) };

    serde_json::json!({
        "in_flight": {
            "category": in_flight.category,
            "code": in_flight.code,
            "partial_result": in_flight.partial_result,
            "provider_await_woken": provider_await_woken,
        },
        "pre_dispatch": {
            "category": pre_dispatch.category,
            "code": pre_dispatch.code,
            "partial_result": pre_dispatch.partial_result,
            "provider_calls": provider_calls,
        },
    })
}

/// A proxy that answers each exchange with a reply signed by its key: a
/// COUNT of 7, or `failure`.
struct Proxy {
    schema: DeclaredSchema,
    contract: RemoteCapabilities,
    advertisement: Vec<u8>,
    signer: RemoteReplySigningKey,
    failure: Option<Diagnostic>,
    /// Answer every exchange after the first with the first reply's bytes.
    replay: bool,
    /// Requested once a reply is made: the caller cancels after the proxy
    /// answered (0 for none).
    cancel_after_reply: usize,
    /// Every request received; a pending proxy never replies to one.
    pending: bool,
    requests: AtomicUsize,
    replies: Mutex<Vec<Vec<u8>>>,
}

impl Proxy {
    fn new(package: &TypeBridgeSchemaPackage, seed: u8) -> Self {
        let signer = RemoteReplySigningKey::from_secret_bytes([seed; 32]);
        let mut capabilities = query_plan_capability_vocabulary();
        for capability in [CAP_QUERY_REMOTE_STAGED, CAP_QUERY_REMOTE_ANSWER_DIMENSIONS] {
            capabilities.insert(CapabilityId::new(capability).unwrap());
        }
        let contract = RemoteCapabilities::new(
            capabilities,
            RemoteExecutorBinding::new("c-queries-proof-proxy", format!("epoch-{seed:011}"))
                .unwrap(),
            signer.public_key(),
        );
        Self {
            schema: package.state()._authority.declared_schema().clone(),
            advertisement: contract.encode().unwrap(),
            contract,
            signer,
            failure: None,
            replay: false,
            cancel_after_reply: 0,
            pending: false,
            requests: AtomicUsize::new(0),
            replies: Mutex::new(Vec::new()),
        }
    }

    fn reply(&self, bytes: &[u8]) -> Vec<u8> {
        let mut replies = self.replies.lock().unwrap();
        let reply = match replies.first() {
            Some(first) if self.replay => first.clone(),
            _ => {
                let request = StagedRequest::decode(bytes, &self.schema, &self.contract).unwrap();
                let (outcome, answers) = match &self.failure {
                    Some(failure) => (
                        StagedOutcome::Failed {
                            diagnostic: type_bridge_orm::lower_remote_query_diagnostic(
                                failure.clone(),
                            ),
                        },
                        vec![],
                    ),
                    None => (
                        StagedOutcome::Committed,
                        vec![StagedAnswer::Count { value: 7 }],
                    ),
                };
                StagedReply::new(&request, outcome, answers)
                    .unwrap()
                    .encode_signed(&request, &self.contract, &self.signer)
                    .unwrap()
            }
        };
        replies.push(reply.clone());
        reply
    }
}

impl StagedTransport for Proxy {
    fn staged_capabilities(&self) -> BoxFuture<'_, Result<Vec<u8>, QueryTargetError>> {
        panic!("the advertisement is pinned")
    }

    fn exchange_staged<'a>(
        &'a self,
        bytes: &'a [u8],
    ) -> BoxFuture<'a, Result<Vec<u8>, QueryTargetError>> {
        self.requests.fetch_add(1, Ordering::AcqRel);
        if self.pending {
            return Box::pin(std::future::pending());
        }
        let reply = self.reply(bytes);
        if self.cancel_after_reply != 0 {
            // SAFETY: the test keeps the cancellation live across the read.
            unsafe {
                type_bridge_cancellation_request(
                    self.cancel_after_reply as *const TypeBridgeCancellation,
                )
            };
        }
        Box::pin(async move { Ok(reply) })
    }
}

/// A step COUNT read over `proxy`, on a handle derived with `cancellation`
/// when one is given.
fn proxy_count(
    package: &TypeBridgeSchemaPackage,
    proxy: &Arc<Proxy>,
    cancellation: *mut TypeBridgeCancellation,
) -> Answer {
    let connection = ProxyQueryConnection::with_exchange(
        proxy.advertisement.clone(),
        remote_authority(package.state()).unwrap().0,
        QueryExecutionResourceLimits::default(),
    )
    .unwrap()
    .with_staged_transport(Arc::clone(proxy) as Arc<dyn StagedTransport>);
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let connection = TypeBridgeProxyConnection::new(
        Arc::clone(package.state()),
        connection,
        Default::default(),
        runtime,
    );
    let (mut derived, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: live handles and writable slots; the derived handle is closed here.
    unsafe {
        let handle: *const TypeBridgeProxyConnection = if cancellation.is_null() {
            &connection
        } else {
            assert_eq!(
                type_bridge_proxy_connection_with_cancellation(
                    &connection,
                    cancellation,
                    &mut derived,
                    &mut diagnostics,
                ),
                TypeBridgeStatus::Ok
            );
            derived
        };
        let answer = count_people(package, |builder, rows, out, diagnostics| {
            type_bridge_proxy_connection_read(
                handle,
                builder,
                rows,
                1,
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                out,
                diagnostics,
            )
        });
        if !derived.is_null() {
            assert_eq!(
                type_bridge_proxy_connection_close(&mut derived),
                TypeBridgeStatus::Ok
            );
        }
        answer
    }
}

fn observe_remote_cancellation() -> serde_json::Value {
    let package = package("queryproofremote");

    let mut cancellation = open_cancellation();
    // SAFETY: a live cancellation.
    assert_eq!(
        unsafe { type_bridge_cancellation_request(cancellation) },
        TypeBridgeStatus::Ok
    );
    let proxy = Arc::new(Proxy::new(&package, 0x71));
    let before_exchange = proxy_count(&package, &proxy, cancellation);
    let before_exchange_count = proxy.requests.load(Ordering::Acquire);
    assert_eq!(before_exchange.status, TypeBridgeStatus::Cancelled);
    // SAFETY: the owner slot holds a live cancellation.
    unsafe { type_bridge_cancellation_close(&mut cancellation) };

    let mut cancellation = open_cancellation();
    let proxy = Arc::new(Proxy {
        cancel_after_reply: cancellation as usize,
        ..Proxy::new(&package, 0x72)
    });
    let after_reply = proxy_count(&package, &proxy, cancellation);
    let after_reply_count = proxy.requests.load(Ordering::Acquire);
    let server_answered = proxy.replies.lock().unwrap().len() == 1;
    assert_eq!(after_reply.status, TypeBridgeStatus::Cancelled);
    // SAFETY: the owner slot holds a live cancellation.
    unsafe { type_bridge_cancellation_close(&mut cancellation) };

    let mut cancellation = open_cancellation();
    let proxy = Arc::new(Proxy {
        pending: true,
        ..Proxy::new(&package, 0x73)
    });
    let sent = Arc::clone(&proxy);
    let requester = request_when(cancellation, move || {
        sent.requests.load(Ordering::Acquire) == 1
    });
    let aborted = proxy_count(&package, &proxy, cancellation);
    let caller_transport_abort_supported = requester.join().unwrap() == TypeBridgeStatus::Ok
        && aborted.status == TypeBridgeStatus::Cancelled
        && aborted.code == "provider_cancelled"
        && proxy.requests.load(Ordering::Acquire) == 1;
    // SAFETY: the owner slot holds a live cancellation.
    unsafe { type_bridge_cancellation_close(&mut cancellation) };

    serde_json::json!({
        "before_exchange": {
            "category": before_exchange.category,
            "code": before_exchange.code,
            "exchange_count": before_exchange_count,
            "partial_result": before_exchange.partial_result,
        },
        // Cancelled after the proxy's reply arrived, before it was read.
        "after_reply": {
            "category": after_reply.category,
            "code": after_reply.code,
            "exchange_count": after_reply_count,
            "partial_result": after_reply.partial_result,
        },
        "caller_transport_abort_supported": caller_transport_abort_supported,
        "server_exchange_cancelled_after_send": !server_answered,
    })
}

/// The signed failure's path and typed details, as the diagnostic shows them.
unsafe fn path_and_details(
    diagnostics: *const TypeBridgeExecutionDiagnostics,
    view: &TypeBridgeExecutionDiagnosticViewV1,
) -> (
    Vec<serde_json::Value>,
    serde_json::Map<String, serde_json::Value>,
) {
    let mut path = Vec::new();
    for index in 0..view.path_count {
        let mut segment = MaybeUninit::<TypeBridgeExecutionDiagnosticPathViewV1>::uninit();
        // SAFETY: a live handle, an index below its count and one writable view.
        let segment = unsafe {
            assert_eq!(
                type_bridge_execution_diagnostics_path_get_v1(
                    diagnostics,
                    0,
                    index,
                    segment.as_mut_ptr()
                ),
                TypeBridgeStatus::Ok
            );
            segment.assume_init()
        };
        path.push(match segment.kind {
            TypeBridgeExecutionDiagnosticPathKind::ContractField => {
                serde_json::json!({"kind": "contract_field", "value": unsafe { text(segment.primary) }})
            }
            TypeBridgeExecutionDiagnosticPathKind::Index => {
                serde_json::json!({"kind": "index", "value": segment.index})
            }
            TypeBridgeExecutionDiagnosticPathKind::ContractIdentity => {
                serde_json::json!({"kind": "contract_identity", "value": unsafe { text(segment.primary) }})
            }
            other => panic!("unexpected proof diagnostic path {other:?}"),
        });
    }
    let mut details = serde_json::Map::new();
    for index in 0..view.detail_count {
        let mut detail = MaybeUninit::<TypeBridgeExecutionDiagnosticDetailViewV1>::uninit();
        // SAFETY: a live handle, an index below its count and writable slots.
        let (key, value) = unsafe {
            assert_eq!(
                type_bridge_execution_diagnostics_detail_get_v1(
                    diagnostics,
                    0,
                    index,
                    detail.as_mut_ptr()
                ),
                TypeBridgeStatus::Ok
            );
            let detail = detail.assume_init();
            let key = text(detail.key);
            let value = match key.as_str() {
                "attempt" => {
                    let mut value = 0_i64;
                    assert_eq!(
                        type_bridge_execution_diagnostics_detail_signed(
                            diagnostics,
                            0,
                            index,
                            &mut value
                        ),
                        TypeBridgeStatus::Ok
                    );
                    serde_json::json!({"kind": "signed", "value": value.to_string()})
                }
                "expected" => {
                    let mut count = 0;
                    assert_eq!(
                        type_bridge_execution_diagnostics_detail_list_count(
                            diagnostics,
                            0,
                            index,
                            &mut count
                        ),
                        TypeBridgeStatus::Ok
                    );
                    let values = (0..count)
                        .map(|item| {
                            let mut value = TypeBridgeByteView {
                                data: ptr::null(),
                                length: 0,
                            };
                            assert_eq!(
                                type_bridge_execution_diagnostics_detail_list_get(
                                    diagnostics,
                                    0,
                                    index,
                                    item,
                                    &mut value
                                ),
                                TypeBridgeStatus::Ok
                            );
                            text(value)
                        })
                        .collect::<Vec<_>>();
                    serde_json::json!({"kind": "query_identity_list", "value": values})
                }
                "retryable" => {
                    serde_json::json!({"kind": "boolean", "value": detail.boolean_value != 0})
                }
                "subject" => {
                    serde_json::json!({"kind": "query_identity", "value": text(detail.primary)})
                }
                other => panic!("unexpected detail {other} crossed the proxy"),
            };
            (key, value)
        };
        details.insert(key, value);
    }
    (path, details)
}

fn observe_remote_structured_diagnostic() -> serde_json::Value {
    let package = package("queryproofdiagnostic");
    let failure = Diagnostic::new(
        ErrorCode::REMOTE_APPLICATION_FAILURE,
        "provider-secret remote query literal and endpoint",
    )
    .with_path(DiagnosticPath::from_segments([
        DiagnosticPathSegment::Field("plan".into()),
        DiagnosticPathSegment::Index(2),
        DiagnosticPathSegment::Identifier("person".into()),
    ]))
    .with_detail("attempt", -7_i64)
    .with_detail("expected", vec!["person".to_owned(), "employee".to_owned()])
    .with_detail("retryable", false)
    .with_detail("subject", "person")
    .with_detail("provider_secret", "must-not-cross");
    let proxy = Arc::new(Proxy {
        failure: Some(failure),
        replay: true,
        ..Proxy::new(&package, 0x53)
    });
    let connection = ProxyQueryConnection::with_exchange(
        proxy.advertisement.clone(),
        remote_authority(package.state()).unwrap().0,
        QueryExecutionResourceLimits::default(),
    )
    .unwrap()
    .with_staged_transport(Arc::clone(&proxy) as Arc<dyn StagedTransport>);
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let connection = TypeBridgeProxyConnection::new(
        Arc::clone(package.state()),
        connection,
        Default::default(),
        runtime,
    );
    let (mut builder, rows) = people(&package);
    let (mut out, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: live handles and writable slots; each output is closed here.
    let observation = unsafe {
        assert_eq!(
            type_bridge_proxy_connection_read(
                &connection,
                &mut *builder,
                &rows,
                1,
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                &mut out,
                &mut diagnostics,
            ),
            TypeBridgeStatus::ExecutionFailed
        );
        assert!(out.is_null());
        let view = first(diagnostics);
        let (path, details) = path_and_details(diagnostics, &view);
        let observation = serde_json::json!({
            "category": category(view.category),
            "code": text(view.code),
            "message": text(view.message),
            "path": path,
            "details": details,
        });
        type_bridge_execution_diagnostics_close(&mut diagnostics);
        observation
    };
    let visible = observation.to_string();
    let redacted = !visible.contains("provider-secret") && !visible.contains("must-not-cross");

    // The proxy answers the next read with the same signed bytes: a reply
    // bound to another request is refused.
    let replayed = proxy_count(&package, &proxy, ptr::null_mut());
    assert_eq!(proxy.requests.load(Ordering::Acquire), 2);
    let replayed_reply_refused = replayed.status == TypeBridgeStatus::ExecutionFailed
        && replayed.code == "provider_operation_failed"
        && !replayed.partial_result;

    let mut observation = observation;
    observation["redacted"] = redacted.into();
    observation["replayed_reply_refused"] = replayed_reply_refused.into();
    observation
}

fn raw_sha256(path: &Path) -> String {
    let bytes = fs::read(path).expect("proof source is readable");
    format!("{:x}", Sha256::digest(bytes))
}

fn proof_source(root: &Path, relative: &str) -> serde_json::Value {
    serde_json::json!({
        "path": relative,
        "sha256": raw_sha256(&root.join(relative)),
    })
}

/// Where the conformance runner asks for the fragment, with its run nonce.
fn requested_proof() -> Option<(PathBuf, String)> {
    let path = env::var_os("TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENT");
    let nonce = env::var_os("TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE");
    assert_eq!(
        path.is_some(),
        nonce.is_some(),
        "proof fragment output and run nonce must be configured together",
    );
    let path = PathBuf::from(
        path?
            .into_string()
            .expect("proof fragment output path must be UTF-8"),
    );
    assert!(path.is_absolute(), "proof fragment output must be absolute");
    let parent = path.parent().expect("proof fragment output has a parent");
    let parent_metadata =
        fs::symlink_metadata(parent).expect("proof fragment parent must already exist");
    assert!(
        parent_metadata.is_dir() && !parent_metadata.file_type().is_symlink(),
        "proof fragment parent must be a non-symlink directory",
    );
    let nonce = nonce
        .expect("proof run nonce exists")
        .into_string()
        .expect("proof run nonce must be UTF-8");
    assert!(
        nonce.len() == 64
            && nonce
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "proof run nonce must be 64 lowercase hexadecimal characters",
    );
    Some((path, nonce))
}

fn publish(destination: &Path, run_nonce: &str, results: Vec<serde_json::Value>) {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("the C crate sits in the repository");
    let contract = "tests/contracts/sdk_conformance/queries";
    let sources = [
        "type-bridge-core/crates/c/include/typebridge/type_bridge.h",
        "type-bridge-core/crates/c/src/plan_builder/steps.rs",
        "type-bridge-core/crates/c/src/query/proxy_connection.rs",
        "type-bridge-core/crates/c/src/query/queries_proof.rs",
        "type-bridge-core/crates/c/src/runtime.rs",
        "type-bridge-core/crates/orm/src/session/staged.rs",
    ];
    let fragment = serde_json::json!({
        "format": "typebridge.sdk-queries-proof-fragment/v1",
        "binding": "c",
        "semantic_profile": crate::sdk_profile_matrix::requested("queries").semantic_profile,
        "run_nonce": run_nonce,
        "contract": {
            "proof_schema": proof_source(repository, &format!("{contract}/proof-fragment-schema.json")),
            "allowlist": proof_source(repository, &format!("{contract}/proof-fragment-allowlist.json")),
            "journey": proof_source(repository, &format!("{contract}/journey.json")),
        },
        "producer": {
            "id": "type-bridge-c.query-native-proof",
            "sources": sources
                .iter()
                .map(|source| proof_source(repository, source))
                .collect::<Vec<_>>(),
        },
        "results": results,
    });
    let mut bytes = type_bridge_contract::codec::to_canonical_json(&fragment)
        .expect("proof fragment canonicalizes");
    bytes.push(b'\n');
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .expect("proof fragment destination is created once");
    output
        .write_all(&bytes)
        .expect("proof fragment is written completely");
    output.sync_all().expect("proof fragment is durable");
}

/// Each observation equals the queries journey's; the conformance runner
/// publishes them as the C proof fragment.
#[test]
fn sdk_queries_c_deterministic_proof_fragment() {
    let test_id = "query::queries_proof::sdk_queries_c_deterministic_proof_fragment";
    let observations = [
        (
            "cancellation_direct",
            "direct_runtime",
            observe_direct_cancellation(),
        ),
        (
            "cancellation_remote",
            "remote_runtime",
            observe_remote_cancellation(),
        ),
        (
            "remote_structured_diagnostic",
            "diagnostic",
            observe_remote_structured_diagnostic(),
        ),
    ];
    let journey: serde_json::Value = serde_json::from_slice(
        &fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../tests/contracts/sdk_conformance/queries/journey.json"),
        )
        .expect("the queries journey is readable"),
    )
    .expect("the queries journey is JSON");
    for (observation_ref, _, observation) in &observations {
        assert_eq!(
            observation, &journey["expected_observations"][observation_ref],
            "{observation_ref}"
        );
    }
    if let Some((destination, run_nonce)) = requested_proof() {
        let results = observations
            .into_iter()
            .map(|(observation_ref, proof_kind, observation)| {
                serde_json::json!({
                    "observation_ref": observation_ref,
                    "proof_kind": proof_kind,
                    "test_id": test_id,
                    "outcome": "passed",
                    "observation": observation,
                })
            })
            .collect();
        publish(&destination, &run_nonce, results);
    }
}
