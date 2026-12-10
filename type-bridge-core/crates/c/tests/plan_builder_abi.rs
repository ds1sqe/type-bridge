//! The ABI 1.7 plan builder: the C purchase gives the hand-built purchase
//! bytes, invalid arguments surface at build in call order, and the
//! pointer contract holds.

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
    TypeBridgeByteView, TypeBridgeExecutionDiagnosticCategory, TypeBridgeExecutionDiagnosticViewV1,
    TypeBridgePlanCondition, TypeBridgePlanInteger64, TypeBridgePlanStep, TypeBridgePlanString,
    TypeBridgeSchemaPackageDescriptorV1, TypeBridgeStatus,
};

#[path = "support/purchase_package.rs"]
mod purchase_package;
#[cfg(not(windows))]
#[path = "support/temp.rs"]
mod temp;

use purchase_package::{PREFIX, PurchasePackage, purchase_package};
#[cfg(not(windows))]
use temp::TempDirectory;

struct AllocationProbe;
thread_local! {
    static ALLOCATIONS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}
// Count only the probing thread, so unrelated parallel tests cannot affect the result.
unsafe impl std::alloc::GlobalAlloc for AllocationProbe {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        ALLOCATIONS.with(|count| {
            if let Some(n) = count.get() {
                count.set(Some(n + 1));
            }
        });
        // SAFETY: the unchanged allocation contract is forwarded to System.
        unsafe { std::alloc::System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: std::alloc::Layout) {
        // SAFETY: the unchanged allocation contract is forwarded to System.
        unsafe { std::alloc::System.dealloc(pointer, layout) }
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: std::alloc::Layout, size: usize) -> *mut u8 {
        ALLOCATIONS.with(|count| {
            if let Some(n) = count.get() {
                count.set(Some(n + 1));
            }
        });
        // SAFETY: the unchanged allocation contract is forwarded to System.
        unsafe { std::alloc::System.realloc(pointer, layout, size) }
    }
}
#[global_allocator]
static ALLOCATOR: AllocationProbe = AllocationProbe;

type Builder = c_void;
type Plan = c_void;
type TypeBridgeSchemaPackage = c_void;
type TypeBridgeExecutionDiagnostics = c_void;
type Record = c_void;

const ENTITY: u32 = 1;
const RELATION: u32 = 2;
const BINDING: u32 = 1;
const INPUT: u32 = 2;
const VALUE: u32 = 3;
const EXPR: u32 = 4;
const EQUAL: u32 = 1;
const GREATER: u32 = 5;
const GREATER_OR_EQUAL: u32 = 6;
const SUB: u32 = 2;
const STRING: i32 = 1;

#[repr(C)]
struct FetchRole {
    role: u32,
    required: u8,
}

