use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::fs::OpenOptions;
use std::future::Future;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration as StdDuration;

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use type_bridge::__codegen::{EncodedScalar, IntoEncodedScalar};
use type_bridge::{ErrorCode, AnswerCancellation, AnswerTransport, Connection, ConnectionOptions, Database, DirectConnectionPolicy, Error, ErrorCategory, ErrorDetail, ErrorPathSegment, ProxyConnectionPolicy, ProxyDatabase, ProxyEndpoint, ProxyExchange, QueryDiagnosticPathKind, QueryExecutionResourceLimits, TlsPolicy};
use type_bridge::step::{
    RowStage as _, collect, count, cross, max, mean, median, min, plan, reachable, select, std, sum,
};
use type_bridge_generated_schema::*;
use type_bridge_generated_schema::{Actor, Aliases, AppSchema, CanonicalDouble, Container, Contractor, Counter, Date, DateTime, DateTimeTz, Decimal, Duration, Employee, EmployeeFamily, Employment, Event, FooBar, Identifier, Interaction, Manager, ManagerNote, Membership, MembershipFamily, MembershipMemberPlayer, NetworkLink, Nickname, PROJECTION_FINGERPRINT_JSON, Party, PartyFamily, PartyName, Person, PlainActivity, Rank, Robot, RobotId, SCHEMA, SEMANTIC_SCHEMA_FINGERPRINT_JSON, Score, ScoreGte, ValBool, ValConstrained, ValDate, ValDatetime, ValDatetimeTz, ValDecimal, ValDouble, ValDuration, plays_event_container_item};

/// A step insert of a person with every required member set.
macro_rules! person_insert {
    ($identifier:expr) => {
        Person::insert()
            .identifier($identifier)
            .score(70)
            .val_bool(true)
            .val_constrained(55)
            .val_date(Date::try_new("2026-08-03").unwrap())
            .val_datetime(DateTime::try_new("2026-08-03T03:55:00").unwrap())
            .val_datetime_tz(DateTimeTz::try_new("2026-08-03T03:55:00Z").unwrap())
            .val_decimal(Decimal::try_new("128.45").unwrap())
            .val_double(8.14)
            .val_duration(Duration::try_new("P6D").unwrap())
    };
}

/// An HTTP exchange that counts its `/v3/staged` requests, for journeys that
/// assert how many exchanges a terminal performs. Connections that only need
/// a working proxy use the built-in transport through [`ProxyEndpoint`].
struct HttpTransport {
    client: reqwest::Client,
    base_url: String,
    exchange_count: Arc<AtomicUsize>,
}

impl HttpTransport {
    fn recording(base_url: String, exchange_count: Arc<AtomicUsize>) -> Self {
        Self {
            client: reqwest::Client::new(),
            base_url,
            exchange_count,
        }
    }
}

impl ProxyExchange for HttpTransport {
    fn capabilities(
        &self,
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + '_>> {
        Box::pin(async move {
            let response = self
                .client
                .get(format!("{}/v3/capabilities", self.base_url))
                .send()
                .await
                .map_err(transport_error)?
                .error_for_status()
                .map_err(transport_error)?;
            let bytes = response.bytes().await.map_err(transport_error)?.to_vec();
            if !bytes
                .windows(b"typebridge.query-remote-capabilities/v1".len())
                .any(|window| window == b"typebridge.query-remote-capabilities/v1")
            {
                return Err(type_bridge::Error::remote(
                    "remote_capability_advertisement",
                    format!(
                        "remote capability discovery returned a non-advertisement: {}",
                        String::from_utf8_lossy(&bytes)
                    ),
                    None,
                ));
            }
            Ok(bytes)
        })
    }

    fn exchange<'a>(
        &'a self,
        request: &'a [u8],
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + 'a>> {
        Box::pin(async move {
            self.exchange_count.fetch_add(1, Ordering::SeqCst);
            Ok(self
                .client
                .post(format!("{}/v3/staged", self.base_url))
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(request.to_vec())
                .send()
                .await
                .map_err(transport_error)?
                .bytes()
                .await
                .map_err(transport_error)?
                .to_vec())
        })
    }
}

struct CancelBeforeDecodeTransport {
    inner: HttpTransport,
    cancellation: AnswerCancellation,
    response_completed: Arc<AtomicBool>,
}

impl ProxyExchange for CancelBeforeDecodeTransport {
    fn capabilities(
        &self,
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + '_>> {
        self.inner.capabilities()
    }

    fn exchange<'a>(
        &'a self,
        request: &'a [u8],
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + 'a>> {
        Box::pin(async move {
            let response = self.inner.exchange(request).await?;
            self.response_completed.store(true, Ordering::SeqCst);
            self.cancellation.cancel();
            Ok(response)
        })
    }
}

struct CallerAbortProbeTransport {
    cancellation: AnswerCancellation,
}

impl ProxyExchange for CallerAbortProbeTransport {
    fn capabilities(
        &self,
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + '_>> {
        Box::pin(async {
            Err(Error::remote(
                "caller_transport_probe_only",
                "caller transport probe has no capability endpoint",
                None,
            ))
        })
    }

    fn exchange<'a>(
        &'a self,
        _request: &'a [u8],
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + 'a>> {
        Box::pin(std::future::poll_fn(move |context| {
            if self.cancellation.is_cancelled() {
                std::task::Poll::Ready(Err(Error::remote(
                    "caller_transport_aborted",
                    "caller transport stopped its own exchange",
                    None,
                )))
            } else {
                context.waker().wake_by_ref();
                std::task::Poll::Pending
            }
        }))
    }
}

fn transport_error(error: reqwest::Error) -> type_bridge::Error {
    type_bridge::Error::remote("remote_transport", error.to_string(), Some(Box::new(error)))
}

fn connection_options() -> ConnectionOptions {
    let address = env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1729".to_owned());
    let database = env::var("TYPE_BRIDGE_RUST_PROJECTION_INTG_DATABASE")
        .unwrap_or_else(|_| format!("type_bridge_rust_projection_live_{}", std::process::id()));
    let username = env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".to_owned());
    let password = env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".to_owned());
    let http_port = env::var("TYPEDB_HTTP_PORT")
        .unwrap_or_else(|_| "8000".to_owned())
        .parse()
        .expect("TYPEDB_HTTP_PORT is a valid nonzero u16");

    let options = ConnectionOptions::new(address, database)
        .credentials(username, password)
        .http_port(http_port);
    if env::var("TYPE_BRIDGE_RUST_PROJECTION_TLS").as_deref() == Ok("1") {
        options.tls(true)
    } else {
        options
    }
}

async fn database() -> Database<AppSchema> {
    Database::connect(connection_options())
        .await
        .expect("live projection database connects")
        .with_schema(SCHEMA)
        .expect("schema binding handshake succeeds")
}

const SDK_MANIFEST_PATH: &str = "tests/contracts/sdk_conformance/manifest.json";
const SDK_SCHEMA_PATH: &str = "type-bridge-core/crates/schema-codegen/tests/acceptance/schema.yaml";
const SDK_PROVIDER_SCHEMA_PATH: &str =
    "type-bridge-core/crates/schema-codegen/tests/acceptance/provider.tql";
const SDK_QUERIES_CATALOG_PATH: &str = "tests/contracts/sdk_conformance/queries/catalog.json";
const SDK_QUERIES_JOURNEY_PATH: &str = "tests/contracts/sdk_conformance/queries/journey.json";
/// Matrix entries the harness selected for this run's semantic profile, keyed
/// `sdk-vN`; each carries `semantic_profile`, `live_server_version`, and for
/// queries and models `expected_fingerprints`.
const SDK_PROFILE_ENTRIES_ENV: &str = "TYPE_BRIDGE_SDK_PROFILE_ENTRIES";

fn sdk_matrix_entry(suite: &str) -> Value {
    let entries: Value = serde_json::from_str(
        &env::var(SDK_PROFILE_ENTRIES_ENV)
            .unwrap_or_else(|_| panic!("{SDK_PROFILE_ENTRIES_ENV} is required")),
    )
    .unwrap_or_else(|error| panic!("{SDK_PROFILE_ENTRIES_ENV} is JSON: {error}"));
    let entry = entries[suite].clone();
    assert!(
        entry.is_object(),
        "{SDK_PROFILE_ENTRIES_ENV} carries the {suite} entry"
    );
    entry
}

fn sdk_matrix_profile(entry: &Value) -> &str {
    sdk_string(&entry["semantic_profile"], "sdk matrix semantic profile")
}

fn sdk_env_path(name: &str) -> PathBuf {
    PathBuf::from(env::var_os(name).unwrap_or_else(|| panic!("{name} is required")))
}

fn sdk_string<'a>(value: &'a Value, label: &str) -> &'a str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("{label} must be a JSON string"))
}

fn sdk_typed_field<'a>(fields: &'a Value, name: &str, kind: &str) -> &'a Value {
    let value = fields
        .get(name)
        .unwrap_or_else(|| panic!("sdk person field is missing: {name}"));
    assert_eq!(
        sdk_string(&value["kind"], "sdk field kind"),
        kind,
        "sdk person field has the wrong scalar domain: {name}"
    );
    value
}

fn sdk_field_string(fields: &Value, name: &str, kind: &str) -> String {
    sdk_string(
        &sdk_typed_field(fields, name, kind)["value"],
        "sdk field value",
    )
    .to_owned()
}

fn sdk_field_long(fields: &Value, name: &str) -> i64 {
    sdk_string(
        &sdk_typed_field(fields, name, "long")["value"],
        "sdk long value",
    )
    .parse()
    .unwrap_or_else(|_| panic!("sdk long value is invalid: {name}"))
}

fn sdk_field_double(fields: &Value, name: &str) -> f64 {
    let bits = sdk_string(
        &sdk_typed_field(fields, name, "double")["bits"],
        "sdk double bits",
    );
    assert_eq!(bits.len(), 16, "sdk double bits must be 16 hex digits");
    let bits = u64::from_str_radix(bits, 16).expect("sdk double bits are hexadecimal");
    let value = f64::from_bits(bits);
    assert!(value.is_finite(), "sdk double must be finite");
    value
}

fn sdk_aliases(fields: &Value) -> Vec<String> {
    fields["aliases"]
        .as_array()
        .expect("sdk aliases must be an array")
        .iter()
        .map(|value| {
            assert_eq!(sdk_string(&value["kind"], "sdk alias kind"), "string");
            sdk_string(&value["value"], "sdk alias value").to_owned()
        })
        .collect()
}

fn sdk_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn sdk_source_identity(path: &str, bytes: &[u8]) -> Value {
    json!({"path": path, "sha256": sdk_sha256(bytes)})
}

