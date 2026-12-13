//! The C half of the typed-query parity corpora.
//!
//! Runs, through the public C step ABI, every case of
//! `tests/contracts/typed_query/corpus-v1.json` and
//! `tests/contracts/enum-spellings.json` that C can express, and asserts
//! the code each answers. Cases C cannot express are skipped by id with a
//! reason, and the lists are exact, so a new corpus case must be placed.

use std::collections::BTreeSet;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{self, NonNull};

use serde_json::Value;
use type_bridge_c::{
    TYPE_BRIDGE_PLAN_OPTIONS_VERSION, TypeBridgeByteView, TypeBridgeExecutionDiagnosticViewV1,
    TypeBridgeExecutionDiagnostics, TypeBridgePlanCondition, TypeBridgePlanOptionsV1,
    TypeBridgePlanStep, TypeBridgePlanString, TypeBridgeProjectedTokenV1,
    TypeBridgeQueryLimitOverrideV1, TypeBridgeSchemaPackage, TypeBridgeSchemaPackageDescriptorV1,
    TypeBridgeStatus,
};
use type_bridge_contract::capability::{CapabilityId, CapabilitySet};
use type_bridge_contract::codec::to_canonical_json;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{TypeId, TypeKind};
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::projection::c_view::CViewLayouts;
use type_bridge_contract::projection::{
    BindingTarget, CSymbolPrefix, ProjectedTokenIdentity, ProjectionConfig, RuntimeProjection,
    TYPE_BRIDGE_C_ABI_MAJOR, TYPE_BRIDGE_C_ABI_MINOR, TYPE_BRIDGE_PROJECTED_TOKEN_VERSION,
};
use type_bridge_contract::schema::{DocumentId, encode_declared_schema};
use type_bridge_schema::{
    BUILTIN_SCHEMA_CAPABILITY_IDS, ManagedDeltaContext, SchemaDocumentSet, build_schema_authority,
    encode_schema_authority, normalize_documents, project, resolve,
};
use type_bridge_schema_codegen::CEmitter;

const TYPED_QUERY_CORPUS: &str =
    include_str!("../../../../tests/contracts/typed_query/corpus-v1.json");
const ENUM_SPELLINGS: &str = include_str!("../../../../tests/contracts/enum-spellings.json");
const HEADER: &str = include_str!("../include/typebridge/type_bridge.h");

const SCHEMA: &str = r#"format: typebridge.schema/v2
attributes:
  name: { value: string }
entities:
  person:
    owns:
      name: { key: true }
  company:
    owns:
      name: { key: true }
relations:
  employment:
    relates:
      employee: { card: 1 }
      employer: { card: 1 }
plays:
  person:
    employment: [employee]
  company:
    employment: [employer]
"#;

const STEP_EXACT: u32 = 1;
const STEP_ROWS: u32 = 0;
const COLUMN_MODEL: u32 = 1;
const REDUCE_COUNT: u32 = 1;
const NO_VALUE: u32 = u32::MAX;

type Builder = c_void;
type CanonicalBytes = c_void;

