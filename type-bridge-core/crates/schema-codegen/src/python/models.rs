//! Emit the model-only family beside the manager-facing package root.
use super::*;

const MODEL_SPLIT: usize = 10;
const ATTRIBUTES_PER_MODULE: usize = 100;

/// Python names shared by model fields, Pydantic's public API and the
/// generated step class/binding surface. Reserve them before emitting either
/// family of descriptors so adding a method cannot rename a schema field.
const MODEL_MEMBER_RESERVED_NAMES: &[&str] = &[
    "all",
    "collect",
    "construct",
    "copy",
    "count",
    "cross",
    "decode_create",
    "decode_reference",
    "decode_snapshot",
    "delete",
    "deleted",
    "dict",
    "encode_create",
    "encode_reference",
    "encode_snapshot",
    "exact",
    "exists",
    "explain",
    "first",
    "from_orm",
    "get",
    "group_by",
    "iid",
    "insert",
    "is_",
    "json",
    "limit",
    "link",
    "offset",
    "one",
    "optional",
    "parse_file",
    "parse_obj",
    "parse_raw",
    "put",
    "reduce",
    "replace_player",
    "runtime_values",
    "schema",
    "schema_extra",
    "schema_json",
    "select",
    "set",
    "sort",
    "subtypes",
    "unlink",
    "update_forward_refs",
    "validate",
    "where",
];

fn member_name(raw: &str, occupied: &BTreeSet<&str>) -> String {
    // Runtime/Pydantic names apply only to this family. Leave the legacy
    // projection (and therefore its record and query fingerprints) untouched.
    let mut name = if raw.starts_with('_') || raw.starts_with("model_") {
        format!("field_{raw}")
    } else if MODEL_MEMBER_RESERVED_NAMES.contains(&raw) {
        format!("{raw}_")
    } else {
        return raw.to_owned();
    };
    while occupied.contains(name.as_str()) {
        name.push('_');
    }
    name
}

// Allocate against the entire projection so an inherited member keeps its
// spelling when a subtype also declares the candidate escaped name.
fn occupied_names(projection: &RuntimeProjection) -> BTreeSet<&str> {
    projection
        .models()
        .values()
        .flat_map(|model| {
            model
                .query_tokens()
                .fields()
                .values()
                .map(|t| t.target_name().as_str())
                .chain(
                    model
                        .query_tokens()
                        .roles()
                        .values()
                        .map(|t| t.target_name().as_str()),
                )
        })
        .collect()
}

pub(crate) fn member_escapes(
    projection: &RuntimeProjection,
) -> Vec<type_bridge_schema::MemberEscape> {
    let occupied = occupied_names(projection);
    let mut notices = Vec::new();
    for m in projection.models().values() {
        let members = m
            .query_tokens()
            .fields()
            .iter()
            .map(|(id, t)| (id.attribute().label().as_str(), t.target_name().as_str()))
            .chain(
                m.query_tokens()
                    .roles()
                    .iter()
                    .map(|(id, t)| (id.label().as_str(), t.target_name().as_str())),
            );
        for (label, raw) in members {
            let projected = member_name(raw, &occupied);
            if projected != raw {
                notices.push(type_bridge_schema::MemberEscape {
                    target: type_bridge_contract::projection::BindingTarget::Python,
                    owner: format!("models.{}", m.target_name().as_str()),
                    label: label.into(),
                    projected,
                });
            }
        }
    }
    notices
}

fn shape(base: &str, m: ProjectedMultiplicity) -> String {
    match (m.container(), m.required()) {
        (ProjectedContainer::Sequence, _) => format!("list[{base}]"),
        (_, false) => format!("{base} | None"),
        _ => base.to_owned(),
    }
}

fn card(m: ProjectedMultiplicity) -> String {
    let c = m.cardinality();
    format!(
        "_tb.Card({}, {})",
        c.min(),
        c.max().map_or_else(|| "None".into(), |n| n.to_string())
    )
}

fn attr_base(tag: ValueTypeTag) -> &'static str {
    match tag {
        ValueTypeTag::String => "String",
        ValueTypeTag::Boolean => "Boolean",
        ValueTypeTag::Long => "Integer",
        ValueTypeTag::Double => "Double",
        ValueTypeTag::Decimal => "Decimal",
        ValueTypeTag::Date => "Date",
        ValueTypeTag::DateTime => "DateTime",
        ValueTypeTag::DateTimeTz => "DateTimeTZ",
        ValueTypeTag::Duration => "Duration",
    }
}

