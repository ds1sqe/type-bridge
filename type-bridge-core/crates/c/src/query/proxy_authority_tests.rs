//! On-demand schema authority: package-less verification and the proxy
//! accessors, with no fetch on open or any query path.

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::atomic::AtomicUsize;
use type_bridge_contract::error_code::ErrorCode;

use super::*;
use crate::canonical_archive::{
    TypeBridgeCanonicalBytes, type_bridge_canonical_bytes_close, type_bridge_canonical_bytes_view,
};
use crate::execution_diagnostic::{
    TypeBridgeExecutionDiagnosticViewV1, type_bridge_execution_diagnostics_close,
    type_bridge_execution_diagnostics_get_v1,
};
use crate::schema_authority::*;
use type_bridge_contract::capability::CapabilityId;
use type_bridge_contract::query_remote::{
    RemoteCapabilities, RemoteExecutorBinding, RemoteSigningPublicKey,
};

const ROOT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/fixtures/plan_builder"
);

type AuthorityGetter = unsafe extern "C" fn(
    *const TypeBridgeSchemaAuthority,
    *mut TypeBridgeByteView,
) -> TypeBridgeStatus;
type ProxyGetter = unsafe extern "C" fn(
    *const TypeBridgeProxyConnection,
    *const TypeBridgeCancellation,
    *mut *mut TypeBridgeCanonicalBytes,
    *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus;

fn fixture(name: &str) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(format!("{ROOT}/{name}")).unwrap()).unwrap()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

fn view_of(view: TypeBridgeByteView) -> Vec<u8> {
    // SAFETY: the view borrows a handle that is live for this call.
    unsafe { std::slice::from_raw_parts(view.data, view.length) }.to_vec()
}

unsafe fn take_code(diagnostics: &mut *mut TypeBridgeExecutionDiagnostics) -> String {
    let mut view = std::mem::MaybeUninit::<TypeBridgeExecutionDiagnosticViewV1>::uninit();
    // SAFETY: the handle and the output slot are live and distinct.
    let status =
        unsafe { type_bridge_execution_diagnostics_get_v1(*diagnostics, 0, view.as_mut_ptr()) };
    assert_eq!(status, TypeBridgeStatus::Ok);
    // SAFETY: success initialized the view, which borrows the live handle.
    let view = unsafe { view.assume_init() };
    let code = String::from_utf8(view_of(view.code)).unwrap();
    // SAFETY: the slot uniquely owns the handle.
    unsafe { type_bridge_execution_diagnostics_close(diagnostics) };
    code
}

unsafe fn open(bytes: &[u8], fingerprint: &[u8]) -> Result<*mut TypeBridgeSchemaAuthority, String> {
    let mut authority = ptr::null_mut();
    let mut diagnostics = ptr::null_mut();
    // SAFETY: retained inputs and independent outputs.
    let status = unsafe {
        type_bridge_schema_authority_open(
            bytes.as_ptr(),
            bytes.len(),
            fingerprint.as_ptr(),
            fingerprint.len(),
            &mut authority,
            &mut diagnostics,
        )
    };
    if status == TypeBridgeStatus::Ok {
        assert!(diagnostics.is_null());
        Ok(authority)
    } else {
        assert!(authority.is_null());
        // SAFETY: a refusal returns one owned diagnostics handle.
        Err(unsafe { take_code(&mut diagnostics) })
    }
}

unsafe fn authority_view(
    authority: *const TypeBridgeSchemaAuthority,
    getter: AuthorityGetter,
) -> Vec<u8> {
    let mut view = TypeBridgeByteView {
        data: ptr::null(),
        length: 0,
    };
    // SAFETY: live handle and a distinct output slot.
    assert_eq!(
        unsafe { getter(authority, &mut view) },
        TypeBridgeStatus::Ok
    );
    view_of(view)
}

