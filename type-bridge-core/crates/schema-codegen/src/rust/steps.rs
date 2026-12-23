//! The generated step layer: each model's field kinds, `get`, `all`,
//! `where_`, `exact`, `insert` and `put`, and the per-model traits that
//! give a binding its field values and an insert its setters.
//!
//! `Binding` and `Insert` belong to the `type_bridge` crate, so per-model
//! methods on them are traits (`{Model}Fields`, `{Model}Insert`) that
//! `use <package>::*` brings into scope.
use super::render::{
    concrete_descendants, facet_error, header, model, render_rustdoc, role_owner_and_union,
    rust_literal, scalar_type,
};
use crate::required_scalar_result;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::id::{TypeId, TypeKind};
use type_bridge_contract::projection::{
    FunctionProjection, ModelProjection, ProjectedContainer, ProjectedTypeRef, RuntimeProjection,
};
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::value::ValueTypeTag;

/// The library names a consumer of the package uses with `use <package>::*`.
pub(super) const REEXPORTS: &[&str] = &[
    "IntoPlan",
    "RowStage",
    "collect",
    "count",
    "cross",
    "max",
    "mean",
    "median",
    "min",
    "optional",
    "plan",
    "reachable",
    "select",
    "std",
    "sum",
];

/// The canonical value domain of a field, as `type_bridge::step` names it.
fn domain(projection: &RuntimeProjection, field: &OwnsFactId) -> Result<ValueTypeTag, Diagnostic> {
    let id = TypeId::new(TypeKind::Attribute, field.attribute().label().as_str())?;
    projection.models()[&id]
        .declaration()
        .value_type()
        .ok_or_else(|| facet_error("step field has no scalar domain"))
}

/// The family type a model's inclusive binding reads as, when it has one.
fn family(
    projection: &RuntimeProjection,
    model: &ModelProjection,
) -> Result<Option<String>, Diagnostic> {
    let descendants = concrete_descendants(projection, model.id())?;
    Ok(
        (descendants.len() >= 2 || (model.declaration().is_abstract() && !descendants.is_empty()))
            .then(|| format!("{}Family", model.target_name().as_str())),
    )
}

pub(super) fn render(projection: &RuntimeProjection) -> Result<String, Diagnostic> {
    let mut output = String::from(header());
    // Library types are spelled out: a schema may name a model or an
    // attribute `Insert`, `Binding` or `Expr`.
    output.push_str("//! Plans as typed step values over this package's models.\n\n#[allow(unused_imports)]\nuse crate::*;\n");
    let _ = writeln!(
        output,
        "pub use type_bridge::step::{{{}}};\n",
        REEXPORTS.join(", ")
    );
    for id in projection.emission().model_shells() {
        if !matches!(id.kind(), TypeKind::Entity | TypeKind::Relation) {
            continue;
        }
        let model = model(projection, id)?;
        render_model(&mut output, projection, model)?;
    }
    for function in projection.functions().values() {
        if let Some(result) = required_scalar_result(function.returns()) {
            render_function(&mut output, projection, function, result)?;
        }
    }
    Ok(output)
}

fn render_function(
    output: &mut String,
    projection: &RuntimeProjection,
    function: &FunctionProjection,
    result: ValueTypeTag,
) -> Result<(), Diagnostic> {
    let mut parameters = Vec::new();
    let mut args = Vec::new();
    for parameter in function.parameters() {
        let name = parameter.target_name().as_str();
        match parameter.type_ref() {
            ProjectedTypeRef::Model(m)
                if matches!(m.id().kind(), TypeKind::Entity | TypeKind::Relation) =>
            {
                let model = model(projection, m.id())?.target_name().as_str();
                parameters.push(format!("{name}: &type_bridge::step::Binding<impl type_bridge::__codegen::NominalUpcast<crate::{model}, Schema = crate::AppSchema>>"));
                args.push(format!("{name}.__function_argument()"));
            }
            ProjectedTypeRef::Scalar(domain) => {
                parameters.push(format!(
                    "{name}: impl type_bridge::step::Arg<{}, crate::AppSchema>",
                    scalar_type(*domain)
                ));
                args.push(format!("{name}.__value()"));
            }
            _ => return Ok(()),
        }
    }
    if let Some(doc) = crate::documentation_annotation(function.annotations()) {
        render_rustdoc(output, doc);
    }
    let label = function.id().label().as_str();
    let _ = writeln!(
        output,
        "/// Call the scalar schema function `{label}` in a step expression.\npub fn {}({}) -> type_bridge::step::Expr<Option<{}>, crate::AppSchema> {{ type_bridge::step::Expr::__function({}, [{}]) }}",
        function.target_name().as_str(),
        parameters.join(", "),
        scalar_type(result),
        rust_literal(label),
        args.join(", ")
    );
    Ok(())
}

