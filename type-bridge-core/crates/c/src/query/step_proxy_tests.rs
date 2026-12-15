//! Signed step exchanges through the C proxy connection.
use super::*;
use crate::allocation::{AllocationSite, inject_failure};
use crate::plan_builder::steps::{
    bulk_tests::insert_people,
    tests::{code, people},
    *,
};
use crate::plan_results::rows::*;
use crate::test_support::{byte_view, package, query::*};
use std::sync::atomic::{AtomicUsize, Ordering};
use type_bridge_contract::capability::CapabilityId;
use type_bridge_contract::query_remote::{CAP_QUERY_REMOTE_WRITE, RemoteCapabilities, StagedKind};
use type_bridge_orm::QueryTargetError;
use type_bridge_orm::session::{StagedTransport, backend::BoxFuture};

struct Exchange {
    remote: RemoteFixture,
    hostile: Option<(HostileRemoteReply, &'static str)>,
    calls: AtomicUsize,
    write: bool,
}

impl Exchange {
    fn new(p: &TypeBridgeSchemaPackage, write: bool) -> Self {
        let mut remote = remote_fixture(89);
        remote.schema = p.state()._authority.declared_schema().clone();
        if write {
            let mut caps = remote.contract.capabilities().clone();
            caps.insert(CapabilityId::new(CAP_QUERY_REMOTE_WRITE).unwrap());
            remote.contract = RemoteCapabilities::new(
                caps,
                remote.contract.executor().clone(),
                remote.signer.public_key(),
            );
            remote.advertisement = remote.contract.encode().unwrap();
        }
        Self {
            remote,
            hostile: None,
            calls: AtomicUsize::new(0),
            write,
        }
    }

    fn connect(self, p: &TypeBridgeSchemaPackage) -> (TypeBridgeProxyConnection, Arc<Self>) {
        let mut bytes = self.remote.advertisement.clone();
        let mut options = proxy_options("http://127.0.0.1:9");
        options.pinned_advertisement = byte_view(&bytes);
        // SAFETY: the call snapshots all live input bytes and transfers one owner.
        let (status, proxy, message) = unsafe { open_proxy(p, &options) };
        assert_eq!(status, TypeBridgeStatus::Ok, "{message}");
        bytes.fill(0);
        // SAFETY: take sole ownership before attaching the test transport.
        let mut proxy = unsafe { *Box::from_raw(proxy) };
        let connection = Arc::try_unwrap(proxy.connection).ok().unwrap();
        let exchange = Arc::new(self);
        proxy.connection = Arc::new(connection.with_staged_transport(exchange.clone()));
        (proxy, exchange)
    }
}

impl StagedTransport for Exchange {
    fn staged_capabilities(&self) -> BoxFuture<'_, Result<Vec<u8>, QueryTargetError>> {
        Box::pin(async { Ok(self.remote.advertisement.clone()) })
    }
    fn exchange_staged<'a>(
        &'a self,
        bytes: &'a [u8],
    ) -> BoxFuture<'a, Result<Vec<u8>, QueryTargetError>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::AcqRel);
            let request = remote_envelope(bytes, &self.remote);
            assert_eq!(
                request.kind(),
                if self.write {
                    StagedKind::Write
                } else {
                    StagedKind::Read
                }
            );
            if let Some((kind, expected)) = self.hostile {
                let reply = hostile_remote_count_reply(bytes, &self.remote, kind);
                let error = type_bridge_contract::query_remote::VerifiedStagedReply::decode(
                    &reply,
                    &request,
                    &self.remote.contract,
                    self.remote.contract.reply_key(),
                    &type_bridge_orm::remote_signing::Ed25519RemoteReplyVerifier,
                )
                .expect_err("hostile response");
                assert_eq!(error.code().as_str(), expected);
                if let Some(reason) = match kind {
                    HostileRemoteReply::WrongNonce => Some("nonce"),
                    HostileRemoteReply::WrongRequest
                    | HostileRemoteReply::ForeignSchemaOrProfilePlan => Some("request"),
                    _ => None,
                } {
                    assert_eq!(error.details().get("reason"), Some(&reason.into()));
                }
                return Ok(reply);
            }
            Ok(remote_terminal_reply(bytes, &self.remote))
        })
    }
}

fn count(
    proxy: &TypeBridgeProxyConnection,
    p: &TypeBridgeSchemaPackage,
) -> Result<i64, (TypeBridgeStatus, String)> {
    let (mut builder, step) = people(p);
    let (mut out, mut d) = (ptr::dangling_mut(), ptr::null_mut());
    // SAFETY: all handles are live, outputs disjoint and released here.
    unsafe {
        let status = type_bridge_proxy_connection_read(
            proxy,
            &mut *builder,
            &step,
            1,
            TYPE_BRIDGE_PLAN_STEP_COUNT,
            &mut out,
            &mut d,
        );
        if status != TypeBridgeStatus::Ok {
            assert!(out.is_null());
            let text = diagnostic_visible_text(d);
            assert!(!String::from_utf8_lossy(&text).contains("secret-provider-reply"));
            return Err((status, code(d)));
        }
        assert!(d.is_null());
        let mut n = 0;
        assert_eq!(
            type_bridge_rows_result_integer_64(out, 0, 0, &mut n, &mut d),
            TypeBridgeStatus::Ok
        );
        type_bridge_rows_result_free(&mut out);
        Ok(n)
    }
}

