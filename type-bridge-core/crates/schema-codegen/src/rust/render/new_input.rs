//! Render a model's typed create input: one plain struct whose fields hold
//! domain values and whose roles hold player references.
use super::*;

struct Slot<'a> {
    member: &'a Member,
    domain: String,
    is_role: bool,
    /// The member's diagnostic path: the model's own type, then the field
    /// or role, as the core names it (`entity:person.person:score`).
    path: String,
}

pub(super) fn render(
    output: &mut String,
    projection: &RuntimeProjection,
    model: &ModelProjection,
    members: &[Member],
    checked: &str,
) -> Result<(), Diagnostic> {
    let owner = model.target_name().as_str();
    let name = model.create().target_name().unwrap().as_str();
    let mut slots = Vec::with_capacity(members.len());
    let (fields, roles) = members.split_at(model.create().fields().len());
    for (member, field) in fields.iter().zip(model.create().fields()) {
        let domain = super::field_domain(projection, field.token())?;
        let declared = model.query_tokens().fields()[field.token()].declaring_id();
        slots.push(Slot {
            member,
            domain: domain.to_owned(),
            is_role: false,
            path: super::field_path(model.id(), declared),
        });
    }
    for (member, id) in roles.iter().zip(model.create().roles().keys()) {
        let token = &model.query_tokens().roles()[id];
        slots.push(Slot {
            member,
            domain: member.value.clone(),
            is_role: true,
            path: super::role_path(model.id(), token.role()),
        });
    }
    let mut required_domains = BTreeSet::new();
    let mut required_players = BTreeSet::new();
    let overlapping_roles =
        roles
            .iter()
            .zip(model.create().roles().values())
            .any(|(member, role)| {
                member.required
                    && role
                        .players()
                        .iter()
                        .any(|player| !required_players.insert(player.id()))
            });
    let named = overlapping_roles
        || slots.iter().any(|s| {
            s.member.required
                && s.member.container == ProjectedContainer::Scalar
                && !s.is_role
                && !required_domains.insert(s.domain.as_str())
        });
    writeln!(output, "pub struct {name} {{").unwrap();
    for s in &slots {
        let ty = if s.member.container == ProjectedContainer::Sequence {
            format!("Vec<{}>", s.domain)
        } else {
            s.domain.clone()
        };
        writeln!(output, "pub(crate) {}: Option<{ty}>,", s.member.name).unwrap();
    }
    writeln!(output, "}}").unwrap();
    writeln!(output, "impl std::fmt::Debug for {name} {{ fn fmt(&self, f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {{ let mut debug=f.debug_struct({name:?});").unwrap();
    for slot in &slots {
        let field = &slot.member.name;
        writeln!(output, "debug.field({field:?}, &self.{field});").unwrap();
    }
    writeln!(output, "debug.finish() }} }}").unwrap();
    writeln!(
        output,
        "impl Clone for {name} {{ fn clone(&self) -> Self {{ Self {{"
    )
    .unwrap();
    for s in &slots {
        let copy = s.member.container == ProjectedContainer::Scalar
            && matches!(s.domain.as_str(), "i64" | "bool" | "f64");
        let clone = if copy { "" } else { ".clone()" };
        writeln!(output, "{0}:self.{0}{clone},", s.member.name).unwrap();
    }
    writeln!(output, "}} }} }}").unwrap();
    writeln!(output, "impl {name} {{").unwrap();
    writeln!(output, "pub fn build(self) -> Result<{name},ValidationError> {{ IntoEncodedCreate::into_encoded_create(Clone::clone(&self))?; Ok(self) }}").unwrap();
    for s in &slots {
        let field = &s.member.name;
        let domain = &s.domain;
        if s.member.container == ProjectedContainer::Sequence {
            writeln!(output,"pub fn {field}(mut self,value:impl IntoIterator<Item=impl Into<{domain}>>)->Self {{ self.{field}=Some(value.into_iter().map(Into::into).collect()); self }}").unwrap();
        } else {
            writeln!(output,"pub fn {field}(mut self,value:impl Into<{domain}>)->Self {{ self.{field}=Some(value.into()); self }}").unwrap();
        }
    }
    writeln!(output, "}}").unwrap();
    let required: Vec<_> = slots
        .iter()
        .filter(|s| s.member.required && !named)
        .collect();
    let mut params = Vec::new();
    let mut body = String::new();
    for s in &required {
        let field = &s.member.name;
        let domain = &s.domain;
        params.push(if s.member.container == ProjectedContainer::Sequence {
            format!("{field}:impl IntoIterator<Item=impl Into<{domain}>>")
        } else {
            format!("{field}:impl Into<{domain}>")
        });
        write!(body, ".{field}({field})").unwrap();
    }
    let order = required
        .iter()
        .map(|slot| slot.member.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let doc = if order.is_empty() {
        "Construct with no positional parameters.".to_owned()
    } else {
        format!("Positional parameters in order: {order}.")
    };
    writeln!(output,"impl {owner} {{ #[doc = {doc:?}] #[allow(clippy::new_ret_no_self,clippy::too_many_arguments)] pub fn new({})->{name} {{ {name} {{",params.join(", ")).unwrap();
    for s in &slots {
        writeln!(output, "{}: None,", s.member.name).unwrap();
    }
    writeln!(output, "}}{body} }} }}").unwrap();

    // Decode and encode through the same checked, schema-derived record used by the codec.
    writeln!(output,"impl sealed::Sealed for {name} {{}}\nimpl IntoEncodedCreate for {name} {{ fn into_encoded_create(self)->Result<EncodedCreate,ValidationError> {{").unwrap();
    let mut arguments = Vec::new();
    for s in &slots {
        let field = &s.member.name;
        let wrapper = &s.member.value;
        let mut val = format!("self.{field}");
        let path = &s.path;
        if s.member.required {
            let code = if s.is_role {
                "MISSING_REQUIRED_ROLE"
            } else {
                "MISSING_REQUIRED_FIELD"
            };
            val.push_str(&format!(
                ".ok_or_else(|| ValidationError::new({path:?}, type_bridge::ErrorCode::{code}))?"
            ));
        }
        if !s.member.required && s.member.container == ProjectedContainer::Sequence {
            val.push_str(".unwrap_or_default()");
        }
        if !s.is_role {
            // A refused value is named at its field, as the core names it.
            let at_field =
                format!("|e| prefix_validation_path(e, &ValidationPath::root().join({path:?}))");
            let make = if s.domain == "f64" {
                format!(
                    "|v| CanonicalDouble::try_new(v).and_then({wrapper}::new).map_err({at_field})"
                )
            } else {
                format!("|v| {wrapper}::new(v).map_err({at_field})")
            };
            val = if s.member.container == ProjectedContainer::Sequence {
                let at_item = "|e| prefix_validation_path(e, &ValidationPath::root().join(__tb_path).join_index(i))";
                let item = if s.domain == "f64" {
                    format!(
                        "CanonicalDouble::try_new(v).and_then({wrapper}::new).map_err({at_item})"
                    )
                } else {
                    format!("{wrapper}::new(v).map_err({at_item})")
                };
                format!(
                    "{{ let __tb_path = {path:?}; {val}.into_iter().enumerate().map(|(i, v)| {item}).collect::<Result<Vec<_>,_>>()? }}"
                )
            } else if !s.member.required {
                format!("{val}.map({make}).transpose()?")
            } else if s.domain == "f64" {
                format!(
                    "CanonicalDouble::try_new({val}).and_then({wrapper}::new).map_err({at_field})?"
                )
            } else {
                format!("{wrapper}::new({val}).map_err({at_field})?")
            };
        }
        arguments.push(val);
    }
    writeln!(
        output,
        "{checked}::try_new({})?.into_encoded_create() }} }}",
        arguments.join(", ")
    )
    .unwrap();
    writeln!(output,"impl MaterializeCreate for {name} {{ type Schema=crate::AppSchema; fn materialize_create(value:&DecodedCreate,path:&ValidationPath)->Result<Self,ValidationError> {{ let __tb_checked={checked}::materialize_create(value,path)?; Ok(Self {{").unwrap();
    for s in &slots {
        let field = &s.member.name;
        let scalar = if s.is_role {
            "v.clone()"
        } else if s.domain == "f64" {
            "v.value().get()"
        } else if matches!(s.domain.as_str(), "i64" | "bool") {
            "*v.value()"
        } else {
            "v.value().clone()"
        };
        let val = if s.is_role {
            if s.member.container == ProjectedContainer::Sequence {
                format!("Some(__tb_checked.{field}().to_vec())")
            } else if s.member.required {
                format!("Some(__tb_checked.{field}().clone())")
            } else {
                format!("__tb_checked.{field}().cloned()")
            }
        } else if s.member.container == ProjectedContainer::Sequence {
            format!("Some(__tb_checked.{field}().iter().map(|v|{scalar}).collect())")
        } else if s.member.required {
            format!(
                "Some({})",
                scalar
                    .replace("v.", "__tb_checked.FIELD().")
                    .replace("FIELD", field)
            )
        } else {
            format!("__tb_checked.{field}().map(|v|{scalar})")
        };
        writeln!(output, "{field}:{val},").unwrap();
    }
    writeln!(output, "}}) }} }}").unwrap();
    Ok(())
}
