//! A thing as TypeDB's `fetch { $x.* }` prints it, loaded through the core
//! loader. The record holds the loaded values in the C spellings model views
//! use, so a generated values struct can borrow its strings and vectors.

use std::collections::BTreeMap;
use std::ffi::c_char;
use std::mem::size_of;
use std::ptr;
use std::sync::Arc;

use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::TypeId;
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_orm::ProjectedCreate;

use crate::abi::{
    SchemaPackageState, TypeBridgeByteView, TypeBridgeFloatView, TypeBridgeSchemaPackage,
    TypeBridgeStatus, guarded,
};
use crate::allocation::{AllocationSite, allocation_exhausted, try_box};
use crate::execution_diagnostic::{
    TypeBridgeExecutionDiagnostics, initialize_execution_outputs, return_execution_error,
};
use crate::generated_preflight::{
    DirectOutputPreflight, GENERATED_INPUT_PROJECTED_TOKEN, GENERATED_INPUT_SCHEMA_PACKAGE,
    direct_output_preflight,
};
use crate::plan_results::{Scalar, scalar_fields};
use crate::projected_token::{
    TypeBridgeProjectedTokenV1, resolve_field_token, resolve_model_token,
};
use crate::staged::invalid;

/// Opaque loaded record: one model's field values, owned until
/// `type_bridge_record_json_close`.
pub struct TypeBridgeRecordJson {
    package: Arc<SchemaPackageState>,
    type_id: TypeId,
    fields: BTreeMap<OwnsFactId, Vec<Scalar>>,
}

impl TypeBridgeRecordJson {
    /// Fence every byte this record owns against the caller's outputs.
    fn fence(&self, outputs: &DirectOutputPreflight) -> Result<(), TypeBridgeStatus> {
        outputs.check_bytes((self as *const Self).cast(), size_of::<Self>())?;
        outputs.check_package_borrowed_ranges(&self.package)?;
        for value in self.fields.values().flatten() {
            value.fence(outputs)?;
        }
        Ok(())
    }
}

/// Load `json` for `model` through the core loader. Refusals carry the
/// core's codes, so a document that breaks a schema rule fails here, before
/// anything is sent.
///
/// # Safety
/// `package` and `model` are null or live; `json` names `length` readable
/// bytes; both output slots are writable and disjoint from every input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_record_json_load_v1(
    package: *const TypeBridgeSchemaPackage,
    model: *const TypeBridgeProjectedTokenV1,
    json: TypeBridgeByteView,
    out_record: *mut *mut TypeBridgeRecordJson,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let preflight = match direct_output_preflight(&[
        (out_record.cast(), size_of::<*mut TypeBridgeRecordJson>()),
        (
            out_diagnostics.cast(),
            size_of::<*mut TypeBridgeExecutionDiagnostics>(),
        ),
    ]) {
        Ok(value) => value,
        Err(status) => return status,
    };
    for (kind, pointer) in [
        (GENERATED_INPUT_SCHEMA_PACKAGE, package.cast()),
        (GENERATED_INPUT_PROJECTED_TOKEN, model.cast()),
    ] {
        if let Err(status) = preflight.check_object_kind(kind, pointer) {
            return status;
        }
    }
    if json.data.is_null() && json.length != 0 {
        return TypeBridgeStatus::InvalidArgument;
    }
    if let Err(status) = preflight.check_bytes(json.data.cast(), json.length) {
        return status;
    }
    if !package.is_null() {
        // SAFETY: the complete package object was proven disjoint above.
        let package = unsafe { &*package };
        if let Err(status) = preflight.check_package_borrowed_ranges(package.state()) {
            return status;
        }
    }
    // SAFETY: both required output slots are non-null and pairwise disjoint.
    if let Err(status) = unsafe { initialize_execution_outputs(out_record, out_diagnostics) } {
        return status;
    }
    guarded(|| {
        if package.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: preflight proved the complete immutable package object readable.
        let package = unsafe { &*package }.state();
        let bytes = if json.length == 0 {
            &[][..]
        } else {
            // SAFETY: the caller promises `length` readable bytes at `data`.
            unsafe { std::slice::from_raw_parts(json.data, json.length) }
        };
        // SAFETY: generated token storage remains readable for this call.
        let loaded = unsafe { resolve_model_token(package, model) }.and_then(|type_id| {
            let text = std::str::from_utf8(bytes).map_err(|_| {
                invalid(
                    ErrorCode::RECORD_JSON_MALFORMED,
                    "A record JSON document is not UTF-8",
                )
            })?;
            let create =
                ProjectedCreate::try_from_json(&package.installed_projection, type_id, text)?;
            Ok(TypeBridgeRecordJson {
                package: Arc::clone(package),
                type_id: create.type_id().clone(),
                fields: scalar_fields(create.fields())?,
            })
        });
        let record = match loaded {
            Ok(record) => record,
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        match try_box(AllocationSite::RecordJsonHandle, record) {
            Ok(record) => {
                // SAFETY: output initialization proved the slot writable and disjoint.
                unsafe { out_record.write_unaligned(Box::into_raw(record)) };
                TypeBridgeStatus::Ok
            }
            Err(_) => return_execution_error(allocation_exhausted(), out_diagnostics),
        }
    })
}