fn input(tag: ValueTypeTag) -> String {
    scalar_input_type(tag)
        .split(" | ")
        .map(|ty| match ty {
            "date" => "_date",
            "datetime" => "_datetime",
            "timedelta" => "_timedelta",
            "Decimal" => "_Decimal",
            s => s,
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

struct Module<'a> {
    projection: &'a RuntimeProjection,
    owners: &'a BTreeMap<String, String>,
    module: &'a str,
    occupied: &'a BTreeSet<&'a str>,
    deps: BTreeSet<String>,
    seen: BTreeSet<String>,
    code: String,
    stub: bool,
}

impl Module<'_> {
    fn use_name(&mut self, name: &str) {
        if self.owners[name] != self.module {
            self.deps.insert(name.to_owned());
        }
    }

    fn emit_model(&mut self, m: &ModelProjection, reference: bool) -> Result<(), Diagnostic> {
        let proj = self.projection;
        let (name, base) = if reference {
            let Some(name) = m.reference_read().target_name() else {
                return Ok(());
            };
            let base = m
                .declaration()
                .parent()
                .and_then(|id| proj.models()[id].reference_read().target_name())
                .map_or("_tb.Reference", |s| s.as_str());
            (name.as_str(), base.to_string())
        } else {
            let base = if let Some(parent) = m.declaration().parent() {
                proj.models()[parent].target_name().as_str().to_string()
            } else {
                match m.id().kind() {
                    TypeKind::Entity => "_tb.Entity".into(),
                    TypeKind::Relation => "_tb.Relation".into(),
                    TypeKind::Attribute => format!(
                        "_tb.{}",
                        attr_base(
                            m.declaration()
                                .value_type()
                                .ok_or_else(|| facet_error("attribute domain missing"))?
                        )
                    ),
                    TypeKind::Struct => return Err(facet_error("unexpected struct model")),
                }
            };
            (m.target_name().as_str(), base)
        };
        if !base.starts_with("_tb.") {
            self.use_name(&base);
        }
        let mut body = String::new();
        if !self.stub {
            writeln!(
                body,
                "    __type_id__ = {}",
                python_string(
                    &String::from_utf8(to_canonical_json(m.id())?).expect("canonical UTF-8")
                )?
            )
            .unwrap();
        }
        let mut aliases = BTreeMap::new();
        if let Some(tag) = m.declaration().value_type() {
            if self.stub {
                writeln!(
                    body,
                    "    def __init__(self, value: {}, /) -> None: ...",
                    input(tag)
                )
                .unwrap();
            }
        } else {
            for (id, f) in m.query_tokens().fields() {
                if reference && !m.reference_read().key_fields().contains(id) {
                    continue;
                }
                let raw = f.target_name().as_str();
                let escaped = member_name(raw, self.occupied);
                if escaped != raw {
                    aliases.insert(raw, escaped.clone());
                }
                if let Some(parent) = m.declaration().parent() {
                    let parent = &proj.models()[parent];
                    if parent
                        .query_tokens()
                        .fields()
                        .iter()
                        .any(|(pid, inherited)| {
                            pid.attribute() == id.attribute()
                                && inherited.target_name() == f.target_name()
                                && inherited.multiplicity() == f.multiplicity()
                                && inherited.is_key() == f.is_key()
                                && (!reference
                                    || parent.reference_read().key_fields().contains(pid))
                        })
                    {
                        continue;
                    }
                }
                let attr = &proj.models()
                    [&TypeId::new(TypeKind::Attribute, id.attribute().label().as_str())?];
                let a = attr.target_name().as_str();
                self.use_name(a);
                let m = f.multiplicity();
                let read = shape(a, m);
                let input = shape(
                    &format!(
                        "{a} | {}",
                        input(
                            attr.declaration()
                                .value_type()
                                .ok_or_else(|| facet_error("attribute domain missing"))?
                        )
                    ),
                    m,
                );
                if self.stub {
                    writeln!(
                        body,
                        "    {escaped}: _tb.FieldDescriptor[{read}, {input}, {a}]{}",
                        if m.required() { "" } else { " = ..." }
                    )
                    .unwrap();
                } else {
                    let default = if f.is_key() {
                        " = _tb.Flag(_tb.Key)".to_owned()
                    } else if m.container() == ProjectedContainer::Sequence {
                        format!(" = _tb.Flag({})", card(m))
                    } else if m.required() {
                        String::new()
                    } else {
                        " = None".into()
                    };
                    let hint = if default.contains("_tb.Flag(") {
                        "  # pyright: ignore[reportAssignmentType]"
                    } else {
                        ""
                    };
                    writeln!(body, "    {escaped}: {read}{default}{hint}").unwrap();
                }
            }
            if !reference && let Some(parent) = m.declaration().parent() {
                let parent = &proj.models()[parent];
                for inherited in parent.query_tokens().roles().values() {
                    let raw = inherited.target_name().as_str();
                    if !m
                        .query_tokens()
                        .roles()
                        .values()
                        .any(|r| r.target_name().as_str() == raw)
                    {
                        let escaped = member_name(raw, self.occupied);
                        writeln!(body,"    {escaped}: _ClassVar[None] = None  # pyright: ignore[reportIncompatibleVariableOverride]").unwrap();
                    }
                }
            }
            if !reference {
                for (id, token) in m.query_tokens().roles() {
                    let raw = token.target_name().as_str();
                    let escaped = member_name(raw, self.occupied);
                    if raw != escaped {
                        aliases.insert(raw, escaped.clone());
                    }
                    if let Some(parent) = m.declaration().parent() {
                        let parent = &proj.models()[parent];
                        if parent
                            .query_tokens()
                            .roles()
                            .get(id)
                            .is_some_and(|inherited| {
                                inherited.target_name() == token.target_name()
                                    && inherited.multiplicity() == token.multiplicity()
                                    && inherited.accepted_players() == token.accepted_players()
                            })
                            && parent.complete_read().roles().get(id)
                                == m.complete_read().roles().get(id)
                        {
                            continue;
                        }
                    }
                    let logical = token
                        .accepted_players()
                        .iter()
                        .map(|id| proj.models()[id].target_name().as_str())
                        .collect::<Vec<_>>();
                    let player = if logical.is_empty() {
                        "_Never".into()
                    } else {
                        logical.join(" | ")
                    };
                    let read = m
                        .complete_read()
                        .roles()
                        .get(id)
                        .map(|role| projected_union(proj, role.players()))
                        .transpose()?
                        .unwrap_or_else(|| player.clone());
                    let read = if read == "Never" {
                        "_Never".to_string()
                    } else {
                        read
                    };
                    let mut forms = logical.iter().copied().collect::<BTreeSet<_>>();
                    forms.extend(read.split(" | "));
                    let accessed = forms.iter().copied().collect::<Vec<_>>().join(" | ");
                    for ty in &forms {
                        if *ty != "_Never" {
                            self.use_name(ty);
                        }
                    }
                    let mult = token.multiplicity();
                    if self.stub {
                        writeln!(
                            body,
                            "    {escaped}: _tb.FieldDescriptor[{}, {}, {player}]{}",
                            shape(&accessed, mult),
                            shape(&player, mult),
                            if mult.required() { "" } else { " = ..." }
                        )
                        .unwrap();
                    } else {
                        let argument = if logical.len() == 1 && self.seen.contains(&player) {
                            player.clone()
                        } else {
                            python_string(&player)?
                        };
                        let mut options = String::new();
                        if mult.cardinality().min() != 0 || mult.cardinality().max() != Some(1) {
                            write!(options, ", {}", card(mult)).unwrap();
                        }
                        if mult.container() == ProjectedContainer::Sequence {
                            options.push_str(", sequence=True");
                        }
                        if read != player {
                            write!(options, ", read={}", python_string(&read)?).unwrap();
                        }
                        writeln!(
                            body,
                            "    {escaped}: _tb.Role[{player}] = _tb.Role({}, {argument}{options})",
                            python_string(id.label().as_str())?
                        )
                        .unwrap();
                    }
                }
            }
            if !self.stub {
                body.push_str("    __tb_field_names__ = {");
                for (i, (source, target)) in aliases.iter().enumerate() {
                    if i != 0 {
                        body.push_str(", ");
                    }
                    write!(
                        body,
                        "{}: {}",
                        python_string(source)?,
                        python_string(target)?
                    )
                    .unwrap();
                }
                body.push_str("}\n");
            }
        }
        writeln!(self.code, "class {name}({base}):").unwrap();
        if body.is_empty() {
            body.push_str("    ...\n");
        }
        self.code.push_str(&body);
        self.code.push('\n');
        self.seen.insert(name.to_owned());
        Ok(())
    }
}

pub(super) fn emit(
    proj: &RuntimeProjection,
    authority: &EmbeddedAuthority,
) -> Result<Vec<(String, Vec<u8>)>, Diagnostic> {
    let mut files = vec![
        (
            "typebridge/authority.json".into(),
            authority.canonical_envelope_json.as_bytes().to_vec(),
        ),
        (
            "typebridge/runtime-projection.json".into(),
            to_canonical_json(proj)?,
        ),
    ];
    let occupied = occupied_names(proj);
    let mut groups = BTreeMap::<String, Vec<&ModelProjection>>::new();
    let mut owners = BTreeMap::new();
    let mut things = 0;
    let mut attrs = 0;
    for id in proj.emission().model_shells() {
        let group = if id.kind() == TypeKind::Attribute {
            let i = attrs / ATTRIBUTES_PER_MODULE;
            attrs += 1;
            format!("_attributes_{i}")
        } else {
            let i = things / MODEL_SPLIT;
            things += 1;
            format!("_models_{i}")
        };
        let model = &proj.models()[id];
        owners.insert(model.target_name().as_str().to_owned(), group.clone());
        if let Some(r) = model.reference_read().target_name() {
            owners.insert(r.as_str().to_owned(), group.clone());
        }
        groups.entry(group).or_default().push(model);
    }
    let mut init = String::new();
    for (name, group) in &owners {
        writeln!(init, "from .{group} import {name} as {name}").unwrap();
    }
    for (group, models) in &groups {
        for stub in [false, true] {
            let mut render = Module {
                projection: proj,
                owners: &owners,
                module: group,
                occupied: &occupied,
                deps: BTreeSet::new(),
                seen: BTreeSet::new(),
                code: String::new(),
                stub,
            };
            let mut bases = BTreeSet::new();
            for model in models {
                if let Some(parent) = model.declaration().parent() {
                    bases.insert(proj.models()[parent].target_name().as_str());
                    if let Some(r) = proj.models()[parent].reference_read().target_name() {
                        bases.insert(r.as_str());
                    }
                }
                render.emit_model(model, false)?;
                render.emit_model(model, true)?;
            }
            let mut out = String::from(
                "from __future__ import annotations\nfrom type_bridge import model_values as _tb\n",
            );
            for (ty, module, alias) in [
                ("date", "datetime", "_date"),
                ("datetime", "datetime", "_datetime"),
                ("timedelta", "datetime", "_timedelta"),
                ("Decimal", "decimal", "_Decimal"),
                ("Never", "typing", "_Never"),
                ("ClassVar", "typing", "_ClassVar"),
            ] {
                if render
                    .code
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|word| word == alias)
                {
                    writeln!(out, "from {module} import {ty} as {alias}").unwrap();
                }
            }
            let mut deferred = Vec::new();
            for dep in render.deps {
                if stub || bases.contains(dep.as_str()) || owners[&dep].starts_with("_attributes") {
                    writeln!(out, "from .{} import {dep}", owners[&dep]).unwrap();
                } else if render
                    .code
                    .lines()
                    .filter_map(|l| l.split_once(" = _tb.Role("))
                    .any(|(annotation, _)| {
                        annotation
                            .split(|c: char| !c.is_alphanumeric() && c != '_')
                            .any(|word| word == dep)
                    })
                {
                    deferred.push(format!("    from .{} import {dep}", owners[&dep]));
                }
            }
            if !deferred.is_empty() {
                out.push_str("from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n");
                out.push_str(&deferred.join("\n"));
                out.push('\n');
            }
            out.push('\n');
            out.push_str(&render.code);
            files.push((
                format!("models/{group}.py{}", if stub { "i" } else { "" }),
                finish(out),
            ));
        }
    }
    files.push(("models/__init__.pyi".into(), finish(init.clone())));
    init.push_str("from .._schema import SEMANTIC_SCHEMA_FINGERPRINT_JSON as _semantic, PROJECTION_FINGERPRINT_JSON as _fingerprint\nfrom .._authority import SCHEMA_AUTHORITY_BYTES as _authority\nfrom .._schema import RUNTIME_PROJECTION_JSON as _projection\nfrom type_bridge.model_values import _install  # pyright: ignore[reportPrivateUsage]\n");
    // Structs still belong to the existing struct API; register independent
    // nominal classes for projection coverage without exporting a second API.
    let mut structs = Vec::new();
    for (i, id) in proj.emission().structs().iter().enumerate() {
        let name = proj.structs()[id].target_name().as_str();
        writeln!(init,"from .._models import {name} as _Struct{i}\nclass {name}(_Struct{i}):\n    __slots__ = ()").unwrap();
        structs.push(name);
    }
    init.push_str("_install(_projection, _semantic, _fingerprint, _authority, [\n");
    for id in proj.emission().model_shells() {
        let m = &proj.models()[id];
        writeln!(
            init,
            "    ({}, {}),",
            m.target_name().as_str(),
            m.reference_read()
                .target_name()
                .map_or("None", |n| n.as_str())
        )
        .unwrap();
    }
    writeln!(init, "], [{}])", structs.join(", ")).unwrap();
    if !structs.is_empty() {
        writeln!(init, "del {}", structs.join(", ")).unwrap();
    }
    files.push(("models/__init__.py".into(), finish(init)));
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserve_class_and_binding_names_even_for_unescaped_projection_tokens() {
        let occupied = BTreeSet::from(["iid", "where", "where_"]);
        assert_eq!(member_name("iid", &occupied), "iid_");
        assert_eq!(member_name("where", &occupied), "where__");
        assert_eq!(member_name("where_", &occupied), "where_");
    }
}
