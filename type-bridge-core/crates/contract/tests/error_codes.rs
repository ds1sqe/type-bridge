//! `tests/contracts/error-codes.json` is rendered from the core code table.
//!
//! Every SDK checks its own category and code lists against that file, so
//! the table here is the one source of both. Run with
//! `TYPE_BRIDGE_UPDATE_ERROR_CODES=1` after changing the table.

use std::path::PathBuf;

use serde_json::{Value, json};
use type_bridge_contract::error_code::{ErrorCategory, ErrorCode};

fn rendered() -> String {
    let codes: Vec<Value> = ErrorCode::all()
        .map(|code| {
            json!({
                "code": code.as_str(),
                "category": code.category().as_str(),
                "message": code.message(),
            })
        })
        .collect();
    let corpus = json!({
        "corpus_id": "type-bridge.error-codes",
        "version": 1,
        "description": "The TypeBridge error vocabulary, rendered from the core table (contract error_code.rs). Every SDK reports exactly these categories and codes; each code has one category and one public message. Codes are stable; messages may change.",
        "categories": ErrorCategory::ALL.map(ErrorCategory::as_str),
        "codes": codes,
    });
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