unsafe fn decode(schema: &[u8], plan: &[u8]) -> Vec<u8> {
    let mut decoded = ptr::null_mut();
    let mut diagnostics = ptr::null_mut();
    // SAFETY: retained inputs and independent outputs.
    let status = unsafe {
        crate::staged::type_bridge_plan_decode(
            schema.as_ptr(),
            schema.len(),
            plan.as_ptr(),
            plan.len(),
            &mut decoded,
            &mut diagnostics,
        )
    };
    assert_eq!(status, TypeBridgeStatus::Ok);
    let mut length = 0usize;
    // SAFETY: a null buffer is a length query on the live plan.
    unsafe {
        crate::staged::type_bridge_plan_canonical_bytes(decoded, ptr::null_mut(), 0, &mut length)
    };
    let mut canonical = vec![0u8; length];
    // SAFETY: the buffer holds exactly the reported length.
    let status = unsafe {
        crate::staged::type_bridge_plan_canonical_bytes(
            decoded,
            canonical.as_mut_ptr(),
            canonical.len(),
            &mut length,
        )
    };
    assert_eq!(status, TypeBridgeStatus::Ok);
    // SAFETY: the slot uniquely owns the plan.
    unsafe { crate::staged::type_bridge_plan_free(&mut decoded) };
    canonical
}

unsafe fn decode_under(
    authority: *const TypeBridgeSchemaAuthority,
    plan: &[u8],
) -> Result<Vec<u8>, String> {
    let mut decoded = ptr::null_mut();
    let mut diagnostics = ptr::null_mut();
    // SAFETY: a live authority, retained plan bytes and independent outputs.
    let status = unsafe {
        type_bridge_schema_authority_decode_plan(
            authority,
            plan.as_ptr(),
            plan.len(),
            &mut decoded,
            &mut diagnostics,
        )
    };
    if status != TypeBridgeStatus::Ok {
        // SAFETY: a failure returns one owned diagnostics handle.
        return Err(unsafe { take_code(&mut diagnostics) });
    }
    let mut length = 0usize;
    // SAFETY: a null buffer is a length query on the live plan.
    unsafe {
        crate::staged::type_bridge_plan_canonical_bytes(decoded, ptr::null_mut(), 0, &mut length)
    };
    let mut canonical = vec![0u8; length];
    // SAFETY: the buffer holds exactly the reported length.
    unsafe {
        crate::staged::type_bridge_plan_canonical_bytes(
            decoded,
            canonical.as_mut_ptr(),
            canonical.len(),
            &mut length,
        )
    };
    // SAFETY: the slot uniquely owns the plan.
    unsafe { crate::staged::type_bridge_plan_free(&mut decoded) };
    Ok(canonical)
}

/// A TypeDB rejection naming a type the schema lacks reaches C callers as
/// `stale_schema`, with the provider code kept.
#[test]
fn unknown_schema_rejections_surface_as_stale_schema() {
    for (message, code) in [
        ("Query failed: [INF2] TypeDB query rejected", "stale_schema"),
        (
            "Query failed: [DVL15] TypeDB query rejected",
            "stale_schema",
        ),
        (
            "Query failed: [INF11] TypeDB query rejected",
            "provider_operation_failed",
        ),
    ] {
        let mut diagnostics = ptr::null_mut();
        crate::execution_diagnostic::return_execution_error(
            type_bridge_orm::lower_execution_error(
                type_bridge_orm::OrmError::QueryExecution(message.into()),
                type_bridge_contract::sdk_diagnostic::SdkProviderOperation::Read,
            ),
            &mut diagnostics,
        );
        // SAFETY: a returned error fills the diagnostics slot.
        assert_eq!(unsafe { take_code(&mut diagnostics) }, code, "{message}");
    }
}