fn sort_sdk_json(value: &mut Value) {
    match value {
        Value::Array(values) => {
            for value in values {
                sort_sdk_json(value);
            }
        }
        Value::Object(values) => {
            for value in values.values_mut() {
                sort_sdk_json(value);
            }
            let mut entries = std::mem::take(values).into_iter().collect::<Vec<_>>();
            entries.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
            values.extend(entries);
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

fn validate_sdk_report_path(path: &Path) {
    let raw = path.to_str().expect("SDK report must be UTF-8");
    assert!(raw.len() <= 4096, "SDK report exceeds 4096 UTF-8 bytes");
    assert!(path.is_absolute(), "SDK report must be absolute");
    let parent = path.parent().expect("SDK report must have a parent");
    let parent_metadata =
        fs::symlink_metadata(parent).expect("SDK report parent must already exist");
    assert!(
        parent_metadata.is_dir() && !parent_metadata.file_type().is_symlink(),
        "SDK report parent must be a non-symlink directory"
    );
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => panic!("SDK report destination must be absent"),
        Err(error) => panic!("SDK report is not inspectable: {error}"),
    }
}

fn publish_sdk_report(path: &Path, mut report: Value) {
    validate_sdk_report_path(path);
    sort_sdk_json(&mut report);
    let mut bytes = serde_json::to_vec(&report).expect("sdk report serializes");
    bytes.push(b'\n');
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .expect("SDK report must name a UTF-8 file");
    let temporary = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    struct RemoveTemporary(PathBuf);
    impl Drop for RemoveTemporary {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let temporary_guard = RemoveTemporary(temporary.clone());
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .expect("sdk report temporary file is created without replacement");
    file.write_all(&bytes)
        .expect("sdk report temporary file is written");
    file.sync_all()
        .expect("sdk report temporary file is synchronized");
    drop(file);
    fs::hard_link(&temporary, path)
        .expect("sdk report is atomically published without replacement");
    fs::remove_file(&temporary).expect("sdk report temporary link is removed");
    drop(temporary_guard);
    let metadata = fs::symlink_metadata(path).expect("published sdk report is inspectable");
    assert!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "published sdk report must be a regular file"
    );
}

fn sdk_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        output.push(ALPHABET[(first >> 2) as usize] as char);
        output.push(ALPHABET[(((first & 3) << 4) | (second >> 4)) as usize] as char);
        output.push(if chunk.len() > 1 {
            ALPHABET[(((second & 15) << 2) | (third >> 6)) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            ALPHABET[(third & 63) as usize] as char
        } else {
            '='
        });
    }
    output
}

fn sdk_version_endpoint() -> String {
    assert_ne!(
        env::var("TYPE_BRIDGE_RUST_PROJECTION_TLS").as_deref(),
        Ok("1"),
        "sdk evidence is accepted only from the plaintext lane"
    );
    let address = env::var("TYPEDB_ADDRESS").unwrap_or_else(|_| "localhost:1729".to_owned());
    let address_url = if address.contains("://") {
        address
    } else {
        format!("http://{address}")
    };
    let parsed = reqwest::Url::parse(&address_url)
        .expect("TYPEDB_ADDRESS can be parsed for the sdk version probe");
    let host = parsed
        .host_str()
        .expect("TYPEDB_ADDRESS has a host for the sdk version probe");
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    let http_port = env::var("TYPEDB_HTTP_PORT")
        .unwrap_or_else(|_| "8000".to_owned())
        .parse::<u16>()
        .expect("TYPEDB_HTTP_PORT is a valid nonzero u16");
    assert_ne!(http_port, 0, "TYPEDB_HTTP_PORT must be nonzero");
    format!("http://{host}:{http_port}/v1/version")
}

async fn require_sdk_server_version(entry: &Value) {
    let expected = sdk_string(&entry["live_server_version"], "sdk matrix live server");
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(StdDuration::from_secs(30))
        .build()
        .expect("sdk version-probe client builds");
    let mut response = client
        .get(sdk_version_endpoint())
        .send()
        .await
        .expect("sdk TypeDB version probe succeeds");
    assert_eq!(
        response.status(),
        reqwest::StatusCode::OK,
        "sdk TypeDB version probe returns HTTP 200"
    );
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .expect("sdk TypeDB version body is readable")
    {
        assert!(
            body.len().saturating_add(chunk.len()) <= 4096,
            "sdk TypeDB version body exceeds 4096 bytes"
        );
        body.extend_from_slice(&chunk);
    }
    assert!(!body.is_empty(), "sdk TypeDB version body is empty");
    let document: Value =
        serde_json::from_slice(&body).expect("sdk TypeDB version body is valid JSON");
    assert_eq!(
        document.get("version").and_then(Value::as_str),
        Some(expected),
        "sdk evidence requires the actual detected TypeDB server version {expected}"
    );
}

type SdkQueriesObservationKey = (String, String);

fn sdk_queries_observation_key(
    observation_ref: &str,
    proof_kind: &str,
) -> SdkQueriesObservationKey {
    (observation_ref.to_owned(), proof_kind.to_owned())
}

fn sdk_queries_results(
    catalog: &Value,
    observations: &BTreeMap<SdkQueriesObservationKey, Value>,
) -> Vec<Value> {
    let mut capabilities = BTreeMap::new();
    for case in catalog["cases"]
        .as_array()
        .expect("queries catalog cases must be an array")
    {
        let case_id = sdk_string(&case["id"], "queries case ID").to_owned();
        let capability = sdk_string(&case["capability_id"], "queries capability ID").to_owned();
        assert!(
            capabilities.insert(case_id, capability).is_none(),
            "queries catalog contains a duplicate case"
        );
    }
    let selected = catalog["selected_proofs"]
        .as_array()
        .expect("queries selected proofs must be an array");
    assert_eq!(selected.len(), 35, "queries report requires 35 proofs");
    let mut required = BTreeMap::new();
    let mut rows = selected
        .iter()
        .map(|proof| {
            let case_id = sdk_string(&proof["case_id"], "queries selected case ID").to_owned();
            let proof_kind =
                sdk_string(&proof["proof_kind"], "queries selected proof kind").to_owned();
            let observation_ref = sdk_string(
                &proof["observation_ref"],
                "queries selected observation reference",
            )
            .to_owned();
            let capability_id = capabilities
                .get(&case_id)
                .unwrap_or_else(|| panic!("selected queries case is unknown: {case_id}"))
                .clone();
            let key = sdk_queries_observation_key(&observation_ref, &proof_kind);
            assert!(
                required.insert(key.clone(), ()).is_none(),
                "queries selected proof is duplicated: {case_id}/{proof_kind}"
            );
            let observation = observations
                .get(&key)
                .unwrap_or_else(|| {
                    panic!("selected queries observation is absent: {observation_ref}/{proof_kind}")
                })
                .clone();
            (case_id, capability_id, proof_kind, observation)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        observations.keys().collect::<Vec<_>>(),
        required.keys().collect::<Vec<_>>(),
        "queries producer must emit exactly the selected observation lanes"
    );
    rows.sort_by(|left, right| (&left.0, &left.2).cmp(&(&right.0, &right.2)));
    rows.into_iter()
        .map(|(case_id, capability_id, proof_kind, observation)| {
            json!({
                "case_id": case_id,
                "capability_id": capability_id,
                "proof_kind": proof_kind,
                "outcome": "passed",
                "observation": observation,
            })
        })
        .collect()
}

fn sdk_queries_provider_proofs() -> BTreeMap<SdkQueriesObservationKey, Value> {
    let raw = env::var("TYPE_BRIDGE_SDK_QUERIES_VALIDATED_OBSERVATIONS")
        .expect("outer harness must supply validated queries observations");
    assert!(
        raw.len() <= 64 * 1024,
        "validated queries observations exceed 64 KiB"
    );
    let observations: BTreeMap<String, Value> = serde_json::from_str(&raw)
        .expect("outer-validated queries observations are canonical JSON");
    let allowed = [
        sdk_queries_observation_key("cancellation_direct", "direct_runtime"),
        sdk_queries_observation_key("cancellation_remote", "remote_runtime"),
        sdk_queries_observation_key("remote_structured_diagnostic", "diagnostic"),
    ];
    assert_eq!(
        observations.keys().map(String::as_str).collect::<Vec<_>>(),
        allowed
            .iter()
            .map(|(observation_ref, proof_kind)| format!("{observation_ref}/{proof_kind}"))
            .collect::<Vec<_>>(),
        "outer-validated queries observations have incomplete lane coverage"
    );
    allowed
        .into_iter()
        .map(|key| {
            let (observation_ref, proof_kind) = (&key.0, &key.1);
            let serialized_key = format!("{observation_ref}/{proof_kind}");
            let observation = observations
                .get(&serialized_key)
                .unwrap_or_else(|| {
                    panic!("validated queries observation is absent: {serialized_key}")
                })
                .clone();
            assert!(observation.is_object());
            (key, observation)
        })
        .collect()
}

/// A step insert of a journey person with every field its record holds.
fn sdk_queries_person_insert(
    record: &Value,
) -> type_bridge::step::Plan<Person, type_bridge::step::Write, AppSchema> {
    let fields = &record["fields"];
    let insert = Person::insert()
        .aliases(sdk_aliases(fields))
        .identifier(sdk_field_string(fields, "identifier", "string"))
        .score(sdk_field_long(fields, "score"))
        .foo__bar(sdk_field_long(fields, "foo__bar"))
        .score__gte(sdk_field_long(fields, "score__gte"))
        .val_bool(
            sdk_typed_field(fields, "val_bool", "boolean")["value"]
                .as_bool()
                .expect("queries boolean is valid"),
        )
        .val_constrained(sdk_field_long(fields, "val_constrained"))
        .val_date(Date::try_new(sdk_field_string(fields, "val_date", "date")).unwrap())
        .val_datetime(
            DateTime::try_new(sdk_field_string(fields, "val_datetime", "datetime")).unwrap(),
        )
        .val_datetime_tz(
            DateTimeTz::try_new(sdk_field_string(fields, "val_datetime_tz", "datetime_tz"))
                .unwrap(),
        )
        .val_decimal(Decimal::try_new(sdk_field_string(fields, "val_decimal", "decimal")).unwrap())
        .val_double(sdk_field_double(fields, "val_double"))
        .val_duration(
            Duration::try_new(sdk_field_string(fields, "val_duration", "duration")).unwrap(),
        );
    match fields.get("nickname") {
        Some(_) => insert
            .nickname(sdk_field_string(fields, "nickname", "string"))
            .one(),
        None => insert.one(),
    }
}

fn sdk_queries_assert_person(person: &Person, record: &Value) {
    let fields = &record["fields"];
    assert_eq!(
        person.identifier().value(),
        &sdk_field_string(fields, "identifier", "string")
    );
    let mut aliases = person
        .aliases()
        .iter()
        .map(|value| value.value().clone())
        .collect::<Vec<_>>();
    aliases.sort();
    let mut expected_aliases = sdk_aliases(fields);
    expected_aliases.sort();
    assert_eq!(aliases, expected_aliases);
    assert_eq!(
        person.nickname().map(|value| value.value().as_str()),
        fields
            .get("nickname")
            .map(|value| { sdk_string(&value["value"], "queries nickname value") })
    );
    assert_eq!(
        person.foo__bar().map(FooBar::value),
        Some(&sdk_field_long(fields, "foo__bar"))
    );
    assert_eq!(person.score().value(), &sdk_field_long(fields, "score"));
    assert_eq!(
        person.score__gte().map(ScoreGte::value),
        Some(&sdk_field_long(fields, "score__gte"))
    );
    assert_eq!(
        person.val_bool().value(),
        &sdk_typed_field(fields, "val_bool", "boolean")["value"]
            .as_bool()
            .expect("queries boolean is valid")
    );
    assert_eq!(
        person.val_constrained().value(),
        &sdk_field_long(fields, "val_constrained")
    );
    assert_eq!(
        person.val_date().value().as_str(),
        sdk_field_string(fields, "val_date", "date")
    );
    assert_eq!(
        person.val_datetime().value().as_str(),
        sdk_field_string(fields, "val_datetime", "datetime")
    );
    assert_eq!(
        person.val_datetime_tz().value().as_str(),
        sdk_field_string(fields, "val_datetime_tz", "datetime_tz")
    );
    assert_eq!(
        person.val_decimal().value().as_str(),
        sdk_field_string(fields, "val_decimal", "decimal")
    );
    assert_eq!(
        person.val_double().value().get().to_bits(),
        sdk_field_double(fields, "val_double").to_bits()
    );
    assert_eq!(
        person.val_duration().value().as_str(),
        sdk_field_string(fields, "val_duration", "duration")
    );
}

fn sdk_queries_model_observation(person: &Person, record: &Value, reference: Value) -> Value {
    sdk_queries_assert_person(person, record);
    let mut aliases = person
        .aliases()
        .iter()
        .map(|value| value.value().clone())
        .collect::<Vec<_>>();
    aliases.sort();
    let mut scalar_domains = vec![
        sdk_queries_scalar_domain(person.val_bool().value()),
        sdk_queries_scalar_domain(person.val_date().value()),
        sdk_queries_scalar_domain(person.val_datetime().value()),
        sdk_queries_scalar_domain(person.val_datetime_tz().value()),
        sdk_queries_scalar_domain(person.val_decimal().value()),
        sdk_queries_scalar_domain(person.val_double().value()),
        sdk_queries_scalar_domain(person.val_duration().value()),
        sdk_queries_scalar_domain(person.score().value()),
        sdk_queries_scalar_domain(person.identifier().value()),
    ];
    scalar_domains.sort_unstable();
    scalar_domains.dedup();
    json!({
        "aliases": aliases,
        "key": person.identifier().value(),
        "model": sdk_queries_type_label(Person::TOKEN.type_id_json()),
        "nickname": person.nickname().expect("queries Ada nickname is present").value(),
        "reference": reference,
        "scalar_domains": scalar_domains,
    })
}

fn sdk_queries_scalar_domain(value: &impl IntoEncodedScalar) -> &'static str {
    match value.into_encoded_scalar() {
        EncodedScalar::String(_) => "string",
        EncodedScalar::Long(_) => "long",
        EncodedScalar::Double(_) => "double",
        EncodedScalar::Decimal(_) => "decimal",
        EncodedScalar::Boolean(_) => "boolean",
        EncodedScalar::Date(_) => "date",
        EncodedScalar::DateTime(_) => "datetime",
        EncodedScalar::DateTimeTz(_) => "datetime_tz",
        EncodedScalar::Duration(_) => "duration",
        EncodedScalar::Vector(_) => "vector",
    }
}

fn sdk_queries_type_label(type_id_json: &str) -> String {
    serde_json::from_str::<Value>(type_id_json)
        .expect("generated queries type identity is JSON")["label"]
        .as_str()
        .expect("generated queries type identity carries a label")
        .to_owned()
}

fn sdk_queries_field_label(owns_id_json: &str) -> String {
    serde_json::from_str::<Value>(owns_id_json)
        .expect("generated queries field identity is JSON")["attribute"]
        .as_str()
        .expect("generated queries field identity carries an attribute label")
        .to_owned()
}

fn sdk_queries_role_label(role_id_json: &str) -> String {
    serde_json::from_str::<Value>(role_id_json)
        .expect("generated queries role identity is JSON")["label"]
        .as_str()
        .expect("generated queries role identity carries a label")
        .to_owned()
}


fn sdk_queries_diagnostic_path(error: &Error) -> Vec<Value> {
    error
        .path()
        .iter()
        .map(|segment| match segment {
            ErrorPathSegment::Field(value) => json!({"kind": "field", "value": value}),
            ErrorPathSegment::Index(value) => json!({"kind": "index", "value": value}),
            ErrorPathSegment::Identifier(value) => {
                json!({"kind": "identity", "value": value})
            }
            ErrorPathSegment::Query(QueryDiagnosticPathKind::Request) => {
                json!({"kind": "request"})
            }
            ErrorPathSegment::Query(QueryDiagnosticPathKind::Plan) => json!({"kind": "plan"}),
            ErrorPathSegment::Query(QueryDiagnosticPathKind::Operation) => {
                json!({"kind": "operation"})
            }
            ErrorPathSegment::Query(QueryDiagnosticPathKind::Predicate) => {
                json!({"kind": "predicate"})
            }
            ErrorPathSegment::Query(QueryDiagnosticPathKind::Output) => {
                json!({"kind": "output"})
            }
            ErrorPathSegment::Query(QueryDiagnosticPathKind::ProviderEvidence) => {
                json!({"kind": "provider_evidence"})
            }
            ErrorPathSegment::Query(QueryDiagnosticPathKind::Result) => {
                json!({"kind": "result"})
            }
            ErrorPathSegment::QueryBinding(value) => {
                json!({"kind": "query_binding", "value": value})
            }
            ErrorPathSegment::QueryField { owner, name } => {
                json!({"kind": "query_field", "owner": owner, "name": name})
            }
            ErrorPathSegment::QueryRole { owner, name } => {
                json!({"kind": "query_role", "owner": owner, "name": name})
            }
            ErrorPathSegment::QueryRoleEdge(value) => {
                json!({"kind": "query_role_edge", "value": value})
            }
            ErrorPathSegment::QueryOutputSlot(value) => {
                json!({"kind": "query_output_slot", "value": value})
            }
            ErrorPathSegment::QueryOutputName(value) => {
                json!({"kind": "query_output_name", "value": value})
            }
            ErrorPathSegment::ContractField(value) => {
                json!({"kind": "contract_field", "value": value})
            }
            ErrorPathSegment::ContractIdentity(value) => {
                json!({"kind": "contract_identity", "value": value})
            }
            _ => panic!("queries received an unsupported diagnostic path segment"),
        })
        .collect()
}

fn sdk_queries_diagnostic_details(error: &Error) -> Value {
    let mut details = serde_json::Map::new();
    for (name, value) in error
        .details()
    {
        let normalized = match value {
            ErrorDetail::Text(value) => json!({"kind": "text", "value": value}),
            // The SDK error form's `actual` is a count; Rust's error has one
            // integer detail.
            ErrorDetail::Long(value) if name == "actual" => {
                json!({"kind": "count", "value": value.to_string()})
            }
            ErrorDetail::Long(value) => json!({"kind": "signed", "value": value.to_string()}),
            ErrorDetail::Boolean(value) => json!({"kind": "boolean", "value": value}),
            ErrorDetail::TextList(value) => json!({"kind": "text_list", "value": value}),
            ErrorDetail::QueryIdentity(value) => {
                json!({"kind": "query_identity", "value": value})
            }
            ErrorDetail::QueryIdentityList(value) => {
                json!({"kind": "query_identity_list", "value": value})
            }
            _ => panic!("queries received an unsupported diagnostic detail"),
        };
        assert!(
            details.insert(name.clone(), normalized).is_none(),
            "queries diagnostic detail names are unique"
        );
    }
    Value::Object(details)
}

fn sdk_queries_diagnostic(error: &Error, forbidden_values: &[&str]) -> Value {
    let path = sdk_queries_diagnostic_path(error);
    let details = sdk_queries_diagnostic_details(error);
    let rendered = format!("{}{:?}{:?}", error.message(), path, details);
    let redacted = !forbidden_values
        .iter()
        .any(|secret| !secret.is_empty() && rendered.contains(secret));
    json!({
        "category": error.category().as_str(),
        "code": error.code().as_str(),
        "message": error.message(),
        "path": path,
        "details": details,
        "redacted": redacted,
    })
}

fn sdk_queries_keys(people: &[Person]) -> Vec<String> {
    people
        .iter()
        .map(|person| person.identifier().value().clone())
        .collect()
}

fn sdk_queries_family_identity(value: &EmployeeFamily) -> Value {
    match value {
        EmployeeFamily::Employee(employee) => {
            json!({
                "model": sdk_queries_type_label(Employee::TOKEN.type_id_json()),
                "key": employee.identifier().value(),
            })
        }
        EmployeeFamily::Manager(manager) => {
            json!({
                "model": sdk_queries_type_label(Manager::TOKEN.type_id_json()),
                "key": manager.identifier().value(),
            })
        }
    }
}

/// A membership's member as the journey names a player: its model and key.
fn sdk_queries_member(membership: &Membership) -> Value {
    match membership.member() {
        MembershipMemberPlayer::Person(reference) => json!({
            "model": sdk_queries_type_label(Person::TOKEN.type_id_json()),
            "key": reference.identifier().expect("queries member carries its key").value(),
        }),
        MembershipMemberPlayer::Robot(_) => panic!("queries member must be a person"),
    }
}

fn sdk_queries_membership(value: MembershipFamily) -> Membership {
    match value {
        MembershipFamily::Membership(membership) => membership,
        _ => panic!("queries membership must be exactly a membership"),
    }
}

/// Read `plan` on `db`. On the direct connection the capture build records
/// the plans it sends as the twin call `call`.
async fn sdk_queries_read<P: type_bridge::step::IntoPlan>(
    db: &Connection<AppSchema>,
    call: Option<&str>,
    plan: P,
) -> P::Out
where
    P::Kind: type_bridge::step::AllowedIn<type_bridge::step::Read>,
    P::Schema: type_bridge::step::OfSchema<AppSchema>,
{
    let traced = call.filter(|_| matches!(db, Connection::Direct(_)));
    if let Some(call) = traced {
        model_plan_mark(call);
    }
    let answer = db.read(plan).await;
    if traced.is_some() {
        model_plan_mark("");
    }
    answer.unwrap_or_else(|error| panic!("queries read {call:?} failed: {error}"))
}

/// Every queries lane both connections answer, read with step statements on
/// `db`. `requests` counts the proxy's exchanges.
async fn sdk_queries_observe(
    db: &Connection<AppSchema>,
    records: &Value,
    iids: &BTreeMap<String, type_bridge::Iid>,
    requests: Option<&AtomicUsize>,
) -> BTreeMap<String, Value> {
    let people_records = records["people"]
        .as_array()
        .expect("queries people records must be an array");
    let ada_key = sdk_field_string(&people_records[0]["fields"], "identifier", "string");
    let dana_key = sdk_field_string(&people_records[1]["fields"], "identifier", "string");
    let employee_key = sdk_field_string(&records["employee"]["fields"], "identifier", "string");
    let manager_key = sdk_field_string(&records["manager"]["fields"], "identifier", "string");
    let link_key = sdk_field_string(&records["network_link"]["fields"], "identifier", "string");
    let ada_or_dana = || {
        Person::IDENTIFIER
            .eq(ada_key.as_str())
            .or(Person::IDENTIFIER.eq(dana_key.as_str()))
    };
    let people = Person::where_(ada_or_dana());
    let sorted = |rows: type_bridge::step::Binding<Person>| rows.sort(Person::IDENTIFIER);
    let mut observed = BTreeMap::new();

    let ada = sdk_queries_read(
        db,
        Some("model_values_and_references.person"),
        Person::get(ada_key.as_str()).one(),
    )
    .await;
    let membership = sdk_queries_membership(
        sdk_queries_read(
            db,
            Some("roles.membership"),
            Membership::all()
                .where_iid(&iids["query-membership"])
                .one(),
        )
        .await,
    );
    let link = sdk_queries_read(
        db,
        Some("roles.network"),
        NetworkLink::get(link_key.as_str()).one(),
    )
    .await;
    observed.insert(
        "model_values_and_references".to_owned(),
        sdk_queries_model_observation(&ada, &people_records[0], sdk_queries_member(&membership)),
    );

    observed.insert(
        "owner_iid_set".to_owned(),
        json!({
            "owner_field": sdk_queries_field_label(Person::SCORE.owns_id_json()),
            "owner_keys": sdk_queries_keys(&sdk_queries_read(
                db,
                Some("owner_iid_set.owner_keys"),
                sorted(people.clone().where_(Person::SCORE.is_present())),
            ).await),
            "optional_field": sdk_queries_field_label(Person::NICKNAME.owns_id_json()),
            "optional_present_keys": sdk_queries_keys(&sdk_queries_read(
                db,
                Some("owner_iid_set.optional_present_keys"),
                sorted(people.clone().where_(Person::NICKNAME.is_present())),
            ).await),
            "iid_set_keys": sdk_queries_keys(&sdk_queries_read(
                db,
                Some("owner_iid_set.iid_set_keys"),
                sorted(Person::all().where_iids([&iids["query-ada"], &iids["query-dana"]])),
            ).await),
        }),
    );

    let staff = || {
        Employee::IDENTIFIER
            .eq(employee_key.as_str())
            .or(Employee::IDENTIFIER.eq(manager_key.as_str()))
    };
    let exact = sdk_queries_read(
        db,
        Some("exact_subtypes.exact"),
        Employee::exact().where_(staff()).sort(Employee::IDENTIFIER),
    )
    .await;
    let subtypes = sdk_queries_read(
        db,
        Some("exact_subtypes.subtypes"),
        Employee::where_(staff()).sort(Employee::IDENTIFIER),
    )
    .await;
    observed.insert(
        "exact_subtypes".to_owned(),
        json!({
            "declared_model": sdk_queries_type_label(Employee::TOKEN.type_id_json()),
            "exact": exact
                .iter()
                .map(|employee| json!({
                    "model": sdk_queries_type_label(Employee::TOKEN.type_id_json()),
                    "key": employee.identifier().value(),
                }))
                .collect::<Vec<_>>(),
            "subtypes": subtypes.iter().map(sdk_queries_family_identity).collect::<Vec<_>>(),
        }),
    );

    let filtered = people.clone().where_(Person::FOO__BAR.eq(138).and(Person::SCORE__GTE.eq(40)));
    if requests.is_none() {
        model_plan_mark("single_type_filter.staged");
    }
    let mut read = db.read_transaction().await.expect("open the filter read");
    let number = read.stage(filtered.clone().count()).expect("stage the conjunction");
    let conflict = read.stage(people.clone().where_(Person::FOO__BAR.eq(145).and(Person::SCORE__GTE.eq(45))).exists())
        .expect("stage a second filter");
    read.commit().await.expect("both filters in one read");
    if requests.is_none() {
        model_plan_mark("");
    }
    observed.insert(
        "single_type_filter".to_owned(),
        json!({
            "eq": sdk_queries_keys(&sdk_queries_read(
                db, Some("single_type_filter.eq"), sorted(people.clone().where_(Person::FOO__BAR.eq(138))),
            ).await),
            "ne": sdk_queries_keys(&sdk_queries_read(
                db, Some("single_type_filter.ne"), sorted(people.clone().where_(Person::FOO__BAR.ne(138))),
            ).await),
            "lt": sdk_queries_keys(&sdk_queries_read(
                db, Some("single_type_filter.lt"), sorted(people.clone().where_(Person::FOO__BAR.lt(138))),
            ).await),
            "le": sdk_queries_keys(&sdk_queries_read(
                db, Some("single_type_filter.le"), sorted(people.clone().where_(Person::FOO__BAR.le(138))),
            ).await),
            "gt": sdk_queries_keys(&sdk_queries_read(
                db, Some("single_type_filter.gt"), sorted(people.clone().where_(Person::FOO__BAR.gt(138))),
            ).await),
            "ge": sdk_queries_keys(&sdk_queries_read(
                db, Some("single_type_filter.ge"), sorted(people.clone().where_(Person::FOO__BAR.ge(138))),
            ).await),
            "first": sdk_queries_read(db, Some("single_type_filter.first"), sorted(filtered).first())
                .await.expect("only Ada matches").identifier().value(),
            "count": number.result().expect("matching people"),
            "exists_conflict": conflict.result().expect("Dana has score 45 but score__gte 40"),
        }),
    );

    let scalar_operand = sdk_field_long(&people_records[0]["fields"], "score__gte");
    observed.insert(
        "scalar_boolean".to_owned(),
        json!({
            "and_keys": sdk_queries_keys(&sdk_queries_read(
                db,
                Some("scalar_boolean.and"),
                sorted(people.clone().where_(
                    Person::SCORE.ge(scalar_operand).and(Person::VAL_BOOL.eq(true)),
                )),
            ).await),
            "or_keys": sdk_queries_keys(
                &sdk_queries_read(db, Some("scalar_boolean.or"), sorted(people.clone())).await,
            ),
            "not_keys": sdk_queries_keys(&sdk_queries_read(
                db,
                Some("scalar_boolean.not"),
                sorted(people.clone().where_(!Person::VAL_BOOL.eq(true))),
            ).await),
            "field_comparison_keys": sdk_queries_keys(&sdk_queries_read(
                db,
                Some("scalar_boolean.field_comparison"),
                sorted(people.clone().where_(Person::SCORE.ge(people.score__gte()))),
            ).await),
        }),
    );

    let mut participants = link
        .participant()
        .iter()
        .map(|player| player.identifier().value().clone())
        .collect::<Vec<_>>();
    participants.sort();
    observed.insert(
        "roles".to_owned(),
        json!({
            "membership": {
                "relation": sdk_queries_type_label(Membership::TOKEN.type_id_json()),
                "role": sdk_queries_role_label(Membership::MEMBER.role_id_json()),
                "players": [sdk_queries_member(&membership)],
            },
            "network_link": {
                "relation": sdk_queries_type_label(NetworkLink::TOKEN.type_id_json()),
                "origin": link.origin().identifier().value(),
                "destination": link.destination().identifier().value(),
                "participants": participants,
            },
        }),
    );

    // Dana is one network-link hop from Ada, origin to destination.
    let (source, target) = (
        Person::get(ada_key.as_str()),
        Person::where_(Person::IDENTIFIER.eq(dana_key.as_str())),
    );
    let one_hop = reachable(&source, &target, NetworkLink::ORIGIN, NetworkLink::DESTINATION, 1..=1);
    let [(start, end)]: [(Person, Person); 1] = sdk_queries_read(
        db,
        None,
        select((&source, &target.clone().where_(one_hop))),
    )
    .await
    .try_into()
    .expect("queries reachable answers one pair");
    let reachable_pairs = json!([{
        "from": start.identifier().value(),
        "to": end.identifier().value(),
        "max_hops": 1,
    }]);

    // Inside `not` and an `or` branch, as the server answers the raw
    // query on 3.16: Ada reaches Dana in one hop and herself in none; no
    // person is the employee, so that branch adds nobody.
    type PersonCond = type_bridge::step::Cond<type_bridge::step::Binding<Person>>;
    async fn from_ada(
        db: &Connection<AppSchema>,
        ada_key: &str,
        depth: std::ops::RangeInclusive<u8>,
        shape: fn(PersonCond) -> PersonCond,
    ) -> Vec<String> {
        let (ada, someone) = (Person::get(ada_key), Person::all());
        let hops = reachable(&ada, &someone, NetworkLink::ORIGIN, NetworkLink::DESTINATION, depth);
        let mut keys = sdk_queries_read(db, None, select((&ada, &someone.clone().where_(shape(hops)))))
            .await
            .iter()
            .map(|(_, other)| other.identifier().value().clone())
            .collect::<Vec<_>>();
        keys.sort();
        keys
    }
    let negated: fn(PersonCond) -> PersonCond = |hops| !hops;
    let or_employee: fn(PersonCond) -> PersonCond =
        |hops| hops.or(Person::IDENTIFIER.eq("query-employee"));
    assert_eq!(from_ada(db, &ada_key, 1..=1, negated).await, ["query-ada"]);
    assert!(from_ada(db, &ada_key, 0..=2, negated).await.is_empty());
    assert_eq!(from_ada(db, &ada_key, 1..=1, or_employee).await, ["query-dana"]);
    assert_eq!(from_ada(db, &ada_key, 0..=2, or_employee).await, ["query-ada", "query-dana"]);

    let (left, right) = (Person::where_(ada_or_dana()), Person::where_(ada_or_dana()));
    let pairs = sdk_queries_read(
        db,
        Some("topology.cross_join"),
        cross((&left, &right)).sort((left.identifier(), right.identifier())),
    )
    .await
    .iter()
    .map(|(a, b)| json!([a.identifier().value(), b.identifier().value()]))
    .collect::<Vec<_>>();
    observed.insert(
        "topology".to_owned(),
        json!({"reachable": reachable_pairs, "cross_join_pairs": pairs}),
    );

    // The link's origin with its participants collected: the role condition
    // is stated on the collected participant. TypeDB orders no collected
    // list, so the members compare as a set.
    let (origin, participant) = (Person::all(), Person::all());
    let linked = NetworkLink::all()
        .where_iid(&iids["query-link"])
        .where_(NetworkLink::ORIGIN.eq(&origin));
    let members = participant.where_(NetworkLink::PARTICIPANT.of(&linked));
    let [(first_origin, members)]: [(Person, Vec<Person>); 1] = sdk_queries_read(
        db,
        Some("selection_shapes.positional"),
        plan((linked.clone(), select((&origin, collect(&members))))),
    )
    .await
    .try_into()
    .expect("queries positional selection answers one row");
    let mut member_keys = members
        .iter()
        .map(|member| member.identifier().value().clone())
        .collect::<Vec<_>>();
    member_keys.sort();
    let distinct = members.iter().map(|member| member.iid().to_string()).collect::<BTreeSet<_>>();
    observed.insert(
        "selection_shapes".to_owned(),
        json!({
            "positional": [first_origin.identifier().value(), member_keys],
            "collected_distinct": distinct.len() == members.len(),
        }),
    );

    let before = requests.map(|count| count.load(Ordering::SeqCst));
    let one = sdk_queries_read(
        db,
        Some("terminals.one"),
        Person::where_(Person::IDENTIFIER.eq(dana_key.as_str())).one(),
    )
    .await;
    if let (Some(count), Some(before)) = (requests, before) {
        observed.insert(
            "remote_one_exchange".to_owned(),
            json!({"exchange_count": count.load(Ordering::SeqCst) - before, "terminal": "one"}),
        );
    }
    let (offset, limit) = (0, 1);
    observed.insert(
        "terminals".to_owned(),
        json!({
            "one": one.identifier().value(),
            "first": sdk_queries_read(db, Some("terminals.first"), sorted(people.clone()).first())
                .await
                .expect("queries first row exists")
                .identifier()
                .value(),
            "rows": sdk_queries_keys(
                &sdk_queries_read(db, Some("terminals.rows"), sorted(people.clone()).limit(2)).await,
            ),
            "page": {
                "items": sdk_queries_keys(&sdk_queries_read(
                    db,
                    Some("terminals.page"),
                    sorted(people.clone()).offset(offset).limit(limit),
                ).await),
                "offset": offset,
                "limit": limit,
            },
            "count": sdk_queries_read(db, Some("terminals.count"), people.clone().count()).await,
            "exists": sdk_queries_read(db, Some("terminals.exists"), people.clone().exists()).await,
        }),
    );

    let (people_count, total, low, high, mean_score, median_score, std_score) = sdk_queries_read(
        db,
        Some("grouped_reducer.global"),
        people.clone().reduce((
            count(),
            sum(Person::SCORE),
            min(Person::SCORE),
            max(Person::SCORE),
            mean(Person::SCORE),
            median(Person::SCORE),
            std(Person::SCORE),
        )),
    )
    .await;
    // A binding key groups by the person, TypeDB's `groupby $p`.
    let mut by_person = sdk_queries_read(
        db,
        Some("grouped_reducer.binding"),
        people.clone().group_by(&people).reduce((count(),)),
    )
        .await
        .into_iter()
        .map(|(person, (n,))| json!({
            "model": sdk_queries_type_label(Person::TOKEN.type_id_json()),
            "key": person.identifier().value(),
            "count": n,
        }))
        .collect::<Vec<_>>();
    by_person.sort_by_key(|group| group["key"].to_string());
    let mut by_score = sdk_queries_read(
        db,
        Some("grouped_reducer.field"),
        people.clone().group_by(Person::SCORE).reduce((count(),)),
    )
    .await
    .into_iter()
    .map(|(score, (n,))| json!({"key": score, "count": n}))
    .collect::<Vec<_>>();
    by_score.sort_by_key(|group| group["key"].as_i64());
    let mut by_pair = sdk_queries_read(
        db,
        Some("grouped_reducer.field_tuple"),
        people
            .clone()
            .group_by((Person::SCORE, Person::SCORE__GTE))
            .reduce((count(),)),
    )
    .await
    .into_iter()
    .map(|((score, floor), (n,))| json!({"key": [score, floor], "count": n}))
    .collect::<Vec<_>>();
    by_pair.sort_by_key(|group| group["key"][0].as_i64());
    let bits = |value: Option<f64>| format!("{:016x}", value.expect("queries reducer value").to_bits());
    observed.insert(
        "grouped_reducer".to_owned(),
        json!({
            "reducers": {
                "count": people_count,
                "sum": total,
                "min": low.expect("queries minimum exists"),
                "max": high.expect("queries maximum exists"),
                "mean_bits": bits(mean_score),
                "median_bits": bits(median_score),
                "std_bits": bits(std_score),
            },
            "groups": {"binding": by_person, "field": by_score, "field_tuple": by_pair},
        }),
    );

    let hydrated = sdk_queries_read(
        db,
        None,
        Membership::all().where_iid(&iids["query-membership"]),
    )
    .await;
    observed.insert(
        "hydrated_result".to_owned(),
        json!({
            "rows": hydrated
                .into_iter()
                .map(sdk_queries_membership)
                .map(|row| json!({
                    "model": sdk_queries_type_label(Membership::TOKEN.type_id_json()),
                    "roles": {
                        sdk_queries_role_label(Membership::MEMBER.role_id_json()):
                            [sdk_queries_member(&row)],
                    },
                }))
                .collect::<Vec<_>>(),
        }),
    );

    observed.insert(
        "scalar_domain".to_owned(),
        json!({
            "domain": sdk_queries_scalar_domain(&scalar_operand),
            "operator": "gte",
            "operand": scalar_operand,
            "keys": sdk_queries_keys(&sdk_queries_read(
                db,
                Some("scalar_domain.rows"),
                sorted(people.clone().where_(Person::SCORE.ge(scalar_operand))),
            ).await),
        }),
    );

    let minimum = 30;
    let scores = |rows: Vec<Person>| rows.iter().map(|row| *row.score().value()).collect::<Vec<_>>();
    observed.insert(
        "schema_function".to_owned(),
        json!({
            "minimum": minimum,
            "values": scores(sdk_queries_read(
                db,
                Some("schema_function.simple"),
                sorted(people.clone().where_(
                    qualifying_score(&people, minimum).ge::<Person>(people.score()),
                )),
            ).await),
            "nested_values": scores(sdk_queries_read(
                db,
                Some("schema_function.nested"),
                sorted(people.clone().where_(
                    qualifying_score(&people, qualifying_score(&people, minimum))
                        .ge::<Person>(people.score()),
                )),
            ).await),
        }),
    );

    // A membership answers its member: a budget of no role players refuses it.
    let refused = db
        .with_limits(QueryExecutionResourceLimits {
            role_players: 0,
            ..QueryExecutionResourceLimits::default()
        })
        .read(Membership::all().where_iid(&iids["query-membership"]).one())
        .await;
    let error = refused.as_ref().expect_err("queries zero role-player limit refuses the read");
    let mut limits = sdk_queries_resource_limit_base();
    limits["enforced"] = json!({
        "dimension": "role_players",
        "category": error.category().as_str(),
        "code": error.code().as_str(),
        "no_partial_result": refused.is_err(),
    });
    observed.insert("resource_limits".to_owned(), limits);
    observed
}

fn sdk_queries_cancellation_error(error: &Error, partial_result: bool) -> Value {
    json!({
        "category": error.category().as_str(),
        "code": error.code().as_str(),
        "partial_result": partial_result,
    })
}

async fn sdk_queries_remote_cancellation(
    remote: &Connection<AppSchema>,
    exchange_count: &Arc<AtomicUsize>,
    remote_url: &str,
) -> Value {
    let before_cancellation = AnswerCancellation::default();
    before_cancellation.cancel();
    let exchanges_before = exchange_count.load(Ordering::SeqCst);
    let before_result = remote
        .with_cancellation(before_cancellation)
        .read(Person::all().count())
        .await;
    let before_partial_result = before_result.is_ok();
    let before_error = before_result.expect_err("queries pre-cancelled remote query must fail");
    let exchanges_after = exchange_count.load(Ordering::SeqCst);
    assert_eq!(before_error.category(), ErrorCategory::Cancelled);
    assert_eq!(before_error.code(), "provider_cancelled");
    let mut before_exchange = sdk_queries_cancellation_error(&before_error, before_partial_result);
    before_exchange["exchange_count"] = json!(exchanges_after - exchanges_before);

    let decode_cancellation = AnswerCancellation::default();
    let decode_exchange_count = Arc::new(AtomicUsize::new(0));
    let response_completed = Arc::new(AtomicBool::new(false));
    let decode_remote: ProxyDatabase<AppSchema> = ProxyDatabase::connect(
        ProxyConnectionPolicy::with_exchange(CancelBeforeDecodeTransport {
            inner: HttpTransport::recording(
                remote_url.to_owned(),
                Arc::clone(&decode_exchange_count),
            ),
            cancellation: decode_cancellation.clone(),
            response_completed: Arc::clone(&response_completed),
        }),
    )
    .await
    .expect("queries decode-cancel remote connects")
    .with_schema(SCHEMA)
    .expect("queries decode-cancel remote schema binds");
    let decode_result = decode_remote
        .with_cancellation(decode_cancellation)
        .read(Person::all().count())
        .await;
    let decode_partial_result = decode_result.is_ok();
    let decode_error = decode_result.expect_err("queries remote decode cancellation must fail");
    assert_eq!(decode_error.category(), ErrorCategory::Cancelled);
    assert_eq!(decode_error.code(), "provider_cancelled");
    let mut after_reply = sdk_queries_cancellation_error(&decode_error, decode_partial_result);
    after_reply["exchange_count"] = json!(decode_exchange_count.load(Ordering::SeqCst));

    let abort_signal = AnswerCancellation::default();
    let abort_transport = CallerAbortProbeTransport {
        cancellation: abort_signal.clone(),
    };
    let abort_future = abort_transport.exchange(b"queries-caller-abort-probe");
    abort_signal.cancel();
    let abort_error = abort_future
        .await
        .expect_err("queries caller transport abort probe must stop");
    // An application transport's own code reaches the caller as a detail.
    let caller_transport_abort_supported = abort_error.code() == ErrorCode::REMOTE_CODE_UNKNOWN
        && matches!(
            abort_error.details().get("remote_code"),
            Some(ErrorDetail::QueryIdentity(code)) if code == "caller_transport_aborted"
        );

    json!({
        "before_exchange": before_exchange,
        "after_reply": after_reply,
        "caller_transport_abort_supported": caller_transport_abort_supported,
        "server_exchange_cancelled_after_send": !response_completed.load(Ordering::SeqCst),
    })
}

fn sdk_queries_historical_resources() -> QueryExecutionResourceLimits {
    // Historical-policy replay: 07.0 changed the default timeout from 30 s to 60 s.
    QueryExecutionResourceLimits {
        collect_phase_timestamps: false,
        timeout_milliseconds: type_bridge::QueryTimeout::from_milliseconds(30_000),
        items: 65_536,
        bytes: 33_554_432,
        graph_nodes: 65_536,
        attribute_values: 65_536,
        collection_members: 65_536,
        role_players: 65_536,
        // Omitted statement ceilings admit the complete static typed-read stack.
        statements: None,
    }
}

fn sdk_queries_resource_limit_base() -> Value {
    for transport in [AnswerTransport::Direct, AnswerTransport::Proxy] {
        assert_eq!(
            QueryExecutionResourceLimits::default_for(transport)
                .timeout_milliseconds.milliseconds(),
            Some(60_000),
        );
    }
    let hard = sdk_queries_historical_resources();
    // Every dimension but the statement count may be raised past its default
    // and is kept as given.
    let raised = QueryExecutionResourceLimits {
        collect_phase_timestamps: false,
        timeout_milliseconds: type_bridge::QueryTimeout::from_milliseconds(
            hard.timeout_milliseconds.milliseconds().unwrap() + 1,
        ),
        items: hard.items + 1,
        bytes: hard.bytes + 1,
        graph_nodes: hard.graph_nodes + 1,
        attribute_values: hard.attribute_values + 1,
        collection_members: hard.collection_members + 1,
        role_players: hard.role_players + 1,
        statements: hard.statements,
    };
    let plus_one_kept_all = raised.validate() == Ok(raised) && raised.effective() == raised;
    // Past a supported maximum a value is refused by name, never clamped.
    let past_maximum_refused = QueryExecutionResourceLimits {
        statements: Some(type_bridge::MAX_QUERY_STATEMENTS + 1),
        ..hard
    }
    .validate()
    .is_err_and(|refusal| refusal.limit == "statements");
    let zero = QueryExecutionResourceLimits::tightened(0, 0, 0, 0, 0, 0, 0, 0);
    let zero_tightening_all = zero.timeout_milliseconds
        == QueryExecutionResourceLimits::default_for(AnswerTransport::Direct).timeout_milliseconds
        && zero.items == 0
        && zero.bytes == 0
        && zero.graph_nodes == 0
        && zero.attribute_values == 0
        && zero.collection_members == 0
        && zero.role_players == 0
        && zero.statements == Some(0);
    json!({
        "defaults": {
            "timeout_milliseconds": hard.timeout_milliseconds,
            "items": hard.items,
            "bytes": hard.bytes,
            "graph_nodes": hard.graph_nodes,
            "attribute_values": hard.attribute_values,
            "collection_members": hard.collection_members,
            "role_players": hard.role_players,
            "statements": hard.statements.unwrap_or(3),
        },
        "plus_one_kept_all": plus_one_kept_all,
        "past_maximum_refused": past_maximum_refused,
        "zero_tightening_all": zero_tightening_all,
    })
}

/// A journey's observations less the fields Rust records as gaps.
fn sdk_rust_expected(journey: &Value) -> serde_json::Map<String, Value> {
    let mut expected = journey["expected_observations"]
        .as_object()
        .expect("expected observations must be an object")
        .clone();
    for gap in journey["binding_gaps"]
        .as_array()
        .expect("binding gaps must be an array")
    {
        if !gap["bindings"]
            .as_array()
            .expect("gap bindings must be an array")
            .iter()
            .any(|binding| binding == "rust")
        {
            continue;
        }
        let observation = expected
            .get_mut(sdk_string(&gap["observation_ref"], "gap observation"))
            .expect("a gap names a journey observation");
        match sdk_string(&gap["path"], "gap path").rsplit_once('/') {
            None => *observation = json!({}),
            Some((parent, field)) => {
                observation
                    .pointer_mut(parent)
                    .and_then(Value::as_object_mut)
                    .and_then(|owner| owner.remove(field))
                    .expect("a gap names a journey field");
            }
        }
    }
    expected
}

async fn run_sdk_queries_journey_inner(db: &Database<AppSchema>) {
    let report_path = sdk_env_path("TYPE_BRIDGE_SDK_QUERIES_REPORT");
    validate_sdk_report_path(&report_path);
    let entry = sdk_matrix_entry("queries");
    let sdk_profile = sdk_matrix_profile(&entry);
    require_sdk_server_version(&entry).await;
    let manifest_bytes = fs::read(sdk_env_path("TYPE_BRIDGE_SDK_QUERIES_MANIFEST"))
        .expect("staged queries manifest is readable");
    let catalog_bytes = fs::read(sdk_env_path("TYPE_BRIDGE_SDK_QUERIES_CATALOG"))
        .expect("staged queries catalog is readable");
    let journey_bytes = fs::read(sdk_env_path("TYPE_BRIDGE_SDK_QUERIES_JOURNEY"))
        .expect("staged queries journey is readable");
    let schema_bytes = fs::read(sdk_env_path("TYPE_BRIDGE_SDK_QUERIES_SCHEMA"))
        .expect("staged queries schema is readable");
    let provider_schema_bytes = fs::read(sdk_env_path("TYPE_BRIDGE_SDK_QUERIES_PROVIDER_SCHEMA"))
        .expect("staged queries provider schema is readable");
    let catalog: Value =
        serde_json::from_slice(&catalog_bytes).expect("queries catalog is valid JSON");
    let journey: Value =
        serde_json::from_slice(&journey_bytes).expect("queries journey is valid JSON");
    assert_eq!(
        sdk_string(&journey["format"], "queries journey format"),
        "typebridge.sdk-queries-journey/v1"
    );
    assert_eq!(journey["fixture_id"], "queries");
    assert_eq!(journey["version"], 2);
    assert_eq!(
        sdk_string(&journey["semantic_profile"], "queries semantic profile"),
        sdk_string(
            &catalog["fixture"]["semantic_profile"],
            "queries catalog profile"
        )
    );
    assert_eq!(
        env::var("TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE")
            .expect("generated live semantic profile is configured"),
        sdk_profile
    );
    assert_eq!(
        sdk_string(&catalog["fixture"]["schema_path"], "queries schema path",),
        SDK_SCHEMA_PATH
    );
    assert_eq!(
        sdk_string(
            &catalog["fixture"]["provider_schema_path"],
            "queries provider schema path",
        ),
        SDK_PROVIDER_SCHEMA_PATH
    );
    assert_eq!(
        sdk_string(&catalog["journey_path"], "queries journey path"),
        SDK_QUERIES_JOURNEY_PATH
    );
    let projection_target = sdk_string(
        &catalog["projection_targets"]["rust"],
        "queries Rust projection target",
    );
    assert_eq!(projection_target, "rust");
    let expected = sdk_rust_expected(&journey);

    let proof_observations = sdk_queries_provider_proofs();

    // The journey's records in its create order, each written with a step
    // insert; relations name their players by key.
    let records = &journey["records"];
    let people_records = records["people"]
        .as_array()
        .expect("queries people records are an array");
    assert_eq!(people_records.len(), 2);
    let ada_key = sdk_field_string(&people_records[0]["fields"], "identifier", "string");
    let dana_key = sdk_field_string(&people_records[1]["fields"], "identifier", "string");
    let employee_fields = &records["employee"]["fields"];
    let manager_fields = &records["manager"]["fields"];
    let network_fields = &records["network_link"]["fields"];
    let create_order = journey["create_order"]
        .as_array()
        .expect("queries create order is an array")
        .iter()
        .map(|name| sdk_string(name, "queries record name").to_owned())
        .collect::<Vec<_>>();
    let field = |fields: &Value, name: &str| sdk_field_string(fields, name, "string");
    let models = create_order
        .iter()
        .zip([
            &people_records[0],
            &people_records[1],
            &records["employee"],
            &records["manager"],
            &records["membership"],
            &records["network_link"],
        ])
        .map(|(name, record)| (name.as_str(), sdk_string(&record["model"], "queries record model")))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(
        create_order.iter().map(|name| models[name.as_str()]).collect::<Vec<_>>(),
        ["person", "person", "employee", "manager", "membership", "network-link"],
        "queries inserts its records in the journey's create order"
    );
    let mut iids = BTreeMap::new();
    for (name, iid) in create_order.iter().zip([
        db.write(sdk_queries_person_insert(&people_records[0]))
            .await
            .map(|row| row.iid().clone()),
        db.write(sdk_queries_person_insert(&people_records[1]))
            .await
            .map(|row| row.iid().clone()),
        db.write(
            Employee::insert()
                .identifier(field(employee_fields, "identifier"))
                .party_name(field(employee_fields, "party_name"))
                .rank(sdk_field_long(employee_fields, "rank"))
                .one(),
        )
        .await
        .map(|row| row.iid().clone()),
        db.write(
            Manager::insert()
                .identifier(field(manager_fields, "identifier"))
                .manager_note(field(manager_fields, "manager_note"))
                .party_name(field(manager_fields, "party_name"))
                .rank(sdk_field_long(manager_fields, "rank"))
                .one(),
        )
        .await
        .map(|row| row.iid().clone()),
        db.write(Membership::insert(&Person::get(ada_key.as_str())).one())
            .await
            .map(|row| row.iid().clone()),
        db.write(
            NetworkLink::insert()
                .identifier(field(network_fields, "identifier"))
                .nickname(field(network_fields, "nickname"))
                .origin(&Person::get(ada_key.as_str()))
                .destination(&Person::get(dana_key.as_str()))
                .participant(&Person::get(ada_key.as_str()))
                .participant(&Person::get(dana_key.as_str()))
                .one(),
        )
        .await
        .map(|row| row.iid().clone()),
    ]) {
        let iid = iid.unwrap_or_else(|error| panic!("queries insert of {name} failed: {error}"));
        model_plan_identity(name, iid.as_str());
        iids.insert(name.clone(), iid);
    }
    let ada = Person::all().where_iid(&iids["query-ada"]);
    let membership = Membership::all().where_iid(&iids["query-membership"]);
    let read_after_create = db
        .read(ada.clone().exists())
        .await
        .expect("queries Ada read after create");
    let created_membership = sdk_queries_membership(
        db.read(membership.clone().one())
            .await
            .expect("queries membership read after create"),
    );

    let direct = SCHEMA
        .connect(direct_connection_policy())
        .await
        .expect("queries direct connection opens");
    let direct_observations = sdk_queries_observe(&direct, records, &iids, None).await;
    let remote_url = env::var("TYPE_BRIDGE_REMOTE_URL").expect("queries remote URL");
    let exchange_count = Arc::new(AtomicUsize::new(0));
    let remote = Connection::Proxy(
        ProxyDatabase::connect(ProxyConnectionPolicy::with_exchange(HttpTransport::recording(
            remote_url.clone(),
            Arc::clone(&exchange_count),
        )))
        .await
        .expect("queries remote database connects")
        .with_schema(SCHEMA)
        .expect("queries remote schema binds"),
    );
    let mut remote_observations =
        sdk_queries_observe(&remote, records, &iids, Some(&exchange_count)).await;
    let remote_one_exchange = remote_observations
        .remove("remote_one_exchange")
        .expect("queries remote one counts its exchanges");
    assert_eq!(direct_observations, remote_observations);

    // A step one() over Ada and Dana answers two rows; the capture build
    // records its plan for the twin.
    let structured_query_diagnostic = {
        let two_people = Person::all().where_iids([&iids["query-ada"], &iids["query-dana"]]);
        model_plan_mark("structured_query_diagnostic.one");
        let error = db
            .read(two_people.one())
            .await
            .expect_err("a step one() over two rows must fail");
        model_plan_mark("");
        sdk_queries_diagnostic(
            &error,
            &[
                ada_key.as_str(),
                dana_key.as_str(),
                iids["query-ada"].as_str(),
                iids["query-dana"].as_str(),
            ],
        )
    };

    let cancellation_remote = sdk_queries_remote_cancellation(&remote, &exchange_count, &remote_url).await;
    let deterministic_cancellation_remote =
        &proof_observations[&sdk_queries_observation_key("cancellation_remote", "remote_runtime")];
    assert_eq!(
        &cancellation_remote, deterministic_cancellation_remote,
        "queries live and deterministic public remote cancellation observations differ"
    );

    let cleanup_order = journey["cleanup_order"]
        .as_array()
        .expect("queries cleanup order is an array");
    for name in cleanup_order {
        let name = sdk_string(name, "queries record name");
        let iid = &iids[name];
        let deleted = match models[name] {
            "person" => db.write(Person::all().where_iid(iid).delete().count()).await,
            "employee" => db.write(Employee::all().where_iid(iid).delete().count()).await,
            "manager" => db.write(Manager::all().where_iid(iid).delete().count()).await,
            "membership" => db.write(Membership::all().where_iid(iid).delete().count()).await,
            "network-link" => db.write(NetworkLink::all().where_iid(iid).delete().count()).await,
            other => panic!("queries record model is unknown: {other}"),
        };
        assert_eq!(deleted.expect("queries cleanup delete"), 1, "queries deletes {name}");
    }
    let people_deleted = !db.read(ada.exists()).await.expect("queries Ada cleanup read");
    let membership_deleted = !db
        .read(membership.exists())
        .await
        .expect("queries membership cleanup read");

    let mut actual = BTreeMap::new();
    for (name, observation) in direct_observations {
        actual.insert(sdk_queries_observation_key(&name, "direct_runtime"), observation.clone());
        actual.insert(sdk_queries_observation_key(&name, "remote_runtime"), observation);
    }
    actual.insert(
        sdk_queries_observation_key("remote_one_exchange", "remote_runtime"),
        remote_one_exchange,
    );
    actual.insert(
        sdk_queries_observation_key("entity_lifecycle", "direct_runtime"),
        json!({
            "created": !iids["query-ada"].as_str().is_empty(),
            "deleted": people_deleted,
            "key": ada_key,
            "model": sdk_queries_type_label(Person::TOKEN.type_id_json()),
            "read_after_create": read_after_create,
        }),
    );
    actual.insert(
        sdk_queries_observation_key("relation_lifecycle", "direct_runtime"),
        json!({
            "created": !iids["query-membership"].as_str().is_empty(),
            "deleted": membership_deleted,
            "model": sdk_queries_type_label(Membership::TOKEN.type_id_json()),
            "player_key": sdk_queries_member(&created_membership)["key"],
            "role": sdk_queries_role_label(Membership::MEMBER.role_id_json()),
        }),
    );
    actual.insert(
        sdk_queries_observation_key("structured_query_diagnostic", "diagnostic"),
        structured_query_diagnostic,
    );
    for (observation_ref, proof_kind) in [
        ("remote_structured_diagnostic", "diagnostic"),
        ("cancellation_direct", "direct_runtime"),
        ("cancellation_remote", "remote_runtime"),
    ] {
        let key = sdk_queries_observation_key(observation_ref, proof_kind);
        actual.insert(key.clone(), proof_observations[&key].clone());
    }
    assert_eq!(actual.len(), 35, "queries producer requires 35 rows");
    for ((observation_ref, proof_kind), observation) in &actual {
        assert_eq!(
            observation,
            expected
                .get(observation_ref)
                .unwrap_or_else(|| panic!("queries expected observation is absent: {observation_ref}")),
            "queries actual observation diverged: {observation_ref}/{proof_kind}"
        );
    }

    let semantic_fingerprint: Value = serde_json::from_str(SEMANTIC_SCHEMA_FINGERPRINT_JSON)
        .expect("generated queries semantic fingerprint is valid JSON");
    let projection_fingerprint: Value = serde_json::from_str(PROJECTION_FINGERPRINT_JSON)
        .expect("generated queries projection fingerprint is valid JSON");
    assert_eq!(
        semantic_fingerprint,
        entry["expected_fingerprints"]["semantic"]
    );
    assert_eq!(
        projection_fingerprint,
        entry["expected_fingerprints"]["projections"]["rust"]
    );
    let report = json!({
        "format": "typebridge.sdk-queries-report/v1",
        "binding": "rust",
        "manifest": sdk_source_identity(SDK_MANIFEST_PATH, &manifest_bytes),
        "catalog": sdk_source_identity(SDK_QUERIES_CATALOG_PATH, &catalog_bytes),
        "fixture": {
            "id": sdk_string(&journey["fixture_id"], "queries fixture ID"),
            "version": journey["version"].clone(),
            "semantic_profile": sdk_profile,
            "schema": sdk_source_identity(SDK_SCHEMA_PATH, &schema_bytes),
            "provider_schema": sdk_source_identity(
                SDK_PROVIDER_SCHEMA_PATH,
                &provider_schema_bytes,
            ),
            "journey": sdk_source_identity(SDK_QUERIES_JOURNEY_PATH, &journey_bytes),
            "semantic_fingerprint": semantic_fingerprint,
            "projection_target": projection_target,
            "projection_fingerprint": projection_fingerprint,
        },
        "results": sdk_queries_results(&catalog, &actual),
    });
    publish_sdk_report(&report_path, report);
}

#[tokio::test]
async fn generated_sdk_report_journeys() {
    let sdk_queries_requested = env::var_os("TYPE_BRIDGE_SDK_QUERIES_REPORT").is_some();
    if sdk_queries_requested {
        let db = database().await;
        if sdk_queries_requested {
            run_sdk_queries_journey_inner(&db).await;
        }
    }
    println!("generated sdk report journeys: passed");
}

#[tokio::test]
async fn generated_schema_handshake_and_tokens() {
    assert_eq!(
        Person::IDENTIFIER.owns_id_json(),
        r#"{"attribute":"identifier","owner":{"kind":"entity","label":"person"}}"#
    );
    assert_eq!(
        Membership::MEMBER.role_id_json(),
        r#"{"declaring_relation":"membership","label":"member"}"#
    );
    assert_eq!(
        Employment::EMPLOYEE.role_id_json(),
        r#"{"declaring_relation":"employment","label":"employee"}"#
    );
    assert_eq!(
        Event::SUBJECT.role_id_json(),
        r#"{"declaring_relation":"event","label":"subject"}"#
    );
    assert_eq!(
        Container::ITEM.role_id_json(),
        r#"{"declaring_relation":"container","label":"item"}"#
    );
    assert_eq!(
        plays_event_container_item.plays_id_json(),
        r#"{"player":{"kind":"relation","label":"event"},"role":{"declaring_relation":"container","label":"item"}}"#
    );

    let db = database().await;
    assert!(db.is_schema_bound());
    println!("public generated schema handshake and tokens: passed");
}

#[tokio::test]
async fn generated_entity_crud_and_scalar_domains() {
    let db = database().await;
    let special_alias = "quote'\"\\line\nunicode-λ";
    let written = db
        .write(
            Person::insert()
                .identifier("p-100")
                .aliases(["f2b03-public-alpha", special_alias])
                .nickname("al")
                .foo__bar(7)
                .score(42)
                .score__gte(8)
                .val_bool(true)
                .val_constrained(50)
                .val_date(Date::try_new("2026-07-28").unwrap())
                .val_datetime(DateTime::try_new("2026-07-28T03:55:00").unwrap())
                .val_datetime_tz(DateTimeTz::try_new("2026-07-28T03:55:00Z").unwrap())
                .val_decimal(Decimal::try_new("123.45").unwrap())
                .val_double(3.14)
                .val_duration(Duration::try_new("P1D").unwrap())
                .one(),
        )
        .await
        .expect("person insert answers the written model");
    let aliases = written.aliases().iter().map(|alias| alias.value().as_str()).collect::<Vec<_>>();
    assert_eq!(aliases, ["f2b03-public-alpha", special_alias]);
    assert_eq!(written.nickname().map(|value| value.value().as_str()), Some("al"));
    assert_eq!(written.foo__bar().map(FooBar::value), Some(&7));
    assert_eq!(written.score__gte().map(ScoreGte::value), Some(&8));
    assert_eq!(written.score().value(), &42);
    assert_eq!(written.val_bool().value(), &true);
    assert_eq!(written.val_constrained().value(), &50);
    assert_eq!(written.val_date().value().as_str(), "2026-07-28");
    assert_eq!(written.val_datetime().value().as_str(), "2026-07-28T03:55:00");
    assert_eq!(written.val_datetime_tz().value().as_str(), "2026-07-28T03:55:00Z");
    assert_eq!(written.val_decimal().value().as_str(), "123.45");
    assert_eq!(written.val_double().value().get(), 3.14);
    assert_eq!(written.val_duration().value().as_str(), "P1D");

    // A condition on each scalar domain finds the person it wrote.
    let every_domain = Person::where_(
        Person::IDENTIFIER
            .eq("p-100")
            .and(Person::VAL_BOOL.eq(true))
            .and(Person::VAL_DOUBLE.ge(3.14))
            .and(Person::VAL_DECIMAL.ge(Decimal::try_new("123.45").unwrap()))
            .and(Person::VAL_DATE.ge(Date::try_new("2026-07-28").unwrap()))
            .and(Person::VAL_DATETIME.ge(DateTime::try_new("2026-07-28T03:55:00").unwrap()))
            .and(Person::VAL_DATETIME_TZ.ge(DateTimeTz::try_new("2026-07-28T03:55:00Z").unwrap()))
            .and(Person::VAL_DURATION.eq(Duration::try_new("P1D").unwrap())),
    );
    assert_eq!(db.read(every_domain.one()).await.unwrap(), written);
    let person = Person::get("p-100");
    assert_eq!(db.read(person.clone().one()).await.unwrap(), written);

    // A field compared with another field of the same person: 42 > 7, not > 50.
    let above_foo = person.clone().where_(person.score().gt(person.foo__bar()));
    assert_eq!(db.read(above_foo.count()).await.unwrap(), 1);
    let above_constrained = person.clone().where_(person.score().gt(person.val_constrained()));
    assert_eq!(db.read(above_constrained.count()).await.unwrap(), 0);

    // One `set` rewrites single-valued fields and clears an optional one;
    // the multi-valued aliases stay as written.
    let updated = db
        .write(
            person
                .set(Person::SCORE, 43)
                .set(Person::NICKNAME, None)
                .set(Person::VAL_DECIMAL, Decimal::try_new("124.45").unwrap())
                .set(Person::VAL_DURATION, Duration::try_new("P2D").unwrap())
                .one(),
        )
        .await
        .expect("person update answers the written model");
    assert_eq!(updated.iid(), written.iid());
    assert_eq!(updated.score().value(), &43);
    assert_eq!(updated.nickname(), None);
    assert_eq!(updated.val_decimal().value().as_str(), "124.45");
    assert_eq!(updated.val_duration().value().as_str(), "P2D");
    assert_eq!(updated.aliases(), written.aliases());
    assert_eq!(db.read(person.clone().one()).await.unwrap(), updated);

    assert_eq!(db.write(person.delete().count()).await.unwrap(), 1);
    assert_eq!(db.read(person.count()).await.unwrap(), 0);
    println!("public generated entity CRUD and scalar domains: passed");
}

#[tokio::test]
async fn generated_inheritance_exact_and_subtype_reads() {
    let db = database().await;
    let employee = db
        .write(Employee::insert().identifier("emp-1").party_name("employee").rank(1).one())
        .await
        .expect("employee insert");
    let manager = db
        .write(
            Manager::insert()
                .identifier("mgr-1")
                .party_name("manager")
                .rank(2)
                .manager_note("lead")
                .one(),
        )
        .await
        .expect("manager insert");
    let contractor = db
        .write(
            Contractor::insert()
                .identifier("ctr-1")
                .party_name("contractor")
                .contractor_code("ctr-1")
                .one(),
        )
        .await
        .expect("contractor insert");

    // An exact read answers the type alone; `all` answers it and its
    // subtypes, each as its own variant.
    assert_eq!(db.read(Employee::exact()).await.unwrap(), [employee.clone()]);
    assert_eq!(db.read(Employee::all().count()).await.expect("employee subtype count"), 2);
    assert_eq!(db.read(Party::all().count()).await.expect("party subtype count"), 3);
    assert_eq!(
        db.read(Employee::all().where_iid(manager.iid()).one()).await.unwrap(),
        EmployeeFamily::Manager(manager.clone())
    );
    assert_eq!(
        db.read(Party::get("ctr-1").one()).await.unwrap(),
        PartyFamily::Contractor(contractor.clone())
    );

    // An exact write leaves the subtypes alone.
    let exact_manager = Employee::exact().where_iid(manager.iid());
    assert_eq!(db.write(exact_manager.delete().count()).await.unwrap(), 0);
    let promoted = db
        .write(Employee::exact().set(Employee::RANK, 6).one())
        .await
        .expect("exact employee update");
    assert_eq!(promoted.iid(), employee.iid());
    assert_eq!(promoted.rank().value(), &6);
    assert_eq!(db.read(Manager::get("mgr-1").one()).await.unwrap(), manager);

    // Text conditions on an inherited field find one subtype.
    let named_manager = Party::where_(
        Party::PARTY_NAME.eq("manager")
            .and(Party::PARTY_NAME.starts_with("man"))
            .and(Party::PARTY_NAME.contains("anag"))
            .and(Party::PARTY_NAME.ends_with("ger"))
            .and(Party::PARTY_NAME.like("^manager$"))
            .and(!Party::PARTY_NAME.ne("manager")),
    );
    assert_eq!(
        db.read(named_manager.one()).await.unwrap(),
        PartyFamily::Manager(manager.clone())
    );
    let ranked = Employee::exact().where_(Employee::PARTY_NAME.eq("employee").and(Employee::RANK.ge(6)));
    assert_eq!(db.read(ranked.one()).await.unwrap(), promoted);

    // A sorted subtype read pages in the field's order.
    let by_name = Party::all().sort(Party::PARTY_NAME);
    assert_eq!(
        db.read(by_name.clone().first()).await.unwrap(),
        Some(PartyFamily::Contractor(contractor))
    );
    assert_eq!(
        db.read(by_name.offset(1).limit(1)).await.unwrap(),
        [PartyFamily::Employee(promoted)]
    );

    assert_eq!(db.write(Party::all().delete().count()).await.unwrap(), 3);
    assert_eq!(db.read(Party::all().count()).await.unwrap(), 0);
    println!("F2B-03 public generated entity lifecycle: passed");
}

// Not spelled on steps, so not run here: bounded reachability over
// network links, sorted cross-join tuple rows, grouping by a model, and
// `set` on a relation role.
#[tokio::test]
async fn generated_relation_lifecycle_and_queries() {
    let db = database().await;
    for identifier in ["p-200", "p-201", "p-202", "p-203"] {
        db.write(person_insert!(identifier)).await.expect("relation worker insert");
    }
    let [a, b, c, _] = ["p-200", "p-201", "p-202", "p-203"].map(Person::get);
    let workers = Person::where_(Person::IDENTIFIER.starts_with("p-20"));

    // A keyed relation owns an attribute and takes two players in one role.
    let link = db
        .write(
            NetworkLink::insert()
                .identifier("link-keyed")
                .origin(&a)
                .destination(&b)
                .nickname("initial")
                .participant(&a)
                .participant(&b)
                .one(),
        )
        .await
        .expect("keyed network insert");
    let keyed = NetworkLink::get("link-keyed");
    assert_eq!(db.read(keyed.clone().one()).await.unwrap().iid(), link.iid());
    let participant = Person::all();
    let participants = || keyed.clone().where_(NetworkLink::PARTICIPANT.eq(&participant));
    let identifiers = |rows: Vec<(NetworkLink, Person)>| {
        let mut identifiers = rows
            .iter()
            .map(|(_, person)| person.identifier().value().clone())
            .collect::<Vec<_>>();
        identifiers.sort();
        identifiers
    };
    let rows = db.read(select((&participants(), &participant))).await.unwrap();
    assert_eq!(identifiers(rows), ["p-200", "p-201"]);

    // `set` rewrites the relation's attribute; link and unlink change one
    // player of the repeated role.
    let renamed = db
        .write(keyed.set(NetworkLink::NICKNAME, "renamed").one())
        .await
        .expect("network attribute update");
    assert_eq!(renamed.nickname().map(|value| value.value().as_str()), Some("renamed"));
    db.write(keyed.link(NetworkLink::PARTICIPANT, &c)).await.expect("participant link");
    db.write(keyed.unlink(NetworkLink::PARTICIPANT, &a)).await.expect("participant unlink");
    let rows = db.read(select((&participants(), &participant))).await.unwrap();
    assert_eq!(identifiers(rows), ["p-201", "p-202"]);

    // An employment is a membership: the exact parent reads none of it,
    // the family reads each as its own variant.
    db.write(Employment::insert(&a)).await.expect("employment insert");
    let hires = Employment::insert_many([Employment::insert(&b), Employment::insert(&c)]);
    let hires = db.write(hires).await.expect("employment insert_many");
    assert_eq!(hires.len(), 2);
    let employed = Membership::where_(Membership::MEMBER.eq(&workers));
    assert_eq!(db.read(employed.clone().count()).await.unwrap(), 3);
    assert_eq!(
        db.read(Membership::exact().where_(Membership::MEMBER.eq(&workers)).count()).await.unwrap(),
        0
    );
    let membership = db
        .read(Membership::where_(Membership::MEMBER.eq(&a)).one())
        .await
        .expect("membership family read");
    assert!(matches!(membership, MembershipFamily::Employment(_)));

    // A relation can play a role of another relation.
    let events = Event::where_(Event::SUBJECT.eq(&a));
    db.write(Event::insert(&a)).await.expect("event insert");
    db.write(Container::insert().item(&events))
        .await
        .expect("container insert with a relation player");
    let holding = Container::where_(Container::ITEM.eq(&events));
    assert_eq!(db.read(holding.clone().count()).await.unwrap(), 1);

    // Reducers over the workers, whole and grouped by one or two fields.
    let stats = db
        .read(workers.clone().reduce((
            count(),
            sum(Person::SCORE),
            min(Person::SCORE),
            max(Person::SCORE),
            mean(Person::SCORE),
            median(Person::SCORE),
            std(Person::SCORE),
        )))
        .await
        .expect("worker aggregate");
    assert_eq!(stats, (4, 280, Some(70), Some(70), Some(70.0), Some(70.0), Some(0.0)));
    let by_flag = db
        .read(workers.clone().group_by(Person::VAL_BOOL).reduce((count(), sum(Person::SCORE))))
        .await
        .expect("worker field-grouped aggregate");
    assert_eq!(by_flag, [(true, (4, 280))]);
    let by_flag_and_score = db
        .read(
            workers
                .clone()
                .group_by((Person::VAL_BOOL, Person::SCORE))
                .reduce((count(), sum(Person::SCORE))),
        )
        .await
        .expect("worker tuple-field-grouped aggregate");
    assert_eq!(by_flag_and_score, [((true, 70), (4, 280))]);

    // The workers were written without the optional nickname.
    let nicknamed = workers.clone().where_(Person::NICKNAME.is_present());
    assert_eq!(db.read(nicknamed.count()).await.unwrap(), 0);
    let unnamed = workers.clone().where_(!Person::NICKNAME.is_present());
    assert_eq!(db.read(unnamed.count()).await.unwrap(), 4);

    // An explicit cross join pairs two unrelated people.
    let (left, right) = db.read(cross((&a, &b)).one()).await.expect("cross query result");
    assert_eq!(left.identifier().value(), "p-200");
    assert_eq!(right.identifier().value(), "p-201");
    println!("F3 public generated query lifecycle: passed");

    db.write(holding.delete().count()).await.expect("container delete");
    db.write(events.delete().count()).await.expect("event delete");
    assert_eq!(db.write(employed.delete().count()).await.unwrap(), 3);
    db.write(keyed.delete().count()).await.expect("network cleanup");
    assert_eq!(db.write(workers.clone().delete().count()).await.unwrap(), 4);
    assert_eq!(db.read(workers.count()).await.unwrap(), 0);
    println!("F2C-03 public generated relation lifecycle: passed");
}
/// The live database as a direct connection policy.
fn direct_connection_policy() -> DirectConnectionPolicy {
    let options = connection_options();
    let username = env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".to_owned());
    let password = env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".to_owned());
    let policy =
        DirectConnectionPolicy::new(options.address(), options.database(), username, password)
            .http_port(options.get_http_port());
    if !options.is_tls() {
        return policy;
    }
    policy.tls(match env::var_os("TYPEDB_TLS_ROOT_CA") {
        Some(root) => TlsPolicy::custom_root(root).expect("live TLS root CA loads"),
        None => TlsPolicy::native_roots(),
    })
}

/// One query program; the connection is the only thing that differs.
async fn one_program(connection: &Connection<AppSchema>) -> Value {
    let people = Person::where_(Person::IDENTIFIER.starts_with("p-6"));
    let sorted = || people.clone().sort(Person::IDENTIFIER);
    let iids = |values: &[Person]| {
        values
            .iter()
            .map(|value| value.iid().as_str().to_owned())
            .collect::<Vec<_>>()
    };
    let rows = connection.read(sorted().limit(10)).await.expect("one-program rows");
    let first = connection
        .read(sorted().first())
        .await
        .expect("one-program first")
        .expect("one-program first row");
    let grouped = connection
        .read(people.clone().group_by((Person::VAL_BOOL, Person::SCORE)).reduce((count(), sum(Person::SCORE))))
        .await
        .expect("one-program grouped aggregate");
    let (count, score): (u64, i64) = connection
        .read(people.clone().reduce((count(), sum(Person::SCORE))))
        .await
        .expect("one-program aggregate");
    let employed = connection
        .read(Employment::where_(Employment::EMPLOYEE.eq(&Person::get("p-600"))).one())
        .await
        .expect("one-program employment");
    json!({
        "rows": iids(&rows),
        "first": first.iid().as_str(),
        "count": connection.read(people.clone().count()).await.expect("one-program count"),
        "aggregate": [count, score],
        "grouped": grouped,
        "employment": employed.iid().as_str(),
    })
}

#[tokio::test]
async fn generated_one_program_under_direct_and_proxy_connections() {
    let db = database().await;
    let worker = Person::get("p-600");
    let employments = Employment::where_(Employment::EMPLOYEE.eq(&worker));
    db.write(person_insert!("p-600").one()).await.expect("one-program person a");
    db.write(person_insert!("p-601").one()).await.expect("one-program person b");
    let employment = db
        .write(Employment::insert(&worker).one())
        .await
        .expect("one-program employment insert");

    let direct = SCHEMA
        .connect(direct_connection_policy())
        .await
        .expect("direct connection opens");
    assert!(matches!(direct, Connection::Direct(_)));
    let remote_url = env::var("TYPE_BRIDGE_REMOTE_URL").expect("proxy server URL");
    let proxy = SCHEMA
        .connect(ProxyConnectionPolicy::new(ProxyEndpoint::new(remote_url)))
        .await
        .expect("proxy connection opens");
    assert!(matches!(proxy, Connection::Proxy(_)));

    let direct_observed = one_program(&direct).await;
    assert_eq!(direct_observed["employment"], employment.iid().as_str());
    assert_eq!(direct_observed["count"], 2);
    assert_eq!(direct_observed["grouped"], json!([[[true, 70], [2, 140]]]));
    assert_eq!(one_program(&proxy).await, direct_observed);
    // A read staged after a write sees it on the same commit.
    for (connection, score) in [(&direct, 91_i64), (&proxy, 92_i64)] {
        let mut tx = connection.write_transaction().await.expect("write transaction");
        tx.stage(worker.clone().set(Person::SCORE, score).count())
            .expect("queue write");
        let read = tx.stage(worker.clone().one()).expect("queue typed read");
        assert!(read.result().is_err(), "a staged read answers at commit");
        tx.commit().await.expect("staged write and read commit");
        assert_eq!(*read.result().expect("staged person").score().value(), score);
    }
    drop(proxy);
    drop(direct);

    db.write(employments.delete().count()).await.expect("one-program employment cleanup");
    db.write(Person::where_(Person::IDENTIFIER.starts_with("p-6")).delete().count())
        .await
        .expect("one-program person cleanup");
    println!("05.5 one program under direct and proxy connections: passed");
}

#[tokio::test]
async fn generated_integer_keys_and_polymorphic_role_parity() {
    let db = database().await;
    let person_actor = Person::get("parity-person-actor");
    let target = Person::get("parity-person-target");
    db.write(person_insert!("parity-person-actor").nickname("parity-actor-person"))
        .await
        .expect("person actor insert");
    db.write(person_insert!("parity-person-target").nickname("parity-target"))
        .await
        .expect("interaction target insert");
    let robots = db
        .write(Robot::insert_many(
            [(-42, "parity-actor-robot"), (1, "parity-robot-one"), (100, "parity-robot-hundred"), (9_999, "parity-robot-large")]
                .map(|(robot_id, nickname)| {
                    Robot::insert().robot_id(robot_id).val_constrained(20).nickname(nickname)
                }),
        ))
        .await
        .expect("integer-key robot insert batch");
    assert_eq!(robots.len(), 4);

    // An integer key reads back exactly, negative values and ranges included.
    let robot = Robot::get(-42);
    assert_eq!(db.read(robot.clone().one()).await.unwrap().robot_id().value(), &-42);
    let ranged = db
        .read(Robot::where_(Robot::ROBOT_ID.ge(1).and(Robot::ROBOT_ID.le(100))).sort(Robot::ROBOT_ID))
        .await
        .expect("ordered integer-key rows");
    assert_eq!(ranged.iter().map(|robot| *robot.robot_id().value()).collect::<Vec<_>>(), [1, 100]);

    // A role that a person or a robot plays takes either player.
    let robot_membership = db
        .write(Membership::insert(&robot).one())
        .await
        .expect("robot membership insert");
    let robot_members = Membership::where_(Membership::MEMBER.eq(&Robot::all()));
    assert_eq!(db.read(robot_members.count()).await.unwrap(), 1);
    let person_interaction = db
        .write(
            Interaction::insert("parity-interaction-person", &target)
                .nickname("drop-person")
                .actor(&person_actor)
                .one(),
        )
        .await
        .expect("person interaction insert");
    let robot_interaction = db
        .write(
            Interaction::insert("parity-interaction-robot", &target)
                .nickname("keep-robot")
                .actor(&robot)
                .one(),
        )
        .await
        .expect("robot interaction insert");

    // A condition on the abstract actor matches both players' relations.
    let shared_nickname = Actor::where_(Actor::NICKNAME.contains("parity-actor"));
    let identifiers = db
        .read(
            Interaction::where_(Interaction::ACTOR.eq(&shared_nickname))
                .sort(Interaction::IDENTIFIER),
        )
        .await
        .expect("polymorphic interaction rows")
        .iter()
        .map(|interaction| interaction.identifier().value().clone())
        .collect::<Vec<_>>();
    assert_eq!(identifiers, ["parity-interaction-person", "parity-interaction-robot"]);

    // Role and field conditions together read the relation with its players.
    let kept = Interaction::where_(
        Interaction::ACTOR
            .eq(&robot)
            .and(Interaction::TARGET.eq(&target))
            .and(Interaction::NICKNAME.contains("keep")),
    );
    let (interaction, actor, player) = db
        .read(select((&kept, &robot, &target)).one())
        .await
        .expect("combined role row");
    assert_eq!(interaction.iid(), robot_interaction.iid());
    assert_eq!(actor.robot_id().value(), &-42);
    assert_eq!(player.identifier().value(), "parity-person-target");

    let dropped = db
        .write(Interaction::where_(Interaction::NICKNAME.starts_with("drop-")).delete())
        .await
        .expect("filtered interaction delete");
    assert_eq!(dropped.iter().map(Interaction::iid).collect::<Vec<_>>(), [person_interaction.iid()]);

    // Deleting the robot leaves its interaction without the optional actor.
    let membership = Membership::all().where_iid(robot_membership.iid());
    let deleted = db.write(membership.delete()).await.expect("membership delete");
    let deleted = deleted.iter().map(MembershipFamily::iid).collect::<Vec<_>>();
    assert_eq!(deleted, [robot_membership.iid()]);
    db.write(robot.delete()).await.expect("negative-key robot delete");
    let robot_actors = Interaction::where_(Interaction::ACTOR.eq(&Robot::all()));
    assert_eq!(db.read(robot_actors.count()).await.unwrap(), 0);
    let surviving = db
        .read(Interaction::where_(Interaction::TARGET.eq(&target)).one())
        .await
        .expect("interaction survives optional actor deletion");
    assert_eq!(surviving.iid(), robot_interaction.iid());

    db.write(Interaction::all().where_iid(surviving.iid()).delete())
        .await
        .expect("surviving interaction cleanup");
    db.write(Robot::all().where_iids(robots.iter().map(Robot::iid)).delete())
        .await
        .expect("remaining robot cleanup");
    db.write(Person::where_(Person::IDENTIFIER.starts_with("parity-person-")).delete())
        .await
        .expect("person cleanup");
    assert_eq!(db.read(Robot::all().count()).await.unwrap(), 0);
    println!("generated integer keys and polymorphic role parity: passed");
}

#[tokio::test]
async fn generated_plain_inherited_abstract_role_parity() {
    let db = database().await;
    let person = Person::get("plain-activity-person");
    let activities = PlainActivity::where_(PlainActivity::PARTICIPANT.eq(&person));
    let written = db
        .write(person_insert!("plain-activity-person").one())
        .await
        .expect("plain activity participant insert");
    let activity = db
        .write(PlainActivity::insert(&person).one())
        .await
        .expect("plain activity insert");

    // The participant role is declared on an abstract ancestor; the
    // relation still reads back through its concrete player.
    let (queried_activity, queried_participant) = db
        .read(select((&activities, &person)).one())
        .await
        .expect("plain activity row");
    assert_eq!(queried_activity.iid(), activity.iid());
    assert_eq!(queried_participant.iid(), written.iid());

    db.write(activities.delete().count()).await.expect("plain activity cleanup");
    db.write(person.delete().count()).await.expect("plain activity participant cleanup");
    assert_eq!(db.read(activities.count()).await.unwrap(), 0);
    println!("generated plain-inherited abstract role parity: passed");
}

#[tokio::test]
async fn generated_unkeyed_entity_iid_lifecycle_and_singular_query() {
    let db = database().await;
    let forty_two = Counter::where_(Counter::COUNTER_VALUE.eq(42));
    let counter = db
        .write(Counter::insert(42).one())
        .await
        .expect("counter insert");
    assert_eq!(counter.counter_value().value(), &42);

    let stored = db
        .read(Counter::all().where_iid(counter.iid()).one())
        .await
        .expect("counter iid read");
    assert_eq!(stored, counter);
    assert_eq!(db.read(forty_two.clone().one()).await.unwrap(), counter);

    // A keyless model has no identity but its iid: an equal second
    // counter is a second thing, and a singular read refuses the pair.
    let duplicate = db
        .write(Counter::insert(42).one())
        .await
        .expect("second keyless counter");
    assert_ne!(duplicate.iid(), counter.iid());
    let mut both = db
        .read(forty_two.clone().limit(2))
        .await
        .expect("two keyless counters");
    both.sort_by(|a, b| a.iid().as_str().cmp(b.iid().as_str()));
    let mut expected = vec![counter.clone(), duplicate.clone()];
    expected.sort_by(|a, b| a.iid().as_str().cmp(b.iid().as_str()));
    assert_eq!(both, expected);
    db.read(forty_two.clone().one())
        .await
        .expect_err("two keyless counters are not one");

    db.write(Counter::all().where_iids([counter.iid(), duplicate.iid()]).delete().count())
        .await
        .expect("counter cleanup");
    assert_eq!(db.read(forty_two.count()).await.unwrap(), 0);
    println!("generated unkeyed entity IID lifecycle and singular query: passed");
}

#[tokio::test]
async fn generated_write_transaction_commit_rollback_and_drop() {
    let db = database().await;
    let committed = Person::get("p-300");
    let employments = Employment::where_(Employment::EMPLOYEE.eq(&committed));

    // Two statements staged in one transaction become visible together.
    let mut tx = db.write_transaction().await.expect("write transaction opens");
    let worker = tx.stage(person_insert!("p-300").one()).expect("person staged");
    let employment = tx
        .stage(Employment::insert(&committed).one())
        .expect("employment staged");
    assert_eq!(db.read(committed.clone().count()).await.unwrap(), 0);
    tx.commit().await.expect("multi-statement commit");
    let worker = worker.result().expect("committed person");
    assert_eq!(db.read(committed.clone().one()).await.unwrap(), worker);
    let employment = employment.result().expect("committed employment");
    assert_eq!(db.read(employments.clone().one()).await.unwrap(), employment);

    // A rolled-back or dropped transaction writes nothing.
    let mut tx = db.write_transaction().await.expect("second write transaction opens");
    tx.stage(person_insert!("p-301").one()).expect("person staged");
    tx.rollback().expect("explicit rollback");
    let tx_dropped = {
        let mut tx = db.write_transaction().await.expect("third write transaction opens");
        tx.stage(person_insert!("p-302").one()).expect("person staged");
        tx
    };
    drop(tx_dropped);
    let unwritten = Person::where_(Person::IDENTIFIER.eq("p-301").or(Person::IDENTIFIER.eq("p-302")));
    assert_eq!(db.read(unwritten.count()).await.unwrap(), 0);

    db.write(employments.delete().count()).await.expect("transaction employment cleanup");
    db.write(committed.delete().count()).await.expect("transaction person cleanup");
    println!("F2D public write transaction lifecycle: passed");
}

#[tokio::test]
async fn sdk_serialization_live() {
    let Some(_) = env::var_os("TYPE_BRIDGE_SDK_SERIALIZATION_RUST_EVIDENCE") else {
        println!("generated Serialization Rust live evidence: not requested");
        return;
    };
    require_sdk_server_version(&sdk_matrix_entry("serialization")).await;
    let db = database().await;
    let employee = Person::get("v5-live-person");
    let employments = Employment::where_(Employment::EMPLOYEE.eq(&employee));
    db.write(person_insert!("v5-live-person").one())
        .await
        .expect("Serialization live person insert");
    db.write(Employment::insert(&employee).one())
        .await
        .expect("Serialization live employment insert");
    // The employment and its employee, read as one row of a step select.
    let pair = || select((&employments, &employee)).one();
    let encode = |(employment, person): (Employment, Person)| {
        (
            SCHEMA
                .encode_snapshot(employment)
                .expect("Serialization employment snapshot encodes"),
            SCHEMA
                .encode_snapshot(person)
                .expect("Serialization person snapshot encodes"),
        )
    };
    let (direct_employment_bytes, direct_person_bytes) =
        encode(db.read(pair()).await.expect("Serialization direct row"));

    // The same row over a proxy to the staged server encodes the same bytes,
    // in one request the server's trace counts.
    let trace = sdk_env_path("TYPE_BRIDGE_REMOTE_TRACE");
    let requests = || {
        fs::read_to_string(&trace)
            .expect("Serialization smoke trace is readable")
            .lines()
            .filter(|line| {
                serde_json::from_str::<Value>(line).expect("smoke trace line is JSON")["event"]
                    == "request"
            })
            .count()
    };
    let remote = SCHEMA
        .connect(ProxyConnectionPolicy::new(ProxyEndpoint::new(
            env::var("TYPE_BRIDGE_REMOTE_URL").expect("Serialization remote URL"),
        )))
        .await
        .expect("Serialization proxy connects");
    let before = requests();
    let (remote_employment_bytes, remote_person_bytes) =
        encode(remote.read(pair()).await.expect("Serialization remote row"));
    let remote_exchange_count = requests() - before;
    assert_eq!(remote_exchange_count, 1);
    assert_eq!(direct_person_bytes, remote_person_bytes);
    assert_eq!(direct_employment_bytes, remote_employment_bytes);

    let evidence = json!({
        "binding": "rust",
        "direct_remote_equal": true,
        "entity_snapshot_b64": sdk_base64(&direct_person_bytes),
        "format": "typebridge.sdk-serialization-live-codec-evidence/v1",
        "relation_snapshot_b64": sdk_base64(&direct_employment_bytes),
        "remote_exchange_count": remote_exchange_count,
    });
    publish_sdk_report(
        &sdk_env_path("TYPE_BRIDGE_SDK_SERIALIZATION_RUST_EVIDENCE"),
        evidence,
    );
    db.write(employments.delete().count())
        .await
        .expect("Serialization employment cleanup");
    db.write(employee.delete().count())
        .await
        .expect("Serialization person cleanup");
    println!("generated Serialization Rust live evidence: passed");
}

fn model_plan_mark(name: &str) {
    if let Some(path) = env::var_os("TYPE_BRIDGE_TEST_PLAN_CAPTURE_LABEL") {
        fs::write(
            path,
            if name.is_empty() {
                String::new()
            } else if name.contains('.') {
                name.to_owned()
            } else {
                format!("unkeyed_entity_iid_lifecycle.{name}")
            },
        )
        .unwrap();
    }
}

fn model_plan_identity(name: &str, iid: &str) {
    if let Some(path) = env::var_os("TYPE_BRIDGE_TEST_PLAN_CAPTURE_RECORDS") {
        let mut output = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        writeln!(output, "{}", json!([name, iid])).unwrap();
    }
}

/// The models lanes' person: the same fields in every SDK, so the plan
/// twins agree.
macro_rules! models_person {
    ($verb:ident, $identifier:expr) => {
        Person::$verb()
            .identifier($identifier)
            .score(30)
            .val_bool(true)
            .val_constrained(20)
            .val_date(Date::try_new("2026-08-14").unwrap())
            .val_datetime(DateTime::try_new("2026-08-14T12:34:56").unwrap())
            .val_datetime_tz(DateTimeTz::try_new("2026-08-14T12:34:56Z").unwrap())
            .val_decimal(Decimal::try_new("3.5").unwrap())
            .val_double(3.5)
            .val_duration(Duration::try_new("PT3S").unwrap())
    };
}

fn models_cause(error: &Error) -> Value {
    json!({"category": error.category().as_str(), "code": error.code().as_str()})
}

/// The refs of `rows`' IIDs in `refs`, sorted: TypeDB orders no match.
fn models_answered<'a, M: 'a>(
    rows: impl IntoIterator<Item = &'a M>,
    iid: fn(&M) -> &type_bridge::Iid,
    refs: &[(&str, type_bridge::Iid)],
) -> Vec<String> {
    let mut answered = rows
        .into_iter()
        .map(|row| {
            refs.iter()
                .find(|(_, value)| value == iid(row))
                .map_or("unrequested", |(name, _)| name)
                .to_owned()
        })
        .collect::<Vec<_>>();
    answered.sort();
    answered
}

/// Persons written in one write, one statement each: Person owns an
/// ordered list, which no SDK writes as one batch statement.
async fn models_person_rows(
    db: &Database<AppSchema>,
    put: bool,
    keys: &[&str],
) -> Result<Vec<Person>, Error> {
    let mut write = db.write_transaction().await?;
    let mut staged = Vec::new();
    for key in keys {
        staged.push(if put {
            write.stage(models_person!(put, *key))?
        } else {
            write.stage(models_person!(insert, *key))?
        });
    }
    write.commit().await?;
    let mut rows = Vec::new();
    for pending in staged {
        rows.extend(pending.result()?);
    }
    Ok(rows)
}

/// Ada and Dana written in one write, one statement each.
async fn sdk_models_entity_batch(db: &Database<AppSchema>) -> Value {
    let refs = ["data-ada", "data-dana"];
    let stored = async |keys: &[&str]| {
        let mut present = Vec::new();
        for key in keys {
            if db.read(Person::get(*key).exists()).await.expect("person read") {
                present.push((*key).to_owned());
            }
        }
        present
    };
    let keys = |rows: &[Person]| rows.iter().map(|row| row.identifier().value().clone()).collect::<Vec<_>>();
    let empty = models_person_rows(db, false, &[]).await.expect("an empty write commits");
    // Two rows with one key: TypeDB refuses the commit and keeps neither.
    let duplicate = models_person_rows(db, false, &["data-ada", "data-ada"])
        .await
        .expect_err("a repeated key fails the commit");
    let duplicate_kept = stored(&["data-ada"]).await;
    let inserted = models_person_rows(db, false, &refs).await.expect("persons insert");
    db.write(Person::all().where_iid(inserted[1].iid()).delete())
        .await
        .expect("Dana delete");
    // Put matches Ada as stored and inserts Dana.
    let put = models_person_rows(db, true, &refs).await.expect("persons put");
    models_person_rows(db, false, &["data-prefix", "data-ada"])
        .await
        .expect_err("a stored key fails the commit");
    json!({
        "empty": {"result_count": empty.len()},
        "insert": {
            "input_order": refs,
            "result_order": keys(&inserted),
            "persisted_keys": stored(&refs).await,
        },
        "duplicate_key": {
            "key": "data-ada",
            "category": duplicate.category().as_str(),
            "code": duplicate.code().as_str(),
            "persisted_keys": duplicate_kept,
        },
        "put": {
            "input_order": refs,
            "result_order": keys(&put),
            "stored_keys": stored(&refs).await,
            "existing_iid_kept": put[0].iid() == inserted[0].iid(),
        },
        "late_failure": {"persisted_keys": stored(&["data-prefix"]).await},
    })
}

/// Every link's key with its origin's and destination's keys, read
/// through player columns.
async fn sdk_models_link_players(db: &Database<AppSchema>) -> Vec<[String; 3]> {
    let (origin, destination) = (Person::all(), Person::all());
    let linked = NetworkLink::all()
        .where_(NetworkLink::ORIGIN.eq(&origin))
        .where_(NetworkLink::DESTINATION.eq(&destination));
    let mut players = db
        .read(select((&linked, &origin, &destination)))
        .await
        .expect("link players read")
        .into_iter()
        .map(|(link, start, end)| {
            [link.identifier().value().clone(), start.identifier().value().clone(), end.identifier().value().clone()]
        })
        .collect::<Vec<_>>();
    players.sort();
    players
}

/// Two links between Ada and Dana in one statement, then updated and
/// deleted by IID.
async fn sdk_models_relation_batch(db: &Database<AppSchema>) -> (Value, Value) {
    let (ada, dana) = (Person::get("data-ada"), Person::get("data-dana"));
    let refs = ["link-forward", "link-return"];
    let keys = ["data-link-forward", "data-link-return"];
    let link = |key: &str, origin: &_, destination: &_| {
        NetworkLink::insert().identifier(key).origin(origin).destination(destination)
    };
    let put_link = |key: &str, origin: &_, destination: &_| {
        NetworkLink::put().identifier(key).origin(origin).destination(destination)
    };
    let stored = async |wanted: &[&str]| {
        let mut present = Vec::new();
        for key in wanted {
            if db.read(NetworkLink::get(*key).exists()).await.expect("link read") {
                present.push((*key).to_owned());
            }
        }
        present
    };
    let named = |rows: &[NetworkLink]| {
        rows.iter()
            .map(|row| refs[keys.iter().position(|key| key == row.identifier().value()).expect("a requested key")])
            .collect::<Vec<_>>()
    };
    let empty = db
        .write(NetworkLink::insert_many(Vec::new()))
        .await
        .expect("an empty insert answers no rows");
    let duplicate = db
        .write(NetworkLink::insert_many([
            link("data-link-forward", &ada, &dana),
            link("data-link-forward", &dana, &ada),
        ]))
        .await
        .expect_err("a repeated key fails the write");
    let duplicate_kept = stored(&["data-link-forward"]).await;
    model_plan_mark("relation_batch_insert_put.insert");
    let inserted = db
        .write(NetworkLink::insert_many([
            link("data-link-forward", &ada, &dana),
            link("data-link-return", &dana, &ada),
        ]))
        .await
        .expect("links insert");
    model_plan_mark("");
    for (name, row) in refs.iter().zip(&inserted) {
        model_plan_identity(name, row.iid().as_str());
    }
    let persisted = stored(&keys).await;
    db.write(NetworkLink::all().where_iid(inserted[1].iid()).delete())
        .await
        .expect("return link delete");
    // Put matches the forward link as stored and inserts the return link.
    model_plan_mark("relation_batch_insert_put.put");
    let put = db
        .write(NetworkLink::put_many([
            put_link("data-link-forward", &ada, &dana),
            put_link("data-link-return", &dana, &ada),
        ]))
        .await
        .expect("links put");
    model_plan_mark("");
    for (name, row) in refs.iter().zip(&put) {
        model_plan_identity(name, row.iid().as_str());
    }
    let players = sdk_models_link_players(db).await;
    db.write(NetworkLink::insert_many([
        link("data-link-prefix", &ada, &dana),
        link("data-link-forward", &dana, &ada),
    ]))
    .await
    .expect_err("a stored key fails the write");
    let insert_put = json!({
        "empty": {"result_count": empty.len()},
        "insert": {"input_order": refs, "result_order": named(&inserted), "persisted_keys": persisted},
        "duplicate_key": {
            "key": "data-link-forward",
            "category": duplicate.category().as_str(),
            "code": duplicate.code().as_str(),
            "persisted_keys": duplicate_kept,
        },
        "put": {
            "input_order": refs,
            "result_order": named(&put),
            "stored_keys": stored(&keys).await,
            "existing_iid_kept": put[0].iid() == inserted[0].iid(),
            "roles_preserved": players == [
                ["data-link-forward", "data-ada", "data-dana"].map(str::to_owned),
                ["data-link-return", "data-dana", "data-ada"].map(str::to_owned),
            ],
        },
        "late_failure": {"persisted_keys": stored(&["data-link-prefix"]).await},
    });

    let iids = [(refs[0], put[0].iid().clone()), (refs[1], put[1].iid().clone())];
    let targets = || NetworkLink::all().where_iids([&iids[0].1, &iids[1].1]);
    model_plan_mark("relation_batch_update_delete_atomic.update");
    let updated = db
        .write(targets().set(NetworkLink::NICKNAME, "Ada"))
        .await
        .expect("links update");
    model_plan_mark("");
    let after = db.read(targets()).await.expect("updated links read");
    let update = json!({
        "identity_kind": "iid",
        "requested": refs,
        "answered": models_answered(&updated, NetworkLink::iid, &iids),
        "replacement_complete": after.len() == 2
            && after.iter().all(|row| row.nickname().map(|value| value.value().as_str()) == Some("Ada")),
        "roles_preserved": sdk_models_link_players(db).await == players,
    });
    model_plan_mark("relation_batch_update_delete_atomic.delete");
    let deleted = db.write(targets().delete()).await.expect("links delete");
    model_plan_mark("");
    let delete = json!({
        "requested": refs,
        "answered": models_answered(&deleted, NetworkLink::iid, &iids),
        "all_targets_absent": db.read(targets()).await.expect("deleted links read").is_empty(),
        "missing_identity_noop": db.write(targets().delete()).await.expect("missing links delete").is_empty(),
    });
    (insert_put, json!({"update": update, "delete_success": delete}))
}

/// Two counters updated and deleted by IID, each in one statement.
async fn sdk_models_counter_batch(db: &Database<AppSchema>) -> Value {
    let refs = ["counter-left", "counter-right"];
    model_plan_mark("insert");
    let counters = db
        .write(Counter::insert_many([Counter::insert(1), Counter::insert(2)]))
        .await
        .expect("counters insert");
    model_plan_mark("");
    let iids = [(refs[0], counters[0].iid().clone()), (refs[1], counters[1].iid().clone())];
    for (name, iid) in &iids {
        model_plan_identity(name, iid.as_str());
    }
    let targets = || Counter::all().where_iids([&iids[0].1, &iids[1].1]);
    model_plan_mark("entity_batch_update_delete_atomic.update");
    let updated = db
        .write(targets().set(Counter::COUNTER_VALUE, 22))
        .await
        .expect("counters update");
    model_plan_mark("");
    let after = db.read(targets()).await.expect("updated counters read");
    let update = json!({
        "identity_kind": "iid",
        "requested": refs,
        "answered": models_answered(&updated, Counter::iid, &iids),
        "replacement_complete": after.len() == 2 && after.iter().all(|row| *row.counter_value().value() == 22),
    });
    model_plan_mark("delete");
    let deleted = db.write(targets().delete()).await.expect("counters delete");
    model_plan_mark("");
    let delete = json!({
        "requested": refs,
        "answered": models_answered(&deleted, Counter::iid, &iids),
        "all_targets_absent": db.read(targets()).await.expect("deleted counters read").is_empty(),
        "missing_identity_noop": db.write(targets().delete()).await.expect("missing counters delete").is_empty(),
    });
    json!({"update": update, "delete_success": delete})
}

/// Plan twins of a person and a link whose ordered list and role stay
/// empty; steps refuse a non-empty one.
async fn sdk_models_empty_ordered_plans(db: &Database<AppSchema>) {
    model_plan_mark("ordered_distinct_collections.entity_insert");
    let [ada] = <[Person; 1]>::try_from(db.write(models_person!(insert, "data-ada")).await.expect("person insert"))
        .expect("one person");
    model_plan_mark("");
    model_plan_identity("data-ada", ada.iid().as_str());
    let person = || Person::all().where_iid(ada.iid());
    model_plan_mark("ordered_distinct_collections.entity_put");
    let put = db.write(models_person!(put, "data-ada")).await.expect("person put");
    model_plan_mark("");
    assert_eq!(model_iids(&put, Person::iid), [ada.iid().as_str()]);
    model_plan_mark("ordered_distinct_collections.entity_count");
    assert_eq!(db.read(Person::all().count()).await.expect("person count"), 1);
    model_plan_mark("");
    model_plan_mark("ordered_distinct_collections.entity_update");
    db.write(person().set(Person::SCORE, 30)).await.expect("person update");
    model_plan_mark("");
    model_plan_mark("ordered_distinct_collections.entity_read");
    let read = db.read(person().one()).await.expect("person read");
    model_plan_mark("");
    assert!(read.aliases().is_empty());
    let holder = Person::get("data-ada");
    let link = || NetworkLink::insert().identifier("data-link-forward").origin(&holder).destination(&holder);
    model_plan_mark("ordered_distinct_collections.role_insert");
    let [inserted] = <[NetworkLink; 1]>::try_from(db.write(link()).await.expect("link insert"))
        .expect("one link");
    model_plan_mark("");
    model_plan_identity("link-forward", inserted.iid().as_str());
    let linked = || NetworkLink::all().where_iid(inserted.iid());
    model_plan_mark("ordered_distinct_collections.role_put");
    let put = db
        .write(NetworkLink::put().identifier("data-link-forward").origin(&holder).destination(&holder))
        .await
        .expect("link put");
    model_plan_mark("");
    assert_eq!(model_iids(&put, NetworkLink::iid), [inserted.iid().as_str()]);
    model_plan_mark("ordered_distinct_collections.role_count");
    assert_eq!(db.read(NetworkLink::all().count()).await.expect("link count"), 1);
    model_plan_mark("");
    model_plan_mark("ordered_distinct_collections.role_update");
    db.write(linked().set(NetworkLink::NICKNAME, "Ada")).await.expect("link update");
    model_plan_mark("");
    model_plan_mark("ordered_distinct_collections.role_read");
    let read = db.read(linked().one()).await.expect("link read");
    model_plan_mark("");
    assert!(read.participant().is_empty());
    model_plan_mark("ordered_distinct_collections.refused_nonempty");
    let refused = [
        db.write(models_person!(insert, "data-ordered").aliases(["unsupported"]))
            .await
            .expect_err("a non-empty ordered list is refused"),
        db.write(NetworkLink::insert().identifier("data-link-ordered").origin(&holder).destination(&holder).participant(&holder))
            .await
            .expect_err("a non-empty ordered role is refused"),
    ];
    model_plan_mark("");
    for error in &refused {
        assert_eq!(
            models_cause(error),
            json!({"category": "unsupported_capability", "code": "query_plan_ordered_collection_unsupported"})
        );
    }
    model_plan_mark("ordered_distinct_collections.role_delete");
    db.write(linked().delete()).await.expect("link delete");
    model_plan_mark("");
    model_plan_mark("ordered_distinct_collections.entity_delete");
    db.write(person().delete()).await.expect("person delete");
    model_plan_mark("");
    assert_eq!(db.read(Person::all().count()).await.expect("person count"), 0);
}

/// The IIDs of `rows`, in order.
fn model_iids<'a, M: 'a>(rows: impl IntoIterator<Item = &'a M>, iid: fn(&M) -> &type_bridge::Iid) -> Vec<String> {
    rows.into_iter().map(|row| iid(row).as_str().to_owned()).collect()
}

/// Two counters, which have no key, by IID: insert, read, update, delete.
async fn sdk_models_unkeyed_counter(db: &Database<AppSchema>) -> Value {
    let count = || Counter::all().count();
    let baseline = db.read(count()).await.expect("counter baseline");
    let inserted = db
        .write(Counter::insert_many([Counter::insert(1), Counter::insert(2)]))
        .await
        .expect("counter insert");
    let [left, right] = <[Counter; 2]>::try_from(inserted).expect("two counters inserted");
    model_plan_identity("counter-left", left.iid().as_str());
    model_plan_identity("counter-right", right.iid().as_str());
    let stored = db
        .read(Counter::all().where_iids([left.iid(), right.iid()]))
        .await
        .expect("counter identity read");
    model_plan_mark("count");
    let count_after_insert = db.read(count()).await.expect("counter count");
    model_plan_mark("");
    let by_iid = |iid| Counter::all().where_iid(iid);
    let found = db
        .read(by_iid(left.iid()).first())
        .await
        .expect("counter read")
        .expect("left counter exists");
    model_plan_mark("update");
    let updated = db
        .write(by_iid(left.iid()).set(Counter::COUNTER_VALUE, 11))
        .await
        .expect("counter update");
    model_plan_mark("");
    model_plan_mark("get_by_iid");
    let after_update = db
        .read(by_iid(left.iid()).first())
        .await
        .expect("updated counter read")
        .expect("left counter still exists");
    model_plan_mark("");
    model_plan_mark("borrowed_transaction_lifecycle.staged_count");
    let mut read = db.read_transaction().await.expect("read transaction opens");
    let staged = read.stage(count()).expect("count staged");
    read.commit().await.expect("read transaction commits");
    model_plan_mark("");
    let count_after_update = staged.result().expect("staged count answers");
    let deleted = db.write(by_iid(left.iid()).delete()).await.expect("counter delete");
    let read_after_delete = db.read(by_iid(left.iid()).first()).await.expect("deleted counter read");
    let count_after_delete = db.read(count()).await.expect("counter count");
    let missing = db.write(by_iid(left.iid()).delete()).await.expect("missing counter delete");
    db.write(by_iid(right.iid()).delete().count()).await.expect("right counter cleanup");
    let count_after_cleanup = db.read(count()).await.expect("counter count");
    let value = |counter: &Counter| counter.counter_value().value().to_string();
    let left_iid = vec![left.iid().as_str().to_owned()];
    json!({
        "model": "counter",
        "identity_kind": "iid",
        "insert": {
            "refs": ["counter-left", "counter-right"],
            "count_after": count_after_insert - baseline,
            "canonical_identity_retained": model_iids(&stored, Counter::iid).into_iter().collect::<BTreeSet<_>>()
                == BTreeSet::from([left.iid().as_str().to_owned(), right.iid().as_str().to_owned()]),
        },
        "get_by_identity": {"ref": "counter-left", "found": true, "value": value(&found)},
        "update_by_identity": {
            "ref": "counter-left",
            "value_before": value(&found),
            "value_after": value(&after_update),
            "identity_preserved": model_iids(&updated, Counter::iid) == left_iid && after_update.iid() == left.iid(),
            "count_after": count_after_update - baseline,
        },
        "delete_by_identity": {
            "ref": "counter-left",
            "deleted": model_iids(&deleted, Counter::iid) == left_iid,
            "read_after_delete": read_after_delete.is_some(),
            "count_after": count_after_delete - baseline,
            "missing_identity_noop": missing.is_empty(),
        },
        "count_after_cleanup": count_after_cleanup - baseline,
    })
}

/// Two memberships, which have no key, by IID; the member changes in one
/// write. Ada, Dana and robot -7 are the relation lanes' records.
async fn sdk_models_unkeyed_membership(db: &Database<AppSchema>) -> Value {
    let (ada, dana, robot) = (Person::get("data-ada"), Person::get("data-dana"), Robot::get(-7));
    let count = || Membership::all().count();
    let baseline = db.read(count()).await.expect("membership baseline");
    let inserted = db
        .write(Membership::insert_many([Membership::insert(&ada), Membership::insert(&robot)]))
        .await
        .expect("membership insert");
    let [first, second] = <[Membership; 2]>::try_from(inserted).expect("two memberships inserted");
    let by_iid = |iid| Membership::exact().where_iid(iid);
    let stored = db
        .read(Membership::exact().where_iids([first.iid(), second.iid()]))
        .await
        .expect("membership identity read");
    let count_after_insert = db.read(count()).await.expect("membership count");
    let roles = |membership: &Membership| match membership.member() {
        MembershipMemberPlayer::Person(reference) => json!({
            "member": [reference.identifier().expect("a member carries its key").value()],
        }),
        MembershipMemberPlayer::Robot(_) => panic!("the Ada membership holds a person"),
    };
    let found = db
        .read(by_iid(first.iid()).first())
        .await
        .expect("membership read")
        .expect("Ada membership exists");
    // Unlink and link in one write, as TypeDB spells a role change. Exact:
    // TypeDB refuses `links (member: ...)` on a membership that may be an
    // employment, which specialises member as employee.
    let target = by_iid(first.iid());
    let mut write = db.write_transaction().await.expect("write transaction opens");
    write.stage(target.unlink(Membership::MEMBER, &ada)).expect("unlink staged");
    let relinked = write.stage(target.link(Membership::MEMBER, &dana)).expect("link staged");
    write.commit().await.expect("role change commits");
    let relinked = relinked.result().expect("link answers its relation");
    let after = db.read(by_iid(first.iid()).one()).await.expect("changed membership read");
    let count_after_update = db.read(count()).await.expect("membership count");
    let deleted = db.write(by_iid(first.iid()).delete()).await.expect("membership delete");
    let read_after_delete = db.read(by_iid(first.iid()).first()).await.expect("deleted membership read");
    let count_after_delete = db.read(count()).await.expect("membership count");
    let missing = db.write(by_iid(first.iid()).delete()).await.expect("missing membership delete");
    db.write(by_iid(second.iid()).delete().count()).await.expect("robot membership cleanup");
    let count_after_cleanup = db.read(count()).await.expect("membership count");
    let first_iid = vec![first.iid().as_str().to_owned()];
    json!({
        "model": "membership",
        "identity_kind": "iid",
        "insert": {
            "refs": ["membership-ada", "membership-robot"],
            "count_after": count_after_insert - baseline,
            "canonical_identity_retained": model_iids(&stored, Membership::iid).into_iter().collect::<BTreeSet<_>>()
                == BTreeSet::from([first.iid().as_str().to_owned(), second.iid().as_str().to_owned()]),
        },
        "get_by_identity": {"ref": "membership-ada", "found": true, "roles": roles(&found)},
        "update_by_identity": {
            "ref": "membership-ada",
            "roles_before": roles(&found),
            "roles_after": roles(&after),
            "identity_preserved": model_iids(&relinked, Membership::iid) == first_iid && after.iid() == first.iid(),
            "count_after": count_after_update - baseline,
        },
        "delete_by_identity": {
            "ref": "membership-ada",
            "deleted": model_iids(&deleted, Membership::iid) == first_iid,
            "read_after_delete": read_after_delete.is_some(),
            "count_after": count_after_delete - baseline,
            "missing_identity_noop": missing.is_empty(),
        },
        "count_after_cleanup": count_after_cleanup - baseline,
    })
}

/// What step transactions show before and after they commit or roll back.
async fn sdk_models_step_transactions(db: &Database<AppSchema>) -> Value {
    let visible = |key: &'static str| db.read(Person::get(key).exists());
    let cause = |error: &type_bridge::Error| {
        json!({"category": error.category().as_str(), "code": error.code().as_str()})
    };

    let mut write = db.write_transaction().await.expect("write transaction opens");
    write.stage(person_insert!("data-commit")).expect("insert staged");
    let inside = write.stage(Person::get("data-commit").exists()).expect("read staged");
    let outside_before_commit = visible("data-commit").await.expect("outside read");
    write.commit().await.expect("write commits");
    let commit_visibility = json!({
        "before_commit": {
            "same_transaction_visible": inside.result().expect("staged read answers"),
            "outside_transaction_visible": outside_before_commit,
        },
        "after_commit": {
            "outside_transaction_visible": visible("data-commit").await.expect("outside read"),
        },
    });
    db.write(Person::get("data-commit").delete().count()).await.expect("committed person cleanup");

    let mut write = db.write_transaction().await.expect("write transaction opens");
    write.stage(person_insert!("data-rollback")).expect("insert staged");
    let inside = write.stage(Person::get("data-rollback").exists()).expect("read staged");
    let outside_before_rollback = visible("data-rollback").await.expect("outside read");
    write.rollback().expect("rollback discards the staged statements");
    // The rollback sent nothing; the staged read answers that it rolled back.
    let unanswered = inside.result().expect_err("a discarded read has no answer");
    let rollback_visibility = json!({
        "before_rollback": {"outside_transaction_visible": outside_before_rollback},
        "after_rollback": {
            "outside_transaction_visible": visible("data-rollback").await.expect("outside read"),
        },
        "staged_result": cause(&unanswered),
    });

    // A duplicate key fails the commit with the provider's failure, and the
    // statement after it is not sent.
    db.write(person_insert!("data-poison-conflict")).await.expect("poison conflict seed");
    let mut write = db.write_transaction().await.expect("write transaction opens");
    write.stage(person_insert!("data-poison-conflict")).expect("duplicate staged");
    let later = write.stage(person_insert!("data-poison").one()).expect("later insert staged");
    let failure = write.commit().await.expect_err("a duplicate key fails the commit");
    // The later statement answers the commit's failure.
    let unsent = later.result().expect_err("the later insert has no answer");
    let poison = json!({
        "first_cause": cause(&failure),
        "later_result": cause(&unsent),
        "later_persisted": visible("data-poison").await.expect("outside read"),
    });
    db.write(Person::get("data-poison-conflict").delete().count())
        .await
        .expect("poison conflict cleanup");
    json!({
        "commit_visibility": commit_visibility,
        "rollback_visibility": rollback_visibility,
        "poison": poison,
    })
}

#[tokio::test]
async fn sdk_models_data_model_runtime_live() {
    let Some(_) = env::var_os("TYPE_BRIDGE_SDK_MODELS_RUST_SUPPLEMENT") else {
        println!("generated Models Rust live supplement: not requested");
        return;
    };
    let entry = sdk_matrix_entry("models");
    require_sdk_server_version(&entry).await;
    let db = database().await;
    let entity_batch_insert_put = sdk_models_entity_batch(&db).await;
    let (relation_batch_insert_put, relation_batch_update_delete_atomic) =
        sdk_models_relation_batch(&db).await;
    let entity_batch_update_delete_atomic = sdk_models_counter_batch(&db).await;
    let entity_observation = sdk_models_unkeyed_counter(&db).await;
    db.write(Robot::insert().robot_id(-7).val_constrained(20))
        .await
        .expect("membership robot insert");
    let relation_observation = sdk_models_unkeyed_membership(&db).await;
    let borrowed_transaction_lifecycle = sdk_models_step_transactions(&db).await;
    db.write(Robot::get(-7).delete().count()).await.expect("robot cleanup");
    for key in ["data-ada", "data-dana"] {
        db.write(Person::get(key).delete().count()).await.expect("person cleanup");
    }
    sdk_models_empty_ordered_plans(&db).await;

    let journey_bytes = fs::read(sdk_env_path("TYPE_BRIDGE_SDK_MODELS_JOURNEY"))
        .expect("Models journey is readable");
    let journey: Value =
        serde_json::from_slice(&journey_bytes).expect("Models journey is valid JSON");
    let semantic_fingerprint: Value = serde_json::from_str(SEMANTIC_SCHEMA_FINGERPRINT_JSON)
        .expect("generated staged semantic fingerprint is valid JSON");
    let projection_fingerprint: Value = serde_json::from_str(PROJECTION_FINGERPRINT_JSON)
        .expect("generated staged projection fingerprint is valid JSON");
    assert_eq!(
        semantic_fingerprint,
        entry["expected_fingerprints"]["semantic"]
    );
    assert_eq!(
        projection_fingerprint,
        entry["expected_fingerprints"]["projections"]["rust"]
    );
    let expected = sdk_rust_expected(&journey);
    let results = [
        (
            "borrowed_transaction_lifecycle",
            "lifecycle",
            borrowed_transaction_lifecycle,
        ),
        (
            "entity_batch_insert_put",
            "direct_runtime",
            entity_batch_insert_put,
        ),
        (
            "entity_batch_update_delete_atomic",
            "direct_runtime",
            entity_batch_update_delete_atomic,
        ),
        (
            "relation_batch_insert_put",
            "direct_runtime",
            relation_batch_insert_put,
        ),
        (
            "relation_batch_update_delete_atomic",
            "direct_runtime",
            relation_batch_update_delete_atomic,
        ),
        (
            "unkeyed_entity_iid_lifecycle",
            "direct_runtime",
            entity_observation,
        ),
        (
            "unkeyed_relation_iid_lifecycle",
            "direct_runtime",
            relation_observation,
        ),
    ]
    .into_iter()
    .map(|(observation_ref, proof_kind, observation)| {
        // The journey less Rust's gaps: a filled gap fails here.
        assert_eq!(
            observation, expected[observation_ref],
            "Models observation {observation_ref}"
        );
        json!({
            "observation_ref": observation_ref,
            "proof_kind": proof_kind,
            "outcome": "passed",
            "observation": observation,
        })
    })
    .collect::<Vec<_>>();
    let supplement = json!({
        "format": "typebridge.sdk-models-live-supplement/v1",
        "binding": "rust",
        "producer": "type-bridge-rust.sdk-models-data-model-runtime-live",
        "semantic_profile": sdk_matrix_profile(&entry),
        "semantic_fingerprint": semantic_fingerprint,
        "projection_fingerprint": projection_fingerprint,
        "results": results,
    });
    publish_sdk_report(
        &sdk_env_path("TYPE_BRIDGE_SDK_MODELS_RUST_SUPPLEMENT"),
        supplement,
    );
    println!("generated Models Rust live supplement: passed");
}

#[tokio::test]
async fn temporal_values_survive_hydration_and_replacement_updates() {
    let db = database().await;
    let stored = db
        .write(
            Person::insert()
                .identifier("temporal-fidelity")
                .score(1)
                .val_bool(true)
                .val_constrained(40)
                .val_date(Date::try_new("-0001-01-01").unwrap())
                .val_datetime(DateTime::try_new("2024-01-01T00:00:00.123456789").unwrap())
                .val_datetime_tz(
                    DateTimeTz::try_new("2024-01-01T00:00:00.123456789[Asia/Seoul]").unwrap(),
                )
                .val_decimal(Decimal::try_new("0.0000001").unwrap())
                .val_double(3.5)
                .val_duration(Duration::try_new("P1M").unwrap())
                .one(),
        )
        .await
        .unwrap();
    let assert_temporal = |person: &Person| {
        assert_eq!(person.val_date().value().as_str(), "-0001-01-01");
        assert_eq!(person.val_datetime().value().as_str(), "2024-01-01T00:00:00.123456789");
        assert_eq!(person.val_datetime_tz().value().as_str(), "2024-01-01T00:00:00.123456789[Asia/Seoul]");
        assert_eq!(person.val_duration().value().as_str(), "P1M");
    };
    assert_temporal(&stored);
    // Setting another field rewrites the row; the temporal values stay exact.
    let person = Person::get("temporal-fidelity");
    let updated = db.write(person.clone().set(Person::SCORE, 2).one()).await.unwrap();
    assert_temporal(&updated);
    let reread = db.read(person.clone().one()).await.unwrap();
    assert_temporal(&reread);
    assert_eq!(reread.score().value(), &2);
    db.write(person.delete().count()).await.unwrap();
    db.close().unwrap();
}
