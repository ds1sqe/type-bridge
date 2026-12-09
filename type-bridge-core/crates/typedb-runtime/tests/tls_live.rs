//! Opt-in live proofs for custom-root and native-root TLS across HTTP
//! discovery, gRPC fallback, and the selected TypeDB driver band.

use std::future::Future;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use type_bridge_typedb_runtime::{
    RuntimeAnswerCancellation, RuntimeAnswerControl, RuntimeAnswerLimits, RuntimeError,
    SecureConnectError, SecureConnectOptions, SecureResult, TlsMode, TxType, TypeDBRuntime,
    database_exists_secure, delete_database_secure, embedded_driver_versions,
    ensure_database_exists_secure,
};

#[derive(Clone, Debug)]
struct ExpectedTopology {
    server_version: String,
    driver_band: u8,
    driver_version: String,
}

#[derive(Clone, Debug)]
struct LiveTlsContext {
    address: String,
    username: String,
    password: String,
    http_port: u16,
    root_ca: PathBuf,
    expected: Option<ExpectedTopology>,
    native_roots: bool,
}

impl LiveTlsContext {
    fn custom_root_options(&self) -> SecureConnectOptions {
        {
            let mut options = SecureConnectOptions::default();
            options.http_port = self.http_port;
            options.tls_mode = TlsMode::CustomRootCa(self.root_ca.clone());
            options.server_version = None;
            options
        }
    }

    fn native_root_options(&self) -> SecureConnectOptions {
        {
            let mut options = SecureConnectOptions::default();
            options.http_port = self.http_port;
            options.tls_mode = TlsMode::NativeRoots;
            options.server_version = None;
            options
        }
    }

    fn has_loopback_address(&self) -> bool {
        self.address.starts_with("127.0.0.1:") || self.address.starts_with("localhost:")
    }
}

fn required_environment(name: &str, required: bool) -> Option<String> {
    match std::env::var(name) {
        Ok(value) => Some(value),
        Err(_) if required => panic!("{name} is required by TYPE_BRIDGE_TLS_LIVE_REQUIRED=1"),
        Err(_) => None,
    }
}

fn live_tls_context() -> Option<LiveTlsContext> {
    let required = std::env::var("TYPE_BRIDGE_TLS_LIVE_REQUIRED").as_deref() == Ok("1");
    let address = required_environment("TYPEDB_TLS_ADDRESS", required)?;
    let root_ca = PathBuf::from(required_environment("TYPEDB_TLS_ROOT_CA", required)?);
    let http_port = required_environment("TYPEDB_TLS_HTTP_PORT", required)?
        .parse::<u16>()
        .expect("TYPEDB_TLS_HTTP_PORT must be a u16");
    let username = std::env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".to_owned());
    let password = std::env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".to_owned());

    let expected_server = required_environment("TYPE_BRIDGE_TLS_EXPECTED_SERVER_VERSION", required);
    let expected_band = required_environment("TYPE_BRIDGE_TLS_EXPECTED_DRIVER_BAND", required);
    let expected_driver = required_environment("TYPE_BRIDGE_TLS_EXPECTED_DRIVER_VERSION", required);
    let expected = match (expected_server, expected_band, expected_driver) {
        (Some(server_version), Some(driver_band), Some(driver_version)) => Some(ExpectedTopology {
            server_version,
            driver_band: driver_band
                .parse::<u8>()
                .expect("TYPE_BRIDGE_TLS_EXPECTED_DRIVER_BAND must be a u8"),
            driver_version,
        }),
        (None, None, None) => None,
        _ => panic!(
            "TYPE_BRIDGE_TLS_EXPECTED_SERVER_VERSION, \
             TYPE_BRIDGE_TLS_EXPECTED_DRIVER_BAND, and \
             TYPE_BRIDGE_TLS_EXPECTED_DRIVER_VERSION must be supplied together"
        ),
    };

    let native_roots = std::env::var("TYPE_BRIDGE_TLS_NATIVE_ROOTS").as_deref() == Ok("1");
    assert!(
        !required || native_roots,
        "the required CI lane must set TYPE_BRIDGE_TLS_NATIVE_ROOTS=1"
    );
    assert!(
        !required || address.starts_with("127.0.0.1:"),
        "the required CI lane must use a loopback TLS endpoint so the plaintext trap is local"
    );

    Some(LiveTlsContext {
        address,
        username,
        password,
        http_port,
        root_ca,
        expected,
        native_roots,
    })
}