fn render_model(
    output: &mut String,
    projection: &RuntimeProjection,
    model: &ModelProjection,
) -> Result<(), Diagnostic> {
    let name = model.target_name().as_str();
    let tokens = model.query_tokens();
    let family = family(projection, model)?;
    let concrete = !model.declaration().is_abstract();

    // Each field's kind on this model: what `set` may do with it.
    for field in tokens.fields().values() {
        let value = super::render::projected_type(
            projection,
            super::render::projected_field_value(model, field.id())?,
        )?;
        let kind = if field.is_key() {
            "Key"
        } else if field.multiplicity().container() != ProjectedContainer::Scalar {
            "Multiple"
        } else if field.multiplicity().required() {
            "Required"
        } else {
            "Optional"
        };
        let _ = writeln!(
            output,
            "impl type_bridge::__codegen::FieldKind<{name}> for {value} {{ type Kind = type_bridge::step::{kind}; }}"
        );
    }

    // How its bindings play roles.
    if concrete {
        let _ = writeln!(
            output,
            "impl type_bridge::__codegen::Playing for {name} {{ type Root = {name}; type Mode = type_bridge::__codegen::Exact; }}"
        );
    }
    if let Some(family) = &family {
        let _ = writeln!(
            output,
            "impl type_bridge::__codegen::Playing for {family} {{ type Root = {name}; type Mode = type_bridge::__codegen::Subtypes; }}"
        );
    }

    if concrete && let Some(field) = projection.step_key(model.id()) {
        let key = tokens.fields()[field].target_name().as_str();
        let row = family.as_deref().unwrap_or(name);
        let _ = writeln!(
            output,
            "impl type_bridge::step::WritePlayer<{row}> for {name} {{ fn __binding(&self) -> type_bridge::step::Binding<{row}> {{ Self::get(self.{key}().value().to_owned()) }} }}"
        );
        if let Some(reference) = model.reference_read().target_name() {
            let reference = reference.as_str();
            let _ = writeln!(
                output,
                "impl type_bridge::step::WritePlayer<{row}> for {reference} {{ fn __binding(&self) -> type_bridge::step::Binding<{row}> {{ self.{key}().map_or_else(type_bridge::step::Binding::__missing_player_key, |key| {name}::get(key.value().to_owned())) }} }}"
            );
        }
    }

    // Class-level bindings.
    let _ = writeln!(output, "impl {name} {{");
    if concrete || family.is_some() {
        let row = family.as_deref().unwrap_or(name);
        if let Some(key_id) = projection.step_key(model.id()) {
            let key_name = tokens.fields()[key_id].target_name().as_str();
            let token = key_name.to_ascii_uppercase();
            let tag = domain(projection, key_id)?;
            let ty = scalar_type(tag);
            let _ = writeln!(
                output,
                "/// The `{name}` or subtype whose key `{key_name}` equals `{key_name}`, one per answer row.\npub fn get({key_name}: impl type_bridge::step::Arg<{ty}, crate::AppSchema, Card = type_bridge::step::One>) -> type_bridge::step::Binding<{row}> {{ type_bridge::step::Binding::__get(Self::{token}, {key_name}) }}"
            );
            if concrete {
                let _ = writeln!(
                    output,
                    "/// Match the key on exactly [`{name}`].\npub fn get_exact({key_name}: impl type_bridge::step::Arg<{ty}, crate::AppSchema, Card = type_bridge::step::One>) -> type_bridge::step::Binding<{name}> {{ type_bridge::step::Binding::__get_exact(Self::{token}, {key_name}) }}"
                );
            }
        }
        let _ = writeln!(
            output,
            "/// Every `{name}` and its subtypes, read as [`{row}`].\npub fn all() -> type_bridge::step::Binding<{row}> {{ type_bridge::step::Binding::__all() }}\n/// Every matching `{name}` or subtype.\npub fn where_(condition: impl Into<type_bridge::step::Cond<type_bridge::step::Binding<{row}>>>) -> type_bridge::step::Binding<{row}> {{ Self::all().where_(condition.into()) }}"
        );
    }
    if concrete && family.is_some() {
        let _ = writeln!(
            output,
            "/// Every thing of exactly [`{name}`].\npub fn exact() -> type_bridge::step::Binding<{name}> {{ type_bridge::step::Binding::__exact() }}"
        );
    }
    // Every constructible model has inserts. TypeDB has no ordered list
    // write, so the plan refuses one that sets an ordered member.
    let setters = if concrete && model.create().enabled() {
        let (constructors, setters) = render_creates(projection, model)?;
        output.push_str(&constructors);
        setters
    } else {
        String::new()
    };
    output.push_str("}\n");
    output.push_str(&setters);

    // A family binding takes the conditions and fields of its root and the
    // root's supertypes.
    if let Some(family) = &family {
        let mut upcasts = BTreeSet::new();
        upcasts.insert(name.to_owned());
        for upcast in model.complete_read().nominal_upcasts() {
            upcasts.insert(
                super::render::model(projection, upcast)?
                    .target_name()
                    .as_str()
                    .to_owned(),
            );
        }
        for upcast in upcasts {
            let _ = writeln!(
                output,
                "impl type_bridge::__codegen::NominalUpcast<{upcast}> for {family} {{}}"
            );
        }
    }

    // Field values of a binding.
    if !tokens.fields().is_empty() {
        let mut declarations = String::new();
        let mut bodies = String::new();
        for (id, field) in tokens.fields() {
            if field.multiplicity().container() != ProjectedContainer::Scalar {
                continue;
            }
            let field_name = field.target_name().as_str();
            let token = field_name.to_ascii_uppercase();
            let ty = scalar_type(domain(projection, id)?);
            let (cell, nullable) = if field.is_key() || field.multiplicity().required() {
                (ty.to_owned(), "")
            } else {
                (format!("Option<{ty}>"), ".into()")
            };
            let _ = writeln!(
                declarations,
                "  /// The binding's `{field_name}`.\n  fn {field_name}(&self) -> type_bridge::step::Expr<{cell}, crate::AppSchema>;"
            );
            let _ = writeln!(
                bodies,
                "  fn {field_name}(&self) -> type_bridge::step::Expr<{cell}, crate::AppSchema> {{ self.__field({name}::{token}){nullable} }}"
            );
        }
        let _ = writeln!(
            output,
            "/// Field values of a [`{name}`] binding.\npub trait {name}Fields {{\n{declarations}}}"
        );
        let mut targets = Vec::new();
        if concrete {
            targets.push(name.to_owned());
        }
        targets.extend(family.clone());
        for target in targets {
            let _ = writeln!(
                output,
                "impl {name}Fields for type_bridge::step::Binding<{target}> {{\n{bodies}}}"
            );
        }
    }
    Ok(())
}

