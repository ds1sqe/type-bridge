//! Query provider fixtures and signed proxy replies for C ABI tests.

use std::mem::size_of;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest as _, Sha256};

use type_bridge_contract::capability::CapabilityId;

use type_bridge_contract::query_plan::{Operation, Stage, query_plan_capability_vocabulary};
use type_bridge_contract::query_remote::{RemoteCapabilities, RemoteExecutorBinding};

use type_bridge_contract::query_remote::{StagedAnswer, StagedOutcome, StagedReply, StagedRequest};
use type_bridge_orm::remote_signing::RemoteReplySigningKey;
use type_bridge_orm::session::backend::{BoxFuture, DriverBackend, QueryResult, TransactionOps};
use type_bridge_orm::{CapabilitySet, Database, OrmError, TxType};

use crate::abi::{TypeBridgeByteView, TypeBridgeSchemaPackage, TypeBridgeStatus};
use crate::execution_diagnostic::TypeBridgeExecutionDiagnostics;
use crate::query::{
    TypeBridgeProxyConnection, TypeBridgeProxyConnectionOptionsV1,
    type_bridge_proxy_connection_open_v1,
};
use crate::runtime::{
    TypeBridgeCancellation, TypeBridgeDatabase, type_bridge_cancellation_request,
};
use crate::test_support::package;

use crate::execution_diagnostic::{
    TypeBridgeExecutionDiagnosticDetailKind, TypeBridgeExecutionDiagnosticDetailViewV1,
    TypeBridgeExecutionDiagnosticPathViewV1, TypeBridgeExecutionDiagnosticViewV1,
    type_bridge_execution_diagnostics_close, type_bridge_execution_diagnostics_detail_get_v1,
    type_bridge_execution_diagnostics_detail_list_count,
    type_bridge_execution_diagnostics_detail_list_get, type_bridge_execution_diagnostics_get_v1,
    type_bridge_execution_diagnostics_path_get_v1,
};

#[derive(Default)]
pub(crate) struct Events {
    pub(crate) opens: AtomicUsize,
    pub(crate) queries: AtomicUsize,
    pub(crate) closes: AtomicUsize,
    pub(crate) pending_polled: AtomicBool,
}

impl Events {
    async fn pending<T>(&self) -> T {
        self.pending_polled.store(true, Ordering::Release);
        std::future::pending().await
    }
}

pub(crate) struct FakeBackend {
    pub(crate) events: Arc<Events>,
    pub(crate) close_failure: bool,
    pub(crate) open_pending: bool,
}

impl DriverBackend for FakeBackend {
    fn match_capabilities(&self) -> CapabilitySet {
        CapabilitySet::all()
    }

    fn open_transaction(
        &self,
        _database: &str,
        _tx_type: TxType,
    ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
        self.events.opens.fetch_add(1, Ordering::AcqRel);
        if self.open_pending {
            return Box::pin(self.events.pending());
        }
        let transaction = FakeTransaction {
            events: Arc::clone(&self.events),
            close_failure: self.close_failure,
        };
        Box::pin(async move { Ok(Box::new(transaction) as Box<dyn TransactionOps>) })
    }

    fn is_open(&self) -> bool {
        true
    }
    fn supports_given_rows(&self) -> bool {
        true
    }
}

struct FakeTransaction {
    events: Arc<Events>,
    close_failure: bool,
}

impl TransactionOps for FakeTransaction {
    fn supports_given_rows(&self) -> bool {
        true
    }
    fn query_with_rows(
        &mut self,
        typeql: &str,
        _rows: type_bridge_orm::session::backend::GivenRowsSpec,
    ) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        self.query(typeql)
    }
    fn query(&mut self, _typeql: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
        self.events.queries.fetch_add(1, Ordering::AcqRel);
        Box::pin(async {
            Err(OrmError::QueryExecution(
                "provider-secret-query-failure".into(),
            ))
        })
    }

    fn commit(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        Box::pin(async { panic!("read query must not commit") })
    }

    fn rollback(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        Box::pin(async { Ok(()) })
    }

    fn close(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
        self.events.closes.fetch_add(1, Ordering::AcqRel);
        let close_failure = self.close_failure;
        Box::pin(async move {
            if close_failure {
                Err(OrmError::Transaction(
                    "provider-secret-close-failure".to_owned(),
                ))
            } else {
                Ok(())
            }
        })
    }
}

