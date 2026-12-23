//! A step builder owns registered model identities, values, conditions and steps.
//! Generated tokens identify types, fields and roles by dense local IDs.
//! The first construction error is retained for the next statement.

pub(crate) mod context;
pub(crate) mod idioms;
pub(crate) mod steps;

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::str::FromStr;
use std::sync::Arc;
use type_bridge_contract::error_code::ErrorCode;

use type_bridge_contract::id::{RoleId, TypeId};
use type_bridge_contract::limits::MAX_CANONICAL_STRING_BYTES;
use type_bridge_contract::migration_assertion::ValueComparator;
use type_bridge_contract::query_plan::{ArithOp, PlanBuilder};
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic;
use type_bridge_contract::temporal::{CanonicalDate, CanonicalDateTime, CanonicalDuration};
use type_bridge_contract::value::{CanonicalDouble, CanonicalString, CanonicalValue, DecimalValue};

use crate::abi::{TypeBridgeByteView, TypeBridgeSchemaPackage, TypeBridgeStatus, guarded};
use crate::execution_diagnostic::{TypeBridgeExecutionDiagnostics, return_execution_error};
use crate::generated_preflight::{
    DirectOutputPreflight, GENERATED_INPUT_SCHEMA_PACKAGE, direct_output_preflight,
};
use crate::staged::{contract_error, invalid, prepare_handle_outputs};

/// Opaque `query-plan/v3` program under construction. Not thread-safe.
pub struct TypeBridgePlanBuilder {
    core: PlanBuilder,
    package: Option<Arc<crate::abi::SchemaPackageState>>,
    /// The query limits the plan was opened with.
    limits: crate::query::NamedQueryLimits,
    view_layouts: Option<Arc<type_bridge_contract::projection::c_view::CViewLayouts>>,
    models: Vec<Option<context::ModelRegistration>>,
    types: Vec<Option<TypeId>>,
    fields: Vec<Option<OwnsFactId>>,
    roles: Vec<Option<RoleId>>,
    error: Option<SdkExecutionDiagnostic>,
    steps: steps::StepValues,
}
fn constant_invalid() -> SdkExecutionDiagnostic {
    invalid(
        ErrorCode::C_PLAN_BUILDER_CONSTANT_INVALID,
        "a kind, comparator, operator or function constant is unknown",
    )
}

fn id_unknown() -> SdkExecutionDiagnostic {
    invalid(
        ErrorCode::C_PLAN_BUILDER_ID_UNKNOWN,
        "an id does not name an identity, value or expression of this builder",
    )
}

fn operand_invalid() -> SdkExecutionDiagnostic {
    invalid(
        ErrorCode::C_PLAN_BUILDER_OPERAND_INVALID,
        "a plain binding, input or value operand is required here",
    )
}

/// A literal outside its domain (a non-finite double, a Boolean other than
/// zero or one): one refusal wherever it is written, as construction and
/// the other SDKs refuse it. A field-bound statement names the field.
pub(crate) fn wrong_scalar_domain() -> SdkExecutionDiagnostic {
    invalid(
        ErrorCode::WRONG_SCALAR_DOMAIN,
        "A value does not have the field's scalar domain",
    )
}

fn value_invalid() -> SdkExecutionDiagnostic {
    invalid(
        ErrorCode::C_PLAN_BUILDER_VALUE_INVALID,
        "a value argument is not in its canonical form",
    )
}

/// Copy a view as UTF-8 text.
///
/// # Safety
/// The view passed the pointer contract: non-null data names `length`
/// readable bytes.
unsafe fn text(view: TypeBridgeByteView) -> Option<String> {
    if view.length > MAX_CANONICAL_STRING_BYTES {
        return None;
    }
    if view.length == 0 {
        return Some(String::new());
    }
    // SAFETY: the caller contract above.
    let bytes = unsafe { std::slice::from_raw_parts(view.data, view.length) };
    String::from_utf8(bytes.to_vec()).ok()
}

/// Copy `count` possibly unaligned ids.
///
/// # Safety
/// `values` names `count` readable ids, or is null with `count == 0`.
unsafe fn ids(values: *const u32, count: usize) -> Vec<u32> {
    (0..count)
        // SAFETY: the caller contract above; reads may be unaligned.
        .map(|index| unsafe { values.add(index).read_unaligned() })
        .collect()
}

fn push<T>(list: &mut Vec<Option<T>>, value: Option<T>) -> u32 {
    list.push(value);
    u32::try_from(list.len() - 1).unwrap_or(u32::MAX)
}

impl TypeBridgePlanBuilder {
    fn new() -> Self {
        Self {
            core: PlanBuilder::new(),
            package: None,
            limits: Default::default(),
            view_layouts: None,
            models: Vec::new(),
            types: Vec::new(),
            fields: Vec::new(),
            roles: Vec::new(),
            error: None,
            steps: steps::StepValues::default(),
        }
    }

