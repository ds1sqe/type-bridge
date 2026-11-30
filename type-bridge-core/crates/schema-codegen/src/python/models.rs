//! Emit the model-only family beside the manager-facing package root.
use super::*;

const MODEL_SPLIT: usize = 10;
const ATTRIBUTES_PER_MODULE: usize = 100;

/// Python names shared by model fields, Pydantic's public API and the
/// generated step class/binding surface. Reserve them before emitting either
/// family of descriptors so adding a method cannot rename a schema field.
const MODEL_MEMBER_RESERVED_NAMES: &[&str] = &[
    "all",
    "cls",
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

struct MemberNamespace<'a> {
    fields_and_roles: BTreeSet<&'a str>,
    annotation_names: BTreeSet<String>,
}

fn member_name(raw: &str, occupied: &MemberNamespace<'_>) -> String {
    // Runtime/Pydantic names apply only to this family. Leave the legacy
    // projection (and therefore its record and query fingerprints) untouched.
    let mut name = if raw.starts_with('_') || raw.starts_with("model_") {
        format!("field_{raw}")
    } else if MODEL_MEMBER_RESERVED_NAMES.contains(&raw) || occupied.annotation_names.contains(raw)
    {
        format!("{raw}_")
    } else {
        return raw.to_owned();
    };
    while occupied.fields_and_roles.contains(name.as_str())
        || occupied.annotation_names.contains(&name)
    {
        name.push('_');
    }
    name
}