pub(crate) struct FakeDatabase {
    pub(crate) value: Box<TypeBridgeDatabase>,
    pub(crate) events: Arc<Events>,
}

pub(crate) fn fake_database_with_close_failure(
    package: &TypeBridgeSchemaPackage,
    close_failure: bool,
) -> FakeDatabase {
    let events = Arc::new(Events::default());
    let database = Database::with_backend(
        Box::new(FakeBackend {
            events: Arc::clone(&events),
            close_failure,
            open_pending: false,
        }),
        "query-c-abi",
    );
    FakeDatabase {
        value: Box::new(TypeBridgeDatabase::from_test_database(
            Arc::clone(package.state()),
            database,
        )),
        events,
    }
}

pub(crate) fn fake_database_with_pending_open(package: &TypeBridgeSchemaPackage) -> FakeDatabase {
    let events = Arc::new(Events::default());
    let database = Database::with_backend(
        Box::new(FakeBackend {
            events: Arc::clone(&events),
            close_failure: false,
            open_pending: true,
        }),
        "query-c-abi",
    );
    FakeDatabase {
        value: Box::new(TypeBridgeDatabase::from_test_database(
            Arc::clone(package.state()),
            database,
        )),
        events,
    }
}

pub(crate) unsafe fn close_diagnostics(value: &mut *mut TypeBridgeExecutionDiagnostics) {
    assert_eq!(
        // SAFETY: the slot uniquely owns the diagnostic handle.
        unsafe { type_bridge_execution_diagnostics_close(value) },
        TypeBridgeStatus::Ok,
    );
}

pub(crate) unsafe fn diagnostic_code(value: *const TypeBridgeExecutionDiagnostics) -> String {
    let mut view = std::mem::MaybeUninit::<TypeBridgeExecutionDiagnosticViewV1>::uninit();
    assert_eq!(
        // SAFETY: the retained handle and writable output are live.
        unsafe { type_bridge_execution_diagnostics_get_v1(value, 0, view.as_mut_ptr()) },
        TypeBridgeStatus::Ok,
    );
    // SAFETY: success initialized the complete view and its bytes borrow the handle.
    let view = unsafe { view.assume_init() };
    // SAFETY: the returned code view remains valid while the handle is live.
    let bytes = unsafe { std::slice::from_raw_parts(view.code.data, view.code.length) };
    String::from_utf8(bytes.to_vec()).expect("diagnostic code is UTF-8")
}

fn append_view(output: &mut Vec<u8>, value: TypeBridgeByteView) {
    if value.length != 0 {
        // SAFETY: callers pass views borrowed from a retained diagnostic.
        output.extend_from_slice(unsafe { std::slice::from_raw_parts(value.data, value.length) });
    }
}

pub(crate) unsafe fn diagnostic_visible_text(
    value: *const TypeBridgeExecutionDiagnostics,
) -> Vec<u8> {
    let mut output = Vec::new();
    let mut diagnostic = std::mem::MaybeUninit::<TypeBridgeExecutionDiagnosticViewV1>::uninit();
    assert_eq!(
        unsafe { type_bridge_execution_diagnostics_get_v1(value, 0, diagnostic.as_mut_ptr()) },
        TypeBridgeStatus::Ok,
    );
    // SAFETY: success initialized the complete borrowed view.
    let diagnostic = unsafe { diagnostic.assume_init() };
    append_view(&mut output, diagnostic.code);
    append_view(&mut output, diagnostic.message);
    for index in 0..diagnostic.path_count {
        let mut path = std::mem::MaybeUninit::<TypeBridgeExecutionDiagnosticPathViewV1>::uninit();
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_path_get_v1(value, 0, index, path.as_mut_ptr())
            },
            TypeBridgeStatus::Ok,
        );
        // SAFETY: success initialized the complete borrowed view.
        let path = unsafe { path.assume_init() };
        for text in [path.primary, path.secondary, path.tertiary] {
            append_view(&mut output, text);
        }
    }
    for index in 0..diagnostic.detail_count {
        let mut detail =
            std::mem::MaybeUninit::<TypeBridgeExecutionDiagnosticDetailViewV1>::uninit();
        assert_eq!(
            unsafe {
                type_bridge_execution_diagnostics_detail_get_v1(
                    value,
                    0,
                    index,
                    detail.as_mut_ptr(),
                )
            },
            TypeBridgeStatus::Ok,
        );
        // SAFETY: success initialized the complete borrowed view.
        let detail = unsafe { detail.assume_init() };
        for text in [
            detail.key,
            detail.primary,
            detail.secondary,
            detail.tertiary,
            detail.quaternary,
        ] {
            append_view(&mut output, text);
        }
        if detail.kind == TypeBridgeExecutionDiagnosticDetailKind::TextList {
            let mut count = 0;
            assert_eq!(
                unsafe {
                    type_bridge_execution_diagnostics_detail_list_count(value, 0, index, &mut count)
                },
                TypeBridgeStatus::Ok,
            );
            for list_index in 0..count {
                let mut item = TypeBridgeByteView {
                    data: ptr::null(),
                    length: 0,
                };
                assert_eq!(
                    unsafe {
                        type_bridge_execution_diagnostics_detail_list_get(
                            value, 0, index, list_index, &mut item,
                        )
                    },
                    TypeBridgeStatus::Ok,
                );
                append_view(&mut output, item);
            }
        }
    }
    output
}