#[test]
fn proxy_open_without_limits_uses_proxy_defaults() {
    let p = package("proxydefaults");
    let (proxy, _) = Exchange::new(&p, false).connect(&p);
    assert_eq!(
        proxy.answer_limits(),
        QueryExecutionResourceLimits::default_for(type_bridge_orm::AnswerTransport::Proxy)
    );
    assert_ne!(
        proxy.answer_limits(),
        QueryExecutionResourceLimits::default()
    );
}

#[test]
fn proxy_advertisement_allocation_failure_publishes_no_connection_and_can_retry() {
    let p = package("proxyallocation");
    let remote = remote_fixture(91);
    let mut options = proxy_options("http://127.0.0.1:9");
    options.pinned_advertisement = byte_view(&remote.advertisement);
    // SAFETY: immutable live inputs for both opens; only the retry returns an owner.
    unsafe {
        {
            let _failure = inject_failure(AllocationSite::QueryRemoteAdvertisementBytes, 0);
            let (status, proxy, _) = open_proxy(&p, &options);
            assert_eq!(status, TypeBridgeStatus::ResourceLimit);
            assert!(proxy.is_null());
        }
        let (status, mut proxy, _) = open_proxy(&p, &options);
        assert_eq!(status, TypeBridgeStatus::Ok);
        assert_eq!(
            type_bridge_proxy_connection_close(&mut proxy),
            TypeBridgeStatus::Ok
        );
        assert!(proxy.is_null());
    }
}

#[test]
fn proxy_advertisement_is_snapshotted_before_caller_mutation() {
    let p = package("proxysnapshot");
    let (proxy, exchange) = Exchange::new(&p, false).connect(&p);
    assert_eq!(count(&proxy, &p), Ok(13));
    assert_eq!(
        proxy.connection.staged_advertisement().unwrap().as_ref(),
        exchange.remote.advertisement
    );
    assert_eq!(exchange.calls.load(Ordering::Acquire), 1);
}

#[test]
fn hostile_signer_accepts_an_unmodified_native_step_reply() {
    struct Signed(RemoteFixture);
    impl StagedTransport for Signed {
        fn staged_capabilities(&self) -> BoxFuture<'_, Result<Vec<u8>, QueryTargetError>> {
            Box::pin(async { Ok(self.0.advertisement.clone()) })
        }
        fn exchange_staged<'a>(
            &'a self,
            bytes: &'a [u8],
        ) -> BoxFuture<'a, Result<Vec<u8>, QueryTargetError>> {
            Box::pin(async move { Ok(remote_count_reply(bytes, &self.0, 19)) })
        }
    }
    let p = package("proxysigner");
    let (mut proxy, exchange) = Exchange::new(&p, false).connect(&p);
    let connection = Arc::try_unwrap(proxy.connection).ok().unwrap();
    let mut fixture = remote_fixture(exchange.remote.seed);
    fixture.schema = exchange.remote.schema.clone();
    proxy.connection = Arc::new(connection.with_staged_transport(Arc::new(Signed(fixture))));
    assert_eq!(count(&proxy, &p), Ok(19));
}

#[test]
fn hostile_step_replies_are_refused_atomically_without_leaking_payloads() {
    let p = package("proxyhostile");
    let mut missing = Exchange::new(&p, false);
    missing.remote.contract = RemoteCapabilities::new(
        type_bridge_contract::capability::CapabilitySet::new(),
        missing.remote.contract.executor().clone(),
        missing.remote.signer.public_key(),
    );
    missing.remote.advertisement = missing.remote.contract.encode().unwrap();
    let (proxy, exchange) = missing.connect(&p);
    assert_eq!(
        count(&proxy, &p),
        Err((
            TypeBridgeStatus::Unsupported,
            "unsupported_required_capability".into()
        ))
    );
    assert_eq!(exchange.calls.load(Ordering::Acquire), 0);
    let cases = [
        (
            HostileRemoteReply::MalformedOuter,
            "query_remote_reply_malformed",
        ),
        (
            HostileRemoteReply::BadSignature,
            "query_remote_signature_invalid",
        ),
        (
            HostileRemoteReply::WrongNonce,
            "query_remote_binding_mismatch",
        ),
        (
            HostileRemoteReply::WrongRequest,
            "query_remote_binding_mismatch",
        ),
        (
            HostileRemoteReply::ForeignSchemaOrProfilePlan,
            "query_remote_binding_mismatch",
        ),
        (
            HostileRemoteReply::ForeignCapabilityAdvertisement,
            "query_remote_signature_invalid",
        ),
        (
            HostileRemoteReply::UnknownPayloadFormat,
            "query_remote_format_unsupported",
        ),
    ];

    for (kind, reason) in cases {
        let mut exchange = Exchange::new(&p, false);
        exchange.hostile = Some((kind, reason));
        let (proxy, exchange) = exchange.connect(&p);
        assert_eq!(
            count(&proxy, &p),
            Err((
                TypeBridgeStatus::ExecutionFailed,
                "provider_operation_failed".into()
            )),
            "{kind:?}"
        );
        assert_eq!(exchange.calls.load(Ordering::Acquire), 1);
    }
}