/// The parity fixture: downloaded purchase-authority bytes verify against
/// their fingerprint without a package, and the purchase plan decodes under
/// their declared schema to the package plan's exact bytes.
#[test]
fn downloaded_authority_verifies_and_decodes_the_package_plan() {
    let authority_fixture = fixture("purchase_authority.json");
    let purchase = fixture("purchase.json");
    let text = |value: &serde_json::Value, key: &str| value[key].as_str().unwrap().to_owned();
    let bytes = unhex(&text(&authority_fixture, "authority_hex"));
    let fingerprint = text(&authority_fixture, "fingerprint");
    let plan = unhex(&text(&purchase, "purchase_hex"));
    // SAFETY: every input is retained for each call.
    unsafe {
        let mut handle = open(&bytes, fingerprint.as_bytes()).expect("verified authority");
        assert_eq!(
            authority_view(handle, type_bridge_schema_authority_fingerprint),
            fingerprint.as_bytes()
        );
        assert_eq!(
            authority_view(handle, type_bridge_schema_authority_bytes),
            bytes
        );
        let declared = authority_view(handle, type_bridge_schema_authority_declared_schema);
        let packaged = decode(&unhex(&text(&purchase, "declared_hex")), &plan);
        assert_eq!(decode(&declared, &plan), packaged);
        assert_eq!(packaged, plan);
        assert_eq!(decode_under(handle, &plan).unwrap(), plan);
        // A plan built under another authority is refused, as the server
        // and the Rust SDK refuse it.
        let mut foreign: serde_json::Value = serde_json::from_slice(&plan).unwrap();
        foreign["managed_semantics"]["digest"] = "0".repeat(64).into();
        let foreign = type_bridge_contract::codec::to_canonical_json(&foreign).unwrap();
        assert_eq!(
            decode_under(handle, &foreign).unwrap_err(),
            "query_plan_managed_semantic_mismatch"
        );
        assert_eq!(
            type_bridge_schema_authority_close(&mut handle),
            TypeBridgeStatus::Ok
        );
        assert!(handle.is_null());
        assert_eq!(
            type_bridge_schema_authority_close(&mut handle),
            TypeBridgeStatus::Ok
        );

        let mismatched = text(&authority_fixture, "mismatched_fingerprint");
        assert_eq!(
            open(&bytes, mismatched.as_bytes()).unwrap_err(),
            "schema_authority_fingerprint_mismatch"
        );
        for invalid in [String::new(), fingerprint.to_uppercase()] {
            assert_eq!(
                open(&bytes, invalid.as_bytes()).unwrap_err(),
                "schema_authority_fingerprint_invalid"
            );
        }
        assert!(open(b"{}", fingerprint.as_bytes()).is_err());
    }
}

#[test]
fn downloaded_authority_verifies_and_step_bytes_bind_their_schema() {
    let authority_fixture = fixture("purchase_authority.json");
    let purchase = fixture("purchase.json");
    let text = |value: &serde_json::Value, key: &str| value[key].as_str().unwrap().to_owned();
    let bytes = unhex(&text(&authority_fixture, "authority_hex"));
    let fingerprint = text(&authority_fixture, "fingerprint");
    let plan = unhex(&text(&purchase, "purchase_hex"));
    // SAFETY: every input is retained for each call.
    unsafe {
        let mut handle = open(&bytes, fingerprint.as_bytes()).expect("verified authority");
        assert_eq!(
            authority_view(handle, type_bridge_schema_authority_fingerprint),
            fingerprint.as_bytes()
        );
        assert_eq!(
            authority_view(handle, type_bridge_schema_authority_bytes),
            bytes
        );
        let declared = authority_view(handle, type_bridge_schema_authority_declared_schema);
        assert_eq!(declared, unhex(&text(&purchase, "declared_hex")));
        let schema = type_bridge_contract::schema::decode_declared_schema(&declared).unwrap();
        let decoded = type_bridge_contract::query_plan::decode_query_plan(&plan, &schema).unwrap();
        assert_eq!(decoded.canonical_bytes().unwrap(), plan);
        // Step statements are interpreted under the schema the proxy published.
        let package = crate::test_support::package("proxy_steps");
        let (mut builder, step) = crate::plan_builder::steps::tests::people(&package);
        let (mut out, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
        use crate::plan_builder::steps::{
            TYPE_BRIDGE_PLAN_STEP_COUNT, type_bridge_plan_step_plan_bytes,
        };
        assert_eq!(
            type_bridge_plan_step_plan_bytes(
                &mut *builder,
                &step,
                1,
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                &mut out,
                &mut diagnostics
            ),
            TypeBridgeStatus::Ok
        );
        let mut view = crate::test_support::byte_view(b"");
        assert_eq!(
            type_bridge_canonical_bytes_view(out, &mut view),
            TypeBridgeStatus::Ok
        );
        let encoded = view_of(view);
        let bytes_line = encoded.strip_suffix(b"\n").unwrap();
        let source = package.state()._authority.declared_schema();
        let step_plan =
            type_bridge_contract::query_plan::decode_query_plan(bytes_line, source).unwrap();
        assert_eq!(step_plan.canonical_bytes().unwrap(), bytes_line);
        assert_ne!(step_plan.managed_semantics(), decoded.managed_semantics());
        assert_eq!(
            type_bridge_canonical_bytes_close(&mut out),
            TypeBridgeStatus::Ok
        );
        assert_eq!(
            type_bridge_schema_authority_close(&mut handle),
            TypeBridgeStatus::Ok
        );
        assert!(handle.is_null());
        assert_eq!(
            type_bridge_schema_authority_close(&mut handle),
            TypeBridgeStatus::Ok
        );

        let mismatched = text(&authority_fixture, "mismatched_fingerprint");
        assert_eq!(
            open(&bytes, mismatched.as_bytes()).unwrap_err(),
            "schema_authority_fingerprint_mismatch"
        );
        for invalid in [String::new(), fingerprint.to_uppercase()] {
            assert_eq!(
                open(&bytes, invalid.as_bytes()).unwrap_err(),
                "schema_authority_fingerprint_invalid"
            );
        }
        assert!(open(b"{}", fingerprint.as_bytes()).is_err());
    }
}

/// An HTTP stand-in for the authority routes, recording every request path.
fn serve(
    fingerprint: String,
    bytes: Vec<u8>,
) -> (String, Arc<Mutex<Vec<String>>>, Arc<AtomicUsize>) {
    serve_bodies(
        format!("{{\"fingerprint\":\"{fingerprint}\"}}").into_bytes(),
        bytes,
    )
}

/// The stand-in with exact bodies for both routes.
fn serve_bodies(
    fingerprint: Vec<u8>,
    bytes: Vec<u8>,
) -> (String, Arc<Mutex<Vec<String>>>, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let served = Arc::new(AtomicUsize::new(0));
    let (log, count) = (Arc::clone(&seen), Arc::clone(&served));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut request = Vec::new();
            let mut buffer = [0u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => request.extend_from_slice(&buffer[..read]),
                }
            }
            let line = String::from_utf8_lossy(&request).into_owned();
            let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
            let body = match path.as_str() {
                "/v3/authority/fingerprint" => fingerprint.clone(),
                "/v3/authority" => bytes.clone(),
                _ => Vec::new(),
            };
            log.lock().unwrap().push(path);
            count.fetch_add(1, Ordering::SeqCst);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&body);
        }
    });
    (endpoint, seen, served)
}

