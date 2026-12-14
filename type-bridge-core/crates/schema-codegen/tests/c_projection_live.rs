#![cfg(unix)]

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use type_bridge_contract::codec::to_canonical_json;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::projection::{BindingTarget, CSymbolPrefix, ProjectionConfig};
use type_bridge_contract::schema::DocumentId;
use type_bridge_schema::{
    SchemaDocumentSet, encode_schema_authority, normalize_documents, project, resolve,
};
use type_bridge_schema_codegen::{CEmitter, GeneratedPackage};

mod support;
use support::sdk_profile_matrix::{self, SdkProfile};
use support::{
    Stage as TempDirectory, base64, command_exists, free_port, native_library, repository_root,
    runtime_include, test_build_target, write_package,
};

/// Semantic profiles with measured servers; the matrix keeps its shape for a later line.
const MEASURED_PROFILES: &[&str] = &["typedb-3.13.6/v1"];

const SCHEMA: &str = include_str!("acceptance/schema.yaml");
const PROVIDER_SCHEMA: &str = include_str!("acceptance/provider.tql");
const SETUP: &str = include_str!("c_projection_live/setup.rs");
const SETUP_LOCK: &[u8] = include_bytes!("../../../../tests/support/provider/Cargo.lock");
/// The live consumer: every lane is a step statement.
const CONSUMER_STEPS: &str = include_str!("c_projection_live/consumer_steps.c");
const QUERY_SCHEMA: &str =
    include_str!("../../../../tests/contracts/sdk_conformance/models/schema.yaml");
const QUERY_PROVIDER_SCHEMA: &str =
    include_str!("../../../../tests/contracts/sdk_conformance/models/provider.tql");
const QUERY_PACKAGE: &str = include_str!("c_projection_live/query_package.c");
const QUERY_CONSUMER: &str = include_str!("c_projection_live/query_consumer.c");
/// The Models runtime lanes: a unit without the legacy layers.
const QUERY_STEPS: &str = include_str!("c_projection_live/query_steps.c");
const DATABASE_CREATED_MARKER: &str = "generated C isolated database created";
const SDK_QUERIES_FACT_PREFIX: &str = "TYPE_BRIDGE_C_FACT\t";
const SDK_MANIFEST_PATH: &str = "tests/contracts/sdk_conformance/manifest.json";
const SDK_QUERIES_CATALOG_PATH: &str = "tests/contracts/sdk_conformance/queries/catalog.json";
const SDK_SCHEMA_PATH: &str = "type-bridge-core/crates/schema-codegen/tests/acceptance/schema.yaml";
const SDK_PROVIDER_SCHEMA_PATH: &str =
    "type-bridge-core/crates/schema-codegen/tests/acceptance/provider.tql";
const SDK_QUERIES_SELECTED_PROOFS: [(&str, &str, &str); 33] = [
    (
        "sdk.crud.entity-single",
        "direct_runtime",
        "entity_lifecycle",
    ),
    (
        "sdk.crud.relation-single",
        "direct_runtime",
        "relation_lifecycle",
    ),
    (
        "sdk.diagnostic.all-workflows",
        "diagnostic",
        "structured_query_diagnostic",
    ),
    (
        "sdk.diagnostic.remote-structured",
        "diagnostic",
        "remote_structured_diagnostic",
    ),
    (
        "sdk.model.values-and-references",
        "direct_runtime",
        "model_values_and_references",
    ),
    (
        "sdk.model.values-and-references",
        "remote_runtime",
        "model_values_and_references",
    ),
    (
        "sdk.query.exact-subtypes",
        "direct_runtime",
        "exact_subtypes",
    ),
    (
        "sdk.query.exact-subtypes",
        "remote_runtime",
        "exact_subtypes",
    ),
    ("sdk.query.owner-iid-set", "direct_runtime", "owner_iid_set"),
    ("sdk.query.owner-iid-set", "remote_runtime", "owner_iid_set"),
    (
        "sdk.query.reducers-direct",
        "direct_runtime",
        "grouped_reducer",
    ),
    (
        "sdk.query.reducers-remote",
        "remote_runtime",
        "grouped_reducer",
    ),
    (
        "sdk.query.remote-hydration",
        "direct_runtime",
        "hydrated_result",
    ),
    (
        "sdk.query.remote-hydration",
        "remote_runtime",
        "hydrated_result",
    ),
    (
        "sdk.query.remote-one-exchange",
        "remote_runtime",
        "remote_one_exchange",
    ),
    ("sdk.query.roles", "direct_runtime", "roles"),
    ("sdk.query.roles", "remote_runtime", "roles"),
    (
        "sdk.query.scalar-boolean-predicates",
        "direct_runtime",
        "scalar_boolean",
    ),
    (
        "sdk.query.scalar-boolean-predicates",
        "remote_runtime",
        "scalar_boolean",
    ),
    (
        "sdk.query.schema-function",
        "direct_runtime",
        "schema_function",
    ),
    (
        "sdk.query.schema-function",
        "remote_runtime",
        "schema_function",
    ),
    (
        "sdk.query.selection-shapes",
        "direct_runtime",
        "selection_shapes",
    ),
    (
        "sdk.query.selection-shapes",
        "remote_runtime",
        "selection_shapes",
    ),
    ("sdk.query.terminals", "direct_runtime", "terminals"),
    ("sdk.query.terminals", "remote_runtime", "terminals"),
    ("sdk.query.topology", "direct_runtime", "topology"),
    ("sdk.query.topology", "remote_runtime", "topology"),
    (
        "sdk.runtime.cancellation",
        "direct_runtime",
        "cancellation_direct",
    ),
    (
        "sdk.runtime.cancellation",
        "remote_runtime",
        "cancellation_remote",
    ),
    (
        "sdk.runtime.timeout-resource-limits",
        "direct_runtime",
        "resource_limits",
    ),
    (
        "sdk.runtime.timeout-resource-limits",
        "remote_runtime",
        "resource_limits",
    ),
    (
        "sdk.value.scalar-domain-comparison",
        "direct_runtime",
        "scalar_domain",
    ),
    (
        "sdk.value.scalar-domain-comparison",
        "remote_runtime",
        "scalar_domain",
    ),
];
const SDK_QUERIES_LIVE_LANES: [(&str, &str); 30] = [
    ("entity_lifecycle", "direct_runtime"),
    ("relation_lifecycle", "direct_runtime"),
    ("structured_query_diagnostic", "diagnostic"),
    ("model_values_and_references", "direct_runtime"),
    ("model_values_and_references", "remote_runtime"),
    ("exact_subtypes", "direct_runtime"),
    ("exact_subtypes", "remote_runtime"),
    ("owner_iid_set", "direct_runtime"),
    ("owner_iid_set", "remote_runtime"),
    ("grouped_reducer", "direct_runtime"),
    ("grouped_reducer", "remote_runtime"),
    ("hydrated_result", "direct_runtime"),
    ("hydrated_result", "remote_runtime"),
    ("remote_one_exchange", "remote_runtime"),
    ("roles", "direct_runtime"),
    ("roles", "remote_runtime"),
    ("scalar_boolean", "direct_runtime"),
    ("scalar_boolean", "remote_runtime"),
    ("schema_function", "direct_runtime"),
    ("schema_function", "remote_runtime"),
    ("selection_shapes", "direct_runtime"),
    ("selection_shapes", "remote_runtime"),
    ("terminals", "direct_runtime"),
    ("terminals", "remote_runtime"),
    ("topology", "direct_runtime"),
    ("topology", "remote_runtime"),
    ("resource_limits", "direct_runtime"),
    ("resource_limits", "remote_runtime"),
    ("scalar_domain", "direct_runtime"),
    ("scalar_domain", "remote_runtime"),
];
const SDK_QUERIES_MANIFEST_TRANSITION_CASES: [&str; 17] = [
    "sdk.model.values-and-references",
    "sdk.crud.entity-single",
    "sdk.crud.relation-single",
    "sdk.query.owner-iid-set",
    "sdk.query.exact-subtypes",
    "sdk.query.scalar-boolean-predicates",
    "sdk.query.roles",
    "sdk.query.topology",
    "sdk.query.selection-shapes",
    "sdk.query.terminals",
    "sdk.query.reducers-direct",
    "sdk.query.remote-one-exchange",
    "sdk.query.remote-hydration",
    "sdk.diagnostic.remote-structured",
    "sdk.value.scalar-domain-comparison",
    "sdk.query.reducers-remote",
    "sdk.query.schema-function",
];

static TEMP_DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn emitted_package() -> GeneratedPackage {
    emitted_package_authority_and_fingerprints(support::TEST_PROFILE).0
}

fn emitted_package_authority_and_fingerprints(
    semantic_profile: &str,
) -> (GeneratedPackage, Vec<u8>, Value, Value) {
    let emitter = CEmitter::new();
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("c-projection-live.yaml").expect("document ID is valid"),
        SCHEMA,
    )])
    .expect("shared acceptance schema parses");
    let declared = normalize_documents(&documents).expect("shared acceptance schema normalizes");
    let profile = SemanticProfileId::new(semantic_profile).expect("live profile is valid");
    let resolved = resolve(&declared, &profile).expect("shared acceptance schema resolves");
    let resources = emitter
        .code_resources_for(&resolved)
        .expect("C resources hash");
    let projection = project(
        &resolved,
        BindingTarget::C,
        &ProjectionConfig::c(CSymbolPrefix::new("fixture").expect("fixture prefix is valid")),
        &emitter.generator_handlers_for(&resolved),
        &resources,
    )
    .expect("shared acceptance schema projects to C");
    let authority =
        support::authority_for_declared(&declared, support::TEST_SCOPE, semantic_profile);
    let authority_bytes = encode_schema_authority(&authority);
    let semantic_fingerprint = serde_json::to_value(projection.semantic_fingerprint())
        .expect("C semantic fingerprint serializes");
    let projection_fingerprint = serde_json::to_value(projection.projection_fingerprint())
        .expect("C projection fingerprint serializes");
    let package = emitter
        .emit(&projection, &authority)
        .expect("shared acceptance C package emits");
    (
        package,
        authority_bytes,
        semantic_fingerprint,
        projection_fingerprint,
    )
}

