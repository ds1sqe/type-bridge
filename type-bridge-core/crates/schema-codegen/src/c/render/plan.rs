//! Nominal C wrappers for step statements.
use super::*;
use crate::c::render::CProjection;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::projection::RuntimeProjection;
mod roles;
mod steps;
mod views;
use type_bridge_contract::projection::{CreateFieldProjection, FieldTokenProjection};

fn models(projection: &RuntimeProjection) -> impl Iterator<Item = &ModelProjection> {
    projection
        .models()
        .values()
        .filter(|model| matches!(model.id().kind(), TypeKind::Entity | TypeKind::Relation))
}
fn name(model: &ModelProjection, suffix: &str) -> Result<String, Diagnostic> {
    generated_symbol(model.target_name().as_str(), suffix)
}
use type_bridge_contract::projection::C_AUTHORING_MEMBER_RESERVED_NAMES as AUTHORING_KEYWORDS;
fn raw_member<'a>(prefix: &str, field: &'a FieldTokenProjection) -> Result<&'a str, Diagnostic> {
    projected_member_suffix(prefix, field.target_name())
}
fn member(prefix: &str, field: &FieldTokenProjection) -> Result<String, Diagnostic> {
    let raw = raw_member(prefix, field)?;
    // Projection reserves this bare member alongside the prefixed field spelling.
    Ok(if AUTHORING_KEYWORDS.contains(&raw) {
        format!("{raw}zk")
    } else {
        raw.to_owned()
    })
}
fn domain(
    projection: &RuntimeProjection,
    field: &FieldTokenProjection,
) -> Result<&'static str, Diagnostic> {
    Ok(domain_name(field_domain(projection, field)?))
}
/// The runtime's name of a domain: `tb_<name>_t`, `type_bridge_plan_<name>_*`.
fn domain_name(domain: ValueTypeTag) -> &'static str {
    match domain {
        ValueTypeTag::Boolean => "bool",
        ValueTypeTag::Long => "integer_64",
        ValueTypeTag::Double => "double_64",
        ValueTypeTag::String => "string",
        ValueTypeTag::Date => "date",
        ValueTypeTag::DateTime => "datetime",
        ValueTypeTag::DateTimeTz => "datetime_tz",
        ValueTypeTag::Decimal => "decimal",
        ValueTypeTag::Duration => "duration",
        ValueTypeTag::Vector { .. } => "vector",
    }
}
fn vector(
    projection: &RuntimeProjection,
    field: &FieldTokenProjection,
) -> Result<bool, Diagnostic> {
    Ok(matches!(
        field_domain(projection, field)?,
        ValueTypeTag::Vector { .. }
    ))
}
/// The byte length of the float view `view`, saturated rather than wrapped,
/// for an alias fence.
pub(super) fn float_bytes(view: &str) -> String {
    format!("({view}.length > SIZE_MAX / sizeof(float) ? SIZE_MAX : {view}.length * sizeof(float))")
}
fn writable(field: &FieldTokenProjection) -> bool {
    !field.is_key() && field.multiplicity().container() == ProjectedContainer::Scalar
}

