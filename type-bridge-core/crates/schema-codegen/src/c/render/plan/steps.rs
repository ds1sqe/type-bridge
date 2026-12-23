//! Nominal C wrappers over the generic step ABI; the runtime owns every rule.
//!
//! Each model gets a handle constructor (`get` by its one key, `all`), a
//! refinement (`where`), its field values (`plan_<field>`), the writes
//! (`set`, `delete`, `insert`, `put`, and per role `link_<role>` and
//! `unlink_<role>`) and the rows of a binding (`rows`), plus a typed reader
//! of result rows (`at`). Wrappers register through tokens and
//! call generic exports only.
use super::*;
use crate::RoleUse;
use crate::c::render::CProjection;
use type_bridge_contract::projection::FunctionProjection;

/// Every constructible model has `insert` and `put`, as in the other
/// bindings; ordered members have no member (steps write no ordered list).
fn has_step_insert(model: &ModelProjection) -> bool {
    !model.declaration().is_abstract() && model.create().enabled()
}
// JSON can fill every member of an unordered entity, including its
// sequences. This is independent of the scalar bulk-write layout.
fn has_json_fields(model: &ModelProjection) -> bool {
    model.id().kind() == TypeKind::Entity
        && has_step_insert(model)
        && model
            .create()
            .fields()
            .iter()
            .all(|field| field.multiplicity().collection_mode().is_unordered())
}

/// The create roles a values struct carries: every unordered one.
fn create_roles(model: &ModelProjection) -> Vec<(usize, &RoleTokenProjection)> {
    roles::roles(model)
        .filter(|(_, role)| model.create().roles().contains_key(role.role()))
        .collect()
}
/// `insert_many` and `put_many` take rows of one value and one player per
/// member: an entity of scalar fields, or a relation whose members are all
/// single.
fn has_step_bulk(model: &ModelProjection) -> bool {
    has_values(model)
        || (model.id().kind() == TypeKind::Relation
            && has_step_insert(model)
            && value_fields(model)
                .all(|field| field.multiplicity().container() == ProjectedContainer::Scalar)
            && create_roles(model)
                .iter()
                .all(|(_, role)| role.multiplicity().container() == ProjectedContainer::Scalar))
}
/// The same single usable key as a whole model contributes to a write.
fn key<'a>(
    projection: &RuntimeProjection,
    model: &'a ModelProjection,
) -> Option<(usize, &'a FieldTokenProjection)> {
    let field = projection.step_key(model.id())?;
    model
        .query_tokens()
        .fields()
        .values()
        .enumerate()
        .find(|(_, token)| token.id() == field)
}

fn json_rows(model: &ModelProjection) -> bool {
    value_fields(model).all(|field| field.multiplicity().container() == ProjectedContainer::Scalar)
}

fn has_subtypes(projection: &RuntimeProjection, model: &ModelProjection) -> bool {
    projection
        .models()
        .values()
        .any(|child| child.declaration().parent() == Some(model.id()))
}
fn textual(
    projection: &RuntimeProjection,
    field: &FieldTokenProjection,
) -> Result<bool, Diagnostic> {
    Ok(!matches!(
        field_domain(projection, field)?,
        ValueTypeTag::Long
            | ValueTypeTag::Double
            | ValueTypeTag::Boolean
            | ValueTypeTag::Vector { .. }
    ))
}
/// Name a host value as a step value id in `target`: `tb_string(view)` for
/// text, through a local view (C++ has no compound literals).
fn lower(
    projection: &RuntimeProjection,
    field: &FieldTokenProjection,
    host: &str,
    target: &str,
) -> Result<String, Diagnostic> {
    let domain = domain(projection, field)?;
    let call = |value: &str| {
        format!("status = type_bridge_plan_{domain}_step_value(p, {value}, {target});")
    };
    Ok(match field_domain(projection, field)? {
        ValueTypeTag::Boolean => call(&format!("tb_bool({host} ? 1u : 0u)")),
        ValueTypeTag::Long | ValueTypeTag::Double | ValueTypeTag::Vector { .. } => {
            call(&format!("tb_{domain}({host})"))
        }
        _ => format!(
            "{{ type_bridge_byte_view_t text = {{ (const uint8_t *){host}, strlen({host}) }}; {} }}",
            call(&format!("tb_{domain}(text)"))
        ),
    })
}

pub(super) fn symbols(
    projection: &RuntimeProjection,
    prefix: &str,
) -> Result<Vec<String>, Diagnostic> {
    let mut symbols = Vec::new();
    for model in models(projection) {
        for suffix in ["all", "where", "set", "delete", "rows", "at", "collect_at"] {
            symbols.push(name(model, suffix)?);
        }
        if has_subtypes(projection, model) && !model.declaration().is_abstract() {
            symbols.push(name(model, "exact")?);
        }
        if key(projection, model).is_some() {
            symbols.push(name(model, "get")?);
            if !model.declaration().is_abstract() {
                symbols.push(name(model, "get_exact")?);
                symbols.push(name(model, "get_from_view")?);
            }
        }
        symbols.push(name(model, "view_to_json")?);
        if has_json_fields(model) {
            symbols.push(name(model, "values_from_json")?);
        }
        if has_step_insert(model) {
            symbols.push(name(model, "insert")?);
            symbols.push(name(model, "put")?);
            symbols.push(name(model, "put_exact")?);
            if model.id().kind() == TypeKind::Relation {
                for suffix in ["insert", "put", "put_exact"] {
                    symbols.push(name(model, &format!("{suffix}_json"))?);
                    if json_rows(model) {
                        symbols.push(name(model, &format!("{suffix}_many_json"))?);
                    }
                }
            }
            if !has_values(model) {
                symbols.push(name(model, "values_t")?);
            }
        }
        if has_step_bulk(model) {
            for suffix in ["insert_many", "put_many", "put_exact_many"] {
                symbols.push(name(model, suffix)?);
            }
        }
        for field in model.query_tokens().fields().values() {
            symbols.push(name(
                model,
                &format!("plan_{}", raw_member(prefix, field)?),
            )?);
        }
        for (_, role) in roles::roles(model) {
            let member = roles::escaped_member(prefix, role.target_name())?;
            for verb in ["link", "unlink", "links"] {
                symbols.push(name(model, &format!("{verb}_{member}"))?);
            }
        }
    }
    for function in functions(projection) {
        symbols.push(generated_symbol(
            function.projection.target_name().as_str(),
            "plan",
        )?);
    }
    Ok(symbols)
}