// Allocate against the entire projection so an inherited member keeps its
// spelling when a subtype also declares the candidate escaped name.
fn occupied_names(projection: &RuntimeProjection) -> MemberNamespace<'_> {
    // Pydantic resolves annotations in class scope. A field with a type's
    // name would hide the type behind its default (e.g. Links: Links | None).
    let mut annotation_names = BTreeSet::from(["list".to_owned()]);
    for model in projection.models().values() {
        annotation_names.insert(model.target_name().as_str().to_owned());
        if let Some(name) = model.reference_read().target_name() {
            annotation_names.insert(name.as_str().to_owned());
        }
    }
    let fields_and_roles = projection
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
        .collect();
    MemberNamespace {
        fields_and_roles,
        annotation_names,
    }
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
    if tag == ValueTypeTag::Duration {
        return "_timedelta".into();
    }
    scalar_input_type(tag)
        .split(" | ")
        .map(|ty| match ty {
            "date" => "_date",
            "datetime" => "_datetime",
            "Decimal" => "_Decimal",
            s => s,
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Generated query names share the public namespace with all model forms.
fn query_name(projection: &RuntimeProjection, model: &ModelProjection) -> String {
    let mut name = format!("{}Query", model.target_name().as_str());
    while projection.models().values().any(|m| {
        m.target_name().as_str() == name
            || m.reference_read()
                .target_name()
                .is_some_and(|n| n.as_str() == name)
    }) {
        name.push('_');
    }
    name
}

struct Module<'a> {
    projection: &'a RuntimeProjection,
    owners: &'a BTreeMap<String, String>,
    module: &'a str,
    occupied: &'a MemberNamespace<'a>,
    deps: BTreeSet<String>,
    field_types: BTreeMap<String, String>,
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

    fn emit_model(
        &mut self,
        m: &ModelProjection,
        reference: bool,
        decoded: Option<&str>,
    ) -> Result<(), Diagnostic> {
        let proj = self.projection;
        let (name, base) = if let Some(name) = decoded {
            (name, "_tb.DecodedCreate".to_owned())
        } else if reference {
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
                if decoded.is_none()
                    && let Some(parent) = m.declaration().parent()
                {
                    let parent = &proj.models()[parent];
                    if parent
                        .query_tokens()
                        .fields()
                        .iter()
                        .any(|(pid, inherited)| {
                            pid.attribute() == id.attribute()
                                && inherited.target_name() == f.target_name()
                                && inherited.multiplicity() == f.multiplicity()
                                && (self.stub || inherited.is_key() == f.is_key())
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
                let read = if reference {
                    format!("{a} | None")
                } else {
                    shape(a, m)
                };
                if self.stub {
                    let raw = input(
                        attr.declaration()
                            .value_type()
                            .ok_or_else(|| facet_error("attribute domain missing"))?,
                    );
                    let input = shape(&format!("{a} | {raw}"), m);
                    let descriptor = if reference || decoded.is_some() {
                        format!("_StepDescriptor[{read}, {input}, None, None]")
                    } else {
                        // Every owner with the same field shape uses the same descriptor.
                        let many = format!("_tb.Many[{a}]");
                        let (shape, single_owner) = match (m.container(), m.required()) {
                            (ProjectedContainer::Sequence, _) => ("Sequence", many.as_str()),
                            (_, false) => ("Optional", a),
                            _ => ("Required", a),
                        };
                        let mut alias = format!("_{shape}_{a}");
                        while self.owners.contains_key(&alias) {
                            alias.insert(0, '_');
                        }
                        self.field_types.entry(alias.clone()).or_insert_with(|| {
                            format!("_StepDescriptor[{read}, {input}, {single_owner}, {many}]")
                        });
                        alias
                    };
                    writeln!(
                        body,
                        "    {escaped}: {descriptor}{}",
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
            if !reference
                && decoded.is_none()
                && let Some(parent) = m.declaration().parent()
            {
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
                    if decoded.is_none()
                        && let Some(parent) = m.declaration().parent()
                    {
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
                    if decoded.is_some() {
                        let refs = token
                            .accepted_players()
                            .iter()
                            .map(|id| {
                                proj.models()[id]
                                    .reference_read()
                                    .target_name()
                                    .map(|n| n.as_str())
                                    .ok_or_else(|| {
                                        facet_error("create player lacks reference facet")
                                    })
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        for ty in &refs {
                            self.use_name(ty);
                        }
                        let union = if refs.is_empty() {
                            "_Never".into()
                        } else {
                            refs.join(" | ")
                        };
                        let mult = token.multiplicity();
                        let annotation = shape(&union, mult);
                        let default = if mult.container() == ProjectedContainer::Sequence {
                            format!(" = _tb.Flag({})", card(mult))
                        } else if mult.required() {
                            String::new()
                        } else {
                            " = None".into()
                        };
                        if self.stub {
                            writeln!(
                                body,
                                "    {escaped}: _StepDescriptor[{annotation}, {annotation}, None, None]{}",
                                if mult.required() { "" } else { " = ..." }
                            )
                            .unwrap();
                        } else {
                            writeln!(
                                body,
                                "    {escaped}: {annotation}{default}{}",
                                if default.contains("_tb.Flag") {
                                    "  # pyright: ignore[reportAssignmentType]"
                                } else {
                                    ""
                                }
                            )
                            .unwrap();
                        }
                        continue;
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
                        let input = m
                            .create()
                            .roles()
                            .get(id)
                            .map(|role| projected_union(proj, role.players()))
                            .transpose()?
                            .unwrap_or_else(|| player.clone());
                        let input = if input == "Never" { "_Never" } else { &input };
                        let players = self.query_players(token.accepted_players().iter());
                        writeln!(
                            body,
                            "    {escaped}: _StepDescriptor[{}, {}, _tb.Role[{players}], _tb.Role[{players}]]{}",
                            shape(&accessed, mult),
                            shape(input, mult),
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
        let binding = if !reference
            && decoded.is_none()
            && matches!(m.id().kind(), TypeKind::Relation | TypeKind::Entity)
        {
            self.emit_binding(m, &mut body)?
        } else {
            String::new()
        };
        if !reference
            && decoded.is_none()
            && m.id().kind() == TypeKind::Relation
            && m.create().enabled()
        {
            let hint = if m
                .declaration()
                .parent()
                .is_some_and(|id| proj.models()[id].create().enabled())
            {
                "  # pyright: ignore[reportIncompatibleMethodOverride]"
            } else {
                ""
            };
            let result = decoded_name(proj, m).unwrap_or_else(|| "_Self".into());
            body.push_str("    @classmethod\n");
            if self.stub {
                writeln!(
                    body,
                    "    def decode_create(cls, data: bytes) -> {result}: ...{hint}"
                )
                .unwrap();
            } else {
                writeln!(body, "    def decode_create(cls, data: bytes) -> {result}:{hint}\n        return _cast({result}, cls.__tb_registry__.decode('create', cls, data))").unwrap();
            }
        }
        writeln!(self.code, "class {name}({base}):").unwrap();
        if body.is_empty() {
            body.push_str("    ...\n");
        }
        self.code.push_str(&body);
        self.code.push('\n');
        self.code.push_str(&binding);
        self.seen.insert(name.to_owned());
        Ok(())
    }
    fn query_players<'b>(&mut self, players: impl Iterator<Item = &'b TypeId>) -> String {
        let mut queries = Vec::new();
        for player in players {
            let name = query_name(self.projection, &self.projection.models()[player]);
            self.use_name(&name);
            queries.push(format!("{name}[object]"));
        }
        if queries.is_empty() {
            "_Never".into()
        } else {
            queries.join(" | ")
        }
    }

    fn emit_binding(
        &mut self,
        m: &ModelProjection,
        model: &mut String,
    ) -> Result<String, Diagnostic> {
        let name = m.target_name().as_str();
        let binding = query_name(self.projection, m);
        let parent = m
            .declaration()
            .parent()
            .map(|id| &self.projection.models()[id]);
        let mut members = String::new();
        let mut metadata = String::new();
        let mut keys = Vec::new();
        let mut write_fields = String::new();
        let mut literals = Vec::new();
        let mut expressions = Vec::new();
        let mut setters = Vec::new();
        let mut edges = Vec::new();
        let literal_allowed = m.id().kind() == TypeKind::Entity;
        for (id, token) in m.query_tokens().fields() {
            let attr = &self.projection.models()
                [&TypeId::new(TypeKind::Attribute, id.attribute().label().as_str())?];
            let tag = attr
                .declaration()
                .value_type()
                .ok_or_else(|| facet_error("attribute domain missing"))?;
            let attr_name = attr.target_name().as_str();
            let raw = token.target_name().as_str();
            let field = member_name(raw, self.occupied);
            if self.stub {
                self.use_name(attr_name);
            } else {
                writeln!(
                    metadata,
                    "        {}: ({}, {}, {}),",
                    python_string(&field)?,
                    python_string(raw)?,
                    python_string(step_domain(tag))?,
                    python_string(id.attribute().label().as_str())?
                )
                .unwrap();
            }
            let mult = token.multiplicity();
            let raw_input = input(tag);
            let domain = attr_base(tag);
            let scalar = format!("{attr_name} | _tb.{domain} | {raw_input}");
            let expr = format!("_tb.{domain} | _tb.Many[_tb.{domain}] | {raw_input}");
            let many = mult.container() == ProjectedContainer::Sequence;
            let literal = if many {
                format!("list[{raw_input}]")
            } else {
                raw_input
            };
            let operand = if many { format!("list[{expr}]") } else { expr };
            let default = if mult.required() { "" } else { " = ..." };
            literals.push(format!("{field}: {literal}{default}"));
            expressions.push(format!("{field}: {operand}{default}"));
            if !many && !token.is_key() {
                setters.push(format!("{field}: {scalar} = ..."));
            }
            if !self.stub {
                self.use_name(attr_name);
                writeln!(
                    write_fields,
                    "        {}: ({attr_name}, {}),",
                    python_string(&field)?,
                    python_string(&canonical_text!(token.declaring_id()))?
                )
                .unwrap();
            }
            if token.is_key() {
                keys.push((field, attr_name, tag));
            }
        }
        for (id, token) in m.query_tokens().roles() {
            let raw = token.target_name().as_str();
            let role = member_name(raw, self.occupied);
            if self.stub {
                let player = self.query_players(token.accepted_players().iter());
                edges.push(format!("{role}: {player}"));
                let mult = token.multiplicity();
                let operand = if mult.container() == ProjectedContainer::Sequence {
                    format!("list[{player}]")
                } else {
                    player
                };
                expressions.push(format!(
                    "{role}: {operand}{}",
                    if mult.required() { "" } else { " = ..." }
                ));
            } else {
                writeln!(
                    metadata,
                    "        {}: ({}, 'role', {}),",
                    python_string(&role)?,
                    python_string(raw)?,
                    python_string(&canonical_text!(id))?
                )
                .unwrap();
            }
        }
        if !self.stub {
            writeln!(model, "    __tb_write_fields__ = {{\n{write_fields}    }}").unwrap();
            writeln!(model, "    __tb_step_members__ = {{\n{metadata}    }}").unwrap();
        }
        // An abstract intermediate subtype may mask the class methods of a
        // concrete ancestor. Its concrete descendants regain those methods.
        let restores_exact = parent.is_some_and(|p| {
            p.declaration().is_abstract()
                && std::iter::successors(p.declaration().parent(), |id| {
                    self.projection.models()[id].declaration().parent()
                })
                .any(|id| !self.projection.models()[id].declaration().is_abstract())
        });
        let mut method = |method: &str, params: &str, result: &str, call: &str| {
            let hint = if restores_exact && method == "exact" {
                "  # pyright: ignore[reportIncompatibleVariableOverride]"
            } else if parent.is_some() {
                "  # pyright: ignore[reportIncompatibleMethodOverride]"
            } else {
                ""
            };
            writeln!(model, "    @classmethod").unwrap();
            let signature = format!("    def {method}(cls{params}) -> {binding}[{result}]:");
            if self.stub {
                writeln!(model, "{signature} ...{hint}").unwrap();
            } else {
                writeln!(model, "{signature}{hint}\n        return {call}").unwrap();
            }
        };
        method(
            "all",
            "",
            &format!("list[{name}]"),
            &format!("_scan_root(_cast('type[{binding}[list[{name}]]]', {binding}), cls)"),
        );
        method(
            "where",
            ", *conditions: _s.Condition",
            &format!("list[{name}]"),
            "cls.all().where(*conditions)",
        );
        if !m.declaration().is_abstract() {
            method(
                "exact",
                "",
                &format!("list[{name}]"),
                &format!(
                    "_scan_root(_cast('type[{binding}[list[{name}]]]', {binding}), cls, exact=True)"
                ),
            );
        }
        if let [(field, attr, tag)] = keys.as_slice() {
            let params = format!(", value: {attr} | {}, /", input(*tag));
            method(
                "get",
                &params,
                &format!("{name} | None"),
                &format!(
                    "_lookup(_cast('type[{binding}[{name} | None]]', {binding}), cls, {}, {attr}, value)",
                    python_string(field)?
                ),
            );
        }
        if m.create().enabled() {
            // A schema subtype can add required keywords or replace a role.
            let override_hint = if restores_exact {
                "  # pyright: ignore[reportIncompatibleVariableOverride]"
            } else if parent.is_some_and(|p| p.create().enabled()) {
                "  # pyright: ignore[reportIncompatibleMethodOverride]"
            } else {
                ""
            };
            if self.stub {
                let sig = |args: &[String]| {
                    if args.is_empty() {
                        String::new()
                    } else {
                        format!(", *, {}", args.join(", "))
                    }
                };
                let overlap = literal_allowed && literals != expressions;
                if literal_allowed {
                    if overlap {
                        model.push_str("    @_overload\n");
                    }
                    model.push_str("    @classmethod\n");
                    writeln!(
                        model,
                        "    def insert(cls{}) -> _s.Inserted[_Self]: ...{}",
                        sig(&literals),
                        if overlap {
                            "  # pyright: ignore[reportOverlappingOverload]"
                        } else {
                            ""
                        }
                    )
                    .unwrap();
                }
                if overlap || !literal_allowed {
                    if overlap {
                        model.push_str("    @_overload\n");
                    }
                    model.push_str("    @classmethod\n");
                    writeln!(
                        model,
                        "    def insert(cls{}) -> _s.WriteRows[_Self]: ...{override_hint}",
                        sig(&expressions)
                    )
                    .unwrap();
                }
                writeln!(
                    model,
                    "    put = insert{}",
                    if restores_exact {
                        "  # pyright: ignore[reportAssignmentType]"
                    } else {
                        ""
                    }
                )
                .unwrap();
            } else {
                for (verb, put) in [("insert", "False"), ("put", "True")] {
                    writeln!(model, "    @classmethod\n    def {verb}(cls, **values: object) -> _s.Inserted[_Self] | _s.WriteRows[_Self]:{}\n        return _create(cls, values, put={put})",override_hint).unwrap();
                }
            }
        }
        if !setters.is_empty() {
            if self.stub {
                writeln!(
                    members,
                    "    def set(self, *, {}) -> _s.WriteRows[{name}]: ...",
                    setters.join(", ")
                )
                .unwrap();
            } else {
                writeln!(members, "    def set(self, **values: object) -> _s.WriteRows[{name}]:\n        return self._set(values)").unwrap();
            }
        }
        if !m.query_tokens().roles().is_empty() {
            for (verb, unlink) in [("link", "False"), ("unlink", "True")] {
                if self.stub {
                    for (index, edge) in edges.iter().enumerate() {
                        let hint = if index + 1 == edges.len()
                            && parent.is_some_and(|p| !p.query_tokens().roles().is_empty())
                        {
                            "  # pyright: ignore[reportIncompatibleMethodOverride]"
                        } else {
                            ""
                        };
                        if edges.len() > 1 {
                            members.push_str("    @_overload\n");
                        }
                        writeln!(
                            members,
                            "    def {verb}(self, *, {edge}) -> _s.WriteRows[{name}]: ...{hint}"
                        )
                        .unwrap();
                    }
                } else {
                    writeln!(members, "    def {verb}(self, **players: object) -> _s.WriteRows[{name}]:\n        return self._edge(players, unlink={unlink})").unwrap();
                }
            }
        }
        if let Some(p) = parent {
            let mut hide = |method: &str| {
                if self.stub {
                    writeln!(model,"    {method}: _ClassVar[None] = None  # pyright: ignore[reportIncompatibleMethodOverride]").unwrap();
                } else {
                    writeln!(model,"    {method}: _ClassVar[_Unavailable] = _Unavailable('{method}')  # pyright: ignore[reportIncompatibleMethodOverride]").unwrap();
                }
            };
            if !p.declaration().is_abstract() && m.declaration().is_abstract() {
                hide("insert");
                hide("put");
                hide("exact");
            }
            if p.query_tokens()
                .fields()
                .values()
                .filter(|f| f.is_key())
                .count()
                == 1
                && keys.len() != 1
            {
                hide("get");
            }
        }
        let refine = if self.stub {
            " ...  # pyright: ignore[reportIncompatibleMethodOverride]"
        } else {
            "\n        return self._where(*conditions)"
        };
        // On a query instance where refines the same variable. The inherited
        // classmethod starts a new scan, so its binding is intentionally different.
        writeln!(
            members,
            "    def where(self, *conditions: _s.Condition) -> _Self:{refine}"
        )
        .unwrap();
        let model_base = if self.stub {
            format!("{name}, ")
        } else {
            String::new()
        };
        Ok(format!(
            "class {binding}({model_base}_Query[{name}, _R]):\n{members}\n"
        ))
    }
}

/// A canonical create stores references even when the snapshot promises a
/// complete entity player. Allocate a separate nominal result only in that case.
fn decoded_name(proj: &RuntimeProjection, m: &ModelProjection) -> Option<String> {
    if m.id().kind() != TypeKind::Relation
        || !m.create().enabled()
        || !m.create().roles().iter().any(|(id, role)| {
            role.players().iter().any(|p| {
                !m.complete_read().roles().get(id).is_some_and(|r| {
                    r.players().contains(&ProjectedModelUse::new(
                        p.id().clone(),
                        ProjectedModelForm::Reference,
                    ))
                })
            })
        })
    {
        return None;
    }
    let mut name = format!("{}DecodedCreate", m.target_name().as_str());
    while proj.models().values().any(|p| {
        p.target_name().as_str() == name
            || p.reference_read()
                .target_name()
                .is_some_and(|n| n.as_str() == name)
    }) || proj
        .structs()
        .values()
        .any(|p| p.target_name().as_str() == name)
    {
        name.push('_');
    }
    Some(name)
}

fn step_domain(tag: ValueTypeTag) -> &'static str {
    match tag {
        ValueTypeTag::Long => "integer",
        ValueTypeTag::DateTimeTz => "datetime-tz",
        other => scalar_tag(other),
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
        if let Some(name) = decoded_name(proj, model) {
            owners.insert(name, group.clone());
        }
        groups.entry(group).or_default().push(model);
    }
    for m in proj
        .models()
        .values()
        .filter(|m| matches!(m.id().kind(), TypeKind::Entity | TypeKind::Relation))
    {
        let name = m.target_name().as_str();
        owners.insert(query_name(proj, m), owners[name].clone());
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
                field_types: BTreeMap::new(),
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
                render.emit_model(model, false, None)?;
                render.emit_model(model, true, None)?;
                if let Some(name) = decoded_name(proj, model) {
                    render.emit_model(model, false, Some(&name))?;
                }
            }
            if !render.field_types.is_empty() {
                let mut aliases = String::new();
                for (name, annotation) in &render.field_types {
                    writeln!(aliases, "type {name} = {annotation}").unwrap();
                }
                aliases.push('\n');
                render.code.insert_str(0, &aliases);
            }
            let mut out = String::from(
                "from __future__ import annotations\nfrom type_bridge import model_values as _tb\n",
            );
            if render.code.contains("_s.") {
                out.push_str("from type_bridge import steps as _s\n");
            }
            for factory in ["_scan_root", "_lookup", "_Unavailable", "_create"] {
                if render.code.contains(&format!(" {factory}(")) {
                    writeln!(out, "from type_bridge.steps import {factory}  # pyright: ignore[reportPrivateUsage]").unwrap();
                }
            }
            for (ty, module, alias) in [
                ("Self", "typing", "_Self"),
                ("cast", "typing", "_cast"),
                ("overload", "typing", "_overload"),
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
            if render.code.contains("_StepDescriptor[") {
                out.push_str("from type_bridge.model_values import _StepDescriptor  # pyright: ignore[reportPrivateUsage]\n");
            }
            let mut deferred = Vec::new();
            for dep in render.deps {
                if stub || bases.contains(dep.as_str()) || owners[&dep].starts_with("_attributes") {
                    let hint = if dep.starts_with('_') {
                        "  # pyright: ignore[reportPrivateUsage]"
                    } else {
                        ""
                    };
                    writeln!(out, "from .{} import {dep}{hint}", owners[&dep]).unwrap();
                } else if render
                    .code
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|word| word == dep)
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
            if render.code.contains("_Query[") {
                out.push_str("from type_bridge.steps import _Query  # pyright: ignore[reportPrivateUsage]\nfrom typing import TypeVar as _TypeVar\n_R = _TypeVar('_R', covariant=True)\n\n");
            }
            out.push_str(&render.code);
            files.push((
                format!("models/{group}.py{}", if stub { "i" } else { "" }),
                finish(out),
            ));
        }
    }
    let steps = [
        "plan",
        "select",
        "optional",
        "collect",
        "cross",
        "count",
        "sum_",
        "min_",
        "max_",
        "mean",
        "median",
        "std",
        "reachable",
    ];
    for name in steps {
        writeln!(init, "from type_bridge.steps import {name} as {name}").unwrap();
    }
    let functions = emit_step_functions(proj, &mut files)?;
    let functions_import = if functions {
        "from . import functions as functions\n"
    } else {
        ""
    };
    init.push_str("from .._runtime import connect as _native_direct, DirectConnectionPolicy as DirectConnectionPolicy, DirectTlsMode as DirectTlsMode\nfrom .._query import connect_proxy as _native_proxy\nfrom type_bridge._step_connection import _async_factory, _direct_factory, _proxy_factory  # pyright: ignore[reportPrivateUsage]\n");
    let factories = "connect = _direct_factory(_native_direct, _registry)\nconnect_proxy = _proxy_factory(_native_proxy, _registry)\nconnect_async = _async_factory(connect)\nconnect_proxy_async = _async_factory(connect_proxy)\n";
    let registry_stub = "from type_bridge_core import _ModelRegistry  # pyright: ignore[reportPrivateUsage]\n_registry: _ModelRegistry\n";
    files.push((
        "models/__init__.pyi".into(),
        finish(format!(
            "{init}{functions_import}{registry_stub}{factories}"
        )),
    ));
    init.push_str("from .._schema import SEMANTIC_SCHEMA_FINGERPRINT_JSON as _semantic, PROJECTION_FINGERPRINT_JSON as _fingerprint\nfrom .._authority import SCHEMA_AUTHORITY_BYTES as _authority\nfrom .._schema import RUNTIME_PROJECTION_JSON as _projection\nfrom type_bridge.model_values import _install  # pyright: ignore[reportPrivateUsage]\n");
    // Structs still belong to the existing struct API; register independent
    // nominal classes for projection coverage without exporting a second API.
    let mut structs = Vec::new();
    for (i, id) in proj.emission().structs().iter().enumerate() {
        let name = proj.structs()[id].target_name().as_str();
        writeln!(init,"from .._models import {name} as _Struct{i}\nclass {name}(_Struct{i}):\n    __slots__ = ()").unwrap();
        structs.push(name);
    }
    init.push_str("_registry = _install(_projection, _semantic, _fingerprint, _authority, [\n");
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
    let decoded = proj
        .models()
        .values()
        .filter_map(|m| {
            decoded_name(proj, m).map(|name| format!("{}: {name}", m.target_name().as_str()))
        })
        .collect::<Vec<_>>();
    writeln!(
        init,
        "], [{}], {{{}}})",
        structs.join(", "),
        decoded.join(", ")
    )
    .unwrap();
    if !structs.is_empty() {
        writeln!(init, "del {}", structs.join(", ")).unwrap();
    }
    init.push_str(factories);
    init.push_str(functions_import);
    files.push(("models/__init__.py".into(), finish(init)));
    for stub in [false, true] {
        let mut root = super::schema_api(stub);
        if !stub {
            // The native connection factories use the projection installed by _models.
            root.push_str("from . import _models as _models\n");
        }
        let mut exports: Vec<String> = super::PUBLIC_SCHEMA_NAMES
            .iter()
            .map(|s| s.to_string())
            .collect();
        for (module, names) in [
            ("._runtime", super::ARCHIVE_NAMES),
            ("._runtime", &["CrudEvent", "CrudHook", "HookCancelled"][..]),
            (
                "type_bridge_core",
                &["QueryCancellation", "QueryExecutionResourceLimits"][..],
            ),
        ] {
            for name in names {
                super::reexport(&mut root, module, name);
                exports.push(name.to_string());
            }
        }
        for id in proj.emission().structs() {
            let name = proj.structs()[id].target_name().as_str();
            super::reexport(&mut root, "._models", name);
            exports.push(name.to_owned());
        }
        for name in owners
            .keys()
            .map(String::as_str)
            .chain(steps)
            .chain([
                "DirectConnectionPolicy",
                "DirectTlsMode",
                "connect",
                "connect_async",
                "connect_proxy",
                "connect_proxy_async",
            ])
            .chain(functions.then_some("functions"))
        {
            super::reexport(&mut root, ".models", name);
            exports.push(name.to_owned());
        }
        super::export_list(&mut root, exports);
        files.push((
            format!("__init__.py{}", if stub { "i" } else { "" }),
            finish(root),
        ));
    }
    Ok(files)
}

fn emit_step_functions(
    proj: &RuntimeProjection,
    files: &mut Vec<(String, Vec<u8>)>,
) -> Result<bool, Diagnostic> {
    let mut code = String::new();
    let mut stub = String::new();
    for f in proj.functions().values() {
        let FunctionReturnProjection::Scalar(ret) = f.returns() else {
            continue;
        };
        let ProjectedTypeRef::Scalar(result) = ret.type_ref() else {
            continue;
        };
        if ret.optional() {
            continue;
        }
        let mut typed = Vec::new();
        let mut singles = Vec::new();
        let mut args = Vec::new();
        for p in f.parameters() {
            let ProjectedTypeRef::Scalar(tag) = p.type_ref() else {
                break;
            };
            let name = p.target_name().as_str();
            let domain = attr_base(*tag);
            let raw = input(*tag);
            singles.push(format!("{name}: _tb.{domain} | {raw}"));
            typed.push(format!(
                "{name}: _tb.{domain} | _tb.Many[_tb.{domain}] | {raw}"
            ));
            args.push(format!("({}, {name}),", python_string(step_domain(*tag))?));
        }
        if args.len() != f.parameters().len() {
            continue;
        }
        let name = f.target_name().as_str();
        let params = typed.join(", ");
        let expr = format!("_tb.{}", attr_base(*result));
        let signature = format!("def {name}({params}) -> {expr}");
        writeln!(
            code,
            "{signature} | _tb.Many[{expr}]:\n    from . import _registry  # pyright: ignore[reportPrivateUsage]\n    return _function(_registry, {}, {expr}, ({}))\n",
            python_string(f.id().label().as_str())?,
            args.join(" ")
        )
        .unwrap();
        if args.is_empty() {
            writeln!(stub, "{signature}: ...").unwrap();
        } else {
            let single = singles.join(", ");
            writeln!(stub,"@_overload\ndef {name}({single}) -> {expr}: ...  # pyright: ignore[reportOverlappingOverload]\n@_overload\ndef {name}({params}) -> _tb.Many[{expr}]: ...").unwrap();
        }
    }
    if code.is_empty() {
        return Ok(false);
    }
    let mut header = String::from(
        "from __future__ import annotations\nfrom type_bridge import model_values as _tb\n",
    );
    for (ty, module) in [
        ("date", "datetime"),
        ("datetime", "datetime"),
        ("timedelta", "datetime"),
        ("Decimal", "decimal"),
    ] {
        if stub.contains(&format!("_{ty}")) {
            writeln!(header, "from {module} import {ty} as _{ty}").unwrap();
        }
    }
    files.push((
        "models/functions.py".into(),
        finish(format!(
            "{header}from type_bridge.steps import _function  # pyright: ignore[reportPrivateUsage]\n\n{code}"
        )),
    ));
    files.push((
        "models/functions.pyi".into(),
        finish(format!(
            "{header}{}\n{stub}",
            if stub.contains("@_overload") {
                "from typing import overload as _overload\n"
            } else {
                ""
            }
        )),
    ));
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserve_class_and_binding_names_even_for_unescaped_projection_tokens() {
        let occupied = MemberNamespace {
            fields_and_roles: BTreeSet::from(["iid", "where", "where_"]),
            annotation_names: BTreeSet::new(),
        };
        assert_eq!(member_name("iid", &occupied), "iid_");
        assert_eq!(member_name("where", &occupied), "where__");
        assert_eq!(member_name("where_", &occupied), "where_");
    }
}