fn has_values(model: &ModelProjection) -> bool {
    model.id().kind() == TypeKind::Entity && crate::supports_scalar_plan_writes(model)
}
/// The create fields a values struct carries: every unordered one. Steps
/// write no ordered list, so an ordered field has no member.
fn value_fields(model: &ModelProjection) -> impl Iterator<Item = &CreateFieldProjection> {
    model
        .create()
        .fields()
        .iter()
        .filter(|field| field.multiplicity().collection_mode().is_unordered())
}
fn render_owned_members(
    output: &mut String,
    projection: &RuntimeProjection,
    model: &ModelProjection,
    prefix: &str,
    members: &mut BTreeSet<String>,
) -> Result<(), Diagnostic> {
    for create in value_fields(model) {
        let field = &model.query_tokens().fields()[create.token()];
        let member = member(prefix, field)?;
        if !members.insert(member.clone()) {
            return Err(Diagnostic::new(
                ErrorCode::C_EMITTER_GENERATED_SYMBOL_COLLISION,
                "generated C struct members collide",
            ));
        }
        let host = host_type(projection, field)?;
        if create.multiplicity().container() == ProjectedContainer::Sequence {
            // A multi-valued field: `{member}_count` values, borrowed for the call.
            if !members.insert(format!("{member}_count")) {
                return Err(Diagnostic::new(
                    ErrorCode::C_EMITTER_GENERATED_SYMBOL_COLLISION,
                    "generated C struct members collide",
                ));
            }
            let _ = writeln!(output, "{host} const *{member}; size_t {member}_count;");
            continue;
        }
        let _ = writeln!(output, "{host} {member};");
        if !create.multiplicity().required() {
            let presence = bounded_generated_identifier(&format!("has_{member}"))?;
            if !members.insert(presence.clone()) {
                return Err(Diagnostic::new(
                    ErrorCode::C_EMITTER_GENERATED_SYMBOL_COLLISION,
                    "generated C struct members collide",
                ));
            }
            let _ = writeln!(output, "bool {presence};");
        }
    }
    Ok(())
}
fn host_type(
    projection: &RuntimeProjection,
    field: &FieldTokenProjection,
) -> Result<&'static str, Diagnostic> {
    Ok(match field_domain(projection, field)? {
        ValueTypeTag::Long => "int64_t",
        ValueTypeTag::Double => "double",
        ValueTypeTag::Boolean => "bool",
        ValueTypeTag::Vector { .. } => "type_bridge_float_view_t",
        _ => "const char *",
    })
}

pub(super) fn runtime_symbols() -> BTreeSet<String> {
    let mut names = BTreeSet::from(["tb_cond".to_owned(), "tb_cond_t".to_owned()]);
    for domain in [
        "integer_64",
        "double_64",
        "bool",
        "string",
        "date",
        "datetime",
        "datetime_tz",
        "decimal",
        "duration",
    ] {
        names.insert(format!("tb_{domain}"));
        names.insert(format!("tb_{domain}_t"));
        names.insert(format!("tb_{domain}_none"));
        for comparison in ["eq", "ne", "lt", "le", "gt", "ge"] {
            names.insert(format!("tb_{domain}_{comparison}"));
        }
        if matches!(domain, "integer_64" | "double_64") {
            for operation in ["add", "sub", "mul", "div"] {
                names.insert(format!("tb_{domain}_{operation}"));
            }
        }
    }
    for comparison in ["contains", "starts_with", "ends_with", "like"] {
        names.insert(format!("tb_string_{comparison}"));
    }
    // A vector compares by equality only.
    for suffix in ["", "_t", "_none", "_eq", "_ne"] {
        names.insert(format!("tb_vector{suffix}"));
    }
    names
}

/// Plan handles, role carriers, model values and result views.
pub(super) fn shared_symbols(
    projection: &RuntimeProjection,
    prefix: &str,
) -> Result<Vec<String>, Diagnostic> {
    let mut symbols = Vec::new();
    for model in models(projection) {
        symbols.push(name(model, "handle_t")?);
        symbols.push(name(model, "set_t")?);
        if has_values(model) {
            symbols.push(name(model, "values_t")?);
        }
    }
    symbols.extend(roles::carrier_symbols(projection, prefix)?);
    symbols.extend(views::type_symbols(projection, prefix)?);
    Ok(symbols)
}

pub(super) fn step_symbols(
    projection: &RuntimeProjection,
    prefix: &str,
) -> Result<Vec<String>, Diagnostic> {
    steps::symbols(projection, prefix)
}

/// The step layer: per-model wrappers over the generic step ABI.
pub(super) fn render_steps(
    output: &mut String,
    projection: &CProjection<'_>,
    prefix: &str,
) -> Result<(), Diagnostic> {
    steps::render(output, projection, prefix)
}