fn emitted_query_package(semantic_profile: &str) -> GeneratedPackage {
    emitted_query_package_and_authority(semantic_profile).0
}

fn emitted_query_package_and_authority(semantic_profile: &str) -> (GeneratedPackage, Vec<u8>) {
    let emitter = CEmitter::new();
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("models.yaml").expect("Models document ID is valid"),
        QUERY_SCHEMA,
    )])
    .expect("exact Models schema parses");
    let declared = normalize_documents(&documents).expect("exact Models schema normalizes");
    let profile = SemanticProfileId::new(semantic_profile).expect("live profile is valid");
    let resolved = resolve(&declared, &profile).expect("exact Models schema resolves");
    let resources = emitter
        .code_resources_for(&resolved)
        .expect("ordered C resources hash");
    let projection = project(
        &resolved,
        BindingTarget::C,
        &ProjectionConfig::c(CSymbolPrefix::new("fixture").expect("fixture prefix is valid")),
        &emitter.generator_handlers_for(&resolved),
        &resources,
    )
    .expect("exact Models schema projects to ordered C");
    let authority =
        support::authority_for_declared(&declared, support::TEST_SCOPE, semantic_profile);
    let authority_bytes = encode_schema_authority(&authority);
    let package = emitter
        .emit(&projection, &authority)
        .expect("exact Models ordered C package emits");
    (package, authority_bytes)
}

fn sdk_models_fingerprints(semantic_profile: &str) -> (Value, Value) {
    let emitter = CEmitter::new();
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("models.yaml").expect("Models document ID is valid"),
        QUERY_SCHEMA,
    )])
    .expect("exact Models schema parses");
    let declared = normalize_documents(&documents).expect("exact Models schema normalizes");
    let profile = SemanticProfileId::new(semantic_profile).expect("live profile is valid");
    let resolved = resolve(&declared, &profile).expect("exact Models schema resolves");
    let resources = emitter
        .code_resources_for(&resolved)
        .expect("ordered C resources hash");
    let projection = project(
        &resolved,
        BindingTarget::C,
        &ProjectionConfig::c(CSymbolPrefix::new("fixture").expect("fixture prefix is valid")),
        &emitter.generator_handlers_for(&resolved),
        &resources,
    )
    .expect("exact Models schema projects to ordered C");
    (
        serde_json::to_value(projection.semantic_fingerprint())
            .expect("staged semantic fingerprint serializes"),
        serde_json::to_value(projection.projection_fingerprint())
            .expect("staged C projection fingerprint serializes"),
    )
}

/// The profile's matrix fingerprints, once this build is shown to reproduce
/// them; reports carry the matrix entry, never the catalog's top level.
fn matrix_fingerprints(
    profile: &SdkProfile,
    semantic: &Value,
    projection: &Value,
) -> (Value, Value) {
    let expected = &profile.expected_fingerprints;
    assert_eq!(
        &expected["semantic"], semantic,
        "C live semantic fingerprint differs from the {} matrix entry",
        profile.semantic_profile
    );
    assert_eq!(
        &expected["projections"]["c"], projection,
        "C live projection fingerprint differs from the {} matrix entry",
        profile.semantic_profile
    );
    (
        expected["semantic"].clone(),
        expected["projections"]["c"].clone(),
    )
}

/// The Models lanes the C step consumer measures, with their proof kinds.
const SDK_MODELS_C_LANES: [(&str, &str); 7] = [
    ("borrowed_transaction_lifecycle", "lifecycle"),
    ("entity_batch_insert_put", "direct_runtime"),
    ("entity_batch_update_delete_atomic", "direct_runtime"),
    ("relation_batch_insert_put", "direct_runtime"),
    ("relation_batch_update_delete_atomic", "direct_runtime"),
    ("unkeyed_entity_iid_lifecycle", "direct_runtime"),
    ("unkeyed_relation_iid_lifecycle", "direct_runtime"),
];