unsafe fn fetched(proxy: *const TypeBridgeProxyConnection, getter: ProxyGetter) -> Vec<u8> {
    let mut bytes = ptr::null_mut();
    let mut diagnostics = ptr::null_mut();
    // SAFETY: live connection and independent outputs.
    let status = unsafe { getter(proxy, ptr::null(), &mut bytes, &mut diagnostics) };
    assert_eq!(status, TypeBridgeStatus::Ok);
    assert!(diagnostics.is_null());
    let mut view = TypeBridgeByteView {
        data: ptr::null(),
        length: 0,
    };
    // SAFETY: the bytes handle is live; its view is copied before close.
    unsafe {
        assert_eq!(
            type_bridge_canonical_bytes_view(bytes, &mut view),
            TypeBridgeStatus::Ok
        );
        let copied = view_of(view);
        assert_eq!(
            type_bridge_canonical_bytes_close(&mut bytes),
            TypeBridgeStatus::Ok
        );
        copied
    }
}

/// Opening a connection with a pinned advertisement fetches nothing; the
/// authority is fetched only through the explicit accessors, and the
/// downloaded bytes open as the package's own authority.
#[test]
fn proxy_authority_is_fetched_only_on_demand_and_matches_the_package() {
    let package = crate::test_support::package("proxyauthority");
    let state = package.state();
    let bytes = state.authority_json.clone();
    let fingerprint = String::from_utf8(state.authority_fingerprint.clone()).unwrap();
    let (endpoint, seen, served) = serve(fingerprint.clone(), bytes.clone());
    let mut capabilities = type_bridge_contract::query_plan::query_plan_capability_vocabulary();
    capabilities.insert(
        CapabilityId::new(type_bridge_contract::query_remote::CAP_QUERY_REMOTE_STAGED).unwrap(),
    );
    let advertisement = RemoteCapabilities::new(
        capabilities,
        RemoteExecutorBinding::new("c-proxy-authority-tests", "epoch-00000000001").unwrap(),
        RemoteSigningPublicKey::from_bytes([6; 32]),
    )
    .encode()
    .unwrap();
    let mut options =
        crate::test_support::query::proxy_options(Box::leak(endpoint.into_boxed_str()));
    options.pinned_advertisement = TypeBridgeByteView {
        data: advertisement.as_ptr(),
        length: advertisement.len(),
    };
    let mut connection = ptr::null_mut();
    let mut diagnostics = ptr::null_mut();
    // SAFETY: retained descriptors and independent output slots.
    let status = unsafe {
        type_bridge_proxy_connection_open_v1(
            &package,
            &options,
            ptr::null(),
            &mut connection,
            &mut diagnostics,
        )
    };
    assert_eq!(status, TypeBridgeStatus::Ok);
    assert_eq!(
        served.load(Ordering::SeqCst),
        0,
        "open fetches no authority"
    );

    // SAFETY: the connection and package stay live throughout.
    unsafe {
        let remote = fetched(
            connection,
            type_bridge_proxy_connection_authority_fingerprint,
        );
        assert_eq!(remote, fingerprint.as_bytes());
        let mut package_view = TypeBridgeByteView {
            data: ptr::null(),
            length: 0,
        };
        assert_eq!(
            crate::abi::type_bridge_schema_package_authority_fingerprint(
                &package,
                &mut package_view
            ),
            TypeBridgeStatus::Ok
        );
        assert_eq!(view_of(package_view), remote, "the package copy is current");
        let downloaded = fetched(connection, type_bridge_proxy_connection_schema_authority);
        assert_eq!(downloaded, bytes);
        let mut authority = open(&downloaded, &remote).expect("downloaded authority");
        assert_eq!(
            authority_view(authority, type_bridge_schema_authority_declared_schema),
            encode_declared_schema(state._authority.declared_schema()).unwrap()
        );
        assert_eq!(
            type_bridge_schema_authority_close(&mut authority),
            TypeBridgeStatus::Ok
        );
        assert_eq!(
            type_bridge_proxy_connection_close(&mut connection),
            TypeBridgeStatus::Ok
        );
    }
    assert_eq!(
        *seen.lock().unwrap(),
        ["/v3/authority/fingerprint", "/v3/authority"]
    );
}