/// A schema function a step expression calls: as in the Rust SDK, one
/// that returns a required scalar and takes things and scalars.
struct StepFunction<'a> {
    projection: &'a FunctionProjection,
    result: ValueTypeTag,
    parameters: Vec<(&'a TargetIdentifier, Parameter<'a>)>,
}

enum Parameter<'a> {
    Thing(&'a ModelProjection),
    Scalar(ValueTypeTag),
}

fn functions(projection: &RuntimeProjection) -> impl Iterator<Item = StepFunction<'_>> {
    projection.functions().values().filter_map(|function| {
        let result = crate::required_scalar_result(function.returns())?;
        let parameters = function
            .parameters()
            .iter()
            .map(|parameter| {
                let kind = match parameter.type_ref() {
                    ProjectedTypeRef::Model(model) => projection
                        .models()
                        .get(model.id())
                        .filter(|model| {
                            matches!(model.id().kind(), TypeKind::Entity | TypeKind::Relation)
                        })
                        .map(Parameter::Thing),
                    ProjectedTypeRef::Scalar(domain) => Some(Parameter::Scalar(*domain)),
                    _ => None,
                }?;
                Some((parameter.target_name(), kind))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(StepFunction {
            projection: function,
            result,
            parameters,
        })
    })
}

/// `<function>_plan`: the function's result in a step expression, a
/// carrier of its domain. A thing argument is a handle on this plan, a
/// scalar one any carrier of its domain; a failed argument is reported
/// when the statement fires.
fn render_functions(
    output: &mut String,
    projection: &CProjection<'_>,
    prefix: &str,
) -> Result<(), Diagnostic> {
    for function in functions(projection) {
        let mut parameters = String::new();
        let mut lowered = String::new();
        for (index, (target, parameter)) in function.parameters.iter().enumerate() {
            let argument = format!("argument_{}", projected_member_suffix(prefix, target)?);
            match parameter {
                Parameter::Thing(model) => {
                    let _ = write!(parameters, ", {} {argument}", name(model, "handle_t")?);
                    let _ = writeln!(
                        lowered,
                        "(void)type_bridge_plan_step_thing_value(p, {argument}.recording == p ? {argument}.binding : UINT32_MAX, &ids[{index}]);"
                    );
                }
                Parameter::Scalar(domain) => {
                    let domain = domain_name(*domain);
                    let _ = write!(parameters, ", tb_{domain}_t {argument}");
                    let _ = writeln!(
                        lowered,
                        "(void)type_bridge_plan_{domain}_step_value(p, {argument}, &ids[{index}]);"
                    );
                }
            }
        }
        let count = function.parameters.len();
        let domain = domain_name(function.result);
        let _ = writeln!(
            output,
            "/* The schema function {label} in a step expression; absent where it returns nothing. */
static inline tb_{domain}_t {plan}(type_bridge_plan_builder_t *p{parameters}) {{
uint32_t ids[{capacity}] = {{0u}};
{lowered}return type_bridge_plan_{domain}_step_function(p, &{token}, ids, {count}u);
}}",
            label = function.projection.id().label().as_str(),
            plan = generated_symbol(function.projection.target_name().as_str(), "plan")?,
            capacity = count.max(1),
            token = function_token_symbol(projection, function.projection.id())?,
        );
    }
    Ok(())
}

pub(super) fn render(
    output: &mut String,
    projection: &CProjection<'_>,
    prefix: &str,
) -> Result<(), Diagnostic> {
    let [add, preflight] = generated_alias_helper_symbols(prefix)?;
    let clear_step = format!(
        "status = {preflight}(inputs, count, out_step, sizeof(*out_step), NULL, 0u); if (status != TYPE_BRIDGE_STATUS_OK) return status;
memset(out_step, 0, sizeof(*out_step));"
    );
    let handle_step = format!(
        "type_bridge_generated_opaque_input_v1_t inputs[1]; size_t count = 0u; type_bridge_status_t status;
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_PLAN_BUILDER, p, 1u);
{clear_step}"
    );
    let opener = generated_symbol(prefix, "plan_open")?;
    output.push_str(
        "\n/* Statements of steps on a plan object. A handle names a binding of its
 * plan; where refines it in place. set, delete, insert and put give a
 * tb_step_t on that plan. Pass steps in order to type_bridge_database_read/write,
 * stage_step or plan_step_explain. A zero set_t member leaves its field
 * unchanged; tb_<domain>_none() clears it. Strings are borrowed for the call. */\n",
    );
    for model in models(projection).filter(|model| has_step_insert(model) && !has_values(model)) {
        let values = name(model, "values_t")?;
        let _ = writeln!(output, "typedef struct {values} {{");
        let mut members = BTreeSet::new();
        render_owned_members(output, projection, model, prefix, &mut members)?;
        roles::render_create_members(output, projection, model, prefix, &mut members)?;
        if members.is_empty() {
            output.push_str("unsigned char reserved;\n");
        }
        let _ = writeln!(output, "}} {values};");
    }
    for model in models(projection) {
        let handle = name(model, "handle_t")?;
        let token = model_token_symbol(projection, model.id())?;
        let opened = format!(
            "{{ type_bridge_byte_view_t opener = {{(const uint8_t *){opener:?}, {}}}; status = type_bridge_plan_builder_type_token(p, &{token}, opener, &type); }}",
            opener.len()
        );
        let emit_exact = has_subtypes(projection, model) && !model.declaration().is_abstract();
        let label = model.id().label().as_str();
        for (suffix, mode, comment) in [
            (
                "all",
                "SUBTYPES",
                format_args!("Every {label} thing, subtypes included."),
            ),
            (
                "exact",
                "EXACT",
                format_args!("Only things of exactly {label}."),
            ),
        ] {
            if suffix == "exact" && !emit_exact {
                continue;
            }
            let all = name(model, suffix)?;
            let _ = writeln!(output, "/* {comment} */
static inline type_bridge_status_t {all}(type_bridge_plan_builder_t *p, {handle} *out) {{
type_bridge_generated_opaque_input_v1_t inputs[1]; size_t count = 0u; type_bridge_status_t status; uint32_t type = 0u; {handle} h;
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_PLAN_BUILDER, p, 1u);
status = {preflight}(inputs, count, out, sizeof(*out), NULL, 0u); if (status != TYPE_BRIDGE_STATUS_OK) return status;
memset(out, 0, sizeof(*out)); if (p == NULL) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
memset(&h, 0, sizeof(h)); h.recording = p; h.model_ordinal = {token}.ordinal;
{opened}
if (status != TYPE_BRIDGE_STATUS_OK) return status;
status = type_bridge_plan_step_thing(p, TYPE_BRIDGE_PLAN_STEP_{mode}, type, &h.binding);
memcpy(out, &h, sizeof(h));
return status;
}}");
        }
        if let Some((index, field)) = key(projection, model) {
            let host = host_type(projection, field)?;
            let (fence, null_key) = if textual(projection, field)? {
                (
                    format!(
                        "const size_t key_size = key == NULL ? 0u : strlen(key) + 1u;
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_BYTES, key, key_size);"
                    ),
                    " || key_size == 0u",
                )
            } else {
                (String::new(), "")
            };
            for (suffix, mode, scope) in [
                ("get", "SUBTYPES", "including subtypes"),
                ("get_exact", "EXACT", "exactly this type"),
            ] {
                if suffix == "get_exact" && model.declaration().is_abstract() {
                    continue;
                }
                let get = name(model, suffix)?;
                let _ = writeln!(output, "/* Look up `key` on {label}, {scope}. */
static inline type_bridge_status_t {get}(type_bridge_plan_builder_t *p, {host} key, {handle} *out) {{
type_bridge_generated_opaque_input_v1_t inputs[2]; size_t count = 0u; type_bridge_status_t status; uint32_t type = 0u, value = 0u; {handle} h;
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_PLAN_BUILDER, p, 1u);
{fence}
status = {preflight}(inputs, count, out, sizeof(*out), NULL, 0u); if (status != TYPE_BRIDGE_STATUS_OK) return status;
memset(out, 0, sizeof(*out)); if (p == NULL{null_key}) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
memset(&h, 0, sizeof(h)); h.recording = p; h.model_ordinal = {token}.ordinal;
{opened}
if (status != TYPE_BRIDGE_STATUS_OK) return status;
{lowered} if (status != TYPE_BRIDGE_STATUS_OK) return status;
status = type_bridge_plan_step_thing_key(p, TYPE_BRIDGE_PLAN_STEP_{mode}, type, type_bridge_plan_builder_model_field(p, h.model_ordinal, {index}u), value, &h.binding);
memcpy(out, &h, sizeof(h));
return status;
}}", lowered = lower(projection, field, "key", "&value")?);
            }
            if !model.declaration().is_abstract() {
                let input = name(model, "plan_exact_view_t")?;
                let key = member(prefix, field)?;
                let get = name(model, "get")?;
                let from_view = name(model, "get_from_view")?;
                let _ = writeln!(output, "/* Match the current holder of the key on this model, including subtypes. */
static inline type_bridge_status_t {from_view}(type_bridge_plan_builder_t *p, const {input} *view, {handle} *out) {{
type_bridge_generated_opaque_input_v1_t inputs[2]; size_t count = 0u; type_bridge_status_t status;
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_PLAN_BUILDER, p, 1u);
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_BYTES, view, sizeof(*view));
status = {preflight}(inputs, count, out, sizeof(*out), NULL, 0u); if (status != TYPE_BRIDGE_STATUS_OK) return status;
if (view == NULL) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
return {get}(p, view->{key}, out);
}}");
            }
        }
        let where_ = name(model, "where")?;
        let _ = writeln!(output, "/* Refine `h` in place: the same thing, also satisfying `condition`. */
static inline type_bridge_status_t {where_}(type_bridge_plan_builder_t *p, {handle} *h, tb_cond_t condition) {{
if (p == NULL || h == NULL || h->recording != p) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
return type_bridge_plan_step_thing_and(p, h->binding, condition, &h->binding);
}}");
        let fields = model.query_tokens().fields();
        for (index, field) in fields.values().enumerate() {
            let getter = name(model, &format!("plan_{}", raw_member(prefix, field)?))?;
            let domain = domain(projection, field)?;
            let _ = writeln!(output, "static inline tb_{domain}_t {getter}(type_bridge_plan_builder_t *p, {handle} h) {{
return type_bridge_plan_{domain}_step_field(p, h.recording == p ? h.binding : UINT32_MAX, type_bridge_plan_builder_model_field(p, h.model_ordinal, {index}u));
}}");
        }
        let set = name(model, "set")?;
        let set_t = name(model, "set_t")?;
        let writable_fields: Vec<_> = fields
            .values()
            .enumerate()
            .filter(|(_, field)| writable(field))
            .collect();
        let capacity = writable_fields.len().max(1);
        let _ = writeln!(output, "/* Write the non-zero members of `values` on `h`, once per matched row. */
static inline type_bridge_status_t {set}(type_bridge_plan_builder_t *p, {handle} h, const {set_t} *values, tb_step_t *out_step) {{
uint32_t fields[{capacity}], ids[{capacity}]; size_t n = 0u; type_bridge_status_t status;
type_bridge_generated_opaque_input_v1_t inputs[{input_capacity}]; size_t count = 0u;
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_PLAN_BUILDER, p, 1u);
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_BYTES, values, sizeof(*values));", input_capacity = 2 + writable_fields.len());
        for (_, field) in &writable_fields {
            let member = member(prefix, field)?;
            let literal = format!("values->{member}._literal");
            let length = if textual(projection, field)? {
                format!("{literal}.length")
            } else if vector(projection, field)? {
                float_bytes(&literal)
            } else {
                continue;
            };
            let _ = writeln!(
                output,
                "if (values != NULL && values->{member}._value._kind == 1u) {add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_BYTES, {literal}.data, {length});"
            );
        }
        let _ = writeln!(
            output,
            "{clear_step}
if (p == NULL || h.recording != p || values == NULL) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;"
        );
        for (index, field) in &writable_fields {
            let member = member(prefix, field)?;
            let domain = domain(projection, field)?;
            let _ = writeln!(
                output,
                "if (values->{member}._value._kind != 0u) {{ fields[n] = type_bridge_plan_builder_model_field(p, h.model_ordinal, {index}u); if (values->{member}._value._kind == TYPE_BRIDGE_PLAN_VALUE_ABSENT) ids[n] = TYPE_BRIDGE_PLAN_STEP_NO_VALUE;
else {{ status = type_bridge_plan_{domain}_step_value(p, values->{member}, &ids[n]); if (status != TYPE_BRIDGE_STATUS_OK) return status; }} ++n; }}"
            );
        }
        let _ = writeln!(
            output,
            "return type_bridge_plan_step_set(p, h.binding, fields, ids, n, out_step);
}}"
        );
        let delete = name(model, "delete")?;
        let rows = name(model, "rows")?;
        let at = name(model, "at")?;
        let view = name(model, "plan_view_t")?;
        let _ = writeln!(output, "static inline type_bridge_status_t {delete}(type_bridge_plan_builder_t *p, {handle} h, tb_step_t *out_step) {{
{handle_step}
if (p == NULL || h.recording != p) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
return type_bridge_plan_step_delete(p, h.binding, out_step);
}}
/* `h` as a statement: rows of its model. */
static inline type_bridge_status_t {rows}(type_bridge_plan_builder_t *p, {handle} h, tb_step_t *out_step) {{
{handle_step}
if (p == NULL || h.recording != p) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
return type_bridge_plan_step_of(p, h.binding, out_step);
}}
/* The model in `column` of `row`, NULL where an optional column is absent;
 * the view and its spans borrow `rows`. */