/// The Models journey's expected observations less C's binding gaps.
fn sdk_models_c_expected() -> serde_json::Map<String, Value> {
    let journey: Value = serde_json::from_slice(
        &fs::read(repository_root().join("tests/contracts/sdk_conformance/models/journey.json"))
            .expect("Models journey reads"),
    )
    .expect("Models journey parses");
    let mut expected = journey["expected_observations"]
        .as_object()
        .expect("Models expected observations are an object")
        .clone();
    for gap in journey["binding_gaps"]
        .as_array()
        .expect("Models binding gaps are an array")
    {
        if !gap["bindings"]
            .as_array()
            .expect("gap bindings are an array")
            .iter()
            .any(|binding| binding == "c")
        {
            continue;
        }
        let observation = expected
            .get_mut(
                gap["observation_ref"]
                    .as_str()
                    .expect("gap names an observation"),
            )
            .expect("a gap names a journey observation");
        match gap["path"]
            .as_str()
            .expect("gap path is text")
            .rsplit_once('/')
        {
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

/// The Models observations the C step consumer printed, one per lane.
fn sdk_models_c_facts(stdout: &str) -> BTreeMap<(String, String), Value> {
    let mut observations = BTreeMap::new();
    for line in stdout.lines() {
        let Some(payload) = line.strip_prefix(SDK_QUERIES_FACT_PREFIX) else {
            continue;
        };
        let mut fields = payload.splitn(3, '\t');
        let lane = (
            fields
                .next()
                .expect("fact names its observation")
                .to_owned(),
            fields.next().expect("fact names its proof kind").to_owned(),
        );
        let observation: Value = serde_json::from_str(fields.next().expect("fact holds JSON"))
            .unwrap_or_else(|error| panic!("C Models fact {lane:?} is invalid JSON: {error}"));
        assert!(
            observations.insert(lane.clone(), observation).is_none(),
            "C Models consumer printed {lane:?} twice"
        );
    }
    assert_eq!(
        observations
            .keys()
            .map(|(observation, proof)| (observation.as_str(), proof.as_str()))
            .collect::<Vec<_>>(),
        SDK_MODELS_C_LANES.to_vec(),
        "C Models consumer measures every lane once"
    );
    observations
}

fn publish_sdk_models_c_live_supplement(
    profile: &SdkProfile,
    observations: &BTreeMap<(String, String), Value>,
) {
    let Some(destination) = env::var_os("TYPE_BRIDGE_SDK_MODELS_C_SUPPLEMENT") else {
        return;
    };
    let destination = PathBuf::from(destination);
    assert!(destination.is_absolute() && !destination.exists());
    let (semantic, projection) = sdk_models_fingerprints(&profile.semantic_profile);
    let (semantic_fingerprint, projection_fingerprint) =
        matrix_fingerprints(profile, &semantic, &projection);
    let supplement = json!({
        "binding": "c",
        "format": "typebridge.sdk-models-live-supplement/v1",
        "producer": "type-bridge-c.sdk-models-data-model-runtime-live",
        "projection_fingerprint": projection_fingerprint,
        "results": observations.iter().map(|((observation_ref, proof_kind), observation)| json!({
            "observation": observation,
            "observation_ref": observation_ref,
            "outcome": "passed",
            "proof_kind": proof_kind,
        })).collect::<Vec<_>>(),
        "semantic_fingerprint": semantic_fingerprint,
        "semantic_profile": profile.semantic_profile,
    });
    let mut bytes = to_canonical_json(&supplement).expect("C staged live supplement canonicalizes");
    bytes.push(b'\n');
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .expect("C staged live supplement destination creates once");
    output
        .write_all(&bytes)
        .expect("C staged live supplement writes");
    output
        .sync_all()
        .expect("C staged live supplement is durable");
}

fn c_compilers() -> Vec<&'static str> {
    ["gcc", "clang"]
        .into_iter()
        .filter(|compiler| command_exists(compiler))
        .collect()
}

fn cpp_compilers() -> Vec<&'static str> {
    ["g++", "clang++"]
        .into_iter()
        .filter(|compiler| command_exists(compiler))
        .collect()
}

/// Regenerate evidence from the same native emitter used by live consumers.
#[test]
#[ignore = "invoked by scripts/ci/refresh_c_projection_fingerprints.py"]
fn produce_c_projection_fingerprints() {
    let destination = env::var_os("TYPE_BRIDGE_C_PROJECTION_FINGERPRINT_OUTPUT")
        .expect("the refresh tool supplies an output path");
    let mut profiles = serde_json::Map::new();
    for profile in MEASURED_PROFILES.iter().copied() {
        let (_, _, query_semantic, queries) = emitted_package_authority_and_fingerprints(profile);
        let (model_semantic, models) = sdk_models_fingerprints(profile);
        profiles.insert(
            profile.to_owned(),
            json!({
                "queries": {"semantic": query_semantic, "c": queries},
                "models": {"semantic": model_semantic, "c": models},
            }),
        );
    }
    fs::write(destination, serde_json::to_vec_pretty(&profiles).unwrap()).unwrap();
}

#[test]
fn c_projection_fingerprints_match_each_committed_profile() {
    let mut actual = serde_json::Map::new();
    let mut expected = serde_json::Map::new();
    for profile in MEASURED_PROFILES.iter().copied() {
        let (_, _, _, queries) = emitted_package_authority_and_fingerprints(profile);
        let (_, models) = sdk_models_fingerprints(profile);
        actual.insert(
            profile.to_owned(),
            json!({"queries": queries, "models": models}),
        );
        expected.insert(profile.to_owned(), json!({
            "queries": sdk_profile_matrix::select_from(&repository_root(), "queries", profile).expected_fingerprints["projections"]["c"],
            "models": sdk_profile_matrix::select_from(&repository_root(), "models", profile).expected_fingerprints["projections"]["c"],
        }));
    }
    assert_eq!(
        actual,
        expected,
        "actual C projection fingerprints: {}",
        Value::Object(actual.clone())
    );
}

#[test]
fn exact_live_consumer_is_strict_c17_against_the_shared_generated_schema() {
    let compilers = c_compilers();
    assert!(!compilers.is_empty(), "GCC or Clang is required");
    let stage = TempDirectory::new();
    write_package(&emitted_package(), stage.path());
    let consumer_steps = stage.path().join("consumer_steps.c");
    fs::write(&consumer_steps, CONSUMER_STEPS).expect("generated C step consumer is staged");
    for compiler in compilers {
        let output = Command::new(compiler)
            .args([
                "-std=c17",
                "-O2",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-pedantic-errors",
                "-fsyntax-only",
            ])
            .arg("-I")
            .arg(runtime_include())
            .arg("-I")
            .arg(stage.path().join("include"))
            .arg(stage.path().join("src/models.c"))
            .arg(&consumer_steps)
            .output()
            .unwrap_or_else(|error| panic!("failed to launch {compiler}: {error}"));
        assert!(
            output.status.success(),
            "{compiler} rejected the exact generated C17 live consumer:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }
}

#[test]
fn query_successor_consumers_compile_as_strict_c17_and_cpp17() {
    let c_compilers = c_compilers();
    let cpp_compilers = cpp_compilers();
    assert!(!c_compilers.is_empty(), "GCC or Clang is required");
    assert!(
        !cpp_compilers.is_empty(),
        "G++ or Clang++ is required for generated C++17 checks"
    );
    let stage = TempDirectory::new();
    write_package(&emitted_query_package(support::TEST_PROFILE), stage.path());
    let consumer_steps = stage.path().join("consumer_steps.c");
    fs::write(&consumer_steps, CONSUMER_STEPS).expect("full C step consumer is staged");
    for compiler in &c_compilers {
        let output = Command::new(compiler)
            .args([
                "-std=c17",
                "-O2",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-pedantic-errors",
                "-DTYPE_BRIDGE_SDK_SERIALIZATION_C_CODEC",
                "-fsyntax-only",
            ])
            .arg("-I")
            .arg(runtime_include())
            .arg("-I")
            .arg(stage.path().join("include"))
            .arg(stage.path().join("src/models.c"))
            .arg(&consumer_steps)
            .output()
            .unwrap_or_else(|error| panic!("failed to launch {compiler}: {error}"));
        assert!(
            output.status.success(),
            "{compiler} rejected the full ordered generated C17 consumer:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }
    let package_source = stage.path().join("query_package.c");
    let c_source = stage.path().join("query_consumer.c");
    let cpp_source = stage.path().join("query_consumer.cpp");
    let c_steps = stage.path().join("query_steps.c");
    let cpp_steps = stage.path().join("query_steps.cpp");
    fs::write(&package_source, QUERY_PACKAGE).expect("Query package shim is staged");
    fs::write(&c_source, QUERY_CONSUMER).expect("Query C17 consumer is staged");
    fs::write(&cpp_source, QUERY_CONSUMER).expect("Query C++17 consumer is staged");
    fs::write(&c_steps, QUERY_STEPS).expect("Query C17 step lanes are staged");
    fs::write(&cpp_steps, QUERY_STEPS).expect("Query C++17 step lanes are staged");

    // The package shim compiles the generated source with the legacy layers;
    // query_consumer.c defines them for itself and query_steps.c has none.
    for compiler in c_compilers {
        for (source, output, legacy) in [
            (
                &package_source,
                stage.path().join(format!("query-package-{compiler}.o")),
                true,
            ),
            (
                &c_source,
                stage.path().join(format!("query-consumer-{compiler}.o")),
                false,
            ),
            (
                &c_steps,
                stage.path().join(format!("query-steps-{compiler}.o")),
                false,
            ),
        ] {
            let compiled = Command::new(compiler)
                .args(legacy.then_some("-DTYPE_BRIDGE_C_LEGACY_V2"))
                .args([
                    "-std=c17",
                    "-O2",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-pedantic-errors",
                    "-c",
                ])
                .arg("-I")
                .arg(runtime_include())
                .arg("-I")
                .arg(stage.path().join("include"))
                .arg("-I")
                .arg(stage.path())
                .arg(source)
                .arg("-o")
                .arg(output)
                .output()
                .unwrap_or_else(|error| panic!("failed to launch {compiler}: {error}"));
            assert!(
                compiled.status.success(),
                "{compiler} rejected a strict Query C17 source:\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&compiled.stdout),
                String::from_utf8_lossy(&compiled.stderr),
            );
        }
    }
    for compiler in cpp_compilers {
        for (source, name) in [(&cpp_source, "consumer"), (&cpp_steps, "steps")] {
            let compiled = Command::new(compiler)
                .args([
                    "-std=c++17",
                    "-O2",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-pedantic-errors",
                    "-c",
                ])
                .arg("-I")
                .arg(runtime_include())
                .arg("-I")
                .arg(stage.path().join("include"))
                .arg(source)
                .arg("-o")
                .arg(stage.path().join(format!("query-{name}-{compiler}.o")))
                .output()
                .unwrap_or_else(|error| panic!("failed to launch {compiler}: {error}"));
            assert!(
                compiled.status.success(),
                "{compiler} rejected the strict Query C++17 {name}:\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&compiled.stdout),
                String::from_utf8_lossy(&compiled.stderr),
            );
        }
    }
}

fn required_live_environment(name: &str) -> String {
    match env::var(name) {
        Ok(value) if !value.is_empty() => value,
        Ok(_) => panic!("{name} must not be empty for exact generated C acceptance"),
        Err(env::VarError::NotPresent) => {
            panic!("{name} must be configured for exact generated C acceptance")
        }
        Err(env::VarError::NotUnicode(_)) => {
            panic!("{name} must contain valid UTF-8 for exact generated C acceptance")
        }
    }
}

fn manifest_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "\\\\")
}

fn requested_sdk_queries_report() -> Option<PathBuf> {
    let raw = env::var_os("TYPE_BRIDGE_SDK_QUERIES_REPORT")?;
    let raw = raw
        .into_string()
        .expect("TYPE_BRIDGE_SDK_QUERIES_REPORT must be UTF-8");
    assert!(
        raw.len() <= 4096,
        "TYPE_BRIDGE_SDK_QUERIES_REPORT exceeds 4096 UTF-8 bytes"
    );
    let path = PathBuf::from(raw);
    assert!(
        path.is_absolute(),
        "TYPE_BRIDGE_SDK_QUERIES_REPORT must be an absolute path"
    );
    let parent = path
        .parent()
        .expect("TYPE_BRIDGE_SDK_QUERIES_REPORT must have a parent directory");
    let metadata = fs::symlink_metadata(parent)
        .expect("TYPE_BRIDGE_SDK_QUERIES_REPORT parent must already exist");
    assert!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "TYPE_BRIDGE_SDK_QUERIES_REPORT parent must be a non-symlink directory"
    );
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => panic!("TYPE_BRIDGE_SDK_QUERIES_REPORT target must not already exist"),
        Err(error) => {
            panic!("TYPE_BRIDGE_SDK_QUERIES_REPORT target is not inspectable: {error}")
        }
    }
    Some(path)
}

fn requested_sdk_serialization_evidence() -> Option<PathBuf> {
    let raw = env::var_os("TYPE_BRIDGE_SDK_SERIALIZATION_C_EVIDENCE")?;
    let text = raw
        .to_str()
        .expect("TYPE_BRIDGE_SDK_SERIALIZATION_C_EVIDENCE must be UTF-8");
    assert!(
        !text.is_empty() && text.len() <= 4096,
        "TYPE_BRIDGE_SDK_SERIALIZATION_C_EVIDENCE exceeds its path bound"
    );
    let path = PathBuf::from(text);
    assert!(
        path.is_absolute(),
        "TYPE_BRIDGE_SDK_SERIALIZATION_C_EVIDENCE must be absolute"
    );
    let parent = path
        .parent()
        .expect("TYPE_BRIDGE_SDK_SERIALIZATION_C_EVIDENCE must have a parent");
    let metadata = fs::symlink_metadata(parent)
        .expect("TYPE_BRIDGE_SDK_SERIALIZATION_C_EVIDENCE parent must exist");
    assert!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "TYPE_BRIDGE_SDK_SERIALIZATION_C_EVIDENCE parent must be a non-symlink directory"
    );
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Ok(_) => panic!("TYPE_BRIDGE_SDK_SERIALIZATION_C_EVIDENCE target must not exist"),
        Err(error) => {
            panic!("TYPE_BRIDGE_SDK_SERIALIZATION_C_EVIDENCE is not inspectable: {error}")
        }
    }
    Some(path)
}