unsafe extern "C" {
    fn type_bridge_schema_package_authority_json(
        package: *const TypeBridgeSchemaPackage,
        out: *mut TypeBridgeByteView,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_model_field(b: *mut Builder, model: u32, field: u32) -> u32;

    fn type_bridge_execution_diagnostics_path_get_v1(
        diagnostics: *const TypeBridgeExecutionDiagnostics,
        diagnostic_index: usize,
        path_index: usize,
        out: *mut type_bridge_c::TypeBridgeExecutionDiagnosticPathViewV1,
    ) -> TypeBridgeStatus;

    fn type_bridge_plan_builder_new_with_package(
        package: *const TypeBridgeSchemaPackage,
        options: *const type_bridge_c::TypeBridgePlanOptionsV1,
        out: *mut *mut Builder,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_type_token(
        builder: *mut Builder,
        token: *const type_bridge_c::TypeBridgeProjectedTokenV1,
        opener: TypeBridgeByteView,
        out: *mut u32,
    ) -> TypeBridgeStatus;

    fn type_bridge_plan_builder_by_iid(
        b: *mut Builder,
        owner: u32,
        iid: TypeBridgeByteView,
    ) -> TypeBridgeStatus;

    fn type_bridge_plan_integer_64_literal(value: i64) -> TypeBridgePlanInteger64;
    fn type_bridge_plan_string_literal(value: TypeBridgeByteView) -> TypeBridgePlanString;
    fn type_bridge_plan_string_key(
        b: *mut Builder,
        owner: u32,
        field: u32,
        value: TypeBridgePlanString,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_integer_64_field(
        b: *mut Builder,
        owner: u32,
        field: u32,
    ) -> TypeBridgePlanInteger64;
    fn type_bridge_plan_integer_64_ge(
        left: TypeBridgePlanInteger64,
        right: TypeBridgePlanInteger64,
    ) -> TypeBridgePlanCondition;
    fn type_bridge_plan_integer_64_gt(
        left: TypeBridgePlanInteger64,
        right: TypeBridgePlanInteger64,
    ) -> TypeBridgePlanCondition;
    fn type_bridge_plan_integer_64_add(
        left: TypeBridgePlanInteger64,
        right: TypeBridgePlanInteger64,
    ) -> TypeBridgePlanInteger64;
    fn type_bridge_plan_integer_64_mul(
        left: TypeBridgePlanInteger64,
        right: TypeBridgePlanInteger64,
    ) -> TypeBridgePlanInteger64;
    fn type_bridge_plan_integer_64_sub(
        left: TypeBridgePlanInteger64,
        right: TypeBridgePlanInteger64,
    ) -> TypeBridgePlanInteger64;
    fn type_bridge_plan_integer_64_set(
        b: *mut Builder,
        owner: u32,
        field: u32,
        value: TypeBridgePlanInteger64,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_require(
        b: *mut Builder,
        condition: TypeBridgePlanCondition,
    ) -> TypeBridgeStatus;
    fn type_bridge_execution_diagnostics_count(
        diagnostics: *const TypeBridgeExecutionDiagnostics,
        count: *mut usize,
    ) -> TypeBridgeStatus;

    fn type_bridge_plan_builder_fetch(
        b: *mut Builder,
        thing: u32,
        roles: *const FetchRole,
        count: usize,
    ) -> TypeBridgeStatus;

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
    fn type_bridge_plan_canonical_bytes(
        plan: *const Plan,
        buffer: *mut u8,
        capacity: usize,
        out_len: *mut usize,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_free(plan: *mut *mut Plan);

    fn type_bridge_plan_builder_new(out: *mut *mut Builder) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_free(builder: *mut *mut Builder);
    fn type_bridge_plan_builder_type(
        b: *mut Builder,
        kind: u32,
        label: TypeBridgeByteView,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_owns(
        b: *mut Builder,
        owner: u32,
        attribute: TypeBridgeByteView,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_role(
        b: *mut Builder,
        relation: u32,
        role: TypeBridgeByteView,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_value_string(
        b: *mut Builder,
        input: TypeBridgeByteView,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_value_integer_64(
        b: *mut Builder,
        input: i64,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_value_double_64(
        b: *mut Builder,
        bits: u64,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_value_boolean(
        b: *mut Builder,
        input: u8,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_value_date(
        b: *mut Builder,
        input: TypeBridgeByteView,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_value_datetime(
        b: *mut Builder,
        input: TypeBridgeByteView,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_value_datetime_tz(
        b: *mut Builder,
        input: TypeBridgeByteView,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_value_decimal(
        b: *mut Builder,
        input: TypeBridgeByteView,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_value_duration(
        b: *mut Builder,
        input: TypeBridgeByteView,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_exact(b: *mut Builder, ty: u32, out: *mut u32) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_field(
        b: *mut Builder,
        owner: u32,
        field: u32,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_compare(
        b: *mut Builder,
        left_kind: u32,
        left: u32,
        comparator: u32,
        right_kind: u32,
        right: u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_input(
        b: *mut Builder,
        name: TypeBridgeByteView,
        value_type: i32,
        optional: u8,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_let(
        b: *mut Builder,
        name: TypeBridgeByteView,
        kind: u32,
        id: u32,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_expr_arith(
        b: *mut Builder,
        op: u32,
        left_kind: u32,
        left: u32,
        right_kind: u32,
        right: u32,
        out: *mut u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_update(
        b: *mut Builder,
        owner: u32,
        field: u32,
        kind: u32,
        operand: u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_insert(b: *mut Builder, ty: u32, out: *mut u32)
    -> TypeBridgeStatus;
    fn type_bridge_plan_builder_thing_field(
        b: *mut Builder,
        thing: u32,
        field: u32,
        kind: u32,
        operand: u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_thing_player(
        b: *mut Builder,
        thing: u32,
        role: u32,
        player: u32,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_row(
        b: *mut Builder,
        values: *const u32,
        count: usize,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_returning(
        b: *mut Builder,
        bindings: *const u32,
        count: usize,
    ) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_count(b: *mut Builder) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_exists(b: *mut Builder) -> TypeBridgeStatus;
    fn type_bridge_plan_builder_build(
        b: *const Builder,
        package: *const TypeBridgeSchemaPackage,
        out_plan: *mut *mut Plan,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;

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

/// An open package handle over the emitted purchase descriptor bytes.
struct OpenPackage {
    handle: *mut TypeBridgeSchemaPackage,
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

/// Owned builder whose calls must keep the pointer contract.
struct B(*mut Builder);

impl B {
    fn new() -> Self {
        let mut builder = ptr::null_mut();
        // SAFETY: one writable owner slot.
        assert_eq!(
            unsafe { type_bridge_plan_builder_new(&mut builder) },
            TypeBridgeStatus::Ok
        );
        Self(builder)
    }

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

    fn ok(&self, call: impl FnOnce(*mut Builder) -> TypeBridgeStatus) {
        assert_eq!(call(self.0), TypeBridgeStatus::Ok);
    }

    fn text(&self, label: &str) -> TypeBridgeByteView {
        view(label.as_bytes())
    }

    /// Build and return the canonical bytes, or the status and first code.
    fn build(&self, package: &OpenPackage) -> Result<Vec<u8>, (TypeBridgeStatus, String)> {
        let mut plan = ptr::null_mut();
        let mut diagnostics = ptr::null_mut();
        // SAFETY: live handles and two distinct output slots.
        let status = unsafe {
            type_bridge_plan_builder_build(self.0, package.handle, &mut plan, &mut diagnostics)
        };
        if status != TypeBridgeStatus::Ok {
            assert!(plan.is_null() && !diagnostics.is_null());
            return Err((status, take_code(diagnostics)));
        }
        assert!(diagnostics.is_null());
        let mut length = 0;
        // SAFETY: a live plan; a length query writes no bytes.
        unsafe { type_bridge_plan_canonical_bytes(plan, ptr::null_mut(), 0, &mut length) };
        let mut bytes = vec![0; length];
        // SAFETY: the buffer holds `length` writable bytes.
        let status = unsafe {
            type_bridge_plan_canonical_bytes(plan, bytes.as_mut_ptr(), length, &mut length)
        };
        assert_eq!(status, TypeBridgeStatus::Ok);
        // SAFETY: the plan handle is owned here.
        unsafe { type_bridge_plan_free(&mut plan) };
        Ok(bytes)
    }
}

impl Drop for B {
    fn drop(&mut self) {
        // SAFETY: the builder handle is owned here.
        unsafe { type_bridge_plan_builder_free(&mut self.0) };
        assert!(self.0.is_null());
    }
}

/// The purchase through the exported entry points, in the order of
/// `support/purchase_builder.c`.
#[allow(clippy::too_many_lines)]
fn built_purchase(package: &OpenPackage, order: &str, item_id: &str, account_id: &str) -> Vec<u8> {
    let p = B::new();
    // SAFETY (every call below): a live builder, valid views and one
    // writable output slot per call.
    unsafe {
        let ty = |kind, label: &str| {
            p.id(|b, out| type_bridge_plan_builder_type(b, kind, p.text(label), out))
        };
        let item_type = ty(ENTITY, "item");
        let account_type = ty(ENTITY, "account");
        let purchase_type = ty(RELATION, "purchase");
        let owns = |owner, attribute: &str| {
            p.id(|b, out| type_bridge_plan_builder_owns(b, owner, p.text(attribute), out))
        };
        let item_key_field = owns(item_type, "item-id");
        let account_key_field = owns(account_type, "account-id");
        let stock_field = owns(item_type, "stock");
        let price_field = owns(item_type, "price");
        let balance_field = owns(account_type, "balance");
        let order_field = owns(purchase_type, "order-id");
        let role = |label: &str| {
            p.id(|b, out| type_bridge_plan_builder_role(b, purchase_type, p.text(label), out))
        };
        let buyer_role = role("buyer");
        let item_role = role("item");

        let item = p.id(|b, out| type_bridge_plan_builder_exact(b, item_type, out));
        let account = p.id(|b, out| type_bridge_plan_builder_exact(b, account_type, out));
        let input = |name: &str| {
            p.id(|b, out| type_bridge_plan_builder_input(b, p.text(name), STRING, 0, out))
        };
        let order_input = input("order_id");
        let item_input = input("item_id");
        let account_input = input("account_id");
        let field =
            |owner, field| p.id(|b, out| type_bridge_plan_builder_field(b, owner, field, out));
        let item_key = field(item, item_key_field);
        let account_key = field(account, account_key_field);
        let stock = field(item, stock_field);
        let price = field(item, price_field);
        let balance = field(account, balance_field);
        let zero = p.id(|b, out| type_bridge_plan_builder_value_integer_64(b, 0, out));
        let one = p.id(|b, out| type_bridge_plan_builder_value_integer_64(b, 1, out));
        let compare =
            |lk, l, c, rk, r| p.ok(|b| type_bridge_plan_builder_compare(b, lk, l, c, rk, r));
        compare(BINDING, item_key, EQUAL, INPUT, item_input);
        compare(BINDING, account_key, EQUAL, INPUT, account_input);
        compare(BINDING, stock, GREATER, VALUE, zero);
        compare(BINDING, balance, GREATER_OR_EQUAL, BINDING, price);
        let sub = |lk, l, rk, r| {
            p.id(|b, out| type_bridge_plan_builder_expr_arith(b, SUB, lk, l, rk, r, out))
        };
        let let_ = |name: &str, expr| {
            p.id(|b, out| type_bridge_plan_builder_let(b, p.text(name), EXPR, expr, out))
        };
        let next_stock = let_("next_stock", sub(BINDING, stock, VALUE, one));
        let next_balance = let_("next_balance", sub(BINDING, balance, BINDING, price));
        p.ok(|b| type_bridge_plan_builder_update(b, item, stock_field, BINDING, next_stock));
        p.ok(|b| type_bridge_plan_builder_update(b, account, balance_field, BINDING, next_balance));
        let purchase = p.id(|b, out| type_bridge_plan_builder_insert(b, purchase_type, out));
        p.ok(|b| {
            type_bridge_plan_builder_thing_field(b, purchase, order_field, INPUT, order_input)
        });
        p.ok(|b| type_bridge_plan_builder_thing_player(b, purchase, buyer_role, account));
        p.ok(|b| type_bridge_plan_builder_thing_player(b, purchase, item_role, item));
        let text = |value: &str| {
            p.id(|b, out| type_bridge_plan_builder_value_string(b, p.text(value), out))
        };
        let row = [text(order), text(item_id), text(account_id)];
        p.ok(|b| type_bridge_plan_builder_row(b, row.as_ptr(), row.len()));
        p.build(package).expect("the purchase builds")
    }
}

#[test]
fn c_builder_purchase_bytes_equal_the_hand_built_plan() {
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    let built = built_purchase(&package, "O1", "I1", "A1");
    let hand = fixture.hand_built("O1", "I1", "A1");
    assert_eq!(
        String::from_utf8(built).unwrap(),
        String::from_utf8(hand.canonical_bytes().unwrap()).unwrap()
    );
}

#[test]
fn invalid_arguments_surface_at_build_first_in_call_order() {
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);

    // An unknown kind constant; later invalid calls do not replace it.
    let p = B::new();
    // SAFETY (every call below): a live builder, valid views, one slot.
    unsafe {
        p.id(|b, out| type_bridge_plan_builder_type(b, 9, p.text("item"), out));
        p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("bad label!"), out));
    }
    assert_eq!(
        p.build(&package),
        Err((
            TypeBridgeStatus::InvalidArgument,
            "c_plan_builder_constant_invalid".to_owned()
        ))
    );

    // Unknown ids, a non-canonical value and an expression as a plain operand.
    for (call, code) in [
        (
            Box::new(|p: &B| unsafe {
                p.id(|b, out| type_bridge_plan_builder_exact(b, 7, out));
            }) as Box<dyn Fn(&B)>,
            "c_plan_builder_id_unknown",
        ),
        (
            Box::new(|p: &B| unsafe {
                p.id(|b, out| type_bridge_plan_builder_value_decimal(b, p.text("1.50"), out));
            }),
            "c_plan_builder_value_invalid",
        ),
        (
            Box::new(|p: &B| unsafe {
                p.ok(|b| type_bridge_plan_builder_compare(b, EXPR, 0, EQUAL, VALUE, 0));
            }),
            "c_plan_builder_operand_invalid",
        ),
    ] {
        let p = B::new();
        call(&p);
        assert_eq!(
            p.build(&package),
            Err((TypeBridgeStatus::InvalidArgument, code.to_owned()))
        );
    }

    // The core builder's own rules: fresh names, and no count on a write.
    let p = B::new();
    // SAFETY (every call below): a live builder, valid views, one slot.
    unsafe {
        p.id(|b, out| type_bridge_plan_builder_input(b, p.text("x"), STRING, 0, out));
        p.id(|b, out| type_bridge_plan_builder_input(b, p.text("x"), STRING, 0, out));
    }
    assert_eq!(
        p.build(&package),
        Err((
            TypeBridgeStatus::InvalidArgument,
            "query_plan_builder_duplicate_name".to_owned()
        ))
    );
    let p = B::new();
    // SAFETY (every call below): a live builder, valid views, one slot.
    unsafe {
        let purchase =
            p.id(|b, out| type_bridge_plan_builder_type(b, RELATION, p.text("purchase"), out));
        p.id(|b, out| type_bridge_plan_builder_insert(b, purchase, out));
        // A write answers its count; existence is a read question.
        p.ok(|b| type_bridge_plan_builder_exists(b));
    }
    assert_eq!(
        p.build(&package),
        Err((
            TypeBridgeStatus::InvalidArgument,
            "query_plan_builder_write_operation".to_owned()
        ))
    );
}

#[test]
fn reads_count_and_return_rows_and_typed_values_register() {
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    let p = B::new();
    // SAFETY (every call below): a live builder, valid views, one slot.
    let item = unsafe {
        let item_type =
            p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("item"), out));
        p.id(|b, out| type_bridge_plan_builder_exact(b, item_type, out))
    };
    // SAFETY: as above; the binding array outlives the call.
    unsafe { p.ok(|b| type_bridge_plan_builder_returning(b, [item].as_ptr(), 1)) };
    let rows = p.build(&package).expect("a read plan builds");
    assert!(
        String::from_utf8(rows)
            .unwrap()
            .contains(r#""operation":{"kind":"rows"}"#)
    );
    // SAFETY: as above.
    unsafe { p.ok(|b| type_bridge_plan_builder_count(b)) };
    let count = p.build(&package).expect("a count plan builds");
    assert!(
        String::from_utf8(count)
            .unwrap()
            .contains(r#""operation":{"kind":"count"}"#)
    );

    // Every typed value constructor accepts its canonical form.
    let p = B::new();
    // SAFETY (every call below): a live builder, valid views, one slot.
    let ids = unsafe {
        [
            p.id(|b, out| type_bridge_plan_builder_value_string(b, p.text("text"), out)),
            p.id(|b, out| type_bridge_plan_builder_value_integer_64(b, -7, out)),
            p.id(|b, out| type_bridge_plan_builder_value_double_64(b, 1.5f64.to_bits(), out)),
            p.id(|b, out| type_bridge_plan_builder_value_boolean(b, 1, out)),
            p.id(|b, out| type_bridge_plan_builder_value_date(b, p.text("2026-08-11"), out)),
            p.id(|b, out| {
                type_bridge_plan_builder_value_datetime(b, p.text("2026-08-11T07:30:00.5"), out)
            }),
            p.id(|b, out| {
                type_bridge_plan_builder_value_datetime_tz(b, p.text("2026-08-11T07:30:00Z"), out)
            }),
            p.id(|b, out| type_bridge_plan_builder_value_decimal(b, p.text("12.5"), out)),
            p.id(|b, out| {
                type_bridge_plan_builder_value_duration(b, p.text("P1M2DT3.000000004S"), out)
            }),
        ]
    };
    assert_eq!(ids, [0, 1, 2, 3, 4, 5, 6, 7, 8], "value ids are dense");
    // SAFETY: as above.
    unsafe {
        let item_type =
            p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("item"), out));
        let item = p.id(|b, out| type_bridge_plan_builder_exact(b, item_type, out));
        p.ok(|b| type_bridge_plan_builder_returning(b, [item].as_ptr(), 1));
    }
    p.build(&package)
        .expect("canonical values of every type leave the builder valid");
    // A Boolean other than zero or one is not canonical.
    // SAFETY: as above.
    unsafe { p.id(|b, out| type_bridge_plan_builder_value_boolean(b, 2, out)) };
    assert_eq!(
        p.build(&package),
        Err((
            TypeBridgeStatus::InvalidArgument,
            "c_plan_builder_value_invalid".to_owned()
        ))
    );
}

#[test]
fn pointer_contract_rejects_before_any_write() {
    let p = B::new();
    let label = b"item";
    // A null builder or output slot.
    let mut out = 9u32;
    // SAFETY: null pointers are rejected by contract.
    unsafe {
        assert_eq!(
            type_bridge_plan_builder_type(ptr::null_mut(), ENTITY, view(label), &mut out),
            TypeBridgeStatus::InvalidArgument
        );
        assert_eq!(out, 0, "the fenced output is cleared first");
        assert_eq!(
            type_bridge_plan_builder_type(p.0, ENTITY, view(label), ptr::null_mut()),
            TypeBridgeStatus::InvalidArgument
        );
        // A view with null data and a non-zero length.
        out = 9;
        let hostile = TypeBridgeByteView {
            data: ptr::null(),
            length: 3,
        };
        assert_eq!(
            type_bridge_plan_builder_type(p.0, ENTITY, hostile, &mut out),
            TypeBridgeStatus::InvalidArgument
        );
        assert_eq!(out, 0);
        // An output inside the input label is rejected and not written.
        let mut text = *b"itemXXXX";
        let alias = text.as_mut_ptr().cast::<u32>();
        assert_eq!(
            type_bridge_plan_builder_type(p.0, ENTITY, view(&text), alias),
            TypeBridgeStatus::InvalidArgument
        );
        assert_eq!(&text, b"itemXXXX");
        // An unaligned output slot is accepted.
        let mut slots = [0u8; 8];
        let unaligned = slots.as_mut_ptr().add(1).cast::<u32>();
        assert_eq!(
            type_bridge_plan_builder_type(p.0, ENTITY, view(label), unaligned),
            TypeBridgeStatus::Ok
        );
        // A null row array with a non-zero count.
        assert_eq!(
            type_bridge_plan_builder_row(p.0, ptr::null(), 1),
            TypeBridgeStatus::InvalidArgument
        );
        assert_eq!(
            type_bridge_plan_builder_row(p.0, ptr::null(), 0),
            TypeBridgeStatus::Ok
        );
        // Free accepts a null owner slot and a null handle.
        type_bridge_plan_builder_free(ptr::null_mut());
        let mut none = ptr::null_mut();
        type_bridge_plan_builder_free(&mut none);
    }
}

/// Strict C17/C++17 compile of the shared C purchase program.
#[cfg(not(windows))]
#[test]
fn c_purchase_builder_compiles_under_strict_c17_and_cpp17() {
    let stage = TempDirectory::new("plan_builder");
    let include = Path::new(env!("CARGO_MANIFEST_DIR")).join("include");
    let support = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support");
    let source = support.join("purchase_builder.c");
    for (compiler, standard, language) in [
        ("gcc", "c17", "c"),
        ("clang", "c17", "c"),
        ("g++", "c++17", "c++"),
        ("clang++", "c++17", "c++"),
    ] {
        if cfg!(target_os = "macos") && compiler.starts_with('g') {
            continue;
        }
        let object = stage.path().join(format!("purchase-{compiler}.o"));
        let output = Command::new(compiler)
            .arg("-DTYPE_BRIDGE_C_LEGACY_V2")
            .arg(format!("-std={standard}"))
            .args(["-Wall", "-Wextra", "-Werror", "-pedantic-errors", "-c"])
            .args(["-x", language])
            .arg("-I")
            .arg(&include)
            .arg("-I")
            .arg(&support)
            .arg(&source)
            .arg("-o")
            .arg(&object)
            .output()
            .unwrap_or_else(|error| panic!("{compiler} is required: {error}"));
        assert!(
            output.status.success(),
            "{compiler} {standard} rejected the purchase builder:\n{}",
            String::from_utf8_lossy(&output.stderr),
        );
    }
}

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

/// The compiled C purchase, linked against the shared library and the
/// generated purchase package, prints the hand-built purchase bytes.
#[cfg(unix)]
#[test]
fn compiled_c_purchase_prints_the_hand_built_bytes() {
    let Some(library) = native_library() else {
        return;
    };
    let fixture = purchase_package();
    let stage = TempDirectory::new("plan_builder_golden");
    for (path, bytes) in fixture.package.files() {
        let target = stage.path().join(path);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(target, bytes).unwrap();
    }
    let main = stage.path().join("main.c");
    fs::write(
        &main,
        format!(
            r#"#include <stdio.h>
#include <stdlib.h>
#include <typebridge/type_bridge.h>
#include <{PREFIX}/models.h>
#include "purchase_builder.h"

int main(void) {{
  type_bridge_schema_package_t *package = NULL;
  type_bridge_execution_diagnostics_t *package_diagnostics = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_plan_t *plan = NULL;
  uint8_t *bytes;
  size_t length = 0u, index;
  if ({PREFIX}_schema_package_open(&package, &package_diagnostics) != TYPE_BRIDGE_STATUS_OK) return 2;
  if (purchase_build(package, "O1", "I1", "A1", &plan, &diagnostics) != TYPE_BRIDGE_STATUS_OK) return 3;
  (void)type_bridge_plan_canonical_bytes(plan, NULL, 0u, &length);
  bytes = (uint8_t *)malloc(length);
  if (bytes == NULL || type_bridge_plan_canonical_bytes(plan, bytes, length, &length) != TYPE_BRIDGE_STATUS_OK) return 4;
  for (index = 0u; index < length; ++index) putchar(bytes[index]);
  free(bytes);
  type_bridge_plan_free(&plan);
  return type_bridge_schema_package_close(&package) == TYPE_BRIDGE_STATUS_OK ? 0 : 5;
}}
"#
        ),
    )
    .unwrap();
    let include = Path::new(env!("CARGO_MANIFEST_DIR")).join("include");
    let support = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support");
    let directory = library.parent().unwrap();
    let executable = stage.path().join("purchase");
    let compile = Command::new("cc")
        .arg("-DTYPE_BRIDGE_C_LEGACY_V2")
        .args([
            "-std=c17",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-pedantic-errors",
        ])
        .arg("-I")
        .arg(&include)
        .arg("-I")
        .arg(&support)
        .arg("-I")
        .arg(stage.path().join("include"))
        .arg(&main)
        .arg(support.join("purchase_builder.c"))
        .arg(stage.path().join("src/models.c"))
        .arg("-L")
        .arg(directory)
        .arg("-ltype_bridge_c")
        .arg(format!("-Wl,-rpath,{}", directory.display()))
        .arg("-o")
        .arg(&executable)
        .output()
        .expect("a C compiler is required");
    assert!(
        compile.status.success(),
        "the C purchase failed to build:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&executable)
        .output()
        .expect("the C purchase runs");
    assert!(
        run.status.success(),
        "the C purchase failed with {}",
        run.status
    );
    assert_eq!(
        String::from_utf8(run.stdout).unwrap(),
        String::from_utf8(
            fixture
                .hand_built("O1", "I1", "A1")
                .canonical_bytes()
                .unwrap()
        )
        .unwrap()
    );
}

#[test]
fn c_fetch_bytes_equal_the_core_builder_and_terminal_errors_surface() {
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    for required in [false, true] {
        let p = B::new();
        // SAFETY: live handles, readable arrays and distinct writable outputs.
        unsafe {
            let ty =
                p.id(|b, out| type_bridge_plan_builder_type(b, RELATION, p.text("purchase"), out));
            let thing = p.id(|b, out| type_bridge_plan_builder_exact(b, ty, out));
            let field =
                p.id(|b, out| type_bridge_plan_builder_owns(b, ty, p.text("order-id"), out));
            let key = p.id(|b, out| type_bridge_plan_builder_field(b, thing, field, out));
            let order = p
                .id(|b, out| type_bridge_plan_builder_input(b, p.text("order_id"), STRING, 0, out));
            p.ok(|b| type_bridge_plan_builder_compare(b, BINDING, key, EQUAL, INPUT, order));
            let roles = [
                FetchRole {
                    role: p.id(|b, out| type_bridge_plan_builder_role(b, ty, p.text("buyer"), out)),
                    required: 1,
                },
                FetchRole {
                    role: p.id(|b, out| type_bridge_plan_builder_role(b, ty, p.text("item"), out)),
                    required: u8::from(required),
                },
            ];
            p.ok(|b| type_bridge_plan_builder_fetch(b, thing, roles.as_ptr(), roles.len()));
            let value = p.id(|b, out| type_bridge_plan_builder_value_string(b, p.text("O1"), out));
            p.ok(|b| type_bridge_plan_builder_row(b, &value, 1));
            assert_eq!(
                p.build(&package).unwrap(),
                fixture.read_back(required).canonical_bytes().unwrap()
            );
            p.ok(|b| type_bridge_plan_builder_fetch(b, thing, ptr::null(), 0));
            assert_eq!(
                p.build(&package).unwrap_err().1,
                "query_plan_builder_fetch_once"
            );
        }
    }
    for fetch_first in [false, true] {
        let p = B::new();
        // SAFETY: live handles and valid output slots.
        unsafe {
            let ty =
                p.id(|b, out| type_bridge_plan_builder_type(b, RELATION, p.text("purchase"), out));
            let thing = p.id(|b, out| type_bridge_plan_builder_exact(b, ty, out));
            if fetch_first {
                p.ok(|b| type_bridge_plan_builder_fetch(b, thing, ptr::null(), 0));
            }
            p.ok(|b| type_bridge_plan_builder_count(b));
            if !fetch_first {
                p.ok(|b| type_bridge_plan_builder_fetch(b, thing, ptr::null(), 0));
            }
            assert_eq!(
                p.build(&package).unwrap_err().1,
                "query_plan_builder_terminal_conflict"
            );
        }
    }
}

#[test]
fn fetch_role_arrays_validate_pointer_ranges_and_boolean_flags() {
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    let p = B::new();
    // SAFETY: invalid pointer/length pairs and overflow are rejected before reads.
    unsafe {
        assert_eq!(
            type_bridge_plan_builder_fetch(p.0, 0, ptr::null(), 1),
            TypeBridgeStatus::InvalidArgument
        );
        assert_eq!(
            type_bridge_plan_builder_fetch(p.0, 0, ptr::dangling(), usize::MAX),
            TypeBridgeStatus::InvalidArgument
        );
        let ty = p.id(|b, out| type_bridge_plan_builder_type(b, RELATION, p.text("purchase"), out));
        let thing = p.id(|b, out| type_bridge_plan_builder_exact(b, ty, out));
        let role = p.id(|b, out| type_bridge_plan_builder_role(b, ty, p.text("buyer"), out));
        let roles = [FetchRole { role, required: 2 }];
        p.ok(|b| type_bridge_plan_builder_fetch(b, thing, roles.as_ptr(), roles.len()));
        assert_eq!(
            p.build(&package).unwrap_err().1,
            "c_plan_builder_constant_invalid"
        );
    }
}

#[test]
fn typed_constructor_poison_reaches_build_with_one_named_diagnostic() {
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    let p = B::new();
    // SAFETY: the builder and all output slots remain live, and the two literals borrow no memory.
    unsafe {
        let poison = type_bridge_plan_integer_64_sub(
            type_bridge_plan_integer_64_literal(2),
            type_bridge_plan_integer_64_literal(1),
        );
        assert_eq!(
            type_bridge_plan_integer_64_set(p.0, 0, 0, poison),
            TypeBridgeStatus::InvalidArgument
        );
        let mut plan = ptr::null_mut();
        let mut diagnostics = ptr::null_mut();
        assert_eq!(
            type_bridge_plan_builder_build(p.0, package.handle, &mut plan, &mut diagnostics),
            TypeBridgeStatus::InvalidArgument
        );
        assert!(plan.is_null());
        let mut count = 0;
        assert_eq!(
            type_bridge_execution_diagnostics_count(diagnostics, &mut count),
            TypeBridgeStatus::Ok
        );
        assert_eq!(count, 1);
        let mut item = std::mem::MaybeUninit::<TypeBridgeExecutionDiagnosticViewV1>::uninit();
        assert_eq!(
            type_bridge_execution_diagnostics_get_v1(diagnostics, 0, item.as_mut_ptr()),
            TypeBridgeStatus::Ok
        );
        let item = item.assume_init();
        assert_eq!(
            item.category,
            TypeBridgeExecutionDiagnosticCategory::InvalidInput
        );
        assert_eq!(
            std::slice::from_raw_parts(item.code.data, item.code.length),
            b"c_plan_constructor_missing_builder"
        );
        assert_eq!(
            std::slice::from_raw_parts(item.message.data, item.message.length),
            b"tb_integer_64_sub: no operand carried a builder"
        );
        assert_eq!(item.path_count, 0);
        type_bridge_execution_diagnostics_close(&mut diagnostics);
        assert!(diagnostics.is_null());
    }
}

#[test]
fn typed_fields_key_and_expression_match_explicit_core_bytes() {
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::migration_assertion::ValueComparator;
    use type_bridge_contract::query_plan::{ArithOp, Expr, PlanBuilder as CoreBuilder};
    use type_bridge_contract::query_plan::{QueryOperand, Site};
    use type_bridge_contract::schema::OwnsFactId;
    use type_bridge_contract::value::{CanonicalString, CanonicalValue};
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    let p = B::new();
    // SAFETY: all handles, views and output slots remain live for these calls.
    unsafe {
        let model = p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("item"), out));
        let key = p.id(|b, out| type_bridge_plan_builder_owns(b, model, p.text("item-id"), out));
        let stock = p.id(|b, out| type_bridge_plan_builder_owns(b, model, p.text("stock"), out));
        let item = p.id(|b, out| type_bridge_plan_builder_exact(b, model, out));
        p.ok(|b| {
            type_bridge_plan_string_key(b, item, key, type_bridge_plan_string_literal(p.text("I1")))
        });
        let value = type_bridge_plan_integer_64_field(p.0, item, stock);
        p.ok(|b| {
            type_bridge_plan_require(
                b,
                type_bridge_plan_integer_64_gt(value, type_bridge_plan_integer_64_literal(0)),
            )
        });
        p.ok(|b| {
            type_bridge_plan_integer_64_set(
                b,
                item,
                stock,
                type_bridge_plan_integer_64_sub(value, type_bridge_plan_integer_64_literal(1)),
            )
        });
    }
    // Typed calls bind their values in place; every value is a parameter
    // in the canonical form, so the core oracle states them as literals.
    let literal = |value| QueryOperand::Literal { value };
    let mut core = CoreBuilder::new();
    let model = TypeId::new(TypeKind::Entity, "item").unwrap();
    let item = core.exact(model.clone());
    let key = core.field(item, AttributeId::new("item-id").unwrap());
    core.compare(
        QueryOperand::Binding { binding: key },
        ValueComparator::Equal,
        literal(CanonicalValue::String(CanonicalString::new("I1").unwrap())),
    );
    let stock = core.field(item, AttributeId::new("stock").unwrap());
    core.compare(
        QueryOperand::Binding { binding: stock },
        ValueComparator::Greater,
        literal(CanonicalValue::Long(0)),
    );
    let next = core.let_value(
        Site::new(item, "stock"),
        Expr::Arith {
            op: ArithOp::Sub,
            lhs: Box::new(Expr::Operand(QueryOperand::Binding { binding: stock })),
            rhs: Box::new(Expr::Operand(literal(CanonicalValue::Long(1)))),
        },
    );
    core.update(
        item,
        OwnsFactId::new(model, AttributeId::new("stock").unwrap()).unwrap(),
        QueryOperand::Binding { binding: next },
    );
    let expected = core
        .build(
            fixture.authority.declared_schema(),
            fixture
                .authority
                .managed_state()
                .managed_semantic_schema()
                .clone(),
        )
        .unwrap()
        .canonical_bytes()
        .unwrap();
    assert_eq!(p.build(&package).unwrap(), expected);
}

#[test]
fn typed_iid_match_forwards_core_bytes_and_utf8_faults() {
    use type_bridge_contract::id::{TypeId, TypeKind};
    use type_bridge_contract::query_plan::PlanBuilder as CoreBuilder;
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    let p = B::new();
    let iid = "0x1234";
    // SAFETY: every builder, view and output slot remains live for the call.
    unsafe {
        let model = p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("item"), out));
        let item = p.id(|b, out| type_bridge_plan_builder_exact(b, model, out));
        p.ok(|b| type_bridge_plan_builder_by_iid(b, item, p.text(iid)));
        p.ok(|b| type_bridge_plan_builder_count(b));
    }
    let mut core = CoreBuilder::new();
    let item = core.exact(TypeId::new(TypeKind::Entity, "item").unwrap());
    core.by_iid(item, iid).count();
    let expected = core
        .build(
            fixture.authority.declared_schema(),
            fixture
                .authority
                .managed_state()
                .managed_semantic_schema()
                .clone(),
        )
        .unwrap()
        .canonical_bytes()
        .unwrap();
    assert_eq!(p.build(&package).unwrap(), expected);
    let invalid = B::new();
    let bytes = [255u8];
    // SAFETY: the non-UTF8 view is readable; text validation records a typed fault.
    unsafe {
        invalid.ok(|b| {
            type_bridge_plan_builder_by_iid(
                b,
                0,
                TypeBridgeByteView {
                    data: bytes.as_ptr(),
                    length: bytes.len(),
                },
            )
        });
    }
    let (_, code) = invalid.build(&package).unwrap_err();
    assert_eq!(code, "c_plan_builder_value_invalid");
}

#[test]
fn typed_lazy_fields_ignore_getter_order_and_unused_carriers() {
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::migration_assertion::ValueComparator;
    use type_bridge_contract::query_plan::PlanBuilder as CoreBuilder;
    use type_bridge_contract::query_plan::QueryOperand;
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    let mut core = CoreBuilder::new();
    let account = core.exact(TypeId::new(TypeKind::Entity, "account").unwrap());
    let item = core.exact(TypeId::new(TypeKind::Entity, "item").unwrap());
    let balance = core.field_value(account, AttributeId::new("balance").unwrap());
    let price = core.field_value(item, AttributeId::new("price").unwrap());
    core.compare(
        QueryOperand::Binding { binding: balance },
        ValueComparator::GreaterOrEqual,
        QueryOperand::Binding { binding: price },
    )
    .count();
    let expected = core
        .build(
            fixture.authority.declared_schema(),
            fixture
                .authority
                .managed_state()
                .managed_semantic_schema()
                .clone(),
        )
        .unwrap()
        .canonical_bytes()
        .unwrap();
    for mode in 0..4 {
        let p = B::new();
        // SAFETY: all carriers and views borrow this live builder through the consuming call.
        unsafe {
            let account_type =
                p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("account"), out));
            let item_type =
                p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("item"), out));
            let balance_field = p.id(|b, out| {
                type_bridge_plan_builder_owns(b, account_type, p.text("balance"), out)
            });
            let price_field =
                p.id(|b, out| type_bridge_plan_builder_owns(b, item_type, p.text("price"), out));
            let stock_field =
                p.id(|b, out| type_bridge_plan_builder_owns(b, item_type, p.text("stock"), out));
            let account = p.id(|b, out| type_bridge_plan_builder_exact(b, account_type, out));
            let item = p.id(|b, out| type_bridge_plan_builder_exact(b, item_type, out));
            let condition = match mode {
                0 => type_bridge_plan_integer_64_ge(
                    type_bridge_plan_integer_64_field(p.0, account, balance_field),
                    type_bridge_plan_integer_64_field(p.0, item, price_field),
                ),
                1 | 3 => {
                    if mode == 3 {
                        let _unused = type_bridge_plan_integer_64_field(p.0, item, stock_field);
                    }
                    let left = type_bridge_plan_integer_64_field(p.0, account, balance_field);
                    let right = type_bridge_plan_integer_64_field(p.0, item, price_field);
                    type_bridge_plan_integer_64_ge(left, right)
                }
                _ => {
                    let right = type_bridge_plan_integer_64_field(p.0, item, price_field);
                    let left = type_bridge_plan_integer_64_field(p.0, account, balance_field);
                    type_bridge_plan_integer_64_ge(left, right)
                }
            };
            p.ok(|b| type_bridge_plan_require(b, condition));
            p.ok(|b| type_bridge_plan_builder_count(b));
        }
        assert_eq!(
            p.build(&package).unwrap(),
            expected,
            "getter evaluation mode {mode}"
        );
    }
}

#[test]
fn typed_lazy_arithmetic_has_stable_depth_first_bytes_and_reuses_nodes() {
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::migration_assertion::{BindingId, ValueComparator};
    use type_bridge_contract::query_plan::QueryOperand;
    use type_bridge_contract::query_plan::{ArithOp, Expr, PlanBuilder as CoreBuilder, Site};
    use type_bridge_contract::value::CanonicalValue;
    fn operation(
        core: &mut CoreBuilder,
        site: Site,
        left: BindingId,
        op: ArithOp,
        literal: i64,
    ) -> BindingId {
        let right = core.bind_value(site.clone(), CanonicalValue::Long(literal));
        core.let_value(
            site,
            Expr::Arith {
                op,
                lhs: Box::new(Expr::Operand(QueryOperand::Binding { binding: left })),
                rhs: Box::new(Expr::Operand(right)),
            },
        )
    }
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    for depth in [1, 3] {
        for mode in 0..5 {
            let mut core = CoreBuilder::new();
            let account = core.exact(TypeId::new(TypeKind::Entity, "account").unwrap());
            // Mode 4 compares the account with itself; an unrelated item
            // would be a cross join nothing declares.
            let item =
                (mode != 4).then(|| core.exact(TypeId::new(TypeKind::Entity, "item").unwrap()));
            let balance = core.field_value(account, AttributeId::new("balance").unwrap());
            let mut left = operation(
                &mut core,
                Site::new(account, "balance"),
                balance,
                ArithOp::Sub,
                1,
            );
            if depth == 3 {
                left = operation(
                    &mut core,
                    Site::new(account, "balance"),
                    left,
                    ArithOp::Mul,
                    2,
                );
                left = operation(
                    &mut core,
                    Site::new(account, "balance"),
                    left,
                    ArithOp::Add,
                    3,
                );
            }
            let right = if mode == 4 {
                left
            } else {
                let item = item.unwrap();
                let stock = core.field_value(item, AttributeId::new("stock").unwrap());
                operation(&mut core, Site::new(item, "stock"), stock, ArithOp::Sub, 2)
            };
            core.compare(
                QueryOperand::Binding { binding: left },
                ValueComparator::GreaterOrEqual,
                QueryOperand::Binding { binding: right },
            )
            .count();
            let expected = core
                .build(
                    fixture.authority.declared_schema(),
                    fixture
                        .authority
                        .managed_state()
                        .managed_semantic_schema()
                        .clone(),
                )
                .unwrap()
                .canonical_bytes()
                .unwrap();
            let p = B::new();
            // SAFETY: all carriers, literals and arena nodes borrow this live builder through consumption.
            unsafe {
                let account_type =
                    p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("account"), out));
                let item_type =
                    p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("item"), out));
                let balance = p.id(|b, out| {
                    type_bridge_plan_builder_owns(b, account_type, p.text("balance"), out)
                });
                let stock = p
                    .id(|b, out| type_bridge_plan_builder_owns(b, item_type, p.text("stock"), out));
                let price = p
                    .id(|b, out| type_bridge_plan_builder_owns(b, item_type, p.text("price"), out));
                let account = p.id(|b, out| type_bridge_plan_builder_exact(b, account_type, out));
                let item = (mode != 4)
                    .then(|| p.id(|b, out| type_bridge_plan_builder_exact(b, item_type, out)));
                let left = || {
                    let mut expression = type_bridge_plan_integer_64_sub(
                        type_bridge_plan_integer_64_field(p.0, account, balance),
                        type_bridge_plan_integer_64_literal(1),
                    );
                    if depth == 3 {
                        expression = type_bridge_plan_integer_64_mul(
                            expression,
                            type_bridge_plan_integer_64_literal(2),
                        );
                        expression = type_bridge_plan_integer_64_add(
                            expression,
                            type_bridge_plan_integer_64_literal(3),
                        );
                    }
                    expression
                };
                let right = || {
                    type_bridge_plan_integer_64_sub(
                        type_bridge_plan_integer_64_field(p.0, item.unwrap(), stock),
                        type_bridge_plan_integer_64_literal(2),
                    )
                };
                let condition = match mode {
                    0 => type_bridge_plan_integer_64_ge(left(), right()),
                    1 | 3 => {
                        if mode == 3 {
                            let _unused = type_bridge_plan_integer_64_sub(
                                type_bridge_plan_integer_64_field(p.0, item.unwrap(), price),
                                type_bridge_plan_integer_64_literal(999),
                            );
                        }
                        let a = left();
                        let b = right();
                        type_bridge_plan_integer_64_ge(a, b)
                    }
                    2 => {
                        let b = right();
                        let a = left();
                        type_bridge_plan_integer_64_ge(a, b)
                    }
                    _ => {
                        let a = left();
                        type_bridge_plan_integer_64_ge(a, a)
                    }
                };
                p.ok(|b| type_bridge_plan_require(b, condition));
                p.ok(|b| type_bridge_plan_builder_count(b));
            }
            assert_eq!(
                p.build(&package).unwrap(),
                expected,
                "depth={depth}, creation mode={mode}"
            );
        }
    }
}

fn item_model_token(fixture: &PurchasePackage) -> type_bridge_c::TypeBridgeProjectedTokenV1 {
    use type_bridge_contract::id::{TypeId, TypeKind};
    use type_bridge_contract::projection::ProjectedTokenIdentity;
    token(
        fixture,
        ProjectedTokenIdentity::Model(TypeId::new(TypeKind::Entity, "item").unwrap()),
    )
}

fn item_field_token(
    fixture: &PurchasePackage,
    attribute: &str,
) -> type_bridge_c::TypeBridgeProjectedTokenV1 {
    use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
    use type_bridge_contract::projection::ProjectedTokenIdentity;
    use type_bridge_contract::schema::OwnsFactId;
    let owner = TypeId::new(TypeKind::Entity, "item").unwrap();
    let field = OwnsFactId::new(owner.clone(), AttributeId::new(attribute).unwrap()).unwrap();
    token(fixture, ProjectedTokenIdentity::Field { owner, field })
}

fn token(
    fixture: &PurchasePackage,
    identity: type_bridge_contract::projection::ProjectedTokenIdentity,
) -> type_bridge_c::TypeBridgeProjectedTokenV1 {
    type_bridge_c::TypeBridgeProjectedTokenV1 {
        struct_size: size_of::<type_bridge_c::TypeBridgeProjectedTokenV1>() as u32,
        version: 1,
        kind: identity.kind().as_u32(),
        ordinal: fixture
            .projection
            .projected_token_ordinal(&identity)
            .unwrap(),
        projection_digest: fixture
            .projection
            .projection_fingerprint()
            .as_fingerprint()
            .digest()
            .bytes(),
        reserved: [0; 4],
    }
}

#[test]
fn typed_context_retains_package_checks_brand_and_names_the_opener() {
    let fixture = purchase_package();
    let token = item_model_token(&fixture);
    let package = OpenPackage::new(&fixture);
    let mut pointer = ptr::null_mut();
    // SAFETY: package and output are live and disjoint; defaults need no options.
    assert_eq!(
        unsafe {
            type_bridge_plan_builder_new_with_package(package.handle, ptr::null(), &mut pointer)
        },
        TypeBridgeStatus::Ok
    );
    let bound = B(pointer);
    drop(package);
    // SAFETY: the recording owns its package Arc after the caller package closes.
    unsafe {
        let model = bound.id(|b, out| {
            type_bridge_plan_builder_type_token(b, &token, bound.text("shop_plan_open"), out)
        });
        bound.id(|b, out| type_bridge_plan_builder_exact(b, model, out));
        bound.ok(|b| type_bridge_plan_builder_count(b));
    }
    let package = OpenPackage::new(&fixture);
    assert!(bound.build(&package).is_ok());
    let mut foreign = token;
    foreign.projection_digest[0] ^= 1;
    let mut out = 99;
    // SAFETY: the foreign token is readable; identity disagreement is a content refusal.
    assert_ne!(
        unsafe {
            type_bridge_plan_builder_type_token(
                bound.0,
                &foreign,
                bound.text("shop_plan_open"),
                &mut out,
            )
        },
        TypeBridgeStatus::Ok
    );
    assert_eq!(out, 0);
    assert_eq!(
        bound.build(&package).unwrap_err().1,
        "generated_token_package_mismatch"
    );

    let raw = B::new();
    // SAFETY: raw is a live unbound builder; all arguments/output are readable/writable.
    assert_eq!(
        unsafe {
            type_bridge_plan_builder_type_token(raw.0, &token, raw.text("shop_plan_open"), &mut out)
        },
        TypeBridgeStatus::InvalidArgument
    );
    let mut plan = ptr::null_mut();
    let mut diagnostics = ptr::null_mut();
    // SAFETY: every handle and separate output remains live for these calls.
    unsafe {
        assert_eq!(
            type_bridge_plan_builder_build(raw.0, package.handle, &mut plan, &mut diagnostics),
            TypeBridgeStatus::InvalidArgument
        );
        let mut view = std::mem::MaybeUninit::<TypeBridgeExecutionDiagnosticViewV1>::uninit();
        assert_eq!(
            type_bridge_execution_diagnostics_get_v1(diagnostics, 0, view.as_mut_ptr()),
            TypeBridgeStatus::Ok
        );
        let view = view.assume_init();
        assert_eq!(
            std::str::from_utf8(std::slice::from_raw_parts(view.code.data, view.code.length))
                .unwrap(),
            "plan_context_missing"
        );
        assert_eq!(view.path_count, 1);
        let mut path = std::mem::MaybeUninit::<
            type_bridge_c::TypeBridgeExecutionDiagnosticPathViewV1,
        >::uninit();
        assert_eq!(
            type_bridge_execution_diagnostics_path_get_v1(diagnostics, 0, 0, path.as_mut_ptr()),
            TypeBridgeStatus::Ok
        );
        let path = path.assume_init();
        assert_eq!(
            path.kind,
            type_bridge_c::TypeBridgeExecutionDiagnosticPathKind::Argument
        );
        assert_eq!(
            std::str::from_utf8(std::slice::from_raw_parts(
                path.primary.data,
                path.primary.length
            ))
            .unwrap(),
            "shop_plan_open"
        );
        type_bridge_execution_diagnostics_close(&mut diagnostics);
    }
}

#[test]
fn typed_context_snapshots_limits_and_fences_nested_option_ranges() {
    use type_bridge_c::{TypeBridgePlanOptionsV1, TypeBridgeQueryLimitOverrideV1};
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    let mut limits = [
        TypeBridgeQueryLimitOverrideV1 {
            name: b"canonical_bytes".as_ptr(),
            name_length: b"canonical_bytes".len(),
            value: 512,
        },
        TypeBridgeQueryLimitOverrideV1 {
            name: b"canonical_string_bytes".as_ptr(),
            name_length: b"canonical_string_bytes".len(),
            value: 512,
        },
    ];
    let mut options = TypeBridgePlanOptionsV1 {
        struct_size: size_of::<TypeBridgePlanOptionsV1>() as u32,
        version: 1,
        query_limits: limits.as_ptr(),
        query_limit_count: limits.len(),
        reserved: [0; 4],
    };
    let mut pointer = ptr::null_mut();
    // SAFETY: the complete options graph is live and separate from the output.
    assert_eq!(
        unsafe {
            type_bridge_plan_builder_new_with_package(package.handle, &options, &mut pointer)
        },
        TypeBridgeStatus::Ok
    );
    let p = B(pointer);
    limits[0].value = 16 * 1024 * 1024;
    limits[1].value = 1024 * 1024;
    assert_eq!(limits[0].value, 16 * 1024 * 1024);
    // SAFETY: all identity views and slots remain live for the primitive escape-hatch calls.
    unsafe {
        let model = p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("item"), out));
        p.id(|b, out| type_bridge_plan_builder_exact(b, model, out));
        p.ok(|b| type_bridge_plan_builder_count(b));
    }
    assert_eq!(p.build(&package).unwrap_err().1, "canonical_json_too_large");
    options.reserved[0] = u64::MAX;
    let alias = options.reserved.as_mut_ptr().cast::<*mut Builder>();
    // SAFETY: aliasing output is deliberately rejected before options are changed or parsed.
    assert_eq!(
        unsafe { type_bridge_plan_builder_new_with_package(package.handle, &options, alias) },
        TypeBridgeStatus::InvalidArgument
    );
    assert_eq!(options.reserved[0], u64::MAX);
    let mut name = *b"canonical_bytes";
    let entry = TypeBridgeQueryLimitOverrideV1 {
        name: name.as_ptr(),
        name_length: name.len(),
        value: 512,
    };
    options.query_limits = &entry;
    options.query_limit_count = 1;
    options.reserved = [0; 4];
    let before = name;
    // SAFETY: the writable name buffer overlaps the output slot; no mutation is admitted.
    assert_eq!(
        unsafe {
            type_bridge_plan_builder_new_with_package(
                package.handle,
                &options,
                name.as_mut_ptr().cast(),
            )
        },
        TypeBridgeStatus::InvalidArgument
    );
    assert_eq!(name, before);
}

#[test]
fn model_metadata_is_reused_and_field_getters_allocate_and_record_nothing() {
    let fixture = purchase_package();
    let token = item_model_token(&fixture);
    let package = OpenPackage::new(&fixture);
    let mut pointer = ptr::null_mut();
    // SAFETY: package and outputs are live and disjoint.
    unsafe {
        assert_eq!(
            type_bridge_plan_builder_new_with_package(package.handle, ptr::null(), &mut pointer),
            TypeBridgeStatus::Ok
        );
    }
    let builder = B(pointer);
    let opener = builder.text("shop_plan_open");
    // SAFETY: all handles, descriptors and outputs live for the calls.
    unsafe {
        let model =
            builder.id(|b, out| type_bridge_plan_builder_type_token(b, &token, opener, out));
        // Admit descending ordinals: filling a lower hole must preserve higher cache entries.
        let mut admitted = Vec::new();
        for ordinal in (0..fixture.projection.models().len() as u32).rev() {
            let other = type_bridge_c::TypeBridgeProjectedTokenV1 { ordinal, ..token };
            let id =
                builder.id(|b, out| type_bridge_plan_builder_type_token(b, &other, opener, out));
            admitted.push((other, id));
        }
        for (other, id) in &admitted {
            assert_eq!(
                builder.id(|b, out| type_bridge_plan_builder_type_token(b, other, opener, out)),
                *id
            );
        }
        let owner = builder.id(|b, out| type_bridge_plan_builder_exact(b, model, out));
        let field = type_bridge_plan_builder_model_field(builder.0, token.ordinal, 0);
        assert_ne!(field, u32::MAX);
        builder.ok(|b| type_bridge_plan_builder_count(b));
        let before = builder.build(&package).unwrap();
        ALLOCATIONS.with(|count| count.set(Some(0)));
        for _ in 0..10_000 {
            let mut repeated = u32::MAX;
            assert_eq!(
                type_bridge_plan_builder_type_token(builder.0, &token, opener, &mut repeated),
                TypeBridgeStatus::Ok
            );
            assert_eq!(repeated, model);
            assert_eq!(
                type_bridge_plan_builder_model_field(builder.0, token.ordinal, 0),
                field
            );
            std::hint::black_box(type_bridge_plan_integer_64_field(builder.0, owner, field));
        }
        let allocations = ALLOCATIONS.with(|count| count.replace(None).unwrap());
        assert_eq!(
            allocations, 0,
            "cache hits and unused getters allocate nothing"
        );
        assert_eq!(
            builder.build(&package).unwrap(),
            before,
            "unused getters record nothing"
        );
    }
}

#[test]
fn bound_raw_build_accepts_matching_fingerprints_and_refuses_foreign_packages_without_poisoning() {
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    let equivalent = OpenPackage::new(&fixture);
    assert_ne!(package.handle, equivalent.handle);
    let foreign_source = purchase_package::keyed_source()
        .replace("attributes:\n", "attributes:\n  extra: {value: string}\n");
    let foreign_fixture = purchase_package::package_from_source(&foreign_source, PREFIX);
    let foreign = OpenPackage::new(&foreign_fixture);
    let token = item_model_token(&fixture);
    let mut pointer = ptr::null_mut();
    // SAFETY: live package and disjoint owner output; all later inputs/outputs are similarly borrowed for the call.
    unsafe {
        assert_eq!(
            type_bridge_plan_builder_new_with_package(package.handle, ptr::null(), &mut pointer),
            TypeBridgeStatus::Ok
        );
    }
    let builder = B(pointer);
    // SAFETY: the recording, token and scalar outputs remain live and disjoint.
    unsafe {
        let model = builder.id(|b, out| {
            type_bridge_plan_builder_type_token(b, &token, builder.text("shop_plan_open"), out)
        });
        builder.id(|b, out| type_bridge_plan_builder_exact(b, model, out));
        builder.ok(|b| type_bridge_plan_builder_count(b));
    }
    let expected = builder.build(&package).unwrap();
    assert_eq!(builder.build(&equivalent).unwrap(), expected);
    assert_eq!(
        builder.build(&foreign).unwrap_err().1,
        "generated_token_package_mismatch"
    );
    assert_eq!(builder.build(&package).unwrap(), expected);
    let mut captured = TypeBridgeByteView {
        data: ptr::null(),
        length: 0,
    };
    // SAFETY: the authority accessor borrows live immutable package bytes.
    unsafe {
        assert_eq!(
            type_bridge_schema_package_authority_json(package.handle, &mut captured),
            TypeBridgeStatus::Ok
        );
    }
    assert!(captured.length >= size_of::<*mut Plan>());
    // SAFETY: the complete view is borrowed from the live original package.
    let before =
        unsafe { std::slice::from_raw_parts(captured.data, size_of::<*mut Plan>()) }.to_vec();
    let mut diagnostics = ptr::null_mut();
    // SAFETY: an output alias into the captured original package must be refused before writing,
    // even when the explicit argument is a separate same-fingerprint package handle.
    unsafe {
        assert_eq!(
            type_bridge_plan_builder_build(
                builder.0,
                equivalent.handle,
                captured.data.cast_mut().cast(),
                &mut diagnostics
            ),
            TypeBridgeStatus::InvalidArgument
        );
        assert!(diagnostics.is_null());
        assert_eq!(
            std::slice::from_raw_parts(captured.data, before.len()),
            before
        );
    }
    assert_eq!(builder.build(&equivalent).unwrap(), expected);
    let raw = B::new();
    // SAFETY: the raw recording is unbound and preserves explicit-package validation.
    unsafe {
        let model =
            raw.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, raw.text("item"), out));
        raw.id(|b, out| type_bridge_plan_builder_exact(b, model, out));
        raw.ok(|b| type_bridge_plan_builder_count(b));
    }
    assert!(raw.build(&foreign).is_ok());
}

/// The public selection inspector is usable from strict C and C++, with owned
/// inspection handles remaining valid after the generated recording is freed.
#[cfg(unix)]
#[test]
fn typed_selection_inspection_runs_in_strict_c17_and_cpp17() {
    let Some(library) = native_library() else {
        return;
    };
    let fixture = purchase_package();
    let stage = TempDirectory::new("selection_inspection");
    for (path, bytes) in fixture.package.files() {
        let target = stage.path().join(path);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(target, bytes).unwrap();
    }
    let source = stage.path().join("inspect.c");
    fs::write(&source, format!(r#"
#include <stdlib.h>
#include <string.h>
#include <typebridge/type_bridge.h>
#include <{PREFIX}/models.h>
int main(void) {{
  type_bridge_plan_builder_t *recording = NULL;
  type_bridge_plan_t *first = NULL, *second = NULL;
  type_bridge_execution_diagnostics_t *diagnostics = NULL;
  type_bridge_canonical_bytes_t *explanation = NULL;
  type_bridge_count_plan_t selected;
  type_bridge_byte_view_t label = {{ (const uint8_t *)"item", 4u }};
  type_bridge_byte_view_t text = {{ NULL, 0u }};
  uint32_t model = 0u, binding = 0u;
  size_t first_size = 0u, second_size = 0u;
  uint8_t *first_bytes, *second_bytes;
  if ({PREFIX}_plan_open(NULL, &recording, &diagnostics) != TYPE_BRIDGE_STATUS_OK) return 1;
  if (type_bridge_plan_builder_type(recording, TYPE_BRIDGE_PLAN_THING_ENTITY, label, &model) != TYPE_BRIDGE_STATUS_OK) return 2;
  if (type_bridge_plan_builder_exact(recording, model, &binding) != TYPE_BRIDGE_STATUS_OK) return 3;
  if (type_bridge_plan_count(recording, &selected) != TYPE_BRIDGE_STATUS_OK) return 4;
  if (type_bridge_plan_builder_selection_plan(recording, selected.selection, &first, &diagnostics) != TYPE_BRIDGE_STATUS_OK) return 5;
  if (type_bridge_plan_builder_require_open(recording) != TYPE_BRIDGE_STATUS_INVALID_ARGUMENT) return 6;
  if (type_bridge_plan_builder_selection_plan(recording, selected.selection, &second, &diagnostics) != TYPE_BRIDGE_STATUS_OK) return 7;
  type_bridge_plan_builder_free(&recording);
  (void)type_bridge_plan_canonical_bytes(first, NULL, 0u, &first_size);
  (void)type_bridge_plan_canonical_bytes(second, NULL, 0u, &second_size);
  if (first_size == 0u || first_size != second_size) return 8;
  first_bytes = (uint8_t *)malloc(first_size);
  second_bytes = (uint8_t *)malloc(second_size);
  if (first_bytes == NULL || second_bytes == NULL) return 9;
  if (type_bridge_plan_canonical_bytes(first, first_bytes, first_size, &first_size) != TYPE_BRIDGE_STATUS_OK) return 10;
  if (type_bridge_plan_canonical_bytes(second, second_bytes, second_size, &second_size) != TYPE_BRIDGE_STATUS_OK) return 11;
  if (memcmp(first_bytes, second_bytes, first_size) != 0) return 12;
  if (type_bridge_plan_explain(first, &explanation, &diagnostics) != TYPE_BRIDGE_STATUS_OK) return 13;
  if (type_bridge_canonical_bytes_view(explanation, &text) != TYPE_BRIDGE_STATUS_OK || text.length == 0u) return 14;
  free(first_bytes);
  free(second_bytes);
  type_bridge_canonical_bytes_close(&explanation);
  type_bridge_plan_free(&first);
  type_bridge_plan_free(&second);
  return 0;
}}
"#)).unwrap();
    let include = Path::new(env!("CARGO_MANIFEST_DIR")).join("include");
    let directory = library.parent().unwrap();
    for (compiler, standard, language) in [
        ("gcc", "c17", "c"),
        ("clang", "c17", "c"),
        ("g++", "c++17", "c++"),
        ("clang++", "c++17", "c++"),
    ] {
        if cfg!(target_os = "macos") && compiler.starts_with('g') {
            continue;
        }
        let executable = stage.path().join(format!("inspect-{compiler}"));
        let models = stage.path().join(format!("models-{compiler}.o"));
        let c_compiler = if compiler.starts_with("clang") {
            "clang"
        } else {
            "gcc"
        };
        let output = Command::new(c_compiler)
            .arg("-DTYPE_BRIDGE_C_LEGACY_V2")
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-pedantic-errors",
                "-c",
            ])
            .arg("-I")
            .arg(&include)
            .arg("-I")
            .arg(stage.path().join("include"))
            .arg(stage.path().join("src/models.c"))
            .arg("-o")
            .arg(&models)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{c_compiler}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = Command::new(compiler)
            .arg("-DTYPE_BRIDGE_C_LEGACY_V2")
            .arg(format!("-std={standard}"))
            .args([
                "-Wall",
                "-Wextra",
                "-Werror",
                "-pedantic-errors",
                "-x",
                language,
            ])
            .arg("-I")
            .arg(&include)
            .arg("-I")
            .arg(stage.path().join("include"))
            .arg(&source)
            .args(["-x", "none"])
            .arg(&models)
            .arg("-L")
            .arg(directory)
            .arg("-ltype_bridge_c")
            .arg(format!("-Wl,-rpath,{}", directory.display()))
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{compiler}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = Command::new(executable).output().unwrap();
        assert!(
            output.status.success(),
            "{compiler}: {:?} {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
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

/// A step plan captured under `package`.
fn step_plan(package: &OpenPackage) -> B {
    let mut pointer = ptr::null_mut();
    // SAFETY: a live package and a writable owner output.
    unsafe {
        assert_eq!(
            type_bridge_plan_builder_new_with_package(package.handle, ptr::null(), &mut pointer),
            TypeBridgeStatus::Ok
        );
    }
    B(pointer)
}

/// The design's purchase as native steps on the plan object, with typed
/// values: the item in stock, a buyer who can pay, take one, charge the
/// price, record the purchase.
fn step_purchase(p: &B, order: &str) -> [TypeBridgePlanStep; 3] {
    // SAFETY (every call below): a live builder, valid views and arrays,
    // and one writable output slot per id.
    unsafe {
        let ty = |kind, label: &str| {
            p.id(|b, out| type_bridge_plan_builder_type(b, kind, p.text(label), out))
        };
        let item_type = ty(ENTITY, "item");
        let account_type = ty(ENTITY, "account");
        let purchase_type = ty(RELATION, "purchase");
        let owns = |owner, attribute: &str| {
            p.id(|b, out| type_bridge_plan_builder_owns(b, owner, p.text(attribute), out))
        };
        let item_key = owns(item_type, "item-id");
        let account_key = owns(account_type, "account-id");
        let stock = owns(item_type, "stock");
        let price = owns(item_type, "price");
        let balance = owns(account_type, "balance");
        let order_id = owns(purchase_type, "order-id");
        let role = |label: &str| {
            p.id(|b, out| type_bridge_plan_builder_role(b, purchase_type, p.text(label), out))
        };
        let (buyer_role, item_role) = (role("buyer"), role("item"));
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
        let ty = |kind, label: &str| {
            p.id(|b, out| type_bridge_plan_builder_type(b, kind, p.text(label), out))
        };
        let (item_type, purchase_type) = (ty(ENTITY, "item"), ty(RELATION, "purchase"));
        let stock =
            p.id(|b, out| type_bridge_plan_builder_owns(b, item_type, p.text("stock"), out));
        let price =
            p.id(|b, out| type_bridge_plan_builder_owns(b, item_type, p.text("price"), out));
        let item_role =
            p.id(|b, out| type_bridge_plan_builder_role(b, purchase_type, p.text("item"), out));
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
            let ty = p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("item"), out));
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

#[test]
fn c_step_purchase_explains_the_recorded_purchase_offline() {
    let fixture = purchase_package();
    let package = OpenPackage::new(&fixture);
    let p = step_plan(&package);
    let steps = step_purchase(&p, "O1");
    // The C statement explains exactly the text of the independently recorded purchase.
    let recorded = fixture.step_recording("O1", "I1", "A1");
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
        let ty = p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("item"), out));
        let owns =
            |label: &str| p.id(|b, out| type_bridge_plan_builder_owns(b, ty, p.text(label), out));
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
                2,
                out,
            )
        });
        let item = p.id(|b, out| type_bridge_plan_step_thing(b, STEP_EXACT, ty, out));
        let unset =
            p.step(|b, out| type_bridge_plan_step_set(b, item, &fields[1], &NO_VALUE, 1, out));
        let inserted = explain_steps(&p, &[insert], STEP_ROWS);
        let cleared = explain_steps(&p, &[unset], STEP_ROWS);
        let fetch = r#"match $item isa! $PlanFetchType; fetch { "_iid": iid($item), "_type": label($PlanFetchType), "attributes": {  $item.*}};"#;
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

#[test]
fn c_step_get_requires_a_declared_key() {
    let package = OpenPackage::new(&purchase_package());
    let p = step_plan(&package);
    // SAFETY: the plan is live and each call has distinct writable outputs.
    unsafe {
        let item = p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("item"), out));
        let stock = p.id(|b, out| type_bridge_plan_builder_owns(b, item, p.text("stock"), out));
        let one = p.id(|b, out| {
            type_bridge_plan_integer_64_step_value(b, type_bridge_plan_integer_64_literal(1), out)
        });
        let thing = p.id(|b, out| type_bridge_plan_step_thing_key(b, item, stock, one, out));
        let rows = p.step(|b, out| type_bridge_plan_step_of(b, thing, out));
        let (mut bytes, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
        assert_ne!(
            type_bridge_plan_step_explain(p.0, &rows, 1, STEP_COUNT, &mut bytes, &mut diagnostics),
            TypeBridgeStatus::Ok
        );
        assert!(bytes.is_null());
        assert_eq!(take_code(diagnostics), "query_plan_step_get_non_key");
    }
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
const SHOP_SOURCE: &str = include_str!(
    "../../../../tests/contracts/sdk_conformance/writes/shop/schema/fragments/shop.yaml"
);

/// A fresh `shop` database holding item I1 (stock 2, price 40) and account
/// A1 (balance 100) and A2 (no orders).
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
    ] {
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
#[ignore = "waiting for the typed pipeline to sort multi-valued fields as TypeDB does"]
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
/// offset beside the zone, and the put's value constructor takes each one.
/// A time that names one instant keeps the plain `<local>[<zone>]` text.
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
        let p = B::new();
        // SAFETY (every call below): a live builder, valid views, one slot.
        unsafe {
            p.id(|b, out| type_bridge_plan_builder_value_datetime_tz(b, p.text(&text), out));
            let item_type =
                p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("item"), out));
            let item = p.id(|b, out| type_bridge_plan_builder_exact(b, item_type, out));
            p.ok(|b| type_bridge_plan_builder_returning(b, [item].as_ptr(), 1));
        }
        assert!(p.build(&package).is_ok(), "{text} is a value the put takes");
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
/// field, and the new Coke prints as the feed again. A feed that writes the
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
        let admin = if case.is_some() {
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
        assert_eq!(purchases, Some(2), "{target}");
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
        let account_type =
            p.id(|b, out| type_bridge_plan_builder_type(b, ENTITY, p.text("account"), out));
        let purchase_type =
            p.id(|b, out| type_bridge_plan_builder_type(b, RELATION, p.text("purchase"), out));
        let account_key = p
            .id(|b, out| type_bridge_plan_builder_owns(b, account_type, p.text("account-id"), out));
        let buyer =
            p.id(|b, out| type_bridge_plan_builder_role(b, purchase_type, p.text("buyer"), out));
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