static inline type_bridge_status_t {at}(const type_bridge_rows_result_t *rows, size_t row, size_t column, const {view} **out, type_bridge_execution_diagnostics_t **diagnostics) {{ return type_bridge_rows_result_model_view(rows, row, column, &{token}, (const void **)out, diagnostics); }}
/* The `index`-th model of a collected cell, in IID order
 * (type_bridge_rows_result_collect_count gives how many). */
static inline type_bridge_status_t {collect_at}(const type_bridge_rows_result_t *rows, size_t row, size_t column, size_t index, const {view} **out, type_bridge_execution_diagnostics_t **diagnostics) {{ return type_bridge_rows_result_collect_view(rows, row, column, index, &{token}, (const void **)out, diagnostics); }}", collect_at = name(model, "collect_at")?);
        render_view_to_json(output, projection, model)?;
        if has_json_fields(model) {
            render_values_from_json(output, projection, model, prefix)?;
        }
        if has_step_insert(model) {
            for put in [Create::Insert, Create::Put, Create::PutExact] {
                render_create(output, projection, model, prefix, &opened, put)?;
                if model.id().kind() == TypeKind::Relation {
                    render_json_write(output, projection, model, prefix, &opened, put)?;
                }
                if has_step_bulk(model) {
                    render_bulk(output, projection, model, prefix, &opened, put)?;
                }
            }
        }
        render_links(output, projection, model, prefix, &handle_step)?;
    }
    render_functions(output, projection, prefix)
}