fn validated_sdk_queries_proofs(
    root: &Path,
    report: Option<&Path>,
) -> BTreeMap<support::SdkProofLane, Value> {
    let fragments = env::var_os("TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENTS");
    let nonce = env::var_os("TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE");
    match (report, fragments, nonce) {
        (None, None, None) => BTreeMap::new(),
        (None, _, _) => {
            panic!(
                "queries proof inputs are valid only when TYPE_BRIDGE_SDK_QUERIES_REPORT is requested"
            )
        }
        (Some(_), Some(fragments), Some(nonce)) => {
            let nonce = nonce
                .into_string()
                .expect("TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE must be UTF-8");
            let paths = support::sdk_queries_proof_paths(&fragments)
                .expect("TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENTS must be a valid path list");
            support::validate_sdk_queries_proof_fragments_on(
                root,
                "c",
                &support::sdk_profile_matrix::requested("queries").semantic_profile,
                &nonce,
                &paths,
            )
            .expect("C queries proof fragments must validate")
        }
        (Some(_), _, _) => panic!(
            "TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENTS and TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE are both required for a V2 report"
        ),
    }
}

fn parse_sdk_queries_live_facts(
    root: &Path,
    stdout: &str,
) -> BTreeMap<support::SdkProofLane, Value> {
    let expected = SDK_QUERIES_LIVE_LANES
        .into_iter()
        .map(|(observation_ref, proof_kind)| (observation_ref.to_owned(), proof_kind.to_owned()))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        expected.len(),
        SDK_QUERIES_LIVE_LANES.len(),
        "C queries live lane inventory contains a duplicate"
    );
    let mut observations = BTreeMap::new();
    for line in stdout.lines() {
        let Some(payload) = line.strip_prefix(SDK_QUERIES_FACT_PREFIX) else {
            continue;
        };
        let mut fields = payload.split('\t');
        let observation_ref = fields.next().expect("fact observation ref exists");
        let proof_kind = fields.next().expect("fact proof kind exists");
        let raw_observation = fields.next().expect("fact observation JSON exists");
        assert!(
            fields.next().is_none()
                && !observation_ref.is_empty()
                && !proof_kind.is_empty()
                && !raw_observation.is_empty(),
            "C queries fact is malformed: {line:?}"
        );
        let lane = (observation_ref.to_owned(), proof_kind.to_owned());
        assert!(
            expected.contains(&lane),
            "C queries consumer emitted an unexpected lane: {lane:?}"
        );
        let observation: Value = serde_json::from_str(raw_observation)
            .unwrap_or_else(|error| panic!("C queries fact is invalid JSON: {error}"));
        assert!(
            observation.is_object(),
            "C queries fact must be an object: {lane:?}"
        );
        let canonical =
            to_canonical_json(&observation).expect("C queries fact observation canonicalizes");
        assert_eq!(
            canonical,
            raw_observation.as_bytes(),
            "C queries fact must be compact canonical JSON: {lane:?}"
        );
        assert!(
            observations.insert(lane.clone(), observation).is_none(),
            "C queries consumer duplicated a lane: {lane:?}"
        );
    }
    assert_eq!(
        observations.keys().cloned().collect::<BTreeSet<_>>(),
        expected,
        "C queries live fact coverage differs from the frozen lane inventory"
    );

    assert_sdk_queries_observations_match_journey(root, &observations);
    observations
}

