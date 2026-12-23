//! The C step surface: typed step values on the plan object build,
//! explain offline and refuse misuse in call order, and the compiled C17
//! step programs fire directly and over a proxy against a live TypeDB.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use type_bridge_c::{
    TypeBridgeByteView, TypeBridgeExecutionDiagnosticViewV1, TypeBridgeSchemaPackageDescriptorV1,
    TypeBridgeStatus,
};
use type_bridge_contract::id::{TypeId, TypeKind};
use type_bridge_contract::projection::{ProjectedTokenIdentity, RuntimeProjection};

#[path = "support/purchase_package.rs"]
mod purchase_package;
use purchase_package::{PREFIX, PurchasePackage, purchase_package};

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
    fn type_bridge_record_json_integer_64_sequence(
        record: *const Record,
        field: *const type_bridge_c::TypeBridgeProjectedTokenV1,
        out_count: *mut usize,
        out_values: *mut *const i64,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_record_json_double_64_sequence(
        record: *const Record,
        field: *const type_bridge_c::TypeBridgeProjectedTokenV1,
        out_count: *mut usize,
        out_values: *mut *const f64,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_record_json_bool_sequence(
        record: *const Record,
        field: *const type_bridge_c::TypeBridgeProjectedTokenV1,
        out_count: *mut usize,
        out_values: *mut *const bool,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_record_json_text_sequence(
        record: *const Record,
        field: *const type_bridge_c::TypeBridgeProjectedTokenV1,
        out_count: *mut usize,
        out_values: *mut *const *const std::ffi::c_char,
        out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    ) -> TypeBridgeStatus;
    fn type_bridge_record_json_vector_sequence(
        record: *const Record,
        field: *const type_bridge_c::TypeBridgeProjectedTokenV1,
        out_count: *mut usize,
        out_values: *mut *const type_bridge_c::TypeBridgeFloatView,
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

const JSON_SHOP: &str = include_str!("../../node/tests/fixtures/json-shop/schema.yaml");
const JSON_SHOP_SCHEMA: &str = include_str!("../../node/tests/fixtures/json-shop/provider.tql");

/// A loaded Coke answers only the reader of each field's own kind and only
/// tokens of its own package. Reading its name as an integer is refused with
/// `plan_cell_kind_mismatch` and leaves nothing behind; a name token of
/// another package is refused with `generated_token_package_mismatch`; a
/// missing record or output slot is an invalid argument.
#[test]
fn a_loaded_record_answers_only_its_own_readers_and_tokens() {
    let fixture = purchase_package::package_from_source(JSON_SHOP, "shop");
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

#[test]
fn json_sequence_readers_lend_typed_arrays_and_protect_their_contents() {
    use std::ffi::CStr;
    let source = r#"
format: typebridge.schema/v2
attributes:
  name: { value: string }
  quantity: { value: integer }
  enabled: { value: boolean }
  weight: { value: double }
  price: { value: decimal }
  best-before: { value: date }
  embedding: { value: { type: 'vector(4, "float32")', index: hnsw:cosine } }
  tag: { value: string }
entities:
  item:
    owns:
      name: { key: true }
      quantity: { card: { min: 0, max: 2 } }
      enabled: { card: { min: 0, max: 2 } }
      weight: { card: { min: 0, max: 2 } }
      price: { card: { min: 0, max: 2 } }
      best-before: { card: { min: 0, max: 2 } }
      embedding: { card: { min: 0, max: 2 } }
      tag: { card: { min: 0, max: 2 } }
"#;
    let fixture = purchase_package::package_from_source(source, "shop");
    let package = OpenPackage::new(&fixture);
    let item = item_model_token(&fixture);
    let tag = item_field_token(&fixture, "tag");
    let feed = br#"{"name":"Coke","quantity":[2,7],"enabled":[true,false],
        "weight":[1.5],"price":["1.25dec"],"best-before":["2026-12-09"],
        "tag":["a cold drink","a fizzy drink"],"embedding":[[0.5,0.25,0,0],[1,0,0,0]]}"#;
    let (mut record, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
    macro_rules! read {
        ($reader:ident, $attribute:literal) => {{
            let field = item_field_token(&fixture, $attribute);
            let (mut count, mut data) = (0, ptr::null());
            assert_eq!(
                $reader(record, &field, &mut count, &mut data, &mut diagnostics),
                TypeBridgeStatus::Ok
            );
            assert!(!data.is_null() && count != 0 && diagnostics.is_null());
            std::slice::from_raw_parts(data, count)
        }};
    }
    // SAFETY: live immutable handles and tokens, writable outputs, and slices
    // borrowed until close. Overlapping slots must be refused before any store.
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
        let quantities = read!(type_bridge_record_json_integer_64_sequence, "quantity");
        assert_eq!(quantities, [2, 7]);
        assert_eq!(
            read!(type_bridge_record_json_double_64_sequence, "weight"),
            [1.5]
        );
        assert_eq!(
            read!(type_bridge_record_json_bool_sequence, "enabled"),
            [true, false]
        );
        for (member, expected) in [
            (
                read!(type_bridge_record_json_text_sequence, "price"),
                "1.25",
            ),
            (
                read!(type_bridge_record_json_text_sequence, "best-before"),
                "2026-12-09",
            ),
        ] {
            assert_eq!(member.len(), 1);
            assert_eq!(CStr::from_ptr(member[0]).to_bytes(), expected.as_bytes());
        }
        let tags = read!(type_bridge_record_json_text_sequence, "tag");
        assert_eq!(tags.len(), 2);
        let vectors = read!(type_bridge_record_json_vector_sequence, "embedding");
        assert_eq!(vectors.len(), 2);
        let mut text = ptr::null();
        for location in [
            tags.as_ptr().cast_mut().cast::<usize>(),
            tags[0].cast_mut().cast(),
            quantities.as_ptr().cast_mut().cast(),
            vectors.as_ptr().cast_mut().cast(),
            vectors[1].data.cast_mut().cast(),
        ] {
            let result = type_bridge_record_json_text_sequence(
                record,
                &tag,
                location,
                &mut text,
                &mut diagnostics,
            );
            assert_eq!(result, TypeBridgeStatus::InvalidArgument);
            assert!(diagnostics.is_null());
        }
        assert_eq!(CStr::from_ptr(tags[0]).to_bytes(), b"a cold drink");
        assert_eq!(CStr::from_ptr(tags[1]).to_bytes(), b"a fizzy drink");
        assert_eq!(quantities, [2, 7]);
        let floats = |i: usize| std::slice::from_raw_parts(vectors[i].data, vectors[i].length);
        assert_eq!(floats(0), [0.5, 0.25, 0.0, 0.0]);
        assert_eq!(floats(1), [1.0, 0.0, 0.0, 0.0]);

        let mut count = 7;
        assert_ne!(
            type_bridge_record_json_text_sequence(
                record,
                &item_field_token(&fixture, "quantity"),
                &mut count,
                &mut text,
                &mut diagnostics
            ),
            TypeBridgeStatus::Ok
        );
        assert_eq!(take_code(diagnostics), "plan_cell_kind_mismatch");
        assert_eq!(count, 0);
        assert!(text.is_null());
        assert_eq!(
            type_bridge_record_json_close(&mut record),
            TypeBridgeStatus::Ok
        );
        assert!(record.is_null());
    }
}

/// Open a generated plan with the same layout digest on every host.
fn open_plan(
    package: &OpenPackage,
) -> (
    TypeBridgeStatus,
    *mut Builder,
    *mut TypeBridgeExecutionDiagnostics,
) {
    let digest =
        type_bridge_contract::projection::c_view::CViewLayouts::for_projection(&package.projection)
            .unwrap()
            .digest();
    let (mut pointer, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: a live package, a readable digest and two writable outputs.
    let status = unsafe {
        type_bridge_plan_builder_new_with_layout(
            package.handle,
            ptr::null(),
            view(&digest),
            &mut pointer,
            &mut diagnostics,
        )
    };
    (status, pointer, diagnostics)
}

#[cfg(all(
    target_os = "linux",
    target_arch = "x86_64",
    target_pointer_width = "64",
    target_endian = "little"
))]
#[path = "step_abi/native.rs"]
mod native;

#[cfg(not(all(
    target_os = "linux",
    target_arch = "x86_64",
    target_pointer_width = "64",
    target_endian = "little"
)))]
#[test]
fn step_plan_refuses_an_unsupported_view_abi() {
    let package = OpenPackage::new(&purchase_package());
    let (status, builder, diagnostics) = open_plan(&package);
    assert_eq!(status, TypeBridgeStatus::Unsupported);
    assert!(builder.is_null());
    assert!(!diagnostics.is_null());
    assert_eq!(
        take_code(diagnostics),
        type_bridge_contract::error_code::ErrorCode::C_PLAN_VIEW_ABI_UNSUPPORTED.as_str()
    );
}