pub(crate) fn request_cancellation_after_pending(
    cancellation: *const TypeBridgeCancellation,
    events: Arc<Events>,
) -> thread::JoinHandle<TypeBridgeStatus> {
    let address = cancellation.addr();
    thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !events.pending_polled.load(Ordering::Acquire) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
        // SAFETY: the execution call retains the cancellation handle until
        // this requester joins immediately after it returns.
        let status =
            unsafe { type_bridge_cancellation_request(address as *const TypeBridgeCancellation) };
        assert!(
            events.pending_polled.load(Ordering::Acquire),
            "provider future must be polled before cancellation"
        );
        status
    })
}

pub(crate) struct RemoteFixture {
    pub(crate) seed: u8,
    pub(crate) schema: type_bridge_contract::schema::DeclaredSchema,
    pub(crate) contract: RemoteCapabilities,
    pub(crate) advertisement: Vec<u8>,
    pub(crate) signer: RemoteReplySigningKey,
}

pub(crate) fn remote_fixture(seed: u8) -> RemoteFixture {
    let signer = RemoteReplySigningKey::from_secret_bytes([seed; 32]);
    let mut capabilities = query_plan_capability_vocabulary();
    for capability in [
        type_bridge_contract::query_remote::CAP_QUERY_REMOTE_STAGED,
        type_bridge_contract::query_remote::CAP_QUERY_REMOTE_ANSWER_DIMENSIONS,
    ] {
        capabilities.insert(CapabilityId::new(capability).unwrap());
    }
    let contract = RemoteCapabilities::new(
        capabilities,
        RemoteExecutorBinding::new(
            format!("c-query-remote-{seed:02x}"),
            format!("epoch-{seed:011}"),
        )
        .expect("test remote executor binding"),
        signer.public_key(),
    );
    let advertisement = contract.encode().expect("test advertisement");
    RemoteFixture {
        seed,
        schema: package("remotefixture")
            .state()
            ._authority
            .declared_schema()
            .clone(),
        contract,
        advertisement,
        signer,
    }
}

pub(crate) fn remote_envelope(bytes: &[u8], fixture: &RemoteFixture) -> StagedRequest {
    StagedRequest::decode(bytes, &fixture.schema, &fixture.contract).expect("native test request")
}

// Mirrors the contract's outer envelope and signing digest for hostile test payloads.
pub(crate) fn sign_hostile_payload(
    payload: &serde_json::Value,
    fixture: &RemoteFixture,
    advertisement: &RemoteCapabilities,
) -> Vec<u8> {
    use ed25519_dalek::Signer;
    let signing = ed25519_dalek::SigningKey::from_bytes(&[fixture.seed; 32]);
    let key = fixture.signer.public_key().to_hex();
    assert_eq!(
        signing.verifying_key().to_bytes().as_slice(),
        fixture.signer.public_key().as_bytes()
    );
    let key_id = type_bridge_contract::query_remote::RemoteSigningKeyId::for_public_key(
        fixture.signer.public_key(),
    )
    .to_hex();
    let advertisement = advertisement.fingerprint().unwrap().digest_hex();
    let prefix = format!(
        "{{\"advertisement\":\"{advertisement}\",\"format\":\"typebridge.query-remote-signed-reply/v1\",\"key\":\"{key}\",\"key_id\":\"{key_id}\",\"payload\":"
    );
    let payload = type_bridge_contract::codec::to_canonical_json(payload).unwrap();
    let mut hasher = Sha256::new();
    hasher.update(b"typebridge.query.remote-reply-signature/v1\0");
    hasher.update(prefix.as_bytes());
    hasher.update(&payload);
    hasher.update(b"}");
    let signature = signing
        .sign(&hasher.finalize())
        .to_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    [
        prefix.into_bytes(),
        payload,
        format!(",\"signature\":\"{signature}\"}}").into_bytes(),
    ]
    .concat()
}