/// The journey's expected observations, less the fields C records as gaps.
fn sdk_queries_expected_observations(journey: &Value) -> serde_json::Map<String, Value> {
    let mut expected = journey["expected_observations"]
        .as_object()
        .expect("queries expected observations are an object")
        .clone();
    for gap in journey["binding_gaps"]
        .as_array()
        .expect("queries binding gaps are an array")
    {
        if !gap["bindings"]
            .as_array()
            .expect("gap bindings are an array")
            .iter()
            .any(|binding| binding == "c")
        {
            continue;
        }
        let observation = expected
            .get_mut(
                gap["observation_ref"]
                    .as_str()
                    .expect("gap observation is text"),
            )
            .expect("a gap names a journey observation");
        match gap["path"]
            .as_str()
            .expect("gap path is text")
            .rsplit_once('/')
        {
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

fn assert_sdk_queries_observations_match_journey(
    root: &Path,
    observations: &BTreeMap<support::SdkProofLane, Value>,
) {
    let journey_bytes =
        fs::read(root.join(support::SDK_QUERIES_JOURNEY)).expect("queries journey is readable");
    let journey: Value =
        serde_json::from_slice(&journey_bytes).expect("queries journey is valid JSON");
    let expected_observations = sdk_queries_expected_observations(&journey);
    for ((observation_ref, proof_kind), observation) in observations {
        assert_eq!(
            observation,
            expected_observations
                .get(observation_ref)
                .unwrap_or_else(|| panic!("queries observation is absent: {observation_ref}")),
            "C queries observation diverged: {observation_ref}/{proof_kind}"
        );
    }
}

fn sdk_queries_report_results(
    catalog: &Value,
    observations: &BTreeMap<support::SdkProofLane, Value>,
) -> Vec<Value> {
    let mut capabilities = BTreeMap::new();
    for case in catalog["cases"]
        .as_array()
        .expect("queries catalog cases must be an array")
    {
        let case_id = case["id"]
            .as_str()
            .expect("queries case ID must be text")
            .to_owned();
        let capability_id = case["capability_id"]
            .as_str()
            .expect("queries capability ID must be text")
            .to_owned();
        assert!(
            capabilities.insert(case_id, capability_id).is_none(),
            "queries catalog contains a duplicate case"
        );
    }
    let selected = catalog["selected_proofs"]
        .as_array()
        .expect("queries selected proofs must be an array");
    assert_eq!(selected.len(), 33, "queries report requires 33 proofs");
    let selected_contract = selected
        .iter()
        .map(|proof| {
            (
                proof["case_id"].as_str().expect("selected case ID is text"),
                proof["proof_kind"]
                    .as_str()
                    .expect("selected proof kind is text"),
                proof["observation_ref"]
                    .as_str()
                    .expect("selected observation ref is text"),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        selected_contract, SDK_QUERIES_SELECTED_PROOFS,
        "queries catalog selected proof ledger drifted"
    );
    let mut required = BTreeSet::new();
    let mut rows = Vec::with_capacity(selected.len());
    for proof in selected {
        let case_id = proof["case_id"]
            .as_str()
            .expect("queries selected case ID must be text")
            .to_owned();
        let proof_kind = proof["proof_kind"]
            .as_str()
            .expect("queries selected proof kind must be text")
            .to_owned();
        let observation_ref = proof["observation_ref"]
            .as_str()
            .expect("queries selected observation ref must be text")
            .to_owned();
        let lane = (observation_ref.clone(), proof_kind.clone());
        assert!(
            required.insert(lane.clone()),
            "queries catalog duplicated a selected lane: {lane:?}"
        );
        let capability_id = capabilities
            .get(&case_id)
            .unwrap_or_else(|| panic!("selected queries case is unknown: {case_id}"));
        let observation = observations
            .get(&lane)
            .unwrap_or_else(|| panic!("C observation is absent: {lane:?}"));
        rows.push(serde_json::json!({
            "capability_id": capability_id,
            "case_id": case_id,
            "observation": observation,
            "outcome": "passed",
            "proof_kind": proof_kind,
        }));
    }
    assert_eq!(
        observations.keys().cloned().collect::<BTreeSet<_>>(),
        required,
        "C queries observations differ from the catalog selected lanes"
    );
    assert!(
        rows.windows(2).all(|pair| {
            let left = (
                pair[0]["case_id"].as_str().expect("case ID"),
                pair[0]["proof_kind"].as_str().expect("proof kind"),
            );
            let right = (
                pair[1]["case_id"].as_str().expect("case ID"),
                pair[1]["proof_kind"].as_str().expect("proof kind"),
            );
            left < right
        }),
        "queries selected proofs must be sorted by case and proof kind"
    );
    rows
}

fn build_sdk_queries_report(
    root: &Path,
    profile: &SdkProfile,
    semantic_fingerprint: Value,
    projection_fingerprint: Value,
    observations: &BTreeMap<support::SdkProofLane, Value>,
) -> Value {
    let catalog_bytes =
        fs::read(root.join(SDK_QUERIES_CATALOG_PATH)).expect("queries catalog is readable");
    let catalog: Value =
        serde_json::from_slice(&catalog_bytes).expect("queries catalog is valid JSON");
    assert_eq!(catalog["format"], "typebridge.sdk-queries-catalog/v1");
    assert_eq!(catalog["fixture"]["id"], "queries");
    assert_eq!(catalog["fixture"]["version"], 2);
    assert_eq!(
        catalog["fixture"]["semantic_profile"],
        support::TEST_PROFILE
    );
    assert_eq!(catalog["fixture"]["schema_path"], SDK_SCHEMA_PATH);
    assert_eq!(
        catalog["fixture"]["provider_schema_path"],
        SDK_PROVIDER_SCHEMA_PATH
    );
    assert_eq!(catalog["journey_path"], support::SDK_QUERIES_JOURNEY);
    assert_eq!(catalog["projection_targets"]["c"], "c");
    assert_eq!(
        catalog["manifest_transition_cases"],
        serde_json::json!(SDK_QUERIES_MANIFEST_TRANSITION_CASES),
        "queries manifest transition ledger drifted"
    );
    let (semantic_fingerprint, projection_fingerprint) =
        matrix_fingerprints(profile, &semantic_fingerprint, &projection_fingerprint);
    serde_json::json!({
        "binding": "c",
        "catalog": support::sdk_queries_source_identity(root, SDK_QUERIES_CATALOG_PATH)
            .expect("queries catalog identity is valid"),
        "fixture": {
            "id": "queries",
            "journey": support::sdk_queries_source_identity(root, support::SDK_QUERIES_JOURNEY)
                .expect("queries journey identity is valid"),
            "projection_fingerprint": projection_fingerprint,
            "projection_target": "c",
            "provider_schema": support::sdk_queries_source_identity(root, SDK_PROVIDER_SCHEMA_PATH)
                .expect("queries provider schema identity is valid"),
            "schema": support::sdk_queries_source_identity(root, SDK_SCHEMA_PATH)
                .expect("queries schema identity is valid"),
            "semantic_fingerprint": semantic_fingerprint,
            "semantic_profile": profile.semantic_profile,
            "version": 2,
        },
        "format": "typebridge.sdk-queries-report/v1",
        "manifest": support::sdk_queries_source_identity(root, SDK_MANIFEST_PATH)
            .expect("sdk manifest identity is valid"),
        "results": sdk_queries_report_results(&catalog, observations),
    })
}

fn publish_sdk_queries_report(
    path: &Path,
    root: &Path,
    profile: &SdkProfile,
    semantic_fingerprint: Value,
    projection_fingerprint: Value,
    observations: &BTreeMap<support::SdkProofLane, Value>,
) {
    let report = build_sdk_queries_report(
        root,
        profile,
        semantic_fingerprint,
        projection_fingerprint,
        observations,
    );
    let mut bytes = to_canonical_json(&report).expect("C queries report canonicalizes");
    bytes.push(b'\n');
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .expect("TYPE_BRIDGE_SDK_QUERIES_REPORT must name a UTF-8 file");
    let temporary = path.with_file_name(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        TEMP_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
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
        .expect("C queries temporary report is created without replacement");
    file.write_all(&bytes)
        .expect("C queries temporary report is written");
    file.sync_all()
        .expect("C queries temporary report is synchronized");
    drop(file);
    fs::hard_link(&temporary, path)
        .expect("C queries report is atomically published without replacement");
    fs::remove_file(&temporary).expect("C queries temporary link is removed");
    drop(temporary_guard);
    let metadata = fs::symlink_metadata(path).expect("C queries report is inspectable");
    assert!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "C queries report must be a regular non-symlink file"
    );
}

fn publish_sdk_serialization_evidence(path: &Path, report: &Value) {
    let mut bytes = to_canonical_json(report).expect("C serialization evidence canonicalizes");
    bytes.push(b'\n');
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .expect("C serialization evidence path has a UTF-8 file name");
    let temporary = path.with_file_name(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        TEMP_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    struct RemoveTemporary(PathBuf);
    impl Drop for RemoveTemporary {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let guard = RemoveTemporary(temporary.clone());
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .expect("C serialization temporary evidence is create-new");
    output
        .write_all(&bytes)
        .expect("C serialization temporary evidence is written completely");
    output
        .sync_all()
        .expect("C serialization temporary evidence is synchronized");
    drop(output);
    fs::hard_link(&temporary, path)
        .expect("C serialization evidence is atomically published without replacement");
    fs::remove_file(&temporary).expect("C serialization temporary link is removed");
    drop(guard);
}

#[test]
fn sdk_queries_c_fact_fan_in_is_exact_canonical_and_closed() {
    use std::fmt::Write as _;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let root = repository_root();
    let fragment_lanes =
        support::sdk_queries_proof_lanes(&root, "c").expect("C proof allowlist validates");
    let selected_live_lanes = SDK_QUERIES_SELECTED_PROOFS
        .into_iter()
        .map(|(_, proof_kind, observation_ref)| (observation_ref.to_owned(), proof_kind.to_owned()))
        .filter(|lane| !fragment_lanes.contains(lane))
        .collect::<Vec<_>>();
    assert_eq!(
        selected_live_lanes,
        SDK_QUERIES_LIVE_LANES
            .into_iter()
            .map(|(observation_ref, proof_kind)| {
                (observation_ref.to_owned(), proof_kind.to_owned())
            })
            .collect::<Vec<_>>(),
        "C live facts plus committed fragments must partition the selected ledger"
    );
    let journey: Value = serde_json::from_slice(
        &fs::read(root.join(support::SDK_QUERIES_JOURNEY)).expect("queries journey is readable"),
    )
    .expect("queries journey is valid JSON");
    let expected = sdk_queries_expected_observations(&journey);
    let mut stdout = String::new();
    for (observation_ref, proof_kind) in SDK_QUERIES_LIVE_LANES {
        let observation = expected
            .get(observation_ref)
            .unwrap_or_else(|| panic!("expected observation is absent: {observation_ref}"));
        let canonical = String::from_utf8(
            to_canonical_json(observation).expect("expected observation canonicalizes"),
        )
        .expect("canonical observation is UTF-8");
        writeln!(
            stdout,
            "{SDK_QUERIES_FACT_PREFIX}{observation_ref}\t{proof_kind}\t{canonical}"
        )
        .expect("fact line formats");
    }
    assert_eq!(
        parse_sdk_queries_live_facts(&root, &stdout).len(),
        SDK_QUERIES_LIVE_LANES.len()
    );

    let duplicated = format!(
        "{stdout}{}",
        stdout.lines().next().expect("one fact line exists")
    );
    assert!(
        catch_unwind(AssertUnwindSafe(|| parse_sdk_queries_live_facts(
            &root,
            &duplicated
        )))
        .is_err(),
        "duplicate fact lanes must fail closed"
    );

    let unexpected =
        format!("{stdout}{SDK_QUERIES_FACT_PREFIX}not_allowed\tdirect_runtime\t{{}}\n");
    assert!(
        catch_unwind(AssertUnwindSafe(|| parse_sdk_queries_live_facts(
            &root,
            &unexpected
        )))
        .is_err(),
        "unexpected fact lanes must fail closed"
    );

    let canonical_entity = String::from_utf8(
        to_canonical_json(&expected["entity_lifecycle"]).expect("entity observation canonicalizes"),
    )
    .expect("canonical entity observation is UTF-8");
    let noncanonical_entity = canonical_entity.replacen(
        "{\"created\":true,\"deleted\":true",
        "{\"deleted\":true,\"created\":true",
        1,
    );
    assert_ne!(canonical_entity, noncanonical_entity);
    let noncanonical = stdout.replacen(&canonical_entity, &noncanonical_entity, 1);
    assert!(
        catch_unwind(AssertUnwindSafe(|| parse_sdk_queries_live_facts(
            &root,
            &noncanonical
        )))
        .is_err(),
        "noncanonical fact JSON must fail closed"
    );
}

#[test]
#[ignore = "requires a same-run deterministic C proof fragment"]
fn emitted_sdk_queries_c_proof_fragment_validates() {
    let root = repository_root();
    let fragments = env::var_os("TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENTS")
        .expect("TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENTS is required");
    let nonce = env::var("TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE")
        .expect("TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE is required");
    let paths =
        support::sdk_queries_proof_paths(&fragments).expect("C queries proof paths must be valid");
    let observations = support::validate_sdk_queries_proof_fragments_on(
        &root,
        "c",
        &support::sdk_profile_matrix::requested("queries").semantic_profile,
        &nonce,
        &paths,
    )
    .expect("emitted C queries proof fragment must validate");
    assert_eq!(
        observations.keys().cloned().collect::<BTreeSet<_>>(),
        support::sdk_queries_proof_lanes(&root, "c").expect("C proof allowlist validates"),
    );
}

#[test]
#[ignore = "requires a same-run deterministic C proof fragment"]
fn sdk_queries_c_catalog_report_builder_preflight_is_exact_and_nonpublishing() {
    use std::fmt::Write as _;

    assert!(
        env::var_os("TYPE_BRIDGE_SDK_QUERIES_REPORT").is_none(),
        "provider-free report-builder preflight must not request publication"
    );
    let root = repository_root();
    let stage = TempDirectory::new();
    let report_path = stage.path().join("c.json");
    assert!(!report_path.exists());

    let fragments = env::var_os("TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENTS")
        .expect("TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENTS is required");
    let nonce = env::var("TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE")
        .expect("TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE is required");
    let paths =
        support::sdk_queries_proof_paths(&fragments).expect("C queries proof paths must be valid");
    let fragment_observations = support::validate_sdk_queries_proof_fragments_on(
        &root,
        "c",
        &support::sdk_profile_matrix::requested("queries").semantic_profile,
        &nonce,
        &paths,
    )
    .expect("emitted C queries proof fragment must validate");
    assert_eq!(fragment_observations.len(), 3);

    let journey: Value = serde_json::from_slice(
        &fs::read(root.join(support::SDK_QUERIES_JOURNEY)).expect("queries journey is readable"),
    )
    .expect("queries journey is valid JSON");
    let expected = sdk_queries_expected_observations(&journey);
    let mut stdout = String::new();
    for (observation_ref, proof_kind) in SDK_QUERIES_LIVE_LANES {
        let observation = expected
            .get(observation_ref)
            .unwrap_or_else(|| panic!("expected observation is absent: {observation_ref}"));
        let canonical = String::from_utf8(
            to_canonical_json(observation).expect("expected observation canonicalizes"),
        )
        .expect("canonical observation is UTF-8");
        writeln!(
            stdout,
            "{SDK_QUERIES_FACT_PREFIX}{observation_ref}\t{proof_kind}\t{canonical}"
        )
        .expect("fact line formats");
    }
    let mut observations = parse_sdk_queries_live_facts(&root, &stdout);
    assert_eq!(observations.len(), 30);
    for (lane, observation) in fragment_observations {
        assert!(
            observations.insert(lane.clone(), observation).is_none(),
            "validated proof lane collides with a live lane: {lane:?}"
        );
    }
    assert_eq!(observations.len(), 33);
    assert_sdk_queries_observations_match_journey(&root, &observations);

    let profile = sdk_profile_matrix::requested("queries");
    let (_, _, semantic_fingerprint, projection_fingerprint) =
        emitted_package_authority_and_fingerprints(&profile.semantic_profile);
    let report = build_sdk_queries_report(
        &root,
        &profile,
        semantic_fingerprint.clone(),
        projection_fingerprint.clone(),
        &observations,
    );
    assert_eq!(report["binding"], "c");
    assert_eq!(report["fixture"]["projection_target"], "c");
    assert_eq!(
        report["fixture"]["semantic_fingerprint"],
        semantic_fingerprint
    );
    assert_eq!(
        report["fixture"]["projection_fingerprint"],
        projection_fingerprint
    );
    assert_eq!(
        report["catalog"],
        support::sdk_queries_source_identity(&root, SDK_QUERIES_CATALOG_PATH)
            .expect("queries catalog identity is valid")
    );
    assert_eq!(
        report["results"]
            .as_array()
            .expect("C queries report results are an array")
            .len(),
        33
    );
    to_canonical_json(&report).expect("provider-free C queries report canonicalizes");
    assert!(
        !report_path.exists(),
        "provider-free report-builder preflight must not publish a report"
    );
}

struct RemoteServer {
    child: Child,
    log: PathBuf,
}

impl RemoteServer {
    fn wait_until_ready(&mut self, port: u16) {
        let deadline = Instant::now() + Duration::from_secs(300);
        while Instant::now() < deadline {
            if let Some(status) = self
                .child
                .try_wait()
                .expect("C remote smoke-server status is readable")
            {
                panic!(
                    "C remote smoke server exited early with {status}\n{}",
                    fs::read_to_string(&self.log).unwrap_or_default()
                );
            }
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(200));
        }
        panic!(
            "C remote smoke server did not become reachable\n{}",
            fs::read_to_string(&self.log).unwrap_or_default()
        );
    }

    fn shutdown(mut self) {
        if self
            .child
            .try_wait()
            .expect("C remote smoke-server status is readable during cleanup")
            .is_none()
        {
            self.child
                .kill()
                .expect("C remote smoke server is terminated during cleanup");
        }
        self.child
            .wait()
            .expect("C remote smoke server is reaped during cleanup");
    }
}

impl Drop for RemoteServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct IsolatedDatabase {
    cargo: OsString,
    manifest: PathBuf,
    target: PathBuf,
    environment: Vec<(String, String)>,
    active: bool,
}

impl IsolatedDatabase {
    fn run(&self, mode: &str) -> Output {
        const EXECUTABLE_BUSY_RETRIES: u32 = 5;

        for retry in 0..=EXECUTABLE_BUSY_RETRIES {
            let mut command = Command::new(&self.cargo);
            command
                .args(["run", "--locked", "--quiet", "--manifest-path"])
                .arg(&self.manifest)
                .arg("--")
                .arg(mode)
                .env("CARGO_TARGET_DIR", &self.target);
            for (name, value) in &self.environment {
                command.env(name, value);
            }
            match command.output() {
                Ok(output) => return output,
                Err(error)
                    if error.kind() == ErrorKind::ExecutableFileBusy
                        && retry < EXECUTABLE_BUSY_RETRIES =>
                {
                    thread::sleep(Duration::from_millis(10 * (1_u64 << retry)));
                }
                Err(error) => panic!("generated C database {mode} helper failed: {error}"),
            }
        }
        unreachable!("the executable-busy retry loop always returns or panics")
    }

    fn setup(&mut self) {
        let output = self.run("setup");
        let stdout = String::from_utf8_lossy(&output.stdout);
        // The helper flushes this marker immediately after creating the
        // caller-named absent database. It is deliberately absent when setup
        // rejects a pre-existing database, which must never be deleted here.
        self.active = stdout.contains(DATABASE_CREATED_MARKER);
        assert!(
            output.status.success(),
            "generated C isolated database setup failed:\nstdout:\n{}\nstderr:\n{}",
            stdout,
            String::from_utf8_lossy(&output.stderr),
        );
        assert!(
            self.active,
            "setup omitted its flushed database-created marker"
        );
        assert!(stdout.contains("generated C provider schema setup: passed"));
    }

    fn cleanup(&mut self) -> Output {
        let output = self.cleanup_with_retries();
        if output.status.success() {
            self.active = false;
        }
        output
    }

    fn cleanup_with_retries(&self) -> Output {
        let mut output = self.run("cleanup");
        for _ in 1..3 {
            if output.status.success() {
                break;
            }
            output = self.run("cleanup");
        }
        output
    }
}

impl Drop for IsolatedDatabase {
    fn drop(&mut self) {
        if self.active {
            let _ = self.cleanup_with_retries();
        }
    }
}

#[test]
fn failed_live_setup_still_runs_idempotent_database_cleanup() {
    use std::os::unix::fs::PermissionsExt;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let stage = TempDirectory::new();
    let fake_cargo = stage.path().join("fake-cargo");
    let log = stage.path().join("modes.log");
    fs::write(
        &fake_cargo,
        "#!/bin/sh\nfor argument do mode=$argument; done\nprintf '%s\\n' \"$mode\" >> \"$TYPE_BRIDGE_C_PROJECTION_CLEANUP_LOG\"\nif test \"$mode\" = setup; then\n  if test \"${TYPE_BRIDGE_C_PROJECTION_EMIT_CREATED:-}\" = 1; then\n    printf '%s\\n' 'generated C isolated database created'\n  fi\n  exit 23\nfi\n",
    )
    .expect("fake setup command is written");
    let mut permissions = fs::metadata(&fake_cargo)
        .expect("fake setup command metadata is readable")
        .permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&fake_cargo, permissions).expect("fake setup command is executable");
    let busy_writer = OpenOptions::new()
        .write(true)
        .open(&fake_cargo)
        .expect("fake setup command can model a briefly busy executable");
    let release_busy_writer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(25));
        drop(busy_writer);
    });

    let failure = catch_unwind(AssertUnwindSafe(|| {
        let mut isolated = IsolatedDatabase {
            cargo: fake_cargo.clone().into_os_string(),
            manifest: stage.path().join("unused-Cargo.toml"),
            target: stage.path().join("unused-target"),
            environment: vec![
                (
                    "TYPE_BRIDGE_C_PROJECTION_CLEANUP_LOG".to_owned(),
                    log.to_string_lossy().into_owned(),
                ),
                (
                    "TYPE_BRIDGE_C_PROJECTION_EMIT_CREATED".to_owned(),
                    "1".to_owned(),
                ),
            ],
            active: false,
        };
        isolated.setup();
    }));
    release_busy_writer
        .join()
        .expect("brief executable-busy writer is released");
    assert!(failure.is_err(), "the fake setup must fail closed");
    assert_eq!(
        fs::read_to_string(log).expect("setup and cleanup modes are logged"),
        "setup\ncleanup\n",
    );

    let before_create_log = stage.path().join("before-create-modes.log");
    let before_create_failure = catch_unwind(AssertUnwindSafe(|| {
        let mut isolated = IsolatedDatabase {
            cargo: fake_cargo.into_os_string(),
            manifest: stage.path().join("unused-before-create-Cargo.toml"),
            target: stage.path().join("unused-before-create-target"),
            environment: vec![(
                "TYPE_BRIDGE_C_PROJECTION_CLEANUP_LOG".to_owned(),
                before_create_log.to_string_lossy().into_owned(),
            )],
            active: false,
        };
        isolated.setup();
    }));
    assert!(
        before_create_failure.is_err(),
        "the fake pre-create setup must fail closed",
    );
    assert_eq!(
        fs::read_to_string(before_create_log).expect("pre-create setup mode is logged"),
        "setup\n",
        "a pre-existing database rejection must not trigger deletion",
    );
}

/// Exact C acceptance: ordinary generated C invokes nominal Person and
/// Membership CRUD, typed direct query, schema-function, and caller-transport
/// remote query facades against one isolated database on the exact TypeDB
/// server of the requested SDK profile (`TYPE_BRIDGE_ACCEPTANCE_SEMANTIC_PROFILE`).
/// Rust is used only for schema setup, the staged acceptance server, and guaranteed
/// process/database cleanup; the C caller performs the sole remote exchange.
#[test]
#[ignore = "requires an isolated TypeDB server of the requested SDK profile and C shared library"]
fn live_c17_generated_person_and_membership_crud_round_trips_on_profile_server() {
    let repository_root = repository_root();
    let profile = sdk_profile_matrix::requested("queries");
    let sdk_queries_report = requested_sdk_queries_report();
    let sdk_serialization_evidence = requested_sdk_serialization_evidence();
    assert!(
        sdk_queries_report.is_none() || sdk_serialization_evidence.is_none(),
        "C Queries and Serialization publication lanes require separate isolated runs"
    );
    let sdk_queries_proofs =
        validated_sdk_queries_proofs(&repository_root, sdk_queries_report.as_deref());
    let compiler = c_compilers()
        .into_iter()
        .next()
        .expect("GCC or Clang is required for exact generated C acceptance");
    let native_library = native_library();
    let address = required_live_environment("TYPEDB_ADDRESS");
    let http_port = required_live_environment("TYPEDB_HTTP_PORT");
    http_port
        .parse::<u16>()
        .ok()
        .filter(|port| *port != 0)
        .expect("TYPEDB_HTTP_PORT must be an integer from 1 through 65535");
    let database = required_live_environment("TYPE_BRIDGE_C_PROJECTION_INTG_DATABASE");
    let username = env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".to_owned());
    let password = env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".to_owned());

    let stage = TempDirectory::new();
    let (package, authority_bytes, semantic_fingerprint, projection_fingerprint) =
        if sdk_serialization_evidence.is_some() {
            let (package, authority) =
                emitted_query_package_and_authority(&profile.semantic_profile);
            let (semantic, projection) = sdk_models_fingerprints(&profile.semantic_profile);
            (package, authority, semantic, projection)
        } else {
            emitted_package_authority_and_fingerprints(&profile.semantic_profile)
        };
    write_package(&package, stage.path());
    let consumer_steps = stage.path().join("consumer_steps.c");
    fs::write(&consumer_steps, CONSUMER_STEPS).expect("exact generated C step consumer is staged");
    let executable = stage.path().join("generated-c-projected-crud-live");
    let native_directory = native_library
        .parent()
        .expect("native C library has a parent directory");
    let mut compile_command = Command::new(compiler);
    compile_command.args([
        "-std=c17",
        "-O2",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-pedantic-errors",
    ]);
    if sdk_serialization_evidence.is_some() {
        compile_command.arg("-DTYPE_BRIDGE_SDK_SERIALIZATION_C_CODEC");
    }
    let compile = compile_command
        .arg("-I")
        .arg(runtime_include())
        .arg("-I")
        .arg(stage.path().join("include"))
        .arg(stage.path().join("src/models.c"))
        .arg(&consumer_steps)
        .arg("-L")
        .arg(native_directory)
        .arg("-ltype_bridge_c")
        .arg(format!("-Wl,-rpath,{}", native_directory.display()))
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap_or_else(|error| panic!("failed to launch {compiler}: {error}"));
    assert!(
        compile.status.success(),
        "{compiler} failed to compile/link exact generated C acceptance:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr),
    );

    let setup_root = stage.path().join("setup");
    fs::create_dir_all(setup_root.join("c_projection_live"))
        .expect("setup source directory is created");
    fs::create_dir_all(setup_root.join("acceptance"))
        .expect("shared acceptance fixture directory is created");
    fs::write(setup_root.join("c_projection_live/setup.rs"), SETUP)
        .expect("Rust-only database setup source is staged");
    fs::write(
        setup_root.join("acceptance/provider.tql"),
        if sdk_serialization_evidence.is_some() {
            QUERY_PROVIDER_SCHEMA
        } else {
            PROVIDER_SCHEMA
        },
    )
    .expect("shared exact provider schema is staged");
    let orm = Path::new(env!("CARGO_MANIFEST_DIR")).join("../orm");
    let manifest = setup_root.join("Cargo.toml");
    fs::write(
        &manifest,
        format!(
            "[package]\nname = \"type-bridge-test-provider\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n[[bin]]\nname = \"setup\"\npath = \"c_projection_live/setup.rs\"\n\n[dependencies]\ntype-bridge-orm = {{ path = \"{}\" }}\ntokio = {{ version = \"1\", features = [\"macros\", \"rt-multi-thread\"] }}\n\n[workspace]\n",
            manifest_path(&orm),
        ),
    )
    .expect("Rust-only setup manifest is staged");
    fs::write(setup_root.join("Cargo.lock"), SETUP_LOCK)
        .expect("Rust-only setup lockfile is staged");
    let target = test_build_target("c-projection-live", stage.path());
    let environment = vec![
        ("TYPEDB_ADDRESS".to_owned(), address.clone()),
        ("TYPEDB_HTTP_PORT".to_owned(), http_port.clone()),
        (
            "TYPE_BRIDGE_C_PROJECTION_INTG_DATABASE".to_owned(),
            database.clone(),
        ),
        ("TYPEDB_USERNAME".to_owned(), username.clone()),
        ("TYPEDB_PASSWORD".to_owned(), password.clone()),
        (
            "TYPE_BRIDGE_EXPECTED_SERVER_VERSION".to_owned(),
            profile.live_server_version.clone(),
        ),
    ];
    let mut isolated = IsolatedDatabase {
        cargo: env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo")),
        manifest,
        target,
        environment: environment.clone(),
        active: false,
    };
    isolated.setup();

    let remote_port = env::var("SMOKE_PORT")
        .ok()
        .map(|value| value.parse().expect("SMOKE_PORT is a valid port"))
        .unwrap_or_else(free_port);
    let server_log_path = stage.path().join("v2-smoke-server.log");
    // The consumer counts the staged requests of its remote one() here.
    let server_trace_path = stage.path().join("v2-smoke-server-requests.jsonl");
    let server_log = File::create(&server_log_path).expect("C V2 server log is created");
    let server_error_log = server_log
        .try_clone()
        .expect("C V2 server log handle is cloned");
    let core = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("schema-codegen has a core workspace parent");
    let mut server_command = if let Some(server) = env::var_os("TYPE_BRIDGE_SMOKE_SERVER") {
        let server = PathBuf::from(server)
            .canonicalize()
            .expect("TYPE_BRIDGE_SMOKE_SERVER is resolvable");
        assert!(
            server.is_file() && !server.is_symlink(),
            "TYPE_BRIDGE_SMOKE_SERVER must be a regular non-symlink file"
        );
        Command::new(server)
    } else {
        let mut command = Command::new(&isolated.cargo);
        command
            .args([
                "run",
                "--quiet",
                "-p",
                "type-bridge-server",
                "--example",
                "staged_smoke_server",
            ])
            .current_dir(core)
            .env("CARGO_TARGET_DIR", &isolated.target);
        command
    };
    server_command
        .env("SMOKE_TYPEDB_ADDRESS", &address)
        .env("SMOKE_TYPEDB_USERNAME", &username)
        .env("SMOKE_TYPEDB_PASSWORD", &password)
        .env("SMOKE_TYPEDB_HTTP_PORT", &http_port)
        .env("SMOKE_DATABASE", &database)
        .env("SMOKE_ALLOW_STAGED_WRITES", "true")
        .env("SMOKE_TRACE_FILE", &server_trace_path)
        .env("SMOKE_AUTHORITY_B64", base64(&authority_bytes))
        .env("SMOKE_PORT", remote_port.to_string())
        .stdout(Stdio::from(server_log))
        .stderr(Stdio::from(server_error_log));
    let mut remote_server = RemoteServer {
        child: server_command
            .spawn()
            .expect("C V2 caller-transport smoke server starts"),
        log: server_log_path,
    };
    remote_server.wait_until_ready(remote_port);

    let mut run = Command::new(&executable);
    for (name, value) in &environment {
        run.env(name, value);
    }
    run.env_remove("TYPE_BRIDGE_SDK_QUERIES_REPORT")
        .env_remove("TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENT")
        .env_remove("TYPE_BRIDGE_SDK_QUERIES_PROOF_FRAGMENTS")
        .env_remove("TYPE_BRIDGE_SDK_QUERIES_PROOF_RUN_NONCE");
    run.env("TYPE_BRIDGE_C_REMOTE_PORT", remote_port.to_string())
        .env("TYPE_BRIDGE_C_REMOTE_TRACE", &server_trace_path);
    let serialization_evidence_directory = stage.path().join("serialization-live-evidence");
    if sdk_serialization_evidence.is_some() {
        fs::create_dir(&serialization_evidence_directory)
            .expect("C Serialization evidence directory is created");
        run.env(
            "TYPE_BRIDGE_SDK_SERIALIZATION_C_EVIDENCE_DIR",
            &serialization_evidence_directory,
        );
    } else {
        run.env_remove("TYPE_BRIDGE_SDK_SERIALIZATION_C_EVIDENCE_DIR");
    }
    let output = run
        .output()
        .expect("exact generated C projected CRUD consumer launches");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "exact generated C projected CRUD consumer failed with {}:\nstdout:\n{}\nstderr:\n{}",
        output.status,
        stdout,
        String::from_utf8_lossy(&output.stderr),
    );
    let markers = CONSUMER_STEPS
        .lines()
        .filter_map(|line| {
            line.trim()
                .strip_prefix("puts(\"")
                .and_then(|value| value.strip_suffix("\");"))
                .filter(|value| value.ends_with(": passed"))
        })
        .filter(|value| {
            if sdk_serialization_evidence.is_some() {
                *value == "Serialization C live codec direct/remote parity: passed"
            } else {
                *value != "Serialization C live codec direct/remote parity: passed"
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(
        markers.len(),
        if sdk_serialization_evidence.is_some() {
            1
        } else {
            33
        },
        "live C marker inventory drifted"
    );
    assert_eq!(
        markers
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        markers.len(),
        "live C markers must be unique",
    );
    for marker in markers {
        assert!(stdout.contains(marker), "consumer output omitted {marker}");
    }
    let mut sdk_queries_observations = if sdk_serialization_evidence.is_some() {
        BTreeMap::new()
    } else {
        parse_sdk_queries_live_facts(&repository_root, &stdout)
    };
    if sdk_queries_report.is_some() {
        for (lane, observation) in sdk_queries_proofs {
            assert!(
                sdk_queries_observations
                    .insert(lane.clone(), observation)
                    .is_none(),
                "validated proof lane collides with a live lane: {lane:?}"
            );
        }
        assert_eq!(
            sdk_queries_observations.len(),
            33,
            "C queries producer requires exactly 33 observation lanes"
        );
        assert_sdk_queries_observations_match_journey(&repository_root, &sdk_queries_observations);
    } else {
        assert!(
            sdk_queries_proofs.is_empty(),
            "proof observations are forbidden without a report request"
        );
    }

    let cleanup = isolated.cleanup();
    assert!(
        cleanup.status.success()
            && String::from_utf8_lossy(&cleanup.stdout)
                .contains("generated C isolated database cleanup: passed"),
        "generated C isolated database cleanup failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&cleanup.stdout),
        String::from_utf8_lossy(&cleanup.stderr),
    );
    remote_server.shutdown();
    if let Some(report) = sdk_queries_report {
        publish_sdk_queries_report(
            &report,
            &repository_root,
            &profile,
            semantic_fingerprint,
            projection_fingerprint,
            &sdk_queries_observations,
        );
    }
    if let Some(evidence) = sdk_serialization_evidence {
        let entity = fs::read(serialization_evidence_directory.join("entity.bin"))
            .expect("C Serialization entity evidence is present");
        let relation = fs::read(serialization_evidence_directory.join("relation.bin"))
            .expect("C Serialization relation evidence is present");
        let report = json!({
            "binding": "c",
            "direct_remote_equal": true,
            "entity_snapshot_b64": base64(&entity),
            "format": "typebridge.sdk-serialization-live-codec-evidence/v1",
            "relation_snapshot_b64": base64(&relation),
            "remote_exchange_count": 1,
        });
        publish_sdk_serialization_evidence(&evidence, &report);
    }
}

/// Query activation gate for the ordered C surface. The same
/// source is compiled and executed as strict C17 and C++17. It deliberately
/// leaves ordered attributes and ordered role-player lists empty because exact
/// TypeDB servers of the supported profiles cannot supply list-instance evidence.
#[test]
#[ignore = "requires an isolated TypeDB server of the requested SDK profile and C shared library"]
fn sdk_models_data_model_runtime_live() {
    let profile = sdk_profile_matrix::requested("models");
    let c_compiler = c_compilers()
        .into_iter()
        .next()
        .expect("GCC or Clang is required for exact generated C acceptance");
    let cpp_compiler = cpp_compilers()
        .into_iter()
        .next()
        .expect("G++ or Clang++ is required for exact generated C++ acceptance");
    let native_library = native_library();
    let address = required_live_environment("TYPEDB_ADDRESS");
    let http_port = required_live_environment("TYPEDB_HTTP_PORT");
    http_port
        .parse::<u16>()
        .ok()
        .filter(|port| *port != 0)
        .expect("TYPEDB_HTTP_PORT must be an integer from 1 through 65535");
    let database = required_live_environment("TYPE_BRIDGE_C_QUERY_INTG_DATABASE");
    let username = env::var("TYPEDB_USERNAME").unwrap_or_else(|_| "admin".to_owned());
    let password = env::var("TYPEDB_PASSWORD").unwrap_or_else(|_| "password".to_owned());

    let stage = TempDirectory::new();
    write_package(
        &emitted_query_package(&profile.semantic_profile),
        stage.path(),
    );
    let package_source = stage.path().join("query_package.c");
    let package_object = stage.path().join("query_package.o");
    let c_source = stage.path().join("query_consumer.c");
    let cpp_source = stage.path().join("query_consumer.cpp");
    let c_steps = stage.path().join("query_steps.c");
    let cpp_steps = stage.path().join("query_steps.cpp");
    let c_executable = stage.path().join("generated-query-c17-live");
    let cpp_executable = stage.path().join("generated-query-cpp17-live");
    fs::write(&package_source, QUERY_PACKAGE).expect("Query package shim is staged");
    fs::write(&c_source, QUERY_CONSUMER).expect("Query C17 consumer is staged");
    fs::write(&cpp_source, QUERY_CONSUMER).expect("Query C++17 consumer is staged");
    fs::write(&c_steps, QUERY_STEPS).expect("Query C17 step lanes are staged");
    fs::write(&cpp_steps, QUERY_STEPS).expect("Query C++17 step lanes are staged");
    let include_arguments = [runtime_include(), stage.path().join("include")];
    let native_directory = native_library
        .parent()
        .expect("native C library has a parent directory");

    let package_compile = Command::new(c_compiler)
        .arg("-DTYPE_BRIDGE_C_LEGACY_V2")
        .args([
            "-std=c17",
            "-O2",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-pedantic-errors",
            "-c",
        ])
        .arg("-I")
        .arg(&include_arguments[0])
        .arg("-I")
        .arg(&include_arguments[1])
        .arg("-I")
        .arg(stage.path())
        .arg(&package_source)
        .arg("-o")
        .arg(&package_object)
        .output()
        .unwrap_or_else(|error| panic!("failed to launch {c_compiler}: {error}"));
    assert!(
        package_compile.status.success(),
        "{c_compiler} rejected the exact generated Query package:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&package_compile.stdout),
        String::from_utf8_lossy(&package_compile.stderr),
    );

    // query_consumer.c defines the legacy layers for itself only;
    // query_steps.c includes the step layer.
    for (compiler, standard, source, steps, executable, language) in [
        (
            c_compiler,
            "-std=c17",
            &c_source,
            &c_steps,
            &c_executable,
            "C17",
        ),
        (
            cpp_compiler,
            "-std=c++17",
            &cpp_source,
            &cpp_steps,
            &cpp_executable,
            "C++17",
        ),
    ] {
        let compiled = Command::new(compiler)
            .args([
                standard,
                "-O2",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-pedantic-errors",
            ])
            .arg("-I")
            .arg(&include_arguments[0])
            .arg("-I")
            .arg(&include_arguments[1])
            .arg(source)
            .arg(steps)
            .arg(&package_object)
            .arg("-L")
            .arg(native_directory)
            .arg("-ltype_bridge_c")
            .arg(format!("-Wl,-rpath,{}", native_directory.display()))
            .arg("-o")
            .arg(executable)
            .output()
            .unwrap_or_else(|error| panic!("failed to launch {compiler}: {error}"));
        assert!(
            compiled.status.success(),
            "{compiler} rejected the exact generated {language} Query consumer:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&compiled.stdout),
            String::from_utf8_lossy(&compiled.stderr),
        );
    }

    let setup_root = stage.path().join("query-setup");
    fs::create_dir_all(setup_root.join("c_projection_live"))
        .expect("Query setup source directory is created");
    fs::create_dir_all(setup_root.join("acceptance"))
        .expect("Query provider fixture directory is created");
    fs::write(setup_root.join("c_projection_live/setup.rs"), SETUP)
        .expect("Query database setup source is staged");
    fs::write(
        setup_root.join("acceptance/provider.tql"),
        QUERY_PROVIDER_SCHEMA,
    )
    .expect("exact Models provider fixture is staged byte-for-byte");
    let orm = Path::new(env!("CARGO_MANIFEST_DIR")).join("../orm");
    let manifest = setup_root.join("Cargo.toml");
    fs::write(
        &manifest,
        format!(
            "[package]\nname = \"type-bridge-test-provider\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n[[bin]]\nname = \"setup\"\npath = \"c_projection_live/setup.rs\"\n\n[dependencies]\ntype-bridge-orm = {{ path = \"{}\" }}\ntokio = {{ version = \"1\", features = [\"macros\", \"rt-multi-thread\"] }}\n\n[workspace]\n",
            manifest_path(&orm),
        ),
    )
    .expect("Query database setup manifest is staged");
    fs::write(setup_root.join("Cargo.lock"), SETUP_LOCK)
        .expect("Query database setup lockfile is staged");
    let environment = vec![
        ("TYPEDB_ADDRESS".to_owned(), address),
        ("TYPEDB_HTTP_PORT".to_owned(), http_port),
        (
            "TYPE_BRIDGE_C_PROJECTION_INTG_DATABASE".to_owned(),
            database,
        ),
        ("TYPEDB_USERNAME".to_owned(), username),
        ("TYPEDB_PASSWORD".to_owned(), password),
        (
            "TYPE_BRIDGE_EXPECTED_SERVER_VERSION".to_owned(),
            profile.live_server_version.clone(),
        ),
    ];
    let mut isolated = IsolatedDatabase {
        cargo: env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo")),
        manifest,
        target: test_build_target("c-query-live", stage.path()),
        environment: environment.clone(),
        active: false,
    };
    isolated.setup();

    let run = |executable: &Path| {
        let mut command = Command::new(executable);
        for (name, value) in &environment {
            command.env(name, value);
        }
        command
            .output()
            .expect("exact generated Query consumer launches")
    };
    let c_output = run(&c_executable);
    let cpp_output = run(&cpp_executable);

    /* Cleanup is intentionally completed before any consumer assertion so a
     * failing native journey cannot strand the caller-named database. */
    let cleanup = isolated.cleanup();
    assert!(
        cleanup.status.success()
            && String::from_utf8_lossy(&cleanup.stdout)
                .contains("generated C isolated database cleanup: passed"),
        "generated Query database cleanup failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&cleanup.stdout),
        String::from_utf8_lossy(&cleanup.stderr),
    );

    let markers = QUERY_CONSUMER
        .lines()
        .filter_map(|line| {
            line.trim()
                .strip_prefix("puts(\"")
                .and_then(|value| value.strip_suffix("\");"))
                .filter(|value| value.ends_with(": passed"))
        })
        .collect::<Vec<_>>();
    assert_eq!(markers.len(), 8, "Query live marker inventory drifted");
    let expected = sdk_models_c_expected();
    let mut measured = Vec::new();
    for (language, output) in [("C17", c_output), ("C++17", cpp_output)] {
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "exact generated {language} Query consumer failed with {}:\nstdout:\n{}\nstderr:\n{}",
            output.status,
            stdout,
            String::from_utf8_lossy(&output.stderr),
        );
        for marker in &markers {
            assert!(
                stdout.contains(marker),
                "{language} Query consumer omitted {marker}"
            );
        }
        let observations = sdk_models_c_facts(&stdout);
        for (lane, observation) in &observations {
            // The journey less C's gaps: a filled gap fails here.
            assert_eq!(
                Some(observation),
                expected.get(&lane.0),
                "{language} Models observation {}/{}",
                lane.0,
                lane.1
            );
        }
        measured.push(observations);
    }
    assert_eq!(
        measured[0], measured[1],
        "C17 and C++17 measure the same Models lanes"
    );
    publish_sdk_models_c_live_supplement(&profile, &measured[0]);
}