#[allow(improper_ctypes)]
unsafe extern "C" {
    fn type_bridge_schema_package_open(
        descriptor: *const TypeBridgeSchemaPackageDescriptorV1,
        out_package: *mut *mut TypeBridgeSchemaPackage,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_schema_package_close(
        package: *mut *mut TypeBridgeSchemaPackage,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_new_with_layout(
        package: *const TypeBridgeSchemaPackage,
        options: *const TypeBridgePlanOptionsV1,
        digest: TypeBridgeByteView,
        out: *mut *mut Builder,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_free(builder: *mut *mut Builder);
    fn type_bridge_plan_builder_type_token(
        b: *mut Builder,
        model: *const TypeBridgeProjectedTokenV1,
        opener: TypeBridgeByteView,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_model_field(b: *mut Builder, model: u32, field: u32) -> u32;
    fn type_bridge_plan_builder_model_role(b: *mut Builder, model: u32, role: u32) -> u32;
    fn type_bridge_plan_step_thing(
        b: *mut Builder,
        mode: u32,
        ty: u32,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_thing_and(
        b: *mut Builder,
        thing: u32,
        condition: TypeBridgePlanCondition,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_reachable(
        b: *mut Builder,
        source: u32,
        target: u32,
        relation: u32,
        from: u32,
        to: u32,
        min_depth: u8,
        max_depth: u8,
    ) -> TypeBridgePlanCondition;
    fn type_bridge_plan_string_step_field(
        b: *mut Builder,
        thing: u32,
        field: u32,
    ) -> TypeBridgePlanString;
    fn type_bridge_plan_string_step_value(
        b: *mut Builder,
        value: TypeBridgePlanString,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_of(
        b: *mut Builder,
        thing: u32,
        out: *mut TypeBridgePlanStep,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_select(
        b: *mut Builder,
        kinds: *const u32,
        columns: *const u32,
        count: usize,
        out: *mut TypeBridgePlanStep,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_sort(
        b: *mut Builder,
        step: TypeBridgePlanStep,
        values: *const u32,
        directions: *const u32,
        count: usize,
        out: *mut TypeBridgePlanStep,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_offset(
        b: *mut Builder,
        step: TypeBridgePlanStep,
        rows: u64,
        out: *mut TypeBridgePlanStep,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_limit(
        b: *mut Builder,
        step: TypeBridgePlanStep,
        rows: u64,
        out: *mut TypeBridgePlanStep,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_reduce(
        b: *mut Builder,
        step: TypeBridgePlanStep,
        groups: *const u32,
        group_count: usize,
        reducers: *const u32,
        values: *const u32,
        reducer_count: usize,
        out: *mut TypeBridgePlanStep,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_explain(
        b: *mut Builder,
        steps: *const TypeBridgePlanStep,
        count: usize,
        result: u32,
        out_bytes: *mut *mut CanonicalBytes,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_canonical_bytes_close(bytes: *mut *mut CanonicalBytes) -> TypeBridgeStatus;
    fn type_bridge_execution_diagnostics_count(
        diagnostics: *const TypeBridgeExecutionDiagnostics,
        out_count: *mut usize,
    ) -> TypeBridgeStatus;
    fn type_bridge_execution_diagnostics_get_v1(
        diagnostics: *const TypeBridgeExecutionDiagnostics,
        index: usize,
        out_diagnostic: *mut TypeBridgeExecutionDiagnosticViewV1,
    ) -> TypeBridgeStatus;
    fn type_bridge_execution_diagnostics_close(
        diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
}

/// The code of the single diagnostic of one failed call; closes it.
fn refusal(
    status: TypeBridgeStatus,
    mut diagnostics: *mut TypeBridgeExecutionDiagnostics,
) -> String {
    assert_ne!(status, TypeBridgeStatus::Ok, "the call was not refused");
    assert!(
        !diagnostics.is_null(),
        "refusal {status:?} carries no diagnostics"
    );
    let mut count = 0;
    let mut view = std::mem::MaybeUninit::<TypeBridgeExecutionDiagnosticViewV1>::uninit();
    // SAFETY: the failed call returned a live diagnostics handle, closed
    // exactly once; the code is copied before it closes.
    unsafe {
        assert_eq!(
            type_bridge_execution_diagnostics_count(diagnostics, &mut count),
            TypeBridgeStatus::Ok
        );
        assert_eq!(count, 1);
        assert_eq!(
            type_bridge_execution_diagnostics_get_v1(diagnostics, 0, view.as_mut_ptr()),
            TypeBridgeStatus::Ok
        );
        let code = view.assume_init().code;
        let code = String::from_utf8(std::slice::from_raw_parts(code.data, code.length).to_vec())
            .expect("diagnostic code is UTF-8");
        assert_eq!(
            type_bridge_execution_diagnostics_close(&mut diagnostics),
            TypeBridgeStatus::Ok
        );
        code
    }
}

struct Fixture {
    package: *mut TypeBridgeSchemaPackage,
    projection: RuntimeProjection,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // SAFETY: the package handle is owned by this fixture.
        unsafe { type_bridge_schema_package_close(&mut self.package) };
    }
}

impl Fixture {
    fn new() -> Self {
        let documents = SchemaDocumentSet::parse([(
            DocumentId::new("c-typed-query-corpus.yaml").unwrap(),
            SCHEMA,
        )])
        .unwrap();
        let declared = normalize_documents(&documents).unwrap();
        let profile = SemanticProfileId::new("typedb-3.13.6/v1").unwrap();
        let resolved = resolve(&declared, &profile).unwrap();
        let available: CapabilitySet = BUILTIN_SCHEMA_CAPABILITY_IDS
            .iter()
            .map(|id| CapabilityId::new(*id).unwrap())
            .collect();
        let scope = ManagedScopeId::new("c-typed-query-corpus").unwrap();
        let context = ManagedDeltaContext::new(scope.clone(), profile.clone(), available);
        let authority =
            build_schema_authority(&declared, declared.required_capabilities(), &context).unwrap();
        let emitter = CEmitter::new();
        let projection = project(
            &resolved,
            BindingTarget::C,
            &ProjectionConfig::c(CSymbolPrefix::new("corpus").unwrap()),
            &emitter.generator_handlers_for(&resolved),
            &emitter.code_resources_for(&resolved).unwrap(),
        )
        .unwrap();
        let authority = encode_schema_authority(&authority);
        let declared = encode_declared_schema(&declared).unwrap();
        let projection_json = to_canonical_json(&projection).unwrap();
        let semantic = to_canonical_json(projection.semantic_fingerprint()).unwrap();
        let binding = to_canonical_json(projection.projection_fingerprint()).unwrap();
        let view = |value: &[u8]| TypeBridgeByteView {
            data: value.as_ptr(),
            length: value.len(),
        };
        let descriptor = TypeBridgeSchemaPackageDescriptorV1 {
            struct_size: size_of::<TypeBridgeSchemaPackageDescriptorV1>() as u32,
            abi_major: TYPE_BRIDGE_C_ABI_MAJOR,
            abi_minor: TYPE_BRIDGE_C_ABI_MINOR,
            schema_authority_json: view(&authority),
            declared_schema_json: view(&declared),
            runtime_projection_json: view(&projection_json),
            semantic_fingerprint_json: view(&semantic),
            binding_fingerprint_json: view(&binding),
            managed_scope: view(scope.as_str().as_bytes()),
            semantic_profile: view(profile.as_str().as_bytes()),
            reserved: [0; 4],
        };
        let mut package = ptr::null_mut();
        let mut diagnostics = NonNull::<TypeBridgeExecutionDiagnostics>::dangling().as_ptr();
        // SAFETY: the descriptor borrows live bytes; both outputs are writable.
        let status =
            unsafe { type_bridge_schema_package_open(&descriptor, &mut package, &mut diagnostics) };
        assert_eq!(status, TypeBridgeStatus::Ok);
        Self {
            package,
            projection,
        }
    }

    /// A step plan under the package, opened as the generated
    /// `<prefix>_plan_open` opens it, with an optional `selected_slots`
    /// ceiling.
    fn plan(&self, selected_slots: Option<u64>) -> Plan<'_> {
        let name = b"selected_slots";
        let overrides: Vec<_> = selected_slots
            .map(|value| TypeBridgeQueryLimitOverrideV1 {
                name: name.as_ptr(),
                name_length: name.len(),
                value,
            })
            .into_iter()
            .collect();
        let options = TypeBridgePlanOptionsV1 {
            struct_size: size_of::<TypeBridgePlanOptionsV1>() as u32,
            version: TYPE_BRIDGE_PLAN_OPTIONS_VERSION,
            query_limits: if overrides.is_empty() {
                ptr::null()
            } else {
                overrides.as_ptr()
            },
            query_limit_count: overrides.len(),
            reserved: [0; 4],
        };
        let digest = CViewLayouts::for_projection(&self.projection)
            .unwrap()
            .digest();
        let (mut builder, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: the package, options and digest are live; outputs are writable.
        let status = unsafe {
            type_bridge_plan_builder_new_with_layout(
                self.package,
                &options,
                TypeBridgeByteView {
                    data: digest.as_ptr(),
                    length: digest.len(),
                },
                &mut builder,
                &mut diagnostics,
            )
        };
        assert_eq!(status, TypeBridgeStatus::Ok);
        Plan {
            builder,
            fixture: self,
        }
    }
}

/// A step plan, freed on drop. Its calls keep the pointer contract.
struct Plan<'a> {
    builder: *mut Builder,
    fixture: &'a Fixture,
}

impl Drop for Plan<'_> {
    fn drop(&mut self) {
        // SAFETY: the plan is owned here.
        unsafe { type_bridge_plan_builder_free(&mut self.builder) };
    }
}

impl Plan<'_> {
    /// Run a call that writes one id and expect `OK`.
    fn id(&self, call: impl FnOnce(*mut Builder, *mut u32) -> TypeBridgeStatus) -> u32 {
        let mut out = u32::MAX;
        assert_eq!(call(self.builder, &mut out), TypeBridgeStatus::Ok);
        out
    }

    /// Run a call that writes one step. A refused step is kept on the plan
    /// and answered when the statement is explained.
    fn step(
        &self,
        call: impl FnOnce(*mut Builder, *mut TypeBridgePlanStep) -> TypeBridgeStatus,
    ) -> TypeBridgePlanStep {
        let mut out = TypeBridgePlanStep::default();
        call(self.builder, &mut out);
        out
    }

    /// The model `label` as the generated code admits it: its type id and
    /// token ordinal.
    fn model(&self, kind: TypeKind, label: &str) -> (u32, u32) {
        let projection = &self.fixture.projection;
        let identity = ProjectedTokenIdentity::Model(TypeId::new(kind, label).unwrap());
        let token = TypeBridgeProjectedTokenV1 {
            struct_size: size_of::<TypeBridgeProjectedTokenV1>() as u32,
            version: TYPE_BRIDGE_PROJECTED_TOKEN_VERSION,
            kind: identity.kind().as_u32(),
            ordinal: projection.projected_token_ordinal(&identity).unwrap(),
            projection_digest: projection
                .projection_fingerprint()
                .as_fingerprint()
                .digest()
                .bytes(),
            reserved: [0; 4],
        };
        let opener = b"corpus_plan_open";
        // SAFETY: a live plan, a readable token and name, one writable slot.
        let ty = self.id(|b, out| unsafe {
            type_bridge_plan_builder_type_token(
                b,
                &token,
                TypeBridgeByteView {
                    data: opener.as_ptr(),
                    length: opener.len(),
                },
                out,
            )
        });
        (ty, token.ordinal)
    }

    /// A thing of the model `label`.
    fn thing(&self, kind: TypeKind, label: &str) -> u32 {
        let (ty, _) = self.model(kind, label);
        // SAFETY: a live plan and one writable slot.
        self.id(|b, out| unsafe { type_bridge_plan_step_thing(b, STEP_EXACT, ty, out) })
    }

    /// The name of the person `person`, as a step value.
    fn person_name(&self, person: u32) -> u32 {
        let (_, ordinal) = self.model(TypeKind::Entity, "person");
        // SAFETY: a live plan; person owns one field, its name (index 0).
        self.id(|b, out| unsafe {
            let name = type_bridge_plan_builder_model_field(b, ordinal, 0);
            type_bridge_plan_string_step_value(
                b,
                type_bridge_plan_string_step_field(b, person, name),
                out,
            )
        })
    }

    /// Every person as a statement.
    fn people(&self) -> TypeBridgePlanStep {
        let person = self.thing(TypeKind::Entity, "person");
        // SAFETY: a live plan and one writable slot.
        self.step(|b, out| unsafe { type_bridge_plan_step_of(b, person, out) })
    }

    /// The refusal explaining the statement `step` answers, if any.
    fn explained(&self, step: TypeBridgePlanStep) -> Option<String> {
        let (mut bytes, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: a live plan, a one-step array and two writable slots.
        let status = unsafe {
            type_bridge_plan_step_explain(
                self.builder,
                &step,
                1,
                STEP_ROWS,
                &mut bytes,
                &mut diagnostics,
            )
        };
        if status == TypeBridgeStatus::Ok {
            // SAFETY: closed exactly once.
            unsafe { type_bridge_canonical_bytes_close(&mut bytes) };
            return None;
        }
        Some(refusal(status, diagnostics))
    }

    /// The refusal explaining the statement `step` answers.
    fn refusal(&self, step: TypeBridgePlanStep) -> String {
        self.explained(step).expect("the statement was not refused")
    }
}

fn run_case(fixture: &Fixture, case_id: &str) -> Option<String> {
    let selected_slots = (case_id == "selection.session-slot-ceiling").then_some(4);
    let p = fixture.plan(selected_slots);
    let window = |offset: Option<u64>, limit: u64| {
        let mut rows = p.people();
        if let Some(offset) = offset {
            // SAFETY (both): a live plan and one writable slot.
            rows = p.step(|b, out| unsafe { type_bridge_plan_step_offset(b, rows, offset, out) });
        }
        p.step(|b, out| unsafe { type_bridge_plan_step_limit(b, rows, limit, out) })
    };
    let reduce = |groups: &[u32], reducers: usize| {
        let rows = p.people();
        let (kinds, values) = (vec![REDUCE_COUNT; reducers], vec![NO_VALUE; reducers]);
        // SAFETY: a live plan, readable arrays and one writable slot.
        p.step(|b, out| unsafe {
            type_bridge_plan_step_reduce(
                b,
                rows,
                groups.as_ptr(),
                groups.len(),
                kinds.as_ptr(),
                values.as_ptr(),
                reducers,
                out,
            )
        })
    };
    let statement = match case_id {
        "selection.seventeen-slot-rejection" | "selection.session-slot-ceiling" => {
            let count = if selected_slots.is_some() { 5 } else { 17 };
            let columns: Vec<u32> = (0..count)
                .map(|_| p.thing(TypeKind::Entity, "person"))
                .collect();
            let kinds = vec![COLUMN_MODEL; count];
            // SAFETY: a live plan, readable arrays and one writable slot.
            p.step(|b, out| unsafe {
                type_bridge_plan_step_select(b, kinds.as_ptr(), columns.as_ptr(), count, out)
            })
        }
        "bounds.public-invalid-limit" | "bounds.canonical-zero-limit" => window(None, 0),
        "bounds.public-invalid-offset" => window(Some(u64::MAX), 1),
        "bounds.window-overflow" => window(Some(u64::MAX - 1), 2),
        "aggregate.empty-terms" => reduce(&[], 0),
        "aggregate.seventeen-terms" => reduce(&[], 17),
        "aggregate.seventeen-group-keys" => {
            let person = p.thing(TypeKind::Entity, "person");
            let groups: Vec<u32> = (0..17).map(|_| p.person_name(person)).collect();
            reduce(&groups, 1)
        }
        "reachability.reversed-bounds" | "reachability.depth-ceiling" => {
            let (min_depth, max_depth) = if case_id == "reachability.reversed-bounds" {
                (3, 2)
            } else {
                (0, 65)
            };
            let person = p.thing(TypeKind::Entity, "person");
            let company = p.thing(TypeKind::Entity, "company");
            let (employment, ordinal) = p.model(TypeKind::Relation, "employment");
            // SAFETY: a live plan and one writable slot; employment relates
            // employee (role index 0) and employer (1).
            let reached = p.id(|b, out| unsafe {
                let reach = type_bridge_plan_step_reachable(
                    b,
                    person,
                    company,
                    employment,
                    type_bridge_plan_builder_model_role(b, ordinal, 0),
                    type_bridge_plan_builder_model_role(b, ordinal, 1),
                    min_depth,
                    max_depth,
                );
                type_bridge_plan_step_thing_and(b, person, reach, out)
            });
            // SAFETY: a live plan and one writable slot.
            p.step(|b, out| unsafe { type_bridge_plan_step_of(b, reached, out) })
        }
        other => panic!("no C expression for corpus case {other}"),
    };
    p.explained(statement)
}

/// Typed-query corpus cases C does not express, with the reason.
const TYPED_QUERY_SKIPS: &[(&str, &str)] = &[
    (
        "surface.",
        "language facade surface; C has no generated facade",
    ),
    (
        "compat.",
        "language facade surface; C has no generated facade",
    ),
    (
        "binding.",
        "success case; covered by the C query ABI unit tests",
    ),
    (
        "selection.",
        "success or duplicate-handle case; C selections are opaque handles",
    ),
    (
        "topology.",
        "plan shape; covered by the core validator the C ABI calls",
    ),
    (
        "boolean.",
        "plan shape; covered by the core validator the C ABI calls",
    ),
    (
        "references.",
        "plan shape; covered by the core validator the C ABI calls",
    ),
    ("identity.", "execution semantics; needs a provider"),
    (
        "shape.",
        "plan shape; covered by the core validator the C ABI calls",
    ),
    (
        "order.",
        "order semantics; needs ordered fixtures, covered by C unit tests",
    ),
    ("cardinality.", "execution outcome; needs a provider"),
    ("terminal.", "execution outcome; needs a provider"),
    ("strings.", "language string facade"),
    ("transaction.", "language transaction facade"),
    ("preflight.", "execution preflight; needs a provider"),
    ("execution.", "execution outcome; needs a provider"),
];

/// Cases C runs, with what C's step surface answers where it is not the
/// corpus code: the steps follow TypeDB, which runs an empty or overflowing
/// window (`None`: not refused), and the step core states a cap or a depth
/// in its own codes. A plan's `selected_slots` override does not reach its
/// statements.
const TYPED_QUERY_CASES: &[(&str, Option<&str>)] = &[
    (
        "selection.seventeen-slot-rejection",
        Some("query_plan_output_limit"),
    ),
    (
        "selection.session-slot-ceiling",
        Some("query_plan_output_limit"),
    ),
    ("bounds.public-invalid-limit", None),
    ("bounds.public-invalid-offset", None),
    ("bounds.canonical-zero-limit", None),
    ("bounds.window-overflow", None),
    (
        "aggregate.empty-terms",
        Some("query_plan_reduce_term_limit"),
    ),
    ("aggregate.seventeen-terms", Some("query_plan_output_limit")),
    (
        "aggregate.seventeen-group-keys",
        Some("query_plan_output_limit"),
    ),
    (
        "reachability.reversed-bounds",
        Some("query_plan_reachable_bounds"),
    ),
    (
        "reachability.depth-ceiling",
        Some("query_plan_reachable_depth"),
    ),
];

/// Every corpus case is placed, and each case C runs answers as listed
/// in `TYPED_QUERY_CASES`.
#[test]
fn window_cap_and_depth_cases_answer_as_the_steps_state_them() {
    let corpus: Value = serde_json::from_str(TYPED_QUERY_CORPUS).unwrap();
    let cases = corpus["cases"].as_array().unwrap();
    let unplaced: Vec<&str> = cases
        .iter()
        .map(|case| case["id"].as_str().unwrap())
        .filter(|id| {
            !TYPED_QUERY_CASES.iter().any(|(case, _)| case == id)
                && !TYPED_QUERY_SKIPS
                    .iter()
                    .any(|(prefix, _)| id.starts_with(prefix))
        })
        .collect();
    assert!(
        unplaced.is_empty(),
        "place these corpus cases in the C loader: {unplaced:?}"
    );
    let fixture = Fixture::new();
    for (id, answer) in TYPED_QUERY_CASES {
        assert!(
            cases.iter().any(|case| case["id"] == *id),
            "corpus no longer has {id}"
        );
        assert_eq!(run_case(&fixture, id).as_deref(), *answer, "{id}");
    }
}

/// The step constants each corpus enum kind maps to, valued from 1 in this
/// order: `#define TYPE_BRIDGE_PLAN_STEP_<NAME> <n>u`. C states comparisons
/// as functions (`tb_<domain>_eq`, `tb_string_contains`, ...), and has no
/// missing-order or row-cardinality constant (a statement answers as its
/// result: ROWS, FIRST, ONE, COUNT or EXISTS).
const ENUM_CONSTANTS: &[(&str, &[(&str, &str)])] = &[
    (
        "sort_direction",
        &[("ASCENDING", "ascending"), ("DESCENDING", "descending")],
    ),
    (
        "reducer",
        &[
            ("REDUCE_COUNT", "count"),
            ("REDUCE_SUM", "sum"),
            ("REDUCE_MIN", "min"),
            ("REDUCE_MAX", "max"),
            ("REDUCE_MEAN", "mean"),
            ("REDUCE_MEDIAN", "median"),
            ("REDUCE_STD", "std"),
        ],
    ),
    (
        "match_mode",
        &[("EXACT", "exact"), ("SUBTYPES", "subtypes")],
    ),
];

#[test]
fn c_enum_constants_spell_the_corpus_canonical_spellings() {
    let corpus: Value = serde_json::from_str(ENUM_SPELLINGS).unwrap();
    for (kind, constants) in ENUM_CONSTANTS {
        let case = corpus["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["kind"] == *kind)
            .unwrap_or_else(|| panic!("corpus lost the {kind} case"));
        let canonical: BTreeSet<&str> = case["expected"]["details"]["accepted"]["value"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap())
            .filter(|spelling| {
                type_bridge_orm::canonical_enum_spelling(kind, spelling) == Ok(*spelling)
            })
            .collect();
        let spelled: BTreeSet<&str> = constants.iter().map(|(_, spelling)| *spelling).collect();
        assert_eq!(spelled, canonical, "{kind}");
        for (value, (name, _)) in (1..).zip(constants.iter()) {
            let define = format!("#define TYPE_BRIDGE_PLAN_STEP_{name} {value}u\n");
            assert!(
                HEADER.contains(&define),
                "{kind}: the header lacks {define}"
            );
        }
    }
}

/// An integer outside a C enum's constants is refused, never coerced.
#[test]
fn out_of_range_enum_constants_are_refused() {
    let fixture = Fixture::new();
    let beyond = |kind: &str| {
        let (_, constants) = ENUM_CONSTANTS
            .iter()
            .find(|(name, _)| *name == kind)
            .unwrap();
        u32::try_from(constants.len()).unwrap() + 1
    };
    let mode = {
        let p = fixture.plan(None);
        let (person, _) = p.model(TypeKind::Entity, "person");
        let mut thing = u32::MAX;
        // SAFETY: a live plan and one writable slot.
        unsafe { type_bridge_plan_step_thing(p.builder, beyond("match_mode"), person, &mut thing) };
        let rows = p.step(|b, out| unsafe { type_bridge_plan_step_of(b, thing, out) });
        p.refusal(rows)
    };
    let direction = {
        let p = fixture.plan(None);
        let person = p.thing(TypeKind::Entity, "person");
        let name = p.person_name(person);
        let rows = p.people();
        // SAFETY: a live plan, one-entry arrays and one writable slot.
        let sorted = p.step(|b, out| unsafe {
            type_bridge_plan_step_sort(b, rows, &name, &beyond("sort_direction"), 1, out)
        });
        p.refusal(sorted)
    };
    let reducer = {
        let p = fixture.plan(None);
        let rows = p.people();
        // SAFETY: a live plan, one-entry arrays and one writable slot.
        let reduced = p.step(|b, out| unsafe {
            type_bridge_plan_step_reduce(
                b,
                rows,
                ptr::null(),
                0,
                &beyond("reducer"),
                &NO_VALUE,
                1,
                out,
            )
        });
        p.refusal(reduced)
    };
    for (kind, refusal) in [
        ("match_mode", mode),
        ("sort_direction", direction),
        ("reducer", reducer),
    ] {
        assert_eq!(refusal, "c_plan_builder_constant_invalid", "{kind}");
    }
}