pub(crate) fn remote_count_reply(bytes: &[u8], fixture: &RemoteFixture, value: u64) -> Vec<u8> {
    let request = remote_envelope(bytes, fixture);
    assert_eq!(request.plans().len(), 1);
    let answer = StagedAnswer::Count { value };
    let reply = StagedReply::new(&request, StagedOutcome::Committed, vec![answer]).unwrap();
    sign_hostile_payload(
        &serde_json::from_slice(&reply.encode_payload().unwrap()).unwrap(),
        fixture,
        &fixture.contract,
    )
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum HostileRemoteReply {
    MalformedOuter,
    BadSignature,
    WrongNonce,
    WrongRequest,
    ForeignSchemaOrProfilePlan,
    ForeignCapabilityAdvertisement,
    UnknownPayloadFormat,
}

pub(crate) fn hostile_remote_count_reply(
    request: &[u8],
    fixture: &RemoteFixture,
    kind: HostileRemoteReply,
) -> Vec<u8> {
    if matches!(kind, HostileRemoteReply::MalformedOuter) {
        return br#"{"secret-provider-reply":"must-not-escape""#.to_vec();
    }
    let valid: serde_json::Value =
        serde_json::from_slice(&remote_count_reply(request, fixture, 19)).unwrap();
    let mut payload = valid["payload"].clone();
    match kind {
        HostileRemoteReply::WrongNonce => {
            payload["nonce"] = serde_json::json!("foreign-nonce-0000000000000000")
        }
        HostileRemoteReply::WrongRequest => payload["request"] = serde_json::json!("11".repeat(32)),
        HostileRemoteReply::ForeignSchemaOrProfilePlan => {
            let mut foreign: serde_json::Value = serde_json::from_slice(request).unwrap();
            let hex = foreign["plans"][0]["plan_bytes"].as_str().unwrap();
            let bytes = hex
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
                .collect::<Vec<_>>();
            let mut plan: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            plan["managed_semantics"]["digest"] = serde_json::json!("22".repeat(32));
            let plan = type_bridge_contract::codec::to_canonical_json(&plan)
                .unwrap()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            foreign["plans"][0]["plan_bytes"] = serde_json::json!(plan);
            let foreign = remote_envelope(
                &type_bridge_contract::codec::to_canonical_json(&foreign).unwrap(),
                fixture,
            );
            payload["request"] =
                serde_json::json!(foreign.fingerprint().unwrap().digest().to_hex());
        }
        HostileRemoteReply::UnknownPayloadFormat => {
            payload["format"] = serde_json::json!("typebridge.query-remote-response/v999")
        }
        _ => {}
    }
    let advertisement = if matches!(kind, HostileRemoteReply::ForeignCapabilityAdvertisement) {
        let mut capabilities = fixture.contract.capabilities().clone();
        capabilities.insert(CapabilityId::new("c.remote.hostile.extra-capability").unwrap());
        RemoteCapabilities::new(
            capabilities,
            fixture.contract.executor().clone(),
            fixture.signer.public_key(),
        )
    } else {
        fixture.contract.clone()
    };
    let mut bytes = sign_hostile_payload(&payload, fixture, &advertisement);
    if matches!(kind, HostileRemoteReply::BadSignature) {
        let marker = b"\"signature\":\"";
        let index = bytes
            .windows(marker.len())
            .position(|window| window == marker)
            .expect("signature member")
            + marker.len();
        bytes[index] = if bytes[index] == b'0' { b'1' } else { b'0' };
    }
    bytes
}

pub(crate) fn remote_terminal_reply(bytes: &[u8], fixture: &RemoteFixture) -> Vec<u8> {
    let request = remote_envelope(bytes, fixture);
    let has_fetch = request
        .plans()
        .iter()
        .any(|entry| entry.plan().fetch_document_shape().is_some());
    let answers = request
        .plans()
        .iter()
        .map(|entry| {
            let plan = entry.plan();
            if let Operation::Write {
                returns: type_bridge_contract::query_plan::WriteReturns::Matched,
            } = plan.operation()
            {
                // The mixed-shape insert fixture sends one row per plan.
                return StagedAnswer::Matched { value: 1 };
            }
            if let Some(group) = plan.standalone_entity_rows() {
                use type_bridge_contract::query_remote::RemoteFieldValue as Field;
                use type_bridge_contract::value::{CanonicalString, CanonicalValue};
                let text = |s: &str| Field::Scalar {
                    value: CanonicalValue::String(CanonicalString::new(s).unwrap()),
                };
                let documents = group
                    .values
                    .into_iter()
                    .map(|row| {
                        let fields = group
                            .fields
                            .iter()
                            .zip(row)
                            .map(|(field, value)| {
                                (
                                    field.attribute().label().as_str().to_owned(),
                                    Field::Scalar { value },
                                )
                            })
                            .collect::<std::collections::BTreeMap<_, _>>();
                        let iid = if fields.contains_key("department") {
                            "0x02"
                        } else {
                            "0x01"
                        };
                        [
                            ("_iid".into(), text(iid)),
                            ("_type".into(), text("person")),
                            ("attributes".into(), Field::Document { fields }),
                        ]
                        .into()
                    })
                    .collect();
                return StagedAnswer::Documents { documents };
            }
            if plan.operation() == Operation::Exists {
                return StagedAnswer::Exists { value: true };
            }
            if plan.operation() == Operation::Count {
                return StagedAnswer::Count {
                    value: if has_fetch { 0 } else { 13 },
                };
            }
            if plan.fetch_document_shape().is_some() {
                return StagedAnswer::Documents { documents: vec![] };
            }
            let rows =
                if plan
                    .pipeline()
                    .iter()
                    .any(|stage| matches!(stage, Stage::Reduce { .. }))
                {
                    vec![vec![
                        type_bridge_contract::query_remote::RemoteValue::Value {
                            value: type_bridge_contract::value::CanonicalValue::Long(
                                if has_fetch { 0 } else { 13 },
                            ),
                        },
                    ]]
                } else {
                    vec![]
                };
            StagedAnswer::Rows { rows }
        })
        .collect();
    StagedReply::new(&request, StagedOutcome::Committed, answers)
        .unwrap()
        .encode_signed(&request, &fixture.contract, &fixture.signer)
        .unwrap()
}

pub(crate) fn proxy_options(endpoint: &'static str) -> TypeBridgeProxyConnectionOptionsV1 {
    TypeBridgeProxyConnectionOptionsV1 {
        struct_size: size_of::<TypeBridgeProxyConnectionOptionsV1>() as u32,
        version: 1,
        endpoint: TypeBridgeByteView {
            data: endpoint.as_ptr(),
            length: endpoint.len(),
        },
        tls_mode: 0,
        reserved0: 0,
        custom_root_ca_path: TypeBridgeByteView {
            data: ptr::null(),
            length: 0,
        },
        headers: ptr::null(),
        header_count: 0,
        pinned_advertisement: TypeBridgeByteView {
            data: ptr::null(),
            length: 0,
        },
        connection_limits: ptr::null(),
        answer_limits: ptr::null(),
        admission_window_milliseconds: 0,
        reserved: [0; 4],
    }
}

pub(crate) unsafe fn open_proxy(
    package: *const TypeBridgeSchemaPackage,
    options: *const TypeBridgeProxyConnectionOptionsV1,
) -> (TypeBridgeStatus, *mut TypeBridgeProxyConnection, String) {
    let mut connection = ptr::null_mut();
    let mut diagnostics = ptr::null_mut();
    // SAFETY: caller retains immutable inputs; outputs are independent.
    let status = unsafe {
        type_bridge_proxy_connection_open_v1(
            package,
            options,
            ptr::null(),
            &mut connection,
            &mut diagnostics,
        )
    };
    let code = if diagnostics.is_null() {
        String::new()
    } else {
        // SAFETY: the diagnostics handle was just returned.
        let code = unsafe { diagnostic_code(diagnostics) };
        // SAFETY: owned diagnostics handle.
        unsafe { close_diagnostics(&mut diagnostics) };
        code
    };
    (status, connection, code)
}
