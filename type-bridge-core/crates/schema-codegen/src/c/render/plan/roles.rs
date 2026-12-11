//! Nominal role inputs for unordered player edits.
use super::*;
use crate::RoleUse;
use std::collections::BTreeSet;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::TypeId;

pub(super) fn roles(
    model: &ModelProjection,
) -> impl Iterator<Item = (usize, &RoleTokenProjection)> {
    model
        .query_tokens()
        .roles()
        .values()
        .enumerate()
        .filter(|(_, role)| {
            role.multiplicity().collection_mode().is_unordered()
                && !role.accepted_players().is_empty()
        })
}
pub(super) fn escaped_member(
    prefix: &str,
    target: &TargetIdentifier,
) -> Result<String, Diagnostic> {
    let raw = projected_member_suffix(prefix, target)?;
    Ok(if AUTHORING_KEYWORDS.contains(&raw) {
        format!("{raw}zk")
    } else {
        raw.to_owned()
    })
}
/// A role's player models where a binding stands for its player: its
/// concrete players and the abstract models TypeDB admits there.
pub(super) fn players(
    projection: &RuntimeProjection,
    role: &RoleTokenProjection,
    role_use: RoleUse,
) -> Result<BTreeSet<TypeId>, Diagnostic> {
    let mut players = crate::abstract_role_players(projection, role.accepted_players(), role_use)
        .map_err(|message| {
        Diagnostic::new(ErrorCode::C_EMITTER_ROLE_PLAYER_MISSING, message)
    })?;
    players.extend(role.accepted_players().iter().cloned());
    Ok(players)
}
/// The role's player unions: the write one, and the condition one when it
/// admits more players (`<rel>_plan_<role>_match_t`).
fn unions(
    projection: &RuntimeProjection,
    role: &RoleTokenProjection,
) -> Result<Vec<(RoleUse, BTreeSet<TypeId>)>, Diagnostic> {
    let write = players(projection, role, RoleUse::Write)?;
    let condition = players(projection, role, RoleUse::Condition)?;
    let mut unions = Vec::new();
    if condition.len() > 1 && condition != write {
        unions.push((RoleUse::Condition, condition));
    }
    if write.len() > 1 {
        unions.push((RoleUse::Write, write));
    }
    Ok(unions)
}
pub(super) fn carrier(
    projection: &RuntimeProjection,
    model: &ModelProjection,
    role: &RoleTokenProjection,
    prefix: &str,
    role_use: RoleUse,
) -> Result<String, Diagnostic> {
    let players = players(projection, role, role_use)?;
    if players.len() == 1 {
        return name(
            &projection.models()[players.first().expect("one player")],
            "handle_t",
        );
    }
    let union = match role_use {
        RoleUse::Condition if players != self::players(projection, role, RoleUse::Write)? => {
            "match"
        }
        _ => "player",
    };
    let base = name(
        model,
        &format!(
            "plan_{}_{union}",
            escaped_member(prefix, role.target_name())?
        ),
    )?;
    generated_symbol(&base, "t")
}
/// Union carriers for roles with several player models, shared by both layers.
pub(super) fn carrier_symbols(
    projection: &RuntimeProjection,
    prefix: &str,
) -> Result<Vec<String>, Diagnostic> {
    let mut symbols = Vec::new();
    for model in models(projection).filter(|model| roles(model).next().is_some()) {
        for (_, role) in roles(model) {
            for (role_use, _) in unions(projection, role)? {
                symbols.push(carrier(projection, model, role, prefix, role_use)?);
            }
        }
    }
    Ok(symbols)
}
/// The recording's link and unlink names.
pub(super) fn legacy_symbols(projection: &RuntimeProjection) -> Result<Vec<String>, Diagnostic> {
    let mut symbols = Vec::new();
    for model in models(projection).filter(|model| roles(model).next().is_some()) {
        for &suffix in type_bridge_contract::projection::C_PLAN_ROLE_SUFFIXES {
            symbols.push(name(model, suffix)?);
        }
    }
    Ok(symbols)
}
pub(super) fn render_carrier_types(
    output: &mut String,
    projection: &RuntimeProjection,
    prefix: &str,
) -> Result<(), Diagnostic> {
    for model in models(projection).filter(|model| roles(model).next().is_some()) {
        for (_, role) in roles(model) {
            for (role_use, players) in unions(projection, role)? {
                let ty = carrier(projection, model, role, prefix, role_use)?;
                let _ = writeln!(output, "typedef union {ty} {{");
                for player in &players {
                    let player = &projection.models()[player];
                    let _ = writeln!(
                        output,
                        "{} {};",
                        name(player, "handle_t")?,
                        escaped_member(prefix, player.target_name())?
                    );
                }
                let _ = writeln!(output, "}} {ty};");
            }
        }
    }
    Ok(())
}
pub(super) fn render_link_types(
    output: &mut String,
    projection: &RuntimeProjection,
    prefix: &str,
) -> Result<(), Diagnostic> {
    for model in models(projection).filter(|model| roles(model).next().is_some()) {
        let link = name(model, "link_t")?;
        let unlink = name(model, "unlink_t")?;
        let _ = writeln!(
            output,
            "/* Zero means no change. Arrays are borrowed only for this call; the recording retains their player IDs. */\ntypedef struct {link} {{"
        );
        for (_, role) in roles(model) {
            let ty = carrier(projection, model, role, prefix, RoleUse::Write)?;
            let member = escaped_member(prefix, role.target_name())?;
            if role.multiplicity().container() == ProjectedContainer::Scalar {
                let _ = writeln!(output, "{ty} {member};");
            } else {
                let _ = writeln!(output, "const {ty} *{member}; size_t {member}_count;");
            }
        }
        let _ = writeln!(output, "}} {link};\ntypedef {link} {unlink};");
    }
    Ok(())
}
pub(super) fn render_create_members(
    output: &mut String,
    projection: &RuntimeProjection,
    model: &ModelProjection,
    prefix: &str,
    members: &mut BTreeSet<String>,
) -> Result<(), Diagnostic> {
    for (_, role) in
        roles(model).filter(|(_, role)| model.create().roles().contains_key(role.role()))
    {
        let ty = carrier(projection, model, role, prefix, RoleUse::Write)?;
        let member = escaped_member(prefix, role.target_name())?;
        if !members.insert(member.clone()) {
            return Err(Diagnostic::new(
                ErrorCode::C_EMITTER_GENERATED_SYMBOL_COLLISION,
                "generated C struct members collide",
            ));
        }
        if role.multiplicity().container() == ProjectedContainer::Scalar {
            let _ = writeln!(output, "{ty} {member};");
        } else {
            if !members.insert(format!("{member}_count")) {
                return Err(Diagnostic::new(
                    ErrorCode::C_EMITTER_GENERATED_SYMBOL_COLLISION,
                    "generated C struct members collide",
                ));
            }
            let _ = writeln!(output, "const {ty} *{member}; size_t {member}_count;");
        }
    }
    Ok(())
}
pub(super) fn render_functions(
    output: &mut String,
    projection: &RuntimeProjection,
    prefix: &str,
) -> Result<(), Diagnostic> {
    for model in models(projection).filter(|model| roles(model).next().is_some()) {
        for (suffix, native) in [
            ("link", "type_bridge_plan_builder_link"),
            ("unlink", "type_bridge_plan_builder_delete_player"),
        ] {
            let function = name(model, suffix)?;
            let values = name(model, &format!("{suffix}_t"))?;
            let handle = name(model, "handle_t")?;
            let _ = writeln!(output, "static inline type_bridge_status_t {function}(type_bridge_plan_builder_t *p, {handle} h, const {values} *values) {{
                type_bridge_status_t status = type_bridge_plan_builder_require_open(p); if (status != TYPE_BRIDGE_STATUS_OK) return status; status = type_bridge_plan_builder_check_handle(p, h.recording, h.binding); if (status != TYPE_BRIDGE_STATUS_OK) return status;
                if (values == NULL) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;");
            render_assignments(output, projection, model, prefix, Some(native), false)?;
            output.push_str("return status;\n}\n");
        }
    }
    Ok(())
}

/// All nominal handles share a common initial sequence, accessible through
/// any member of the union. Its ordinal identifies the supplied player.
pub(super) fn player_handle(
    projection: &RuntimeProjection,
    role: &RoleTokenProjection,
    prefix: &str,
    value: &str,
    role_use: RoleUse,
) -> Result<(String, String), Diagnostic> {
    let players = players(projection, role, role_use)?;
    if players.len() == 1 {
        return Ok((value.to_owned(), "true".to_owned()));
    }
    let first = players.first().expect("multi-player role");
    let member = escaped_member(prefix, projection.models()[first].target_name())?;
    let handle = format!("{value}.{member}");
    let mut ordinals = Vec::new();
    for player in &players {
        let ordinal = model_token_ordinal(projection, player)?;
        ordinals.push(format!("{handle}.model_ordinal == {ordinal}u"));
    }
    Ok((handle, ordinals.join(" || ")))
}

pub(super) fn render_assignments(
    output: &mut String,
    projection: &RuntimeProjection,
    model: &ModelProjection,
    prefix: &str,
    native: Option<&str>,
    create_only: bool,
) -> Result<(), Diagnostic> {
    for (_, role) in roles(model)
        .filter(|(_, role)| !create_only || model.create().roles().contains_key(role.role()))
        .filter(|(_, role)| role.multiplicity().container() == ProjectedContainer::Sequence)
    {
        let member = escaped_member(prefix, role.target_name())?;
        let _ = writeln!(
            output,
            "if (values->{member}_count > SIZE_MAX / sizeof(*values->{member}) || (values->{member}_count != 0u && values->{member} == NULL)) return TYPE_BRIDGE_STATUS_INVALID_ARGUMENT;"
        );
    }
    for (index, role) in roles(model)
        .filter(|(_, role)| !create_only || model.create().roles().contains_key(role.role()))
    {
        let member = escaped_member(prefix, role.target_name())?;
        let sequence = role.multiplicity().container() == ProjectedContainer::Sequence;
        let value = if sequence {
            let _ = writeln!(
                output,
                "{{ size_t index; for (index = 0u; index < values->{member}_count; ++index) {{"
            );
            format!("values->{member}[index]")
        } else {
            format!("values->{member}")
        };
        let (player, accepted) = player_handle(projection, role, prefix, &value, RoleUse::Write)?;
        if let Some(function) = native {
            let _ = writeln!(output, "if ({player}.recording != NULL) {{
                status = type_bridge_plan_builder_check_handle(p, {player}.recording, ({accepted}) ? {player}.binding : UINT32_MAX); if (status != TYPE_BRIDGE_STATUS_OK) return status;
                status = {function}(p, h.binding, type_bridge_plan_builder_model_role(p, h.model_ordinal, {index}u), {player}.binding); if (status != TYPE_BRIDGE_STATUS_OK) return status; }}");
        } else {
            let [add_input, preflight] = generated_alias_helper_symbols(prefix)?;
            let _ = writeln!(output, "if ({player}.recording != NULL) {{ count = 0u;
                {add_input}(inputs, &count, TYPE_BRIDGE_GENERATED_INPUT_PLAN_BUILDER, {player}.recording, 1u);
                status = {preflight}(inputs, count, out, sizeof(*out), marker_output, marker_output_size); if (status != TYPE_BRIDGE_STATUS_OK) return status; }}");
        }
        if sequence {
            output.push_str("} }\n");
        }
    }
    Ok(())
}
