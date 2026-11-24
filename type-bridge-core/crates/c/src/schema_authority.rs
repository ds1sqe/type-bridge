//! Package-less verified schema authority.
//!
//! A caller that downloads a proxy's canonical schema-authority bytes (or
//! holds them from elsewhere) verifies them against their 64-hex fingerprint
//! and obtains the canonical declared-schema bytes `type_bridge_plan_decode`
//! validates plans under, without a generated package.

use std::mem::size_of;

use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticCategory};
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticCode, SdkDiagnosticMessage, SdkExecutionDiagnostic,
};

use crate::abi::{TypeBridgeByteView, TypeBridgeStatus, borrowed_view, close_box, guarded};
use crate::allocation::{AllocationSite, allocation_exhausted, try_box};
use crate::execution_diagnostic::{TypeBridgeExecutionDiagnostics, return_execution_error};
use crate::staged::prepare_handle_outputs;

/// Opaque verified schema authority built from canonical bytes.
pub struct TypeBridgeSchemaAuthority {
    canonical: Vec<u8>,
    fingerprint: Vec<u8>,
    declared: Vec<u8>,
    schema: std::sync::Arc<type_bridge_contract::schema::DeclaredSchema>,
    semantics: type_bridge_contract::schema_fingerprint::ManagedSemanticSchemaFingerprint,
}

/// Lower a verification refusal, keeping its stable code.
pub(crate) fn authority_diagnostic(diagnostic: &Diagnostic) -> SdkExecutionDiagnostic {
    let code = SdkDiagnosticCode::new(diagnostic.code().as_str().to_owned())
        .unwrap_or_else(|_| SdkDiagnosticCode::new("schema_authority_invalid").expect("static"));
    let message = |text: &'static str| SdkDiagnosticMessage::new(text).expect("static message");
    match diagnostic.category() {
        DiagnosticCategory::Integrity => SdkExecutionDiagnostic::integrity(
            code,
            message("The schema authority bytes do not match the expected fingerprint"),
        ),
        DiagnosticCategory::ResourceLimit => SdkExecutionDiagnostic::resource_limit(
            code,
            message("The schema authority exceeds the canonical byte ceiling"),
        ),
        DiagnosticCategory::UnsupportedCapability => {
            SdkExecutionDiagnostic::unsupported_capability(
                code,
                message("The schema authority requires an unsupported capability"),
            )
        }
        _ => SdkExecutionDiagnostic::invalid_input(
            code,
            message("The schema authority or its fingerprint is invalid"),
        ),
    }
}

unsafe fn input<'a>(pointer: *const u8, length: usize) -> Option<&'a [u8]> {
    if pointer.is_null() {
        return (length == 0).then_some(&[]);
    }
    // SAFETY: the caller retains `length` readable bytes for the call.
    Some(unsafe { std::slice::from_raw_parts(pointer, length) })
}

/// Verify canonical schema-authority bytes against their 64 lowercase-hex
/// fingerprint and open a package-less authority.
///
/// # Safety
/// Both byte ranges are readable for the call; output slots are writable,
/// distinct and do not overlap either input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_schema_authority_open(
    authority: *const u8,
    authority_len: usize,
    fingerprint: *const u8,
    fingerprint_len: usize,
    out_authority: *mut *mut TypeBridgeSchemaAuthority,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: outputs are fenced against both input ranges, then cleared.
    if let Err(status) = unsafe {
        prepare_handle_outputs(out_authority, out_diagnostics, |outputs| {
            for (pointer, length) in [(authority, authority_len), (fingerprint, fingerprint_len)] {
                if !pointer.is_null() {
                    outputs.check_bytes(pointer.cast(), length)?;
                }
            }
            Ok(())
        })
    } {
        return status;
    }
    guarded(|| {
        // SAFETY: byte views follow the documented pointer/length contract.
        let (Some(bytes), Some(fingerprint)) =
            (unsafe { input(authority, authority_len) }, unsafe {
                input(fingerprint, fingerprint_len)
            })
        else {
            return TypeBridgeStatus::InvalidArgument;
        };
        let fingerprint = std::str::from_utf8(fingerprint).unwrap_or("");
        let verified =
            match type_bridge_orm::plan_authority::verify_schema_authority(bytes, fingerprint) {
                Ok(value) => value,
                Err(error) => {
                    return return_execution_error(authority_diagnostic(&error), out_diagnostics);
                }
            };
        let declared = match type_bridge_contract::schema::encode_declared_schema(
            verified.declared_schema(),
        ) {
            Ok(value) => value,
            Err(error) => {
                return return_execution_error(authority_diagnostic(&error), out_diagnostics);
            }
        };
        let handle = match try_box(
            AllocationSite::SchemaAuthorityHandle,
            TypeBridgeSchemaAuthority {
                canonical: bytes.to_vec(),
                fingerprint: fingerprint.as_bytes().to_vec(),
                declared,
                schema: verified.shared_declared_schema(),
                semantics: verified.managed_state().managed_semantic_schema().clone(),
            },
        ) {
            Ok(value) => value,
            Err(_) => return return_execution_error(allocation_exhausted(), out_diagnostics),
        };
        // SAFETY: the output slot was fenced and cleared above.
        unsafe { out_authority.write_unaligned(Box::into_raw(handle)) };
        TypeBridgeStatus::Ok
    })
}