fn unique_database(prefix: &str) -> String {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time follows the Unix epoch")
        .as_nanos();
    format!("{prefix}_{}_{}", std::process::id(), suffix)
}

// Hosted runners can take slightly more than ten seconds to receive TypeDB's
// close acknowledgement under a fully concurrent matrix. Keep every live
// stage bounded while leaving enough headroom to distinguish load from a hang.
const LIVE_TLS_STAGE_TIMEOUT: Duration = Duration::from_secs(30);
const FORCE_CLOSE_RELEASE_RETRY_INTERVAL: Duration = Duration::from_millis(25);
const DATABASE_DELETE_REJECTION: &str = "Database delete failed: [DBD2] TypeDB operation failed";

async fn await_live_tls_stage<T>(stage: &'static str, future: impl Future<Output = T>) -> T {
    tokio::time::timeout(LIVE_TLS_STAGE_TIMEOUT, future)
        .await
        .unwrap_or_else(|_| {
            panic!(
                "live TLS stage `{stage}` timed out after {} seconds",
                LIVE_TLS_STAGE_TIMEOUT.as_secs()
            )
        })
}

fn database_release_is_pending_after_force_close(error: &SecureConnectError) -> bool {
    matches!(
        error,
        SecureConnectError::Runtime(RuntimeError::Connection(message))
            if message == DATABASE_DELETE_REJECTION
    )
}

async fn delete_owned_database_after_force_close(
    context: &LiveTlsContext,
    database: &str,
) -> SecureResult<()> {
    let started = std::time::Instant::now();
    let mut attempts = 0_u32;
    let released = tokio::time::timeout(LIVE_TLS_STAGE_TIMEOUT, async {
        loop {
            attempts += 1;
            let result = delete_database_secure(
                &context.address,
                database,
                &context.username,
                &context.password,
                context.custom_root_options(),
            )
            .await;
            match result {
                Err(error) if database_release_is_pending_after_force_close(&error) => {
                    // This bounded cleanup poll owns the unique fixture database;
                    // DBD2 prose/nested codes are intentionally no longer exposed.
                    // It is not evidence for #196's removal gate, which requires
                    // release without a downstream retry.
                    tokio::time::sleep(FORCE_CLOSE_RELEASE_RETRY_INTERVAL).await;
                }
                result => break result,
            }
        }
    })
    .await;
    released.unwrap_or_else(|_| {
        // A server-side close that never completes keeps the database in use
        // indefinitely; report how long the in-use diagnostic persisted.
        panic!(
            "live TLS stage `raw-stop/delete-after-force-close` timed out after {:?} \
             and {attempts} delete attempts",
            started.elapsed()
        )
    })
}

#[test]
fn force_close_release_retry_classification_is_narrow() {
    let pending = SecureConnectError::Runtime(RuntimeError::Connection(
        DATABASE_DELETE_REJECTION.to_owned(),
    ));
    let wrong_diagnostic = SecureConnectError::Runtime(RuntimeError::Connection(
        "Database delete failed: [DBD2] permission denied. Caused: [SRV13]".to_owned(),
    ));
    let wrong_variant = SecureConnectError::Runtime(RuntimeError::Transaction(
        "[DBD2] Cannot delete database since it is in use. [SRV13]".to_owned(),
    ));
    let missing_server_code = SecureConnectError::Runtime(RuntimeError::Connection(
        "[DBD2] Cannot delete database since it is in use.".to_owned(),
    ));
    let missing_database_code = SecureConnectError::Runtime(RuntimeError::Connection(
        "Cannot delete database since it is in use. [SRV13]".to_owned(),
    ));

    assert!(database_release_is_pending_after_force_close(&pending));
    assert!(!database_release_is_pending_after_force_close(
        &wrong_diagnostic
    ));
    assert!(!database_release_is_pending_after_force_close(
        &wrong_variant
    ));
    assert!(!database_release_is_pending_after_force_close(
        &missing_server_code
    ));
    assert!(!database_release_is_pending_after_force_close(
        &missing_database_code
    ));
}

