//! The C step surface: typed step values on the plan object build,
//! explain offline and refuse misuse in call order, and the compiled C17
//! step programs fire directly and over a proxy against a live TypeDB.

use std::ffi::c_void;
#[cfg(unix)]
use std::fs;
use std::mem::size_of;
#[cfg(not(windows))]
use std::path::{Path, PathBuf};
#[cfg(not(windows))]
use std::process::Command;
use std::ptr;

use type_bridge_c::{
    TypeBridgeByteView, TypeBridgeExecutionDiagnosticViewV1, TypeBridgePlanCondition,
    TypeBridgePlanDateTimeTz, TypeBridgePlanInteger64, TypeBridgePlanStep, TypeBridgePlanString,
    TypeBridgeSchemaPackageDescriptorV1, TypeBridgeStatus,
};
use type_bridge_contract::id::{TypeId, TypeKind};
use type_bridge_contract::projection::{ProjectedTokenIdentity, RuntimeProjection};

#[path = "support/purchase_package.rs"]
mod purchase_package;
#[cfg(not(windows))]
#[path = "support/temp.rs"]
mod temp;

use purchase_package::{PREFIX, PurchasePackage, purchase_package};
#[cfg(not(windows))]
use temp::TempDirectory;

type Builder = c_void;
type TypeBridgeSchemaPackage = c_void;
type TypeBridgeExecutionDiagnostics = c_void;
type Record = c_void;