macro_rules! authority_view {
    ($function:ident, $field:ident, $doc:literal) => {
        #[doc = $doc]
        ///
        /// # Safety
        /// The authority is live; the view borrows it until close.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $function(
            authority: *const TypeBridgeSchemaAuthority,
            out_value: *mut TypeBridgeByteView,
        ) -> TypeBridgeStatus {
            if !authority.is_null() && !out_value.is_null() {
                let output = out_value.addr();
                let handle = authority.addr();
                if output < handle + size_of::<TypeBridgeSchemaAuthority>()
                    && handle < output + size_of::<TypeBridgeByteView>()
                {
                    return TypeBridgeStatus::InvalidArgument;
                }
            }
            guarded(|| {
                if authority.is_null() {
                    // SAFETY: initialize a non-null output slot before refusing.
                    return match unsafe { crate::abi::initialize_view(out_value) } {
                        Ok(()) => TypeBridgeStatus::InvalidArgument,
                        Err(status) => status,
                    };
                }
                // SAFETY: caller retains a live immutable authority handle.
                let authority = unsafe { &*authority };
                match borrowed_view(&authority.$field, out_value) {
                    Ok(()) => TypeBridgeStatus::Ok,
                    Err(status) => status,
                }
            })
        }
    };
}

authority_view!(
    type_bridge_schema_authority_fingerprint,
    fingerprint,
    "Borrow the verified 64 lowercase-hex authority fingerprint."
);
authority_view!(
    type_bridge_schema_authority_declared_schema,
    declared,
    "Borrow the canonical declared-schema bytes `type_bridge_plan_decode` takes."
);
authority_view!(
    type_bridge_schema_authority_bytes,
    canonical,
    "Borrow the exact verified canonical schema-authority bytes."
);

/// Decode one canonical plan under the authority, refusing a plan built
/// under another authority (`query_plan_managed_semantic_mismatch`), as the
/// Rust `Plan::decode` does. An opt-in client check: a proxy does not
/// compare authority fingerprints.
///
/// # Safety
/// The authority is live; the plan range is readable for the call; output
/// slots are writable, distinct and do not overlap the inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_schema_authority_decode_plan(
    authority: *const TypeBridgeSchemaAuthority,
    plan: *const u8,
    plan_len: usize,
    out_plan: *mut *mut crate::staged::TypeBridgePlan,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: outputs are fenced against the handle and the plan bytes.
    if let Err(status) = unsafe {
        prepare_handle_outputs(out_plan, out_diagnostics, |outputs| {
            if !authority.is_null() {
                outputs.check_bytes(authority.cast(), size_of::<TypeBridgeSchemaAuthority>())?;
            }
            if !plan.is_null() {
                outputs.check_bytes(plan.cast(), plan_len)?;
            }
            Ok(())
        })
    } {
        return status;
    }
    guarded(|| {
        if authority.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: caller retains a live immutable authority and the plan bytes.
        let (authority, Some(plan)) = (unsafe { &*authority }, unsafe { input(plan, plan_len) })
        else {
            return TypeBridgeStatus::InvalidArgument;
        };
        let decoded = type_bridge_contract::query_plan::decode_query_plan(plan, &authority.schema)
            .and_then(|plan| plan.canonical_bytes().map(|canonical| (plan, canonical)));
        let (plan, canonical) = match decoded {
            Ok(value) => value,
            Err(error) => {
                return return_execution_error(
                    crate::staged::contract_error(&error, "the plan bytes are invalid"),
                    out_diagnostics,
                );
            }
        };
        if plan.managed_semantics() != &authority.semantics {
            return return_execution_error(
                SdkExecutionDiagnostic::integrity(
                    SdkDiagnosticCode::new("query_plan_managed_semantic_mismatch")
                        .expect("static code"),
                    SdkDiagnosticMessage::new("The plan was built under another schema authority")
                        .expect("static message"),
                ),
                out_diagnostics,
            );
        }
        let handle = Box::new(crate::staged::TypeBridgePlan::new(plan, canonical));
        // SAFETY: the output slot was fenced and cleared above.
        unsafe { out_plan.write_unaligned(Box::into_raw(handle)) };
        TypeBridgeStatus::Ok
    })
}

/// Close one package-less authority and clear the caller's slot.
///
/// # Safety
/// Follows the pointer-to-pointer close contract.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_schema_authority_close(
    authority: *mut *mut TypeBridgeSchemaAuthority,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer-to-pointer ownership contract.
    unsafe { close_box(authority) }
}