/// `<m>_view_to_json`: a read model printed as TypeDB's `fetch { $x.* }`
/// prints it, by the core's dumper.
fn render_view_to_json(
    output: &mut String,
    projection: &CProjection<'_>,
    model: &ModelProjection,
) -> Result<(), Diagnostic> {
    let function = name(model, "view_to_json")?;
    let view = name(model, "plan_view_t")?;
    let token = model_token_symbol(projection, model.id())?;
    let _ = writeln!(output, "/* Print the {label} behind `view` ({at} or {collect_at} on `rows`) as TypeDB's
 * fetch {{ $x.* }} prints it. The caller owns *out_json, which outlives `rows`:
 * close it with type_bridge_canonical_bytes_close. */
static inline type_bridge_status_t {function}(const type_bridge_rows_result_t *rows, const {view} *view, type_bridge_canonical_bytes_t **out_json, type_bridge_execution_diagnostics_t **diagnostics) {{ return type_bridge_rows_result_view_json(rows, &{token}, view, out_json, diagnostics); }}",
        label = model.id().label().as_str(),
        at = name(model, "at")?,
        collect_at = name(model, "collect_at")?,
    );
    Ok(())
}

/// `<m>_values_from_json`: the values struct filled from fetch JSON by the
/// core's loader, which checks every schema rule; the struct borrows the
/// loaded record's strings and vectors.
fn render_values_from_json(
    output: &mut String,
    projection: &CProjection<'_>,
    model: &ModelProjection,
    prefix: &str,
) -> Result<(), Diagnostic> {
    let [add, preflight] = generated_alias_helper_symbols(prefix)?;
    let function = name(model, "values_from_json")?;
    let values = name(model, "values_t")?;
    let token = model_token_symbol(projection, model.id())?;
    let label = model.id().label().as_str();
    let _ = writeln!(output, "/* Fill `out` from `json`, the JSON TypeDB's fetch {{ $x.* }} prints for one
 * {label}, through the core loader: a document that breaks a schema rule is
 * refused here with the core's code, before anything is sent. `json` is
 * borrowed for the call. On success *out_record owns the arrays, strings
 * and vectors in `out`. Close it with type_bridge_record_json_close after the last use
 * of `out` (put and insert copy what they read). */
static inline type_bridge_status_t {function}(const type_bridge_schema_package_t *package, type_bridge_byte_view_t json, {values} *out, type_bridge_record_json_t **out_record, type_bridge_execution_diagnostics_t **diagnostics) {{
type_bridge_generated_opaque_input_v1_t inputs[2]; size_t count = 0u; type_bridge_status_t status; bool present = false;
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_SCHEMA_PACKAGE, package, 1u);
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_BYTES, json.data, json.length);
if (out == NULL) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
status = {preflight}(inputs, count, out, sizeof(*out), out_record, out_record == NULL ? 0u : sizeof(*out_record)); if (status != TYPE_BRIDGE_STATUS_OK) return status;
status = {preflight}(inputs, count, out, sizeof(*out), diagnostics, diagnostics == NULL ? 0u : sizeof(*diagnostics)); if (status != TYPE_BRIDGE_STATUS_OK) return status;
memset(out, 0, sizeof(*out));
status = type_bridge_record_json_load_v1(package, &{token}, json, out_record, diagnostics);
if (status != TYPE_BRIDGE_STATUS_OK) return status;");
    for create in model.create().fields() {
        let field = &model.query_tokens().fields()[create.token()];
        let member = member(prefix, field)?;
        let reader = match field_domain(projection, field)? {
            ValueTypeTag::Long => "integer_64",
            ValueTypeTag::Double => "double_64",
            ValueTypeTag::Boolean => "bool",
            ValueTypeTag::Vector { .. } => {
                output.push_str("/* The float view also borrows from *out_record. */\n");
                "vector"
            }
            _ => "text",
        };
        let field_token = field_token_symbol(projection, model.id(), create.token())?;
        if create.multiplicity().container() == ProjectedContainer::Sequence {
            let _ = writeln!(
                output,
                "status = type_bridge_record_json_{reader}_sequence(*out_record, &{field_token}, &out->{member}_count, &out->{member}, diagnostics); if (status != TYPE_BRIDGE_STATUS_OK) goto failed;"
            );
            continue;
        }
        let _ = writeln!(
            output,
            "status = type_bridge_record_json_{reader}(*out_record, &{field_token}, &present, &out->{member}, diagnostics); if (status != TYPE_BRIDGE_STATUS_OK) goto failed;"
        );
        if !create.multiplicity().required() {
            let _ = writeln!(output, "out->has_{member} = present;");
        }
    }
    let _ = writeln!(output, "(void)present;\nreturn TYPE_BRIDGE_STATUS_OK;");
    // A model without fields has no reader that can fail.
    if !model.create().fields().is_empty() {
        let _ = writeln!(
            output,
            "failed:
type_bridge_record_json_close(out_record); memset(out, 0, sizeof(*out));
return status;"
        );
    }
    let _ = writeln!(output, "}}");
    Ok(())
}

/// `<rel>_link_<role>` and `<rel>_unlink_<role>`: one player in one role of
/// `h`, once per matched row.
fn render_links(
    output: &mut String,
    projection: &RuntimeProjection,
    model: &ModelProjection,
    prefix: &str,
    handle_step: &str,
) -> Result<(), Diagnostic> {
    let handle = name(model, "handle_t")?;
    for (index, role) in roles::roles(model) {
        let member = roles::escaped_member(prefix, role.target_name())?;
        let bound = |role_use| -> Result<(String, String), Diagnostic> {
            let carrier = roles::carrier(projection, model, role, prefix, role_use)?;
            let (player, accepted) =
                roles::player_handle(projection, role, prefix, "player", role_use)?;
            let linked =
                format!("{player}.recording == p && ({accepted}) ? {player}.binding : UINT32_MAX");
            Ok((carrier, linked))
        };
        let links = name(model, &format!("links_{member}"))?;
        // TypeDB narrows a condition's abstract player to the descendants
        // that play the role, but refuses it in a write unless they all do.
        let (carrier, linked) = bound(RoleUse::Condition)?;
        let _ = writeln!(output, "/* `h` links `player` in this role. */
static inline tb_cond_t {links}(type_bridge_plan_builder_t *p, {handle} h, {carrier} player) {{
uint32_t binding = {linked};
return type_bridge_plan_step_links(p, h.recording == p ? h.binding : UINT32_MAX, type_bridge_plan_builder_model_role(p, h.model_ordinal, {index}u), binding);
}}");
        let (carrier, linked) = bound(RoleUse::Write)?;
        for (verb, unlink) in [("link", 0), ("unlink", 1)] {
            let function = name(model, &format!("{verb}_{member}"))?;
            let _ = writeln!(output, "static inline type_bridge_status_t {function}(type_bridge_plan_builder_t *p, {handle} h, {carrier} player, tb_step_t *out_step) {{
{handle_step}
if (p == NULL || h.recording != p) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
uint32_t binding = {linked};
if (binding == UINT32_MAX) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
return type_bridge_plan_step_link(p, h.binding, type_bridge_plan_builder_model_role(p, h.model_ordinal, {index}u), binding, {unlink}u, out_step);
}}");
        }
    }
    Ok(())
}

/// Fence the strings the generated write will borrow before it clears its
/// outputs; a multi-valued field's strings are fenced by `sequence_text_inputs`.
fn create_text_inputs(
    projection: &RuntimeProjection,
    model: &ModelProjection,
    prefix: &str,
    add: &str,
    row: &str,
) -> Result<String, Diagnostic> {
    let mut inputs = String::new();
    for create_field in value_fields(model) {
        let field = &model.query_tokens().fields()[create_field.token()];
        let member = member(prefix, field)?;
        if create_field.multiplicity().container() == ProjectedContainer::Sequence {
            continue;
        }
        let present = if create_field.multiplicity().required() {
            "true".to_owned()
        } else {
            format!("{row}has_{member}")
        };
        if vector(projection, field)? {
            let view = format!("{row}{member}");
            let _ = writeln!(
                inputs,
                "if ({present}) {add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_BYTES, {view}.data, {});",
                float_bytes(&view)
            );
            continue;
        }
        if !textual(projection, field)? {
            continue;
        }
        let _ = writeln!(
            inputs,
            "if ({present}) {{ if ({row}{member} == NULL) valid_input = false;
else {add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_BYTES, {row}{member}, strlen({row}{member}) + 1u); }}"
        );
    }
    Ok(inputs)
}