/// A member of an insert: a field or a role, required or not.
struct Member {
    name: String,
    token: String,
    required: bool,
    sequence: bool,
    /// The field's domain, or the role's player union.
    kind: MemberKind,
}

enum MemberKind {
    Field(&'static str),
    Role(String),
}

/// The `insert` and `put` constructors, and the setter trait of the
/// members they do not take.
fn render_creates(
    projection: &RuntimeProjection,
    model: &ModelProjection,
) -> Result<(String, String), Diagnostic> {
    let mut output = String::new();
    let name = model.target_name().as_str();
    let tokens = model.query_tokens();
    let mut members = Vec::new();
    for field in model.create().fields() {
        let field_name = tokens.fields()[field.token()].target_name().as_str();
        members.push(Member {
            name: field_name.to_owned(),
            token: field_name.to_ascii_uppercase(),
            required: field.multiplicity().required(),
            sequence: field.multiplicity().container() != ProjectedContainer::Scalar,
            kind: MemberKind::Field(scalar_type(domain(projection, field.token())?)),
        });
    }
    let mut required_players = BTreeSet::new();
    let mut overlapping_roles = false;
    for (id, role) in model.create().roles() {
        let token = &tokens.roles()[id];
        let (_, players) = role_owner_and_union(projection, token.role())?;
        if role.multiplicity().required() {
            overlapping_roles |= role
                .players()
                .iter()
                .any(|player| !required_players.insert(player.id()));
        }
        members.push(Member {
            name: token.target_name().as_str().to_owned(),
            token: token.target_name().as_str().to_ascii_uppercase(),
            required: role.multiplicity().required(),
            sequence: role.multiplicity().container() != ProjectedContainer::Scalar,
            kind: MemberKind::Role(players.to_owned()),
        });
    }
    // The constructor rule of the create input: required members are
    // positional unless two of them could be swapped unnoticed (the same
    // scalar domain, or overlapping players); then every member is a
    // setter and the type tracks which required setters have been called.
    let mut required_domains = BTreeSet::new();
    let named = overlapping_roles
        || members.iter().any(|member| match member.kind {
            MemberKind::Field(domain) => {
                member.required && !member.sequence && !required_domains.insert(domain)
            }
            MemberKind::Role(_) => false,
        });

    // The fourth Insert type argument is a nested tuple of required setter
    // states. Positional constructors use its default, the complete state ().
    let slots = members
        .iter()
        .filter(|member| named && member.required)
        .count();
    let slot_tuple = |slot: &dyn Fn(usize) -> String| {
        (0..slots).rev().fold("()".to_owned(), |rest, index| {
            format!("({}, {rest})", slot(index))
        })
    };
    // Empty and fully populated constructors share the same tuple shape.
    // A private alias keeps that shape out of each single and bulk signature.
    let mut state_alias = String::new();
    let (unset, complete) = if slots == 0 {
        (String::new(), String::new())
    } else {
        let mut alias = format!("__Tb{name}Required");
        while projection
            .config()
            .type_name_overrides()
            .iter()
            .any(|item| item.name().as_str() == alias)
        {
            alias.push('_');
        }
        let tuple = slot_tuple(&|_| "Slot".to_owned());
        let _ = writeln!(state_alias, "type {alias}<Slot> = {tuple};");
        (
            format!(", {alias}<type_bridge::step::Unset>"),
            format!(", {alias}<type_bridge::step::IsSet>"),
        )
    };
    // A required list can receive an empty iterator through either constructor.
    let lists = model
        .create()
        .fields()
        .iter()
        .filter(|field| {
            field.multiplicity().required()
                && field.multiplicity().container() != ProjectedContainer::Scalar
        })
        .map(|field| {
            let token = &tokens.fields()[field.token()];
            format!(
                "(Self::{}.owns_id_json(), {:?})",
                token.target_name().as_str().to_ascii_uppercase(),
                super::render::field_path(model.id(), token.declaring_id())
            )
        })
        .collect::<Vec<_>>();
    let family = family(projection, model)?;
    for (method, verb, answer) in [
        ("insert", "New", "Self"),
        ("put", "Put", family.as_deref().unwrap_or("Self")),
        ("put_exact", "PutExact", "Self"),
    ] {
        let mut generics = Vec::new();
        let mut params = Vec::new();
        let mut bounds = Vec::new();
        let mut body = String::from("type_bridge::step::Insert::__new()");
        let mut card = "type_bridge::step::One".to_owned();
        if !lists.is_empty() {
            let _ = write!(body, ".__requires(&[{}])", lists.join(", "));
        }
        if named {
            body.push_str(".__state()");
        } else {
            for (index, member) in members.iter().filter(|member| member.required).enumerate() {
                let parameter = &member.name;
                match &member.kind {
                    MemberKind::Field(domain) => {
                        generics.push(format!(
                            "A{index}: type_bridge::step::Arg<{domain}, crate::AppSchema>"
                        ));
                        if member.sequence {
                            params.push(format!("{parameter}: impl IntoIterator<Item = A{index}>"));
                        } else {
                            params.push(format!("{parameter}: A{index}"));
                        }
                        card = if index == 0 {
                            "A0::Card".to_owned()
                        } else {
                            format!("<{card} as type_bridge::step::Card>::Join<A{index}::Card>")
                        };
                        let write = if member.sequence {
                            "__fields"
                        } else {
                            "__field"
                        };
                        let _ = write!(body, ".{write}(Self::{}, {parameter})", member.token);
                    }
                    MemberKind::Role(players) => {
                        generics.push(format!("P{index}: type_bridge::__codegen::Playing"));
                        params.push(format!(
                            "{parameter}: &impl type_bridge::step::WritePlayer<P{index}>"
                        ));
                        bounds.push(format!(
                            "{players}: type_bridge::__codegen::RoleWritePlayer<P{index}::Root, P{index}::Mode>"
                        ));
                        let _ = write!(body, ".__player(Self::{}, {parameter})", member.token);
                    }
                }
            }
        }
        let generics = if generics.is_empty() {
            String::new()
        } else {
            format!("<{}>", generics.join(", "))
        };
        let bounds = if bounds.is_empty() {
            String::new()
        } else {
            format!(" where {}", bounds.join(", "))
        };
        let members_doc = if named {
            "Set every required member with its named setter."
        } else {
            "Pass required members as arguments and set optional members with their setters."
        };
        let _ = writeln!(
            output,
            "/// Build a `{method}` for `{name}`. {members_doc} It answers the models it writes, one per row.\n#[allow(clippy::type_complexity, clippy::too_many_arguments)]\npub fn {method}{generics}({}) -> type_bridge::step::Insert<{name}, {card}, type_bridge::step::{verb}{unset}>{bounds} {{ {body} }}",
            params.join(", ")
        );
        let _ = writeln!(
            output,
            "/// Build a `{method}` for `{name}` from fields and player keys in `value`: a [`type_bridge::Create`] loaded from JSON, or a read `{name}`. It writes what `{method}` with those fields named writes.\npub fn {method}_from(value: impl type_bridge::IntoCreate<{name}>) -> type_bridge::step::Insert<{name}, type_bridge::step::One, type_bridge::step::{verb}{complete}> {{ type_bridge::step::Insert::__from_create(value).__state() }}"
        );
        let relation = model.id().kind() == TypeKind::Relation;
        if relation || crate::supports_scalar_plan_writes(model) {
            let (action, answers) = match (method != "insert", relation) {
                (true, _) => ("Put", "the models TypeDB answers for every row it puts"),
                (false, false) => ("Insert", "one model per input row in order"),
                (false, true) => (
                    "Insert",
                    "the relations each statement inserts, in TypeDB's order (for equal rows see \"How often a write runs\" in the query-plan reference)",
                ),
            };
            let _ = writeln!(
                output,
                "/// {action} rows built with [`Self::{method}`], literal fields and any players, as a standalone write, answering {answers}.\npub fn {method}_many(rows: impl IntoIterator<Item = type_bridge::step::Insert<Self, type_bridge::step::One, type_bridge::step::{verb}{complete}>>) -> type_bridge::step::Plan<Vec<{answer}>, type_bridge::step::Write, crate::AppSchema> {{ type_bridge::step::Insert::__many(rows) }}"
            );
        }
    }

    // Setters for the members the constructor does not take.
    let setters = members
        .iter()
        .filter(|member| named || !member.required)
        .collect::<Vec<_>>();
    if setters.is_empty() {
        return Ok((output, String::new()));
    }
    let mut declarations = String::new();
    let mut bodies = String::new();
    let current = if slots == 0 {
        String::new()
    } else {
        format!(", {}", slot_tuple(&|index| format!("S{index}")))
    };
    let mut slot = 0;
    for member in setters {
        let setter = &member.name;
        // The state after this setter: its slot set, when it is required.
        let (after, set) = if member.required {
            let index = slot;
            slot += 1;
            let after = slot_tuple(&|other| {
                if other == index {
                    "type_bridge::step::IsSet".to_owned()
                } else {
                    format!("S{other}")
                }
            });
            (format!(", {after}"), ".__state()")
        } else {
            (current.clone(), "")
        };
        let each = if member.sequence {
            " One value per call."
        } else {
            ""
        };
        match &member.kind {
            MemberKind::Field(domain) if member.sequence => {
                let signature = format!(
                    "fn {setter}<A: type_bridge::step::Arg<{domain}, crate::AppSchema>>(self, values: impl IntoIterator<Item = A>) -> type_bridge::step::Insert<crate::{name}, C::Join<A::Card>, V{after}>"
                );
                let _ = writeln!(
                    declarations,
                    "  /// Set the values of `{setter}`.\n  {signature};"
                );
                let _ = writeln!(
                    bodies,
                    "  {signature} {{ self.__fields(crate::{name}::{}, values){set} }}",
                    member.token
                );
            }
            MemberKind::Field(domain) => {
                let signature = format!(
                    "fn {setter}<A: type_bridge::step::Arg<{domain}, crate::AppSchema>>(self, value: A) -> type_bridge::step::Insert<crate::{name}, C::Join<A::Card>, V{after}>"
                );
                let _ = writeln!(declarations, "  /// Set `{setter}`.\n  {signature};");
                let _ = writeln!(
                    bodies,
                    "  {signature} {{ self.__field(crate::{name}::{}, value){set} }}",
                    member.token
                );
            }
            MemberKind::Role(players) => {
                let signature = format!(
                    "fn {setter}<P: type_bridge::__codegen::Playing>(self, player: &impl type_bridge::step::WritePlayer<P>) -> type_bridge::step::Insert<crate::{name}, C, V{after}> where {players}: type_bridge::__codegen::RoleWritePlayer<P::Root, P::Mode>"
                );
                let _ = writeln!(
                    declarations,
                    "  /// Link `player` as `{setter}`.{each}\n  {signature};"
                );
                let _ = writeln!(
                    bodies,
                    "  {signature} {{ self.__player(crate::{name}::{}, player){set} }}",
                    member.token
                );
            }
        }
    }
    let params = (0..slots)
        .map(|index| format!(", S{index}"))
        .collect::<String>();
    let setters = format!(
        "{state_alias}/// Setters of an insert of [`{name}`].\n#[allow(clippy::type_complexity)]\npub trait {name}Insert<C: type_bridge::step::Card, V{params}> {{\n{declarations}}}\nimpl<C: type_bridge::step::Card, V: type_bridge::step::Verb{params}> {name}Insert<C, V{params}> for type_bridge::step::Insert<crate::{name}, C, V{current}> {{\n{bodies}}}\n"
    );
    Ok((output, setters))
}

#[cfg(test)]
mod tests {
    use type_bridge_contract::projection::RUST_TYPE_RESERVED_NAMES;

    /// A package re-exports these names at its root, so a schema cannot
    /// take them.
    #[test]
    fn reexported_step_names_are_reserved() {
        for name in super::REEXPORTS {
            assert!(RUST_TYPE_RESERVED_NAMES.contains(name), "{name}");
        }
    }
}