/// Read the one value of `field` from `record` with `value`, which refuses a
/// value of another kind. `*out_present` is false where the document left the
/// field out.
///
/// # Safety
/// `record` and `field` are null or live; every output slot is writable,
/// may be unaligned, and is disjoint from the inputs and the others.
unsafe fn read_field<T: Copy>(
    record: *const TypeBridgeRecordJson,
    field: *const TypeBridgeProjectedTokenV1,
    out_present: *mut bool,
    out_value: *mut T,
    empty: T,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    value: impl FnOnce(&Scalar) -> Option<T>,
) -> TypeBridgeStatus {
    guarded(|| {
        let outputs = match direct_output_preflight(&[
            (out_present.cast(), size_of::<bool>()),
            (out_value.cast(), size_of::<T>()),
            (
                out_diagnostics.cast(),
                size_of::<*mut TypeBridgeExecutionDiagnostics>(),
            ),
        ]) {
            Ok(outputs) => outputs,
            Err(status) => return status,
        };
        if let Err(status) =
            outputs.check_object_kind(GENERATED_INPUT_PROJECTED_TOKEN, field.cast())
        {
            return status;
        }
        if !record.is_null() {
            if let Err(status) =
                outputs.check_bytes(record.cast(), size_of::<TypeBridgeRecordJson>())
            {
                return status;
            }
            // SAFETY: the live record's complete outer object was fenced above.
            if let Err(status) = unsafe { &*record }.fence(&outputs) {
                return status;
            }
        }
        // SAFETY: every nonnull output is writable and disjoint from the inputs.
        unsafe {
            if !out_present.is_null() {
                out_present.write_unaligned(false);
            }
            if !out_value.is_null() {
                out_value.write_unaligned(empty);
            }
            if !out_diagnostics.is_null() {
                out_diagnostics.write_unaligned(ptr::null_mut());
            }
        }
        if record.is_null() || out_present.is_null() || out_value.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        if out_diagnostics.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: a complete live record is borrowed throughout the read.
        let record = unsafe { &*record };
        // SAFETY: generated token storage is readable for this call.
        let field = match unsafe { resolve_field_token(&record.package, field) } {
            Ok((owner, field)) if owner == record.type_id => field,
            Ok(_) => {
                return return_execution_error(
                    invalid(
                        ErrorCode::C_PROJECTED_FIELD_OWNER_MISMATCH,
                        "The projected field token belongs to a different model",
                    ),
                    out_diagnostics,
                );
            }
            Err(diagnostic) => return return_execution_error(diagnostic, out_diagnostics),
        };
        let kind = || {
            invalid(
                ErrorCode::PLAN_CELL_KIND_MISMATCH,
                "The field does not hold one value of the requested kind",
            )
        };
        match record.fields.get(&field).map(Vec::as_slice) {
            None | Some([]) => TypeBridgeStatus::Ok,
            Some([one]) => match value(one) {
                Some(value) => {
                    // SAFETY: both outputs were fenced and initialized above.
                    unsafe {
                        out_present.write_unaligned(true);
                        out_value.write_unaligned(value);
                    }
                    TypeBridgeStatus::Ok
                }
                None => return_execution_error(kind(), out_diagnostics),
            },
            Some(_) => return_execution_error(kind(), out_diagnostics),
        }
    })
}

macro_rules! reader {
    ($function:ident, $ty:ty, $empty:expr, $value:expr, $doc:literal) => {
        #[doc = $doc]
        ///
        /// # Safety
        /// `record` and `field` are null or live; every output slot is
        /// writable, may be unaligned, and is disjoint from the inputs and
        /// the others.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $function(
            record: *const TypeBridgeRecordJson,
            field: *const TypeBridgeProjectedTokenV1,
            out_present: *mut bool,
            out_value: *mut $ty,
            out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
        ) -> TypeBridgeStatus {
            // SAFETY: forwarded record/token/output contract.
            unsafe {
                read_field(
                    record,
                    field,
                    out_present,
                    out_value,
                    $empty,
                    out_diagnostics,
                    $value,
                )
            }
        }
    };
}
reader!(
    type_bridge_record_json_integer_64,
    i64,
    0,
    |value: &Scalar| match value {
        Scalar::Long(value) => Some(*value),
        _ => None,
    },
    "Read an integer field of a loaded record."
);
reader!(
    type_bridge_record_json_double_64,
    f64,
    0.0,
    |value: &Scalar| match value {
        Scalar::Double(value) => Some(*value),
        _ => None,
    },
    "Read a double field of a loaded record."
);
reader!(
    type_bridge_record_json_bool,
    bool,
    false,
    |value: &Scalar| match value {
        Scalar::Boolean(value) => Some(*value),
        _ => None,
    },
    "Read a boolean field of a loaded record."
);
reader!(
    type_bridge_record_json_vector,
    TypeBridgeFloatView,
    TypeBridgeFloatView::EMPTY,
    |value: &Scalar| match value {
        Scalar::Vector(elements) => Some(TypeBridgeFloatView {
            data: elements.as_ptr(),
            length: elements.len(),
        }),
        _ => None,
    },
    "Borrow a loaded vector's floats until the record closes."
);
reader!(
    type_bridge_record_json_text,
    *const c_char,
    ptr::null(),
    |value: &Scalar| match value {
        Scalar::Text(value) => Some(value.as_ptr()),
        _ => None,
    },
    "Borrow the NUL-terminated text of a string, date, datetime, datetime-tz, \
     decimal or duration field of a loaded record, valid until the record closes."
);

/// Close a loaded record and clear its slot, invalidating every string
/// and vector borrowed from it.
///
/// # Safety
/// The slot is null, or writable and holding null or a record from
/// `type_bridge_record_json_load_v1`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_record_json_close(
    record: *mut *mut TypeBridgeRecordJson,
) -> TypeBridgeStatus {
    // SAFETY: forwarded owner-slot contract.
    unsafe { crate::abi::close_box(record) }
}