#[derive(Clone, Copy)]
enum Create {
    Insert,
    Put,
    PutExact,
}

impl Create {
    fn operation(self) -> (&'static str, u8) {
        match self {
            Self::Insert => ("insert", 0),
            Self::Put => ("put", 1),
            Self::PutExact => ("put_exact", 2),
        }
    }
}

fn render_json_write(
    output: &mut String,
    projection: &CProjection<'_>,
    model: &ModelProjection,
    prefix: &str,
    opened: &str,
    put: Create,
) -> Result<(), Diagnostic> {
    let [add, preflight] = generated_alias_helper_symbols(prefix)?;
    let (suffix, mode) = put.operation();
    let token = model_token_symbol(projection, model.id())?;
    let handle = name(model, "handle_t")?;
    for many in [false, true] {
        if many && !json_rows(model) {
            continue;
        }
        let (function, param, format, out, copy) = if many {
            (
                name(model, &format!("{suffix}_many_json"))?,
                String::new(),
                "an array of JSON records",
                "NULL, 0u",
                "",
            )
        } else {
            (
                name(model, &format!("{suffix}_json"))?,
                format!(", {handle} *out_created"),
                "one JSON record",
                "out_created, out_created == NULL ? 0u : sizeof(*out_created)",
                "if (status == TYPE_BRIDGE_STATUS_OK && out_created != NULL) memcpy(out_created, &h, sizeof(h));",
            )
        };
        let bulk = u8::from(many);
        let _ = writeln!(output, "/* Record {format}. Each player is a key object. The plan copies the input. */
static inline type_bridge_status_t {function}(type_bridge_plan_builder_t *p, type_bridge_byte_view_t json, tb_step_t *out_step{param}) {{
type_bridge_generated_opaque_input_v1_t inputs[2]; size_t count = 0u; type_bridge_status_t status; uint32_t type = 0u; {handle} h;
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_PLAN_BUILDER, p, 1u);
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_BYTES, json.data, json.length);
status = {preflight}(inputs, count, out_step, sizeof(*out_step), {out}); if (status != TYPE_BRIDGE_STATUS_OK) return status;
if (p == NULL || out_step == NULL || (json.length != 0u && json.data == NULL)) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
memset(&h, 0, sizeof(h)); h.recording = p; h.model_ordinal = {token}.ordinal;
{opened}
if (status != TYPE_BRIDGE_STATUS_OK) return status;
status = type_bridge_plan_step_record_json(p, type, {mode}u, {bulk}u, json, out_step, &h.binding);
{copy}
return status;
}}");
    }
    Ok(())
}