fn assert_expected_topology(runtime: &TypeDBRuntime, context: &LiveTlsContext) {
    let Some(expected) = &context.expected else {
        return;
    };

    assert!(
        embedded_driver_versions().iter().any(|(band, version)| {
            *band == expected.driver_band && *version == expected.driver_version
        }),
        "expected driver band {} at {}, embedded graph is {:?}",
        expected.driver_band,
        expected.driver_version,
        embedded_driver_versions()
    );

    assert_eq!(
        runtime.server_version().map(|version| version.to_string()),
        Some(expected.server_version.clone()),
        "the live server version must match the CI topology"
    );

    assert_eq!(
        runtime.supports_given_rows(),
        expected.driver_band == 10,
        "only the active official band-10 driver can transport given rows"
    );
}

/// A local endpoint that records whether the version probe speaks TLS or
/// plaintext. It closes TLS ClientHello connections immediately, forcing the
/// runtime onto its gRPC fallback. A plaintext request is recorded as a test
/// failure even if later fallback logic could otherwise recover.
struct HttpProbeTrap {
    port: u16,
    stop: Arc<AtomicBool>,
    saw_tls_client_hello: Arc<AtomicBool>,
    saw_plaintext_get: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl HttpProbeTrap {
    fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind HTTP probe trap");
        let port = listener.local_addr().expect("probe trap address").port();
        listener
            .set_nonblocking(true)
            .expect("make HTTP probe trap nonblocking");

        let stop = Arc::new(AtomicBool::new(false));
        let saw_tls_client_hello = Arc::new(AtomicBool::new(false));
        let saw_plaintext_get = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let worker_saw_tls = Arc::clone(&saw_tls_client_hello);
        let worker_saw_plaintext = Arc::clone(&saw_plaintext_get);
        let worker = thread::spawn(move || {
            while !worker_stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _peer)) => {
                        stream
                            .set_read_timeout(Some(Duration::from_secs(2)))
                            .expect("set probe trap read timeout");
                        let mut bytes = [0_u8; 4096];
                        if let Ok(read) = stream.read(&mut bytes)
                            && read > 0
                        {
                            if bytes[0] == 0x16 {
                                worker_saw_tls.store(true, Ordering::Release);
                            }
                            if bytes[0] == b'G' {
                                worker_saw_plaintext.store(true, Ordering::Release);
                                let _ = stream.write_all(
                                    b"HTTP/1.1 400 Bad Request\r\n\
                                      Content-Length: 0\r\n\
                                      Connection: close\r\n\r\n",
                                );
                            }
                        }
                        let _ = stream.shutdown(Shutdown::Both);
                    }
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("HTTP probe trap accept failed: {error}"),
                }
            }
        });

        Self {
            port,
            stop,
            saw_tls_client_hello,
            saw_plaintext_get,
            worker: Some(worker),
        }
    }

    fn finish(mut self) -> (bool, bool) {
        self.stop.store(true, Ordering::Release);
        self.worker
            .take()
            .expect("probe trap worker exists")
            .join()
            .expect("probe trap worker did not panic");
        (
            self.saw_tls_client_hello.load(Ordering::Acquire),
            self.saw_plaintext_get.load(Ordering::Acquire),
        )
    }
}

impl Drop for HttpProbeTrap {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn custom_root_http_discovery_and_grpc_lifecycle_live() {
    let Some(context) = live_tls_context() else {
        eprintln!(
            "skipping live TLS transport test: set TYPEDB_TLS_ADDRESS, \
             TYPEDB_TLS_HTTP_PORT, and TYPEDB_TLS_ROOT_CA"
        );
        return;
    };
    let database = unique_database("tb_tls_runtime");
    let options = context.custom_root_options();

    ensure_database_exists_secure(
        &context.address,
        &database,
        &context.username,
        &context.password,
        options.clone(),
    )
    .await
    .expect("custom-root lifecycle creates a database over TLS");
    assert!(
        database_exists_secure(
            &context.address,
            &database,
            &context.username,
            &context.password,
            options.clone(),
        )
        .await
        .expect("custom-root lifecycle checks a database over TLS")
    );

