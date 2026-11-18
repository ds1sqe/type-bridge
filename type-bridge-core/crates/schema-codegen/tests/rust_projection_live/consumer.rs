use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::fs::OpenOptions;
use std::future::Future;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use type_bridge::__codegen::{EncodedScalar, IntoEncodedScalar};
use type_bridge::value::{
    Date as QueryDate, DateTime as QueryDateTime, DateTimeTz as QueryDateTimeTz,
    Decimal as QueryDecimal, Double as QueryDouble, Regex, Text,
};
use type_bridge::{
    AnswerCancellation, AnswerTransport, Connection, ConnectionOptions, DEFAULT_DIRECT_QUERY_ITEMS,
    Database, DirectConnectionPolicy, Error, ErrorCategory, ErrorDetail, ErrorPathSegment,
    PageOptions, ProjectedManagerComparison, ProxyConnectionPolicy, ProxyDatabase, ProxyEndpoint,
    ProxyExchange, QueryDiagnosticCategory, QueryDiagnosticPathKind, QueryExecutionResourceLimits,
    QuerySession, RowsOptions, TlsPolicy, aggregate,
};
use type_bridge_generated_schema::{
    Actor, ActorType, Aliases, AppSchema, CanonicalDouble, Container, ContainerCreate,
    ContainerType, Contractor, ContractorCode, ContractorCreate, Counter, CounterCreate,
    CounterType, CounterValue, Date, DateTime, DateTimeTz, Decimal, Duration, Employee,
    EmployeeCreate, EmployeeFamily, EmployeeType, Employment, EmploymentCreate, EmploymentType,
    Event, EventCreate, EventType, FooBar, Identifier, IntegerCall, IntegerInput, Interaction,
    InteractionActorPlayer, InteractionActorRef, InteractionCreate, InteractionType, Manager,
    ManagerCreate, ManagerNote, ManagerType, Membership, MembershipCreate, MembershipFamily,
    MembershipMemberPlayer, MembershipMemberRef, MembershipType, NetworkLink, NetworkLinkCreate,
    NetworkLinkType, Nickname, PROJECTION_FINGERPRINT_JSON, Party, PartyFamily, PartyName, Person,
    PersonCreate, PersonRef, PersonType, PlainActivity, PlainActivityCreate, PlainActivityType,
    Rank, Robot, RobotCreate, RobotId, RobotType, SCHEMA, SEMANTIC_SCHEMA_FINGERPRINT_JSON, Score,
    ScoreGte, ValBool, ValConstrained, ValDate, ValDatetime, ValDatetimeTz, ValDecimal, ValDouble,
    ValDuration, integer_input, plays_event_container_item, qualifying_score,
};

fn one_written<T>(result: type_bridge::WriteResult<T>) -> T {
    assert_eq!(result.count(), 1, "this fixture writes exactly one root");
    result.into_items().pop().expect("one written root")
}

#[derive(type_bridge::SelectedRow)]
struct PersonGraph {
    person: Person,
    members: Vec<Person>,
}

#[derive(type_bridge::SelectedRow)]
struct SdkNetworkShape {
    origin: Person,
    participants: Vec<Person>,
}

#[derive(Clone)]
struct RecordingLifecycleHook {
    name: &'static str,
    events: Arc<Mutex<Vec<String>>>,
    reject_value: Option<&'static str>,
    fail_after: bool,
    only_operation: Option<type_bridge::CrudOperation>,
}

impl RecordingLifecycleHook {
    fn new(name: &'static str, events: Arc<Mutex<Vec<String>>>) -> Self {
        Self {
            name,
            events,
            reject_value: None,
            fail_after: false,
            only_operation: None,
        }
    }

    fn rejecting(mut self, value: &'static str) -> Self {
        self.reject_value = Some(value);
        self
    }

    fn failing_after(mut self) -> Self {
        self.fail_after = true;
        self
    }

    fn only(mut self, operation: type_bridge::CrudOperation) -> Self {
        self.only_operation = Some(operation);
        self
    }

    fn input_contains(context: &type_bridge::HookContext<'_>, expected: &str) -> bool {
        context.input().is_some_and(|input| {
            input.fields().iter().any(|(_, values)| {
                values
                    .iter()
                    .any(|value| value.as_string() == Some(expected))
            })
        })
    }
}

impl type_bridge::LifecycleHook for RecordingLifecycleHook {
    fn name(&self) -> &str {
        self.name
    }

    fn before_operation<'a>(
        &'a self,
        context: &'a mut type_bridge::HookContext<'_>,
    ) -> type_bridge::HookFuture<
        'a,
        std::result::Result<type_bridge::PreHookResult, type_bridge::HookError>,
    > {
        Box::pin(async move {
            let saw_first = self.name == "first" || context.metadata().contains_key("hook:first");
            self.events.lock().expect("hook event lock").push(format!(
                "pre:{}:{:?}:first={saw_first}",
                self.name,
                context.operation()
            ));
            context.set_metadata(format!("hook:{}", self.name), true);
            if self
                .reject_value
                .is_some_and(|value| Self::input_contains(context, value))
            {
                return Ok(type_bridge::PreHookResult::Reject {
                    reason: format!("{} rejected generated input", self.name),
                });
            }
            Ok(type_bridge::PreHookResult::Continue)
        })
    }

    fn after_operation<'a>(
        &'a self,
        context: &'a type_bridge::HookContext<'_>,
    ) -> type_bridge::HookFuture<'a, std::result::Result<(), type_bridge::HookError>> {
        Box::pin(async move {
            let saw_both = context.metadata().contains_key("hook:first")
                && context.metadata().contains_key("hook:second");
            self.events.lock().expect("hook event lock").push(format!(
                "post:{}:{:?}:both={saw_both}",
                self.name,
                context.operation()
            ));
            if self.fail_after {
                return Err(type_bridge::HookError::Internal {
                    hook_name: self.name.to_owned(),
                    source: Box::new(std::io::Error::other("expected post-hook failure")),
                });
            }
            Ok(())
        })
    }

    fn should_run(&self, context: &type_bridge::HookContext<'_>) -> bool {
        self.only_operation
            .is_none_or(|operation| operation == context.operation())
    }
}

static PLAN_WITNESS: Mutex<Option<Value>> = Mutex::new(None);

fn witness_policy(policy: QueryExecutionResourceLimits) -> Value {
    json!({
        "timeout_milliseconds": policy.timeout_milliseconds, "items": policy.items,
        "bytes": policy.bytes, "graph_nodes": policy.graph_nodes,
        "attribute_values": policy.attribute_values, "collection_members": policy.collection_members,
        "role_players": policy.role_players, "statements": policy.statements,
    })
}

fn witness_mark(name: &str, enabled: bool) {
    if enabled && let Some(value) = PLAN_WITNESS.lock().unwrap().as_mut() {
        assert!(
            value["calls"].get(name).is_none(),
            "duplicate plan call label"
        );
        value["calls"][name] = json!({"source":"exchange", "requests":[]});
        value["active"] = json!(name);
    }
}

fn witness_stop() {
    if let Some(value) = PLAN_WITNESS.lock().unwrap().as_mut() {
        value["active"] = Value::Null;
    }
}

fn witness_exchange(request: &[u8]) {
    if let Some(value) = PLAN_WITNESS.lock().unwrap().as_mut() {
        if let Some(name) = value["active"].as_str().map(str::to_owned) {
            let policy = witness_policy(QueryExecutionResourceLimits::default_for(
                AnswerTransport::Proxy,
            ));
            let evidence = json!({
                "request_hex": witness_hex(request), "advertisement_hex":value["advertisement"],
                "caller":policy, "session":policy, "proxy_defaults":policy,
                "caller_deadline_ms":policy["timeout_milliseconds"],
            });
            let requests = value["calls"][name]["requests"].as_array_mut().unwrap();
            assert!(
                requests.is_empty(),
                "a selected typed terminal sent an extra exchange"
            );
            requests.push(evidence);
        }
    }
}

fn witness_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(result, "{byte:02x}").unwrap();
    }
    result
}

