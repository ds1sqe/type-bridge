//! Render a single model write input with a statically inferred consumer mode.
use super::*;

struct Slot<'a> {
    member: &'a Member,
    domain: String,
    players: Option<String>,
    /// A field's diagnostic path: its declaring owner, then the field, as a
    /// step write names it (`entity:person.person:score`).
    path: String,
}

impl Slot<'_> {
    fn input_type(&self, before: &str, after: &str) -> String {
        match &self.players {
            Some(players) => format!(
                "recording::RoleInput<{}, crate::{players}, {before}, {after}>",
                self.domain
            ),
            None => format!("recording::FieldInput<{}, {before}, {after}>", self.domain),
        }
    }

    fn map(&self, value: &str, conversion: &str) -> String {
        match self.member.container {
            ProjectedContainer::Scalar => format!("{value}.map({conversion})"),
            ProjectedContainer::Sequence => {
                format!("{value}.map(|values| values.into_iter().map({conversion}).collect())")
            }
        }
    }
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
        let domain = super::super::plan::scalar(projection, field.token())?;
        let declared = model.query_tokens().fields()[field.token()].declaring_id();
        let owner = declared.owner();
        let kind = match owner.kind() {
            TypeKind::Relation => "relation",
            _ => "entity",
        };
        slots.push(Slot {
            member,
            domain: domain.to_owned(),
            players: None,
            path: format!(
                "{kind}:{0}.{0}:{1}",
                owner.label().as_str(),
                declared.attribute().label().as_str()
            ),
        });
    }
    for (member, id) in roles.iter().zip(model.create().roles().keys()) {
        let token = &model.query_tokens().roles()[id];
        let (_, players) = role_owner_and_union(projection, token.role())?;
        slots.push(Slot {
            member,
            domain: member.value.clone(),
            players: Some(players.to_owned()),
            path: member.name.clone(),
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
                && s.players.is_none()
                && !required_domains.insert(s.domain.as_str())
        });
    writeln!(
        output,
        "pub struct {name}<M: recording::WriteMode = recording::LiteralInput> {{"
    )
    .unwrap();
    for s in &slots {
        let kind = if s.players.is_some() { "Role" } else { "Field" };
        let ty = format!("M::{kind}<{}>", s.domain);
        let ty = if s.member.container == ProjectedContainer::Sequence {
            format!("Vec<{ty}>")
        } else {
            ty
        };
        writeln!(output, "pub(crate) {}: Option<{ty}>,", s.member.name).unwrap();
    }
    writeln!(output, "__mode: std::marker::PhantomData<M>,\n}}").unwrap();
    for mode in ["LiteralInput", "ManagerInput"] {
        writeln!(output, "impl std::fmt::Debug for {name}<recording::{mode}> {{ fn fmt(&self, f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {{ let mut debug=f.debug_struct({name:?});").unwrap();
        for slot in &slots {
            let field = &slot.member.name;
            writeln!(output, "debug.field({field:?}, &self.{field});").unwrap();
        }
        writeln!(output, "debug.finish() }} }}").unwrap();

        writeln!(
            output,
            "impl Clone for {name}<recording::{mode}> {{ fn clone(&self) -> Self {{ Self {{"
        )
        .unwrap();
        for s in &slots {
            let copy = s.member.container == ProjectedContainer::Scalar
                && (matches!(s.domain.as_str(), "i64" | "bool" | "f64")
                    || (mode == "LiteralInput" && s.players.is_some()));
            let clone = if copy { "" } else { ".clone()" };
            writeln!(output, "{0}:self.{0}{clone},", s.member.name).unwrap();
        }
        writeln!(output, "__mode:std::marker::PhantomData }} }} }}").unwrap();
    }
    for mode in ["RecordingInput", "ManagerInput"] {
        writeln!(output,"impl From<{name}> for {name}<recording::{mode}> {{ fn from(__tb_value:{name})->Self {{ Self {{").unwrap();
        for s in &slots {
            let field = &s.member.name;
            let val = format!("__tb_value.{field}");
            let val = if s.players.is_some() {
                s.map(&val, "|never| match never {}")
            } else if mode == "RecordingInput" {
                s.map(&val, "recording::Argument::Scalar")
            } else {
                val
            };
            writeln!(output, "{field}: {val},").unwrap();
        }
        writeln!(output, "__mode:std::marker::PhantomData }} }} }}").unwrap();
    }
    writeln!(output, "impl<M: recording::WriteMode> {name}<M> {{").unwrap();
    writeln!(output, "pub fn build(self) -> Result<Self,ValidationError> where Self: Clone + IntoEncodedCreate {{ IntoEncodedCreate::into_encoded_create(Clone::clone(&self))?; Ok(self) }}").unwrap();
    for s in &slots {
        let field = &s.member.name;
        let input = s.input_type("M", "N");
        let sequence = s.member.container == ProjectedContainer::Sequence;
        let param = if sequence {
            format!("impl IntoIterator<Item=impl recording::WriteInputFor<{input}>>")
        } else {
            format!("impl recording::WriteInputFor<{input}>")
        };
        let assign = if sequence {
            "Some(value.into_iter().map(|v| recording::WriteInputFor::into_write_input(v).0).collect())"
        } else {
            "Some(recording::WriteInputFor::into_write_input(value).0)"
        };
        writeln!(output,"pub fn {field}<N:recording::WriteMode>(self,value:{param})->{name}<N> where Self:Into<{name}<N>> {{ let mut next=Into::into(self); next.{field}={assign}; next }}").unwrap();
    }
    writeln!(output, "}}").unwrap();
    let required: Vec<_> = slots
        .iter()
        .filter(|s| s.member.required && !named)
        .collect();
    let mut generics = Vec::new();
    let mut params = Vec::new();
    let mut bounds = Vec::new();
    let mut body = String::new();
    let mut before = "recording::LiteralInput".to_owned();
    for (i, s) in required.iter().enumerate() {
        let after = format!("M{i}");
        generics.push(format!("{after}:recording::WriteMode"));
        bounds.push(format!("{name}<{before}>:Into<{name}<{after}>>"));
        let input = s.input_type(&before, &after);
        let field = &s.member.name;
        params.push(if s.member.container == ProjectedContainer::Sequence {
            format!("{field}:impl IntoIterator<Item=impl recording::WriteInputFor<{input}>>")
        } else {
            format!("{field}:impl recording::WriteInputFor<{input}>")
        });
        write!(body, ".{field}({field})").unwrap();
        before = after;
    }
    let generics = if generics.is_empty() {
        String::new()
    } else {
        format!("<{}>", generics.join(", "))
    };
    let bounds = if bounds.is_empty() {
        String::new()
    } else {
        format!("where {}", bounds.join(", "))
    };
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
    writeln!(output,"impl {owner} {{ #[doc = {doc:?}] #[doc(hidden)] #[allow(clippy::new_ret_no_self,clippy::too_many_arguments)] pub fn new{generics}({})->{name}<{before}> {bounds} {{ {name}::<recording::LiteralInput> {{",params.join(", ")).unwrap();
    for s in &slots {
        writeln!(output, "{}: Default::default(),", s.member.name).unwrap();
    }
    writeln!(output, "__mode:std::marker::PhantomData }}{body} }} }}").unwrap();

    // Decode and encode through the same checked, schema-derived record used by the codec.
    let mode = if !roles.is_empty() {
        "ManagerInput"
    } else {
        "LiteralInput"
    };
    if mode == "ManagerInput" {
        writeln!(output,"impl sealed::Sealed for {name} {{}} impl IntoEncodedCreate for {name} {{ fn into_encoded_create(self)->Result<EncodedCreate,ValidationError> {{ IntoEncodedCreate::into_encoded_create(<{name}<recording::ManagerInput> as From<Self>>::from(self)) }} }}").unwrap();
    }
    writeln!(output,"impl sealed::Sealed for {name}<recording::{mode}> {{}}\nimpl IntoEncodedCreate for {name}<recording::{mode}> {{ fn into_encoded_create(self)->Result<EncodedCreate,ValidationError> {{").unwrap();
    let mut arguments = Vec::new();
    for s in &slots {
        let field = &s.member.name;
        let wrapper = &s.member.value;
        let mut val = format!("self.{field}");
        if s.member.required {
            val.push_str(&format!(
                ".ok_or_else(|| ValidationError::new({field:?}, type_bridge::ErrorCode::MISSING_REQUIRED_MEMBER))?"
            ));
        }
        if !s.member.required && s.member.container == ProjectedContainer::Sequence {
            val.push_str(".unwrap_or_default()");
        }
        if s.players.is_none() {
            // A non-finite double is refused at its field, named as a step
            // write names it.
            let path = &s.path;
            let double = |v: &str| {
                format!(
                    "CanonicalDouble::try_new({v}).map_err(|e| prefix_validation_path(e, &ValidationPath::root().join({path:?})))"
                )
            };
            let make = if s.domain == "f64" {
                format!("|v| {}.and_then({wrapper}::new)", double("v"))
            } else {
                format!("{wrapper}::new")
            };
            val = if s.member.container == ProjectedContainer::Sequence {
                format!("{val}.into_iter().map({make}).collect::<Result<Vec<_>,_>>()?")
            } else if !s.member.required {
                format!("{val}.map({make}).transpose()?")
            } else if s.domain == "f64" {
                format!("{wrapper}::new({}?)?", double(&val))
            } else {
                format!("{wrapper}::new({val})?")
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
    writeln!(output,"impl MaterializeCreate for {name}<recording::{mode}> {{ type Schema=crate::AppSchema; fn materialize_create(value:&DecodedCreate,path:&ValidationPath)->Result<Self,ValidationError> {{ let __tb_checked={checked}::materialize_create(value,path)?; Ok(Self {{").unwrap();
    for s in &slots {
        let field = &s.member.name;
        let scalar = if s.players.is_some() {
            "v.clone()"
        } else if s.domain == "f64" {
            "v.value().get()"
        } else if matches!(s.domain.as_str(), "i64" | "bool") {
            "*v.value()"
        } else {
            "v.value().clone()"
        };
        let val = if s.players.is_some() {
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
    writeln!(output, "__mode:std::marker::PhantomData }}) }} }}").unwrap();
    Ok(())
}