fn render_create(
    output: &mut String,
    projection: &CProjection<'_>,
    model: &ModelProjection,
    prefix: &str,
    opened: &str,
    put: Create,
) -> Result<(), Diagnostic> {
    let [add, preflight] = generated_alias_helper_symbols(prefix)?;
    let handle = name(model, "handle_t")?;
    let values = name(model, "values_t")?;
    let token = model_token_symbol(projection, model.id())?;
    let comment = match put {
        Create::Insert => {
            "Insert one thing from `values`. Pass `out_created` to use it in later steps."
        }
        Create::Put => "Match this type or a subtype before inserting.",
        Create::PutExact => "Match exactly this type before inserting.",
    };
    let (suffix, put) = put.operation();
    let function = name(model, suffix)?;
    let fields = model.query_tokens().fields();
    let create_fields: Vec<_> = value_fields(model).collect();
    let create_roles = create_roles(model);
    let is_sequence = |container| container == ProjectedContainer::Sequence;
    // The members holding arrays, by struct member name.
    let mut sequence_fields = Vec::new();
    for create_field in &create_fields {
        if is_sequence(create_field.multiplicity().container()) {
            sequence_fields.push(member(prefix, &fields[create_field.token()])?);
        }
    }
    let mut sequence_roles = Vec::new();
    for (_, role) in &create_roles {
        if is_sequence(role.multiplicity().container()) {
            sequence_roles.push(roles::escaped_member(prefix, role.target_name())?);
        }
    }
    let single_fields = create_fields.len() - sequence_fields.len();
    let single_roles = create_roles.len() - sequence_roles.len();
    let dynamic = !sequence_fields.is_empty() || !sequence_roles.is_empty();
    let arrays = if dynamic {
        "uint32_t *fields = NULL, *ids = NULL, *roles = NULL, *players = NULL;".to_owned()
    } else {
        let field_capacity = create_fields.len().max(1);
        let role_capacity = create_roles.len().max(1);
        format!(
            "uint32_t fields[{field_capacity}], ids[{field_capacity}], roles[{role_capacity}], players[{role_capacity}];"
        )
    };
    let capacity = 2 + create_fields.len() + sequence_roles.len();
    let _ = writeln!(output, "/* {comment} */\nstatic inline type_bridge_status_t {function}(type_bridge_plan_builder_t *p, const {values} *values, tb_step_t *out_step, {handle} *out_created) {{
type_bridge_generated_opaque_input_v1_t inputs[{capacity}]; size_t count = 0u; type_bridge_status_t status; uint32_t type = 0u;
{arrays} size_t n = 0u, r = 0u; {handle} h; bool valid_input = true;
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_PLAN_BUILDER, p, 1u);
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_BYTES, values, sizeof(*values));
if (values != NULL) {{");
    output.push_str(&create_text_inputs(
        projection, model, prefix, &add, "values->",
    )?);
    // An array is fenced whole; its strings and vectors one by one below.
    for member in sequence_fields.iter().chain(&sequence_roles) {
        let _ = writeln!(output, "if (values->{member}_count > SIZE_MAX / sizeof(*values->{member}) || (values->{member}_count != 0u && values->{member} == NULL)) valid_input = false;
else if (values->{member}_count != 0u) {add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_BYTES, values->{member}, values->{member}_count * sizeof(*values->{member}));");
    }
    let _ = writeln!(output, "}}
status = {preflight}(inputs, count, out_step, out_step == NULL ? 0u : sizeof(*out_step), out_created, out_created == NULL ? 0u : sizeof(*out_created)); if (status != TYPE_BRIDGE_STATUS_OK) return status;");
    for create_field in &create_fields {
        if !is_sequence(create_field.multiplicity().container()) {
            continue;
        }
        let field = &fields[create_field.token()];
        let member = member(prefix, field)?;
        let element = format!("values->{member}[index]");
        let fence = if vector(projection, field)? {
            format!(
                "{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_BYTES, {element}.data, {});",
                float_bytes(&element)
            )
        } else if textual(projection, field)? {
            format!(
                "if ({element} == NULL) valid_input = false; else {add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_BYTES, {element}, strlen({element}) + 1u);"
            )
        } else {
            continue;
        };
        let _ = writeln!(output, "if (values != NULL && valid_input) {{ size_t index; for (index = 0u; index < values->{member}_count; ++index) {{ count = 0u; {fence}
if (count != 0u) {{ status = {preflight}(inputs, count, out_step, out_step == NULL ? 0u : sizeof(*out_step), out_created, out_created == NULL ? 0u : sizeof(*out_created)); if (status != TYPE_BRIDGE_STATUS_OK) return status; }} }} }}");
    }
    let _ = writeln!(output, "if (out_step != NULL) memset(out_step, 0, sizeof(*out_step));
if (out_created != NULL) memset(out_created, 0, sizeof(*out_created));
if (p == NULL || values == NULL || out_step == NULL || !valid_input) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;");
    let frees = if dynamic {
        let _ = writeln!(
            output,
            "{{ size_t field_total = {single_fields}u, player_total = {single_roles}u;"
        );
        for (members, total) in [
            (&sequence_fields, "field_total"),
            (&sequence_roles, "player_total"),
        ] {
            for member in members {
                let _ = writeln!(
                    output,
                    "if (values->{member}_count > SIZE_MAX / sizeof(uint32_t) - {total}) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;\n{total} += values->{member}_count;"
                );
            }
        }
        output.push_str("fields = (uint32_t *)malloc((field_total == 0u ? 1u : field_total) * sizeof(uint32_t)); ids = (uint32_t *)malloc((field_total == 0u ? 1u : field_total) * sizeof(uint32_t));
roles = (uint32_t *)malloc((player_total == 0u ? 1u : player_total) * sizeof(uint32_t)); players = (uint32_t *)malloc((player_total == 0u ? 1u : player_total) * sizeof(uint32_t)); }
if (fields == NULL || ids == NULL || roles == NULL || players == NULL) { free(fields); free(ids); free(roles); free(players); return TYPE_BRIDGE_STATUS_RESOURCE_LIMIT; }\n");
        "free(fields); free(ids); free(roles); free(players);\n"
    } else {
        ""
    };
    let _ = writeln!(
        output,
        "memset(&h, 0, sizeof(h)); h.recording = p; h.model_ordinal = {token}.ordinal;
do {{
{opened}
if (status != TYPE_BRIDGE_STATUS_OK) break;"
    );
    for create_field in &create_fields {
        let field = &fields[create_field.token()];
        let member = member(prefix, field)?;
        let index = fields
            .keys()
            .position(|id| id == create_field.token())
            .expect("create field is a query token");
        if is_sequence(create_field.multiplicity().container()) {
            let lowered = lower(
                projection,
                field,
                &format!("values->{member}[index]"),
                "&ids[n]",
            )?;
            let _ = writeln!(
                output,
                "{{ size_t index; for (index = 0u; index < values->{member}_count; ++index) {{ fields[n] = type_bridge_plan_builder_model_field(p, h.model_ordinal, {index}u); {lowered} if (status != TYPE_BRIDGE_STATUS_OK) break; ++n; }} }}
if (status != TYPE_BRIDGE_STATUS_OK) break;"
            );
            continue;
        }
        let present = if create_field.multiplicity().required() {
            "true".to_owned()
        } else {
            format!("values->has_{member}")
        };
        let lowered = lower(projection, field, &format!("values->{member}"), "&ids[n]")?;
        let _ = writeln!(
            output,
            "if ({present}) {{ fields[n] = type_bridge_plan_builder_model_field(p, h.model_ordinal, {index}u); {lowered} if (status != TYPE_BRIDGE_STATUS_OK) break; ++n; }}"
        );
    }
    for (index, role) in &create_roles {
        let member = roles::escaped_member(prefix, role.target_name())?;
        let sequence = is_sequence(role.multiplicity().container());
        let value = if sequence {
            format!("values->{member}[slot]")
        } else {
            format!("values->{member}")
        };
        let (player, accepted) =
            roles::player_handle(projection, role, prefix, &value, RoleUse::Write)?;
        let assign = format!("if ({player}.recording != NULL) {{
            if ({player}.recording != p || !({accepted})) {{ status = TYPE_BRIDGE_STATUS_INVALID_ARGUMENT; break; }}
            roles[r] = type_bridge_plan_builder_model_role(p, h.model_ordinal, {index}u); players[r] = {player}.binding; ++r; }}");
        if sequence {
            let _ = writeln!(output, "{{ size_t slot; for (slot = 0u; slot < values->{member}_count; ++slot) {{ {assign} }} }}
if (status != TYPE_BRIDGE_STATUS_OK) break;");
        } else {
            let _ = writeln!(output, "{assign}");
        }
    }
    let _ = writeln!(output, "(void)r;
status = type_bridge_plan_step_insert(p, type, {put}u, fields, ids, n, roles, players, r, out_step, &h.binding);
}} while (0);
{frees}if (status == TYPE_BRIDGE_STATUS_OK && out_created != NULL) memcpy(out_created, &h, sizeof(h));
return status;
}}");
    Ok(())
}