/// An executor that publishes nothing answers both routes with a signed
/// refusal; the C accessors return its code, never the envelope as bytes.
#[test]
fn unpublished_proxy_authority_surfaces_the_signed_refusal() {
    let package = crate::test_support::package("proxyunpublished");
    let signer = type_bridge_orm::remote_signing::RemoteReplySigningKey::from_secret_bytes([9; 32]);
    let mut capabilities = type_bridge_contract::query_plan::query_plan_capability_vocabulary();
    capabilities.insert(
        CapabilityId::new(type_bridge_contract::query_remote::CAP_QUERY_REMOTE_STAGED).unwrap(),
    );
    let advertisement = RemoteCapabilities::new(
        capabilities,
        RemoteExecutorBinding::new("c-proxy-unpublished", "epoch-00000000001").unwrap(),
        signer.public_key(),
    );
    let refusal = type_bridge_orm::remote_signing::encode_unbound_staged_failure(
        None,
        &type_bridge_contract::diagnostic::Diagnostic::new(
            ErrorCode::QUERY_REMOTE_AUTHORITY_UNPUBLISHED,
            "the executor does not publish its schema authority",
        ),
        &advertisement.fingerprint().unwrap(),
        &signer,
    );
    let advertisement = advertisement.encode().unwrap();
    let (endpoint, _, _) = serve_bodies(refusal.clone(), refusal);
    let mut options =
        crate::test_support::query::proxy_options(Box::leak(endpoint.into_boxed_str()));
    options.pinned_advertisement = TypeBridgeByteView {
        data: advertisement.as_ptr(),
        length: advertisement.len(),
    };
    let mut connection = ptr::null_mut();
    let mut diagnostics = ptr::null_mut();
    // SAFETY: retained descriptors and independent output slots.
    let status = unsafe {
        type_bridge_proxy_connection_open_v1(
            &package,
            &options,
            ptr::null(),
            &mut connection,
            &mut diagnostics,
        )
    };
    assert_eq!(status, TypeBridgeStatus::Ok);
    for getter in [
        type_bridge_proxy_connection_authority_fingerprint as ProxyGetter,
        type_bridge_proxy_connection_schema_authority,
    ] {
        let mut bytes = ptr::null_mut();
        let mut diagnostics = ptr::null_mut();
        // SAFETY: a live connection and independent outputs.
        let status = unsafe { getter(connection, ptr::null(), &mut bytes, &mut diagnostics) };
        assert_ne!(status, TypeBridgeStatus::Ok);
        assert!(bytes.is_null());
        // SAFETY: the failure filled the diagnostics slot.
        assert_eq!(
            unsafe { take_code(&mut diagnostics) },
            "query_remote_authority_unpublished"
        );
    }
    // SAFETY: the slot uniquely owns the connection.
    unsafe { type_bridge_proxy_connection_close(&mut connection) };
}
