//! `tests/contracts/error-codes.json` is rendered from the core code table.
//!
//! Every SDK checks its own category and code lists against that file, so
//! the table here is the one source of both. Run with
//! `TYPE_BRIDGE_UPDATE_ERROR_CODES=1` after changing the table.

use std::path::PathBuf;

use serde::Serialize;
use type_bridge_contract::error_code::{ErrorCategory, ErrorCode};

// Structs, not `serde_json::Value`, so the key order does not depend on
// whether some crate in the build enables serde_json's `preserve_order`.
#[derive(Serialize)]
struct Corpus {
    categories: Vec<&'static str>,
    codes: Vec<Code>,
    corpus_id: &'static str,
    description: &'static str,
    version: u32,
}

#[derive(Serialize)]
struct Code {
    category: &'static str,
    code: &'static str,
    message: &'static str,
}

fn rendered() -> String {
    let corpus = Corpus {
        categories: ErrorCategory::ALL.map(ErrorCategory::as_str).to_vec(),
        codes: ErrorCode::all()
            .map(|code| Code {
                category: code.category().as_str(),
                code: code.as_str(),
                message: code.message(),
            })
            .collect(),
        corpus_id: "type-bridge.error-codes",
        description: "The TypeBridge error vocabulary, rendered from the core table (contract error_code.rs). Every SDK reports exactly these categories and codes; each code has one category and one public message. Codes are stable; messages may change.",
        version: 1,
    };
    let mut text = serde_json::to_string_pretty(&corpus).expect("the corpus encodes");
    text.push('\n');
    text
}

#[test]
fn error_codes_json_is_rendered_from_the_table() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../tests/contracts/error-codes.json");
    let rendered = rendered();
    if std::env::var_os("TYPE_BRIDGE_UPDATE_ERROR_CODES").is_some() {
        std::fs::write(&path, &rendered).expect("write error-codes.json");
        return;
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        committed == rendered,
        "tests/contracts/error-codes.json is stale; rerun with TYPE_BRIDGE_UPDATE_ERROR_CODES=1"
    );
}

/// Codes whose category a review corrected keep it.
#[test]
fn reviewed_categories_are_pinned() {
    for (code, category) in [
        (
            ErrorCode::REACHABLE_DEPTH_LIMIT,
            ErrorCategory::ResourceLimit,
        ),
        (
            ErrorCode::REACHABLE_EXPANSION_LIMIT,
            ErrorCategory::ResourceLimit,
        ),
        (ErrorCode::MANAGER_BATCH_LIMIT, ErrorCategory::ResourceLimit),
        (
            ErrorCode::QUERY_STAGE_HYDRATION_ANSWER,
            ErrorCategory::ResultDecode,
        ),
        (
            ErrorCode::QUERY_STAGE_HYDRATION_SOURCE,
            ErrorCategory::InvalidPlan,
        ),
        (ErrorCode::UNKNOWN_CONCRETE_TYPE, ErrorCategory::Integrity),
        (
            ErrorCode::WRONG_CONCRETE_STRUCT_TYPE,
            ErrorCategory::Integrity,
        ),
        (
            ErrorCode::WRONG_STRUCT_MEMBER_COUNT,
            ErrorCategory::Integrity,
        ),
        (
            ErrorCode::COMPLETE_ROLE_PLAYER_EVIDENCE_MISSING,
            ErrorCategory::Integrity,
        ),
        (
            ErrorCode::MISSING_COLLECTION_MEMBER,
            ErrorCategory::Integrity,
        ),
        (
            ErrorCode::WRONG_GROUP_SCALAR_DOMAIN,
            ErrorCategory::Integrity,
        ),
        (
            ErrorCode::SCHEMA_LOWERING_REQUIRES_ASSERTION,
            ErrorCategory::InvalidContract,
        ),
        (
            ErrorCode::SCHEMA_LOWERING_REQUIRES_BACKFILL,
            ErrorCategory::InvalidContract,
        ),
        (
            ErrorCode::SCHEMA_LOWERING_DESTRUCTIVE,
            ErrorCategory::InvalidContract,
        ),
        (
            ErrorCode::SCHEMA_LOWERING_OPAQUE,
            ErrorCategory::UnsupportedCapability,
        ),
        (ErrorCode::FIELD_OWNER_MISMATCH, ErrorCategory::InvalidInput),
        (ErrorCode::FIELD_NOT_PROJECTED, ErrorCategory::InvalidInput),
    ] {
        assert_eq!(code.category(), category, "{code}");
    }
}