    pub(crate) fn check_borrowed_ranges(
        &self,
        outputs: &DirectOutputPreflight,
    ) -> Result<(), TypeBridgeStatus> {
        if let Some(package) = &self.package {
            outputs.check_package_borrowed_ranges(package)?;
        }
        Ok(())
    }

    fn fail(&mut self, error: SdkExecutionDiagnostic) {
        self.error.get_or_insert(error);
    }
    fn get<T: Clone>(&mut self, list: fn(&Self) -> &Vec<Option<T>>, id: u32) -> Option<T> {
        let found = usize::try_from(id)
            .ok()
            .and_then(|index| list(self).get(index).cloned())
            .flatten();
        // A placeholder id fails too; its own invalid call is recorded first.
        if found.is_none() {
            self.fail(id_unknown());
        }
        found
    }

    fn type_id(&mut self, id: u32) -> Option<TypeId> {
        self.get(|b| &b.types, id)
    }

    fn field_id(&mut self, id: u32) -> Option<OwnsFactId> {
        self.get(|b| &b.fields, id)
    }

    fn role_id(&mut self, id: u32) -> Option<RoleId> {
        self.get(|b| &b.roles, id)
    }
}
fn output_slot<T>(out: *mut T) -> (*mut c_void, usize) {
    (out.cast(), size_of::<T>())
}

/// Fence the output slots against each other, the builder and every input,
/// then clear them and require all non-empty pointers.
///
/// # Safety
/// Each non-null output names the stated number of writable bytes.
unsafe fn enter(
    builder: *const TypeBridgePlanBuilder,
    outputs: &[(*mut c_void, usize)],
    inputs: &[(*const c_void, usize)],
) -> Result<(), TypeBridgeStatus> {
    let preflight = direct_output_preflight(outputs)?;
    if !builder.is_null() {
        preflight.check_bytes(builder.cast(), size_of::<TypeBridgePlanBuilder>())?;
        if !outputs.is_empty() {
            // SAFETY: the caller lends the live builder and its immutable captured package.
            unsafe { &*builder }.check_borrowed_ranges(&preflight)?;
        }
    }
    for &(pointer, length) in inputs {
        if !pointer.is_null() {
            preflight.check_bytes(pointer, length)?;
        }
    }
    for &(slot, length) in outputs {
        if !slot.is_null() {
            // SAFETY: the slot is writable and disjoint from every other range.
            unsafe { slot.cast::<u8>().write_bytes(0, length) };
        }
    }
    if builder.is_null()
        || outputs.iter().any(|(slot, _)| slot.is_null())
        || inputs
            .iter()
            .any(|&(pointer, length)| pointer.is_null() && length != 0)
    {
        return Err(TypeBridgeStatus::InvalidArgument);
    }
    Ok(())
}

fn view_range(view: TypeBridgeByteView) -> (*const c_void, usize) {
    (view.data.cast(), view.length)
}

fn array_range<T>(
    data: *const T,
    count: usize,
) -> Result<(*const c_void, usize), TypeBridgeStatus> {
    let bytes = count
        .checked_mul(size_of::<T>())
        .filter(|bytes| *bytes <= isize::MAX as usize)
        .ok_or(TypeBridgeStatus::InvalidArgument)?;
    Ok((data.cast(), bytes))
}

/// Run one builder call after its pointer contract holds.
///
/// # Safety
/// `builder` is null or a live handle not used concurrently; a non-null
/// `out` is one writable slot; each input range is readable for the call.
unsafe fn run<T>(
    builder: *mut TypeBridgePlanBuilder,
    out: Option<*mut T>,
    inputs: &[(*const c_void, usize)],
    call: impl FnOnce(&mut TypeBridgePlanBuilder) -> T,
) -> TypeBridgeStatus {
    // SAFETY: forwarded caller contract.
    unsafe { run_checked(builder, out, inputs, |b| Ok(call(b))) }
}

/// As `run`, with a call that can refuse an argument after fencing outputs.
///
/// # Safety
/// As `run`.
unsafe fn run_checked<T>(
    builder: *mut TypeBridgePlanBuilder,
    out: Option<*mut T>,
    inputs: &[(*const c_void, usize)],
    call: impl FnOnce(&mut TypeBridgePlanBuilder) -> Result<T, TypeBridgeStatus>,
) -> TypeBridgeStatus {
    // SAFETY: forwarded caller contract.
    if let Err(status) = unsafe { enter(builder, out.map(output_slot).as_slice(), inputs) } {
        return status;
    }
    guarded(|| {
        // SAFETY: a live handle, fenced against the output slot.
        let recorder = unsafe { &mut *builder };
        let value = match call(recorder) {
            Ok(value) => value,
            Err(status) => return status,
        };
        if let Some(out) = out {
            // SAFETY: the slot was fenced and cleared above.
            unsafe { out.write_unaligned(value) };
        }
        TypeBridgeStatus::Ok
    })
}

/// Free a plan builder and null its owner slot. A null slot is a no-op.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_builder_free(builder: *mut *mut TypeBridgePlanBuilder) {
    // SAFETY: forwarded owner-slot contract.
    unsafe { crate::staged::free_slot(builder) }
}
