use type_bridge_contract::codec::to_canonical_json;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_schema::{SchemaAuthorityError, SchemaAuthorityErrorCode};

use crate::abi::TypeBridgeDiagnostics;

pub(crate) fn stable(code: ErrorCode, message: &'static str) -> Diagnostic {
    Diagnostic::new(code, message)
}

pub(crate) fn authority_diagnostics(error: SchemaAuthorityError) -> Vec<Diagnostic> {
    if let Some(contract) = error.contract() {
        return vec![contract.clone()];
    }
    if let Some(schema) = error.schema() {
        return schema
            .iter()
            .map(|item| item.diagnostic().clone())
            .collect();
    }
    let code = match error.code() {
        SchemaAuthorityErrorCode::Contract | SchemaAuthorityErrorCode::Schema => {
            ErrorCode::C_SCHEMA_AUTHORITY_INVALID
        }
        SchemaAuthorityErrorCode::UnsupportedVersion => {
            ErrorCode::C_SCHEMA_AUTHORITY_VERSION_UNSUPPORTED
        }
        SchemaAuthorityErrorCode::UnsupportedCapability => {
            ErrorCode::C_SCHEMA_AUTHORITY_CAPABILITY_UNSUPPORTED
        }
        SchemaAuthorityErrorCode::ResourceLimit => ErrorCode::C_SCHEMA_AUTHORITY_RESOURCE_LIMIT,
        SchemaAuthorityErrorCode::IntegrityMismatch => {
            ErrorCode::C_SCHEMA_AUTHORITY_INTEGRITY_MISMATCH
        }
    };
    vec![stable(code, "generated schema authority was rejected")]
}

/// Encode contract diagnostics as the canonical JSON array C reads, each
/// `category` the code's category in the shared error code table.
pub(crate) fn diagnostics_handle(diagnostics: Vec<Diagnostic>) -> TypeBridgeDiagnostics {
    let encoded = diagnostics
        .iter()
        .map(|diagnostic| {
            let mut item = serde_json::to_value(diagnostic)?;
            item["category"] = diagnostic.category().as_str().into();
            Ok(item)
        })
        .collect::<Result<Vec<_>, serde_json::Error>>()
        .ok()
        .and_then(|items| to_canonical_json(&items).ok())
        .unwrap_or_else(|| {
            br#"[{"category":"invalid_contract","code":"c_diagnostic_encoding_failed","details":{},"message":"structured C diagnostic encoding failed","path":[]}]"#.to_vec()
        });
    TypeBridgeDiagnostics { encoded }
}