    let runtime = TypeDBRuntime::connect_secure(
        &context.address,
        &context.username,
        &context.password,
        options.clone(),
    )
    .await
    .expect("custom-root HTTP discovery and gRPC connection both succeed");
    assert_expected_topology(&runtime, &context);
    drop(runtime);

    delete_database_secure(
        &context.address,
        &database,
        &context.username,
        &context.password,
        options,
    )
    .await
    .expect("custom-root lifecycle deletes the database over TLS");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn custom_root_raw_stop_requires_force_close_before_delete_live() {
    let Some(context) = live_tls_context() else {
        eprintln!(
            "skipping live TLS raw-stop cleanup test: set TYPEDB_TLS_ADDRESS, \
             TYPEDB_TLS_HTTP_PORT, and TYPEDB_TLS_ROOT_CA"
        );
        return;
    };
    let database = unique_database("tb_tls_terminal_close");
    let runtime = await_live_tls_stage(
        "raw-stop/connect",
        TypeDBRuntime::connect_secure(
            &context.address,
            &context.username,
            &context.password,
            context.custom_root_options(),
        ),
    )
    .await
    .expect("custom-root terminal-close runtime connects over TLS");
    assert_expected_topology(&runtime, &context);
    await_live_tls_stage(
        "raw-stop/create-database",
        runtime.create_database(&database),
    )
    .await
    .expect("terminal-close database is created over TLS");

    let mut schema = await_live_tls_stage(
        "raw-stop/open-schema",
        runtime.open_transaction(&database, TxType::Schema),
    )
    .await
    .expect("terminal-close schema transaction opens over TLS");
    await_live_tls_stage(
        "raw-stop/define-schema",
        schema.query("define entity tls-terminal-close-person;"),
    )
    .await
    .expect("terminal-close schema is defined over TLS");
    await_live_tls_stage("raw-stop/commit-schema", schema.commit())
        .await
        .expect("terminal-close schema commits over TLS");
    drop(schema);

    let mut write = await_live_tls_stage(
        "raw-stop/open-write",
        runtime.open_transaction(&database, TxType::Write),
    )
    .await
    .expect("terminal-close write transaction opens over TLS");
    await_live_tls_stage(
        "raw-stop/insert",
        write.query(
            "insert $first isa tls-terminal-close-person; \
             $second isa tls-terminal-close-person; \
             $third isa tls-terminal-close-person;",
        ),
    )
    .await
    .expect("terminal-close rows are inserted over TLS");
    await_live_tls_stage("raw-stop/commit-write", write.commit())
        .await
        .expect("terminal-close rows commit over TLS");
    drop(write);

    let mut read = await_live_tls_stage(
        "raw-stop/open-read",
        runtime.open_transaction(&database, TxType::Read),
    )
    .await
    .expect("terminal-close read transaction opens over TLS");
    let mut stop_after_first = |_item| Ok(RuntimeAnswerControl::Stop);
    let stats = await_live_tls_stage(
        "raw-stop/query",
        read.query_bounded(
            "match $person isa tls-terminal-close-person; select $person;",
            RuntimeAnswerLimits {
                max_items: 3,
                max_bytes: 1024 * 1024,
                deadline: None,
                cancellation: RuntimeAnswerCancellation::default(),
            },
            &mut stop_after_first,
        ),
    )
    .await
    .expect("bounded TLS query delivers its first row");
    assert_eq!(stats.processed_items, 1);
    assert!(stats.stopped_early);
    // Stopping leaves a resumable driver stream. The active transaction
    // retains the connection, so shutdown must reject without invalidating it.
    assert!(matches!(
        runtime.force_close(),
        Err(RuntimeError::ResourceLimit {
            code: type_bridge_contract::error_code::ErrorCode::RESOURCE_IN_USE,
            ..
        })
    ));
    // Release the child locally before terminating the driver. The server
    // release check below still proves deletion and immediate name reuse.
    drop(read);
    runtime
        .force_close()
        .expect("TLS connection closes after its transaction is released");
    drop(runtime);

    delete_owned_database_after_force_close(&context, &database)
        .await
        .expect("a fresh TLS connection deletes the database after force-close");
    assert!(
        !await_live_tls_stage(
            "raw-stop/verify-deleted",
            database_exists_secure(
                &context.address,
                &database,
                &context.username,
                &context.password,
                context.custom_root_options(),
            ),
        )
        .await
        .expect("TLS database lookup works after raw-stop cleanup")
    );
    await_live_tls_stage(
        "raw-stop/recreate",
        ensure_database_exists_secure(
            &context.address,
            &database,
            &context.username,
            &context.password,
            context.custom_root_options(),
        ),
    )
    .await
    .expect("the same TLS database name is immediately reusable");
    await_live_tls_stage(
        "raw-stop/final-delete",
        delete_database_secure(
            &context.address,
            &database,
            &context.username,
            &context.password,
            context.custom_root_options(),
        ),
    )
    .await
    .expect("TLS raw-stop fixture cleans up");
}

/// A transaction closed while a bounded stream is paused must complete its
/// server-side close: the close acknowledgement arrives and the database is
/// deletable on the first attempt. TypeDB can wedge that close when bounded
/// queries request a prefetch of one (see `BOUNDED_QUERY_PREFETCH_SIZE`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn custom_root_close_after_early_stop_releases_database_live() {
    let Some(context) = live_tls_context() else {
        eprintln!(
            "skipping live TLS early-stop close test: set TYPEDB_TLS_ADDRESS, \
             TYPEDB_TLS_HTTP_PORT, and TYPEDB_TLS_ROOT_CA"
        );
        return;
    };
    let database = unique_database("tb_tls_early_stop_close");
    let runtime = await_live_tls_stage(
        "early-stop/connect",
        TypeDBRuntime::connect_secure(
            &context.address,
            &context.username,
            &context.password,
            context.custom_root_options(),
        ),
    )
    .await
    .expect("early-stop runtime connects over TLS");
    await_live_tls_stage("early-stop/create", runtime.create_database(&database))
        .await
        .expect("early-stop database is created over TLS");

