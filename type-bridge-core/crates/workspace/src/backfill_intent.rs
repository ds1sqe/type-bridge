//! Closed source-located YAML authoring for binding-neutral backfills.

use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
use type_bridge_contract::migration_backfill::{
    AttributeBackfillPlan, BackfillPartition, BackfillReverseProgram,
};
use type_bridge_contract::schema::{DeclaredSchema, DocumentId};
use type_bridge_schema::{ManagedDeltaContext, SchemaDocument, YamlMapping, YamlNode};

/// Exact format identifier for the first closed backfill-intent YAML wire.
pub const TYPEBRIDGE_BACKFILL_INTENT_V1: &str = "typebridge.migration-backfill-intent/v1";
/// Current authoring format, requiring explicit TypeQL attribute matching.
pub const TYPEBRIDGE_BACKFILL_INTENT_V2: &str = "typebridge.migration-backfill-intent/v2";
/// Maximum bytes accepted for one source backfill intent.
pub const MAX_BACKFILL_INTENT_BYTES: usize = 64 * 1024;

/// Parse and validate one source-located closed copy-attribute intent.
pub fn parse_backfill_intent(
    document: DocumentId,
    bytes: &[u8],
    historical_schema: &DeclaredSchema,
    context: &ManagedDeltaContext,
) -> Result<AttributeBackfillPlan, crate::TypeBridgeWorkspaceError> {
    if bytes.len() > MAX_BACKFILL_INTENT_BYTES {
        return Err(failure(
            ErrorCode::WORKSPACE_BACKFILL_INTENT_BYTE_LIMIT,
            "backfill intent exceeds the common source-byte ceiling",
        )
        .into());
    }
    let source = std::str::from_utf8(bytes).map_err(|_| {
        failure(
            ErrorCode::WORKSPACE_BACKFILL_INTENT_INVALID_UTF8,
            "backfill intent must be UTF-8 YAML",
        )
    })?;
    let document = SchemaDocument::parse(document, source)?;
    let root = document.root();
    require_keys(root, &["format", "copy-attribute"])?;
    let format = scalar(required(root, "format")?, "format")?;
    if format == TYPEBRIDGE_BACKFILL_INTENT_V1 {
        return Err(failure(
            ErrorCode::WORKSPACE_BACKFILL_INTENT_HISTORICAL_FORMAT,
            "format 1 is historical only; author format 2 with explicit mode isa or isa!",
        )
        .into());
    }
    if format != TYPEBRIDGE_BACKFILL_INTENT_V2 {
        return Err(invalid("format", ErrorCode::WORKSPACE_BACKFILL_INTENT_FORMAT).into());
    }
    let operation = mapping(required(root, "copy-attribute")?, "copy-attribute")?;
    require_keys(
        operation,
        &[
            "mode",
            "owner-kind",
            "owner",
            "source",
            "destination",
            "partition-key",
            "batch-rows",
            "reverse",
        ],
    )?;
    let mode_node = required(operation, "mode").map_err(|_| {
        failure(
            ErrorCode::WORKSPACE_BACKFILL_INTENT_MODE_REQUIRED,
            "copy-attribute requires explicit mode isa or isa!",
        )
    })?;
    let mode =
        type_bridge_contract::query_plan::TypeMatchMode::from_typeql(scalar(mode_node, "mode")?)?;
    let owner_kind = match scalar(required(operation, "owner-kind")?, "owner-kind")? {
        "entity" => TypeKind::Entity,
        "relation" => TypeKind::Relation,
        _ => {
            return Err(invalid(
                "owner-kind",
                ErrorCode::WORKSPACE_BACKFILL_INTENT_OWNER_KIND,
            )
            .into());
        }
    };
    let owner = TypeId::new(owner_kind, scalar(required(operation, "owner")?, "owner")?)?;
    let source = AttributeId::new(scalar(required(operation, "source")?, "source")?)?;
    let destination =
        AttributeId::new(scalar(required(operation, "destination")?, "destination")?)?;
    let partition_key = AttributeId::new(scalar(
        required(operation, "partition-key")?,
        "partition-key",
    )?)?;
    let batch_rows = canonical_u32(scalar(required(operation, "batch-rows")?, "batch-rows")?)?;
    let reverse = match scalar(required(operation, "reverse")?, "reverse")? {
        "remove-equal-copied-destination" => {
            Some(BackfillReverseProgram::RemoveEqualCopiedDestination)
        }
        "none" => None,
        _ => return Err(invalid("reverse", ErrorCode::WORKSPACE_BACKFILL_INTENT_REVERSE).into()),
    };
    let semantics = type_bridge_schema::managed_schema_state(historical_schema, context)?
        .managed_semantic_schema()
        .clone();
    Ok(AttributeBackfillPlan::new(
        owner,
        source,
        destination,
        mode,
        BackfillPartition::new(batch_rows, partition_key)?,
        semantics,
        reverse,
    )?)
}

fn required<'a>(mapping: &'a YamlMapping, key: &str) -> Result<&'a YamlNode, Diagnostic> {
    let mut values = mapping
        .entries()
        .iter()
        .filter(|entry| entry.key().value() == key)
        .map(|entry| entry.value());
    let value = values
        .next()
        .ok_or_else(|| invalid(key, ErrorCode::WORKSPACE_BACKFILL_INTENT_MISSING_FIELD))?;
    if values.next().is_some() {
        return Err(invalid(
            key,
            ErrorCode::WORKSPACE_BACKFILL_INTENT_DUPLICATE_FIELD,
        ));
    }
    Ok(value)
}

fn require_keys(mapping: &YamlMapping, allowed: &[&str]) -> Result<(), Diagnostic> {
    for entry in mapping.entries() {
        if !allowed.contains(&entry.key().value()) {
            return Err(invalid(
                entry.key().value(),
                ErrorCode::WORKSPACE_BACKFILL_INTENT_UNKNOWN_FIELD,
            ));
        }
    }
    Ok(())
}

fn mapping<'a>(node: &'a YamlNode, field: &str) -> Result<&'a YamlMapping, Diagnostic> {
    node.as_mapping()
        .ok_or_else(|| invalid(field, ErrorCode::WORKSPACE_BACKFILL_INTENT_EXPECTED_MAPPING))
}

fn scalar<'a>(node: &'a YamlNode, field: &str) -> Result<&'a str, Diagnostic> {
    node.as_scalar()
        .map(|scalar| scalar.value())
        .ok_or_else(|| invalid(field, ErrorCode::WORKSPACE_BACKFILL_INTENT_EXPECTED_SCALAR))
}

fn canonical_u32(value: &str) -> Result<u32, Diagnostic> {
    let parsed = value.parse::<u32>().map_err(|_| {
        invalid(
            "batch-rows",
            ErrorCode::WORKSPACE_BACKFILL_INTENT_BATCH_ROWS,
        )
    })?;
    if parsed.to_string() != value {
        return Err(invalid(
            "batch-rows",
            ErrorCode::WORKSPACE_BACKFILL_INTENT_BATCH_ROWS,
        ));
    }
    Ok(parsed)
}

fn invalid(field: &str, code: ErrorCode) -> Diagnostic {
    failure(
        code,
        "backfill intent violates the closed V1 authoring grammar",
    )
    .with_detail(
        "field",
        type_bridge_contract::diagnostic::DiagnosticDetailValue::Text(field.to_owned()),
    )
}

fn failure(code: ErrorCode, message: &'static str) -> Diagnostic {
    Diagnostic::new(code, message)
}