#[test]
fn proxy_reads_use_one_signed_exchange_and_common_rows_readers() {
    let p = package("proxyreads");
    let (proxy, exchange) = Exchange::new(&p, false).connect(&p);
    let (mut b, step) = people(&p);
    for kind in [
        TYPE_BRIDGE_PLAN_STEP_ROWS,
        TYPE_BRIDGE_PLAN_STEP_FIRST,
        TYPE_BRIDGE_PLAN_STEP_EXISTS,
    ] {
        let (mut out, mut d) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: borrowed inputs live through every call; result is released once.
        unsafe {
            assert_eq!(
                type_bridge_proxy_connection_read(
                    &proxy, &mut *b, &step, 1, kind, &mut out, &mut d
                ),
                TypeBridgeStatus::Ok,
                "{:?}",
                crate::test_support::diagnostic(d)
            );
            assert!(d.is_null());
            if kind == TYPE_BRIDGE_PLAN_STEP_EXISTS {
                let mut exists = false;
                assert_eq!(
                    type_bridge_rows_result_bool(out, 0, 0, &mut exists, &mut d),
                    TypeBridgeStatus::Ok
                );
                assert!(exists);
            } else {
                let mut n = usize::MAX;
                assert_eq!(
                    type_bridge_rows_result_count(out, &mut n, &mut d),
                    TypeBridgeStatus::Ok
                );
                assert_eq!(n, 0);
            }
            type_bridge_rows_result_free(&mut out);
        }
    }
    assert_eq!(count(&proxy, &p), Ok(13));
    assert_eq!(exchange.calls.load(Ordering::Acquire), 4);
}

#[test]
fn proxy_insert_rows_uses_one_write_exchange_and_preserves_returning_cardinality() {
    let p = package("proxybulk");
    let (proxy, exchange) = Exchange::new(&p, true).connect(&p);
    for empty in [true, false] {
        let (mut b, step) = insert_people(&p, empty);
        for kind in [TYPE_BRIDGE_PLAN_STEP_COUNT, TYPE_BRIDGE_PLAN_STEP_ROWS] {
            let (mut out, mut d) = (ptr::null_mut(), ptr::null_mut());
            // SAFETY: live step and connection, separate owned result slots.
            unsafe {
                assert_eq!(
                    type_bridge_proxy_connection_write(
                        &proxy, &mut *b, &step, 1, kind, &mut out, &mut d
                    ),
                    TypeBridgeStatus::Ok,
                    "{empty} {kind}: {:?}",
                    crate::test_support::diagnostic(d)
                );
                if kind == TYPE_BRIDGE_PLAN_STEP_COUNT {
                    let mut n = -1;
                    assert_eq!(
                        type_bridge_rows_result_integer_64(out, 0, 0, &mut n, &mut d),
                        TypeBridgeStatus::Ok
                    );
                    assert_eq!(n, if empty { 0 } else { 2 });
                } else {
                    let mut n = usize::MAX;
                    assert_eq!(
                        type_bridge_rows_result_count(out, &mut n, &mut d),
                        TypeBridgeStatus::Ok
                    );
                    assert_eq!(n, if empty { 0 } else { 2 });
                }
                type_bridge_rows_result_free(&mut out);
            }
        }
        assert_eq!(
            exchange.calls.load(Ordering::Acquire),
            if empty { 0 } else { 2 }
        );
    }
}

#[test]
fn proxy_steps_distinguish_unreachable_routes_and_mismatched_package_brands() {
    let p = package("proxyroute");
    let (proxy, exchange) = Exchange::new(&p, false).connect(&p);
    assert_eq!(
        count(&proxy, &package("otherprefix")),
        Err((
            TypeBridgeStatus::ExecutionFailed,
            "generated_token_package_mismatch".into()
        ))
    );
    assert_eq!(exchange.calls.load(Ordering::Acquire), 0);
    assert_eq!(count(&proxy, &package("proxyroute")), Ok(13));
    let mut options = proxy_options("http://127.0.0.1:9");
    options.pinned_advertisement = byte_view(&exchange.remote.advertisement);
    // SAFETY: package and advertisement remain live, connection is closed once.
    unsafe {
        let (status, mut raw, _) = open_proxy(&p, &options);
        assert_eq!(status, TypeBridgeStatus::Ok);
        let (_, message) = count(&*raw, &p).unwrap_err();
        assert!(!message.is_empty());
        assert_ne!(message, "generated_token_package_mismatch");
        assert_eq!(
            type_bridge_proxy_connection_close(&mut raw),
            TypeBridgeStatus::Ok
        );
        assert!(raw.is_null());
    }
}