    let mut schema = await_live_tls_stage(
        "early-stop/open-schema",
        runtime.open_transaction(&database, TxType::Schema),
    )
    .await
    .expect("early-stop schema transaction opens");
    await_live_tls_stage(
        "early-stop/define",
        schema.query("define entity tls-early-stop-person;"),
    )
    .await
    .expect("early-stop schema is defined");
    await_live_tls_stage("early-stop/commit-schema", schema.commit())
        .await
        .expect("early-stop schema commits");
    drop(schema);

    let mut write = await_live_tls_stage(
        "early-stop/open-write",
        runtime.open_transaction(&database, TxType::Write),
    )
    .await
    .expect("early-stop write transaction opens");
    await_live_tls_stage(
        "early-stop/insert",
        write.query(
            "insert $a isa tls-early-stop-person; $b isa tls-early-stop-person; \
             $c isa tls-early-stop-person; $d isa tls-early-stop-person; \
             $e isa tls-early-stop-person;",
        ),
    )
    .await
    .expect("early-stop rows are inserted");
    await_live_tls_stage("early-stop/commit-write", write.commit())
        .await
        .expect("early-stop rows commit");
    drop(write);

    let mut read = await_live_tls_stage(
        "early-stop/open-read",
        runtime.open_transaction(&database, TxType::Read),
    )
    .await
    .expect("early-stop read transaction opens");
    let mut stop_after_first = |_item| Ok(RuntimeAnswerControl::Stop);
    let stats = await_live_tls_stage(
        "early-stop/query",
        read.query_bounded(
            "match $person isa tls-early-stop-person; select $person;",
            RuntimeAnswerLimits {
                max_items: 5,
                max_bytes: 1024 * 1024,
                deadline: None,
                cancellation: RuntimeAnswerCancellation::default(),
            },
            &mut stop_after_first,
        ),
    )
    .await
    .expect("bounded TLS query delivers its first row");
    assert!(stats.stopped_early);
    await_live_tls_stage("early-stop/close", read.close())
        .await
        .expect("the server acknowledges closing a paused bounded stream");
    drop(read);