/// The rows ABI borrows a rectangular array of ids; the plan owns the values.
fn render_bulk(
    output: &mut String,
    projection: &CProjection<'_>,
    model: &ModelProjection,
    prefix: &str,
    opened: &str,
    put: Create,
) -> Result<(), Diagnostic> {
    let [add, preflight] = generated_alias_helper_symbols(prefix)?;
    let (suffix, put) = put.operation();
    let function = name(model, &format!("{suffix}_many"))?;
    let values = name(model, "values_t")?;
    let token = model_token_symbol(projection, model.id())?;
    let fields = model.query_tokens().fields();
    let width = value_fields(model).count();
    let text_inputs = create_text_inputs(projection, model, prefix, &add, "rows[i].")?;
    let capacity = width.max(2);
    let _ = writeln!(output, "static inline type_bridge_status_t {function}(type_bridge_plan_builder_t *p, const {values} *rows, size_t n, tb_step_t *out_step) {{
type_bridge_generated_opaque_input_v1_t inputs[{capacity}]; size_t count = 0u; type_bridge_status_t status; uint32_t type = 0u;
bool valid_input = true; const bool valid_count = n <= SIZE_MAX / sizeof(*rows);
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_PLAN_BUILDER, p, 1u);
{add}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_BYTES, rows, valid_count ? n * sizeof(*rows) : sizeof(*rows));
status = {preflight}(inputs, count, out_step, sizeof(*out_step), NULL, 0u); if (status != TYPE_BRIDGE_STATUS_OK) return status;");
    if !text_inputs.is_empty() {
        let _ = writeln!(output, "if (rows != NULL && valid_count) for (size_t i = 0u; i < n; ++i) {{
count = 0u;
{text_inputs}if (count != 0u) {{
status = {preflight}(inputs, count, out_step, sizeof(*out_step), NULL, 0u); if (status != TYPE_BRIDGE_STATUS_OK) return status;
}}
}}");
    }
    let _ = writeln!(output, "memset(out_step, 0, sizeof(*out_step));
if (p == NULL || (rows == NULL && n != 0u) || !valid_count || !valid_input) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;
{opened}
if (status != TYPE_BRIDGE_STATUS_OK) return status;");
    // Each row's player handles, as the single insert takes them.
    let create_roles = create_roles(model);
    let seats = create_roles.len();
    let _ = writeln!(
        output,
        "uint32_t fields[{}], roles[{}]; uint32_t *ids = NULL, *players = NULL;
if (n > SIZE_MAX / ({}u * sizeof(uint32_t))) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;",
        width.max(1),
        seats.max(1),
        width.max(seats).max(1),
    );
    if width != 0 {
        let _ = writeln!(
            output,
            "if (n != 0u && (ids = (uint32_t *)malloc(n * {width}u * sizeof(uint32_t))) == NULL) return TYPE_BRIDGE_STATUS_RESOURCE_LIMIT;"
        );
    }
    if seats != 0 {
        let _ = writeln!(
            output,
            "if (n != 0u && (players = (uint32_t *)malloc(n * {seats}u * sizeof(uint32_t))) == NULL) {{ free(ids); return TYPE_BRIDGE_STATUS_RESOURCE_LIMIT; }}"
        );
    }
    let mut cells = String::new();
    for (column, create) in value_fields(model).enumerate() {
        let index = fields
            .keys()
            .position(|id| id == create.token())
            .expect("create field is a query token");
        let field = &fields[create.token()];
        let member = member(prefix, field)?;
        let _ = writeln!(
            output,
            "fields[{column}] = type_bridge_plan_builder_model_field(p, {token}.ordinal, {index}u);"
        );
        let host = format!("rows[i].{member}");
        let id = format!("ids[i * {width}u + {column}u]");
        if !create.multiplicity().required() {
            let _ = writeln!(
                cells,
                "if (!rows[i].has_{member}) {{ {id} = TYPE_BRIDGE_PLAN_STEP_NO_VALUE; }} else {{"
            );
        }
        let _ = writeln!(
            cells,
            "{} if (status != TYPE_BRIDGE_STATUS_OK) break;",
            lower(projection, field, &host, &format!("&{id}"))?
        );
        if !create.multiplicity().required() {
            cells.push_str("}\n");
        }
    }
    for (seat, (index, role)) in create_roles.iter().enumerate() {
        let member = roles::escaped_member(prefix, role.target_name())?;
        let (player, accepted) = roles::player_handle(
            projection,
            role,
            prefix,
            &format!("rows[i].{member}"),
            RoleUse::Write,
        )?;
        let _ = writeln!(
            output,
            "roles[{seat}] = type_bridge_plan_builder_model_role(p, {token}.ordinal, {index}u);"
        );
        let _ = writeln!(
            cells,
            "if ({player}.recording == NULL) {{ players[i * {seats}u + {seat}u] = TYPE_BRIDGE_PLAN_STEP_NO_VALUE; }}
else if ({player}.recording != p || !({accepted})) {{ status = TYPE_BRIDGE_STATUS_INVALID_ARGUMENT; break; }}
else {{ players[i * {seats}u + {seat}u] = {player}.binding; }}"
        );
    }
    let _ = writeln!(output, "for (size_t i = 0u; i < n; ++i) {{
{cells}if (status != TYPE_BRIDGE_STATUS_OK) break;
}}
if (status == TYPE_BRIDGE_STATUS_OK) status = type_bridge_plan_step_insert_rows(p, type, {put}u, fields, {width}u, ids, roles, {seats}u, players, n, out_step);
free(ids); free(players);
return status;
}}");
    Ok(())
}