unsafe extern "C" {
    fn type_bridge_plan_builder_new_with_layout(
        package: *const TypeBridgeSchemaPackage,
        options: *const type_bridge_c::TypeBridgePlanOptionsV1,
        digest: TypeBridgeByteView,
        out: *mut *mut Builder,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_type_token(
        b: *mut Builder,
        model: *const type_bridge_c::TypeBridgeProjectedTokenV1,
        opener: TypeBridgeByteView,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_model_field(b: *mut Builder, model: u32, field: u32) -> u32;
    fn type_bridge_plan_builder_model_role(b: *mut Builder, model: u32, role: u32) -> u32;
    fn type_bridge_plan_datetime_tz_literal(value: TypeBridgeByteView) -> TypeBridgePlanDateTimeTz;
    fn type_bridge_plan_datetime_tz_step_value(
        b: *mut Builder,
        value: TypeBridgePlanDateTimeTz,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_integer_64_literal(value: i64) -> TypeBridgePlanInteger64;
    fn type_bridge_plan_string_literal(value: TypeBridgeByteView) -> TypeBridgePlanString;
    fn type_bridge_plan_integer_64_gt(
        left: TypeBridgePlanInteger64,
        right: TypeBridgePlanInteger64,
    ) -> TypeBridgePlanCondition;
    fn type_bridge_plan_integer_64_sub(
        left: TypeBridgePlanInteger64,
        right: TypeBridgePlanInteger64,
    ) -> TypeBridgePlanInteger64;
    fn type_bridge_schema_package_open(
        descriptor: *const TypeBridgeSchemaPackageDescriptorV1,
        out_package: *mut *mut TypeBridgeSchemaPackage,
        out_diagnostics: *mut *mut c_void,
    ) -> TypeBridgeStatus;
    fn type_bridge_schema_package_close(
        package: *mut *mut TypeBridgeSchemaPackage,
    ) -> TypeBridgeStatus;
    fn type_bridge_execution_diagnostics_get_v1(
        diagnostics: *const TypeBridgeExecutionDiagnostics,
        index: usize,
        out: *mut TypeBridgeExecutionDiagnosticViewV1,
    ) -> TypeBridgeStatus;
    fn type_bridge_execution_diagnostics_close(
        diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_free(builder: *mut *mut Builder);

    fn type_bridge_record_json_load_v1(
        package: *const TypeBridgeSchemaPackage,
        model: *const type_bridge_c::TypeBridgeProjectedTokenV1,
        json: TypeBridgeByteView,
        out_record: *mut *mut Record,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_record_json_text(
        record: *const Record,
        field: *const type_bridge_c::TypeBridgeProjectedTokenV1,
        out_present: *mut bool,
        out_value: *mut *const std::ffi::c_char,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_record_json_integer_64(
        record: *const Record,
        field: *const type_bridge_c::TypeBridgeProjectedTokenV1,
        out_present: *mut bool,
        out_value: *mut i64,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_record_json_close(record: *mut *mut Record) -> TypeBridgeStatus;
}

fn view(bytes: &[u8]) -> TypeBridgeByteView {
    TypeBridgeByteView {
        data: bytes.as_ptr(),
        length: bytes.len(),
    }
}

/// Bytes of one generated `static const uint8_t` array (or its chunks).
fn emitted_array(source: &str, name: &str) -> Vec<u8> {
    fn parse(source: &str, symbol: &str) -> Option<Vec<u8>> {
        let marker = format!("static const uint8_t {symbol}[] = {{\n");
        let body = source.split_once(&marker)?.1.split_once("};\n")?.0;
        Some(
            body.split([',', '\n'])
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(|item| {
                    let hex = item
                        .strip_prefix("0x")
                        .and_then(|item| item.strip_suffix('u'))
                        .expect("generated byte literal");
                    u8::from_str_radix(hex, 16).expect("generated byte literal is hex")
                })
                .collect(),
        )
    }
    parse(source, name).unwrap_or_else(|| {
        (0..)
            .map_while(|index| parse(source, &format!("{name}_chunk_{index}")))
            .flatten()
            .collect()
    })
}

/// An open package handle over the emitted purchase descriptor bytes, with
/// the projection its generated code takes tokens from.
struct OpenPackage {
    handle: *mut TypeBridgeSchemaPackage,
    projection: RuntimeProjection,
    _bytes: Vec<Vec<u8>>,
}

impl OpenPackage {
    fn new(fixture: &PurchasePackage) -> Self {
        let source = fixture.source("src/models.c");
        let bytes: Vec<Vec<u8>> = [
            "schema_authority_json",
            "declared_schema_json",
            "runtime_projection_json",
            "semantic_fingerprint_json",
            "binding_fingerprint_json",
            "managed_scope",
            "semantic_profile",
        ]
        .iter()
        .map(|name| emitted_array(source, &format!("{PREFIX}_{name}")))
        .collect();
        let descriptor = TypeBridgeSchemaPackageDescriptorV1 {
            struct_size: u32::try_from(size_of::<TypeBridgeSchemaPackageDescriptorV1>()).unwrap(),
            abi_major: type_bridge_contract::projection::TYPE_BRIDGE_C_ABI_MAJOR,
            abi_minor: type_bridge_contract::projection::TYPE_BRIDGE_C_ABI_MINOR,
            schema_authority_json: view(&bytes[0]),
            declared_schema_json: view(&bytes[1]),
            runtime_projection_json: view(&bytes[2]),
            semantic_fingerprint_json: view(&bytes[3]),
            binding_fingerprint_json: view(&bytes[4]),
            managed_scope: view(&bytes[5]),
            semantic_profile: view(&bytes[6]),
            reserved: [0; 4],
        };
        let mut handle = ptr::null_mut();
        let mut diagnostics = ptr::null_mut();
        // SAFETY: the descriptor views and both output slots live for the call.
        let status =
            unsafe { type_bridge_schema_package_open(&descriptor, &mut handle, &mut diagnostics) };
        assert_eq!(status, TypeBridgeStatus::Ok, "the purchase package opens");
        Self {
            handle,
            projection: fixture.projection.clone(),
            _bytes: bytes,
        }
    }
}

impl Drop for OpenPackage {
    fn drop(&mut self) {
        // SAFETY: the package handle is owned here.
        unsafe { type_bridge_schema_package_close(&mut self.handle) };
    }
}

/// The first diagnostic's code; closes the live handle.
fn take_code(mut diagnostics: *mut TypeBridgeExecutionDiagnostics) -> String {
    // SAFETY: the diagnostics handle is live; the view borrows it.
    unsafe {
        let mut item = std::mem::MaybeUninit::<TypeBridgeExecutionDiagnosticViewV1>::uninit();
        assert_eq!(
            type_bridge_execution_diagnostics_get_v1(diagnostics, 0, item.as_mut_ptr()),
            TypeBridgeStatus::Ok
        );
        let item = item.assume_init();
        let code = std::slice::from_raw_parts(item.code.data, item.code.length).to_vec();
        type_bridge_execution_diagnostics_close(&mut diagnostics);
        String::from_utf8(code).unwrap()
    }
}

/// Owned step plan under a package; its calls must keep the pointer
/// contract.
struct B<'a>(*mut Builder, &'a OpenPackage);

impl B<'_> {
    /// Run a call that writes one id and expect `OK`.
    fn id(&self, call: impl FnOnce(*mut Builder, *mut u32) -> TypeBridgeStatus) -> u32 {
        let mut out = u32::MAX;
        assert_eq!(call(self.0, &mut out), TypeBridgeStatus::Ok);
        out
    }

    fn step(
        &self,
        call: impl FnOnce(*mut Builder, *mut TypeBridgePlanStep) -> TypeBridgeStatus,
    ) -> TypeBridgePlanStep {
        let mut out = TypeBridgePlanStep::default();
        assert_eq!(call(self.0, &mut out), TypeBridgeStatus::Ok);
        out
    }

    fn text(&self, label: &str) -> TypeBridgeByteView {
        view(label.as_bytes())
    }

    /// The model named `label`, admitted by its generated token as the
    /// generated code admits it: its type id, token ordinal and query tokens.
    fn model(
        &self,
        label: &str,
    ) -> (
        u32,
        u32,
        &type_bridge_contract::projection::QueryTokenProjection,
    ) {
        let projection = &self.1.projection;
        let (id, model) = projection
            .models()
            .iter()
            .find(|(id, _)| id.label().as_str() == label)
            .unwrap_or_else(|| panic!("the package has no model {label}"));
        let token = token(projection, ProjectedTokenIdentity::Model(id.clone()));
        // SAFETY: a live plan, a readable token and view, one writable slot.
        let ty = self.id(|b, out| unsafe {
            type_bridge_plan_builder_type_token(b, &token, self.text("step_abi"), out)
        });
        (ty, token.ordinal, model.query_tokens())
    }

    /// The plan's type id of the model `label`.
    fn ty(&self, label: &str) -> u32 {
        self.model(label).0
    }

    /// The plan's field id of `model`'s `attribute`, by its generated index.
    fn owns(&self, model: &str, attribute: &str) -> u32 {
        let (_, ordinal, tokens) = self.model(model);
        let index = tokens
            .fields()
            .keys()
            .position(|field| field.attribute().label().as_str() == attribute)
            .unwrap_or_else(|| panic!("{model} owns no {attribute}"));
        // SAFETY: a live plan; the model is admitted above.
        unsafe { type_bridge_plan_builder_model_field(self.0, ordinal, index as u32) }
    }

    /// The plan's role id of `relation`'s `role`, by its generated index.
    fn role(&self, relation: &str, role: &str) -> u32 {
        let (_, ordinal, tokens) = self.model(relation);
        let index = tokens
            .roles()
            .keys()
            .position(|id| id.label().as_str() == role)
            .unwrap_or_else(|| panic!("{relation} relates no {role}"));
        // SAFETY: a live plan; the model is admitted above.
        unsafe { type_bridge_plan_builder_model_role(self.0, ordinal, index as u32) }
    }
}

impl Drop for B<'_> {
    fn drop(&mut self) {
        // SAFETY: the builder handle is owned here.
        unsafe { type_bridge_plan_builder_free(&mut self.0) };
        assert!(self.0.is_null());
    }
}

/// The shared library the compiled consumers link, when the run asks for
/// them (`TYPE_BRIDGE_C_REQUIRE_SHARED_CONSUMER=1`).
#[cfg(unix)]
fn native_library() -> Option<PathBuf> {
    match std::env::var("TYPE_BRIDGE_C_REQUIRE_SHARED_CONSUMER").as_deref() {
        Ok("1") => {}
        _ => return None,
    }
    if let Some(path) = std::env::var_os("TYPE_BRIDGE_C_SHARED_LIBRARY") {
        return Some(PathBuf::from(path));
    }
    let filename = format!(
        "{}type_bridge_c{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    let found = std::env::current_exe()
        .expect("test executable path")
        .ancestors()
        .skip(1)
        .take(6)
        .map(|directory| directory.join(&filename))
        .find(|candidate| candidate.is_file());
    Some(found.expect("run `cargo build -p type-bridge-c --lib` before the shared consumer tests"))
}

/// The generated token of the item model.
fn item_model_token(fixture: &PurchasePackage) -> type_bridge_c::TypeBridgeProjectedTokenV1 {
    token(
        &fixture.projection,
        ProjectedTokenIdentity::Model(TypeId::new(TypeKind::Entity, "item").unwrap()),
    )
}

fn item_field_token(
    fixture: &PurchasePackage,
    attribute: &str,
) -> type_bridge_c::TypeBridgeProjectedTokenV1 {
    use type_bridge_contract::id::AttributeId;
    use type_bridge_contract::schema::OwnsFactId;
    let owner = TypeId::new(TypeKind::Entity, "item").unwrap();
    let field = OwnsFactId::new(owner.clone(), AttributeId::new(attribute).unwrap()).unwrap();
    token(
        &fixture.projection,
        ProjectedTokenIdentity::Field { owner, field },
    )
}

fn token(
    projection: &RuntimeProjection,
    identity: ProjectedTokenIdentity,
) -> type_bridge_c::TypeBridgeProjectedTokenV1 {
    type_bridge_c::TypeBridgeProjectedTokenV1 {
        struct_size: size_of::<type_bridge_c::TypeBridgeProjectedTokenV1>() as u32,
        version: 1,
        kind: identity.kind().as_u32(),
        ordinal: projection.projected_token_ordinal(&identity).unwrap(),
        projection_digest: projection
            .projection_fingerprint()
            .as_fingerprint()
            .digest()
            .bytes(),
        reserved: [0; 4],
    }
}

type StagedStep = c_void;
type CanonicalBytes = c_void;
type Runtime = c_void;
type Database = c_void;
type StagedTransaction = c_void;
type RowsResult = c_void;

const STEP_ROWS: u32 = 0;
const STEP_COUNT: u32 = 3;
const STEP_EXACT: u32 = 1;

unsafe extern "C" {
    fn type_bridge_plan_step_thing_value(
        b: *mut Builder,
        thing: u32,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_integer_64_step_function(
        b: *mut Builder,
        function: *const type_bridge_c::TypeBridgeProjectedTokenV1,
        arguments: *const u32,
        count: usize,
    ) -> TypeBridgePlanInteger64;
    fn type_bridge_plan_step_thing_key(
        b: *mut Builder,
        ty: u32,
        field: u32,
        value: u32,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_thing_and(
        b: *mut Builder,
        thing: u32,
        condition: TypeBridgePlanCondition,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_integer_64_step_field(
        b: *mut Builder,
        thing: u32,
        field: u32,
    ) -> TypeBridgePlanInteger64;
    fn type_bridge_plan_integer_64_step_value(
        b: *mut Builder,
        value: TypeBridgePlanInteger64,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_string_step_value(
        b: *mut Builder,
        value: TypeBridgePlanString,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_integer_64_le(
        left: TypeBridgePlanInteger64,
        right: TypeBridgePlanInteger64,
    ) -> TypeBridgePlanCondition;
    fn type_bridge_plan_step_set(
        b: *mut Builder,
        thing: u32,
        fields: *const u32,
        values: *const u32,
        count: usize,
        out: *mut TypeBridgePlanStep,
    ) -> TypeBridgeStatus;
    #[allow(clippy::too_many_arguments)]
    fn type_bridge_plan_step_insert(
        b: *mut Builder,
        ty: u32,
        put: u8,
        fields: *const u32,
        values: *const u32,
        field_count: usize,
        roles: *const u32,
        players: *const u32,
        player_count: usize,
        out_step: *mut TypeBridgePlanStep,
        out_thing: *mut u32,
    ) -> TypeBridgeStatus;
    #[allow(clippy::too_many_arguments)]
    fn type_bridge_plan_step_insert_rows(
        b: *mut Builder,
        ty: u32,
        put: u8,
        fields: *const u32,
        field_count: usize,
        values: *const u32,
        roles: *const u32,
        role_count: usize,
        players: *const u32,
        row_count: usize,
        out: *mut TypeBridgePlanStep,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_explain(
        b: *mut Builder,
        steps: *const TypeBridgePlanStep,
        count: usize,
        result: u32,
        out: *mut *mut CanonicalBytes,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_plan_bytes(
        b: *mut Builder,
        steps: *const TypeBridgePlanStep,
        count: usize,
        result: u32,
        out: *mut *mut CanonicalBytes,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_thing(
        b: *mut Builder,
        mode: u32,
        ty: u32,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_of(
        b: *mut Builder,
        thing: u32,
        out: *mut TypeBridgePlanStep,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_step_links(
        b: *mut Builder,
        relation: u32,
        role: u32,
        player: u32,
    ) -> TypeBridgePlanCondition;
    fn type_bridge_plan_step_has(
        b: *mut Builder,
        thing: u32,
        field: u32,
        present: u8,
    ) -> TypeBridgePlanCondition;
    fn type_bridge_plan_step_is(
        b: *mut Builder,
        thing: u32,
        ty: u32,
        subtypes: u8,
    ) -> TypeBridgePlanCondition;
    fn type_bridge_plan_step_not(
        b: *mut Builder,
        condition: TypeBridgePlanCondition,
    ) -> TypeBridgePlanCondition;
    fn type_bridge_plan_step_any(
        b: *mut Builder,
        conditions: *const TypeBridgePlanCondition,
        count: usize,
    ) -> TypeBridgePlanCondition;
    fn type_bridge_plan_step_iid_in(
        b: *mut Builder,
        thing: u32,
        iids: *const *const Iid,
        count: usize,
    ) -> TypeBridgePlanCondition;
    fn type_bridge_iid_open(text: TypeBridgeByteView, out: *mut *mut Iid) -> TypeBridgeStatus;
    fn type_bridge_iid_close(iid: *mut *mut Iid) -> TypeBridgeStatus;
    fn type_bridge_plan_step_all(
        b: *mut Builder,
        conditions: *const TypeBridgePlanCondition,
        count: usize,
    ) -> TypeBridgePlanCondition;
    #[allow(clippy::too_many_arguments)]
    fn type_bridge_staged_transaction_stage_step(
        transaction: *mut StagedTransaction,
        b: *mut Builder,
        steps: *const TypeBridgePlanStep,
        count: usize,
        result: u32,
        out: *mut *mut StagedStep,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_staged_step_rows(
        staged: *const StagedStep,
        out: *mut *mut RowsResult,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_staged_step_free(staged: *mut *mut StagedStep);
    fn type_bridge_rows_result_integer_64(
        rows: *const RowsResult,
        row: usize,
        column: usize,
        out: *mut i64,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_rows_result_free(rows: *mut *mut RowsResult);
    fn type_bridge_canonical_bytes_view(
        bytes: *const CanonicalBytes,
        out: *mut TypeBridgeByteView,
    ) -> TypeBridgeStatus;
    fn type_bridge_canonical_bytes_close(bytes: *mut *mut CanonicalBytes) -> TypeBridgeStatus;
    fn type_bridge_runtime_open_v1(
        config: *const type_bridge_c::TypeBridgeRuntimeConfigV1,
        out: *mut *mut Runtime,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_runtime_close(
        runtime: *mut *mut Runtime,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    #[allow(clippy::too_many_arguments)]
    fn type_bridge_database_open_with_query_limits(
        runtime: *const Runtime,
        package: *const TypeBridgeSchemaPackage,
        config: *const type_bridge_c::TypeBridgeDatabaseConfig,
        limits: *const c_void,
        limit_count: usize,
        cancellation: *const c_void,
        out: *mut *mut Database,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_database_close(
        database: *mut *mut Database,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_database_transaction(
        database: *const Database,
        kind: u32,
        out: *mut *mut StagedTransaction,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_staged_transaction_commit(
        transaction: *mut StagedTransaction,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_staged_transaction_close(transaction: *mut *mut StagedTransaction);
}

/// Take a canonical bytes handle's text and close it.
fn take_bytes(mut bytes: *mut CanonicalBytes) -> String {
    let mut view = TypeBridgeByteView {
        data: ptr::null(),
        length: 0,
    };
    // SAFETY: a live handle owned here and one writable view slot.
    unsafe {
        assert_eq!(
            type_bridge_canonical_bytes_view(bytes, &mut view),
            TypeBridgeStatus::Ok
        );
        let text = std::slice::from_raw_parts(view.data, view.length).to_vec();
        type_bridge_canonical_bytes_close(&mut bytes);
        String::from_utf8(text).unwrap()
    }
}

/// A step plan captured under `package`, opened as the generated
/// `<prefix>_plan_open` opens it.
fn step_plan(package: &OpenPackage) -> B<'_> {
    let digest =
        type_bridge_contract::projection::c_view::CViewLayouts::for_projection(&package.projection)
            .unwrap()
            .digest();
    let (mut pointer, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: a live package, a readable digest and two writable outputs.
    unsafe {
        assert_eq!(
            type_bridge_plan_builder_new_with_layout(
                package.handle,
                ptr::null(),
                view(&digest),
                &mut pointer,
                &mut diagnostics,
            ),
            TypeBridgeStatus::Ok
        );
    }
    assert!(diagnostics.is_null());
    B(pointer, package)
}

/// The design's purchase as native steps on the plan object, with typed
/// values: the item in stock, a buyer who can pay, take one, charge the
/// price, record the purchase.
fn step_purchase(p: &B, order: &str) -> [TypeBridgePlanStep; 3] {
    // SAFETY (every call below): a live builder, valid views and arrays,
    // and one writable output slot per id.
    unsafe {
        let (item_type, account_type) = (p.ty("item"), p.ty("account"));
        let purchase_type = p.ty("purchase");
        let item_key = p.owns("item", "item-id");
        let account_key = p.owns("account", "account-id");
        let stock = p.owns("item", "stock");
        let price = p.owns("item", "price");
        let balance = p.owns("account", "balance");
        let order_id = p.owns("purchase", "order-id");
        let (buyer_role, item_role) = (p.role("purchase", "buyer"), p.role("purchase", "item"));
        let text = |value: &str| {
            p.id(|b, out| {
                type_bridge_plan_string_step_value(
                    b,
                    type_bridge_plan_string_literal(p.text(value)),
                    out,
                )
            })
        };
        let field = |thing, field| type_bridge_plan_integer_64_step_field(p.0, thing, field);
        let value = |value| p.id(|b, out| type_bridge_plan_integer_64_step_value(b, value, out));
        let and = |thing, condition| {
            p.id(|b, out| type_bridge_plan_step_thing_and(b, thing, condition, out))
        };
        let key = |ty, field, value| {
            p.id(|b, out| type_bridge_plan_step_thing_key(b, ty, field, value, out))
        };
        let one = || type_bridge_plan_integer_64_literal(1);

        let item = key(item_type, item_key, text("I1"));
        let item = and(
            item,
            type_bridge_plan_integer_64_gt(
                field(item, stock),
                type_bridge_plan_integer_64_literal(0),
            ),
        );
        let buyer = key(account_type, account_key, text("A1"));
        let buyer = and(
            buyer,
            type_bridge_plan_integer_64_le(field(item, price), field(buyer, balance)),
        );
        let set = |thing, field, value| {
            p.step(|b, out| type_bridge_plan_step_set(b, thing, &field, &value, 1, out))
        };
        let take = set(
            item,
            stock,
            value(type_bridge_plan_integer_64_sub(field(item, stock), one())),
        );
        let charge = set(
            buyer,
            balance,
            value(type_bridge_plan_integer_64_sub(
                field(buyer, balance),
                field(item, price),
            )),
        );
        let (fields, values) = ([order_id], [text(order)]);
        let (roles, players) = ([buyer_role, item_role], [buyer, item]);
        let mut record = TypeBridgePlanStep::default();
        let mut created = u32::MAX;
        assert_eq!(
            type_bridge_plan_step_insert(
                p.0,
                purchase_type,
                0,
                fields.as_ptr(),
                values.as_ptr(),
                1,
                roles.as_ptr(),
                players.as_ptr(),
                2,
                &mut record,
                &mut created,
            ),
            TypeBridgeStatus::Ok
        );
        [take, charge, record]
    }
}

fn explain_steps(p: &B, steps: &[TypeBridgePlanStep], result: u32) -> String {
    let mut bytes = ptr::null_mut();
    let mut diagnostics = ptr::null_mut();
    // SAFETY: a live plan, a readable id array and two distinct output slots.
    let status = unsafe {
        type_bridge_plan_step_explain(
            p.0,
            steps.as_ptr(),
            steps.len(),
            result,
            &mut bytes,
            &mut diagnostics,
        )
    };
    if status != TypeBridgeStatus::Ok {
        panic!("the statement does not explain: {}", take_code(diagnostics));
    }
    assert!(diagnostics.is_null());
    take_bytes(bytes)
}

/// Typed conditions from the condition calls refine a step thing and lower
/// into its statement; a poisoned or foreign condition is refused there.
#[test]
fn typed_step_conditions_refine_things_and_refuse_poison_and_other_plans() {
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    let p = step_plan(&package);
    // SAFETY (every call below): a live builder, readable condition arrays
    // and one writable output slot per id.
    unsafe {
        let (item_type, purchase_type) = (p.ty("item"), p.ty("purchase"));
        let (stock, price) = (p.owns("item", "stock"), p.owns("item", "price"));
        let item_role = p.role("purchase", "item");
        let thing = |ty| p.id(|b, out| type_bridge_plan_step_thing(b, STEP_EXACT, ty, out));
        let (item, purchase) = (thing(item_type), thing(purchase_type));
        let either = [
            type_bridge_plan_step_has(p.0, item, stock, 1),
            type_bridge_plan_step_not(p.0, type_bridge_plan_step_has(p.0, item, price, 1)),
        ];
        let every = [
            type_bridge_plan_step_any(p.0, either.as_ptr(), either.len()),
            type_bridge_plan_step_is(p.0, item, item_type, 0),
            type_bridge_plan_step_links(p.0, purchase, item_role, item),
        ];
        let refined = p.id(|b, out| {
            type_bridge_plan_step_thing_and(
                b,
                item,
                type_bridge_plan_step_all(b, every.as_ptr(), every.len()),
                out,
            )
        });
        let rows = p.step(|b, out| type_bridge_plan_step_of(b, refined, out));
        let explained = explain_steps(&p, &[rows], STEP_ROWS);
        let statement = explained.split("\n\n").next().unwrap();
        for part in ["has stock", "not {", "or {", "isa! ", "links (item:"] {
            assert!(statement.contains(part), "{part} in {statement}");
        }

        let refused = |make_condition: &dyn Fn(*mut Builder) -> TypeBridgePlanCondition,
                       expected: &str| {
            let p = step_plan(&package);
            let ty = p.ty("item");
            let item = p.id(|b, out| type_bridge_plan_step_thing(b, STEP_EXACT, ty, out));
            let condition = make_condition(p.0);
            let item = p.id(|b, out| type_bridge_plan_step_thing_and(b, item, condition, out));
            let rows = p.step(|b, out| type_bridge_plan_step_of(b, item, out));
            let (mut bytes, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
            assert_eq!(
                type_bridge_plan_step_explain(
                    p.0,
                    &rows,
                    1,
                    STEP_ROWS,
                    &mut bytes,
                    &mut diagnostics
                ),
                TypeBridgeStatus::InvalidArgument
            );
            assert!(bytes.is_null());
            assert_eq!(take_code(diagnostics), expected);
        };
        refused(
            &|_| type_bridge_plan_step_not(ptr::null_mut(), every[0]),
            "c_plan_constructor_missing_builder",
        );
        refused(&|_| every[0], "c_plan_builder_id_unknown");
        refused(
            &|b| type_bridge_plan_step_any(b, ptr::null(), 0),
            "empty_predicate",
        );
        refused(
            &|b| type_bridge_plan_step_all(b, ptr::null(), 0),
            "empty_predicate",
        );
    }
}

/// A reduce reads its groups and reductions from the reduced thing, so a
/// field that thing does not own is refused when the statement is built,
/// as TypeDB refuses the query; the same fields of their owner reduce.
#[test]
fn c_step_reduce_refuses_a_field_its_thing_does_not_own() {
    const SUM: u32 = 2;
    let package = OpenPackage::new(&purchase_package());
    // Sum `summed` per `grouped`, both read from an item; Err is the code.
    let explain_reduce = |grouped: (&str, &str), summed: (&str, &str)| {
        let p = step_plan(&package);
        // SAFETY (every call below): a live builder, readable id arrays and
        // one writable output slot per id.
        unsafe {
            let item = p.id(|b, out| type_bridge_plan_step_thing(b, STEP_EXACT, p.ty("item"), out));
            let value = |(model, attribute)| {
                let field =
                    type_bridge_plan_integer_64_step_field(p.0, item, p.owns(model, attribute));
                p.id(|b, out| type_bridge_plan_integer_64_step_value(b, field, out))
            };
            let (group, total) = (value(grouped), value(summed));
            let rows = p.step(|b, out| type_bridge_plan_step_of(b, item, out));
            let reduced = p.step(|b, out| {
                type_bridge_plan_step_reduce(b, rows, &group, 1, &SUM, &total, 1, out)
            });
            let (mut bytes, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
            match type_bridge_plan_step_explain(
                p.0,
                &reduced,
                1,
                STEP_ROWS,
                &mut bytes,
                &mut diagnostics,
            ) {
                TypeBridgeStatus::Ok => Ok(take_bytes(bytes)),
                _ => Err(take_code(diagnostics)),
            }
        }
    };
    let explained = explain_reduce(("item", "stock"), ("item", "price")).unwrap();
    assert!(
        explained.contains("reduce") && explained.contains("sum("),
        "{explained}"
    );
    // An item owns no balance: neither as the sum nor as the group.
    for (grouped, summed) in [
        (("item", "stock"), ("account", "balance")),
        (("account", "balance"), ("item", "price")),
    ] {
        assert_eq!(
            explain_reduce(grouped, summed),
            Err("query_plan_undeclared_owns".to_owned()),
            "{grouped:?} {summed:?}"
        );
    }
}

/// A thing as a reduce's group is TypeQL's `groupby $item`: one row per
/// item, its cell the item's model. As a sort key the statement refuses it,
/// since a thing is a value only as a group or a function's argument.
#[test]
fn c_step_reduce_groups_by_a_thing_and_sorts_by_none() {
    const COUNT: u32 = 1;
    const ASCENDING: u32 = 1;
    let package = OpenPackage::new(&purchase_package());
    let p = step_plan(&package);
    // SAFETY (every call below): a live builder, readable id arrays and one
    // writable output slot per id.
    unsafe {
        let item = p.id(|b, out| type_bridge_plan_step_thing(b, STEP_EXACT, p.ty("item"), out));
        let group = p.id(|b, out| type_bridge_plan_step_thing_value(b, item, out));
        let rows = p.step(|b, out| type_bridge_plan_step_of(b, item, out));
        let reduced = p.step(|b, out| {
            type_bridge_plan_step_reduce(b, rows, &group, 1, &COUNT, &u32::MAX, 1, out)
        });
        let explained = explain_steps(&p, &[reduced], STEP_ROWS);
        let statement = explained.split("\n\n").next().unwrap();
        assert!(statement.contains("= count groupby $item;"), "{statement}");
        let sorted =
            p.step(|b, out| type_bridge_plan_step_sort(b, rows, &group, &ASCENDING, 1, out));
        let (mut bytes, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
        assert_ne!(
            type_bridge_plan_step_explain(p.0, &sorted, 1, STEP_ROWS, &mut bytes, &mut diagnostics),
            TypeBridgeStatus::Ok
        );
        assert!(bytes.is_null());
        assert_eq!(take_code(diagnostics), "query_plan_step_thing_value");
    }
}

/// A scalar schema function over a thing and a scalar is TypeQL's call
/// in the match, nested in its own argument too; a token of another kind
/// is refused when the statement is built.
#[test]
fn c_step_function_calls_a_schema_function_by_its_token() {
    let source = format!(
        "{}functions:
  stock-at-least:
    parameters:
      - {{ name: item, type: item }}
      - {{ name: minimum, type: integer }}
    returns: {{ scalar: integer }}
    body:
      typeql: |-
        match
          $item has stock $stock-attribute;
          let $stock = $stock-attribute;
          $stock >= $minimum;
        return first $stock;
",
        purchase_package::keyed_source()
    );
    let fixture = purchase_package::package_from_source(&source, PREFIX);
    let package = OpenPackage::new(&fixture);
    let function = token(
        &fixture.projection,
        ProjectedTokenIdentity::Function(
            type_bridge_contract::id::FunctionId::new("stock-at-least").unwrap(),
        ),
    );
    // Items whose stock the function admits from `minimum`, called through
    // `function`, once or nested in its own argument.
    let explained = |function: &type_bridge_c::TypeBridgeProjectedTokenV1, nested: bool| {
        let p = step_plan(&package);
        // SAFETY (every call below): a live builder, a readable token and
        // id arrays, and one writable output slot per id.
        unsafe {
            let item = p.id(|b, out| type_bridge_plan_step_thing(b, STEP_EXACT, p.ty("item"), out));
            // Admit the model first: a recorded refusal fails later admissions.
            let stock = type_bridge_plan_integer_64_step_field(p.0, item, p.owns("item", "stock"));
            let call = |minimum: TypeBridgePlanInteger64| {
                let thing = p.id(|b, out| type_bridge_plan_step_thing_value(b, item, out));
                let minimum =
                    p.id(|b, out| type_bridge_plan_integer_64_step_value(b, minimum, out));
                type_bridge_plan_integer_64_step_function(
                    p.0,
                    function,
                    [thing, minimum].as_ptr(),
                    2,
                )
            };
            let mut admitted = call(type_bridge_plan_integer_64_literal(3));
            if nested {
                admitted = call(admitted);
            }
            let chosen = p.id(|b, out| {
                let condition = type_bridge_plan_integer_64_le(stock, admitted);
                type_bridge_plan_step_thing_and(b, item, condition, out)
            });
            let rows = p.step(|b, out| type_bridge_plan_step_of(b, chosen, out));
            let (mut bytes, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
            match type_bridge_plan_step_explain(
                p.0,
                &rows,
                1,
                STEP_ROWS,
                &mut bytes,
                &mut diagnostics,
            ) {
                TypeBridgeStatus::Ok => Ok(take_bytes(bytes)),
                _ => Err(take_code(diagnostics)),
            }
        }
    };
    let once = explained(&function, false).unwrap();
    let statement = once.split("\n\n").next().unwrap();
    assert_eq!(
        statement.matches("stock-at-least($item, ").count(),
        1,
        "{statement}"
    );
    let nested = explained(&function, true).unwrap();
    let statement = nested.split("\n\n").next().unwrap();
    assert_eq!(
        statement.matches("stock-at-least($item, ").count(),
        2,
        "{statement}"
    );
    assert_eq!(
        explained(&item_model_token(&fixture), false),
        Err("c_projected_token_layout_invalid".to_owned())
    );
}

#[test]
fn c_step_purchase_builds_and_explains_the_recorded_purchase_offline() {
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    let p = step_plan(&package);
    let steps = step_purchase(&p, "O1");
    // The C statement builds exactly the plan of the independently recorded
    // purchase, one canonical plan per line, and explains its text.
    let recorded = fixture.step_recording("O1", "I1", "A1");
    let (mut bytes, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: a live plan, a readable step array and two distinct output slots.
    let status = unsafe {
        type_bridge_plan_step_plan_bytes(
            p.0,
            steps.as_ptr(),
            steps.len(),
            STEP_COUNT,
            &mut bytes,
            &mut diagnostics,
        )
    };
    assert_eq!(status, TypeBridgeStatus::Ok);
    assert!(diagnostics.is_null());
    let mut line = recorded.canonical_bytes().unwrap();
    line.push(b'\n');
    assert_eq!(take_bytes(bytes).into_bytes(), line);
    let expected = type_bridge_orm::execution_program::ExecutionProgram::Bound(
        std::slice::from_ref(&recorded),
    )
    .explain()
    .unwrap()
    .text();
    assert_eq!(explain_steps(&p, &steps, STEP_COUNT), expected);
    // The same plan can also explain fetching the purchase it wrote.
    let explained = explain_steps(&p, &steps, STEP_ROWS);
    let statement = explained.split("\n\n").next().unwrap();
    assert!(
        statement.contains("insert") && statement.contains("fetch"),
        "{statement}"
    );
}

#[test]
fn c_step_rows_and_unset_build_and_explain_as_text() {
    const NO_VALUE: u32 = u32::MAX;
    let package = OpenPackage::new(&purchase_package());
    let p = step_plan(&package);
    // SAFETY: the plan is live and the views, id arrays and output slots are valid.
    unsafe {
        let ty = p.ty("item");
        let owns = |label: &str| p.owns("item", label);
        let fields = [owns("item-id"), owns("price")];
        let key = |value: &str| {
            p.id(|b, out| {
                type_bridge_plan_string_step_value(
                    b,
                    type_bridge_plan_string_literal(p.text(value)),
                    out,
                )
            })
        };
        let price = p.id(|b, out| {
            type_bridge_plan_integer_64_step_value(b, type_bridge_plan_integer_64_literal(5), out)
        });
        let values = [key("N1"), price, key("N2"), NO_VALUE];
        let insert = p.step(|b, out| {
            type_bridge_plan_step_insert_rows(
                b,
                ty,
                0,
                fields.as_ptr(),
                fields.len(),
                values.as_ptr(),
                std::ptr::null(),
                0,
                std::ptr::null(),
                2,
                out,
            )
        });
        let item = p.id(|b, out| type_bridge_plan_step_thing(b, STEP_EXACT, ty, out));
        let unset =
            p.step(|b, out| type_bridge_plan_step_set(b, item, &fields[1], &NO_VALUE, 1, out));
        let inserted = explain_steps(&p, &[insert], STEP_ROWS);
        let cleared = explain_steps(&p, &[unset], STEP_ROWS);
        let fetch = r#"fetch { "_iid": iid($item), "_type": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $item.*}};"#;
        let with_price = "given $item_item_id: string, $item_price: integer; \
            insert $item isa item, has item-id == $item_item_id, has price == $item_price;";
        let key_only =
            "given $item_item_id: string; insert $item isa item, has item-id == $item_item_id;";
        assert_eq!(
            inserted,
            format!("{with_price} {fetch}\n\n{key_only} {fetch}")
        );
        assert_eq!(cleared.split("\n\n").count(), 1);
        assert!(cleared.starts_with("match $item isa! item;"));
        assert!(
            cleared.contains("delete if { isset $PlanHas1x0; } then { has $PlanHas1x0 of $item; }"),
            "{cleared}"
        );
        assert!(cleared.ends_with(fetch));
        let mixed_fields = [fields[1], owns("stock")];
        let mixed = p.step(|b, out| {
            type_bridge_plan_step_set(
                b,
                item,
                mixed_fields.as_ptr(),
                [NO_VALUE, price].as_ptr(),
                2,
                out,
            )
        });
        let mixed = explain_steps(&p, &[mixed], STEP_ROWS);
        assert!(
            mixed.find("update").unwrap() < mixed.find("delete").unwrap(),
            "{mixed}"
        );
        let set =
            p.step(|b, out| type_bridge_plan_step_set(b, item, &mixed_fields[1], &price, 1, out));
        // A clear then a set of the same field run in that order, as
        // TypeDB runs them: `delete has $s of $p; insert $p has score 7;`
        // leaves the 7.
        let cleared_then_set = explain_steps(&p, &[unset, set], STEP_ROWS);
        assert!(
            cleared_then_set.find("delete").unwrap() < cleared_then_set.find("update").unwrap(),
            "{cleared_then_set}"
        );
        let clear_key =
            p.step(|b, out| type_bridge_plan_step_set(b, item, &fields[0], &NO_VALUE, 1, out));
        let (mut bytes, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
        assert_ne!(
            type_bridge_plan_step_explain(
                p.0,
                &clear_key,
                1,
                STEP_ROWS,
                &mut bytes,
                &mut diagnostics
            ),
            TypeBridgeStatus::Ok
        );
        assert!(bytes.is_null());
        assert_eq!(take_code(diagnostics), "query_plan_required_field_delete");
    }
}

/// A lookup by a field that is no key counts every item it matches, as
/// TypeQL's `has` does (`match $item isa item, has stock == 1;`). Fails if
/// the lookup is refused.
#[test]
fn c_step_get_by_a_field_that_is_no_key_counts_every_match() {
    let package = OpenPackage::new(&purchase_package());
    let p = step_plan(&package);
    // SAFETY: the plan is live and each call has distinct writable outputs.
    let rows = unsafe {
        let (item, stock) = (p.ty("item"), p.owns("item", "stock"));
        let one = p.id(|b, out| {
            type_bridge_plan_integer_64_step_value(b, type_bridge_plan_integer_64_literal(1), out)
        });
        let thing = p.id(|b, out| type_bridge_plan_step_thing_key(b, item, stock, one, out));
        p.step(|b, out| type_bridge_plan_step_of(b, thing, out))
    };
    let statement = explain_steps(&p, &[rows], STEP_COUNT);
    assert!(statement.contains("has stock"), "{statement}");
    assert!(
        statement.contains("reduce $PlanCount = count;"),
        "{statement}"
    );
}

/// Two counted step purchases stage on one direct C transaction and fire
/// with the walkthrough's answer: one purchase, then none for lack of
/// stock; the database holds one purchase.
#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn c_step_purchase_stages_and_fires_on_a_direct_transaction() {
    let address = std::env::var("TYPEDB_ADDRESS").expect("TYPEDB_ADDRESS");
    let http_port: u32 = std::env::var("TYPEDB_HTTP_PORT")
        .expect("TYPEDB_HTTP_PORT")
        .parse()
        .unwrap();
    let prefix =
        std::env::var("TB_STAGED_DATABASE_PREFIX").unwrap_or_else(|_| "type_bridge_".to_owned());
    let name = format!("{prefix}c_steps_{}", std::process::id());
    let setup = tokio::runtime::Runtime::new().unwrap();
    let admin = setup.block_on(live_purchase_database(&address, http_port, &name, 1));
    let fired = std::panic::catch_unwind(|| {
        let fixture = purchase_package();
        let package = OpenPackage::new(&fixture);
        let p = step_plan(&package);
        let first = step_purchase(&p, "O1");
        let second = step_purchase(&p, "O2");
        let mut errors = ptr::null_mut();
        let mut runtime = ptr::null_mut();
        let mut database = ptr::null_mut();
        let mut transaction = ptr::null_mut();
        let counts;
        // SAFETY: every handle is live for its calls and released here;
        // each call gets distinct writable output slots.
        unsafe {
            let config = type_bridge_c::TypeBridgeRuntimeConfigV1 {
                struct_size: u32::try_from(size_of::<type_bridge_c::TypeBridgeRuntimeConfigV1>())
                    .unwrap(),
                version: 1,
                worker_threads: 1,
                reserved0: 0,
                reserved: [0; 4],
            };
            assert_eq!(
                type_bridge_runtime_open_v1(&config, &mut runtime, &mut errors),
                TypeBridgeStatus::Ok
            );
            let mut connection: type_bridge_c::TypeBridgeDatabaseConfig = std::mem::zeroed();
            connection.struct_size =
                u32::try_from(size_of::<type_bridge_c::TypeBridgeDatabaseConfig>()).unwrap();
            connection.version = 2;
            connection.address = view(address.as_bytes());
            connection.database = view(name.as_bytes());
            connection.username = view(b"admin");
            connection.password = view(b"password");
            connection.http_port = http_port;
            assert_eq!(
                type_bridge_database_open_with_query_limits(
                    runtime,
                    package.handle,
                    &connection,
                    ptr::null(),
                    0,
                    ptr::null(),
                    &mut database,
                    &mut errors,
                ),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_database_transaction(database, 2, &mut transaction, &mut errors),
                TypeBridgeStatus::Ok
            );
            let stage = |steps: &[TypeBridgePlanStep; 3]| {
                let mut staged = ptr::null_mut();
                let mut errors = ptr::null_mut();
                assert_eq!(
                    type_bridge_staged_transaction_stage_step(
                        transaction,
                        p.0,
                        steps.as_ptr(),
                        3,
                        STEP_COUNT,
                        &mut staged,
                        &mut errors
                    ),
                    TypeBridgeStatus::Ok
                );
                staged
            };
            let mut staged = [stage(&first), stage(&second)];
            assert_eq!(
                type_bridge_staged_transaction_commit(transaction, &mut errors),
                TypeBridgeStatus::Ok
            );
            counts = staged.map(|staged| {
                let mut rows = ptr::null_mut();
                let mut errors = ptr::null_mut();
                let mut count = -1;
                assert_eq!(
                    type_bridge_staged_step_rows(staged, &mut rows, &mut errors),
                    TypeBridgeStatus::Ok
                );
                assert_eq!(
                    type_bridge_rows_result_integer_64(rows, 0, 0, &mut count, &mut errors),
                    TypeBridgeStatus::Ok
                );
                type_bridge_rows_result_free(&mut rows);
                count
            });
            for staged in &mut staged {
                type_bridge_staged_step_free(staged);
            }
            type_bridge_staged_transaction_close(&mut transaction);
            assert_eq!(
                type_bridge_database_close(&mut database, &mut errors),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_runtime_close(&mut runtime, &mut errors),
                TypeBridgeStatus::Ok
            );
        }
        counts
    });
    let purchases = setup.block_on(finish_purchase_database(admin));
    assert_eq!(fired.expect("the purchase fires"), [1, 0]);
    assert_eq!(purchases, 1);
}

/// A fresh purchase database holding item I1 (`stock`, price 40) and
/// account A1 (balance 100).
async fn live_purchase_database(
    address: &str,
    http_port: u32,
    name: &str,
    stock: i64,
) -> type_bridge_orm::Database {
    live_database(
        address,
        http_port,
        name,
        "define
attribute item-id, value string; attribute stock, value integer; attribute price, value integer;
attribute account-id, value string; attribute balance, value integer;
attribute order-id, value string; attribute name, value string; attribute on-call, value boolean;
entity item, owns item-id @key, owns stock, owns price, plays purchase:item;
entity account, owns account-id @key, owns balance, plays purchase:buyer;
entity doctor, owns name, owns on-call;
relation purchase, relates buyer, relates item, owns order-id;",
        &format!(
            r#"insert $i isa item, has item-id "I1", has stock {stock}, has price 40;
               $a isa account, has account-id "A1", has balance 100;"#
        ),
    )
    .await
}

/// The `shop` writes suite's schema, with keys, for the generated step layer.
#[cfg(unix)]
const SHOP_SOURCE: &str = include_str!(
    "../../../../tests/contracts/sdk_conformance/writes/shop/schema/fragments/shop.yaml"
);

/// A fresh `shop` database holding item I1 (stock 2, price 40) and account
/// A1 (balance 100) and A2 (no orders).
#[cfg(unix)]
async fn live_shop_database(
    address: &str,
    http_port: u32,
    name: &str,
) -> type_bridge_orm::Database {
    live_database(
        address,
        http_port,
        name,
        "define
attribute account-id, value string; attribute balance, value integer;
attribute sku, value string; attribute price, value integer; attribute stock, value integer;
attribute order-id, value string; attribute quantity, value integer;
entity account, owns account-id @key, owns balance @card(0..1), plays order-line:buyer;
entity item, owns sku @key, owns price @card(0..1), owns stock @card(0..1), plays order-line:item;
relation order-line, relates buyer, relates item, owns order-id @card(0..1), owns quantity @card(1);",
        r#"insert $i isa item, has sku "I1", has stock 2, has price 40;
           $a isa account, has account-id "A1", has balance 100;
           $b isa account, has account-id "A2";"#,
    )
    .await
}

#[cfg(unix)]
const FAMILY_SCHEMA: &str = "define
attribute code, value string; attribute tag, value string; attribute score, value integer;
attribute title, value string; attribute weight, value double; attribute active, value boolean;
attribute day, value date; attribute clock, value datetime; attribute zone, value datetime-tz;
attribute fixed, value datetime-tz; attribute span, value duration; attribute amount, value decimal;
entity party @abstract, owns code @key, owns score @card(0..1);
entity person sub party, owns tag @card(0..3), plays team:member, plays visit:host, plays visit:guest;
entity staff sub person;
entity lead sub staff, owns title @card(1), owns weight @card(1), owns active @card(1),
  owns day @card(1), owns clock @card(1), owns zone @card(1), owns fixed @card(1),
  owns span @card(1), owns amount @card(1);
entity asset, plays team:member, plays visit:guest;
entity timed sub asset, owns zone @key;
entity ticket sub asset, owns zone @key, owns code @key, owns title @card(0..1);
relation team, relates member @card(0..6), owns code @key;
relation visit, relates host @card(1), relates guest @card(0..1);";
#[cfg(unix)]
const FAMILY_DATA: &str = r#"insert
$p isa person, has code "P";
$s isa staff, has code "S", has tag "second";
$l isa lead, has code "L", has score 3, has tag "a", has tag "b", has title "chief",
  has weight 1.2345678901234567, has active true, has day 2024-01-02,
  has clock 2024-01-02T03:04:05.123456789, has zone 2024-01-02T03:04:05.123456789 Europe/Berlin,
  has fixed 2024-01-02T03:04:05.123456789+05:30, has span P2M3DT4.123456789S,
  has amount 123456789.9876543210123456789dec;
$k isa ticket, has code "taken", has zone 2024-03-02T03:04:05Z;
$a isa asset; $t isa team, links (member: $s), has code "T";
$v isa visit, links (host: $p, guest: $s); $w isa visit, links (host: $s, guest: $l);"#;

async fn live_database(
    address: &str,
    http_port: u32,
    name: &str,
    schema: &str,
    data: &str,
) -> type_bridge_orm::Database {
    let mut options = type_bridge_orm::ConnectOptions::default();
    options.http_port = u16::try_from(http_port).unwrap();
    let db = type_bridge_orm::Database::connect_with_options(
        address, name, "admin", "password", options,
    )
    .await
    .unwrap();
    db.create_database().await.unwrap();
    for (statement, tx) in [
        (schema, type_bridge_orm::TxType::Schema),
        (data, type_bridge_orm::TxType::Write),
    ]
    .into_iter()
    .filter(|(statement, _)| !statement.is_empty())
    {
        if let Err(error) = db.execute_raw(statement, tx).await {
            db.delete_database().await.unwrap();
            panic!("fixture failed: {error}");
        }
    }
    db
}

/// Count the database's purchases, then delete it.
async fn finish_purchase_database(admin: type_bridge_orm::Database) -> usize {
    finish_database(admin, "purchase").await
}

/// Count the matches of `$p isa {pattern}`, then delete the database.
async fn finish_database(admin: type_bridge_orm::Database, pattern: &str) -> usize {
    let rows = match admin
        .execute_raw(
            &format!("match $p isa {pattern}; select $p;"),
            type_bridge_orm::TxType::Read,
        )
        .await
        .unwrap()
    {
        type_bridge_orm::session::backend::QueryResult::Rows(rows) => rows.len(),
        other => panic!("expected rows, got {other:?}"),
    };
    admin.delete_database().await.unwrap();
    rows
}

/// The purchase through the generated step layer, compiled as a C17 program
/// against the shared library and the generated `shop` package: explain
/// offline, write it, stage two counted purchases, count with a read, and
/// refuse a write in a read, directly (every sent statement is explained)
/// and, with `TYPE_BRIDGE_SMOKE_SERVER`, over a proxy. With
/// `TYPE_BRIDGE_C_SANITIZE=1` the program runs under ASan and UBSan, which
/// fail it on any leak or undefined behaviour.
#[cfg(unix)]
#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT) and the C shared library"]
fn compiled_c_step_purchase_fires_direct_and_over_a_proxy() {
    compiled_c_steps_live(None);
}

#[cfg(unix)]
#[test]
#[ignore = "requires live TypeDB and the C shared library"]
fn compiled_c_step_family_fires_direct_and_over_a_proxy() {
    compiled_c_steps_live(Some("family"));
}

#[cfg(unix)]
#[test]
#[ignore = "requires live TypeDB and the C shared library"]
fn compiled_c_step_get_finds_a_subtype_by_inherited_key() {
    compiled_c_steps_live(Some("get"));
}

#[cfg(unix)]
#[test]
#[ignore = "requires live TypeDB and the C shared library"]
fn compiled_c_step_family_sort_binds_its_key() {
    compiled_c_steps_live(Some("sort_binds_its_key"));
}

#[cfg(unix)]
#[test]
#[ignore = "requires live TypeDB and the C shared library"]
fn compiled_c_step_family_list_sort() {
    compiled_c_steps_live(Some("list_sort"));
}

#[cfg(unix)]
#[test]
#[ignore = "requires live TypeDB and the C shared library"]
fn compiled_c_step_family_window_reduce() {
    compiled_c_steps_live(Some("window_reduce"));
}

#[cfg(unix)]
#[test]
#[ignore = "requires live TypeDB and the C shared library"]
fn compiled_c_step_family_one() {
    compiled_c_steps_live(Some("one"));
}

#[cfg(unix)]
#[test]
#[ignore = "requires live TypeDB and the C shared library"]
fn compiled_c_step_family_abstract_write() {
    compiled_c_steps_live(Some("abstract_write"));
}

#[cfg(unix)]
#[test]
#[ignore = "requires live TypeDB and the C shared library"]
fn compiled_c_step_family_type_test() {
    compiled_c_steps_live(Some("type_test"));
}

#[cfg(unix)]
#[test]
#[ignore = "requires live TypeDB and the C shared library"]
fn compiled_c_step_family_delete_rows() {
    compiled_c_steps_live(Some("delete_rows"));
}

#[cfg(unix)]
#[test]
#[ignore = "requires live TypeDB and the C shared library"]
fn compiled_c_step_family_zero_one() {
    compiled_c_steps_live(Some("zero_one"));
}

#[cfg(unix)]
#[test]
#[ignore = "requires live TypeDB and the C shared library"]
fn compiled_c_step_family_optional_column() {
    compiled_c_steps_live(Some("optional_column"));
}

#[cfg(unix)]
#[test]
#[ignore = "requires live TypeDB and the C shared library"]
fn compiled_c_step_family_many_column() {
    compiled_c_steps_live(Some("many_column"));
}

/// The generated C17 shop consumer checks exact float32 reads, equality,
/// replacement, a wrong-length refusal before dispatch, and clearing.
#[cfg(unix)]
#[test]
#[ignore = "requires live TypeDB and the C shared library"]
fn compiled_c_step_cokes_embedding_is_written_replaced_and_cleared() {
    compiled_c_steps_live(Some("embedding"));
}

/// Stage the generated package in `stage` and compile `support/{program}.c`
/// with it as a strict C17 program on the step layer, against the shared
/// library; under ASan and UBSan with `sanitize`.
#[cfg(unix)]
fn compile_step_program(
    library: &Path,
    stage: &Path,
    fixture: &PurchasePackage,
    program: &str,
    sanitize: bool,
) -> PathBuf {
    for (path, bytes) in fixture.package.files() {
        let target = stage.join(path);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(target, bytes).unwrap();
    }
    let support = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support");
    let directory = library.parent().unwrap();
    let executable = stage.join(program);
    let mut compile = Command::new("cc");
    compile.args([
        "-std=c17",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-pedantic-errors",
        "-g",
    ]);
    if sanitize {
        compile.args([
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=undefined",
            "-fno-omit-frame-pointer",
        ]);
    }
    let compiled = compile
        .arg("-I")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("include"))
        .arg("-I")
        .arg(stage.join("include"))
        .arg(support.join(format!("{program}.c")))
        .arg(stage.join("src/models.c"))
        .arg("-L")
        .arg(directory)
        .arg("-ltype_bridge_c")
        .arg(format!("-Wl,-rpath,{}", directory.display()))
        .arg("-o")
        .arg(&executable)
        .output()
        .expect("a C compiler is required");
    assert!(
        compiled.status.success(),
        "the C program {program} failed to build:\n{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    executable
}

/// The shop of the other SDKs' JSON stories (`node/tests/fixtures/json-shop`)
/// less its many-valued tag: C's values struct holds single values only, so
/// `<m>_values_from_json` exists for this item. Returns the schema source
/// and the TypeQL define.
fn json_shop_without_tag() -> (String, String) {
    let without = |text: &str, cuts: &[&str]| {
        cuts.iter().fold(text.to_owned(), |text, cut| {
            assert!(
                text.contains(cut),
                "the shared shop fixture still has {cut:?}"
            );
            text.replace(cut, "")
        })
    };
    (
        without(
            include_str!("../../node/tests/fixtures/json-shop/schema.yaml"),
            &[
                "  tag: { value: string }\n",
                "      tag: { card: { min: 0, max: 2 } }\n",
            ],
        ),
        without(
            include_str!("../../node/tests/fixtures/json-shop/provider.tql"),
            &[" attribute tag, value string;", ", owns tag @card(0..2)"],
        ),
    )
}

/// The two instants of London's fall-back hour, 01:30 at +01:00 and again
/// at UTC, load from a feed's JSON as two different texts, each keeping its
/// offset beside the zone, and a step value takes each one for a lookup by
/// that field. A time that names one instant keeps the plain
/// `<local>[<zone>]` text.
#[test]
fn a_fall_back_hour_keeps_its_instant_from_json_to_the_put() {
    let fixture = purchase_package::package_from_source(&json_shop_without_tag().0, "shop");
    let package = OpenPackage::new(&fixture);
    let item = item_model_token(&fixture);
    let sold_at = item_field_token(&fixture, "sold-at");
    let sold_at_text = |sold: &str| {
        let feed = format!(r#"{{"name":"Coke","sold-at":"{sold}","stock":19}}"#);
        let (mut record, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
        let (mut present, mut text) = (false, ptr::null());
        // SAFETY: live package and tokens; every output slot is writable and distinct.
        unsafe {
            assert_eq!(
                type_bridge_record_json_load_v1(
                    package.handle,
                    &item,
                    view(feed.as_bytes()),
                    &mut record,
                    &mut diagnostics,
                ),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_record_json_text(
                    record,
                    &sold_at,
                    &mut present,
                    &mut text,
                    &mut diagnostics
                ),
                TypeBridgeStatus::Ok
            );
            assert!(present);
            let owned = std::ffi::CStr::from_ptr(text).to_str().unwrap().to_owned();
            type_bridge_record_json_close(&mut record);
            owned
        }
    };
    let first = sold_at_text("2026-10-25T01:30:00+01:00[Europe/London]");
    let second = sold_at_text("2026-10-25T01:30:00Z[Europe/London]");
    assert_eq!(first, "2026-10-25T01:30:00+01:00[Europe/London]");
    assert_eq!(second, "2026-10-25T01:30:00Z[Europe/London]");
    assert_eq!(
        sold_at_text("2026-12-09T10:15:30+09:00[Asia/Seoul]"),
        "2026-12-09T10:15:30[Asia/Seoul]"
    );
    for text in [first, second] {
        let p = step_plan(&package);
        // SAFETY (every call below): a live plan, valid views, one slot each.
        let rows = unsafe {
            let sold = p.id(|b, out| {
                type_bridge_plan_datetime_tz_step_value(
                    b,
                    type_bridge_plan_datetime_tz_literal(p.text(&text)),
                    out,
                )
            });
            let (item, sold_at) = (p.ty("item"), p.owns("item", "sold-at"));
            let thing = p.id(|b, out| type_bridge_plan_step_thing_key(b, item, sold_at, sold, out));
            p.step(|b, out| type_bridge_plan_step_of(b, thing, out))
        };
        let statement = explain_steps(&p, &[rows], STEP_ROWS);
        assert!(statement.contains("has sold-at"), "{text}: {statement}");
    }
}

/// A loaded Coke answers only the reader of each field's own kind and only
/// tokens of its own package. Reading its name as an integer is refused with
/// `plan_cell_kind_mismatch` and leaves nothing behind; a name token of
/// another package is refused with `generated_token_package_mismatch`; a
/// missing record or output slot is an invalid argument.
#[test]
fn a_loaded_record_answers_only_its_own_readers_and_tokens() {
    let fixture = purchase_package::package_from_source(&json_shop_without_tag().0, "shop");
    let package = OpenPackage::new(&fixture);
    let item = item_model_token(&fixture);
    let name = item_field_token(&fixture, "name");
    let feed = br#"{"name":"Coke","stock":19}"#;
    let (mut record, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
    let (mut present, mut number, mut text) = (true, 77_i64, ptr::null());
    // SAFETY (every call below): live package, record and tokens, or the
    // null argument under test; every output slot is writable and distinct.
    unsafe {
        assert_eq!(
            type_bridge_record_json_load_v1(
                package.handle,
                &item,
                view(feed),
                &mut record,
                &mut diagnostics
            ),
            TypeBridgeStatus::Ok
        );

        let status = type_bridge_record_json_integer_64(
            record,
            &name,
            &mut present,
            &mut number,
            &mut diagnostics,
        );
        assert_ne!(status, TypeBridgeStatus::Ok);
        assert_eq!(take_code(diagnostics), "plan_cell_kind_mismatch");
        assert_eq!(
            (present, number),
            (false, 0),
            "a refused read leaves nothing behind"
        );

        let mut stranger = name;
        stranger.projection_digest[0] ^= 1;
        diagnostics = ptr::null_mut();
        let status = type_bridge_record_json_text(
            record,
            &stranger,
            &mut present,
            &mut text,
            &mut diagnostics,
        );
        assert_ne!(status, TypeBridgeStatus::Ok);
        assert_eq!(take_code(diagnostics), "generated_token_package_mismatch");

        diagnostics = ptr::null_mut();
        assert_eq!(
            type_bridge_record_json_text(
                ptr::null(),
                &name,
                &mut present,
                &mut text,
                &mut diagnostics
            ),
            TypeBridgeStatus::InvalidArgument
        );
        assert_eq!(
            type_bridge_record_json_text(
                record,
                &name,
                ptr::null_mut(),
                &mut text,
                &mut diagnostics
            ),
            TypeBridgeStatus::InvalidArgument
        );
        assert!(diagnostics.is_null());
        type_bridge_record_json_close(&mut record);
    }
}

/// A supplier feed's JSON for the shop's Coke becomes a C values struct,
/// is put, read back and printed from its read view as exactly the feed.
/// When Coke is removed, that text loads and is put back without naming a
/// field, and the new Coke prints as the feed again. The read view also
/// encodes as Coke's canonical snapshot record, which the projected codec
/// reads back with the view's IID and stock and encodes to the same bytes.
/// A feed that writes the
/// name in lowercase is refused while loading with
/// `regex_constraint_violation`. The program (`support/json_shop.c`) runs under ASan and UBSan with
/// `TYPE_BRIDGE_C_SANITIZE=1`.
#[cfg(unix)]
#[test]
#[ignore = "requires live TypeDB and the C shared library"]
fn the_cokes_feed_json_is_stored_and_printed_back() {
    let library = native_library().expect("set TYPE_BRIDGE_C_REQUIRE_SHARED_CONSUMER=1");
    let address = std::env::var("TYPEDB_ADDRESS").expect("TYPEDB_ADDRESS");
    let http_port: u32 = std::env::var("TYPEDB_HTTP_PORT")
        .expect("TYPEDB_HTTP_PORT")
        .parse()
        .unwrap();
    let prefix =
        std::env::var("TB_STAGED_DATABASE_PREFIX").unwrap_or_else(|_| "type_bridge_".to_owned());
    let sanitize = sanitize_requested();
    let (source, define) = json_shop_without_tag();
    let fixture = purchase_package::package_from_source(&source, "shop");
    let stage = TempDirectory::new("json_shop");
    let executable = compile_step_program(&library, stage.path(), &fixture, "json_shop", sanitize);
    let name = format!("{prefix}c_json_shop_{}", std::process::id());
    let setup = tokio::runtime::Runtime::new().unwrap();
    let admin = setup.block_on(live_database(
        &address,
        http_port,
        &name,
        &define,
        "match $x isa item; limit 0;",
    ));
    let run = Command::new(&executable)
        .args([address.as_str(), &http_port.to_string(), &name])
        .env("ASAN_OPTIONS", "detect_leaks=1:halt_on_error=1")
        .env("UBSAN_OPTIONS", "halt_on_error=1:print_stacktrace=1")
        .output()
        .expect("the C JSON story runs");
    setup.block_on(finish_database(admin, "item"));
    assert!(
        run.status.success(),
        "the C JSON story failed with {}:\n{}",
        run.status,
        String::from_utf8_lossy(&run.stderr)
    );
}

/// Whether `TYPE_BRIDGE_C_SANITIZE=1` asks for ASan and UBSan; any other
/// value is a mistake, not a quiet run without them.
#[cfg(unix)]
fn sanitize_requested() -> bool {
    match std::env::var("TYPE_BRIDGE_C_SANITIZE").as_deref() {
        Ok("1") => true,
        Ok(other) => panic!("TYPE_BRIDGE_C_SANITIZE must be unset or exactly `1`, got {other:?}"),
        Err(_) => false,
    }
}

#[cfg(unix)]
fn compiled_c_steps_live(case: Option<&str>) {
    let library = native_library().expect("set TYPE_BRIDGE_C_REQUIRE_SHARED_CONSUMER=1");
    let address = std::env::var("TYPEDB_ADDRESS").expect("TYPEDB_ADDRESS");
    let http_port: u32 = std::env::var("TYPEDB_HTTP_PORT")
        .expect("TYPEDB_HTTP_PORT")
        .parse()
        .unwrap();
    let prefix =
        std::env::var("TB_STAGED_DATABASE_PREFIX").unwrap_or_else(|_| "type_bridge_".to_owned());
    let sanitize = sanitize_requested();
    // Exercise a required, non-key ownership as well as the shop's optional fields.
    let shop = SHOP_SOURCE.replace("quantity: { card: { min: 0", "quantity: { card: { min: 1");
    let (source, package, program) = match case {
        None => (shop.as_str(), "shop", "step_purchase"),
        Some("embedding") => (
            include_str!("../../schema-codegen/tests/acceptance/schema-shop-embedding.yaml"),
            "shop",
            "step_embedding",
        ),
        Some(_) => (
            include_str!("../../schema-codegen/tests/fixtures/c-step-family.yaml"),
            "tree",
            "step_family",
        ),
    };
    let fixture = purchase_package::package_from_source(source, package);
    let stage = TempDirectory::new(program);
    let executable = compile_step_program(&library, stage.path(), &fixture, program, sanitize);
    let authority = stage.path().join("authority.bin");
    fs::write(
        &authority,
        type_bridge_schema::encode_schema_authority(&fixture.authority),
    )
    .unwrap();
    if case.is_none() {
        let offline = Command::new(&executable).arg("offline").output().unwrap();
        assert!(
            offline.status.success(),
            "{}",
            String::from_utf8_lossy(&offline.stderr)
        );
    }
    let setup = tokio::runtime::Runtime::new().unwrap();
    let server = std::env::var_os("TYPE_BRIDGE_SMOKE_SERVER");
    if matches!(case, Some("delete_rows" | "zero_one")) {
        assert!(
            server.is_some(),
            "TYPE_BRIDGE_SMOKE_SERVER is required for the proxy regression"
        );
    }
    let targets: &[&str] = if server.is_some() {
        &["direct", "proxy"]
    } else {
        &["direct"]
    };
    let mut failures = Vec::new();
    for target in targets {
        let name = format!(
            "{prefix}c_{}_{target}_{}",
            case.unwrap_or("step"),
            std::process::id()
        );
        let admin = if case == Some("embedding") {
            setup.block_on(live_database(
                &address,
                http_port,
                &name,
                include_str!("../../schema-codegen/tests/acceptance/schema-shop-embedding.tql"),
                "",
            ))
        } else if case.is_some() {
            setup.block_on(live_database(
                &address,
                http_port,
                &name,
                FAMILY_SCHEMA,
                FAMILY_DATA,
            ))
        } else {
            setup.block_on(live_shop_database(&address, http_port, &name))
        };
        let mut proxy = None;
        let mut endpoint = "-".to_owned();
        if *target == "proxy" {
            let port: u16 = std::env::var("SMOKE_PORT")
                .ok()
                .map(|port| port.parse().expect("SMOKE_PORT is a port"))
                .unwrap_or_else(|| {
                    std::net::TcpListener::bind("127.0.0.1:0")
                        .unwrap()
                        .local_addr()
                        .unwrap()
                        .port()
                });
            let log = fs::File::create(stage.path().join("smoke-server.log")).unwrap();
            let child = Command::new(server.as_ref().unwrap())
                .env("SMOKE_ALLOW_STAGED_WRITES", "true")
                .env("SMOKE_TYPEDB_ADDRESS", &address)
                .env("SMOKE_TYPEDB_HTTP_PORT", http_port.to_string())
                .env("SMOKE_TYPEDB_USERNAME", "admin")
                .env("SMOKE_TYPEDB_PASSWORD", "password")
                .env("SMOKE_DATABASE", &name)
                .env("SMOKE_AUTHORITY_FILE", &authority)
                .env("SMOKE_PORT", port.to_string())
                .stdout(std::process::Stdio::from(log.try_clone().unwrap()))
                .stderr(std::process::Stdio::from(log))
                .spawn()
                .expect("the staged smoke server starts");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "the staged smoke server did not become ready"
                );
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            endpoint = format!("http://127.0.0.1:{port}");
            proxy = Some(child);
        }
        let run = Command::new(&executable)
            .args([
                target,
                address.as_str(),
                &http_port.to_string(),
                &name,
                &endpoint,
            ])
            .env("TB_STEP_CASE", case.unwrap_or("purchase"))
            // The provider statements reach the listener at TRACE.
            .env(
                "RUST_LOG",
                if case.is_none() {
                    "type_bridge=trace"
                } else {
                    "warn"
                },
            )
            .env("ASAN_OPTIONS", "detect_leaks=1:halt_on_error=1")
            .env("UBSAN_OPTIONS", "halt_on_error=1:print_stacktrace=1")
            .output()
            .expect("the C step purchase runs");
        if let Some(mut child) = proxy {
            let _ = child.kill();
            let _ = child.wait();
        }
        let purchases = if case.is_some() {
            setup.block_on(admin.delete_database()).unwrap();
            None
        } else {
            Some(setup.block_on(finish_database(admin, "order-line, links (item: $i)")))
        };
        if !run.status.success() {
            failures.push(format!(
                "{program} {case:?} failed {target} with {}:\n{}",
                run.status,
                String::from_utf8_lossy(&run.stderr)
            ));
            continue;
        }
        if case.is_some() {
            continue;
        }
        if *target == "direct" {
            let output = std::str::from_utf8(&run.stdout).unwrap();
            let (events, explained) = output.split_once("\n\n").expect("trace then explanation");
            let statements: Vec<_> = events
                .lines()
                .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
                .filter(|event| event["name"] == "type_bridge.io.provider.statement")
                .map(|event| event["fields"]["statement"].as_str().unwrap().to_owned())
                .collect();
            assert!(!statements.is_empty());
            assert_eq!(explained, statements.join("\n\n"));
        }
        // Two purchases, and the two lines of the rows insert of B1,
        // nobody and B2.
        assert_eq!(purchases, Some(4), "{target}");
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

const STEP_COLUMN_MODEL: u32 = 1;
const STEP_COLUMN_OPTIONAL: u32 = 2;
const STEP_COLUMN_COLLECT: u32 = 4;
const STEP_ASCENDING: u32 = 1;

unsafe extern "C" {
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
    fn type_bridge_plan_string_step_field(
        b: *mut Builder,
        thing: u32,
        field: u32,
    ) -> TypeBridgePlanString;
    fn type_bridge_rows_result_count(
        rows: *const RowsResult,
        out: *mut usize,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_rows_result_collect_count(
        rows: *const RowsResult,
        row: usize,
        column: usize,
        out: *mut usize,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_rows_result_model_view(
        rows: *const RowsResult,
        row: usize,
        column: usize,
        token: *const c_void,
        out: *mut *const c_void,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
}

/// Each account once with its purchases (`kind` COLLECT), or once per
/// purchase and alone without one (`kind` OPTIONAL), sorted by id, under
/// `limit`.
fn step_account_purchases(p: &B, kind: u32, limit: u64) -> TypeBridgePlanStep {
    // SAFETY (every call below): a live builder, valid views and arrays,
    // and one writable output slot per id.
    unsafe {
        let (account_type, purchase_type) = (p.ty("account"), p.ty("purchase"));
        let account_key = p.owns("account", "account-id");
        let buyer = p.role("purchase", "buyer");
        let account = p.id(|b, out| type_bridge_plan_step_thing(b, STEP_EXACT, account_type, out));
        let purchase =
            p.id(|b, out| type_bridge_plan_step_thing(b, STEP_EXACT, purchase_type, out));
        let purchase = p.id(|b, out| {
            type_bridge_plan_step_thing_and(
                b,
                purchase,
                type_bridge_plan_step_links(b, purchase, buyer, account),
                out,
            )
        });
        let kinds = [STEP_COLUMN_MODEL, kind];
        let columns = [account, purchase];
        let rows = p.step(|b, out| {
            type_bridge_plan_step_select(b, kinds.as_ptr(), columns.as_ptr(), 2, out)
        });
        let key = p.id(|b, out| {
            type_bridge_plan_string_step_value(
                b,
                type_bridge_plan_string_step_field(b, account, account_key),
                out,
            )
        });
        let sorted = p.step(|b, out| {
            type_bridge_plan_step_sort(b, rows, [key].as_ptr(), [STEP_ASCENDING].as_ptr(), 1, out)
        });
        p.step(|b, out| type_bridge_plan_step_limit(b, sorted, limit, out))
    }
}

/// Stage `statements` as ROWS reads on one direct write transaction of
/// `name`, commit, and answer each statement's rows owner (the caller frees).
fn fire_rows(
    address: &str,
    http_port: u32,
    name: &str,
    package: &OpenPackage,
    p: &B,
    statements: &[TypeBridgePlanStep],
) -> Vec<*mut RowsResult> {
    let (mut errors, mut runtime, mut database, mut transaction) = (
        ptr::null_mut(),
        ptr::null_mut(),
        ptr::null_mut(),
        ptr::null_mut(),
    );
    // SAFETY: every handle is live for its calls and released here; each
    // call gets distinct writable output slots.
    unsafe {
        let config = type_bridge_c::TypeBridgeRuntimeConfigV1 {
            struct_size: u32::try_from(size_of::<type_bridge_c::TypeBridgeRuntimeConfigV1>())
                .unwrap(),
            version: 1,
            worker_threads: 1,
            reserved0: 0,
            reserved: [0; 4],
        };
        assert_eq!(
            type_bridge_runtime_open_v1(&config, &mut runtime, &mut errors),
            TypeBridgeStatus::Ok
        );
        let mut connection: type_bridge_c::TypeBridgeDatabaseConfig = std::mem::zeroed();
        connection.struct_size =
            u32::try_from(size_of::<type_bridge_c::TypeBridgeDatabaseConfig>()).unwrap();
        connection.version = 2;
        connection.address = view(address.as_bytes());
        connection.database = view(name.as_bytes());
        connection.username = view(b"admin");
        connection.password = view(b"password");
        connection.http_port = http_port;
        assert_eq!(
            type_bridge_database_open_with_query_limits(
                runtime,
                package.handle,
                &connection,
                ptr::null(),
                0,
                ptr::null(),
                &mut database,
                &mut errors,
            ),
            TypeBridgeStatus::Ok
        );
        assert_eq!(
            type_bridge_database_transaction(database, 2, &mut transaction, &mut errors),
            TypeBridgeStatus::Ok
        );
        let mut staged = statements
            .iter()
            .map(|statement| {
                let mut staged = ptr::null_mut();
                assert_eq!(
                    type_bridge_staged_transaction_stage_step(
                        transaction,
                        p.0,
                        statement,
                        1,
                        STEP_ROWS,
                        &mut staged,
                        &mut errors
                    ),
                    TypeBridgeStatus::Ok
                );
                staged
            })
            .collect::<Vec<_>>();
        assert_eq!(
            type_bridge_staged_transaction_commit(transaction, &mut errors),
            TypeBridgeStatus::Ok
        );
        let rows = staged
            .iter()
            .map(|staged| {
                let mut rows = ptr::null_mut();
                assert_eq!(
                    type_bridge_staged_step_rows(*staged, &mut rows, &mut errors),
                    TypeBridgeStatus::Ok
                );
                rows
            })
            .collect();
        for staged in &mut staged {
            type_bridge_staged_step_free(staged);
        }
        type_bridge_staged_transaction_close(&mut transaction);
        assert_eq!(
            type_bridge_database_close(&mut database, &mut errors),
            TypeBridgeStatus::Ok
        );
        assert_eq!(
            type_bridge_runtime_close(&mut runtime, &mut errors),
            TypeBridgeStatus::Ok
        );
        rows
    }
}

/// C step reads over accounts with 3, 2 and 0 purchases: a collected
/// column answers each account once with its purchases (none for the
/// third) and the window counts accounts; an optional column answers a
/// row per purchase and the third account with an absent cell.
#[test]
#[ignore = "requires a live TypeDB (TYPEDB_ADDRESS / TYPEDB_HTTP_PORT)"]
fn c_step_collected_and_optional_purchases_read_as_typed_cells() {
    let address = std::env::var("TYPEDB_ADDRESS").expect("TYPEDB_ADDRESS");
    let http_port: u32 = std::env::var("TYPEDB_HTTP_PORT")
        .expect("TYPEDB_HTTP_PORT")
        .parse()
        .unwrap();
    let prefix =
        std::env::var("TB_STAGED_DATABASE_PREFIX").unwrap_or_else(|_| "type_bridge_".to_owned());
    let name = format!("{prefix}c_steps_collect_{}", std::process::id());
    let setup = tokio::runtime::Runtime::new().unwrap();
    let admin = setup.block_on(async {
        let mut options = type_bridge_orm::ConnectOptions::default();
        options.http_port = u16::try_from(http_port).unwrap();
        let db = type_bridge_orm::Database::connect_with_options(
            &address, &name, "admin", "password", options,
        )
        .await
        .unwrap();
        db.create_database().await.unwrap();
        for (query, kind) in [
            (
                "define
attribute item-id, value string; attribute stock, value integer; attribute price, value integer;
attribute account-id, value string; attribute balance, value integer;
attribute order-id, value string; attribute name, value string; attribute on-call, value boolean;
entity item, owns item-id @key, owns stock, owns price, plays purchase:item;
entity account, owns account-id @key, owns balance, plays purchase:buyer;
entity doctor, owns name, owns on-call;
relation purchase, relates buyer, relates item, owns order-id;",
                type_bridge_orm::TxType::Schema,
            ),
            (
                r#"insert $i isa item, has item-id "I1", has stock 1, has price 40;
                   $a1 isa account, has account-id "A1", has balance 100;
                   $a2 isa account, has account-id "A2", has balance 10;
                   $a3 isa account, has account-id "A3", has balance 10;
                   (buyer: $a1, item: $i) isa purchase, has order-id "O1";
                   (buyer: $a1, item: $i) isa purchase, has order-id "O2";
                   (buyer: $a1, item: $i) isa purchase, has order-id "O3";
                   (buyer: $a2, item: $i) isa purchase, has order-id "O4";
                   (buyer: $a2, item: $i) isa purchase, has order-id "O5";"#,
                type_bridge_orm::TxType::Write,
            ),
        ] {
            db.execute_raw(query, kind).await.unwrap();
        }
        db
    });
    let fired = std::panic::catch_unwind(|| {
        let fixture = purchase_package();
        let package = OpenPackage::new(&fixture);
        let p = step_plan(&package);
        let statements = [
            step_account_purchases(&p, STEP_COLUMN_COLLECT, 2),
            step_account_purchases(&p, STEP_COLUMN_COLLECT, 3),
            step_account_purchases(&p, STEP_COLUMN_OPTIONAL, 10),
        ];
        let mut rows = fire_rows(&address, http_port, &name, &package, &p, &statements);
        let mut errors = ptr::null_mut();
        // SAFETY: live rows owners, freed here, and distinct output slots.
        unsafe {
            let count = |rows| {
                let mut count = usize::MAX;
                assert_eq!(
                    type_bridge_rows_result_count(rows, &mut count, &mut ptr::null_mut()),
                    TypeBridgeStatus::Ok
                );
                count
            };
            let members = |rows| {
                (0..count(rows))
                    .map(|row| {
                        let mut members = usize::MAX;
                        assert_eq!(
                            type_bridge_rows_result_collect_count(
                                rows,
                                row,
                                1,
                                &mut members,
                                &mut ptr::null_mut()
                            ),
                            TypeBridgeStatus::Ok
                        );
                        members
                    })
                    .collect::<Vec<_>>()
            };
            let collected = [members(rows[0]), members(rows[1])];
            // The optional column: a model cell where a purchase matches (no
            // view layouts on this plan), a null view where none does.
            let optional = (0..count(rows[2]))
                .map(|row| {
                    let mut view = ptr::null();
                    let status = type_bridge_rows_result_model_view(
                        rows[2],
                        row,
                        1,
                        ptr::null(),
                        &mut view,
                        &mut errors,
                    );
                    if status == TypeBridgeStatus::Ok {
                        assert!(view.is_null());
                        false
                    } else {
                        assert_eq!(take_code(errors), "c_projected_token_layout_invalid");
                        errors = ptr::null_mut();
                        true
                    }
                })
                .collect::<Vec<_>>();
            // A collected cell is not one model, and a model cell has no members.
            let mut view = ptr::null();
            assert_ne!(
                type_bridge_rows_result_model_view(
                    rows[0],
                    0,
                    1,
                    ptr::null(),
                    &mut view,
                    &mut errors
                ),
                TypeBridgeStatus::Ok
            );
            assert_eq!(take_code(errors), "plan_cell_kind_mismatch");
            errors = ptr::null_mut();
            let mut members = 0;
            assert_ne!(
                type_bridge_rows_result_collect_count(rows[0], 0, 0, &mut members, &mut errors),
                TypeBridgeStatus::Ok
            );
            assert_eq!(take_code(errors), "plan_cell_kind_mismatch");
            for rows in &mut rows {
                type_bridge_rows_result_free(rows);
            }
            (collected, optional)
        }
    });
    setup.block_on(async { admin.delete_database().await.unwrap() });
    let (collected, optional) = fired.expect("the reads fire");
    assert_eq!(collected, [vec![3, 2], vec![3, 2, 0]]);
    assert_eq!(optional, [true, true, true, true, true, false]);
}

/// An opaque `type_bridge_iid_t`.
#[repr(C)]
struct Iid {
    _opaque: [u8; 0],
}

/// The Pen and the Coke by IID, the Pen named twice, are TypeQL's `{ $item
/// iid PEN; } or { $item iid COKE; } or { $item iid PEN; }`; the Pen alone
/// is `$item iid PEN;`; an empty set has no TypeQL spelling (no empty
/// `or`), matches nothing and sends no statement.
#[test]
fn an_iid_set_is_an_or_of_lookups_and_an_empty_set_sends_nothing() {
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    let (pen, coke) = ("0x1e00000000000000000001", "0x1e00000000000000000002");
    // SAFETY (every call below): a live builder, live IID handles, readable
    // arrays and one writable output slot per id.
    unsafe {
        let open = |text: &str| {
            let mut iid = ptr::null_mut();
            assert_eq!(
                type_bridge_iid_open(view(text.as_bytes()), &mut iid),
                TypeBridgeStatus::Ok
            );
            iid
        };
        let mut iids = [open(pen), open(coke)];
        let explained = |set: &[*const Iid]| {
            let p = step_plan(&package);
            let ty = p.ty("item");
            let item = p.id(|b, out| type_bridge_plan_step_thing(b, STEP_EXACT, ty, out));
            let chosen = p.id(|b, out| {
                let set = type_bridge_plan_step_iid_in(b, item, set.as_ptr(), set.len());
                type_bridge_plan_step_thing_and(b, item, set, out)
            });
            let rows = p.step(|b, out| type_bridge_plan_step_of(b, chosen, out));
            explain_steps(&p, &[rows], STEP_ROWS)
        };
        let listed = explained(&[iids[0], iids[1], iids[0]]);
        let statement = listed.split("\n\n").next().unwrap();
        assert_eq!(statement.matches("} or {").count(), 2, "{statement}");
        assert_eq!(
            statement.matches(&format!("$item iid {pen};")).count(),
            2,
            "{statement}"
        );
        assert_eq!(
            statement.matches(&format!("$item iid {coke};")).count(),
            1,
            "{statement}"
        );
        // A set of one IID is that lookup: `$item iid PEN;`, no branch.
        let one = explained(&[iids[0]]);
        let statement = one.split("\n\n").next().unwrap();
        assert!(
            statement.contains(&format!(" $item iid {pen};")),
            "{statement}"
        );
        assert!(!statement.contains("{ $item iid"), "{statement}");
        assert_eq!(explained(&[]), "");
        for iid in &mut iids {
            assert_eq!(type_bridge_iid_close(iid), TypeBridgeStatus::Ok);
        }
    }
}