    // The close acknowledgement follows the server's release of the
    // transaction, so deletion needs no release retry.
    await_live_tls_stage("early-stop/delete", runtime.delete_database(&database))
        .await
        .expect("the database is free immediately after the acknowledged close");
    runtime
        .force_close()
        .expect("early-stop connection closes after its transaction is released");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn https_failure_refuses_discovery_without_plaintext_live() {
    let Some(context) = live_tls_context() else {
        eprintln!("skipping live TLS discovery refusal test: TLS endpoint variables are not set");
        return;
    };
    if !context.has_loopback_address() {
        eprintln!("skipping local plaintext trap for non-loopback TLS endpoint");
        return;
    }

    // Unknown versions require HTTP discovery (no gRPC fallback since band 8
    // was removed); a failed HTTPS probe refuses and never retries plaintext.
    let trap = HttpProbeTrap::start();
    let mut options = context.custom_root_options();
    options.http_port = trap.port;
    let error = tokio::time::timeout(
        Duration::from_secs(30),
        TypeDBRuntime::connect_secure(
            &context.address,
            &context.username,
            &context.password,
            options,
        ),
    )
    .await
    .expect("failed HTTPS discovery must be bounded")
    .err()
    .expect("a failed HTTPS version probe refuses the connection");
    let (saw_tls_client_hello, saw_plaintext_get) = trap.finish();

    let message = error.to_string();
    assert!(
        message.contains("TypeDB version discovery requires a reachable HTTP version endpoint"),
        "{message}"
    );
    assert!(!message.contains(&context.password), "{message}");
    assert!(
        saw_tls_client_hello,
        "the failing HTTP discovery attempt must start with a TLS ClientHello"
    );
    assert!(
        !saw_plaintext_get,
        "an enabled HTTP discovery path must never retry a plaintext GET"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_roots_cover_http_and_selected_grpc_band_live() {
    let Some(context) = live_tls_context() else {
        eprintln!("skipping native-root TLS test: TLS endpoint variables are not set");
        return;
    };
    if !context.native_roots {
        eprintln!(
            "skipping native-root TLS test: set TYPE_BRIDGE_TLS_NATIVE_ROOTS=1 \
             after configuring the fixture root as a native trust input"
        );
        return;
    }

    let runtime = TypeDBRuntime::connect_secure(
        &context.address,
        &context.username,
        &context.password,
        context.native_root_options(),
    )
    .await
    .expect("native roots trust the CI-installed fixture root for HTTP and gRPC");
    assert_expected_topology(&runtime, &context);
    assert!(
        !runtime
            .database_exists(&unique_database("tb_tls_native_absent"))
            .await
            .expect("native-root driver performs a live TLS round trip"),
        "the fresh native-root probe database must not already exist"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_only_grpc_endpoint_rejects_plaintext_live() {
    let Some(context) = live_tls_context() else {
        eprintln!("skipping plaintext rejection test: TLS endpoint variables are not set");
        return;
    };
    let Some(expected) = &context.expected else {
        eprintln!("skipping plaintext rejection test: expected live topology is not set");
        return;
    };
    let options = {
        let mut options = SecureConnectOptions::default();
        options.http_port = context.http_port;
        options.tls_mode = TlsMode::Disabled;
        options.server_version = Some(
            expected
                .server_version
                .parse()
                .expect("expected server version must parse"),
        );
        options
    };
    let database = unique_database("tb_plaintext_must_fail");

    let plaintext_round_trip_succeeded = tokio::time::timeout(Duration::from_secs(15), async {
        match TypeDBRuntime::connect_secure(
            &context.address,
            &context.username,
            &context.password,
            options,
        )
        .await
        {
            Ok(runtime) => runtime.database_exists(&database).await.is_ok(),
            Err(_) => false,
        }
    })
    .await
    .expect("plaintext rejection must be bounded");
    assert!(
        !plaintext_round_trip_succeeded,
        "the host endpoint used by the fallback proof must not accept plaintext gRPC"
    );
}

#[test]
fn custom_root_runtime_survives_separate_block_on_calls_live() {
    let Some(context) = live_tls_context() else {
        eprintln!(
            "skipping split-block_on TLS test: set TYPEDB_TLS_ADDRESS, \
             TYPEDB_TLS_HTTP_PORT, and TYPEDB_TLS_ROOT_CA"
        );
        return;
    };
    let database = unique_database("tb_tls_split_runtime");
    let runtime = tokio::runtime::Runtime::new().expect("Tokio runtime");
    let connected = runtime
        .block_on(TypeDBRuntime::connect_secure(
            &context.address,
            &context.username,
            &context.password,
            context.custom_root_options(),
        ))
        .expect("custom-root connection survives the first block_on boundary");
    runtime
        .block_on(connected.create_database(&database))
        .expect("a later block_on can create a database over the retained TLS driver");
    assert!(
        runtime
            .block_on(connected.database_exists(&database))
            .expect("a later block_on can query lifecycle state")
    );
    runtime
        .block_on(connected.delete_database(&database))
        .expect("a later block_on can delete the database");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closed_port_reports_unavailable_live() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("reserve a closed test port");
    let address = listener.local_addr().unwrap().to_string();
    drop(listener);
    let version = "3.16.0";
    let error = TypeDBRuntime::connect_secure(&address, "admin", "SECRET_SENTINEL", {
        let mut options = SecureConnectOptions::default();
        options.http_port = 1;
        options.tls_mode = TlsMode::Disabled;
        options.server_version = Some(version.parse().unwrap());
        options
    })
    .await
    .err()
    .expect("a closed port must reject connection");
    let message = error.to_string();
    assert!(message.contains("Failed to connect:"), "{message}");
    assert!(
        message.contains("TypeDB transport failed: connection refused or unavailable"),
        "{message}"
    );
    assert!(message.contains("[CXN"), "{message}");
    assert!(!message.contains("SECRET_SENTINEL"), "{message}");
    assert!(!message.contains(&address), "{message}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_tls_trust_reports_tls_kind_live() {
    let Some(context) = live_tls_context() else {
        eprintln!("skipping wrong-trust proof: TLS endpoint variables are not set");
        return;
    };
    // This existing CA fixture is distinct from tests/fixtures/tls/root-ca.pem.
    let wrong_ca = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/root-ca.pem");
    let error =
        TypeDBRuntime::connect_secure(&context.address, &context.username, "SECRET_SENTINEL", {
            let mut options = SecureConnectOptions::default();
            options.http_port = context.http_port;
            options.tls_mode = TlsMode::CustomRootCa(wrong_ca.clone());
            options.server_version = None;
            options
        })
        .await
        .err()
        .expect("the unrelated CA must fail TLS admission");
    let message = error.to_string();
    assert!(
        message.contains(
            "HTTP version probe failed: could not reach TypeDB HTTP version endpoint: \
             TLS/certificate failure; ensure the TypeDB HTTP endpoint is reachable"
        ),
        "{message}"
    );
    assert!(!message.contains("SECRET_SENTINEL"), "{message}");
    assert!(!message.contains(&context.address), "{message}");
    assert!(
        !message.contains(&wrong_ca.display().to_string()),
        "{message}"
    );
    let Some(expected) = &context.expected else {
        return;
    };
    let error =
        TypeDBRuntime::connect_secure(&context.address, &context.username, &context.password, {
            let mut options = SecureConnectOptions::default();
            options.http_port = context.http_port;
            options.tls_mode = TlsMode::CustomRootCa(wrong_ca);
            options.server_version = Some(expected.server_version.parse().unwrap());
            options
        })
        .await
        .err()
        .expect("the unrelated CA must also fail direct gRPC admission");
    let message = error.to_string();
    assert!(
        message.contains("TypeDB transport failed: TLS/certificate failure"),
        "{message}"
    );
    assert!(!message.contains(&context.address), "{message}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn incorrect_credentials_report_authentication_live() {
    let Some(context) = live_tls_context() else {
        eprintln!("skipping authentication proof: TLS endpoint variables are not set");
        return;
    };
    let error = TypeDBRuntime::connect_secure(
        &context.address,
        &context.username,
        "SECRET_SENTINEL",
        context.custom_root_options(),
    )
    .await
    .err()
    .expect("incorrect credentials must reject connection");
    let message = error.to_string();
    assert!(message.contains("Failed to connect:"), "{message}");
    assert!(
        message.contains("TypeDB transport failed: authentication failure"),
        "{message}"
    );
    assert!(message.contains("[CXN"), "{message}");
    assert!(!message.contains("SECRET_SENTINEL"), "{message}");
    assert!(!message.contains(&context.address), "{message}");
}