/// Emit the types used by the generated step functions.
pub(super) fn render_shared(
    output: &mut String,
    projection: &CProjection<'_>,
    prefix: &str,
) -> Result<(), Diagnostic> {
    output.push_str("\n/* Plan handles are 16-byte values that borrow their plan. */\n");
    for model in models(projection) {
        let handle = name(model, "handle_t")?;
        let _ = writeln!(output, "typedef struct {handle} {{ type_bridge_plan_builder_t *recording; uint32_t binding; uint32_t model_ordinal; }} {handle};
#ifdef __cplusplus
static_assert(sizeof({handle}) == 16u, \"plan handle size\");
static_assert(alignof({handle}) == 8u, \"plan handle alignment\");
#else
_Static_assert(sizeof({handle}) == 16u, \"plan handle size\");
_Static_assert(_Alignof({handle}) == 8u, \"plan handle alignment\");
#endif");
    }
    roles::render_carrier_types(output, projection, prefix)?;
    views::render_types(output, projection, prefix)?;
    for model in models(projection) {
        let set = name(model, "set_t")?;
        let fields = model.query_tokens().fields();
        if has_values(model) {
            let values = name(model, "values_t")?;
            let _ = writeln!(output, "typedef struct {values} {{");
            render_owned_members(output, projection, model, prefix, &mut BTreeSet::new())?;
            if model.create().fields().is_empty() {
                output.push_str("unsigned char reserved;\n");
            }
            let _ = writeln!(output, "}} {values};");
        }
        let _ = writeln!(
            output,
            "/* A zero member leaves its field unchanged. */\ntypedef struct {set} {{"
        );
        let mut count = 0;
        for field in fields.values().filter(|field| writable(field)) {
            let _ = writeln!(
                output,
                "tb_{}_t {};",
                domain(projection, field)?,
                member(prefix, field)?
            );
            count += 1;
        }
        if count == 0 {
            output.push_str("unsigned char reserved;\n");
        }
        let _ = writeln!(output, "}} {set};");
    }
    Ok(())
}

pub(super) fn render_open(
    output: &mut String,
    projection: &RuntimeProjection,
    prefix: &str,
) -> Result<(), Diagnostic> {
    let opener = generated_symbol(prefix, "plan_open")?;
    let digest_name = generated_symbol(prefix, "plan_view_layout_digest")?;
    let digest =
        type_bridge_contract::projection::c_view::CViewLayouts::for_projection(projection)?
            .digest();
    let [add, preflight] = generated_alias_helper_symbols(prefix)?;
    let diagnostics = "type_bridge_execution_diagnostics_t";
    let close = "type_bridge_execution_diagnostics_close";
    let package_open = generated_symbol(prefix, "schema_package_open")?;
    let _ = writeln!(
        output,
        "static const uint8_t {digest_name}[32] = {{ {} }};",
        digest
            .iter()
            .map(|byte| format!("0x{byte:02x}u"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let _ = writeln!(output, "type_bridge_status_t TYPE_BRIDGE_CALL {opener}(const type_bridge_plan_options_t *options, type_bridge_plan_builder_t **out, type_bridge_execution_diagnostics_t **out_diagnostics) {{
        type_bridge_generated_opaque_input_v1_t inputs[1]; size_t count = 0u;
        type_bridge_status_t status; type_bridge_schema_package_t *package = NULL;
        {diagnostics} *package_diagnostics = NULL; type_bridge_plan_builder_t *empty = NULL; type_bridge_execution_diagnostics_t *empty_diagnostics = NULL;
        type_bridge_byte_view_t digest = {{ {digest_name}, sizeof({digest_name}) }};
        {add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_PLAN_OPTIONS, options, 1u);
        status = {preflight}(inputs, count, out, sizeof(*out), out_diagnostics, sizeof(*out_diagnostics));
        if (status != TYPE_BRIDGE_STATUS_OK) return status;
        if (out != NULL) memcpy(out, &empty, sizeof(empty));
        if (out_diagnostics != NULL) memcpy(out_diagnostics, &empty_diagnostics, sizeof(empty_diagnostics));
        if (out == NULL || out_diagnostics == NULL) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
        status = {package_open}(&package, &package_diagnostics);
        if (package_diagnostics != NULL) (void){close}(&package_diagnostics);
        if (status != TYPE_BRIDGE_STATUS_OK) return status;
        status = type_bridge_plan_builder_new_with_layout(package, options, digest, out, out_diagnostics);
        (void)type_bridge_schema_package_close(&package);
        return status;
    }}");
    Ok(())
}