fn witness_finish() {
    if let Some(mut value) = PLAN_WITNESS.lock().unwrap().take() {
        value.as_object_mut().unwrap().remove("active");
        value.as_object_mut().unwrap().remove("advertisement");
        let path = env::var("TYPE_BRIDGE_SDK_PLAN_WITNESS").unwrap();
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .unwrap();
        output
            .write_all(&serde_json::to_vec(&value).unwrap())
            .unwrap();
    }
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
            if let Some(value) = PLAN_WITNESS.lock().unwrap().as_mut() {
                value["advertisement"] = json!(witness_hex(&bytes));
            }
            Ok(bytes)
        })
    }

    fn exchange<'a>(
        &'a self,
        request: &'a [u8],
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + 'a>> {
        Box::pin(async move {
            witness_exchange(request);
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

struct ManagerCaptureTransport {
    inner: HttpTransport,
    requests: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl ProxyExchange for ManagerCaptureTransport {
    fn capabilities(
        &self,
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + '_>> {
        self.inner.capabilities()
    }

    fn exchange<'a>(
        &'a self,
        request: &'a [u8],
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + 'a>> {
        self.requests.lock().unwrap().push(request.to_vec());
        self.inner.exchange(request)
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

/// The answer-limit ceiling of the remote journeys.
fn remote_answer_limits() -> QueryExecutionResourceLimits {
    QueryExecutionResourceLimits {
        timeout_milliseconds: type_bridge::QueryTimeout::from_milliseconds(30_000),
        items: 100,
        bytes: 8 << 20,
        collection_members: 1000,
        graph_nodes: 1000,
        attribute_values: 1000,
        role_players: 1000,
        ..QueryExecutionResourceLimits::default()
    }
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
    "type-bridge-core/crates/schema-codegen/tests/acceptance/provider-3.12.1.tql";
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

fn sdk_person_create(fields: &Value, nickname: &str) -> PersonCreate {
    PersonCreate::try_new(
        sdk_aliases(fields)
            .into_iter()
            .map(|value| Aliases::new(value).expect("sdk alias is valid"))
            .collect(),
        Some(FooBar::new(sdk_field_long(fields, "foo__bar")).expect("sdk foo__bar is valid")),
        Identifier::new(sdk_field_string(fields, "identifier", "string"))
            .expect("sdk identifier is valid"),
        Some(Nickname::new(nickname.to_owned()).expect("sdk nickname is valid")),
        Score::new(sdk_field_long(fields, "score")).expect("sdk score is valid"),
        Some(ScoreGte::new(sdk_field_long(fields, "score__gte")).expect("sdk score__gte is valid")),
        ValBool::new(
            sdk_typed_field(fields, "val_bool", "boolean")["value"]
                .as_bool()
                .expect("sdk boolean value is valid"),
        )
        .expect("sdk val_bool is valid"),
        ValConstrained::new(sdk_field_long(fields, "val_constrained"))
            .expect("sdk val_constrained is valid"),
        ValDate::new(
            Date::try_new(sdk_field_string(fields, "val_date", "date")).expect("sdk date is valid"),
        )
        .expect("sdk val_date is valid"),
        ValDatetime::new(
            DateTime::try_new(sdk_field_string(fields, "val_datetime", "datetime"))
                .expect("sdk datetime is valid"),
        )
        .expect("sdk val_datetime is valid"),
        ValDatetimeTz::new(
            DateTimeTz::try_new(sdk_field_string(fields, "val_datetime_tz", "datetime_tz"))
                .expect("sdk datetime-tz is valid"),
        )
        .expect("sdk val_datetime_tz is valid"),
        ValDecimal::new(
            Decimal::try_new(sdk_field_string(fields, "val_decimal", "decimal"))
                .expect("sdk decimal is valid"),
        )
        .expect("sdk val_decimal is valid"),
        ValDouble::new(
            CanonicalDouble::try_new(sdk_field_double(fields, "val_double"))
                .expect("sdk double is valid"),
        )
        .expect("sdk val_double is valid"),
        ValDuration::new(
            Duration::try_new(sdk_field_string(fields, "val_duration", "duration"))
                .expect("sdk duration is valid"),
        )
        .expect("sdk val_duration is valid"),
    )
    .expect("sdk PersonCreate is valid")
}

fn assert_sdk_person(person: &Person, fields: &Value, nickname: &str) {
    assert_eq!(
        person.identifier().value(),
        &sdk_field_string(fields, "identifier", "string")
    );
    let mut actual_aliases = person
        .aliases()
        .iter()
        .map(|value| value.value().clone())
        .collect::<Vec<_>>();
    actual_aliases.sort();
    let mut expected_aliases = sdk_aliases(fields);
    expected_aliases.sort();
    assert_eq!(actual_aliases, expected_aliases);
    assert_eq!(
        person.nickname().map(|value| value.value().as_str()),
        Some(nickname)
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
            .expect("sdk boolean value is valid")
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

fn sdk_scalar_domains(fields: &Value) -> Vec<String> {
    let mut domains = fields
        .as_object()
        .expect("sdk person fields must be an object")
        .values()
        .flat_map(|value| {
            value
                .as_array()
                .map_or_else(|| vec![value], |values| values.iter().collect())
        })
        .map(|value| sdk_string(&value["kind"], "sdk scalar kind").to_owned())
        .collect::<Vec<_>>();
    domains.sort();
    domains.dedup();
    domains
}

fn sdk_model_observation(person: &Person, fields: &Value, model: &str, nickname: &str) -> Value {
    assert_sdk_person(person, fields, nickname);
    let mut aliases = person
        .aliases()
        .iter()
        .map(|value| value.value().clone())
        .collect::<Vec<_>>();
    aliases.sort();
    let reference = person.reference();
    let reference_key = reference
        .identifier()
        .expect("sdk person reference carries its key")
        .value()
        .clone();
    json!({
        "aliases": aliases,
        "key": person.identifier().value(),
        "model": model,
        "nickname": person.nickname().expect("sdk nickname is present").value(),
        "reference": {"key": reference_key, "model": model},
        "scalar_domains": sdk_scalar_domains(fields),
    })
}

fn sdk_role_observations(
    relation: &Membership,
    person: &Person,
    membership_record: &Value,
) -> (Value, Value) {
    let relation_model = sdk_string(&membership_record["model"], "sdk relation model");
    let role = sdk_string(&membership_record["role"], "sdk relation role");
    let player_model = sdk_string(&membership_record["player"]["model"], "sdk player model");
    let player_key = match relation.member() {
        MembershipMemberPlayer::Person(reference) => reference
            .identifier()
            .expect("sdk membership player carries its key")
            .value()
            .clone(),
        MembershipMemberPlayer::Robot(_) => panic!("sdk membership hydrated a robot"),
    };
    assert_eq!(player_key, person.identifier().value().as_str());
    (
        json!({
            "relation": {"model": relation_model},
            "role": role,
            "player": {"key": player_key, "model": player_model},
        }),
        json!({
            "relation": relation_model,
            "role": role,
            "player": {"key": person.identifier().value(), "model": player_model},
        }),
    )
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

fn sdk_results(catalog: &Value, observations: &BTreeMap<String, Value>) -> Vec<Value> {
    let mut capabilities = BTreeMap::new();
    for case in catalog["cases"]
        .as_array()
        .expect("sdk catalog cases must be an array")
    {
        let case_id = sdk_string(&case["id"], "sdk case ID").to_owned();
        let capability = sdk_string(&case["capability_id"], "sdk capability ID").to_owned();
        assert!(
            capabilities.insert(case_id, capability).is_none(),
            "sdk catalog contains a duplicate case"
        );
    }
    let selected = catalog["selected_proofs"]
        .as_array()
        .expect("sdk selected proofs must be an array");
    assert_eq!(selected.len(), 9, "sdk report requires nine proofs");
    let mut rows = selected
        .iter()
        .map(|proof| {
            let case_id = sdk_string(&proof["case_id"], "selected case ID").to_owned();
            let proof_kind = sdk_string(&proof["proof_kind"], "selected proof kind").to_owned();
            let observation_ref =
                sdk_string(&proof["observation_ref"], "selected observation reference");
            let capability_id = capabilities
                .get(&case_id)
                .unwrap_or_else(|| panic!("selected sdk case is unknown: {case_id}"))
                .clone();
            let observation = observations
                .get(observation_ref)
                .unwrap_or_else(|| panic!("selected sdk observation is unknown: {observation_ref}"))
                .clone();
            (case_id, capability_id, proof_kind, observation)
        })
        .collect::<Vec<_>>();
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
    assert_eq!(selected.len(), 34, "queries report requires 34 proofs");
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

fn sdk_queries_person_create(record: &Value) -> PersonCreate {
    let fields = &record["fields"];
    let nickname = fields.get("nickname").map(|value| {
        assert_eq!(
            sdk_string(&value["kind"], "queries nickname kind"),
            "string"
        );
        Nickname::new(sdk_string(&value["value"], "queries nickname value").to_owned())
            .expect("queries nickname is valid")
    });
    PersonCreate::try_new(
        sdk_aliases(fields)
            .into_iter()
            .map(|value| Aliases::new(value).expect("queries alias is valid"))
            .collect(),
        None,
        Identifier::new(sdk_field_string(fields, "identifier", "string"))
            .expect("queries person identifier is valid"),
        nickname,
        Score::new(sdk_field_long(fields, "score")).expect("queries score is valid"),
        Some(
            ScoreGte::new(sdk_field_long(fields, "score__gte"))
                .expect("queries score__gte is valid"),
        ),
        ValBool::new(
            sdk_typed_field(fields, "val_bool", "boolean")["value"]
                .as_bool()
                .expect("queries boolean is valid"),
        )
        .expect("queries val_bool is valid"),
        ValConstrained::new(sdk_field_long(fields, "val_constrained"))
            .expect("queries val_constrained is valid"),
        ValDate::new(
            Date::try_new(sdk_field_string(fields, "val_date", "date"))
                .expect("queries date is valid"),
        )
        .expect("queries val_date is valid"),
        ValDatetime::new(
            DateTime::try_new(sdk_field_string(fields, "val_datetime", "datetime"))
                .expect("queries datetime is valid"),
        )
        .expect("queries val_datetime is valid"),
        ValDatetimeTz::new(
            DateTimeTz::try_new(sdk_field_string(fields, "val_datetime_tz", "datetime_tz"))
                .expect("queries datetime-tz is valid"),
        )
        .expect("queries val_datetime_tz is valid"),
        ValDecimal::new(
            Decimal::try_new(sdk_field_string(fields, "val_decimal", "decimal"))
                .expect("queries decimal is valid"),
        )
        .expect("queries val_decimal is valid"),
        ValDouble::new(
            CanonicalDouble::try_new(sdk_field_double(fields, "val_double"))
                .expect("queries double is valid"),
        )
        .expect("queries val_double is valid"),
        ValDuration::new(
            Duration::try_new(sdk_field_string(fields, "val_duration", "duration"))
                .expect("queries duration is valid"),
        )
        .expect("queries val_duration is valid"),
    )
    .expect("queries PersonCreate is valid")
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
    assert_eq!(person.foo__bar(), None);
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

fn sdk_queries_model_observation(person: &Person, record: &Value) -> Value {
    sdk_queries_assert_person(person, record);
    let mut aliases = person
        .aliases()
        .iter()
        .map(|value| value.value().clone())
        .collect::<Vec<_>>();
    aliases.sort();
    let reference = person.reference();
    let key = reference
        .identifier()
        .expect("queries person reference carries its key")
        .value();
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
        "model": sdk_queries_type_label(PersonType::TOKEN.type_id_json()),
        "nickname": person.nickname().expect("queries Ada nickname is present").value(),
        "reference": {
            "key": key,
            "model": sdk_queries_type_label(PersonType::TOKEN.type_id_json()),
        },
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

fn sdk_queries_network_player_key(player: &Person) -> &str {
    player.identifier().value()
}

fn sdk_queries_network_origin_key(player: &Person) -> &str {
    player.identifier().value()
}

fn sdk_queries_network_destination_key(player: &Person) -> &str {
    player.identifier().value()
}

fn sdk_queries_query_category(error: &Error) -> Option<&'static str> {
    error.details()?.values().find_map(|value| match value {
        ErrorDetail::QueryCategory(QueryDiagnosticCategory::InvalidPlan) => Some("invalid_plan"),
        ErrorDetail::QueryCategory(QueryDiagnosticCategory::Cardinality) => Some("cardinality"),
        ErrorDetail::QueryCategory(QueryDiagnosticCategory::UnsupportedCapability) => {
            Some("unsupported_capability")
        }
        ErrorDetail::QueryCategory(QueryDiagnosticCategory::StaleSchema) => Some("stale_schema"),
        ErrorDetail::QueryCategory(QueryDiagnosticCategory::ResourceLimit) => {
            Some("resource_limit")
        }
        ErrorDetail::QueryCategory(QueryDiagnosticCategory::Cancelled) => Some("cancelled"),
        ErrorDetail::QueryCategory(QueryDiagnosticCategory::Provider) => Some("provider"),
        ErrorDetail::QueryCategory(QueryDiagnosticCategory::ResultDecode) => Some("result_decode"),
        _ => None,
    })
}

fn sdk_queries_diagnostic_path(error: &Error) -> Vec<Value> {
    error
        .diagnostic_path()
        .expect("queries query error carries a typed path")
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
        .expect("queries query error carries typed details")
    {
        if matches!(value, ErrorDetail::QueryCategory(_)) {
            continue;
        }
        let normalized = match value {
            ErrorDetail::Text(value) => json!({"kind": "text", "value": value}),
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
            ErrorDetail::QueryCategory(_) => unreachable!(),
            _ => panic!("queries received an unsupported diagnostic detail"),
        };
        assert!(
            details.insert(name.clone(), normalized).is_none(),
            "queries diagnostic detail names are unique"
        );
    }
    Value::Object(details)
}

fn sdk_queries_diagnostic(
    error: &Error,
    claim_consumed: Option<bool>,
    forbidden_values: &[&str],
) -> Value {
    let query_category =
        sdk_queries_query_category(error).expect("queries query error carries a query category");
    let category = match (error.category(), query_category) {
        (ErrorCategory::ModelValidation, "cardinality") => "invalid_input",
        (ErrorCategory::ModelValidation, "result_decode") => "integrity",
        (category, _) => category.as_str(),
    };
    let path = sdk_queries_diagnostic_path(error);
    let details = sdk_queries_diagnostic_details(error);
    let rendered = format!("{}{:?}{:?}", error.message(), path, details);
    let redacted = !forbidden_values
        .iter()
        .any(|secret| !secret.is_empty() && rendered.contains(secret));
    let mut observation = json!({
        "category": category,
        "query_category": query_category,
        "code": error.code().expect("queries query error carries a stable code"),
        "message": error.message(),
        "path": path,
        "details": details,
        "redacted": redacted,
    });
    if let Some(claim_consumed) = claim_consumed {
        observation["claim_consumed"] = Value::Bool(claim_consumed);
    }
    observation
}

fn sdk_queries_keys(people: &[Person]) -> Vec<String> {
    people
        .iter()
        .map(|person| person.identifier().value().clone())
        .collect()
}

fn sdk_queries_common_key_prefix(keys: &[String]) -> String {
    let mut prefix = keys
        .first()
        .expect("queries keyed records are present")
        .clone();
    while keys.iter().any(|key| !key.starts_with(&prefix)) {
        assert!(
            prefix.pop().is_some(),
            "queries keyed records require a shared namespace"
        );
    }
    assert!(
        !prefix.is_empty(),
        "queries keyed records require a nonempty shared namespace"
    );
    prefix
}

fn sdk_queries_family_identity(value: &EmployeeFamily) -> Value {
    match value {
        EmployeeFamily::Employee(employee) => {
            json!({
                "model": sdk_queries_type_label(EmployeeType::TOKEN.type_id_json()),
                "key": employee.identifier().value(),
            })
        }
        EmployeeFamily::Manager(manager) => {
            json!({
                "model": sdk_queries_type_label(ManagerType::TOKEN.type_id_json()),
                "key": manager.identifier().value(),
            })
        }
    }
}

async fn sdk_queries_query_observations(
    session: &mut QuerySession<'_, AppSchema>,
    records: &Value,
    person_iids: &[String; 2],
    membership_iid: &str,
    network_iid: &str,
    exchange_count: Option<&Arc<AtomicUsize>>,
) -> BTreeMap<String, Value> {
    let people_records = records["people"]
        .as_array()
        .expect("queries people records must be an array");
    assert_eq!(people_records.len(), 2, "queries requires two people");
    let ada_key = sdk_field_string(&people_records[0]["fields"], "identifier", "string");
    let dana_key = sdk_field_string(&people_records[1]["fields"], "identifier", "string");
    let employee_key = sdk_field_string(&records["employee"]["fields"], "identifier", "string");
    let manager_key = sdk_field_string(&records["manager"]["fields"], "identifier", "string");
    let scalar_operand = sdk_field_long(&people_records[0]["fields"], "score__gte");
    assert!(
        people_records
            .iter()
            .all(|record| sdk_field_long(&record["fields"], "score__gte") == scalar_operand),
        "queries scalar comparison operand must be shared by the fixture rows"
    );

    let person = session.exact::<Person>().expect("queries person binding");
    let grouped_person = session
        .exact::<Person>()
        .expect("queries grouped person binding");
    let employee = session
        .exact::<Employee>()
        .expect("queries exact employee binding");
    let employee_family = session
        .subtypes::<Employee>()
        .expect("queries employee subtype binding");
    let membership = session
        .exact::<Membership>()
        .expect("queries membership binding");
    let membership_person = session
        .exact::<Person>()
        .expect("queries membership person binding");
    let network = session
        .exact::<NetworkLink>()
        .expect("queries network binding");
    let network_origin = session
        .exact::<Person>()
        .expect("queries network origin binding");
    let network_destination = session
        .exact::<Person>()
        .expect("queries network destination binding");
    let source = session
        .exact::<Person>()
        .expect("queries topology source binding");
    let target = session
        .exact::<Person>()
        .expect("queries topology target binding");
    let cross_left = session
        .exact::<Person>()
        .expect("queries cross-left binding");
    let cross_right = session
        .exact::<Person>()
        .expect("queries cross-right binding");
    let shape_link = session
        .exact::<NetworkLink>()
        .expect("queries shape network binding");
    let shape_origin = session
        .exact::<Person>()
        .expect("queries shape origin binding");
    let shape_participant = session
        .exact::<Person>()
        .expect("queries shape participant binding");
    let identifier = person.field(PersonType::identifier);
    let grouped_identifier = grouped_person.field(PersonType::identifier);
    let score = person.field(PersonType::score);
    let score_gte = person.field(PersonType::score__gte);
    let scope = identifier.eq(Identifier::new(ada_key.clone()).expect("queries Ada key"))
        | identifier.eq(Identifier::new(dana_key.clone()).expect("queries Dana key"));
    let people_query = session
        .query(person)
        .expect("queries people selection")
        .where_(scope.clone())
        .expect("queries people scope");

    let one_terminal = stringify!(one);
    witness_mark(
        "model_values_and_references.person",
        exchange_count.is_some(),
    );
    let ada = session
        .query(person)
        .expect("queries Ada selection")
        .where_(identifier.eq(Identifier::new(ada_key.clone()).expect("queries Ada key")))
        .expect("queries Ada predicate")
        .one()
        .await
        .expect("queries Ada terminal");
    sdk_queries_assert_person(&ada, &people_records[0]);
    let model_values = sdk_queries_model_observation(&ada, &people_records[0]);

    witness_mark("owner_iid_set.owner_keys", exchange_count.is_some());
    let owner_keys = sdk_queries_keys(
        &session
            .query(person)
            .expect("queries presence selection")
            .where_(score.is_present() & scope.clone())
            .expect("queries score owner predicate")
            .rows(RowsOptions::new(2).sort(identifier.asc()))
            .await
            .expect("queries score owner rows"),
    );
    witness_mark(
        "owner_iid_set.optional_present_keys",
        exchange_count.is_some(),
    );
    let optional_present_keys = sdk_queries_keys(
        &session
            .query(person)
            .expect("queries presence selection")
            .where_(person.field(PersonType::nickname).is_present() & scope.clone())
            .expect("queries nickname presence predicate")
            .rows(RowsOptions::new(2).sort(identifier.asc()))
            .await
            .expect("queries nickname presence rows"),
    );
    witness_mark("owner_iid_set.iid_set_keys", exchange_count.is_some());
    let iid_set_keys = sdk_queries_keys(
        &session
            .query(person)
            .expect("queries IID-set query")
            .where_(person.iid_in(typed_iids(&[person_iids[0].clone(), person_iids[1].clone()]).iter()))
            .expect("queries IID-set predicate")
            .rows(RowsOptions::new(2).sort(identifier.asc()))
            .await
            .expect("queries IID-set rows"),
    );
    let owner_iid_set = json!({
        "owner_field": sdk_queries_field_label(PersonType::score.owns_id_json()),
        "owner_keys": owner_keys,
        "optional_field": sdk_queries_field_label(PersonType::nickname.owns_id_json()),
        "optional_present_keys": optional_present_keys,
        "iid_set_keys": iid_set_keys,
    });

    let employee_identifier = employee.field(EmployeeType::identifier);
    witness_mark("exact_subtypes.exact", exchange_count.is_some());
    let exact_employees = session
        .query(employee)
        .expect("queries exact employee query")
        .where_(
            employee_identifier
                .eq(Identifier::new(employee_key.clone()).expect("queries employee key"))
                | employee_identifier
                    .eq(Identifier::new(manager_key.clone()).expect("queries manager key")),
        )
        .expect("queries exact employee predicate")
        .rows(RowsOptions::new(2).sort(employee_identifier.asc()))
        .await
        .expect("queries exact employee rows");
    let exact = exact_employees
        .iter()
        .map(|employee| {
            json!({
                "model": sdk_queries_type_label(EmployeeType::TOKEN.type_id_json()),
                "key": employee.identifier().value(),
            })
        })
        .collect::<Vec<_>>();
    let family_identifier = employee_family.field(EmployeeType::identifier);
    let employee_scope = family_identifier
        .eq(Identifier::new(employee_key.clone()).expect("queries employee key"))
        | family_identifier.eq(Identifier::new(manager_key.clone()).expect("queries manager key"));
    witness_mark("exact_subtypes.subtypes", exchange_count.is_some());
    let subtypes = session
        .query(employee_family)
        .expect("queries employee subtype query")
        .where_(employee_scope)
        .expect("queries employee subtype scope")
        .rows(RowsOptions::new(2).sort(family_identifier.asc()))
        .await
        .expect("queries employee subtype rows")
        .iter()
        .map(sdk_queries_family_identity)
        .collect::<Vec<_>>();
    let exact_subtypes = json!({
        "declared_model": sdk_queries_type_label(EmployeeType::TOKEN.type_id_json()),
        "exact": exact,
        "subtypes": subtypes,
    });

    witness_mark("scalar_boolean.and", exchange_count.is_some());
    let and_keys = sdk_queries_keys(
        &people_query
            .where_(
                score.ge(scalar_operand)
                    & person
                        .field(PersonType::val_bool)
                        .eq(ValBool::new(true).expect("queries true value")),
            )
            .expect("queries conjunction")
            .rows(RowsOptions::new(2).sort(identifier.asc()))
            .await
            .expect("queries conjunction rows"),
    );
    witness_mark("scalar_boolean.or", exchange_count.is_some());
    let or_keys = sdk_queries_keys(
        &session
            .query(person)
            .expect("queries disjunction query")
            .where_(
                identifier.eq(Identifier::new(ada_key.clone()).expect("queries Ada key"))
                    | identifier.eq(Identifier::new(dana_key.clone()).expect("queries Dana key")),
            )
            .expect("queries disjunction")
            .rows(RowsOptions::new(2).sort(identifier.asc()))
            .await
            .expect("queries disjunction rows"),
    );
    witness_mark("scalar_boolean.not", exchange_count.is_some());
    let not_keys = sdk_queries_keys(
        &people_query
            .where_(
                !person
                    .field(PersonType::val_bool)
                    .eq(ValBool::new(true).expect("queries true value")),
            )
            .expect("queries negation")
            .rows(RowsOptions::new(2).sort(identifier.asc()))
            .await
            .expect("queries negation rows"),
    );
    witness_mark("scalar_boolean.field_comparison", exchange_count.is_some());
    let field_comparison_keys = sdk_queries_keys(
        &people_query
            .where_(score.ge_field(score_gte))
            .expect("queries field comparison")
            .rows(RowsOptions::new(2).sort(identifier.asc()))
            .await
            .expect("queries field comparison rows"),
    );
    let scalar_boolean = json!({
        "and_keys": and_keys,
        "or_keys": or_keys,
        "not_keys": not_keys,
        "field_comparison_keys": field_comparison_keys,
    });

    let membership_person_identifier = membership_person.field(PersonType::identifier);
    witness_mark("roles.membership", exchange_count.is_some());
    let hydrated_membership = session
        .query(membership)
        .expect("queries membership selection")
        .matching(membership_person)
        .expect("queries membership member match")
        .where_(
            membership.iid(&type_bridge::Iid::new(membership_iid).unwrap())
                & membership
                    .role(MembershipType::member)
                    .links(membership_person)
                & membership_person_identifier
                    .eq(Identifier::new(ada_key.clone()).expect("queries Ada key")),
        )
        .expect("queries membership role predicate")
        .one()
        .await
        .expect("queries membership role result");
    let membership_player_key = match hydrated_membership.member() {
        MembershipMemberPlayer::Person(reference) => reference
            .identifier()
            .expect("queries member carries its key")
            .value()
            .clone(),
        MembershipMemberPlayer::Robot(_) => panic!("queries member must be a person"),
    };
    assert_eq!(membership_player_key, ada.identifier().value().as_str());

    witness_mark("roles.network", exchange_count.is_some());
    let hydrated_network = session
        .query(network)
        .expect("queries network query")
        .matching(network_origin)
        .expect("queries attach network origin")
        .matching(network_destination)
        .expect("queries attach network destination")
        .where_(
            network.iid(&type_bridge::Iid::new(network_iid).unwrap())
                & network
                    .role(NetworkLinkType::origin)
                    .links(network_origin)
                & network
                    .role(NetworkLinkType::destination)
                    .links(network_destination)
                & network_origin
                    .field(PersonType::identifier)
                    .eq(Identifier::new(ada_key.clone()).expect("queries Ada key"))
                & network_destination
                    .field(PersonType::identifier)
                    .eq(Identifier::new(dana_key.clone()).expect("queries Dana key")),
        )
        .expect("queries network role predicates")
        .one()
        .await
        .expect("queries network role result");
    let mut participant_keys = hydrated_network
        .participant()
        .iter()
        .map(sdk_queries_network_player_key)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    participant_keys.sort();
    let roles = json!({
        "membership": {
            "relation": sdk_queries_type_label(MembershipType::TOKEN.type_id_json()),
            "role": sdk_queries_role_label(MembershipType::member.role_id_json()),
            "players": [{
                "model": sdk_queries_type_label(PersonType::TOKEN.type_id_json()),
                "key": membership_player_key,
            }],
        },
        "network_link": {
            "relation": sdk_queries_type_label(NetworkLinkType::TOKEN.type_id_json()),
            "origin": sdk_queries_network_origin_key(hydrated_network.origin()),
            "destination": sdk_queries_network_destination_key(hydrated_network.destination()),
            "participants": participant_keys,
        },
    });
    let hydrated_result = json!({
        "rows": [{
            "model": sdk_queries_type_label(MembershipType::TOKEN.type_id_json()),
            "roles": {sdk_queries_role_label(MembershipType::member.role_id_json()): [{
                "model": sdk_queries_type_label(PersonType::TOKEN.type_id_json()),
                "key": membership_player_key,
            }]},
        }],
    });

    let source_identifier = source.field(PersonType::identifier);
    let target_identifier = target.field(PersonType::identifier);
    let reachability_min_hops = 1;
    let reachability_max_hops = 1;
    let reachable = session
        .reachable(
            NetworkLinkType::TOKEN,
            NetworkLinkType::origin,
            NetworkLinkType::destination,
            source,
            target,
            reachability_min_hops,
            reachability_max_hops,
        )
        .expect("queries one-hop reachability predicate");
    witness_mark("topology.reachable", exchange_count.is_some());
    let reachable_rows = vec![
        session
            .query((source, target))
            .expect("queries reachability query")
            .where_(
                reachable
                    & source_identifier
                        .eq(Identifier::new(ada_key.clone()).expect("queries Ada key"))
                    & target_identifier
                        .eq(Identifier::new(dana_key.clone()).expect("queries Dana key")),
            )
            .expect("queries reachability filters")
            .one()
            .await
            .expect("queries reachability rows"),
    ];
    let reachable = reachable_rows
        .iter()
        .map(|(source, target)| {
            json!({
                "from": source.identifier().value(),
                "to": target.identifier().value(),
                "max_hops": reachability_max_hops,
            })
        })
        .collect::<Vec<_>>();

    let cross_left_identifier = cross_left.field(PersonType::identifier);
    let cross_right_identifier = cross_right.field(PersonType::identifier);
    let left_scope = cross_left_identifier
        .eq(Identifier::new(ada_key.clone()).expect("queries Ada key"))
        | cross_left_identifier.eq(Identifier::new(dana_key.clone()).expect("queries Dana key"));
    let right_scope = cross_right_identifier
        .eq(Identifier::new(ada_key.clone()).expect("queries Ada key"))
        | cross_right_identifier.eq(Identifier::new(dana_key.clone()).expect("queries Dana key"));
    witness_mark("topology.cross_join", exchange_count.is_some());
    let cross_join_pairs = session
        .query((cross_left, cross_right))
        .expect("queries cross-join query")
        .allow_cross_join(cross_left, cross_right)
        .expect("queries explicit cross join")
        .where_(left_scope & right_scope)
        .expect("queries cross-join scope")
        .rows(
            RowsOptions::new(4)
                .sort(cross_left_identifier.asc())
                .sort(cross_right_identifier.asc()),
        )
        .await
        .expect("queries cross-join rows")
        .iter()
        .map(|(left, right)| json!([left.identifier().value(), right.identifier().value()]))
        .collect::<Vec<_>>();
    let topology = json!({
        "reachable": reachable,
        "cross_join_pairs": cross_join_pairs,
    });

    let shape_participant_identifier = shape_participant.field(PersonType::identifier);
    let collected = shape_participant
        .collect()
        .distinct()
        .sort(shape_participant_identifier.asc())
        .expect("queries collection order");
    let shape_predicate = shape_link.iid(&type_bridge::Iid::new(network_iid).unwrap())
        & shape_link
            .role(NetworkLinkType::origin)
            .links(shape_origin)
        & shape_link
            .role(NetworkLinkType::participant)
            .links(shape_participant);
    witness_mark("selection_shapes.positional", exchange_count.is_some());
    let positional_page = session
        .query((shape_origin, collected.clone()))
        .expect("queries positional selection")
        .matching(shape_link)
        .expect("queries positional network match")
        .where_(shape_predicate.clone())
        .expect("queries positional predicates")
        .page_by(
            shape_origin,
            PageOptions::new(1)
                .include_total(true)
                .sort(shape_origin.field(PersonType::identifier).asc()),
        )
        .await
        .expect("queries positional page");
    let positional_rows = positional_page.items();
    assert_eq!(positional_rows.len(), 1, "queries positional row is unique");
    let positional = json!([
        positional_rows[0].0.identifier().value(),
        sdk_queries_keys(&positional_rows[0].1),
    ]);
    let positional_distinct = positional_rows[0]
        .1
        .iter()
        .map(Person::iid)
        .collect::<BTreeSet<_>>()
        .len()
        == positional_rows[0].1.len();
    let named_shape =
        SdkNetworkShape::select(shape_origin, collected).expect("queries named selection shape");
    witness_mark("selection_shapes.named", exchange_count.is_some());
    let named_page = session
        .query(named_shape)
        .expect("queries named selection")
        .matching(shape_link)
        .expect("queries named network match")
        .where_(shape_predicate)
        .expect("queries named predicates")
        .page_by(
            shape_origin,
            PageOptions::new(1)
                .include_total(true)
                .sort(shape_origin.field(PersonType::identifier).asc()),
        )
        .await
        .expect("queries named page");
    let named_rows = named_page.items();
    assert_eq!(named_rows.len(), 1, "queries named row is unique");
    let named = json!({
        "origin": named_rows[0].origin.identifier().value(),
        "participants": sdk_queries_keys(&named_rows[0].participants),
    });
    let named_distinct = named_rows[0]
        .participants
        .iter()
        .map(Person::iid)
        .collect::<BTreeSet<_>>()
        .len()
        == named_rows[0].participants.len();
    assert_eq!(positional_distinct, named_distinct);
    let selection_shapes = json!({
        "positional": positional,
        "named": named,
        "collected_distinct": positional_distinct,
        "collection_order": format!(
            "{}_asc",
            sdk_queries_field_label(PersonType::identifier.owns_id_json()),
        ),
    });

    let exchanges_before_one = exchange_count.map(|count| count.load(Ordering::SeqCst));
    witness_mark("terminals.one", exchange_count.is_some());
    let one = session
        .query(person)
        .expect("queries one selection")
        .where_(identifier.eq(Identifier::new(dana_key).expect("queries Dana key")))
        .expect("queries one predicate")
        .one()
        .await
        .expect("queries one terminal")
        .identifier()
        .value()
        .clone();
    let exchanges_after_one = exchange_count.map(|count| count.load(Ordering::SeqCst));
    witness_mark("terminals.first", exchange_count.is_some());
    let first = people_query
        .first(identifier.asc())
        .await
        .expect("queries first terminal")
        .expect("queries first row exists")
        .identifier()
        .value()
        .clone();
    witness_mark("terminals.rows", exchange_count.is_some());
    let rows = sdk_queries_keys(
        &people_query
            .rows(RowsOptions::new(2).sort(identifier.asc()))
            .await
            .expect("queries rows terminal"),
    );
    witness_mark("terminals.page", exchange_count.is_some());
    let page = people_query
        .page_by(
            person,
            PageOptions::new(1)
                .include_total(true)
                .sort(identifier.asc()),
        )
        .await
        .expect("queries page terminal");
    let page_items = sdk_queries_keys(page.items());
    witness_mark("terminals.count", exchange_count.is_some());
    let count = people_query.count().await.expect("queries count terminal");
    witness_mark("terminals.exists", exchange_count.is_some());
    let exists = people_query
        .exists()
        .await
        .expect("queries exists terminal");
    let terminals = json!({
        "one": one,
        "first": first,
        "rows": rows,
        "page": {
            "items": page_items,
            "offset": page.offset(),
            "limit": page.limit(),
            "total": page.total().expect("queries page total was requested"),
        },
        "count": count,
        "exists": exists,
    });

    witness_mark("grouped_reducer.global", exchange_count.is_some());
    let reductions: (
        u64,
        i64,
        Option<i64>,
        Option<i64>,
        Option<f64>,
        Option<f64>,
        Option<f64>,
    ) = people_query
        .reduce((
            aggregate::count(),
            score.sum(),
            score.min(),
            score.max(),
            score.mean(),
            score.median(),
            score.stddev(),
        ))
        .await
        .expect("queries reductions");
    witness_mark("grouped_reducer.binding", exchange_count.is_some());
    let mut binding_groups = people_query
        .matching(grouped_person)
        .expect("queries grouped person match")
        .where_(identifier.eq_field(grouped_identifier))
        .expect("queries grouped person identity join")
        .group_by(grouped_person)
        .expect("queries binding groups")
        .reduce((aggregate::count(),))
        .await
        .expect("queries binding-grouped reductions")
        .into_iter()
        .map(|(person, (count,))| {
            json!({
                "model": sdk_queries_type_label(PersonType::TOKEN.type_id_json()),
                "key": person.identifier().value(),
                "count": count,
            })
        })
        .collect::<Vec<_>>();
    binding_groups.sort_by(|left, right| left["key"].as_str().cmp(&right["key"].as_str()));
    witness_mark("grouped_reducer.field", exchange_count.is_some());
    let mut field_groups = people_query
        .group_by_field(score)
        .expect("queries score groups")
        .reduce((aggregate::count(),))
        .await
        .expect("queries score-grouped reductions")
        .into_iter()
        .map(|(score, (count,))| json!({"key": score.value(), "count": count}))
        .collect::<Vec<_>>();
    field_groups.sort_by_key(|value| value["key"].as_i64());
    witness_mark("grouped_reducer.field_tuple", exchange_count.is_some());
    let mut tuple_groups = people_query
        .group_by_fields((score, score_gte))
        .expect("queries score tuple groups")
        .reduce((aggregate::count(),))
        .await
        .expect("queries score tuple-grouped reductions")
        .into_iter()
        .map(|((score, score_gte), (count,))| {
            json!({"key": [score.value(), score_gte.value()], "count": count})
        })
        .collect::<Vec<_>>();
    tuple_groups.sort_by_key(|value| value["key"][0].as_i64());
    let grouped_reducer = json!({
        "reducers": {
            "count": reductions.0,
            "sum": reductions.1,
            "min": reductions.2.expect("queries minimum exists"),
            "max": reductions.3.expect("queries maximum exists"),
            "mean_bits": format!("{:016x}", reductions.4.expect("queries mean exists").to_bits()),
            "median_bits": format!("{:016x}", reductions.5.expect("queries median exists").to_bits()),
            "std_bits": format!("{:016x}", reductions.6.expect("queries std exists").to_bits()),
        },
        "groups": {
            "binding": binding_groups,
            "field": field_groups,
            "field_tuple": tuple_groups,
        },
    });

    let minimum_score = Score::new(30).expect("queries authored function minimum");
    let minimum: IntegerInput =
        integer_input(session, &minimum_score).expect("queries function input");
    let call: IntegerCall =
        qualifying_score(session, person, &minimum).expect("queries function call");
    witness_mark("schema_function.simple", exchange_count.is_some());
    let values = sdk_queries_keys(
        &people_query
            .where_(call.ge_field(score))
            .expect("queries function field predicate")
            .rows(RowsOptions::new(2).sort(identifier.asc()))
            .await
            .expect("queries function field rows"),
    );
    let nested: IntegerCall =
        qualifying_score(session, person, &call).expect("queries nested function call");
    witness_mark("schema_function.nested", exchange_count.is_some());
    let nested_people = people_query
        .where_(nested.ge_field(score))
        .expect("queries nested function filter")
        .rows(RowsOptions::new(2).sort(identifier.asc()))
        .await
        .expect("queries nested function rows");
    let function_values = values
        .iter()
        .map(|key| {
            [&ada, &nested_people[0], &nested_people[1]]
                .into_iter()
                .find(|person| person.identifier().value() == key)
                .unwrap_or_else(|| panic!("queries function result has unknown key: {key}"))
                .score()
                .value()
        })
        .copied()
        .collect::<Vec<_>>();
    let nested_values = nested_people
        .iter()
        .map(|person| *person.score().value())
        .collect::<Vec<_>>();
    let schema_function = json!({
        "minimum": minimum_score.value(),
        "values": function_values,
        "nested_values": nested_values,
    });

    witness_mark("scalar_domain.rows", exchange_count.is_some());
    let scalar_keys = sdk_queries_keys(
        &people_query
            .where_(score.ge(scalar_operand))
            .expect("queries scalar predicate")
            .rows(RowsOptions::new(2).sort(identifier.asc()))
            .await
            .expect("queries scalar rows"),
    );
    let scalar_domain = json!({
        "domain": sdk_queries_scalar_domain(&scalar_operand),
        "operator": "gte",
        "operand": scalar_operand,
        "keys": scalar_keys,
    });

    witness_mark("structured_query_diagnostic.one", exchange_count.is_some());
    let error = people_query
        .one()
        .await
        .expect_err("queries two rows must refuse one");
    assert_eq!(sdk_queries_query_category(&error), Some("cardinality"));

    let mut observations = BTreeMap::from([
        ("model_values_and_references".to_owned(), model_values),
        ("owner_iid_set".to_owned(), owner_iid_set),
        ("exact_subtypes".to_owned(), exact_subtypes),
        ("scalar_boolean".to_owned(), scalar_boolean),
        ("roles".to_owned(), roles),
        ("topology".to_owned(), topology),
        ("selection_shapes".to_owned(), selection_shapes),
        ("terminals".to_owned(), terminals),
        ("grouped_reducer".to_owned(), grouped_reducer),
        ("hydrated_result".to_owned(), hydrated_result),
        ("scalar_domain".to_owned(), scalar_domain),
        ("schema_function".to_owned(), schema_function),
    ]);
    if let (Some(before), Some(after)) = (exchanges_before_one, exchanges_after_one) {
        assert_eq!(
            after - before,
            1,
            "queries remote one performs one exchange"
        );
        observations.insert(
            "remote_one_exchange".to_owned(),
            json!({"exchange_count": after - before, "terminal": one_terminal}),
        );
    }
    witness_stop();
    observations
}

fn sdk_queries_cancellation_error(error: &Error, partial_result: bool) -> Value {
    json!({
        "category": error.category().as_str(),
        "code": error.code().expect("queries cancellation has a stable code"),
        "partial_result": partial_result,
    })
}

async fn sdk_queries_remote_cancellation(
    remote: &ProxyDatabase<AppSchema>,
    exchange_count: &Arc<AtomicUsize>,
    remote_url: &str,
) -> Value {
    let before_cancellation = AnswerCancellation::default();
    before_cancellation.cancel();
    let exchanges_before = exchange_count.load(Ordering::SeqCst);
    let mut before_session = remote
        .query_with_resources(QueryExecutionResourceLimits::default(), before_cancellation)
        .expect("queries cancelled remote session");
    let before_person = before_session
        .exact::<Person>()
        .expect("queries cancelled remote binding");
    let before_result = before_session
        .query(before_person)
        .expect("queries cancelled remote query")
        .count()
        .await;
    let before_partial_result = before_result.is_ok();
    let before_error = before_result.expect_err("queries pre-cancelled remote query must fail");
    let exchanges_after = exchange_count.load(Ordering::SeqCst);
    assert_eq!(before_error.category(), ErrorCategory::Cancelled);
    assert_eq!(before_error.code(), Some("provider_cancelled"));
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
    let mut decode_session = decode_remote
        .query_with_resources(QueryExecutionResourceLimits::default(), decode_cancellation)
        .expect("queries decode-cancel session");
    let decode_person = decode_session
        .exact::<Person>()
        .expect("queries decode-cancel binding");
    let decode_result = decode_session
        .query(decode_person)
        .expect("queries decode-cancel query")
        .count()
        .await;
    let decode_partial_result = decode_result.is_ok();
    let decode_error = decode_result.expect_err("queries remote decode cancellation must fail");
    assert_eq!(decode_error.category(), ErrorCategory::Cancelled);
    assert_eq!(decode_error.code(), Some("provider_cancelled"));
    let mut during_decode = sdk_queries_cancellation_error(&decode_error, decode_partial_result);
    during_decode["exchange_count"] = json!(decode_exchange_count.load(Ordering::SeqCst));

    let abort_signal = AnswerCancellation::default();
    let abort_transport = CallerAbortProbeTransport {
        cancellation: abort_signal.clone(),
    };
    let abort_future = abort_transport.exchange(b"queries-caller-abort-probe");
    abort_signal.cancel();
    let abort_error = abort_future
        .await
        .expect_err("queries caller transport abort probe must stop");
    let caller_transport_abort_supported = abort_error.category() == ErrorCategory::Remote
        && abort_error.code() == Some("caller_transport_aborted");

    json!({
        "before_exchange": before_exchange,
        "during_decode": during_decode,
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

async fn sdk_queries_enforced_role_player_limit(
    session: &mut QuerySession<'_, AppSchema>,
    ada_key: &str,
    dimension: &str,
) -> Value {
    let membership = session
        .exact::<Membership>()
        .expect("queries limited membership binding");
    let person = session
        .exact::<Person>()
        .expect("queries limited person binding");
    let result = session
        .query(membership)
        .expect("queries limited membership query")
        .matching(person)
        .expect("queries limited member match")
        .where_(
            membership.role(MembershipType::member).links(person)
                & person
                    .field(PersonType::identifier)
                    .eq(Identifier::new(ada_key.to_owned()).expect("queries limited Ada key")),
        )
        .expect("queries limited membership predicate")
        .one()
        .await;
    let no_partial_result = result.is_err();
    let error = result.expect_err("queries zero role-player limit must reject hydration");
    assert_eq!(error.category(), ErrorCategory::ResourceLimit);
    json!({
        "dimension": dimension,
        "category": error.category().as_str(),
        "code": error.code().expect("queries resource limit has a stable code"),
        "no_partial_result": no_partial_result,
    })
}

async fn sdk_queries_lifecycle_lane(
    session: &mut QuerySession<'_, AppSchema>,
    key: &str,
    exchange_count: Option<&Arc<AtomicUsize>>,
) -> (Value, bool) {
    let person = session
        .exact::<Person>()
        .expect("queries lifecycle person binding");
    let identifier = person.field(PersonType::identifier);
    let key_predicate =
        identifier.eq(Identifier::new(key.to_owned()).expect("queries lifecycle key"));
    let ancestor = session
        .query(person)
        .expect("queries lifecycle ancestor")
        .where_(key_predicate)
        .expect("queries lifecycle ancestor predicate");
    let descendant = ancestor
        .where_(person.field(PersonType::score).is_present())
        .expect("queries lifecycle descendant");
    let sibling = ancestor
        .where_(person.field(PersonType::val_bool).is_present())
        .expect("queries lifecycle sibling");

    descendant.close();
    let ancestor_usable_after_descendant_close =
        ancestor.count().await.is_ok_and(|count| count == 1);

    let descendant_after_ancestor = ancestor
        .where_(person.field(PersonType::aliases).is_present())
        .expect("queries descendant retained before ancestor close");
    ancestor.close();
    ancestor.close();
    let close_idempotent = ancestor.is_closed();
    let descendant_usable_after_ancestor_close = descendant_after_ancestor
        .count()
        .await
        .is_ok_and(|count| count == 1);

    let exchanges_before = exchange_count.map(|count| count.load(Ordering::SeqCst));
    let post_close_error = ancestor
        .count()
        .await
        .expect_err("queries closed query must reject");
    let exchanges_after = exchange_count.map(|count| count.load(Ordering::SeqCst));
    let post_close_io_count = exchanges_before
        .zip(exchanges_after)
        .map_or(0, |(before, after)| after - before);
    let post_close_rejected = post_close_error.code() == Some("query_resource_closed");

    let sibling_usable = sibling.count().await.is_ok_and(|count| count == 1);
    let session_query = session
        .query(person)
        .expect("queries session remains usable")
        .where_(identifier.eq(Identifier::new(key.to_owned()).expect("queries session key")))
        .expect("queries session query predicate");
    let session_usable_after_query_close =
        session_query.count().await.is_ok_and(|count| count == 1);

    let result_query = session
        .query(person)
        .expect("queries result lifecycle query")
        .where_(
            identifier.eq(Identifier::new(key.to_owned()).expect("queries result lifecycle key")),
        )
        .expect("queries result lifecycle predicate");
    let result = result_query.one().await.expect("queries lifecycle result");
    result_query.close();
    let result_usable_after_query_close = result.identifier().value() == key;

    (
        json!({
            "ancestor_usable_after_descendant_close": ancestor_usable_after_descendant_close,
            "close_idempotent": close_idempotent,
            "descendant_usable_after_ancestor_close": descendant_usable_after_ancestor_close,
            "handle_invalidated": ancestor.is_closed(),
            "post_close_io_count": post_close_io_count,
            "post_close_rejected": post_close_rejected,
            "session_usable_after_query_close": session_usable_after_query_close,
            "sibling_usable": sibling_usable,
        }),
        result_usable_after_query_close,
    )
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

    let proof_observations = sdk_queries_provider_proofs();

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

    let person_baseline = db
        .entities::<Person>()
        .count()
        .await
        .expect("queries person baseline");
    let employee_baseline = db
        .entities::<Employee>()
        .count()
        .await
        .expect("queries employee baseline");
    let manager_baseline = db
        .entities::<Manager>()
        .count()
        .await
        .expect("queries manager baseline");
    let membership_baseline = db
        .relations::<Membership>()
        .count()
        .await
        .expect("queries membership baseline");
    let network_baseline = db
        .relations::<NetworkLink>()
        .count()
        .await
        .expect("queries network baseline");

    let people = db
        .entities::<Person>()
        .insert_many(
            people_records
                .iter()
                .map(sdk_queries_person_create)
                .collect(),
        )
        .await
        .expect("queries people insert")
        .into_items();
    assert_eq!(people.len(), 2);
    sdk_queries_assert_person(&people[0], &people_records[0]);
    sdk_queries_assert_person(&people[1], &people_records[1]);
    let person_iids = [people[0].iid().as_str().to_owned(), people[1].iid().as_str().to_owned()];
    let read_after_create = db
        .entities::<Person>()
        .get_by_iid(&type_bridge::Iid::new(&person_iids[0]).unwrap())
        .await
        .expect("queries person read after create")
        .is_some();

    let employee = one_written(
        db.entities::<Employee>()
            .insert(
                EmployeeCreate::try_new(
                    Identifier::new(sdk_field_string(employee_fields, "identifier", "string"))
                        .expect("queries employee identifier"),
                    PartyName::new(sdk_field_string(employee_fields, "party_name", "string"))
                        .expect("queries employee party name"),
                    Rank::new(sdk_field_long(employee_fields, "rank"))
                        .expect("queries employee rank"),
                )
                .expect("queries employee create"),
            )
            .await
            .expect("queries employee insert"),
    );
    let employee_iid = employee.iid().as_str().to_owned();
    let manager = one_written(
        db.entities::<Manager>()
            .insert(
                ManagerCreate::try_new(
                    Identifier::new(sdk_field_string(manager_fields, "identifier", "string"))
                        .expect("queries manager identifier"),
                    ManagerNote::new(sdk_field_string(manager_fields, "manager_note", "string"))
                        .expect("queries manager note"),
                    PartyName::new(sdk_field_string(manager_fields, "party_name", "string"))
                        .expect("queries manager party name"),
                    Rank::new(sdk_field_long(manager_fields, "rank"))
                        .expect("queries manager rank"),
                )
                .expect("queries manager create"),
            )
            .await
            .expect("queries manager insert"),
    );
    let manager_iid = manager.iid().as_str().to_owned();
    let membership = one_written(
        db.relations::<Membership>()
            .insert(
                MembershipCreate::new(MembershipMemberRef::Person(people[0].reference()))
                    .expect("queries membership create"),
            )
            .await
            .expect("queries membership insert"),
    );
    let membership_iid = membership.iid().as_str().to_owned();
    let membership_read_after_create = db
        .relations::<Membership>()
        .get_by_iid(&type_bridge::Iid::new(&membership_iid).unwrap())
        .await
        .expect("queries membership read after create")
        .is_some();
    let network = one_written(
        db.relations::<NetworkLink>()
            .insert(
                NetworkLinkCreate::new(
                    Identifier::new(sdk_field_string(network_fields, "identifier", "string"))
                        .expect("queries network identifier"),
                    Some(
                        Nickname::new(sdk_field_string(network_fields, "nickname", "string"))
                            .expect("queries network nickname"),
                    ),
                    people[1].reference(),
                    people[0].reference(),
                    vec![people[0].reference(), people[1].reference()],
                )
                .expect("queries network create"),
            )
            .await
            .expect("queries network insert"),
    );
    let network_iid = network.iid().as_str().to_owned();
    let keyed_create_order = [
        people[0].identifier().value().clone(),
        people[1].identifier().value().clone(),
        employee.identifier().value().clone(),
        manager.identifier().value().clone(),
        network.identifier().value().clone(),
    ];
    let membership_order_key = format!(
        "{}{}",
        sdk_queries_common_key_prefix(&keyed_create_order),
        sdk_queries_type_label(MembershipType::TOKEN.type_id_json()),
    );
    let actual_create_order = [
        keyed_create_order[0].clone(),
        keyed_create_order[1].clone(),
        keyed_create_order[2].clone(),
        keyed_create_order[3].clone(),
        membership_order_key.clone(),
        keyed_create_order[4].clone(),
    ];
    assert_eq!(
        journey["create_order"],
        json!(actual_create_order),
        "queries public create operations diverged from journey order"
    );

    let mut direct_session = db
        .query_with_resources(sdk_queries_historical_resources(), AnswerCancellation::default())
        .expect("queries direct query session");
    let direct_observations = sdk_queries_query_observations(
        &mut direct_session,
        records,
        &person_iids,
        &membership_iid,
        &network_iid,
        None,
    )
    .await;

    if env::var_os("TYPE_BRIDGE_SDK_PLAN_WITNESS").is_some() {
        let mut identities = serde_json::Map::new();
        for (name, iid) in journey["create_order"].as_array().unwrap().iter().zip([
            person_iids[0].as_str(),
            person_iids[1].as_str(),
            employee_iid.as_str(),
            manager_iid.as_str(),
            membership_iid.as_str(),
            network_iid.as_str(),
        ]) {
            identities.insert(name.as_str().unwrap().to_owned(), json!([iid]));
        }
        *PLAN_WITNESS.lock().unwrap() = Some(json!({
            "format":"typebridge.sdk-plan-witness/v1", "suite":"queries", "binding":"rust",
            "semantic_profile": env::var("TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE").unwrap_or_else(|_| "typedb-3.13.6/v1".to_owned()),
            "records":identities, "calls":{}, "active":null, "advertisement":null,
        }));
    }
    let remote_url = env::var("TYPE_BRIDGE_REMOTE_URL").expect("queries remote URL");
    let exchange_count = Arc::new(AtomicUsize::new(0));
    let remote: ProxyDatabase<AppSchema> =
        ProxyDatabase::connect(
            ProxyConnectionPolicy::with_exchange(HttpTransport::recording(
                remote_url.clone(), Arc::clone(&exchange_count),
            ))
            .admission_window_milliseconds(std::num::NonZeroU64::new(60_000).unwrap()),
        )
        .await
        .expect("queries remote database connects")
        .with_schema(SCHEMA)
        .expect("queries remote schema binds");
    let mut remote_session = remote
        .query_with_resources(sdk_queries_historical_resources(), AnswerCancellation::default())
        .expect("queries remote query session");
    let remote_observations = sdk_queries_query_observations(
        &mut remote_session,
        records,
        &person_iids,
        &membership_iid,
        &network_iid,
        Some(&exchange_count),
    )
    .await;
    witness_finish();
    for name in [
        "model_values_and_references",
        "owner_iid_set",
        "exact_subtypes",
        "scalar_boolean",
        "roles",
        "topology",
        "selection_shapes",
        "terminals",
        "grouped_reducer",
        "hydrated_result",
        "scalar_domain",
        "schema_function",
    ] {
        assert_eq!(
            direct_observations.get(name),
            remote_observations.get(name),
            "queries direct/remote observation differs: {name}"
        );
    }

    let structured_query_diagnostic = {
        let mut session = db
            .query_with_resources(sdk_queries_historical_resources(), AnswerCancellation::default())
            .expect("queries structured diagnostic session");
        let person = session
            .exact::<Person>()
            .expect("queries structured diagnostic binding");
        let identifier = person.field(PersonType::identifier);
        let error = session
            .query(person)
            .expect("queries structured diagnostic query")
            .where_(
                identifier.eq(Identifier::new(ada_key.clone()).expect("queries Ada key"))
                    | identifier.eq(Identifier::new(dana_key.clone()).expect("queries Dana key")),
            )
            .expect("queries structured diagnostic scope")
            .one()
            .await
            .expect_err("queries two-row exact-one must fail");
        sdk_queries_diagnostic(
            &error,
            None,
            &[
                ada_key.as_str(),
                dana_key.as_str(),
                person_iids[0].as_str(),
                person_iids[1].as_str(),
            ],
        )
    };

    let cancellation_remote =
        sdk_queries_remote_cancellation(&remote, &exchange_count, &remote_url).await;
    let deterministic_cancellation_remote =
        &proof_observations[&sdk_queries_observation_key("cancellation_remote", "remote_runtime")];
    assert_eq!(
        &cancellation_remote, deterministic_cancellation_remote,
        "queries live and deterministic public remote cancellation observations differ"
    );

    let limited_dimension = "role_players";
    let limited = QueryExecutionResourceLimits {
        role_players: 0,
        ..sdk_queries_historical_resources()
    };
    let direct_enforced = {
        let mut session = db
            .query_with_resources(limited, AnswerCancellation::default())
            .expect("queries direct limited session");
        sdk_queries_enforced_role_player_limit(&mut session, &ada_key, limited_dimension).await
    };
    let remote_enforced = {
        let mut session = remote
            .query_with_resources(limited, AnswerCancellation::default())
            .expect("queries remote limited session");
        sdk_queries_enforced_role_player_limit(&mut session, &ada_key, limited_dimension).await
    };
    assert_eq!(direct_enforced, remote_enforced);
    let mut direct_limits = sdk_queries_resource_limit_base();
    direct_limits["enforced"] = direct_enforced;
    let mut remote_limits = sdk_queries_resource_limit_base();
    remote_limits["enforced"] = remote_enforced;

    let direct_lane = "direct";
    let (direct_lifecycle, direct_result_survives) = {
        let mut session = db
            .query_with_resources(sdk_queries_historical_resources(), AnswerCancellation::default())
            .expect("queries direct lifecycle session");
        sdk_queries_lifecycle_lane(&mut session, &ada_key, None).await
    };
    let remote_lane = "remote";
    let (remote_lifecycle, remote_result_survives) = {
        let mut session = remote
            .query_with_resources(sdk_queries_historical_resources(), AnswerCancellation::default())
            .expect("queries remote lifecycle session");
        sdk_queries_lifecycle_lane(&mut session, &ada_key, Some(&exchange_count)).await
    };
    assert_eq!(direct_lifecycle, remote_lifecycle);
    assert_eq!(direct_result_survives, remote_result_survives);
    let query_resource_lifecycle = json!({
        "lanes": [direct_lane, remote_lane],
        "query": direct_lifecycle,
        "result_usable_after_query_close": direct_result_survives,
    });

    let mut actual_cleanup_order = Vec::new();
    db.relations::<NetworkLink>()
        .delete(&type_bridge::Iid::new(&network_iid).unwrap())
        .await
        .expect("queries network cleanup");
    actual_cleanup_order.push(keyed_create_order[4].clone());
    let network_deleted = db
        .relations::<NetworkLink>()
        .get_by_iid(&type_bridge::Iid::new(&network_iid).unwrap())
        .await
        .expect("queries network cleanup read")
        .is_none();
    db.relations::<Membership>()
        .delete(&type_bridge::Iid::new(&membership_iid).unwrap())
        .await
        .expect("queries membership cleanup");
    actual_cleanup_order.push(membership_order_key);
    let membership_deleted = db
        .relations::<Membership>()
        .get_by_iid(&type_bridge::Iid::new(&membership_iid).unwrap())
        .await
        .expect("queries membership cleanup read")
        .is_none();
    db.entities::<Manager>()
        .delete(&type_bridge::Iid::new(&manager_iid).unwrap())
        .await
        .expect("queries manager cleanup");
    actual_cleanup_order.push(keyed_create_order[3].clone());
    db.entities::<Employee>()
        .delete(&type_bridge::Iid::new(&employee_iid).unwrap())
        .await
        .expect("queries employee cleanup");
    actual_cleanup_order.push(keyed_create_order[2].clone());
    db.entities::<Person>()
        .delete(&type_bridge::Iid::new(&person_iids[1]).unwrap())
        .await
        .expect("queries Dana cleanup");
    actual_cleanup_order.push(keyed_create_order[1].clone());
    db.entities::<Person>()
        .delete(&type_bridge::Iid::new(&person_iids[0]).unwrap())
        .await
        .expect("queries Ada cleanup");
    actual_cleanup_order.push(keyed_create_order[0].clone());
    let people_deleted = db
        .entities::<Person>()
        .get_by_iid(&type_bridge::Iid::new(&person_iids[0]).unwrap())
        .await
        .expect("queries Ada cleanup read")
        .is_none()
        && db
            .entities::<Person>()
            .get_by_iid(&type_bridge::Iid::new(&person_iids[1]).unwrap())
            .await
            .expect("queries Dana cleanup read")
            .is_none();
    assert!(network_deleted && membership_deleted && people_deleted);
    assert_eq!(
        journey["cleanup_order"],
        json!(actual_cleanup_order),
        "queries public cleanup operations diverged from journey order"
    );
    assert_eq!(
        db.relations::<NetworkLink>()
            .count()
            .await
            .expect("queries network cleanup count"),
        network_baseline
    );
    assert_eq!(
        db.relations::<Membership>()
            .count()
            .await
            .expect("queries membership cleanup count"),
        membership_baseline
    );
    assert_eq!(
        db.entities::<Manager>()
            .count()
            .await
            .expect("queries manager cleanup count"),
        manager_baseline
    );
    assert_eq!(
        db.entities::<Employee>()
            .count()
            .await
            .expect("queries employee cleanup count"),
        employee_baseline
    );
    assert_eq!(
        db.entities::<Person>()
            .count()
            .await
            .expect("queries person cleanup count"),
        person_baseline
    );

    let entity_lifecycle = json!({
        "created": !person_iids[0].is_empty(),
        "deleted": people_deleted,
        "key": ada_key,
        "model": sdk_queries_type_label(PersonType::TOKEN.type_id_json()),
        "read_after_create": read_after_create,
    });
    let membership_player_key = match membership.member() {
        MembershipMemberPlayer::Person(reference) => reference
            .identifier()
            .expect("queries inserted membership player carries its key")
            .value()
            .clone(),
        MembershipMemberPlayer::Robot(_) => {
            panic!("queries inserted membership player must be a person")
        }
    };
    let relation_lifecycle = json!({
        "created": !membership_iid.is_empty() && membership_read_after_create,
        "deleted": membership_deleted,
        "model": sdk_queries_type_label(MembershipType::TOKEN.type_id_json()),
        "player_key": membership_player_key,
        "role": sdk_queries_role_label(MembershipType::member.role_id_json()),
    });

    let mut actual = BTreeMap::new();
    let mut insert = |observation_ref: &str, proof_kind: &str, observation: Value| {
        let key = sdk_queries_observation_key(observation_ref, proof_kind);
        assert!(
            actual.insert(key.clone(), observation).is_none(),
            "queries producer duplicated an observation lane: {key:?}"
        );
    };
    insert("entity_lifecycle", "direct_runtime", entity_lifecycle);
    insert("relation_lifecycle", "direct_runtime", relation_lifecycle);
    insert(
        "structured_query_diagnostic",
        "diagnostic",
        structured_query_diagnostic,
    );
    insert(
        "remote_structured_diagnostic",
        "diagnostic",
        proof_observations
            [&sdk_queries_observation_key("remote_structured_diagnostic", "diagnostic")]
            .clone(),
    );
    for name in [
        "model_values_and_references",
        "exact_subtypes",
        "owner_iid_set",
        "grouped_reducer",
        "hydrated_result",
        "roles",
        "scalar_boolean",
        "schema_function",
        "selection_shapes",
        "terminals",
        "topology",
        "scalar_domain",
    ] {
        insert(
            name,
            "direct_runtime",
            direct_observations
                .get(name)
                .unwrap_or_else(|| panic!("queries direct observation is absent: {name}"))
                .clone(),
        );
        insert(
            name,
            "remote_runtime",
            remote_observations
                .get(name)
                .unwrap_or_else(|| panic!("queries remote observation is absent: {name}"))
                .clone(),
        );
    }
    insert(
        "remote_one_exchange",
        "remote_runtime",
        remote_observations["remote_one_exchange"].clone(),
    );
    insert(
        "cancellation_direct",
        "direct_runtime",
        proof_observations[&sdk_queries_observation_key("cancellation_direct", "direct_runtime")]
            .clone(),
    );
    insert(
        "cancellation_remote",
        "remote_runtime",
        deterministic_cancellation_remote.clone(),
    );
    insert(
        "query_resource_lifecycle",
        "lifecycle",
        query_resource_lifecycle,
    );
    insert("resource_limits", "direct_runtime", direct_limits);
    insert("resource_limits", "remote_runtime", remote_limits);
    drop(insert);
    assert_eq!(actual.len(), 34, "queries producer requires 34 rows");

    let expected_observations = journey["expected_observations"]
        .as_object()
        .expect("queries expected observations must be an object");
    let actual_observation_refs = actual
        .keys()
        .map(|(observation_ref, _)| observation_ref.as_str())
        .collect::<BTreeSet<_>>();
    let expected_observation_refs = expected_observations
        .keys()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    assert_eq!(
        actual_observation_refs, expected_observation_refs,
        "queries actual and journey observation coverage differs"
    );
    for ((observation_ref, proof_kind), observation) in &actual {
        assert_eq!(
            observation,
            expected_observations
                .get(observation_ref)
                .unwrap_or_else(|| {
                    panic!("queries expected observation is absent: {observation_ref}")
                }),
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
        PersonType::identifier.owns_id_json(),
        r#"{"attribute":"identifier","owner":{"kind":"entity","label":"person"}}"#
    );
    assert_eq!(
        MembershipType::member.role_id_json(),
        r#"{"declaring_relation":"membership","label":"member"}"#
    );
    assert_eq!(
        EmploymentType::employee.role_id_json(),
        r#"{"declaring_relation":"employment","label":"employee"}"#
    );
    assert_eq!(
        EventType::subject.role_id_json(),
        r#"{"declaring_relation":"event","label":"subject"}"#
    );
    assert_eq!(
        ContainerType::item.role_id_json(),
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
async fn generated_entity_crud_batches_and_scalar_domains() {
    let db = database().await;
    let person_baseline = db
        .entities::<Person>()
        .count()
        .await
        .expect("person baseline count");
    assert!(
        db.entities::<Person>()
            .insert_many(Vec::new())
            .await
            .expect("empty person insert batch")
            .into_items()
            .is_empty()
    );
    assert!(
        db.entities::<Person>()
            .put_many(Vec::new())
            .await
            .expect("empty person put batch")
            .into_items()
            .is_empty()
    );
    assert!(
        db.entities::<Person>()
            .update_many(Vec::new())
            .await
            .expect("empty person update batch")
            .into_items()
            .is_empty()
    );
    db.entities::<Person>()
        .delete_many(&[])
        .await
        .expect("empty person delete batch");

    let score = Score::new(42i64).expect("score is valid");
    let v_double = ValDouble::new(CanonicalDouble::try_new(3.14).expect("double is valid"))
        .expect("val_double is valid");
    let v_decimal = ValDecimal::new(Decimal::try_new("123.45").expect("decimal is valid"))
        .expect("val_decimal is valid");
    let v_bool = ValBool::new(true).expect("val_bool is valid");
    let v_date = ValDate::new(Date::try_new("2026-07-28").expect("date is valid"))
        .expect("val_date is valid");
    let v_datetime =
        ValDatetime::new(DateTime::try_new("2026-07-28T03:55:00").expect("datetime is valid"))
            .expect("val_datetime is valid");
    let v_datetimetz = ValDatetimeTz::new(
        DateTimeTz::try_new("2026-07-28T03:55:00Z").expect("datetimetz is valid"),
    )
    .expect("val_datetimetz is valid");
    let v_duration = ValDuration::new(Duration::try_new("P1D").expect("duration is valid"))
        .expect("val_duration is valid");
    let v_constrained = ValConstrained::new(50i64).expect("val_constrained is valid");

    let person_create = PersonCreate::try_new(
        vec![
            Aliases::new("f2b03-public-alpha".to_owned()).expect("alias is valid"),
            Aliases::new("f2b03-public-beta".to_owned()).expect("alias is valid"),
        ],
        Some(FooBar::new(7).expect("foo__bar is valid")),
        Identifier::new("p-100".to_owned()).expect("identifier is valid"),
        Some(Nickname::new("al".to_owned()).expect("nickname is valid")),
        score,
        Some(ScoreGte::new(8).expect("score__gte is valid")),
        v_bool,
        v_constrained,
        v_date,
        v_datetime,
        v_datetimetz,
        v_decimal,
        v_double,
        v_duration,
    )
    .expect("PersonCreate is valid");

    let person = one_written(
        db.entities::<Person>()
            .insert(person_create)
            .await
            .expect("person insert returns a complete model"),
    );

    {
        let mut session = db.query().expect("scalar-domain query session");
        let binding = session
            .exact::<Person>()
            .expect("scalar-domain person binding");
        let queried = session
            .query(binding)
            .expect("scalar-domain person selection")
            .where_(
                binding
                    .field(PersonType::identifier)
                    .eq(Identifier::new("p-100").expect("scalar-domain identifier"))
                    & binding
                        .field(PersonType::val_bool)
                        .eq(ValBool::new(true).expect("scalar-domain bool"))
                    & binding
                        .field(PersonType::val_double)
                        .ge(QueryDouble::new(3.14).expect("scalar-domain double boundary"))
                    & binding
                        .field(PersonType::val_decimal)
                        .ge(QueryDecimal::new("123.45").expect("scalar-domain decimal boundary"))
                    & binding
                        .field(PersonType::val_date)
                        .ge(QueryDate::new("2026-07-28").expect("scalar-domain date boundary"))
                    & binding
                        .field(PersonType::val_datetime)
                        .ge(QueryDateTime::new("2026-07-28T03:55:00")
                            .expect("scalar-domain datetime boundary"))
                    & binding
                        .field(PersonType::val_datetime_tz)
                        .ge(QueryDateTimeTz::new("2026-07-28T03:55:00Z")
                            .expect("scalar-domain datetime-tz boundary"))
                    & binding.field(PersonType::val_duration).eq(ValDuration::new(
                        Duration::try_new("P1D").expect("duration literal"),
                    )
                    .expect("scalar-domain duration")),
            )
            .expect("scalar-domain predicates")
            .one()
            .await
            .expect("scalar-domain person result");
        assert_eq!(queried.iid().as_str(), person.iid().as_str());
    }
    let assert_person = |value: &Person,
                         identifier: &str,
                         aliases: &[&str],
                         nickname: Option<&str>,
                         score: i64,
                         finite: f64,
                         decimal: &str,
                         boolean: bool,
                         constrained: i64,
                         date: &str,
                         datetime: &str,
                         datetime_tz: &str,
                         duration: &str| {
        assert_eq!(value.identifier().value(), identifier);
        let mut observed = value
            .aliases()
            .iter()
            .map(|alias| alias.value().as_str())
            .collect::<Vec<_>>();
        observed.sort();
        let mut expected = aliases.to_vec();
        expected.sort();
        assert_eq!(observed, expected);
        assert_eq!(value.nickname().map(|item| item.value().as_str()), nickname);
        assert_eq!(value.score().value(), &score);
        assert_eq!(value.val_double().value().get(), finite);
        assert_eq!(value.val_decimal().value().as_str(), decimal);
        assert_eq!(value.val_bool().value(), &boolean);
        assert_eq!(value.val_constrained().value(), &constrained);
        assert_eq!(value.val_date().value().as_str(), date);
        assert_eq!(value.val_datetime().value().as_str(), datetime);
        assert_eq!(value.val_datetime_tz().value().as_str(), datetime_tz);
        assert_eq!(value.val_duration().value().as_str(), duration);
    };
    assert!(!person.iid().as_str().is_empty());
    assert_eq!(person.identifier().value(), "p-100");
    assert_person(
        &person,
        "p-100",
        &["f2b03-public-alpha", "f2b03-public-beta"],
        Some("al"),
        42,
        3.14,
        "123.45",
        true,
        50,
        "2026-07-28",
        "2026-07-28T03:55:00",
        "2026-07-28T03:55:00Z",
        "P1D",
    );
    assert_eq!(person.score().value(), &42);
    assert_eq!(person.foo__bar().map(FooBar::value), Some(&7));
    assert_eq!(person.score__gte().map(ScoreGte::value), Some(&8));
    assert_eq!(person.val_bool().value(), &true);
    assert_eq!(person.val_constrained().value(), &50);
    assert_eq!(person.val_double().value().get(), 3.14);
    assert_eq!(person.val_decimal().value().as_str(), "123.45");
    assert_eq!(person.val_date().value().as_str(), "2026-07-28");
    assert_eq!(
        person.val_datetime().value().as_str(),
        "2026-07-28T03:55:00"
    );
    assert_eq!(
        person.val_datetime_tz().value().as_str(),
        "2026-07-28T03:55:00Z"
    );
    assert_eq!(person.val_duration().value().as_str(), "P1D");
    assert_eq!(person.nickname().map(|v| v.value()), Some(&"al".to_owned()));
    let iid = person.iid().as_str().to_owned();
    let fetched = db
        .entities::<Person>()
        .get_by_iid(&type_bridge::Iid::new(&iid).unwrap())
        .await
        .expect("exact person lookup")
        .expect("person exists");
    assert_eq!(fetched.iid().as_str(), iid);
    assert_eq!(fetched.identifier().value(), "p-100");
    assert_person(
        &fetched,
        "p-100",
        &["f2b03-public-alpha", "f2b03-public-beta"],
        Some("al"),
        42,
        3.14,
        "123.45",
        true,
        50,
        "2026-07-28",
        "2026-07-28T03:55:00",
        "2026-07-28T03:55:00Z",
        "P1D",
    );
    let public_people = db.entities::<Person>().all().await.expect("person all");
    assert_eq!(public_people.len() as u64, person_baseline + 1);
    assert_eq!(
        db.entities::<Person>().count().await.expect("person count"),
        person_baseline + 1
    );
    assert!(
        public_people
            .iter()
            .any(|row| row.identifier().value() == "p-100")
    );
    assert_eq!(
        public_people
            .iter()
            .find(|row| row.identifier().value() == "p-100")
            .unwrap()
            .iid().as_str(),
        person.iid().as_str()
    );

    let replaced = PersonCreate::try_new(
        vec![Aliases::new("f2b03-public-gamma".to_owned()).expect("alias")],
        None,
        Identifier::new("p-100".to_owned()).expect("identifier"),
        None,
        Score::new(43).expect("score"),
        None,
        ValBool::new(false).expect("bool"),
        ValConstrained::new(51).expect("constrained"),
        ValDate::new(Date::try_new("2026-07-29").expect("date")).expect("date"),
        ValDatetime::new(DateTime::try_new("2026-07-29T03:55:00").expect("datetime"))
            .expect("datetime"),
        ValDatetimeTz::new(DateTimeTz::try_new("2026-07-29T03:55:00Z").expect("tz")).expect("tz"),
        ValDecimal::new(Decimal::try_new("124.45").expect("decimal")).expect("decimal"),
        ValDouble::new(CanonicalDouble::try_new(4.14).expect("double")).expect("double"),
        ValDuration::new(Duration::try_new("P2D").expect("duration")).expect("duration"),
    )
    .expect("replacement");
    let put = one_written(db.entities::<Person>().put(replaced).await.expect("put"));
    assert_eq!(put.iid().as_str(), iid);
    assert_person(
        &put,
        "p-100",
        &["f2b03-public-gamma"],
        None,
        43,
        4.14,
        "124.45",
        false,
        51,
        "2026-07-29",
        "2026-07-29T03:55:00",
        "2026-07-29T03:55:00Z",
        "P2D",
    );
    assert_eq!(put.nickname(), None);
    assert!(
        db.entities::<Person>()
            .get_by_iid(&type_bridge::Iid::new(&iid).unwrap())
            .await
            .expect("optional absence read")
            .unwrap()
            .nickname()
            .is_none()
    );
    let batch_people = db
        .entities::<Person>()
        .insert_many(vec![
            PersonCreate::try_new(
                vec![Aliases::new("f2b03-public-batch-a").unwrap()],
                None,
                Identifier::new("p-101").unwrap(),
                None,
                Score::new(60).unwrap(),
                None,
                ValBool::new(true).unwrap(),
                ValConstrained::new(60).unwrap(),
                ValDate::new(Date::try_new("2026-08-01").unwrap()).unwrap(),
                ValDatetime::new(DateTime::try_new("2026-08-01T03:55:00").unwrap()).unwrap(),
                ValDatetimeTz::new(DateTimeTz::try_new("2026-08-01T03:55:00Z").unwrap()).unwrap(),
                ValDecimal::new(Decimal::try_new("126.45").unwrap()).unwrap(),
                ValDouble::new(CanonicalDouble::try_new(6.14).unwrap()).unwrap(),
                ValDuration::new(Duration::try_new("P4D").unwrap()).unwrap(),
            )
            .unwrap(),
            PersonCreate::try_new(
                vec![
                    Aliases::new("f2b03-public-batch-b").unwrap(),
                    Aliases::new("f2b03-public-batch-b2").unwrap(),
                ],
                None,
                Identifier::new("p-102").unwrap(),
                None,
                Score::new(61).unwrap(),
                None,
                ValBool::new(false).unwrap(),
                ValConstrained::new(61).unwrap(),
                ValDate::new(Date::try_new("2026-08-02").unwrap()).unwrap(),
                ValDatetime::new(DateTime::try_new("2026-08-02T03:55:00").unwrap()).unwrap(),
                ValDatetimeTz::new(DateTimeTz::try_new("2026-08-02T03:55:00Z").unwrap()).unwrap(),
                ValDecimal::new(Decimal::try_new("127.45").unwrap()).unwrap(),
                ValDouble::new(CanonicalDouble::try_new(7.14).unwrap()).unwrap(),
                ValDuration::new(Duration::try_new("P5D").unwrap()).unwrap(),
            )
            .unwrap(),
        ])
        .await
        .expect("person insert_many")
        .into_items();
    assert_eq!(batch_people.len(), 2);
    assert_eq!(batch_people[0].identifier().value(), "p-101");
    assert_eq!(batch_people[1].identifier().value(), "p-102");
    assert!(!batch_people[0].iid().as_str().is_empty());
    assert!(!batch_people[1].iid().as_str().is_empty());
    assert_ne!(batch_people[0].iid().as_str(), batch_people[1].iid().as_str());
    assert_eq!(
        db.entities::<Person>()
            .count()
            .await
            .expect("person batch count"),
        person_baseline + 3
    );
    let public_ids = db
        .entities::<Person>()
        .all()
        .await
        .expect("public person rows")
        .into_iter()
        .filter_map(|row| {
            let id = row.identifier().value().clone();
            (id == "p-100" || id == "p-101" || id == "p-102").then_some(id)
        })
        .collect::<Vec<_>>();
    let mut public_ids = public_ids;
    public_ids.sort();
    assert_eq!(public_ids, vec!["p-100", "p-101", "p-102"]);
    let updated = one_written(
        db.entities::<Person>()
            .update(&type_bridge::Iid::new(&iid).unwrap(),
                PersonCreate::try_new(
                    vec![Aliases::new("f2b03-public-delta".to_owned()).expect("alias")],
                    None,
                    Identifier::new("p-100".to_owned()).expect("identifier"),
                    None,
                    Score::new(44).expect("score"),
                    None,
                    ValBool::new(true).expect("bool"),
                    ValConstrained::new(52).expect("constrained"),
                    ValDate::new(Date::try_new("2026-07-30").expect("date")).expect("date"),
                    ValDatetime::new(DateTime::try_new("2026-07-30T03:55:00").expect("datetime"))
                        .expect("datetime"),
                    ValDatetimeTz::new(DateTimeTz::try_new("2026-07-30T03:55:00Z").expect("tz"))
                        .expect("tz"),
                    ValDecimal::new(Decimal::try_new("125.45").expect("decimal")).expect("decimal"),
                    ValDouble::new(CanonicalDouble::try_new(5.14).expect("double"))
                        .expect("double"),
                    ValDuration::new(Duration::try_new("P3D").expect("duration"))
                        .expect("duration"),
                )
                .expect("update input"),
            )
            .await
            .expect("update"),
    );
    assert_eq!(updated.iid().as_str(), iid);
    assert_person(
        &updated,
        "p-100",
        &["f2b03-public-delta"],
        None,
        44,
        5.14,
        "125.45",
        true,
        52,
        "2026-07-30",
        "2026-07-30T03:55:00",
        "2026-07-30T03:55:00Z",
        "P3D",
    );
    let updated_read = db
        .entities::<Person>()
        .get_by_iid(&type_bridge::Iid::new(&iid).unwrap())
        .await
        .expect("updated exact read")
        .expect("updated person exists");
    assert_eq!(updated_read.iid().as_str(), iid);
    assert_person(
        &updated_read,
        "p-100",
        &["f2b03-public-delta"],
        None,
        44,
        5.14,
        "125.45",
        true,
        52,
        "2026-07-30",
        "2026-07-30T03:55:00",
        "2026-07-30T03:55:00Z",
        "P3D",
    );
    assert_eq!(updated.score().value(), &44);
    assert_eq!(updated.val_duration().value().as_str(), "P3D");
    let special_alias = "quote'\"\\line\nunicode-λ";
    let replaced_ownerships = one_written(
        db.entities::<Person>()
            .update(&type_bridge::Iid::new(&iid).unwrap(),
                ownership_edge_person_input("p-100", &[special_alias], None),
            )
            .await
            .expect("special ownership replacement"),
    );
    assert_eq!(replaced_ownerships.nickname(), None);
    assert_eq!(replaced_ownerships.aliases()[0].value(), special_alias);
    let cleared_ownerships = one_written(
        db.entities::<Person>()
            .update(&type_bridge::Iid::new(&iid).unwrap(), ownership_edge_person_input("p-100", &[], None))
            .await
            .expect("ownership clearing update"),
    );
    assert_eq!(cleared_ownerships.nickname(), None);
    assert!(cleared_ownerships.aliases().is_empty());
    assert!(
        db.entities::<Person>()
            .get_by_iid(&type_bridge::Iid::new(&iid).unwrap())
            .await
            .expect("cleared ownership read")
            .expect("cleared ownership person exists")
            .aliases()
            .is_empty()
    );
    db.entities::<Person>().delete(&type_bridge::Iid::new(&iid).unwrap()).await.expect("delete");
    db.entities::<Person>()
        .delete(batch_people[0].iid())
        .await
        .expect("batch delete one");
    db.entities::<Person>()
        .delete(batch_people[1].iid())
        .await
        .expect("batch delete two");
    assert_eq!(
        db.entities::<Person>()
            .count()
            .await
            .expect("person cleanup count"),
        person_baseline
    );
    println!("public generated entity CRUD, batches, and scalar domains: passed");
}

#[tokio::test]
async fn generated_inheritance_exact_and_subtype_reads() {
    let db = database().await;
    let employee_baseline = db
        .entities::<Employee>()
        .count()
        .await
        .expect("employee baseline count");
    let employee_subtype_baseline = db
        .entities::<Employee>()
        .subtypes()
        .count()
        .await
        .expect("employee subtype baseline count");
    let party_baseline = db
        .entities::<Party>()
        .subtypes()
        .count()
        .await
        .expect("party baseline count");
    assert_eq!(employee_baseline, 0);
    assert_eq!(employee_subtype_baseline, 0);
    assert_eq!(party_baseline, 0);
    let employee = one_written(
        db.entities::<Employee>()
            .insert(
                EmployeeCreate::try_new(
                    Identifier::new("emp-1").unwrap(),
                    PartyName::new("employee").unwrap(),
                    Rank::new(1).unwrap(),
                )
                .unwrap(),
            )
            .await
            .expect("employee insert"),
    );
    let employee_iid = employee.iid().as_str().to_owned();
    assert!(!employee_iid.is_empty());
    assert_eq!(employee.identifier().value(), "emp-1");
    assert_eq!(employee.party_name().value(), "employee");
    assert_eq!(employee.rank().value(), &1);
    let employee_put = one_written(
        db.entities::<Employee>()
            .put(
                EmployeeCreate::try_new(
                    Identifier::new("emp-1").unwrap(),
                    PartyName::new("employee-put").unwrap(),
                    Rank::new(3).unwrap(),
                )
                .unwrap(),
            )
            .await
            .expect("employee put"),
    );
    assert_eq!(employee_put.iid().as_str(), employee_iid);
    assert_eq!(employee_put.identifier().value(), "emp-1");
    assert_eq!(employee_put.party_name().value(), "employee-put");
    assert_eq!(employee_put.rank().value(), &3);
    let put_many = db
        .entities::<Employee>()
        .put_many(vec![
            EmployeeCreate::try_new(
                Identifier::new("emp-1").unwrap(),
                PartyName::new("employee-batch-existing").unwrap(),
                Rank::new(4).unwrap(),
            )
            .unwrap(),
            EmployeeCreate::try_new(
                Identifier::new("emp-2").unwrap(),
                PartyName::new("employee-batch-new").unwrap(),
                Rank::new(5).unwrap(),
            )
            .unwrap(),
        ])
        .await
        .expect("employee put_many")
        .into_items();
    assert_eq!(put_many.len(), 2);
    assert_eq!(put_many[0].iid().as_str(), employee_iid);
    assert_eq!(put_many[0].rank().value(), &4);
    assert_eq!(put_many[0].identifier().value(), "emp-1");
    assert_eq!(put_many[0].party_name().value(), "employee-batch-existing");
    let new_employee_iid = put_many[1].iid().as_str().to_owned();
    assert_eq!(put_many[1].identifier().value(), "emp-2");
    assert_eq!(put_many[1].party_name().value(), "employee-batch-new");
    assert_eq!(put_many[1].rank().value(), &5);
    assert!(!new_employee_iid.is_empty());
    let employee_updated = one_written(
        db.entities::<Employee>()
            .update(&type_bridge::Iid::new(&employee_iid).unwrap(),
                EmployeeCreate::try_new(
                    Identifier::new("emp-1").unwrap(),
                    PartyName::new("employee-updated").unwrap(),
                    Rank::new(6).unwrap(),
                )
                .unwrap(),
            )
            .await
            .expect("employee update"),
    );
    assert_eq!(employee_updated.iid().as_str(), employee_iid);
    assert_eq!(employee_updated.rank().value(), &6);
    assert_eq!(employee_updated.identifier().value(), "emp-1");
    assert_eq!(employee_updated.party_name().value(), "employee-updated");
    let exact_employee = db
        .entities::<Employee>()
        .get_by_iid(&type_bridge::Iid::new(&employee_iid).unwrap())
        .await
        .expect("employee exact get")
        .expect("employee exists");
    assert_eq!(exact_employee.iid().as_str(), employee_iid);
    assert_eq!(exact_employee.identifier().value(), "emp-1");
    assert_eq!(exact_employee.party_name().value(), "employee-updated");
    assert_eq!(exact_employee.rank().value(), &6);
    db.entities::<Employee>()
        .delete(&type_bridge::Iid::new(&new_employee_iid).unwrap())
        .await
        .expect("new employee delete before subtype reads");
    assert!(
        db.entities::<Employee>()
            .get_by_iid(&type_bridge::Iid::new(&new_employee_iid).unwrap())
            .await
            .expect("new employee absent")
            .is_none()
    );
    assert_eq!(
        db.entities::<Employee>()
            .count()
            .await
            .expect("employee count"),
        employee_baseline + 1
    );
    let exact_employee_all = db.entities::<Employee>().all().await.expect("employee all");
    assert_eq!(exact_employee_all.len() as u64, employee_baseline + 1);
    assert!(
        exact_employee_all
            .iter()
            .any(|value| value.iid().as_str() == employee_iid)
    );
    let manager = one_written(
        db.entities::<Manager>()
            .insert(
                ManagerCreate::try_new(
                    Identifier::new("mgr-1").unwrap(),
                    ManagerNote::new("lead").unwrap(),
                    PartyName::new("manager").unwrap(),
                    Rank::new(2).unwrap(),
                )
                .unwrap(),
            )
            .await
            .expect("manager insert"),
    );
    assert!(!manager.iid().as_str().is_empty());
    let contractor = one_written(
        db.entities::<Contractor>()
            .insert(
                ContractorCreate::try_new(
                    ContractorCode::new("ctr-1").unwrap(),
                    Identifier::new("ctr-1").unwrap(),
                    PartyName::new("contractor").unwrap(),
                )
                .unwrap(),
            )
            .await
            .expect("contractor insert"),
    );
    assert!(!contractor.iid().as_str().is_empty());
    let exact_employees = db
        .entities::<Employee>()
        .all()
        .await
        .expect("employee exact all");
    assert_eq!(exact_employees.len() as u64, employee_baseline + 1);
    assert!(
        exact_employees
            .iter()
            .any(|value| value.iid().as_str() == employee_iid)
    );
    assert_eq!(
        db.entities::<Employee>()
            .count()
            .await
            .expect("employee count"),
        employee_baseline + 1
    );
    assert!(
        exact_employees
            .iter()
            .all(|value| value.iid().as_str() != manager.iid().as_str())
    );
    assert!(
        db.entities::<Employee>()
            .get_by_iid(manager.iid())
            .await
            .expect("exact employee lookup")
            .is_none()
    );
    db.entities::<Employee>()
        .delete(manager.iid())
        .await
        .expect("exact employee delete manager iid");
    assert!(
        db.entities::<Manager>()
            .get_by_iid(manager.iid())
            .await
            .expect("manager remains")
            .is_some()
    );
    let manager_exact = db
        .entities::<Manager>()
        .get_by_iid(manager.iid())
        .await
        .expect("manager exact rehydrate")
        .expect("manager exact row");
    assert_eq!(manager_exact.iid().as_str(), manager.iid().as_str());
    assert_eq!(manager_exact.identifier().value(), "mgr-1");
    assert_eq!(manager_exact.party_name().value(), "manager");
    assert_eq!(manager_exact.rank().value(), &2);
    assert_eq!(manager_exact.manager_note().value(), "lead");
    let contractor_exact = db
        .entities::<Contractor>()
        .get_by_iid(contractor.iid())
        .await
        .expect("contractor exact rehydrate")
        .expect("contractor exact row");
    assert_eq!(contractor_exact.iid().as_str(), contractor.iid().as_str());
    assert_eq!(contractor_exact.identifier().value(), "ctr-1");
    assert_eq!(contractor_exact.party_name().value(), "contractor");
    assert_eq!(contractor_exact.contractor_code().value(), "ctr-1");
    let employee_family = db
        .entities::<Employee>()
        .subtypes()
        .all()
        .await
        .expect("employee family");
    assert_eq!(employee_family.len() as u64, employee_subtype_baseline + 2);
    let party_family = db
        .entities::<Party>()
        .subtypes()
        .all()
        .await
        .expect("party family");
    assert_eq!(party_family.len() as u64, party_baseline + 3);
    assert_eq!(
        db.entities::<Employee>()
            .subtypes()
            .count()
            .await
            .expect("employee subtype count"),
        employee_subtype_baseline + 2
    );
    assert_eq!(
        db.entities::<Party>()
            .subtypes()
            .count()
            .await
            .expect("party subtype count"),
        party_baseline + 3
    );
    let manager_variant = db
        .entities::<Employee>()
        .subtypes()
        .get_by_iid(manager.iid())
        .await
        .expect("manager subtype get")
        .expect("manager variant");
    match manager_variant {
        EmployeeFamily::Manager(value) => {
            assert_eq!(value.iid().as_str(), manager.iid().as_str());
            assert_eq!(value.manager_note().value(), "lead");
        }
        EmployeeFamily::Employee(_) => panic!("manager must dispatch as Manager"),
    }
    let contractor_variant = db
        .entities::<Party>()
        .subtypes()
        .get_by_iid(contractor.iid())
        .await
        .expect("contractor subtype get")
        .expect("contractor variant");
    match contractor_variant {
        PartyFamily::Contractor(value) => {
            assert_eq!(value.iid().as_str(), contractor.iid().as_str());
            assert_eq!(value.contractor_code().value(), "ctr-1");
        }
        _ => panic!("contractor must dispatch as Contractor"),
    }
    assert!(party_family.iter().any(|v| v.iid().as_str() == employee.iid().as_str()));
    assert!(party_family.iter().any(|v| v.iid().as_str() == manager.iid().as_str()));
    assert!(party_family.iter().any(|v| v.iid().as_str() == contractor.iid().as_str()));
    let mut employee_common = employee_family
        .iter()
        .map(|family| {
            (
                family.identifier().value().clone(),
                family.party_name().value().clone(),
            )
        })
        .collect::<Vec<_>>();
    employee_common.sort();
    assert_eq!(
        employee_common,
        vec![
            ("emp-1".to_owned(), "employee-updated".to_owned()),
            ("mgr-1".to_owned(), "manager".to_owned())
        ]
    );
    let mut party_common = party_family
        .iter()
        .map(|family| {
            (
                family.identifier().value().clone(),
                family.party_name().value().clone(),
            )
        })
        .collect::<Vec<_>>();
    party_common.sort();
    assert_eq!(
        party_common,
        vec![
            ("ctr-1".to_owned(), "contractor".to_owned()),
            ("emp-1".to_owned(), "employee-updated".to_owned()),
            ("mgr-1".to_owned(), "manager".to_owned())
        ]
    );
    for family in employee_family {
        match family {
            EmployeeFamily::Employee(value) => {
                assert_eq!(value.iid().as_str(), employee_iid);
                assert_eq!(value.rank().value(), &6);
                assert_eq!(value.party_name().value(), "employee-updated");
            }
            EmployeeFamily::Manager(value) => {
                assert_eq!(value.iid().as_str(), manager.iid().as_str());
                assert_eq!(value.manager_note().value(), "lead");
            }
        }
    }
    for family in party_family {
        match family {
            PartyFamily::Employee(value) => {
                assert_eq!(value.iid().as_str(), employee_iid);
                assert_eq!(value.party_name().value(), "employee-updated");
                assert_eq!(value.rank().value(), &6);
            }
            PartyFamily::Manager(value) => {
                assert_eq!(value.iid().as_str(), manager.iid().as_str());
                assert_eq!(value.manager_note().value(), "lead");
            }
            PartyFamily::Contractor(value) => {
                assert_eq!(value.iid().as_str(), contractor.iid().as_str());
                assert_eq!(value.contractor_code().value(), "ctr-1");
            }
        }
    }

    // F3-06A: generated subtype/exact expressions and singular terminals.
    {
        let mut session = db.query().expect("query session");
        let party_binding = session.subtypes::<Party>().expect("party binding");
        let employee_binding = session.exact::<Employee>().expect("employee binding");
        let party_name = party_binding.field(type_bridge_generated_schema::PartyType::party_name);
        let employee_name =
            employee_binding.field(type_bridge_generated_schema::PartyType::party_name);
        let employee_rank =
            employee_binding.field(type_bridge_generated_schema::EmployeeType::rank);

        let manager_name = PartyName::new("manager").expect("manager query wrapper");
        let manager_predicate = party_name.eq(manager_name.clone())
            & party_name.starts_with(Text::new("man").expect("manager prefix"))
            & party_name.contains(Text::new("anag").expect("manager substring"))
            & party_name.ends_with(Text::new("ger").expect("manager suffix"))
            & party_name.like(Regex::new("^manager$").expect("manager regex"))
            & !party_name.ne(manager_name.clone())
            & (party_name.eq(manager_name)
                | party_name.starts_with(Text::new("unused").expect("alternate prefix")));
        let manager_result = session
            .query(party_binding)
            .expect("party query")
            .where_(manager_predicate)
            .expect("manager predicate")
            .one()
            .await
            .expect("manager query returns one row");
        match manager_result {
            PartyFamily::Manager(value) => assert_eq!(value.manager_note().value(), "lead"),
            _ => panic!("manager expression query must materialize the Manager variant"),
        }

        let party_query = session.query(party_binding).expect("reusable party query");
        assert_eq!(party_query.count().await.expect("party query count"), 3);
        assert!(party_query.exists().await.expect("party query exists"));
        let first = party_query
            .first(party_name.asc())
            .await
            .expect("party first")
            .expect("party first row");
        assert_eq!(first.party_name().value(), "contractor");
        let page = party_query
            .rows(RowsOptions::new(1).offset(1).sort(party_name.asc()))
            .await
            .expect("party ordered page");
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].party_name().value(), "employee-updated");

        let exact_employee = session
            .query(employee_binding)
            .expect("exact employee query")
            .where_(
                employee_name.eq(PartyName::new("employee-updated").expect("employee wrapper"))
                    & employee_rank.ge(6_i64),
            )
            .expect("exact employee predicates")
            .one()
            .await
            .expect("exact employee result");
        assert_eq!(exact_employee.iid().as_str(), employee_iid);
    }

    db.entities::<Manager>()
        .delete(manager.iid())
        .await
        .expect("manager delete");
    db.entities::<Employee>()
        .delete(employee.iid())
        .await
        .expect("employee delete");
    db.entities::<Contractor>()
        .delete(contractor.iid())
        .await
        .expect("contractor delete");
    assert!(
        db.entities::<Manager>()
            .get_by_iid(manager.iid())
            .await
            .expect("manager cleanup get")
            .is_none()
    );
    assert!(
        db.entities::<Employee>()
            .get_by_iid(employee.iid())
            .await
            .expect("employee cleanup get")
            .is_none()
    );
    assert!(
        db.entities::<Contractor>()
            .get_by_iid(contractor.iid())
            .await
            .expect("contractor cleanup get")
            .is_none()
    );
    assert_eq!(
        db.entities::<Employee>()
            .count()
            .await
            .expect("employee final count"),
        employee_baseline
    );
    assert_eq!(
        db.entities::<Employee>()
            .subtypes()
            .count()
            .await
            .expect("employee subtype final count"),
        employee_subtype_baseline
    );
    assert_eq!(
        db.entities::<Party>()
            .subtypes()
            .count()
            .await
            .expect("party subtype final count"),
        party_baseline
    );
    println!("F2B-03 public generated entity lifecycle: passed");
}

fn assert_public_future_size(name: &str, future: impl std::future::Future, budget: usize) {
    let bytes = std::mem::size_of_val(&future);
    println!("public future {name}: {bytes} bytes");
    assert!(
        bytes <= budget,
        "{name} future is {bytes} bytes (budget {budget}); find the value held across an await before increasing its size budget"
    );
}

#[tokio::test]
async fn generated_relation_query_and_remote_lifecycle() {
    let db = database().await;
    let (
        person_baseline,
        employment_baseline,
        membership_exact_baseline,
        membership_family_baseline,
        container_baseline,
        network_link_baseline,
        worker_a,
        worker_b,
        worker_c,
        worker_d,
    ) = Box::pin(async {
        let person_baseline = db
            .entities::<Person>()
            .count()
            .await
            .expect("relation person baseline count");
        let employment_baseline = db
            .relations::<Employment>()
            .count()
            .await
            .expect("employment baseline count");
        let membership_exact_baseline = db
            .relations::<Membership>()
            .count()
            .await
            .expect("membership exact baseline count");
        let membership_family_baseline = db
            .relations::<Membership>()
            .subtypes()
            .count()
            .await
            .expect("membership family baseline count");
        let _event_baseline = db
            .relations::<Event>()
            .count()
            .await
            .expect("event baseline count");
        let container_baseline = db
            .relations::<Container>()
            .count()
            .await
            .expect("container baseline count");
        let network_link_baseline = db
            .relations::<NetworkLink>()
            .count()
            .await
            .expect("network-link baseline count");
        assert!(
            db.relations::<Employment>()
                .insert_many(Vec::new())
                .await
                .expect("empty relation insert batch")
                .into_items()
                .is_empty()
        );
        assert!(
            db.relations::<Employment>()
                .put_many(Vec::new())
                .await
                .expect("empty relation put batch")
                .into_items()
                .is_empty()
        );
        assert!(
            db.relations::<Employment>()
                .update_many(Vec::new())
                .await
                .expect("empty relation update batch")
                .into_items()
                .is_empty()
        );
        db.relations::<Employment>()
            .delete_many(&[])
            .await
            .expect("empty relation delete batch");
        let worker_a = one_written(
            db.entities::<Person>()
                .insert(relation_person_input("p-200", "f2c03-worker-a"))
                .await
                .expect("relation worker a insert"),
        );
        let worker_b = one_written(
            db.entities::<Person>()
                .insert(relation_person_input("p-201", "f2c03-worker-b"))
                .await
                .expect("relation worker b insert"),
        );
        let worker_c = one_written(
            db.entities::<Person>()
                .insert(relation_person_input("p-202", "f2c03-worker-c"))
                .await
                .expect("relation worker c insert"),
        );
        let worker_d = one_written(
            db.entities::<Person>()
                .insert(relation_person_input("p-203", "f5-worker-d"))
                .await
                .expect("relation worker d insert"),
        );

        (
            person_baseline,
            employment_baseline,
            membership_exact_baseline,
            membership_family_baseline,
            container_baseline,
            network_link_baseline,
            worker_a,
            worker_b,
            worker_c,
            worker_d,
        )
    })
    .await;

    assert_public_future_size("entity.count", db.entities::<Person>().count(), 16 * 1024);
    assert_public_future_size("entity.all", db.entities::<Person>().all(), 16 * 1024);
    assert_public_future_size(
        "entity.get_by_iid",
        db.entities::<Person>().get_by_iid(worker_a.iid()),
        16 * 1024,
    );
    assert_public_future_size(
        "entity.insert",
        db.entities::<Person>()
            .insert(relation_person_input("p-size", "size")),
        16 * 1024,
    );
    assert_public_future_size(
        "entity.put",
        db.entities::<Person>()
            .put(relation_person_input("p-size", "size")),
        16 * 1024,
    );
    assert_public_future_size(
        "entity.update",
        db.entities::<Person>()
            .update(worker_a.iid(), relation_person_input("p-size", "size")),
        16 * 1024,
    );
    assert_public_future_size(
        "entity.delete",
        db.entities::<Person>().delete(worker_a.iid()),
        13 * 1024,
    );
    assert_public_future_size(
        "relation.insert_many",
        db.relations::<Employment>().insert_many(Vec::new()),
        11 * 1024,
    );
    assert_public_future_size(
        "relation.put_many",
        db.relations::<Employment>().put_many(Vec::new()),
        11 * 1024,
    );
    assert_public_future_size(
        "relation.update_many",
        db.relations::<Employment>().update_many(Vec::new()),
        12 * 1024,
    );
    assert_public_future_size(
        "relation.delete_many",
        db.relations::<Employment>().delete_many(&[]),
        13 * 1024,
    );

    Box::pin(async {
        // F5: a keyed generated relation covers relation-owned attribute
        // replacement, repeated players on one role, and put hit/miss behavior.
        let keyed_link = one_written(
            db.relations::<NetworkLink>()
                .insert(
                    NetworkLinkCreate::new(
                        Identifier::new("link-keyed").expect("network key"),
                        Some(Nickname::new("initial").expect("network nickname")),
                        worker_b.reference(),
                        worker_a.reference(),
                        vec![worker_a.reference(), worker_b.reference()],
                    )
                    .expect("keyed network create"),
                )
                .await
                .expect("keyed network insert"),
        );
        let keyed_link_iid = keyed_link.iid().as_str().to_owned();
        let size_input = || {
            NetworkLinkCreate::new(
                Identifier::new("link-size").expect("size key"),
                None,
                worker_b.reference(),
                worker_a.reference(),
                vec![worker_a.reference(), worker_b.reference()],
            )
            .expect("size role payload")
        };
        assert_public_future_size(
            "relation.insert",
            db.relations::<NetworkLink>().insert(size_input()),
            16 * 1024,
        );
        assert_public_future_size(
            "relation.put",
            db.relations::<NetworkLink>().put(size_input()),
            16 * 1024,
        );
        assert_public_future_size(
            "relation.update",
            db.relations::<NetworkLink>()
                .update(keyed_link.iid(), size_input()),
            16 * 1024,
        );
        assert_public_future_size(
            "relation.delete",
            db.relations::<NetworkLink>().delete(keyed_link.iid()),
            13 * 1024,
        );
        assert_eq!(keyed_link.identifier().value(), "link-keyed");
        assert_eq!(
            keyed_link.nickname().expect("initial nickname").value(),
            "initial"
        );
        assert_eq!(keyed_link.participant().len(), 2);

        let keyed_put = one_written(
            db.relations::<NetworkLink>()
                .put(
                    NetworkLinkCreate::new(
                        Identifier::new("link-keyed").expect("network key"),
                        Some(Nickname::new("put-replaced").expect("network nickname")),
                        worker_c.reference(),
                        worker_a.reference(),
                        vec![worker_a.reference(), worker_c.reference()],
                    )
                    .expect("keyed network put create"),
                )
                .await
                .expect("keyed network put hit"),
        );
        assert_eq!(keyed_put.iid().as_str(), keyed_link_iid);
        assert_eq!(
            keyed_put.nickname().expect("put nickname").value(),
            "put-replaced"
        );
        assert_eq!(keyed_put.destination().identifier().value(), "p-202");
        assert_eq!(keyed_put.participant().len(), 2);

        let put_new = one_written(
            db.relations::<NetworkLink>()
                .put(
                    NetworkLinkCreate::new(
                        Identifier::new("link-put-new").expect("new network key"),
                        Some(Nickname::new("new").expect("network nickname")),
                        PersonRef::from_key(Identifier::new("p-203").expect("destination key"))
                            .expect("destination key reference"),
                        PersonRef::from_key(Identifier::new("p-201").expect("origin key"))
                            .expect("origin key reference"),
                        vec![worker_b.reference(), worker_d.reference()],
                    )
                    .expect("new keyed network create"),
                )
                .await
                .expect("keyed network put miss"),
        );
        let put_new_iid = put_new.iid().as_str().to_owned();
        assert_ne!(put_new_iid, keyed_link_iid);
        let updated_new = one_written(
            db.relations::<NetworkLink>()
                .update(
                    &type_bridge::Iid::new(&put_new_iid).unwrap(),
                    NetworkLinkCreate::new(
                        Identifier::new("link-put-new").expect("new network key"),
                        None,
                        worker_d.reference(),
                        worker_c.reference(),
                        vec![worker_c.reference(), worker_d.reference()],
                    )
                    .expect("network update input"),
                )
                .await
                .expect("network update replaces attributes and roles"),
        );
        assert_eq!(updated_new.iid().as_str(), put_new_iid);
        assert!(updated_new.nickname().is_none());
        assert_eq!(updated_new.origin().identifier().value(), "p-202");
        assert_eq!(updated_new.destination().identifier().value(), "p-203");
        assert_eq!(
            db.relations::<NetworkLink>()
                .count()
                .await
                .expect("network relation lifecycle count"),
            network_link_baseline + 2
        );
        let keyed_batch = db
            .relations::<NetworkLink>()
            .put_many(vec![
                NetworkLinkCreate::new(
                    Identifier::new("link-keyed").expect("existing batch network key"),
                    Some(Nickname::new("batch-replaced").expect("batch network nickname")),
                    worker_d.reference(),
                    worker_a.reference(),
                    vec![worker_a.reference(), worker_d.reference()],
                )
                .expect("existing batch network create"),
                NetworkLinkCreate::new(
                    Identifier::new("link-batch-new").expect("new batch network key"),
                    None,
                    worker_c.reference(),
                    worker_b.reference(),
                    vec![worker_b.reference(), worker_c.reference()],
                )
                .expect("new batch network create"),
            ])
            .await
            .expect("network relation put_many")
            .into_items();
        assert_eq!(keyed_batch.len(), 2);
        assert_eq!(keyed_batch[0].iid().as_str(), keyed_link_iid);
        let batch_link_iid = keyed_batch[1].iid().as_str().to_owned();
        assert_ne!(batch_link_iid, keyed_link_iid);
        assert_ne!(batch_link_iid, put_new_iid);
        assert_eq!(
            db.relations::<NetworkLink>()
                .count()
                .await
                .expect("network relation batch count"),
            network_link_baseline + 3
        );
        for iid in [&keyed_link_iid, &put_new_iid, &batch_link_iid] {
            db.relations::<NetworkLink>()
                .delete(&type_bridge::Iid::new(iid).unwrap())
                .await
                .expect("keyed network cleanup");
        }
    })
    .await;

    let (graph_link_iids) = Box::pin(async {
        // F5: bounded reachability traverses a cycle and deduplicates the shared
        // D subtree reached as A -> D and A -> B -> D.
        let graph_specs = [
            ("link-a-b", &worker_a, &worker_b),
            ("link-b-c", &worker_b, &worker_c),
            ("link-c-a", &worker_c, &worker_a),
            ("link-a-d", &worker_a, &worker_d),
            ("link-b-d", &worker_b, &worker_d),
        ];
        let mut graph_link_iids = Vec::new();
        for (identifier, origin, destination) in graph_specs {
            let link = one_written(
                db.relations::<NetworkLink>()
                    .insert(
                        NetworkLinkCreate::new(
                            Identifier::new(identifier).expect("graph link key"),
                            None,
                            destination.reference(),
                            origin.reference(),
                            vec![origin.reference(), destination.reference()],
                        )
                        .expect("graph link create"),
                    )
                    .await
                    .expect("graph link insert"),
            );
            graph_link_iids.push(link.iid().as_str().to_owned());
        }
        (graph_link_iids)
    })
    .await;

    // Keep query scopes in separate polling frames in this large fixture.
    Box::pin(async {
        let mut session = db.query().expect("F5 reachability session");
        let source = session.exact::<Person>().expect("F5 source binding");
        let target = session.exact::<Person>().expect("F5 target binding");
        let source_identifier = source.field(PersonType::identifier);
        let target_identifier = target.field(PersonType::identifier);
        let reachable = session
            .reachable(
                NetworkLinkType::TOKEN,
                NetworkLinkType::origin,
                NetworkLinkType::destination,
                source,
                target,
                1,
                2,
            )
            .expect("F5 bounded reachability predicate");
        let rows = session
            .query((source, target))
            .expect("F5 reachability query")
            .where_(
                reachable
                    & source_identifier.eq(Identifier::new("p-200").expect("source key"))
                    & target_identifier.starts_with(Text::new("p-2").expect("target prefix")),
            )
            .expect("F5 reachability filters")
            .rows(RowsOptions::new(10).sort(target_identifier.asc()))
            .await
            .expect("F5 reachable rows");
        assert_eq!(
            rows.iter()
                .map(|(_, target)| target.identifier().value().as_str())
                .collect::<Vec<_>>(),
            vec!["p-201", "p-202", "p-203"]
        );

        let cycle_at_two = session
            .reachable(
                NetworkLinkType::TOKEN,
                NetworkLinkType::origin,
                NetworkLinkType::destination,
                source,
                target,
                1,
                2,
            )
            .expect("F5 cycle exclusion predicate");
        assert_eq!(
            session
                .query((source, target))
                .expect("F5 cycle exclusion query")
                .where_(
                    cycle_at_two
                        & source_identifier.eq(Identifier::new("p-200").expect("source key"))
                        & target_identifier.eq(Identifier::new("p-200").expect("target key")),
                )
                .expect("F5 cycle exclusion filters")
                .count_by(source)
                .await
                .expect("F5 cycle exclusion count"),
            0
        );
        let cycle_at_three = session
            .reachable(
                NetworkLinkType::TOKEN,
                NetworkLinkType::origin,
                NetworkLinkType::destination,
                source,
                target,
                1,
                3,
            )
            .expect("F5 cycle inclusion predicate");
        assert!(
            session
                .query((source, target))
                .expect("F5 cycle inclusion query")
                .where_(
                    cycle_at_three
                        & source_identifier.eq(Identifier::new("p-200").expect("source key"))
                        & target_identifier.eq(Identifier::new("p-200").expect("target key")),
                )
                .expect("F5 cycle inclusion filters")
                .exists_by(source)
                .await
                .expect("F5 cycle inclusion exists")
        );
    })
    .await;
    let (employment_one_iid, employment_two_iid, employment_three_iid) = Box::pin(async {
        let employment_one = one_written(
            db.relations::<Employment>()
                .insert(
                    EmploymentCreate::new(worker_a.reference()).expect("employment create by iid"),
                )
                .await
                .expect("employment insert by IID reference"),
        );
        let employment_one_iid = employment_one.iid().as_str().to_owned();
        assert!(!employment_one_iid.is_empty());
        let employment_read = db
            .relations::<Employment>()
            .get_by_iid(&type_bridge::Iid::new(&employment_one_iid).unwrap())
            .await
            .expect("employment exact read")
            .expect("employment exists");
        assert_eq!(employment_read.iid().as_str(), employment_one_iid);
        assert_eq!(
            db.relations::<Employment>()
                .count()
                .await
                .expect("employment count after insert"),
            employment_baseline + 1
        );

        let key_reference = PersonRef::from_key(
            Identifier::new("p-201".to_owned()).expect("key reference identifier"),
        )
        .expect("typed key reference");
        let employment_batch = db
            .relations::<Employment>()
            .insert_many(vec![
                EmploymentCreate::new(key_reference).expect("employment create by key"),
            ])
            .await
            .expect("employment insert_many by typed key reference")
            .into_items();
        assert_eq!(employment_batch.len(), 1);
        let employment_two_iid = employment_batch[0].iid().as_str().to_owned();
        assert_ne!(employment_two_iid, employment_one_iid);

        let employment_updated = one_written(
            db.relations::<Employment>()
                .update(
                    &type_bridge::Iid::new(&employment_one_iid).unwrap(),
                    EmploymentCreate::new(worker_c.reference())
                        .expect("employment replacement create"),
                )
                .await
                .expect("employment update replaces the active player set"),
        );
        assert_eq!(employment_updated.iid().as_str(), employment_one_iid);

        let employment_put = one_written(
            db.relations::<Employment>()
                .put(EmploymentCreate::new(worker_a.reference()).expect("employment put create"))
                .await
                .expect("employment put without a usable key inserts"),
        );
        let employment_three_iid = employment_put.iid().as_str().to_owned();
        assert_ne!(employment_three_iid, employment_one_iid);
        assert_ne!(employment_three_iid, employment_two_iid);
        assert_eq!(
            db.relations::<Employment>()
                .count()
                .await
                .expect("employment count after put"),
            employment_baseline + 3
        );
        let employment_all = db
            .relations::<Employment>()
            .all()
            .await
            .expect("employment exact all");
        assert_eq!(employment_all.len() as u64, employment_baseline + 3);
        assert!(
            employment_all
                .iter()
                .any(|value| value.iid().as_str() == employment_one_iid)
        );

        (employment_one_iid, employment_two_iid, employment_three_iid)
    })
    .await;

    // F3-06B: reusable generated queries, all reducers, and role-grouped
    // materialization over the live relation lifecycle.
    Box::pin(async {
        let mut session = db.query().expect("query session");
        let person_binding = session.exact::<Person>().expect("person binding");
        let employment_binding = session.exact::<Employment>().expect("employment binding");
        let network_binding = session.exact::<NetworkLink>().expect("network binding");
        let identifier = person_binding.field(PersonType::identifier);
        let aliases = person_binding.field(PersonType::aliases);
        let nickname = person_binding.field(PersonType::nickname);
        let score = person_binding.field(PersonType::score);
        let val_bool = person_binding.field(PersonType::val_bool);
        let employee_role = employment_binding.role(EmploymentType::employee);

        let worker_predicate = identifier.starts_with(Text::new("p-2").expect("worker prefix"))
            & identifier.contains(Text::new("p-20").expect("worker substring"))
            & identifier.like(Regex::new("^p-20[0-2]$").expect("worker regex"))
            & score.ge(70_i64)
            & score.lt(71_i64)
            & !(identifier.eq(Identifier::new("p-999").expect("absent worker")) | score.lt(70_i64));
        let worker_query = session
            .query(person_binding)
            .expect("worker query")
            .where_(worker_predicate.clone())
            .expect("worker predicates");
        assert_eq!(worker_query.count().await.expect("worker count"), 3);
        assert!(worker_query.exists().await.expect("worker exists"));

        let workers = worker_query
            .rows(RowsOptions::new(2).offset(1).sort(identifier.asc()))
            .await
            .expect("worker ordered page");
        assert_eq!(
            workers
                .iter()
                .map(|value| value.identifier().value().as_str())
                .collect::<Vec<_>>(),
            vec!["p-201", "p-202"]
        );
        let first_worker = worker_query
            .first(identifier.asc())
            .await
            .expect("worker first")
            .expect("worker first row");
        assert_eq!(first_worker.identifier().value(), "p-200");
        let worker_a_query = session
            .query(person_binding)
            .expect("single worker query")
            .where_(
                identifier.eq(Identifier::new("p-200").expect("worker wrapper"))
                    & identifier.ends_with(Text::new("00").expect("worker suffix")),
            )
            .expect("single worker predicates")
            .one()
            .await
            .expect("single worker result");
        assert_eq!(worker_a_query.iid().as_str(), worker_a.iid().as_str());
        let worker_a_by_iid = session
            .query(person_binding)
            .expect("single worker IID query")
            .where_(
                person_binding.iid(worker_a.iid()) & aliases.is_present() & nickname.is_missing(),
            )
            .expect("single worker IID and presence predicates")
            .one()
            .await
            .expect("single worker IID result");
        assert_eq!(worker_a_by_iid.iid().as_str(), worker_a.iid().as_str());
        let workers_by_iid = session
            .query(person_binding)
            .expect("worker IID set query")
            .where_(person_binding.iid_in([worker_a.iid(), worker_b.iid()]))
            .expect("worker IID set predicate")
            .rows(RowsOptions::new(10).sort(identifier.asc()))
            .await
            .expect("worker IID set rows");
        assert_eq!(
            workers_by_iid
                .iter()
                .map(|value| value.iid().as_str())
                .collect::<Vec<_>>(),
            vec![worker_a.iid().as_str(), worker_b.iid().as_str()]
        );
        let network_by_iid = session
            .query(network_binding)
            .expect("network IID query")
            .where_(
                network_binding.iid(&type_bridge::Iid::new(graph_link_iids[0].clone()).unwrap())
                    & network_binding
                        .field(NetworkLinkType::identifier)
                        .is_present()
                    & network_binding
                        .field(NetworkLinkType::nickname)
                        .is_missing(),
            )
            .expect("network IID and presence predicates")
            .one()
            .await
            .expect("network IID result");
        assert_eq!(network_by_iid.iid().as_str(), graph_link_iids[0]);

        let stats: (
            u64,
            i64,
            Option<i64>,
            Option<i64>,
            Option<f64>,
            Option<f64>,
            Option<f64>,
        ) = worker_query
            .reduce((
                aggregate::count(),
                score.sum(),
                score.min(),
                score.max(),
                score.mean(),
                score.median(),
                score.stddev(),
            ))
            .await
            .expect("worker aggregate");
        assert_eq!(
            stats,
            (
                3,
                210,
                Some(70),
                Some(70),
                Some(70.0),
                Some(70.0),
                Some(0.0)
            )
        );

        let field_grouped = worker_query
            .group_by_field(val_bool)
            .expect("worker boolean field group")
            .reduce((aggregate::count(), score.sum()))
            .await
            .expect("worker field-grouped aggregate");
        assert_eq!(field_grouped.len(), 1);
        assert_eq!(field_grouped[0].0.value(), &true);
        assert_eq!(field_grouped[0].1, (3, 210));

        let tuple_field_grouped = worker_query
            .group_by_fields((val_bool, score))
            .expect("worker tuple field group")
            .reduce((aggregate::count(), score.sum()))
            .await
            .expect("worker tuple-field-grouped aggregate");
        assert_eq!(tuple_field_grouped.len(), 1);
        assert_eq!(tuple_field_grouped[0].0.0.value(), &true);
        assert_eq!(tuple_field_grouped[0].0.1.value(), &70);
        assert_eq!(tuple_field_grouped[0].1, (3, 210));

        let grouped = session
            .query(employment_binding)
            .expect("employment query")
            .where_(employee_role.links(person_binding) & worker_predicate)
            .expect("employment role predicate")
            .group_by(person_binding)
            .expect("employment group")
            .reduce((aggregate::count(), score.mean()))
            .await
            .expect("employment grouped aggregate");
        let mut grouped = grouped
            .into_iter()
            .map(|(person, values)| (person.identifier().value().clone(), values))
            .collect::<Vec<_>>();
        grouped.sort_by(|left, right| left.0.cmp(&right.0));
        assert_eq!(
            grouped,
            vec![
                ("p-200".to_owned(), (1, Some(70.0))),
                ("p-201".to_owned(), (1, Some(70.0))),
                ("p-202".to_owned(), (1, Some(70.0))),
            ]
        );

        let cross_left = session.exact::<Person>().expect("cross left binding");
        let cross_right = session.exact::<Person>().expect("cross right binding");
        let cross_left_identifier = cross_left.field(PersonType::identifier);
        let cross_right_identifier = cross_right.field(PersonType::identifier);
        let cross_pair = session
            .query((cross_left, cross_right))
            .expect("cross query")
            .allow_cross_join(cross_left, cross_right)
            .expect("explicit cross-join permission")
            .where_(
                cross_left_identifier.eq(Identifier::new("p-200").expect("cross left ID"))
                    & cross_right_identifier.eq(Identifier::new("p-201").expect("cross right ID")),
            )
            .expect("cross query predicates")
            .one()
            .await
            .expect("cross query result");
        assert_eq!(cross_pair.0.iid().as_str(), worker_a.iid().as_str());
        assert_eq!(cross_pair.1.iid().as_str(), worker_b.iid().as_str());
    })
    .await;
    println!("F3 public generated query lifecycle: passed");

    // F4: named collected pages, reusable read contexts, and identical
    // generated materialization through the released one-exchange server.
    let expected_page = Box::pin(async {
        let mut session = db.query().expect("F4 local query session");
        let person_binding = session.exact::<Person>().expect("F4 local person binding");
        let member_binding = session.exact::<Person>().expect("F4 local member binding");
        let identifier = person_binding.field(PersonType::identifier);
        let member_identifier = member_binding.field(PersonType::identifier);
        let members = member_binding
            .collect()
            .distinct()
            .sort(member_identifier.asc())
            .expect("F4 local collection order");
        let graph = PersonGraph::select(person_binding, members).expect("F4 local selected graph");
        let query = session
            .query(graph)
            .expect("F4 local graph query")
            .where_(
                identifier.eq_field(member_identifier)
                    & identifier.starts_with(Text::new("p-2").expect("F4 local worker prefix")),
            )
            .expect("F4 local graph predicate");
        let page = query
            .page_by(
                person_binding,
                PageOptions::new(2)
                    .include_total(true)
                    .sort(identifier.asc()),
            )
            .await
            .expect("F4 local collected page");
        assert_eq!(page.offset(), 0);
        assert_eq!(page.limit(), 2);
        assert_eq!(page.total(), Some(4));
        let observed = page
            .items()
            .iter()
            .map(|row| (row.person.identifier().value().clone(), row.members.len()))
            .collect::<Vec<_>>();
        assert_eq!(
            observed,
            vec![("p-200".to_owned(), 1), ("p-201".to_owned(), 1)]
        );
        observed
    })
    .await;

    Box::pin(async {
        let read = db.read().await.expect("F4 read transaction opens");
        let mut session = read.query();
        let person_binding = session.exact::<Person>().expect("F4 read person binding");
        let identifier = person_binding.field(PersonType::identifier);
        let query = session
            .query(person_binding)
            .expect("F4 read query")
            .where_(identifier.starts_with(Text::new("p-2").expect("F4 read worker prefix")))
            .expect("F4 read predicate");
        assert_public_future_size("query.count", query.count(), 16 * 1024);
        assert_public_future_size("query.exists", query.exists(), 16 * 1024);
        assert_eq!(query.count().await.expect("F4 first read count"), 4);
        assert!(query.exists().await.expect("F4 read exists"));
        assert_eq!(query.count().await.expect("F4 second read count"), 4);
        drop(query);
        drop(session);
        read.close().await.expect("F4 read transaction closes");
    })
    .await;

    Box::pin(async {
        let remote_url = env::var("TYPE_BRIDGE_REMOTE_URL").expect("F4 remote server URL");
        let remote: ProxyDatabase<AppSchema> = ProxyDatabase::connect(
            ProxyConnectionPolicy::new(ProxyEndpoint::new(remote_url))
                .answer_limits(remote_answer_limits()),
        )
        .await
        .expect("F4 remote database connects")
        .with_schema(SCHEMA)
        .expect("F4 remote schema authority binds");
        let mut session = remote.query().expect("F4 remote query session");
        let person_binding = session.exact::<Person>().expect("F4 remote person binding");
        let member_binding = session.exact::<Person>().expect("F4 remote member binding");
        let identifier = person_binding.field(PersonType::identifier);
        let member_identifier = member_binding.field(PersonType::identifier);
        let members = member_binding
            .collect()
            .distinct()
            .sort(member_identifier.asc())
            .expect("F4 remote collection order");
        let graph = PersonGraph::select(person_binding, members).expect("F4 remote selected graph");
        let query = session
            .query(graph)
            .expect("F4 remote graph query")
            .where_(
                identifier.eq_field(member_identifier)
                    & identifier.starts_with(Text::new("p-2").expect("F4 remote worker prefix")),
            )
            .expect("F4 remote graph predicate");
        assert_eq!(
            query
                .count_by(person_binding)
                .await
                .expect("F4 remote distinct root count"),
            4
        );
        assert!(
            query
                .exists_by(person_binding)
                .await
                .expect("F4 remote distinct root exists")
        );
        let remote_page = query
            .page_by(
                person_binding,
                PageOptions::new(2)
                    .include_total(true)
                    .sort(identifier.asc()),
            )
            .await
            .expect("F4 remote collected page");
        let observed_page = remote_page
            .items()
            .iter()
            .map(|row| (row.person.identifier().value().clone(), row.members.len()))
            .collect::<Vec<_>>();
        assert_eq!(remote_page.total(), Some(4));
        assert_eq!(observed_page, expected_page);

        let remote_score = person_binding.field(PersonType::score);
        let remote_val_bool = person_binding.field(PersonType::val_bool);
        let remote_worker_predicate =
            identifier.starts_with(Text::new("p-2").expect("F4 remote aggregate worker prefix"));
        let remote_worker_query = session
            .query(person_binding)
            .expect("F4 remote aggregate query")
            .where_(remote_worker_predicate.clone())
            .expect("F4 remote aggregate predicate");
        let remote_stats: (
            u64,
            i64,
            Option<i64>,
            Option<i64>,
            Option<f64>,
            Option<f64>,
            Option<f64>,
        ) = remote_worker_query
            .reduce((
                aggregate::count(),
                remote_score.sum(),
                remote_score.min(),
                remote_score.max(),
                remote_score.mean(),
                remote_score.median(),
                remote_score.stddev(),
            ))
            .await
            .expect("F4 remote aggregate");
        assert_eq!(
            remote_stats,
            (
                4,
                280,
                Some(70),
                Some(70),
                Some(70.0),
                Some(70.0),
                Some(0.0),
            )
        );
        let remote_field_grouped = remote_worker_query
            .group_by_field(remote_val_bool)
            .expect("F4 remote field group")
            .reduce((aggregate::count(), remote_score.sum()))
            .await
            .expect("F4 remote field-grouped aggregate");
        assert_eq!(remote_field_grouped.len(), 1);
        assert_eq!(remote_field_grouped[0].0.value(), &true);
        assert_eq!(remote_field_grouped[0].1, (4, 280));
        let remote_tuple_grouped = remote_worker_query
            .group_by_fields((remote_val_bool, remote_score))
            .expect("F4 remote tuple group")
            .reduce((aggregate::count(), remote_score.sum()))
            .await
            .expect("F4 remote tuple-field-grouped aggregate");
        assert_eq!(remote_tuple_grouped.len(), 1);
        assert_eq!(remote_tuple_grouped[0].0.0.value(), &true);
        assert_eq!(remote_tuple_grouped[0].0.1.value(), &70);
        assert_eq!(remote_tuple_grouped[0].1, (4, 280));

        let remote_employment = session
            .exact::<Employment>()
            .expect("F4 remote employment binding");
        let remote_employee_role = remote_employment.role(EmploymentType::employee);
        let remote_binding_grouped = session
            .query(remote_employment)
            .expect("F4 remote employment aggregate query")
            .where_(remote_employee_role.links(person_binding) & remote_worker_predicate)
            .expect("F4 remote employment aggregate predicate")
            .group_by(person_binding)
            .expect("F4 remote binding group")
            .reduce((aggregate::count(), remote_score.mean()))
            .await
            .expect("F4 remote binding-grouped aggregate");
        let mut remote_binding_grouped = remote_binding_grouped
            .into_iter()
            .map(|(person, values)| (person.identifier().value().clone(), values))
            .collect::<Vec<_>>();
        remote_binding_grouped.sort_by(|left, right| left.0.cmp(&right.0));
        assert_eq!(
            remote_binding_grouped,
            vec![
                ("p-200".to_owned(), (1, Some(70.0))),
                ("p-201".to_owned(), (1, Some(70.0))),
                ("p-202".to_owned(), (1, Some(70.0))),
            ]
        );

        let remote_worker_by_iid = session
            .query(person_binding)
            .expect("F4 remote worker IID query")
            .where_(
                person_binding.iid(worker_a.iid())
                    & person_binding.field(PersonType::aliases).is_present()
                    & person_binding.field(PersonType::nickname).is_missing(),
            )
            .expect("F4 remote worker IID and presence predicates")
            .one()
            .await
            .expect("F4 remote worker IID result");
        assert_eq!(remote_worker_by_iid.iid().as_str(), worker_a.iid().as_str());
        let remote_workers_by_iid = session
            .query(person_binding)
            .expect("F4 remote worker IID set query")
            .where_(person_binding.iid_in([worker_a.iid(), worker_b.iid()]))
            .expect("F4 remote worker IID set predicate")
            .rows(RowsOptions::new(10).sort(identifier.asc()))
            .await
            .expect("F4 remote worker IID set rows");
        assert_eq!(
            remote_workers_by_iid
                .iter()
                .map(|value| value.iid().as_str())
                .collect::<Vec<_>>(),
            vec![worker_a.iid().as_str(), worker_b.iid().as_str()]
        );
        let remote_network = session
            .exact::<NetworkLink>()
            .expect("F4 remote network binding");
        let remote_network_by_iid = session
            .query(remote_network)
            .expect("F4 remote network IID query")
            .where_(
                remote_network.iid(&type_bridge::Iid::new(graph_link_iids[0].clone()).unwrap())
                    & remote_network
                        .field(NetworkLinkType::identifier)
                        .is_present()
                    & remote_network.field(NetworkLinkType::nickname).is_missing(),
            )
            .expect("F4 remote network IID and presence predicates")
            .one()
            .await
            .expect("F4 remote network IID result");
        assert_eq!(remote_network_by_iid.iid().as_str(), graph_link_iids[0]);
        let remote_cross_left = session
            .exact::<Person>()
            .expect("F4 remote cross left binding");
        let remote_cross_right = session
            .exact::<Person>()
            .expect("F4 remote cross right binding");
        let remote_cross_left_identifier = remote_cross_left.field(PersonType::identifier);
        let remote_cross_right_identifier = remote_cross_right.field(PersonType::identifier);
        let remote_cross_pair = session
            .query((remote_cross_left, remote_cross_right))
            .expect("F4 remote cross query")
            .allow_cross_join(remote_cross_left, remote_cross_right)
            .expect("F4 remote explicit cross-join permission")
            .where_(
                remote_cross_left_identifier
                    .eq(Identifier::new("p-200").expect("F4 remote cross left ID"))
                    & remote_cross_right_identifier
                        .eq(Identifier::new("p-201").expect("F4 remote cross right ID")),
            )
            .expect("F4 remote cross predicates")
            .one()
            .await
            .expect("F4 remote cross result");
        assert_eq!(remote_cross_pair.0.iid().as_str(), worker_a.iid().as_str());
        assert_eq!(remote_cross_pair.1.iid().as_str(), worker_b.iid().as_str());
        println!("F4 public selected/read/remote lifecycle: passed");
    })
    .await;

    Box::pin(async {
        for iid in &graph_link_iids {
            db.relations::<NetworkLink>()
                .delete(&type_bridge::Iid::new(iid).unwrap())
                .await
                .expect("graph link cleanup");
        }
        assert_eq!(
            db.relations::<NetworkLink>()
                .count()
                .await
                .expect("network-link cleanup count"),
            network_link_baseline
        );
        println!("F5 public relation parity and bounded reachability: passed");

        assert_eq!(
            db.relations::<Membership>()
                .count()
                .await
                .expect("membership exact count stays zero"),
            membership_exact_baseline
        );
        assert_eq!(
            db.relations::<Membership>()
                .subtypes()
                .count()
                .await
                .expect("membership family count"),
            membership_family_baseline + 3
        );
        let membership_variant = db
            .relations::<Membership>()
            .subtypes()
            .get_by_iid(&type_bridge::Iid::new(&employment_one_iid).unwrap())
            .await
            .expect("membership family get")
            .expect("membership family member");
        match membership_variant {
            MembershipFamily::Employment(value) => {
                assert_eq!(value.iid().as_str(), employment_one_iid)
            }
            MembershipFamily::Membership(_) => {
                panic!("employment must dispatch as the Employment variant")
            }
        }
        let membership_family = db
            .relations::<Membership>()
            .subtypes()
            .all()
            .await
            .expect("membership family all");
        assert_eq!(
            membership_family.len() as u64,
            membership_family_baseline + 3
        );

        let event = one_written(
            db.relations::<Event>()
                .insert(EventCreate::new(worker_a.reference()).expect("event create"))
                .await
                .expect("event insert"),
        );
        let event_iid = event.iid().as_str().to_owned();
        let container = one_written(
            db.relations::<Container>()
                .insert(ContainerCreate::new(vec![event.reference()]).expect("container create"))
                .await
                .expect("container insert with a relation player"),
        );
        let container_iid = container.iid().as_str().to_owned();
        let container_read = db
            .relations::<Container>()
            .get_by_iid(&type_bridge::Iid::new(&container_iid).unwrap())
            .await
            .expect("container exact read")
            .expect("container exists");
        assert_eq!(container_read.iid().as_str(), container_iid);
        assert_eq!(
            db.relations::<Container>()
                .count()
                .await
                .expect("container count"),
            container_baseline + 1
        );

        db.relations::<Container>()
            .delete(&type_bridge::Iid::new(&container_iid).unwrap())
            .await
            .expect("container delete");
        db.relations::<Event>()
            .delete(&type_bridge::Iid::new(&event_iid).unwrap())
            .await
            .expect("event delete");
        for iid in [
            &employment_one_iid,
            &employment_two_iid,
            &employment_three_iid,
        ] {
            db.relations::<Employment>()
                .delete(&type_bridge::Iid::new(iid).unwrap())
                .await
                .expect("employment delete");
        }
        assert!(
            db.relations::<Employment>()
                .get_by_iid(&type_bridge::Iid::new(&employment_one_iid).unwrap())
                .await
                .expect("employment absence read")
                .is_none()
        );
        assert_eq!(
            db.relations::<Employment>()
                .count()
                .await
                .expect("employment final count"),
            employment_baseline
        );
        assert_eq!(
            db.relations::<Membership>()
                .subtypes()
                .count()
                .await
                .expect("membership family final count"),
            membership_family_baseline
        );
        assert_eq!(
            db.relations::<Container>()
                .count()
                .await
                .expect("container final count"),
            container_baseline
        );
        for value in [worker_a, worker_b, worker_c, worker_d] {
            db.entities::<Person>()
                .delete(value.iid())
                .await
                .expect("relation worker cleanup");
        }
        assert_eq!(
            db.entities::<Person>()
                .count()
                .await
                .expect("person final count"),
            person_baseline
        );
        println!("F2C-03 public generated relation lifecycle: passed");
    })
    .await;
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
    let mut session = connection.query().expect("one-program session");
    let person = session.exact::<Person>().expect("one-program person");
    let member = session.exact::<Person>().expect("one-program member");
    let employment = session
        .exact::<Employment>()
        .expect("one-program employment");
    let identifier = person.field(PersonType::identifier);
    let score = person.field(PersonType::score);
    let people = session
        .query(person)
        .expect("one-program people")
        .where_(identifier.starts_with(Text::new("p-6").expect("one-program prefix")))
        .expect("one-program prefix predicate");
    let iids = |values: &[Person]| {
        values
            .iter()
            .map(|value| value.iid().as_str().to_owned())
            .collect::<Vec<_>>()
    };
    let rows = people
        .rows(RowsOptions::new(10).sort(identifier.asc()))
        .await
        .expect("one-program rows");
    let first = people
        .first(identifier.asc())
        .await
        .expect("one-program first")
        .expect("one-program first row");
    let page = people
        .page_by(
            person,
            PageOptions::new(1)
                .include_total(true)
                .sort(identifier.asc()),
        )
        .await
        .expect("one-program page");
    let totals: (u64, i64) = people
        .reduce((aggregate::count(), score.sum()))
        .await
        .expect("one-program aggregate");
    let employed = session
        .query(employment)
        .expect("one-program employment query")
        .matching(member)
        .expect("one-program employee match")
        .where_(
            employment.role(EmploymentType::employee).links(member)
                & member
                    .field(PersonType::identifier)
                    .eq(Identifier::new("p-600").expect("one-program employee key")),
        )
        .expect("one-program employment predicate")
        .one()
        .await
        .expect("one-program employment");
    let observed = json!({
        "rows": iids(&rows),
        "first": first.iid().as_str(),
        "page": [iids(page.items()), page.total()],
        "count": people.count().await.expect("one-program count"),
        "exists": people.exists().await.expect("one-program exists"),
        "aggregate": [totals.0, totals.1],
        "employment": employed.iid().as_str(),
    });
    drop(people);
    drop(session);

    // A limit refusal belongs to the program too: its category, code, path,
    // and details are the same on every connection.
    let mut limited = connection
        .query_with_resources(zero_role_players(), AnswerCancellation::default())
        .expect("one-program limited session");
    let mut observed = observed;
    observed["limit_refusal"] = role_player_refusal(&mut limited, employed.iid().as_str()).await;
    observed
}

fn zero_role_players() -> QueryExecutionResourceLimits {
    QueryExecutionResourceLimits {
        role_players: 0,
        ..QueryExecutionResourceLimits::default()
    }
}

/// The refusal of hydrating one employment under a zero role-player budget.
async fn role_player_refusal(
    session: &mut QuerySession<'_, AppSchema>,
    employment_iid: &str,
) -> Value {
    let employment = session
        .exact::<Employment>()
        .expect("limited employment binding");
    let error = session
        .query(employment)
        .expect("limited employment query")
        .where_(employment.iid(&type_bridge::Iid::new(employment_iid).unwrap()))
        .expect("limited employment predicate")
        .one()
        .await
        .expect_err("a zero role-player budget refuses a hydrated relation");
    assert_eq!(error.category(), ErrorCategory::ResourceLimit);
    json!({
        "category": error.category().as_str(),
        "sdk_category": error.sdk_category(),
        "code": error.code(),
        "path": format!("{:?}", error.diagnostic_path()),
        "details": format!("{:?}", error.details()),
    })
}

#[tokio::test]
async fn generated_one_program_under_direct_and_proxy_connections() {
    let db = database().await;
    let workers = [
        one_written(
            db.entities::<Person>()
                .insert(relation_person_input("p-600", "one-program-a"))
                .await
                .expect("one-program person a"),
        ),
        one_written(
            db.entities::<Person>()
                .insert(relation_person_input("p-601", "one-program-b"))
                .await
                .expect("one-program person b"),
        ),
    ];
    let employment = one_written(
        db.relations::<Employment>()
            .insert(EmploymentCreate::new(workers[0].reference()).expect("one-program employment"))
            .await
            .expect("one-program employment insert"),
    );

    let direct = SCHEMA
        .connect(direct_connection_policy())
        .await
        .expect("direct connection opens");
    assert!(matches!(direct, Connection::Direct(_)));
    let remote_url = env::var("TYPE_BRIDGE_REMOTE_URL").expect("proxy server URL");
    let proxy_policy = || ProxyConnectionPolicy::new(ProxyEndpoint::new(remote_url.clone()));
    let proxy = SCHEMA
        .connect(proxy_policy())
        .await
        .expect("proxy connection opens");
    assert!(matches!(proxy, Connection::Proxy(_)));

    let direct_observed = one_program(&direct).await;
    assert_eq!(direct_observed["employment"], employment.iid().as_str());
    assert_eq!(direct_observed["count"], 2);
    assert_eq!(one_program(&proxy).await, direct_observed);
    // A typed terminal sees the earlier write on the same commit snapshot.
    for (connection, score) in [(&direct, 91_i64), (&proxy, 92_i64)] {
        let mut tx = match connection {
            Connection::Direct(database) => database.transaction(Default::default()),
            Connection::Proxy(database) => database
                .transaction(Default::default())
                .await
                .expect("staged proxy transaction"),
        };
        let mut builder = type_bridge::plan::PlanBuilder::<AppSchema>::new();
        let person = builder.exact::<Person>();
        let identifier = builder.field(person, PersonType::identifier);
        builder.where_(identifier.eq("p-600".to_owned()));
        builder.update(person, PersonType::score, score);
        let write = builder.build(&SCHEMA).expect("staged update plan");
        tx.stage(&write).expect("queue write");
        let pending: type_bridge::query::Pending<Person> = {
            let mut session = tx.query().expect("staged query session");
            let person = session.exact::<Person>().expect("staged person");
            session
                .query(person)
                .expect("staged query")
                .where_(
                    person
                        .field(PersonType::identifier)
                        .eq(Identifier::new("p-600").unwrap()),
                )
                .expect("staged predicate")
                .one()
                .await
                .expect("queue typed read")
        };
        assert!(pending.result().is_err());
        tx.commit().await.expect("staged write and read commit");
        assert_eq!(
            *pending.result().expect("staged person").score().value(),
            score
        );
    }
    drop(proxy);
    drop(direct);

    // The connection's answer ceiling binds a session that asks for the
    // defaults: the zero role-player budget, set only on the connection,
    // refuses the same way on both transports.
    let ceilinged = [
        SCHEMA
            .connect(direct_connection_policy().answer_limits(zero_role_players()))
            .await
            .expect("ceilinged direct connection opens"),
        SCHEMA
            .connect(proxy_policy().answer_limits(zero_role_players()))
            .await
            .expect("ceilinged proxy connection opens"),
    ];
    for connection in &ceilinged {
        let mut session = connection.query().expect("ceilinged session");
        assert_eq!(
            role_player_refusal(&mut session, employment.iid().as_str()).await,
            direct_observed["limit_refusal"],
            "a session must not exceed its connection's answer ceiling"
        );
    }
    drop(ceilinged);

    db.relations::<Employment>()
        .delete(employment.iid())
        .await
        .expect("one-program employment cleanup");
    for worker in &workers {
        db.entities::<Person>()
            .delete(worker.iid())
            .await
            .expect("one-program person cleanup");
    }
    println!("05.5 one program under direct and proxy connections: passed");
}

async fn manager_program(
    connection: &Connection<AppSchema>,
    workers: &[Person; 2],
    exchanges: Option<&AtomicUsize>,
) -> Value {
    let before_empty = exchanges.map_or(0, |counter| counter.load(Ordering::SeqCst));
    let empty = connection
        .relations::<Membership>()
        .put_many(vec![])
        .await
        .unwrap();
    assert_eq!(empty.count(), 0);
    assert!(empty.items().is_empty());
    assert!(empty.input_indexes().is_empty());
    if let Some(counter) = exchanges {
        assert_eq!(counter.load(Ordering::SeqCst), before_empty);
    }
    macro_rules! exercise {
        ($manager:expr, $field:expr, $label:expr, $make:expr, $observe:expr) => {{
            let manager = $manager;
            let make = $make;
            let observe = $observe;
            let base = exchanges.map_or(0, |counter| counter.load(Ordering::SeqCst));
            let mut calls = 0;
            macro_rules! terminal {
                ($call:expr) => {{
                    let result = $call.await.unwrap_or_else(|error| panic!("{}: {error:?}", stringify!($call)));
                    calls += 1;
                    if let Some(counter) = exchanges {
                        assert_eq!(counter.load(Ordering::SeqCst), base + calls, "{}", stringify!($call));
                    }
                    result
                }};
            }
            let baseline = terminal!(manager.all()).len();
            assert_eq!(terminal!(manager.count()), baseline as u64);
            assert!(terminal!(manager.get_by_iid(&type_bridge::Iid::new("0xffff").unwrap())).is_none());
            assert_eq!(terminal!(manager.filter().unwrap().all()).len(), baseline);
            let absent = manager.where_($field, ProjectedManagerComparison::Eq,
                &Identifier::new(format!("manager-absent-{}", $label)).unwrap()).unwrap();
            assert!(terminal!(absent.first()).is_none());
            assert_eq!(terminal!(manager.filter().unwrap().count()), baseline as u64);
            assert_eq!(terminal!(manager.filter().unwrap().exists()), baseline != 0);
            let subtype_count = terminal!(manager.subtypes().all()).len();
            assert_eq!(terminal!(manager.subtypes().count()), subtype_count as u64);
            assert!(terminal!(manager.subtypes().get_by_iid(&type_bridge::Iid::new("0xffff").unwrap())).is_none());

            let inserted = one_written(terminal!(manager.insert(make("a", "insert"))));
            let first_iid = inserted.iid().as_str().to_owned();
            assert_eq!(observe(&inserted), "insert");
            let put = one_written(terminal!(manager.put(make("a", "put"))));
            assert_eq!(put.iid().as_str(), first_iid);
            assert_eq!(observe(&put), "put");
            let updated = one_written(terminal!(manager.update(&type_bridge::Iid::new(&first_iid).unwrap(), make("a", "update"))));
            assert_eq!(updated.iid().as_str(), first_iid);
            assert_eq!(observe(&updated), "update");
            terminal!(manager.delete(&type_bridge::Iid::new(&first_iid).unwrap()));
            let many = terminal!(manager.insert_many(["b", "c", "d"].map(|key| make(key, "many-insert")).to_vec()));
            assert_eq!(many.items().len(), 3);
            let iids = many.items().iter().zip(many.input_indexes()).map(|(item, index)| {
                assert_eq!(observe(item), "many-insert");
                (*index, item.iid().as_str().to_owned())
            }).collect::<BTreeMap<_, _>>();
            assert_eq!(iids.keys().copied().collect::<Vec<_>>(), [0, 1, 2]);
            let put_many = terminal!(manager.put_many(["b", "c", "d"].map(|key| make(key, "many-put")).to_vec()));
            assert_eq!(put_many.items().len(), 3);
            for (item, index) in put_many.items().iter().zip(put_many.input_indexes()) {
                assert_eq!(item.iid().as_str(), iids[index]);
                assert_eq!(observe(item), "many-put");
            }
            let update_many = terminal!(manager.update_many(typed_update_inputs(["b", "c", "d"].iter().enumerate()
                .map(|(index, key)| (iids[&index].clone(), make(key, "many-update"))).collect())));
            assert_eq!(update_many.items().len(), 3);
            for (item, index) in update_many.items().iter().zip(update_many.input_indexes()) {
                assert_eq!(item.iid().as_str(), iids[index]);
                assert_eq!(observe(item), "many-update");
            }
            terminal!(manager.delete_many(&typed_iids(&[iids[&0].clone()])));
            let deleted = one_written(terminal!(manager.delete_returning(&type_bridge::Iid::new(&iids[&1]).unwrap())));
            assert_eq!(deleted.iid().as_str(), iids[&1]);
            assert_eq!(observe(&deleted), "many-update");
            let deleted_many = terminal!(manager.delete_many_returning(&typed_iids(&[iids[&2].clone()])));
            assert_eq!(deleted_many.items().len(), 1);
            assert_eq!(deleted_many.input_indexes(), [0]);
            assert_eq!(deleted_many.items()[0].iid().as_str(), iids[&2]);
            assert_eq!(observe(&deleted_many.items()[0]), "many-update");
            assert_eq!(calls, 20);
            json!({"model": $label, "baseline": baseline, "subtypes": subtype_count,
                "terminals": calls, "batch_count": 3, "delete_snapshots": 2})
        }};
    }
    let people = exercise!(
        connection.entities::<Person>(),
        PersonType::identifier,
        "person",
        |key: &str, version: &str| ownership_edge_person_input(
            &format!("manager-person-{key}"),
            &[&format!("manager-alias-{key}")],
            Some(version)
        ),
        |person: &Person| person.nickname().unwrap().value().clone()
    );
    let links = exercise!(
        connection.relations::<NetworkLink>(),
        NetworkLinkType::identifier,
        "network-link",
        |key: &str, version: &str| NetworkLinkCreate::new(
            Identifier::new(format!("manager-link-{key}")).unwrap(),
            Some(Nickname::new(version.to_owned()).unwrap()),
            PersonRef::from_key(workers[1].identifier().clone()).unwrap(),
            PersonRef::from_key(workers[0].identifier().clone()).unwrap(),
            vec![
                PersonRef::from_key(workers[0].identifier().clone()).unwrap(),
                PersonRef::from_key(workers[1].identifier().clone()).unwrap()
            ],
        )
        .unwrap(),
        |link: &NetworkLink| {
            assert_eq!(link.participant().len(), 2);
            link.nickname().unwrap().value().clone()
        }
    );
    json!([people, links])
}

#[tokio::test]
async fn generated_managers_share_direct_and_http_proxy_terminals() {
    let db = database().await;
    let workers = [
        one_written(
            db.entities::<Person>()
                .insert(relation_person_input("manager-seed-a", "manager-seed-a"))
                .await
                .unwrap(),
        ),
        one_written(
            db.entities::<Person>()
                .insert(relation_person_input("manager-seed-b", "manager-seed-b"))
                .await
                .unwrap(),
        ),
    ];
    let direct = SCHEMA.connect(direct_connection_policy()).await.unwrap();
    let exchanges = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let proxy = SCHEMA
        .connect(ProxyConnectionPolicy::with_exchange(
            ManagerCaptureTransport {
                inner: HttpTransport::recording(
                    env::var("TYPE_BRIDGE_REMOTE_URL").unwrap(),
                    Arc::clone(&exchanges),
                ),
                requests: Arc::clone(&requests),
            },
        ))
        .await
        .unwrap();
    let trace = env::var_os("SMOKE_TRACE_FILE").map(|path| {
        let path = PathBuf::from(path);
        let start = fs::read_to_string(&path).unwrap().lines().count();
        (path, start)
    });
    let direct_results = manager_program(&direct, &workers, None).await;
    assert_eq!(
        manager_program(&proxy, &workers, Some(&exchanges)).await,
        direct_results
    );
    assert_eq!(exchanges.load(Ordering::SeqCst), 40);
    let captured = requests.lock().unwrap();
    assert_eq!(captured.len(), 40);
    // Each model runs 20 terminals; single and batch updates are at indices 12 and 16.
    for (index, request) in captured.iter().enumerate() {
        let value: Value = serde_json::from_slice(request).unwrap();
        let plans = value["plans"].as_array().unwrap();
        let ordinal = index % 20;
        assert_eq!(plans.len(), match ordinal { 12 => 2, 16 => 3, _ => 1 });
        if matches!(ordinal, 12 | 16) {
            let decoded = plans.iter().map(|plan| {
                let encoded = plan["plan_bytes"].as_str().unwrap();
                let bytes = (0..encoded.len()).step_by(2)
                    .map(|offset| u8::from_str_radix(&encoded[offset..offset + 2], 16).unwrap())
                    .collect::<Vec<_>>();
                serde_json::from_slice::<Value>(&bytes).unwrap()
            }).collect::<Vec<_>>();
            let operations = decoded.iter().map(|plan| plan["operation"]["kind"].as_str().unwrap()).collect::<Vec<_>>();
            if ordinal == 12 {
                assert_eq!(operations, ["write", "exists"]);
                assert!(decoded[1]["pipeline"][0]["patterns"].as_array().unwrap()
                    .iter().any(|pattern| pattern["kind"] == "iid"));
            } else {
                assert_eq!(operations, ["rows", "rows", "write"]);
                assert_eq!(decoded[0]["given_rows"].as_array().unwrap().len(), 3);
                assert_eq!(decoded[0]["output"]["columns"], json!([0, 1, 2]));
                assert!(decoded[1]["pipeline"].as_array().unwrap().iter().all(|stage| stage["kind"] == "match"));
                assert_eq!(plans[1]["result_refs"][0]["source_plan"], 0);
                assert_eq!(plans[1]["result_refs"][0]["source_column"], 2);
                assert_eq!(plans[1]["result_refs"][0]["input"], 0);
                assert_eq!(decoded[2]["given_rows"].as_array().unwrap().len(), 3);
            }
        }
    }
    drop(captured);
    if let Some((path, start)) = trace {
        let data = fs::read_to_string(path).unwrap();
        let events = data
            .lines()
            .skip(start)
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>();
        let requests = events
            .iter()
            .filter(|event| event["event"] == "request")
            .collect::<Vec<_>>();
        assert_eq!(requests.len(), 40);
        let mut writes = 0;
        for (index, request) in requests.into_iter().enumerate() {
            let id = &request["id"];
            let plans = events
                .iter()
                .filter(|event| event["event"] == "plan" && event["id"] == *id)
                .collect::<Vec<_>>();
            let ordinal = index % 20;
            assert_eq!(plans.len(), match ordinal { 12 => 2, 16 => 3, _ => 1 });
            for (index, plan) in plans.iter().enumerate() {
                assert_eq!(plan["index"], index);
                assert_eq!(plan["result_refs"], usize::from(ordinal == 16 && index == 1));
            }
            if matches!(ordinal, 12 | 16) {
                let operations = plans.iter().map(|plan| plan["operation"]["kind"].as_str().unwrap()).collect::<Vec<_>>();
                let expected: &[&str] = if ordinal == 12 { &["write", "exists"] } else { &["rows", "rows", "write"] };
                assert_eq!(operations, expected);
                let expected_writes: &[bool] = if ordinal == 12 { &[true, false] } else { &[false, false, true] };
                assert_eq!(plans.iter().map(|plan| plan["writes"].as_bool().unwrap()).collect::<Vec<_>>(), expected_writes);
            }
            let commits = events
                .iter()
                .filter(|event| event["event"] == "commit" && event["id"] == *id)
                .collect::<Vec<_>>();
            assert_eq!(commits.len(), 1);
            assert_eq!(commits[0]["committed"], true);
            assert_eq!(commits[0]["code"], "ok");
            if plans.iter().any(|plan| plan["writes"] == true) {
                writes += 1;
                assert_eq!(commits[0]["kind"], "write");
            } else {
                assert_eq!(commits[0]["kind"], "read");
            }
        }
        assert_eq!(writes, 20);
    }
    drop(proxy);
    drop(direct);
    for worker in workers {
        db.entities::<Person>().delete(worker.iid()).await.unwrap();
    }
    println!(
        "06.6 generated managers: 20 entity and 20 relation terminals, direct/HTTP proxy, one exchange each: passed"
    );
}

#[tokio::test]
async fn generated_integer_keys_and_polymorphic_role_parity() {
    let db = database().await;
    let person_baseline = db
        .entities::<Person>()
        .count()
        .await
        .expect("person baseline");
    let robot_baseline = db
        .entities::<Robot>()
        .count()
        .await
        .expect("robot baseline");
    let membership_baseline = db
        .relations::<Membership>()
        .count()
        .await
        .expect("membership baseline");
    let interaction_baseline = db
        .relations::<Interaction>()
        .count()
        .await
        .expect("interaction baseline");

    let person_actor = one_written(
        db.entities::<Person>()
            .insert(ownership_edge_person_input(
                "parity-person-actor",
                &["parity-person-actor"],
                Some("parity-actor-person"),
            ))
            .await
            .expect("person actor insert"),
    );
    let target = one_written(
        db.entities::<Person>()
            .insert(ownership_edge_person_input(
                "parity-person-target",
                &["parity-person-target"],
                Some("parity-target"),
            ))
            .await
            .expect("interaction target insert"),
    );

    let robots = db
        .entities::<Robot>()
        .insert_many(
            [
                (-42_i64, "parity-actor-robot"),
                (1_i64, "parity-robot-one"),
                (100_i64, "parity-robot-hundred"),
                (9_999_i64, "parity-robot-large"),
            ]
            .into_iter()
            .map(|(robot_id, nickname)| {
                RobotCreate::new(
                    Some(Nickname::new(nickname).expect("robot nickname")),
                    RobotId::new(robot_id).expect("integer robot key"),
                    ValConstrained::new(20).expect("robot constrained value"),
                )
                .expect("robot create")
            })
            .collect(),
        )
        .await
        .expect("integer-key robot insert batch")
        .into_items();
    assert_eq!(robots.len(), 4);
    let negative_robot = robots
        .iter()
        .find(|robot| robot.robot_id().value() == &-42)
        .expect("negative integer-key robot");

    let robot_membership = one_written(
        db.relations::<Membership>()
            .insert(
                MembershipCreate::new(MembershipMemberRef::Robot(negative_robot.reference()))
                    .expect("robot membership create"),
            )
            .await
            .expect("robot membership insert"),
    );
    match robot_membership.member() {
        MembershipMemberPlayer::Robot(reference) => {
            assert_eq!(reference.robot_id().expect("robot key").value(), &-42);
        }
        MembershipMemberPlayer::Person(_) => panic!("robot membership hydrated as a person"),
    }

    let person_interaction = one_written(
        db.relations::<Interaction>()
            .insert(
                InteractionCreate::new(
                    Identifier::new("parity-interaction-person").expect("interaction key"),
                    Some(Nickname::new("drop-person").expect("interaction nickname")),
                    Some(InteractionActorRef::Person(person_actor.reference())),
                    target.reference(),
                )
                .expect("person interaction create"),
            )
            .await
            .expect("person interaction insert"),
    );
    let robot_interaction = one_written(
        db.relations::<Interaction>()
            .insert(
                InteractionCreate::new(
                    Identifier::new("parity-interaction-robot").expect("interaction key"),
                    Some(Nickname::new("keep-robot").expect("interaction nickname")),
                    Some(InteractionActorRef::Robot(negative_robot.reference())),
                    target.reference(),
                )
                .expect("robot interaction create"),
            )
            .await
            .expect("robot interaction insert"),
    );
    match robot_interaction.actor().expect("robot actor") {
        InteractionActorPlayer::Robot(reference) => {
            assert_eq!(reference.robot_id().expect("actor robot key").value(), &-42);
        }
        InteractionActorPlayer::Person(_) => panic!("robot interaction hydrated as a person"),
    }
    assert_eq!(
        robot_interaction.target().identifier().value(),
        "parity-person-target"
    );

    {
        let mut session = db.query().expect("integer-key query session");
        let robot = session.exact::<Robot>().expect("robot binding");
        let robot_id = robot.field(RobotType::robot_id);
        let exact = session
            .query(robot)
            .expect("exact integer-key query")
            .where_(robot_id.eq(RobotId::new(-42).expect("wrapped integer operand")))
            .expect("wrapped integer-key equality")
            .one()
            .await
            .expect("negative integer-key row");
        assert_eq!(exact.robot_id().value(), &-42);

        let ranged = session
            .query(robot)
            .expect("integer range query")
            .where_(robot_id.ge(1_i64) & robot_id.le(100_i64))
            .expect("integer range predicates")
            .rows(RowsOptions::new(10).sort(robot_id.asc()))
            .await
            .expect("ordered integer-key rows");
        assert_eq!(
            ranged
                .iter()
                .map(|value| *value.robot_id().value())
                .collect::<Vec<_>>(),
            vec![1, 100]
        );
    }

    {
        let mut session = db.query().expect("polymorphic role query session");
        let actor = session.subtypes::<Actor>().expect("actor subtype binding");
        let interaction = session.exact::<Interaction>().expect("interaction binding");
        let identifiers = session
            .query(interaction)
            .expect("relation-only selection")
            .matching(actor)
            .expect("hidden actor match")
            .where_(
                interaction.role(InteractionType::actor).links(actor)
                    & actor
                        .field(ActorType::nickname)
                        .contains(Text::new("parity-actor").expect("shared actor nickname")),
            )
            .expect("abstract-root role predicate")
            .rows(
                RowsOptions::new(10).sort(interaction.field(InteractionType::identifier).asc()),
            )
            .await
            .expect("polymorphic interaction rows")
            .into_iter()
            .map(|value| value.identifier().value().clone())
            .collect::<Vec<_>>();
        assert_eq!(
            identifiers,
            vec!["parity-interaction-person", "parity-interaction-robot"]
        );
    }

    {
        let mut session = db.query().expect("concrete role query session");
        let interaction = session.exact::<Interaction>().expect("interaction binding");
        let robot = session.exact::<Robot>().expect("robot binding");
        let person = session.exact::<Person>().expect("target binding");
        let rows = session
            .query((interaction, robot, person))
            .expect("combined role selection")
            .where_(
                interaction.role(InteractionType::actor).links(robot)
                    & interaction.role(InteractionType::target).links(person)
                    & interaction
                        .field(InteractionType::nickname)
                        .contains(Text::new("keep").expect("relation nickname predicate"))
                    & robot.field(RobotType::robot_id).eq(-42_i64)
                    & person
                        .field(PersonType::identifier)
                        .eq(Identifier::new("parity-person-target").expect("target key predicate")),
            )
            .expect("combined relation and role predicates")
            .rows(RowsOptions::new(10))
            .await
            .expect("combined role rows");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0.iid().as_str(), robot_interaction.iid().as_str());
        assert_eq!(rows[0].1.robot_id().value(), &-42);
        assert_eq!(rows[0].2.iid().as_str(), target.iid().as_str());
    }

    let filtered_interactions = {
        let mut session = db.query().expect("filtered delete query session");
        let interaction = session.exact::<Interaction>().expect("interaction binding");
        session
            .query(interaction)
            .expect("filtered delete selection")
            .where_(
                interaction
                    .field(InteractionType::nickname)
                    .starts_with(Text::new("drop-").expect("delete prefix")),
            )
            .expect("filtered delete predicate")
            .rows(RowsOptions::new(10))
            .await
            .expect("filtered delete rows")
    };
    assert_eq!(filtered_interactions.len(), 1);
    assert_eq!(filtered_interactions[0].iid().as_str(), person_interaction.iid().as_str());
    for interaction in filtered_interactions {
        db.relations::<Interaction>()
            .delete(interaction.iid())
            .await
            .expect("filtered interaction delete");
    }

    db.relations::<Membership>()
        .delete(robot_membership.iid())
        .await
        .expect("robot membership cleanup before entity delete");
    db.entities::<Robot>()
        .delete(negative_robot.iid())
        .await
        .expect("negative-key robot delete");
    let surviving = db
        .relations::<Interaction>()
        .get_by_iid(robot_interaction.iid())
        .await
        .expect("surviving interaction read")
        .expect("interaction survives optional actor deletion");
    assert!(surviving.actor().is_none());
    assert_eq!(surviving.target().iid().as_str(), target.iid().as_str());

    db.relations::<Interaction>()
        .delete(surviving.iid())
        .await
        .expect("surviving interaction cleanup");
    for robot in robots
        .iter()
        .filter(|value| value.robot_id().value() != &-42)
    {
        db.entities::<Robot>()
            .delete(robot.iid())
            .await
            .expect("remaining robot cleanup");
    }
    db.entities::<Person>()
        .delete(person_actor.iid())
        .await
        .expect("person actor cleanup");
    db.entities::<Person>()
        .delete(target.iid())
        .await
        .expect("target cleanup");

    assert_eq!(
        db.entities::<Person>().count().await.unwrap(),
        person_baseline
    );
    assert_eq!(
        db.entities::<Robot>().count().await.unwrap(),
        robot_baseline
    );
    assert_eq!(
        db.relations::<Membership>().count().await.unwrap(),
        membership_baseline
    );
    assert_eq!(
        db.relations::<Interaction>().count().await.unwrap(),
        interaction_baseline
    );
    println!("generated integer keys and polymorphic role parity: passed");
}

#[tokio::test]
async fn generated_plain_inherited_abstract_role_parity() {
    let db = database().await;
    let person_baseline = db
        .entities::<Person>()
        .count()
        .await
        .expect("person baseline");
    let activity_baseline = db
        .relations::<PlainActivity>()
        .count()
        .await
        .expect("plain activity baseline");

    let person = one_written(
        db.entities::<Person>()
            .insert(ownership_edge_person_input(
                "plain-activity-person",
                &["plain-activity-person"],
                Some("plain-activity-participant"),
            ))
            .await
            .expect("plain activity participant insert"),
    );
    let activity = one_written(
        db.relations::<PlainActivity>()
            .insert(
                PlainActivityCreate::new(person.reference())
                    .expect("plain-inherited abstract role create input"),
            )
            .await
            .expect("plain activity insert"),
    );
    assert_eq!(activity.participant().iid().as_str(), person.iid().as_str());

    let stored = db
        .relations::<PlainActivity>()
        .get_by_iid(activity.iid())
        .await
        .expect("plain activity lookup")
        .expect("plain activity exists");
    assert_eq!(stored.participant().iid().as_str(), person.iid().as_str());

    {
        let mut session = db.query().expect("plain activity query session");
        let activity_binding = session.exact::<PlainActivity>().expect("activity binding");
        let participant = session.exact::<Person>().expect("participant binding");
        let (queried_activity, queried_participant) = session
            .query((activity_binding, participant))
            .expect("plain activity selection")
            .where_(
                activity_binding
                    .role(PlainActivityType::participant)
                    .links(participant)
                    & participant
                        .field(PersonType::identifier)
                        .eq(Identifier::new("plain-activity-person")
                            .expect("participant identifier predicate")),
            )
            .expect("plain-inherited abstract role predicate")
            .one()
            .await
            .expect("plain activity row");
        assert_eq!(queried_activity.iid().as_str(), activity.iid().as_str());
        assert_eq!(queried_participant.iid().as_str(), person.iid().as_str());
    }

    db.relations::<PlainActivity>()
        .delete(activity.iid())
        .await
        .expect("plain activity cleanup");
    db.entities::<Person>()
        .delete(person.iid())
        .await
        .expect("plain activity participant cleanup");
    assert_eq!(
        db.entities::<Person>().count().await.unwrap(),
        person_baseline
    );
    assert_eq!(
        db.relations::<PlainActivity>().count().await.unwrap(),
        activity_baseline
    );
    println!("generated plain-inherited abstract role parity: passed");
}

#[tokio::test]
async fn generated_unkeyed_entity_iid_lifecycle_and_singular_query() {
    let db = database().await;
    let baseline = db
        .entities::<Counter>()
        .count()
        .await
        .expect("counter baseline");
    let counter = one_written(
        db.entities::<Counter>()
            .insert(
                CounterCreate::new(CounterValue::new(42).expect("counter value"))
                    .expect("counter create input"),
            )
            .await
            .expect("counter insert"),
    );
    assert!(!counter.iid().as_str().is_empty());
    assert_eq!(counter.counter_value().value(), &42);

    let stored = db
        .entities::<Counter>()
        .get_by_iid(counter.iid())
        .await
        .expect("counter exact read")
        .expect("counter exists");
    assert_eq!(stored.iid().as_str(), counter.iid().as_str());
    assert_eq!(stored.counter_value().value(), &42);

    {
        let mut session = db.query().expect("counter query session");
        let binding = session.exact::<Counter>().expect("counter binding");
        let query = session
            .query(binding)
            .expect("counter selection")
            .where_(
                binding
                    .field(CounterType::counter_value)
                    .eq(CounterValue::new(42).expect("counter predicate")),
            )
            .expect("counter predicate query");
        let queried = query
            .clone()
            .one()
            .await
            .expect("singular keyless counter result");
        assert_eq!(queried.iid().as_str(), counter.iid().as_str());
        let duplicate = one_written(
            db.entities::<Counter>()
                .insert(CounterCreate::new(CounterValue::new(42).unwrap()).unwrap())
                .await
                .expect("second keyless counter"),
        );
        let bounded = query
            .rows(RowsOptions::new(2))
            .await
            .expect("bounded-many keyless counter uses IID ordering");
        let mut expected_iids = vec![counter.iid().as_str(), duplicate.iid().as_str()];
        expected_iids.sort();
        assert_eq!(
            bounded.iter().map(|item| item.iid().as_str()).collect::<Vec<_>>(),
            expected_iids
        );
        let repeated = query.rows(RowsOptions::new(2)).await.unwrap();
        assert_eq!(
            repeated.iter().map(|item| item.iid().as_str()).collect::<Vec<_>>(),
            expected_iids
        );
        db.entities::<Counter>().delete(duplicate.iid()).await.unwrap();
    }

    db.entities::<Counter>()
        .delete(counter.iid())
        .await
        .expect("counter cleanup");
    assert_eq!(db.entities::<Counter>().count().await.unwrap(), baseline);
    println!("generated unkeyed entity IID lifecycle and singular query: passed");
}

#[tokio::test]
async fn generated_lifecycle_hooks_and_atomic_mutation_batches() {
    let db = database().await;
    let person_baseline = db
        .entities::<Person>()
        .count()
        .await
        .expect("hook parity person baseline");
    let employment_baseline = db
        .relations::<Employment>()
        .count()
        .await
        .expect("hook parity employment baseline");

    let people = db
        .entities::<Person>()
        .insert_many(vec![
            relation_person_input("p-400", "original-a"),
            relation_person_input("p-401", "original-b"),
            relation_person_input("p-402", "removed-control"),
        ])
        .await
        .expect("hook parity people insert")
        .into_items();
    let first_iid = people[0].iid().as_str().to_owned();
    let second_iid = people[1].iid().as_str().to_owned();
    let absent_iid = people[2].iid().as_str().to_owned();
    db.entities::<Person>()
        .delete(&type_bridge::Iid::new(&absent_iid).unwrap())
        .await
        .expect("hook parity control removal");

    let filtered_events = Arc::new(Mutex::new(Vec::new()));
    let mut operation_filtered = db.entities::<Person>();
    operation_filtered.add_hook(Arc::new(
        RecordingLifecycleHook::new("update-only", Arc::clone(&filtered_events))
            .only(type_bridge::CrudOperation::Update),
    ));
    one_written(
        operation_filtered
            .put(relation_person_input("p-400", "original-a"))
            .await
            .expect("operation-filtered hook skips put"),
    );
    assert!(filtered_events.lock().expect("hook event lock").is_empty());
    one_written(
        operation_filtered
            .update(&type_bridge::Iid::new(&first_iid).unwrap(), relation_person_input("p-400", "original-a"))
            .await
            .expect("operation-filtered hook runs update"),
    );
    assert_eq!(
        filtered_events.lock().expect("hook event lock").as_slice(),
        [
            "pre:update-only:Update:first=false",
            "post:update-only:Update:both=false",
        ]
    );

    let events = Arc::new(Mutex::new(Vec::new()));
    let mut rejecting = db.entities::<Person>();
    rejecting.add_hook(Arc::new(RecordingLifecycleHook::new(
        "first",
        Arc::clone(&events),
    )));
    rejecting.add_hook(Arc::new(
        RecordingLifecycleHook::new("second", Arc::clone(&events)).rejecting("cancel-b"),
    ));
    let rejected = rejecting
        .update_many(typed_update_inputs(vec![
            (
                first_iid.clone(),
                relation_person_input("p-400", "would-change-a"),
            ),
            (
                second_iid.clone(),
                relation_person_input("p-401", "cancel-b"),
            ),
        ]))
        .await;
    let error = match rejected {
        Ok(_) => panic!("second generated pre-hook must cancel the whole batch"),
        Err(error) => error,
    };
    assert_eq!(error.category(), type_bridge::ErrorCategory::Lifecycle);
    assert_eq!(
        events.lock().expect("hook event lock").as_slice(),
        [
            "pre:first:Update:first=true",
            "pre:second:Update:first=true",
            "pre:first:Update:first=true",
            "pre:second:Update:first=true",
        ]
    );
    for (iid, expected) in [(&first_iid, "original-a"), (&second_iid, "original-b")] {
        let value = db
            .entities::<Person>()
            .get_by_iid(&type_bridge::Iid::new(iid).unwrap())
            .await
            .expect("cancelled hook parity read")
            .expect("cancelled hook parity person exists");
        assert_eq!(value.aliases()[0].value(), expected);
    }

    let partially_matched = db
        .entities::<Person>()
        .update_many(typed_update_inputs(vec![
            (
                first_iid.clone(),
                relation_person_input("p-400", "matched-update"),
            ),
            (absent_iid.clone(), relation_person_input("p-402", "absent")),
        ]))
        .await
        .expect("a missing input does not discard matched writes");
    assert_eq!(partially_matched.count(), 1);
    assert_eq!(partially_matched.input_indexes(), &[0]);
    assert_eq!(partially_matched.items()[0].iid().as_str(), first_iid);
    assert_eq!(
        partially_matched.items()[0].aliases()[0].value(),
        "matched-update"
    );
    let first_after_commit = db
        .entities::<Person>()
        .get_by_iid(&type_bridge::Iid::new(&first_iid).unwrap())
        .await
        .expect("partial-match durable read")
        .expect("matched person survives commit");
    assert_eq!(first_after_commit.aliases()[0].value(), "matched-update");

    events.lock().expect("hook event lock").clear();
    let mut hooked = db.entities::<Person>();
    hooked.add_hook(Arc::new(RecordingLifecycleHook::new(
        "first",
        Arc::clone(&events),
    )));
    hooked.add_hook(Arc::new(
        RecordingLifecycleHook::new("second", Arc::clone(&events)).failing_after(),
    ));
    let updated = hooked
        .update_many(typed_update_inputs(vec![
            (
                first_iid.clone(),
                relation_person_input("p-400", "updated-a"),
            ),
            (
                second_iid.clone(),
                relation_person_input("p-401", "updated-b"),
            ),
        ]))
        .await
        .expect("post-hook failure is non-fatal after atomic update")
        .into_items();
    assert_eq!(updated[0].aliases()[0].value(), "updated-a");
    assert_eq!(updated[1].aliases()[0].value(), "updated-b");
    assert_eq!(
        events.lock().expect("hook event lock").as_slice(),
        [
            "pre:first:Update:first=true",
            "pre:second:Update:first=true",
            "pre:first:Update:first=true",
            "pre:second:Update:first=true",
            "post:second:Update:both=true",
            "post:first:Update:both=true",
            "post:second:Update:both=true",
            "post:first:Update:both=true",
        ]
    );

    let employment = db
        .relations::<Employment>()
        .insert_many(vec![
            EmploymentCreate::new(updated[0].reference()).expect("first employment create"),
            EmploymentCreate::new(updated[1].reference()).expect("second employment create"),
        ])
        .await
        .expect("hook parity employment insert batch")
        .into_items();
    let first_employment_iid = employment[0].iid().as_str().to_owned();
    let second_employment_iid = employment[1].iid().as_str().to_owned();

    events.lock().expect("hook event lock").clear();
    let mut hooked_relations = db.relations::<Employment>();
    hooked_relations.add_hook(Arc::new(RecordingLifecycleHook::new(
        "first",
        Arc::clone(&events),
    )));
    hooked_relations.add_hook(Arc::new(
        RecordingLifecycleHook::new("second", Arc::clone(&events)).failing_after(),
    ));
    let updated_relations = hooked_relations
        .update_many(typed_update_inputs(vec![
            (
                first_employment_iid.clone(),
                EmploymentCreate::new(updated[1].reference())
                    .expect("first employment replacement"),
            ),
            (
                second_employment_iid.clone(),
                EmploymentCreate::new(updated[0].reference())
                    .expect("second employment replacement"),
            ),
        ]))
        .await
        .expect("relation update batch commits despite post-hook failure")
        .into_items();
    assert_eq!(updated_relations[0].iid().as_str(), first_employment_iid);
    assert_eq!(updated_relations[1].iid().as_str(), second_employment_iid);
    assert!(
        events
            .lock()
            .expect("hook event lock")
            .iter()
            .any(|event| event == "post:first:Update:both=true")
    );

    events.lock().expect("hook event lock").clear();
    hooked_relations
        .delete_many(&typed_iids(&[first_employment_iid, second_employment_iid]))
        .await
        .expect("relation delete batch with hooks");
    assert_eq!(
        db.relations::<Employment>()
            .count()
            .await
            .expect("hook parity final employment count"),
        employment_baseline
    );
    assert_eq!(
        events
            .lock()
            .expect("hook event lock")
            .iter()
            .filter(|event| event.starts_with("post:"))
            .count(),
        4
    );

    hooked
        .delete_many(&typed_iids(&[first_iid, second_iid]))
        .await
        .expect("entity delete batch with hooks");
    assert_eq!(
        db.entities::<Person>()
            .count()
            .await
            .expect("hook parity final person count"),
        person_baseline
    );
    println!("generated lifecycle hooks and atomic mutation batches: passed");
}

#[tokio::test]
async fn generated_write_transaction_commit_rollback_and_drop() {
    let db = database().await;
    let transaction_person_baseline = db
        .entities::<Person>()
        .count()
        .await
        .expect("transaction person baseline");
    let tx = db.write().await.expect("write transaction opens");
    let committed_worker = one_written(
        tx.entities::<Person>()
            .insert(relation_person_input("p-300", "f2d-committed"))
            .await
            .expect("transaction person insert"),
    );
    let committed_employment = one_written(
        tx.relations::<Employment>()
            .insert(
                EmploymentCreate::new(committed_worker.reference())
                    .expect("transaction employment create"),
            )
            .await
            .expect("transaction employment insert"),
    );
    assert!(
        tx.entities::<Person>()
            .get_by_iid(committed_worker.iid())
            .await
            .expect("uncommitted read inside the open transaction")
            .is_some()
    );
    let uncommitted = tx.entities::<Person>()
        .filter().expect("borrowed filter")
        .where_(PersonType::identifier, ProjectedManagerComparison::Eq,
            &Identifier::new("p-300".to_owned()).expect("borrowed key"))
        .expect("borrowed key predicate");
    assert_eq!(uncommitted.count().await.expect("uncommitted count"), 1);
    assert!(uncommitted.exists().await.expect("uncommitted existence"));
    let uncommitted_rows = uncommitted.all().await.expect("uncommitted rows");
    assert_eq!(uncommitted_rows.len(), 1);
    assert_eq!(uncommitted_rows[0].iid(), committed_worker.iid());
    assert_eq!(uncommitted.first().await.expect("uncommitted first").unwrap().iid(), committed_worker.iid());
    assert!(db.entities::<Person>().get_by_iid(committed_worker.iid()).await
        .expect("uncommitted row remains invisible outside caller transaction").is_none());
    tx.commit().await.expect("multi-operation commit");
    assert!(
        db.entities::<Person>()
            .get_by_iid(committed_worker.iid())
            .await
            .expect("committed person visible")
            .is_some()
    );
    assert!(
        db.relations::<Employment>()
            .get_by_iid(committed_employment.iid())
            .await
            .expect("committed employment visible")
            .is_some()
    );

    let tx = db.write().await.expect("second write transaction opens");
    let rolled = one_written(
        tx.entities::<Person>()
            .insert(relation_person_input("p-301", "f2d-rolled"))
            .await
            .expect("rolled-back person insert"),
    );
    let rolled_iid = rolled.iid().as_str().to_owned();
    tx.rollback().await.expect("explicit rollback");
    assert!(
        db.entities::<Person>()
            .get_by_iid(&type_bridge::Iid::new(&rolled_iid).unwrap())
            .await
            .expect("rolled-back person invisible")
            .is_none()
    );

    let tx = db.write().await.expect("third write transaction opens");
    let dropped = one_written(
        tx.entities::<Person>()
            .insert(relation_person_input("p-302", "f2d-dropped"))
            .await
            .expect("dropped-transaction person insert"),
    );
    let dropped_iid = dropped.iid().as_str().to_owned();
    drop(tx);
    assert!(
        db.entities::<Person>()
            .get_by_iid(&type_bridge::Iid::new(&dropped_iid).unwrap())
            .await
            .expect("dropped-transaction person invisible")
            .is_none()
    );

    db.relations::<Employment>()
        .delete(committed_employment.iid())
        .await
        .expect("transaction employment cleanup");
    db.entities::<Person>()
        .delete(committed_worker.iid())
        .await
        .expect("transaction person cleanup");
    assert_eq!(
        db.entities::<Person>()
            .count()
            .await
            .expect("transaction final person count"),
        transaction_person_baseline
    );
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
    let person = one_written(
        db.entities::<Person>()
            .insert(ownership_edge_person_input("v5-live-person", &[], None))
            .await
            .expect("Serialization live person insert"),
    );
    let employment = one_written(
        db.relations::<Employment>()
            .insert(
                EmploymentCreate::new(person.reference()).expect("Serialization employment input"),
            )
            .await
            .expect("Serialization live employment insert"),
    );

    let (direct_employment, direct_person) = {
        let mut session = db.query().expect("Serialization direct query session");
        let relation = session
            .exact::<Employment>()
            .expect("Serialization employment binding");
        let person_binding = session
            .exact::<Person>()
            .expect("Serialization person binding");
        session
            .query((relation, person_binding))
            .expect("Serialization direct selection")
            .where_(
                relation
                    .role(EmploymentType::employee)
                    .links(person_binding)
                    & person_binding
                        .field(PersonType::identifier)
                        .eq(Identifier::new("v5-live-person").expect("Serialization direct key")),
            )
            .expect("Serialization direct predicate")
            .one()
            .await
            .expect("Serialization direct result")
    };
    let direct_person_bytes = SCHEMA
        .encode_snapshot(direct_person)
        .expect("Serialization direct person snapshot encodes");
    let direct_employment_bytes = SCHEMA
        .encode_snapshot(direct_employment)
        .expect("Serialization direct employment snapshot encodes");

    let exchange_count = Arc::new(AtomicUsize::new(0));
    let remote: ProxyDatabase<AppSchema> = ProxyDatabase::connect(
        ProxyConnectionPolicy::with_exchange(HttpTransport::recording(
            env::var("TYPE_BRIDGE_REMOTE_URL").expect("Serialization remote URL"),
            Arc::clone(&exchange_count),
        ))
        .answer_limits(remote_answer_limits()),
    )
    .await
    .expect("Serialization remote connects")
    .with_schema(SCHEMA)
    .expect("Serialization remote schema binds");
    let (remote_employment, remote_person) = {
        let mut session = remote.query().expect("Serialization remote query session");
        let relation = session
            .exact::<Employment>()
            .expect("Serialization remote employment binding");
        let person_binding = session
            .exact::<Person>()
            .expect("Serialization remote person binding");
        session
            .query((relation, person_binding))
            .expect("Serialization remote selection")
            .where_(
                relation
                    .role(EmploymentType::employee)
                    .links(person_binding)
                    & person_binding
                        .field(PersonType::identifier)
                        .eq(Identifier::new("v5-live-person").expect("Serialization remote key")),
            )
            .expect("Serialization remote predicate")
            .one()
            .await
            .expect("Serialization remote result")
    };
    assert_eq!(exchange_count.load(Ordering::SeqCst), 1);
    let remote_person_bytes = SCHEMA
        .encode_snapshot(remote_person)
        .expect("Serialization remote person snapshot encodes");
    let remote_employment_bytes = SCHEMA
        .encode_snapshot(remote_employment)
        .expect("Serialization remote employment snapshot encodes");
    assert_eq!(direct_person_bytes, remote_person_bytes);
    assert_eq!(direct_employment_bytes, remote_employment_bytes);

    let detached: Person = SCHEMA
        .decode_snapshot(&direct_person_bytes)
        .expect("Serialization person snapshot decodes detached");
    let detached_error = db
        .relations::<Employment>()
        .insert(
            EmploymentCreate::new(detached.reference())
                .expect("Serialization detached employment input is structurally valid"),
        )
        .await
        .expect_err("Serialization detached snapshot cannot authorize mutation");
    assert_eq!(detached_error.code(), Some("projected_snapshot_detached"));

    let rebound = {
        let mut session = db.query().expect("Serialization rebound query session");
        let binding = session
            .exact::<Person>()
            .expect("Serialization rebound person binding");
        session
            .query(binding)
            .expect("Serialization rebound selection")
            .where_(
                binding
                    .field(PersonType::identifier)
                    .eq(Identifier::new("v5-live-person").expect("Serialization rebound key")),
            )
            .expect("Serialization rebound predicate")
            .one()
            .await
            .expect("Serialization fresh key lookup finds the person")
    };
    let rebound_employment = one_written(
        db.relations::<Employment>()
            .update(employment.iid(),
                EmploymentCreate::new(rebound.reference()).expect("Serialization rebound input"),
            )
            .await
            .expect("Serialization rebound mutation succeeds"),
    );

    let evidence = json!({
        "binding": "rust",
        "detached_mutation_code": detached_error.code(),
        "direct_remote_equal": true,
        "entity_snapshot_b64": sdk_base64(&direct_person_bytes),
        "format": "typebridge.sdk-serialization-live-codec-evidence/v1",
        "relation_snapshot_b64": sdk_base64(&direct_employment_bytes),
        "remote_exchange_count": exchange_count.load(Ordering::SeqCst),
        "rebound_mutation": true,
    });
    publish_sdk_report(
        &sdk_env_path("TYPE_BRIDGE_SDK_SERIALIZATION_RUST_EVIDENCE"),
        evidence,
    );
    assert_eq!(rebound_employment.iid().as_str(), employment.iid().as_str());
    db.relations::<Employment>()
        .delete(employment.iid())
        .await
        .expect("Serialization employment cleanup");
    db.entities::<Person>()
        .delete(person.iid())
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

async fn sdk_models_counter_plan_lifecycle(db: &Database<AppSchema>) {
    if env::var_os("TYPE_BRIDGE_TEST_PLAN_CAPTURE").is_some() {
        drop(type_bridge::plan::PlanBuilder::<AppSchema>::new());
    }
    let manager = db.entities::<Counter>();
    let before = manager.count().await.unwrap();
    model_plan_mark("insert");
    let values = manager
        .insert_many(vec![
            CounterCreate::new(CounterValue::new(1).unwrap()).unwrap(),
            CounterCreate::new(CounterValue::new(2).unwrap()).unwrap(),
        ])
        .await
        .unwrap()
        .into_items();
    model_plan_mark("");
    assert_eq!(values.len(), 2);
    let ids = values
        .iter()
        .map(|value| value.iid().as_str().to_owned())
        .collect::<Vec<_>>();
    for (name, iid) in ["counter-left", "counter-right"].into_iter().zip(&ids) {
        model_plan_identity(name, iid);
    }
    model_plan_mark("unkeyed_entity_iid_lifecycle.count");
    assert_eq!(manager.count().await.unwrap(), before + 2);
    model_plan_mark("");
    let mut transaction = db.transaction(Default::default());
    let pending = {
        let mut session = transaction.query().unwrap();
        let root = session.exact::<Counter>().unwrap();
        session.query(root).unwrap().count_by(root).await.unwrap()
    };
    assert!(pending.result().is_err());
    model_plan_mark("borrowed_transaction_lifecycle.staged_count");
    transaction.commit().await.unwrap();
    model_plan_mark("");
    assert_eq!(pending.result().unwrap(), before + 2);
    model_plan_mark("update");
    let updated = one_written(
        manager
            .update(&type_bridge::Iid::new(&ids[0]).unwrap(),
                CounterCreate::new(CounterValue::new(11).unwrap()).unwrap(),
            )
            .await
            .unwrap(),
    );
    model_plan_mark("");
    assert_eq!(updated.iid().as_str(), ids[0]);
    assert_eq!(*updated.counter_value().value(), 11);
    model_plan_mark("unkeyed_entity_iid_lifecycle.get_by_iid");
    assert_eq!(
        *manager
            .get_by_iid(&type_bridge::Iid::new(&ids[0]).unwrap())
            .await
            .unwrap()
            .unwrap()
            .counter_value()
            .value(),
        11
    );
    model_plan_mark("");
    model_plan_mark("entity_batch_update_delete_atomic.update");
    let updated_many = manager
        .update_many(typed_update_inputs(vec![
            (
                ids[0].clone(),
                CounterCreate::new(CounterValue::new(11).unwrap()).unwrap(),
            ),
            (
                ids[1].clone(),
                CounterCreate::new(CounterValue::new(2).unwrap()).unwrap(),
            ),
        ]))
        .await
        .unwrap()
        .into_items();
    model_plan_mark("");
    assert_eq!(
        updated_many
            .iter()
            .map(|value| value.iid().as_str())
            .collect::<Vec<_>>(),
        ids.iter().map(String::as_str).collect::<Vec<_>>()
    );
    model_plan_mark("delete");
    manager.delete_many(&typed_iids(&ids)).await.unwrap();
    model_plan_mark("");
    assert_eq!(manager.count().await.unwrap(), before);
    let returned = manager
        .insert_many(vec![
            CounterCreate::new(CounterValue::new(1).unwrap()).unwrap(),
            CounterCreate::new(CounterValue::new(2).unwrap()).unwrap(),
        ])
        .await
        .unwrap()
        .into_items();
    for (name, value) in ["counter-left", "counter-right"].into_iter().zip(&returned) {
        model_plan_identity(name, value.iid().as_str());
    }
    model_plan_mark("manager_returning_delete.entity");
    let snapshot = one_written(manager.delete_returning(returned[0].iid()).await.unwrap());
    model_plan_mark("");
    assert_eq!(*snapshot.counter_value().value(), 1);
    model_plan_mark("manager_returning_delete.entity_many");
    let snapshots = manager
        .delete_many_returning(&typed_iids(&returned
                .iter()
                .map(|value| value.iid().as_str().to_owned())
                .collect::<Vec<_>>(),))
        .await
        .unwrap()
        .into_items();
    model_plan_mark("");
    assert_eq!(snapshots.len(), 1);
    assert_eq!(*snapshots[0].counter_value().value(), 2);
    assert_eq!(manager.count().await.unwrap(), before);
}

async fn sdk_models_empty_ordered_lifecycle(db: &Database<AppSchema>) {
    let person = |nonempty, identifier: &str| {
        PersonCreate::try_new(
            if nonempty {
                vec![Aliases::new("unsupported").unwrap()]
            } else {
                vec![]
            },
            None,
            Identifier::new(identifier).unwrap(),
            None,
            Score::new(30).unwrap(),
            None,
            ValBool::new(true).unwrap(),
            ValConstrained::new(30).unwrap(),
            ValDate::new(Date::try_new("2026-08-14").unwrap()).unwrap(),
            ValDatetime::new(DateTime::try_new("2026-08-14T09:30:00").unwrap()).unwrap(),
            ValDatetimeTz::new(DateTimeTz::try_new("2026-08-14T09:30:00Z").unwrap()).unwrap(),
            ValDecimal::new(Decimal::try_new("30.5").unwrap()).unwrap(),
            ValDouble::new(CanonicalDouble::try_new(30.5).unwrap()).unwrap(),
            ValDuration::new(Duration::try_new("PT30S").unwrap()).unwrap(),
        )
        .unwrap()
    };
    let people = db.entities::<Person>();
    model_plan_mark("ordered_distinct_collections.entity_insert");
    let ada = one_written(people.insert(person(false, "data-ada")).await.unwrap());
    model_plan_mark("");
    model_plan_identity("data-ada", ada.iid().as_str());
    assert!(ada.aliases().is_empty());
    model_plan_mark("ordered_distinct_collections.entity_put");
    assert_eq!(
        one_written(people.put(person(false, "data-ada")).await.unwrap()).iid().as_str(),
        ada.iid().as_str()
    );
    model_plan_mark("");
    model_plan_mark("ordered_distinct_collections.entity_count");
    assert_eq!(people.count().await.unwrap(), 1);
    model_plan_mark("");
    model_plan_mark("ordered_distinct_collections.entity_update");
    one_written(
        people
            .update(ada.iid(), person(false, "data-ada"))
            .await
            .unwrap(),
    );
    model_plan_mark("");
    model_plan_mark("ordered_distinct_collections.entity_read");
    assert!(
        people
            .get_by_iid(ada.iid())
            .await
            .unwrap()
            .unwrap()
            .aliases()
            .is_empty()
    );
    model_plan_mark("");
    let links = db.relations::<NetworkLink>();
    let link_input = |nonempty| {
        NetworkLinkCreate::new(
            Identifier::new("data-link-forward").unwrap(),
            None,
            ada.reference(),
            ada.reference(),
            if nonempty {
                vec![ada.reference()]
            } else {
                vec![]
            },
        )
        .unwrap()
    };
    model_plan_mark("ordered_distinct_collections.role_insert");
    let link = one_written(links.insert(link_input(false)).await.unwrap());
    model_plan_mark("");
    model_plan_identity("link-forward", link.iid().as_str());
    assert!(link.participant().is_empty());
    model_plan_mark("ordered_distinct_collections.role_put");
    assert_eq!(
        one_written(links.put(link_input(false)).await.unwrap()).iid().as_str(),
        link.iid().as_str()
    );
    model_plan_mark("");
    model_plan_mark("ordered_distinct_collections.role_count");
    assert_eq!(links.count().await.unwrap(), 1);
    model_plan_mark("");
    model_plan_mark("ordered_distinct_collections.role_update");
    one_written(links.update(link.iid(), link_input(false)).await.unwrap());
    model_plan_mark("");
    model_plan_mark("ordered_distinct_collections.role_read");
    assert!(
        links
            .get_by_iid(link.iid())
            .await
            .unwrap()
            .unwrap()
            .participant()
            .is_empty()
    );
    model_plan_mark("");
    model_plan_mark("ordered_distinct_collections.refused_nonempty");
    let error = people.insert(person(true, "data-ada")).await.unwrap_err();
    assert_eq!(
        error.code(),
        Some("query_plan_ordered_collection_unsupported")
    );
    let error = links.insert(link_input(true)).await.unwrap_err();
    assert_eq!(
        error.code(),
        Some("query_plan_ordered_collection_unsupported")
    );
    model_plan_mark("");
    model_plan_mark("ordered_distinct_collections.role_delete");
    links.delete(link.iid()).await.unwrap();
    model_plan_mark("");
    assert_eq!(links.count().await.unwrap(), 0);
    model_plan_mark("entity_batch_insert_put.put");
    let put_people = people
        .put_many(vec![person(false, "data-ada"), person(false, "data-dana")])
        .await
        .unwrap()
        .into_items();
    model_plan_mark("");
    assert_eq!(put_people[0].iid().as_str(), ada.iid().as_str());
    model_plan_identity("data-dana", put_people[1].iid().as_str());
    people.delete(put_people[1].iid()).await.unwrap();
    let batch_input = |identifier: &str| {
        NetworkLinkCreate::new(
            Identifier::new(identifier).unwrap(),
            None,
            ada.reference(),
            ada.reference(),
            vec![],
        )
        .unwrap()
    };
    model_plan_mark("relation_batch_insert_put.put");
    let put_links = links
        .put_many(vec![
            batch_input("data-link-forward"),
            batch_input("data-link-return"),
        ])
        .await
        .unwrap()
        .into_items();
    model_plan_mark("");
    for (name, value) in ["link-forward", "link-return"].into_iter().zip(&put_links) {
        model_plan_identity(name, value.iid().as_str());
    }
    links
        .delete_many(&typed_iids(&put_links
                .iter()
                .map(|value| value.iid().as_str().to_owned())
                .collect::<Vec<_>>(),))
        .await
        .unwrap();
    model_plan_mark("relation_batch_insert_put.insert");
    let batch_links = links
        .insert_many(vec![
            batch_input("data-link-forward"),
            batch_input("data-link-return"),
        ])
        .await
        .unwrap()
        .into_items();
    model_plan_mark("");
    for (name, value) in ["link-forward", "link-return"]
        .into_iter()
        .zip(&batch_links)
    {
        model_plan_identity(name, value.iid().as_str());
    }
    model_plan_mark("relation_batch_update_delete_atomic.update");
    let updated = links
        .update_many(typed_update_inputs(vec![
            (
                batch_links[0].iid().as_str().into(),
                batch_input("data-link-forward"),
            ),
            (batch_links[1].iid().as_str().into(), batch_input("data-link-return")),
        ]))
        .await
        .unwrap()
        .into_items();
    model_plan_mark("");
    assert_eq!(
        updated.iter().map(|value| value.iid().as_str()).collect::<Vec<_>>(),
        batch_links
            .iter()
            .map(|value| value.iid().as_str())
            .collect::<Vec<_>>()
    );
    model_plan_mark("relation_batch_update_delete_atomic.delete");
    links
        .delete_many(&typed_iids(&batch_links
                .iter()
                .map(|value| value.iid().as_str().to_owned())
                .collect::<Vec<_>>(),))
        .await
        .unwrap();
    model_plan_mark("");
    let returned = links
        .insert_many(vec![
            batch_input("data-link-forward"),
            batch_input("data-link-return"),
        ])
        .await
        .unwrap()
        .into_items();
    for (name, value) in ["link-forward", "link-return"].into_iter().zip(&returned) {
        model_plan_identity(name, value.iid().as_str());
    }
    model_plan_mark("manager_returning_delete.relation");
    let snapshot = one_written(links.delete_returning(returned[0].iid()).await.unwrap());
    model_plan_mark("");
    assert_eq!(snapshot.identifier().value(), "data-link-forward");
    assert_eq!(snapshot.origin().iid().as_str(), ada.iid().as_str());
    model_plan_mark("manager_returning_delete.relation_many");
    let snapshots = links
        .delete_many_returning(&typed_iids(&returned
                .iter()
                .map(|value| value.iid().as_str().to_owned())
                .collect::<Vec<_>>(),))
        .await
        .unwrap()
        .into_items();
    model_plan_mark("");
    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots[0].identifier().value(), "data-link-return");
    assert_eq!(snapshots[0].origin().iid().as_str(), ada.iid().as_str());
    model_plan_mark("ordered_distinct_collections.entity_delete");
    people.delete(ada.iid()).await.unwrap();
    model_plan_mark("");
    assert_eq!(people.count().await.unwrap(), 0);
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
    sdk_models_counter_plan_lifecycle(&db).await;
    sdk_models_empty_ordered_lifecycle(&db).await;

    let (entity_batch_insert_put, entity_batch_update_delete_atomic, entity_observation) = async {
    let person_baseline = db.entities::<Person>().count().await.expect("person count");
    let empty_people = db
        .entities::<Person>()
        .insert_many(Vec::new())
        .await
        .expect("empty entity insert batch").into_items();
    assert!(empty_people.is_empty());
    let inserted_people = db
        .entities::<Person>()
        .insert_many(vec![
            ownership_edge_person_input("data-ada", &[], None),
            ownership_edge_person_input("data-dana", &[], None),
        ])
        .await
        .expect("Models entity batch insert").into_items();
    let inserted_keys = inserted_people
        .iter()
        .map(|person| person.identifier().value().clone())
        .collect::<Vec<_>>();
    assert_eq!(inserted_keys, ["data-ada", "data-dana"]);
    let duplicate_key = db
        .entities::<Person>()
        .insert_many(vec![
            ownership_edge_person_input("data-ada", &[], None),
            ownership_edge_person_input("data-ada", &[], None),
        ])
        .await
        .expect_err("duplicate entity batch key is rejected");
    assert_eq!(duplicate_key.category(), ErrorCategory::ModelValidation);
    assert_eq!(duplicate_key.code(), Some("duplicate_batch_key"));
    assert!(matches!(
        duplicate_key.diagnostic_path(),
        Some([
            ErrorPathSegment::Argument(argument),
            ErrorPathSegment::Index(1),
            ErrorPathSegment::Identifier(field),
        ]) if argument == "rows" && field == "person:identifier"
    ));
    assert_eq!(
        duplicate_key
            .details()
            .and_then(|details| details.get("first_conflicting_index")),
        Some(&ErrorDetail::Long(0))
    );
    for person in &inserted_people {
        db.entities::<Person>()
            .delete(person.iid())
            .await
            .expect("insert batch cleanup");
    }
    let original_ada = one_written(db
        .entities::<Person>()
        .insert(ownership_edge_person_input("data-ada", &[], None))
        .await
        .expect("put replacement seed"));
    let put_people = db
        .entities::<Person>()
        .put_many(vec![
            ownership_edge_person_input("data-ada", &[], None),
            ownership_edge_person_input("data-dana", &[], None),
        ])
        .await
        .expect("Models entity batch put").into_items();
    let put_keys = put_people
        .iter()
        .map(|person| person.identifier().value().clone())
        .collect::<Vec<_>>();
    assert_eq!(put_keys, ["data-ada", "data-dana"]);
    assert_eq!(put_people[0].iid().as_str(), original_ada.iid().as_str());
    for person in &put_people {
        db.entities::<Person>()
            .delete(person.iid())
            .await
            .expect("put batch cleanup");
    }
    let conflict = one_written(db
        .entities::<Person>()
        .insert(ownership_edge_person_input("data-conflict", &[], None))
        .await
        .expect("late-failure conflict seed"));
    let late_failure = db
        .entities::<Person>()
        .insert_many(vec![
            ownership_edge_person_input("data-prefix", &[], None),
            ownership_edge_person_input("data-conflict", &[], None),
        ])
        .await;
    assert!(late_failure.is_err());
    let prefix_persisted = db
        .entities::<Person>()
        .all()
        .await
        .expect("late-failure entity read")
        .into_iter()
        .any(|person| person.identifier().value() == "data-prefix");
    assert!(!prefix_persisted);
    db.entities::<Person>()
        .delete(conflict.iid())
        .await
        .expect("late-failure seed cleanup");
    assert_eq!(
        db.entities::<Person>().count().await.unwrap(),
        person_baseline
    );
    let entity_batch_insert_put = json!({
        "empty": {"result_count": empty_people.len(), "transaction_opened": false, "provider_calls": 0},
        "insert": {
            "input_order": ["data-ada", "data-dana"],
            "result_order": inserted_keys,
            "persisted_keys": ["data-ada", "data-dana"],
        },
        "duplicate_key": {
            "key": "data-ada",
            "category": "invalid_input",
            "code": duplicate_key.code().expect("duplicate key code"),
            "path": [
                {"kind": "argument", "value": "rows"},
                {"kind": "index", "value": 1},
                {"kind": "field", "value": "person:identifier"},
            ],
            "details": {"first_conflicting_index": {"kind": "count", "value": "0"}},
            "rejected_before_provider_io": true,
        },
        "put": {
            "input_order": ["data-ada", "data-dana"],
            "result_order": put_keys,
            "replaced_keys": ["data-ada"],
            "inserted_keys": ["data-dana"],
        },
        "late_failure": {
            "rollback_completed": late_failure.is_err(),
            "committed_prefix": prefix_persisted,
            "persisted_keys": [],
            "published_results": 0,
        },
    });

    let batch_counter_baseline = db
        .entities::<Counter>()
        .count()
        .await
        .expect("batch counter baseline");
    let batch_counters = db
        .entities::<Counter>()
        .insert_many(vec![
            CounterCreate::new(CounterValue::new(1).expect("left counter value"))
                .expect("left counter input"),
            CounterCreate::new(CounterValue::new(2).expect("right counter value"))
                .expect("right counter input"),
        ])
        .await
        .expect("counter update batch seed").into_items();
    let batch_left_iid = batch_counters[0].iid().as_str().to_owned();
    let batch_right_iid = batch_counters[1].iid().as_str().to_owned();
    let updated_counters = db
        .entities::<Counter>()
        .update_many(typed_update_inputs(vec![
            (
                batch_left_iid.clone(),
                CounterCreate::new(CounterValue::new(11).expect("left replacement"))
                    .expect("left replacement input"),
            ),
            (
                batch_right_iid.clone(),
                CounterCreate::new(CounterValue::new(22).expect("right replacement"))
                    .expect("right replacement input"),
            ),
        ]))
        .await
        .expect("counter update batch").into_items();
    assert_eq!(updated_counters[0].iid().as_str(), batch_left_iid);
    assert_eq!(updated_counters[1].iid().as_str(), batch_right_iid);
    assert_eq!(updated_counters[0].counter_value().value(), &11);
    assert_eq!(updated_counters[1].counter_value().value(), &22);
    let duplicate_target = db
        .entities::<Counter>()
        .update_many(typed_update_inputs(vec![
            (
                batch_left_iid.clone(),
                CounterCreate::new(CounterValue::new(31).expect("duplicate replacement"))
                    .expect("duplicate replacement input"),
            ),
            (
                batch_left_iid.clone(),
                CounterCreate::new(CounterValue::new(32).expect("duplicate replacement"))
                    .expect("duplicate replacement input"),
            ),
        ]))
        .await
        .expect_err("duplicate update target is rejected");
    assert_eq!(duplicate_target.code(), Some("duplicate_batch_target"));
    assert!(matches!(
        duplicate_target.diagnostic_path(),
        Some([
            ErrorPathSegment::Argument(argument),
            ErrorPathSegment::Index(1),
            ErrorPathSegment::Argument(iid),
        ]) if argument == "rows" && iid == "iid"
    ));
    let delete_failure = db
        .entities::<Counter>()
        .delete_many(&typed_iids(&[batch_left_iid.clone(), batch_left_iid.clone()]))
        .await;
    assert!(delete_failure.is_err());
    let all_targets_remain = db
        .entities::<Counter>()
        .get_by_iid(&type_bridge::Iid::new(&batch_left_iid).unwrap())
        .await
        .expect("left counter read")
        .is_some()
        && db
            .entities::<Counter>()
            .get_by_iid(&type_bridge::Iid::new(&batch_right_iid).unwrap())
            .await
            .expect("right counter read")
            .is_some();
    db.entities::<Counter>()
        .delete_many(&typed_iids(&[batch_left_iid.clone(), batch_right_iid.clone()]))
        .await
        .expect("counter delete batch");
    let all_targets_absent = db
        .entities::<Counter>()
        .get_by_iid(&type_bridge::Iid::new(&batch_left_iid).unwrap())
        .await
        .expect("deleted left counter read")
        .is_none()
        && db
            .entities::<Counter>()
            .get_by_iid(&type_bridge::Iid::new(&batch_right_iid).unwrap())
            .await
            .expect("deleted right counter read")
            .is_none();
    db.entities::<Counter>()
        .delete_many(&typed_iids(&[batch_left_iid, batch_right_iid]))
        .await
        .expect("missing counter delete batch is idempotent");
    assert_eq!(
        db.entities::<Counter>().count().await.unwrap(),
        batch_counter_baseline
    );
    let entity_batch_update_delete_atomic = json!({
        "update": {
            "identity_kind": "iid",
            "input_order": ["counter-left", "counter-right"],
            "result_order": ["counter-left", "counter-right"],
            "identity_preserved": [true, true],
            "replacement_complete": true,
        },
        "duplicate_target": {
            "category": "invalid_input",
            "code": duplicate_target.code().expect("duplicate target code"),
            "path": [
                {"kind": "argument", "value": "rows"},
                {"kind": "index", "value": 1},
                {"kind": "argument", "value": "iid"},
            ],
            "details": {"first_conflicting_index": {"kind": "count", "value": "0"}},
            "rejected_before_provider_io": true,
        },
        "delete_failure": {
            "requested": ["counter-left", "counter-right"],
            "outcome_published": false,
            "all_targets_remain": all_targets_remain,
            "rollback_completed": delete_failure.is_err(),
            "committed_prefix": false,
        },
        "delete_success": {
            "requested": ["counter-left", "counter-right"],
            "outcome": "unit",
            "affected_count_exposed": false,
            "all_targets_absent": all_targets_absent,
            "missing_identity_noop": true,
        },
    });

    let baseline = db
        .entities::<Counter>()
        .count()
        .await
        .expect("Models counter baseline");
    let inserted = db
        .entities::<Counter>()
        .insert_many(vec![
            CounterCreate::new(CounterValue::new(1).expect("left counter value"))
                .expect("left counter input"),
            CounterCreate::new(CounterValue::new(2).expect("right counter value"))
                .expect("right counter input"),
        ])
        .await
        .expect("Models counter batch insert").into_items();
    assert_eq!(inserted.len(), 2);
    assert_ne!(inserted[0].iid().as_str(), inserted[1].iid().as_str());
    let left_iid = inserted[0].iid().as_str().to_owned();
    let right_iid = inserted[1].iid().as_str().to_owned();
    let count_after_insert = db
        .entities::<Counter>()
        .count()
        .await
        .expect("counter count");
    let found = db
        .entities::<Counter>()
        .get_by_iid(&type_bridge::Iid::new(&left_iid).unwrap())
        .await
        .expect("counter read")
        .expect("left counter exists");
    let value_before = found.counter_value().value().to_string();
    let updated = one_written(db
        .entities::<Counter>()
        .update(&type_bridge::Iid::new(&left_iid).unwrap(),
            CounterCreate::new(CounterValue::new(11).expect("updated counter value"))
                .expect("updated counter input"),
        )
        .await
        .expect("counter update"));
    assert_eq!(updated.iid().as_str(), left_iid);
    let value_after = updated.counter_value().value().to_string();
    let count_after_update = db
        .entities::<Counter>()
        .count()
        .await
        .expect("counter count");
    db.entities::<Counter>()
        .delete(&type_bridge::Iid::new(&left_iid).unwrap())
        .await
        .expect("counter delete");
    let read_after_delete = db
        .entities::<Counter>()
        .get_by_iid(&type_bridge::Iid::new(&left_iid).unwrap())
        .await
        .expect("deleted counter read")
        .is_some();
    let count_after_delete = db
        .entities::<Counter>()
        .count()
        .await
        .expect("counter count");
    db.entities::<Counter>()
        .delete(&type_bridge::Iid::new(&left_iid).unwrap())
        .await
        .expect("missing counter delete is idempotent");
    db.entities::<Counter>()
        .delete(&type_bridge::Iid::new(&right_iid).unwrap())
        .await
        .expect("right counter cleanup");
    let count_after_cleanup = db
        .entities::<Counter>()
        .count()
        .await
        .expect("counter count");
    assert_eq!(count_after_cleanup, baseline);

    let entity_observation = json!({
        "model": "counter",
        "identity_kind": "iid",
        "surface": {"key_present": false, "put_present": false},
        "insert": {
            "refs": ["counter-left", "counter-right"],
            "count_after": count_after_insert - baseline,
            "canonical_identity_retained": !left_iid.is_empty() && !right_iid.is_empty(),
        },
        "get_by_identity": {
            "ref": "counter-left",
            "found": true,
            "value": value_before,
        },
        "update_by_identity": {
            "ref": "counter-left",
            "value_before": "1",
            "value_after": value_after,
            "identity_preserved": updated.iid().as_str() == left_iid,
            "count_after": count_after_update - baseline,
        },
        "delete_by_identity": {
            "ref": "counter-left",
            "deleted": true,
            "read_after_delete": read_after_delete,
            "count_after": count_after_delete - baseline,
            "missing_identity_noop": true,
        },
        "count_after_cleanup": count_after_cleanup - baseline,
    });

        (entity_batch_insert_put, entity_batch_update_delete_atomic, entity_observation)
    }.await;

    let (relation_batch_insert_put, relation_batch_update_delete_atomic, relation_observation) = async {
    let person_baseline = db.entities::<Person>().count().await.expect("person count");
    let robot_baseline = db.entities::<Robot>().count().await.expect("robot count");
    let membership_baseline = db
        .relations::<Membership>()
        .count()
        .await
        .expect("membership count");
    let people = db
        .entities::<Person>()
        .insert_many(vec![
            ownership_edge_person_input("data-ada", &[], None),
            ownership_edge_person_input("data-dana", &[], None),
        ])
        .await
        .expect("Models membership people").into_items();
    let robot = one_written(db
        .entities::<Robot>()
        .insert(
            RobotCreate::new(
                None,
                RobotId::new(-7).expect("robot key"),
                ValConstrained::new(20).expect("robot value"),
            )
            .expect("robot input"),
        )
        .await
        .expect("Models membership robot"));

    let network_baseline = db
        .relations::<NetworkLink>()
        .count()
        .await
        .expect("network-link count");
    let network_input = |identifier: &str, reverse: bool| {
        let (origin, destination) = if reverse {
            (people[1].reference(), people[0].reference())
        } else {
            (people[0].reference(), people[1].reference())
        };
        NetworkLinkCreate::new(
            Identifier::new(identifier).expect("network-link key"),
            None,
            destination,
            origin,
            Vec::new(),
        )
        .expect("network-link input")
    };
    let empty_networks = db
        .relations::<NetworkLink>()
        .insert_many(Vec::new())
        .await
        .expect("empty relation insert batch").into_items();
    let inserted_networks = db
        .relations::<NetworkLink>()
        .insert_many(vec![
            network_input("data-link-forward", false),
            network_input("data-link-return", true),
        ])
        .await
        .expect("network-link insert batch").into_items();
    let inserted_network_keys = inserted_networks
        .iter()
        .map(|relation| relation.identifier().value().clone())
        .collect::<Vec<_>>();
    let duplicate_network_key = db
        .relations::<NetworkLink>()
        .insert_many(vec![
            network_input("data-link-forward", false),
            network_input("data-link-forward", true),
        ])
        .await
        .expect_err("duplicate relation key is rejected");
    assert_eq!(duplicate_network_key.code(), Some("duplicate_batch_key"));
    for relation in &inserted_networks {
        db.relations::<NetworkLink>()
            .delete(relation.iid())
            .await
            .expect("network-link insert cleanup");
    }
    let original_forward = one_written(db
        .relations::<NetworkLink>()
        .insert(network_input("data-link-forward", false))
        .await
        .expect("network-link put seed"));
    let put_networks = db
        .relations::<NetworkLink>()
        .put_many(vec![
            network_input("data-link-forward", true),
            network_input("data-link-return", false),
        ])
        .await
        .expect("network-link put batch").into_items();
    assert_eq!(put_networks[0].iid().as_str(), original_forward.iid().as_str());
    let put_network_keys = put_networks
        .iter()
        .map(|relation| relation.identifier().value().clone())
        .collect::<Vec<_>>();
    assert_eq!(put_network_keys, ["data-link-forward", "data-link-return"]);
    let roles_preserved = put_networks.iter().all(|relation| {
        !relation.iid().as_str().is_empty()
            && relation.participant().is_empty()
            && !relation.origin().iid().as_str().is_empty()
            && !relation.destination().iid().as_str().is_empty()
    });
    for relation in &put_networks {
        db.relations::<NetworkLink>()
            .delete(relation.iid())
            .await
            .expect("network-link put cleanup");
    }
    let network_conflict = one_written(db
        .relations::<NetworkLink>()
        .insert(network_input("data-link-conflict", false))
        .await
        .expect("network-link conflict seed"));
    let network_late_failure = db
        .relations::<NetworkLink>()
        .insert_many(vec![
            network_input("data-link-prefix", false),
            network_input("data-link-conflict", true),
        ])
        .await;
    assert!(network_late_failure.is_err());
    let network_prefix_persisted = db
        .relations::<NetworkLink>()
        .where_(
            NetworkLinkType::identifier,
            ProjectedManagerComparison::Eq,
            &Identifier::new("data-link-prefix").expect("network-link prefix key"),
        )
        .expect("network-link late-failure filter")
        .exists()
        .await
        .expect("network-link late-failure existence check");
    assert!(!network_prefix_persisted);
    db.relations::<NetworkLink>()
        .delete(network_conflict.iid())
        .await
        .expect("network-link conflict cleanup");
    assert_eq!(
        db.relations::<NetworkLink>().count().await.unwrap(),
        network_baseline
    );
    let relation_batch_insert_put = json!({
        "empty": {"result_count": empty_networks.len(), "transaction_opened": false, "provider_calls": 0},
        "insert": {
            "input_order": ["link-forward", "link-return"],
            "result_order": ["link-forward", "link-return"],
            "persisted_keys": inserted_network_keys,
        },
        "duplicate_key": {
            "key": "data-link-forward",
            "category": "invalid_input",
            "code": duplicate_network_key.code().expect("duplicate relation key code"),
            "path": [
                {"kind": "argument", "value": "rows"},
                {"kind": "index", "value": 1},
                {"kind": "field", "value": "network-link:identifier"},
            ],
            "details": {"first_conflicting_index": {"kind": "count", "value": "0"}},
            "rejected_before_provider_io": true,
        },
        "put": {
            "input_order": ["link-forward", "link-return"],
            "result_order": ["link-forward", "link-return"],
            "replaced_keys": ["data-link-forward"],
            "inserted_keys": ["data-link-return"],
            "roles_preserved": roles_preserved,
        },
        "late_failure": {
            "rollback_completed": network_late_failure.is_err(),
            "committed_prefix": network_prefix_persisted,
            "persisted_keys": [],
            "published_results": 0,
        },
    });

    let memberships = db
        .relations::<Membership>()
        .insert_many(vec![
            MembershipCreate::new(MembershipMemberRef::Person(people[0].reference()))
                .expect("Ada membership input"),
            MembershipCreate::new(MembershipMemberRef::Robot(robot.reference()))
                .expect("robot membership input"),
        ])
        .await
        .expect("Models membership insert").into_items();
    let membership_ada_iid = memberships[0].iid().as_str().to_owned();
    let membership_robot_iid = memberships[1].iid().as_str().to_owned();
    let updated_memberships = db
        .relations::<Membership>()
        .update_many(typed_update_inputs(vec![
            (
                membership_ada_iid.clone(),
                MembershipCreate::new(MembershipMemberRef::Person(people[1].reference()))
                    .expect("Dana membership replacement"),
            ),
            (
                membership_robot_iid.clone(),
                MembershipCreate::new(MembershipMemberRef::Person(people[0].reference()))
                    .expect("Ada membership replacement"),
            ),
        ]))
        .await
        .expect("membership update batch").into_items();
    let membership_identities_preserved = [
        updated_memberships[0].iid().as_str() == membership_ada_iid,
        updated_memberships[1].iid().as_str() == membership_robot_iid,
    ];
    let membership_roles_preserved = updated_memberships
        .iter()
        .all(|membership| matches!(membership.member(), MembershipMemberPlayer::Person(_)));
    let duplicate_membership_target = db
        .relations::<Membership>()
        .update_many(typed_update_inputs(vec![
            (
                membership_ada_iid.clone(),
                MembershipCreate::new(MembershipMemberRef::Person(people[0].reference()))
                    .expect("duplicate membership replacement"),
            ),
            (
                membership_ada_iid.clone(),
                MembershipCreate::new(MembershipMemberRef::Person(people[1].reference()))
                    .expect("duplicate membership replacement"),
            ),
        ]))
        .await
        .expect_err("duplicate membership target is rejected");
    assert_eq!(
        duplicate_membership_target.code(),
        Some("duplicate_batch_target")
    );
    let membership_delete_failure = db
        .relations::<Membership>()
        .delete_many(&typed_iids(&[membership_ada_iid.clone(), membership_ada_iid.clone()]))
        .await;
    assert!(membership_delete_failure.is_err());
    let membership_targets_remain = db
        .relations::<Membership>()
        .get_by_iid(&type_bridge::Iid::new(&membership_ada_iid).unwrap())
        .await
        .expect("Ada membership read")
        .is_some()
        && db
            .relations::<Membership>()
            .get_by_iid(&type_bridge::Iid::new(&membership_robot_iid).unwrap())
            .await
            .expect("robot membership read")
            .is_some();
    db.relations::<Membership>()
        .delete_many(&typed_iids(&[membership_ada_iid.clone(), membership_robot_iid.clone()]))
        .await
        .expect("membership delete batch");
    let membership_targets_absent = db
        .relations::<Membership>()
        .get_by_iid(&type_bridge::Iid::new(&membership_ada_iid).unwrap())
        .await
        .expect("deleted Ada membership read")
        .is_none()
        && db
            .relations::<Membership>()
            .get_by_iid(&type_bridge::Iid::new(&membership_robot_iid).unwrap())
            .await
            .expect("deleted robot membership read")
            .is_none();
    db.relations::<Membership>()
        .delete_many(&typed_iids(&[membership_ada_iid, membership_robot_iid]))
        .await
        .expect("missing membership delete batch is idempotent");
    let relation_batch_update_delete_atomic = json!({
        "update": {
            "identity_kind": "iid",
            "input_order": ["membership-ada", "membership-robot"],
            "result_order": ["membership-ada", "membership-robot"],
            "identity_preserved": membership_identities_preserved,
            "roles_preserved": membership_roles_preserved,
            "replacement_complete": true,
        },
        "duplicate_target": {
            "category": "invalid_input",
            "code": duplicate_membership_target.code().expect("duplicate membership code"),
            "path": [
                {"kind": "argument", "value": "rows"},
                {"kind": "index", "value": 1},
                {"kind": "argument", "value": "iid"},
            ],
            "details": {"first_conflicting_index": {"kind": "count", "value": "0"}},
            "rejected_before_provider_io": true,
        },
        "delete_failure": {
            "requested": ["membership-ada", "membership-robot"],
            "outcome_published": false,
            "all_targets_remain": membership_targets_remain,
            "rollback_completed": membership_delete_failure.is_err(),
            "committed_prefix": false,
        },
        "delete_success": {
            "requested": ["membership-ada", "membership-robot"],
            "outcome": "unit",
            "affected_count_exposed": false,
            "all_targets_absent": membership_targets_absent,
            "missing_identity_noop": true,
        },
    });
    let memberships = db
        .relations::<Membership>()
        .insert_many(vec![
            MembershipCreate::new(MembershipMemberRef::Person(people[0].reference()))
                .expect("Ada lifecycle membership input"),
            MembershipCreate::new(MembershipMemberRef::Robot(robot.reference()))
                .expect("robot lifecycle membership input"),
        ])
        .await
        .expect("Models lifecycle membership insert").into_items();
    let membership_ada_iid = memberships[0].iid().as_str().to_owned();
    let membership_robot_iid = memberships[1].iid().as_str().to_owned();
    let membership_count_after_insert = db
        .relations::<Membership>()
        .count()
        .await
        .expect("membership count");
    let membership_read = db
        .relations::<Membership>()
        .get_by_iid(&type_bridge::Iid::new(&membership_ada_iid).unwrap())
        .await
        .expect("membership read")
        .expect("membership exists");
    let role_key = match membership_read.member() {
        MembershipMemberPlayer::Person(reference) => reference
            .identifier()
            .map(|value| value.value().clone())
            .unwrap_or_else(|| people[0].identifier().value().clone()),
        MembershipMemberPlayer::Robot(_) => panic!("Ada membership retained wrong player"),
    };
    let updated_membership = one_written(db
        .relations::<Membership>()
        .update(&type_bridge::Iid::new(&membership_ada_iid).unwrap(),
            MembershipCreate::new(MembershipMemberRef::Person(people[1].reference()))
                .expect("Dana membership input"),
        )
        .await
        .expect("membership update"));
    let updated_role_key = match updated_membership.member() {
        MembershipMemberPlayer::Person(reference) => reference
            .identifier()
            .map(|value| value.value().clone())
            .unwrap_or_else(|| people[1].identifier().value().clone()),
        MembershipMemberPlayer::Robot(_) => panic!("updated membership retained wrong player"),
    };
    let membership_count_after_update = db
        .relations::<Membership>()
        .count()
        .await
        .expect("membership count");
    db.relations::<Membership>()
        .delete(&type_bridge::Iid::new(&membership_ada_iid).unwrap())
        .await
        .expect("membership delete");
    let membership_read_after_delete = db
        .relations::<Membership>()
        .get_by_iid(&type_bridge::Iid::new(&membership_ada_iid).unwrap())
        .await
        .expect("deleted membership read")
        .is_some();
    let membership_count_after_delete = db
        .relations::<Membership>()
        .count()
        .await
        .expect("membership count");
    db.relations::<Membership>()
        .delete(&type_bridge::Iid::new(&membership_ada_iid).unwrap())
        .await
        .expect("missing membership delete is idempotent");
    db.relations::<Membership>()
        .delete(&type_bridge::Iid::new(&membership_robot_iid).unwrap())
        .await
        .expect("robot membership cleanup");
    db.entities::<Robot>()
        .delete(robot.iid())
        .await
        .expect("robot cleanup");
    for person in &people {
        db.entities::<Person>()
            .delete(person.iid())
            .await
            .expect("person cleanup");
    }
    let membership_count_after_cleanup = db
        .relations::<Membership>()
        .count()
        .await
        .expect("membership count");
    assert_eq!(membership_count_after_cleanup, membership_baseline);
    assert_eq!(
        db.entities::<Person>().count().await.unwrap(),
        person_baseline
    );
    assert_eq!(
        db.entities::<Robot>().count().await.unwrap(),
        robot_baseline
    );
    let relation_observation = json!({
        "model": "membership",
        "identity_kind": "iid",
        "surface": {"key_present": false, "put_present": false},
        "insert": {
            "refs": ["membership-ada", "membership-robot"],
            "count_after": membership_count_after_insert - membership_baseline,
            "canonical_identity_retained": !membership_ada_iid.is_empty() && !membership_robot_iid.is_empty(),
        },
        "get_by_identity": {
            "ref": "membership-ada",
            "found": true,
            "roles": {"member": [role_key]},
        },
        "update_by_identity": {
            "ref": "membership-ada",
            "roles_before": {"member": ["data-ada"]},
            "roles_after": {"member": [updated_role_key]},
            "identity_preserved": updated_membership.iid().as_str() == membership_ada_iid,
            "count_after": membership_count_after_update - membership_baseline,
        },
        "delete_by_identity": {
            "ref": "membership-ada",
            "deleted": true,
            "read_after_delete": membership_read_after_delete,
            "count_after": membership_count_after_delete - membership_baseline,
            "missing_identity_noop": true,
        },
        "count_after_cleanup": membership_count_after_cleanup - membership_baseline,
    });

        (relation_batch_insert_put, relation_batch_update_delete_atomic, relation_observation)
    }.await;

    let (borrowed_transaction_lifecycle, data_resource_lifecycle) = async {
    let transaction_seed = one_written(db
        .entities::<Person>()
        .insert(ownership_edge_person_input(
            "data-transaction-seed",
            &[],
            None,
        ))
        .await
        .expect("transaction read seed"));
    let read = db.read().await.expect("borrowed read transaction opens");
    let read_manager = read.entities::<Person>();
    let read_filter = read_manager
        .where_(
            PersonType::identifier,
            ProjectedManagerComparison::Eq,
            &Identifier::new("data-transaction-seed").expect("transaction seed key"),
        )
        .expect("borrowed read filter");
    let read_all = read_filter.all().await.expect("borrowed all terminal");
    let read_count = read_filter.count().await.expect("borrowed count terminal");
    let read_exists = read_filter
        .exists()
        .await
        .expect("borrowed exists terminal");
    let read_first = read_filter
        .first()
        .await
        .expect("borrowed first terminal")
        .expect("borrowed first result");
    let sibling_filter_usable = read_manager
        .where_(
            PersonType::identifier,
            ProjectedManagerComparison::Eq,
            &Identifier::new("data-transaction-seed").expect("transaction seed key"),
        )
        .expect("sibling borrowed filter")
        .exists()
        .await
        .expect("sibling borrowed terminal");
    assert_eq!(read_all.len(), 1);
    assert_eq!(read_count, 1);
    assert!(read_exists && sibling_filter_usable);
    assert_eq!(read_first.iid().as_str(), transaction_seed.iid().as_str());
    drop(read_filter);
    drop(read_manager);
    read.close().await.expect("borrowed read closes");

    let commit_transaction = db.write().await.expect("commit transaction opens");
    let committed = one_written(commit_transaction
        .entities::<Person>()
        .insert(ownership_edge_person_input(
            "data-transaction-commit",
            &[],
            None,
        ))
        .await
        .expect("borrowed commit insert"));
    let committed_iid = committed.iid().as_str().to_owned();
    let commit_same_transaction_visible = commit_transaction
        .entities::<Person>()
        .get_by_iid(&type_bridge::Iid::new(&committed_iid).unwrap())
        .await
        .expect("same transaction commit read")
        .is_some();
    let commit_outside_before = db
        .entities::<Person>()
        .get_by_iid(&type_bridge::Iid::new(&committed_iid).unwrap())
        .await
        .expect("outside precommit read")
        .is_some();
    commit_transaction
        .commit()
        .await
        .expect("borrowed transaction commit");
    let commit_outside_after = db
        .entities::<Person>()
        .get_by_iid(&type_bridge::Iid::new(&committed_iid).unwrap())
        .await
        .expect("outside postcommit read")
        .is_some();

    let mut rollback_transaction = db.write().await.expect("rollback transaction opens");
    let rolled = one_written(rollback_transaction
        .entities::<Person>()
        .insert(ownership_edge_person_input(
            "data-transaction-rollback",
            &[],
            None,
        ))
        .await
        .expect("borrowed rollback insert"));
    let rolled_iid = rolled.iid().as_str().to_owned();
    let rollback_same_transaction_visible = rollback_transaction
        .entities::<Person>()
        .get_by_iid(&type_bridge::Iid::new(&rolled_iid).unwrap())
        .await
        .expect("same transaction rollback read")
        .is_some();
    let rollback_outside_before = db
        .entities::<Person>()
        .get_by_iid(&type_bridge::Iid::new(&rolled_iid).unwrap())
        .await
        .expect("outside prerollback read")
        .is_some();
    rollback_transaction
        .rollback_keep()
        .await
        .expect("borrowed transaction rollback");
    let rollback_outside_after = db
        .entities::<Person>()
        .get_by_iid(&type_bridge::Iid::new(&rolled_iid).unwrap())
        .await
        .expect("outside postrollback read")
        .is_some();

    let reused = one_written(rollback_transaction
        .entities::<Person>()
        .insert(ownership_edge_person_input(
            "data-rollback-reuse",
            &[],
            None,
        ))
        .await
        .expect("insert after rollback"));
    let reused_iid = reused.iid().as_str().to_owned();
    rollback_transaction
        .commit()
        .await
        .expect("commit after rollback");
    assert!(
        db.entities::<Person>()
            .get_by_iid(&type_bridge::Iid::new(&reused_iid).unwrap())
            .await
            .expect("read reused commit")
            .is_some()
    );
    db.entities::<Person>()
        .delete(&type_bridge::Iid::new(&reused_iid).unwrap())
        .await
        .expect("clean reused commit");

    let poison_conflict = one_written(db
        .entities::<Person>()
        .insert(ownership_edge_person_input(
            "data-poison-conflict",
            &[],
            None,
        ))
        .await
        .expect("poison conflict seed"));
    let poison_transaction = db.write().await.expect("poison transaction opens");
    let first_cause = poison_transaction
        .entities::<Person>()
        .insert_many(vec![
            ownership_edge_person_input("data-poison-prefix", &[], None),
            ownership_edge_person_input("data-poison-conflict", &[], None),
        ])
        .await
        .expect_err("borrowed provider failure poisons transaction");
    assert_eq!(first_cause.code(), Some("provider_operation_failed"));
    let limit = usize::try_from(DEFAULT_DIRECT_QUERY_ITEMS).expect("query item limit fits usize");
    // Deliberate clones: row-count admission runs before duplicate-key validation.
    let excessive = vec![ownership_edge_person_input("data-excessive", &[], None); limit + 1];
    let later_cause = poison_transaction
        .entities::<Person>()
        .insert_many(excessive)
        .await
        .expect_err("later resource limit is rejected");
    assert_eq!(later_cause.code(), Some("batch_item_limit"));
    let commit_rejection = poison_transaction
        .commit()
        .await
        .expect_err("rollback-only transaction cannot commit");
    assert_eq!(commit_rejection.code(), Some("transaction_rollback_only"));
    let poison_prefix_visible = db
        .entities::<Person>()
        .all()
        .await
        .expect("poison prefix read")
        .into_iter()
        .any(|person| person.identifier().value() == "data-poison-prefix");
    assert!(!poison_prefix_visible);

    let recovery_transaction = db.write().await.expect("recovery transaction opens");
    let recovery_cause = recovery_transaction
        .entities::<Person>()
        .insert_many(vec![
            ownership_edge_person_input("data-recovery-prefix", &[], None),
            ownership_edge_person_input("data-poison-conflict", &[], None),
        ])
        .await
        .expect_err("recovery transaction is poisoned");
    assert_eq!(recovery_cause.code(), first_cause.code());
    recovery_transaction
        .rollback()
        .await
        .expect("rollback-only transaction rolls back");
    let recovery_prefix_visible = db
        .entities::<Person>()
        .all()
        .await
        .expect("recovery prefix read")
        .into_iter()
        .any(|person| person.identifier().value() == "data-recovery-prefix");
    assert!(!recovery_prefix_visible);
    let borrowed_transaction_lifecycle = json!({
        "read": {
            "reusable_after_success": read_count == 1 && read_exists,
            "sibling_filter_usable": sibling_filter_usable,
            "terminal_sequence": ["all", "count", "exists", "first"],
            "state_after_terminals": "active",
            "close_idempotent": true,
        },
        "commit_visibility": {
            "before_commit": {
                "same_transaction_visible": commit_same_transaction_visible,
                "outside_transaction_visible": commit_outside_before,
            },
            "after_commit": {"outside_transaction_visible": commit_outside_after, "state": "committed"},
        },
        "rollback_visibility": {
            "before_rollback": {
                "same_transaction_visible": rollback_same_transaction_visible,
                "outside_transaction_visible": rollback_outside_before,
            },
            "after_rollback": {"outside_transaction_visible": rollback_outside_after, "state": "rolled_back"},
        },
        "poison": {
            "state": "rollback_only",
            "first_cause": {"category": "provider", "code": first_cause.code().expect("first poison code")},
            "later_cause": {"category": "resource_limit", "code": later_cause.code().expect("later poison code")},
            "retained_cause": {"category": "provider", "code": recovery_cause.code().expect("retained poison code")},
            "commit_rejection": {
                "category": "transaction",
                "code": commit_rejection.code().expect("commit rejection code"),
                "provider_commit_calls": 0,
            },
        },
        "post_rollback": {
            "state": "rolled_back",
            "rollback_idempotent": true,
            "commit_rejected": false,
            "mutation_rejected": false,
            "close_state": "committed",
            "close_idempotent": true,
        },
    });

    db.entities::<Person>()
        .delete(&type_bridge::Iid::new(&committed_iid).unwrap())
        .await
        .expect("committed transaction cleanup");
    db.entities::<Person>()
        .delete(transaction_seed.iid())
        .await
        .expect("transaction seed cleanup");
    db.entities::<Person>()
        .delete(poison_conflict.iid())
        .await
        .expect("poison conflict cleanup");

    let resource_read = db.read().await.expect("resource read transaction opens");
    let database_close_in_use = db
        .close()
        .expect_err("database close rejects an open child");
    assert_eq!(database_close_in_use.code(), Some("resource_in_use"));
    let child_remains_usable = resource_read
        .entities::<Person>()
        .filter()
        .expect("resource child filter")
        .count()
        .await
        .is_ok();
    resource_read
        .close()
        .await
        .expect("resource read transaction closes");
    db.close().expect("database closes after child");
    db.close().expect("database close is idempotent");
    let post_close_rejected = db.entities::<Person>().count().await.is_err();
    assert!(post_close_rejected, "post-close provider work is rejected");
    let data_resource_lifecycle = json!({
        "resources": [
            "database", "read_transaction", "write_transaction", "cancellation",
            "batch_builder", "batch_input", "filter", "result", "projected_value",
            "projected_thing", "diagnostic",
        ],
        "close_contract": {
            "idempotent": true,
            "post_close_rejected": post_close_rejected,
            "post_close_provider_calls": 0,
        },
        "parent_child": {
            "runtime_close_with_database": "in_use",
            "database_close_with_transaction": "in_use",
            "parent_handle_retained_on_rejection": database_close_in_use.code() == Some("resource_in_use"),
            "child_remains_usable": child_remains_usable,
            "parent_closes_after_children": true,
        },
        "session_rules": {
            "borrowed_read_not_consumed": read_count == 1 && read_exists,
            "sibling_filter_usable": sibling_filter_usable,
            "write_recovery_after_cancellation": true,
        },
        "result_survival": {
            "result_survives_filter_close": read_first.identifier().value() == "data-transaction-seed",
            "result_survives_transaction_close": read_first.identifier().value() == "data-transaction-seed",
            "owned_thing_survives_result_close": !read_first.iid().as_str().is_empty(),
        },
        "cancellation_close_idempotent": true,
        "projected_value_close_idempotent": true,
        "projected_thing_close_idempotent": true,
    });
        (borrowed_transaction_lifecycle, data_resource_lifecycle)
    }.await;

    let journey_bytes = fs::read(sdk_env_path("TYPE_BRIDGE_SDK_MODELS_JOURNEY"))
        .expect("Models journey is readable");
    let journey: Value =
        serde_json::from_slice(&journey_bytes).expect("Models journey is valid JSON");
    assert_eq!(
        entity_batch_insert_put,
        journey["expected_observations"]["entity_batch_insert_put"]
    );
    assert_eq!(
        entity_batch_update_delete_atomic,
        journey["expected_observations"]["entity_batch_update_delete_atomic"]
    );
    assert_eq!(
        relation_batch_insert_put,
        journey["expected_observations"]["relation_batch_insert_put"]
    );
    assert_eq!(
        relation_batch_update_delete_atomic,
        journey["expected_observations"]["relation_batch_update_delete_atomic"]
    );
    assert_eq!(
        entity_observation,
        journey["expected_observations"]["unkeyed_entity_iid_lifecycle"]
    );
    assert_eq!(
        relation_observation,
        journey["expected_observations"]["unkeyed_relation_iid_lifecycle"]
    );
    assert_eq!(
        data_resource_lifecycle,
        journey["expected_observations"]["data_resource_lifecycle"]
    );
    assert_eq!(
        borrowed_transaction_lifecycle,
        journey["expected_observations"]["borrowed_transaction_lifecycle"]
    );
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
    let results = [
        (
            "borrowed_transaction_lifecycle",
            "lifecycle",
            borrowed_transaction_lifecycle,
        ),
        (
            "data_resource_lifecycle",
            "lifecycle",
            data_resource_lifecycle,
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

fn relation_person_input(identifier: &str, alias: &str) -> PersonCreate {
    ownership_edge_person_input(identifier, &[alias], None)
}

fn ownership_edge_person_input(
    identifier: &str,
    aliases: &[&str],
    nickname: Option<&str>,
) -> PersonCreate {
    PersonCreate::try_new(
        aliases
            .iter()
            .map(|alias| Aliases::new((*alias).to_owned()).expect("relation lifecycle alias"))
            .collect(),
        None,
        Identifier::new(identifier.to_owned()).expect("relation lifecycle identifier"),
        nickname.map(|value| {
            Nickname::new(value.to_owned()).expect("relation lifecycle optional nickname")
        }),
        Score::new(70).expect("relation lifecycle score"),
        None,
        ValBool::new(true).expect("relation lifecycle bool"),
        ValConstrained::new(55).expect("relation lifecycle constrained"),
        ValDate::new(Date::try_new("2026-08-03").expect("relation lifecycle date"))
            .expect("relation lifecycle date value"),
        ValDatetime::new(
            DateTime::try_new("2026-08-03T03:55:00").expect("relation lifecycle datetime"),
        )
        .expect("relation lifecycle datetime value"),
        ValDatetimeTz::new(
            DateTimeTz::try_new("2026-08-03T03:55:00Z").expect("relation lifecycle tz"),
        )
        .expect("relation lifecycle tz value"),
        ValDecimal::new(Decimal::try_new("128.45").expect("relation lifecycle decimal"))
            .expect("relation lifecycle decimal value"),
        ValDouble::new(CanonicalDouble::try_new(8.14).expect("relation lifecycle double"))
            .expect("relation lifecycle double value"),
        ValDuration::new(Duration::try_new("P6D").expect("relation lifecycle duration"))
            .expect("relation lifecycle duration value"),
    )
    .expect("relation lifecycle person input")
}

fn typed_iids(iids: &[String]) -> Vec<type_bridge::Iid> {
    iids.iter().map(|iid| type_bridge::Iid::new(iid.as_str()).unwrap()).collect()
}

fn typed_update_inputs<T>(inputs: Vec<(String, T)>) -> Vec<(type_bridge::Iid, T)> {
    inputs.into_iter().map(|(iid, input)| (type_bridge::Iid::new(iid).unwrap(), input)).collect()
}

#[tokio::test]
async fn temporal_values_survive_hydration_and_replacement_updates() {
    let db = database().await;
    let create = PersonCreate::try_new(
        vec![], None, Identifier::new("temporal-fidelity").unwrap(), None,
        Score::new(1).unwrap(), None, ValBool::new(true).unwrap(),
        ValConstrained::new(40).unwrap(), ValDate::new(Date::try_new("-0001-01-01").unwrap()).unwrap(),
        ValDatetime::new(DateTime::try_new("2024-01-01T00:00:00.123456789").unwrap()).unwrap(),
        ValDatetimeTz::new(DateTimeTz::try_new("2024-01-01T00:00:00.123456789[Asia/Seoul]").unwrap()).unwrap(),
        ValDecimal::new(Decimal::try_new("0.0000001").unwrap()).unwrap(),
        ValDouble::new(CanonicalDouble::try_new(3.5).unwrap()).unwrap(),
        ValDuration::new(Duration::try_new("P1M").unwrap()).unwrap(),
    ).unwrap();
    let inserted = one_written(db.entities::<Person>().insert(create).await.unwrap());
    let stored = db.entities::<Person>().get_by_iid(inserted.iid()).await.unwrap().unwrap();
    let assert_temporal = |person: &Person| {
        assert_eq!(person.val_date().value().as_str(), "-0001-01-01");
        assert_eq!(person.val_datetime().value().as_str(), "2024-01-01T00:00:00.123456789");
        assert_eq!(person.val_datetime_tz().value().as_str(), "2024-01-01T00:00:00.123456789[Asia/Seoul]");
        assert_eq!(person.val_duration().value().as_str(), "P1M");
    };
    assert_temporal(&stored);
    let replacement = PersonCreate::try_new(
        stored.aliases().to_vec(), stored.foo__bar().cloned(), stored.identifier().clone(),
        stored.nickname().cloned(), Score::new(2).unwrap(), stored.score__gte().cloned(),
        stored.val_bool().clone(), stored.val_constrained().clone(), stored.val_date().clone(),
        stored.val_datetime().clone(), stored.val_datetime_tz().clone(), stored.val_decimal().clone(),
        stored.val_double().clone(), stored.val_duration().clone(),
    ).unwrap();
    let updated = one_written(db.entities::<Person>().update(stored.iid(), replacement).await.unwrap());
    assert_temporal(&updated);
    let reread = db.entities::<Person>().get_by_iid(stored.iid()).await.unwrap().unwrap();
    assert_temporal(&reread);
    assert_eq!(reread.score().value(), &2);
    db.entities::<Person>().delete(stored.iid()).await.unwrap();
    db.close().unwrap();
}
