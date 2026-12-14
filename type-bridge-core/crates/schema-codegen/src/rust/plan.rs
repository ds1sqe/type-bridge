//! Generated nominal authoring helpers over the shared SDK recorder.
use super::render::{
    concrete_descendants, facet_error, header, model, role_owner_and_union, scalar_type,
};
use std::fmt::Write as _;
use type_bridge_contract::codec::to_canonical_json;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::id::{TypeId, TypeKind};
use type_bridge_contract::projection::{ProjectedContainer, RuntimeProjection};
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::value::ValueTypeTag;

pub(super) fn scalar(
    projection: &RuntimeProjection,
    field: &OwnsFactId,
) -> Result<&'static str, Diagnostic> {
    let id = TypeId::new(TypeKind::Attribute, field.attribute().label().as_str())?;
    let tag = projection.models()[&id]
        .declaration()
        .value_type()
        .ok_or_else(|| facet_error("plan field has no scalar domain"))?;
    Ok(if tag == ValueTypeTag::Double {
        "f64"
    } else {
        scalar_type(tag)
    })
}

pub(super) fn render(projection: &RuntimeProjection) -> Result<String, Diagnostic> {
    let mut output = String::from(header());
    if !projection
        .models()
        .keys()
        .any(|id| matches!(id.kind(), TypeKind::Entity | TypeKind::Relation))
    {
        return Ok(output);
    }
    output.push_str("use crate::*;\nuse type_bridge::__legacy::plan::recording;\nuse type_bridge::__codegen::{Exact, SelectionMode, Subtypes};\n\n/// A recorded plan over this schema.\npub type Plan<R> = type_bridge::__legacy::plan::Plan<R, AppSchema>;\n\n");
    for id in projection.emission().model_shells() {
        let model = model(projection, id)?;
        if !matches!(id.kind(), TypeKind::Entity | TypeKind::Relation) {
            continue;
        }
        let name = model.target_name().as_str();
        let token_type = model
            .query_tokens()
            .target_name()
            .ok_or_else(|| facet_error("query token name is absent"))?
            .as_str();
        let roles = model
            .complete_read()
            .roles()
            .keys()
            .map(|id| {
                Ok(format!(
                    "({:?}, {})",
                    String::from_utf8(to_canonical_json(id)?)
                        .map_err(|_| facet_error("non UTF-8 role identity"))?,
                    false
                ))
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?
            .join(", ");
        let roles = format!("&[{roles}]");
        let _ = writeln!(
            output,
            "pub struct {name}Handle<'rec, Mode: SelectionMode = Exact> {{ __tb_handle: recording::Handle<'rec, {name}, Mode> }}\nimpl<Mode: SelectionMode> Clone for {name}Handle<'_, Mode> {{ fn clone(&self) -> Self {{ Self {{ __tb_handle: self.__tb_handle.clone() }} }} }}\nimpl<Mode: SelectionMode> recording::BoundModel for {name}Handle<'_, Mode> {{ type Model = {name}; type Mode = Mode; fn player_reference(&self) -> type_bridge::Result<recording::PlayerReference> {{ recording::BoundModel::player_reference(&self.__tb_handle) }} }}\nimpl<Mode: SelectionMode> {name}Handle<'_, Mode> {{"
        );
        for (id, field) in model.query_tokens().fields() {
            let ty = scalar(projection, id)?;
            let field = field.target_name().as_str();
            let token = field.to_ascii_uppercase();
            let _ = writeln!(
                output,
                "pub fn {field}(&self) -> recording::Value<{ty}> {{ self.__tb_handle.value({token_type}::{token}.owns_id_json()) }}"
            );
        }
        let _ = writeln!(
            output,
            "pub fn where_<C: recording::FilterFor<{name}, Mode>>(self, condition: C) -> Self {{ Self {{ __tb_handle: self.__tb_handle.where_(condition) }} }}\npub fn models(&self) -> Plan<Vec<<Mode as recording::ModelSelection<{name}>>::Output>> where Mode: recording::ModelSelection<{name}> {{ self.__tb_handle.models({roles}) }}\npub fn delete(&self) -> Plan<type_bridge::__legacy::plan::Matched> {{ self.__tb_handle.delete() }}\npub fn set(&self) -> {name}Set<'_, Mode> {{ {name}Set {{ __tb_handle: self }} }}\n}}"
        );
        let _ = writeln!(
            output,
            "pub struct {name}Set<'a, Mode: SelectionMode = Exact> {{ __tb_handle: &'a {name}Handle<'a, Mode> }}\nimpl<Mode: SelectionMode> {name}Set<'_, Mode> {{"
        );
        for (id, field) in model.query_tokens().fields() {
            if field.is_key() || field.multiplicity().container() != ProjectedContainer::Scalar {
                continue;
            }
            let ty = scalar(projection, id)?;
            let field = field.target_name().as_str();
            let token = field.to_ascii_uppercase();
            let _ = writeln!(
                output,
                "pub fn {field}(self, value: impl Into<recording::Argument<{ty}>>) -> Self {{ self.__tb_handle.__tb_handle.set({token_type}::{token}.owns_id_json(), value); self }}"
            );
        }
        let _ = writeln!(
            output,
            "pub fn models(self) -> Plan<Vec<<Mode as recording::ModelSelection<{name}>>::Output>> where Mode: recording::ModelSelection<{name}> {{ self.__tb_handle.models() }}\n}}"
        );
        let _ = writeln!(
            output,
            "impl<Mode: SelectionMode + recording::ModelSelection<{name}>> From<{name}Set<'_, Mode>> for Plan<Vec<Mode::Output>> {{ fn from(value: {name}Set<'_, Mode>) -> Self {{ value.models() }} }}"
        );
        let _ = writeln!(
            output,
            "impl<Mode: SelectionMode + recording::ModelSelection<{name}>> {name}Handle<'_, Mode> {{\npub fn unset<Owner, V>(&self, field: FieldToken<Owner, V>) -> Plan<Vec<Mode::Output>> where {name}: NominalUpcast<Owner>, Owner: Model<Schema = AppSchema> {{ self.__tb_handle.unset(field.owns_id_json()); self.models() }}\npub fn delete_returning(&self) -> Plan<Vec<Mode::Output>> {{ let result = self.models(); self.__tb_handle.delete(); result }}\n}}"
        );
        let link_roles = model
            .query_tokens()
            .roles()
            .values()
            .filter(|role| role.multiplicity().collection_mode().is_unordered())
            .collect::<Vec<_>>();
        if !link_roles.is_empty() {
            let _ = writeln!(
                output,
                "impl<Mode: SelectionMode> {name}Handle<'_, Mode> {{\npub fn link(&self) -> {name}Link<'_, Mode> {{ {name}Link {{ __tb_handle: self, __tb_unlink: false }} }}\npub fn unlink(&self) -> {name}Link<'_, Mode> {{ {name}Link {{ __tb_handle: self, __tb_unlink: true }} }}\n}}\npub struct {name}Link<'a, Mode: SelectionMode = Exact> {{ __tb_handle: &'a {name}Handle<'a, Mode>, __tb_unlink: bool }}\nimpl<Mode: SelectionMode> {name}Link<'_, Mode> {{"
            );
            for role in link_roles {
                let field = role.target_name().as_str();
                let (_, players) = role_owner_and_union(projection, role.role())?;
                let token = field.to_ascii_uppercase();
                let _ = writeln!(
                    output,
                    "pub fn {field}(self, value: &dyn recording::Player<{players}>) -> Self {{ self.__tb_handle.__tb_handle.link({token_type}::{token}, value, self.__tb_unlink); self }}"
                );
            }
            let _ = writeln!(
                output,
                "pub fn models(self) -> Plan<Vec<Mode::Output>> where Mode: recording::ModelSelection<{name}> {{ self.__tb_handle.models() }}\n}}"
            );
        }
        let _ = writeln!(output, "impl {name} {{");
        let field_count = model.query_tokens().fields().len();
        let _ = writeln!(
            output,
            "#[doc(hidden)]\n/// Begin a named match; call `.handle()` after supplying its fields.\npub fn matching_by(p: &recording::Recording<AppSchema>) -> {name}Match<'_> {{ {name}Match {{ __tb_handle: {name}Handle {{ __tb_handle: p.matching::<Self>(false, None) }}, __tb_seen: [false; {field_count}] }} }}"
        );
        let keys = model
            .query_tokens()
            .fields()
            .iter()
            .filter(|(_, field)| field.is_key())
            .collect::<Vec<_>>();
        if let [(id, key)] = keys.as_slice() {
            let ty = scalar(projection, id)?;
            let field = key.target_name().as_str();
            let token = field.to_ascii_uppercase();
            let _ = writeln!(
                output,
                "#[doc(hidden)]\npub fn matching(p: &recording::Recording<AppSchema>, key: impl Into<{ty}>) -> {name}Handle<'_> {{ {name}Handle {{ __tb_handle: p.matching::<Self>(false, None).key({token_type}::{token}.owns_id_json(), key.into()) }} }}"
            );
        } else {
            let _ = writeln!(
                output,
                "#[doc(hidden)]\npub fn matching(p: &recording::Recording<AppSchema>) -> {name}Handle<'_> {{ {name}Handle {{ __tb_handle: p.matching::<Self>(false, None) }} }}"
            );
        }
        let _ = writeln!(
            output,
            "#[doc(hidden)]\npub fn __subtypes(p: &recording::Recording<AppSchema>) -> {name}Handle<'_, Subtypes> {{ {name}Handle {{ __tb_handle: p.subtypes::<Self>(None) }} }}"
        );
        let _ = writeln!(
            output,
            "#[doc(hidden)]\npub fn by_iid<'rec>(p: &'rec recording::Recording<AppSchema>, iid: &type_bridge::Iid) -> {name}Handle<'rec, Subtypes> {{ {name}Handle {{ __tb_handle: p.subtypes::<Self>(Some(iid)) }} }}\n}}"
        );
        let _ = writeln!(
            output,
            "pub struct {name}Match<'rec> {{ __tb_handle: {name}Handle<'rec>, __tb_seen: [bool; {field_count}] }}\nimpl<'rec> {name}Match<'rec> {{\npub fn handle(self) -> {name}Handle<'rec> {{ self.__tb_handle }}"
        );
        for (index, (id, field)) in model.query_tokens().fields().iter().enumerate() {
            let ty = scalar(projection, id)?;
            let field = field.target_name().as_str();
            let token = field.to_ascii_uppercase();
            let _ = writeln!(
                output,
                "pub fn {field}(mut self, value: impl Into<recording::Comparable<{ty}>>) -> Self {{ if self.__tb_seen[{index}] {{ self.__tb_handle.__tb_handle.duplicate_match_field(); return self; }} self.__tb_seen[{index}] = true; let condition = self.__tb_handle.__tb_handle.value::<{ty}>({token_type}::{token}.owns_id_json()).eq(value); self.__tb_handle = self.__tb_handle.where_(condition); self }}"
            );
        }
        output.push_str("}\n");
        creates(&mut output, projection, model, token_type, &roles)?;
        if !model.declaration().is_abstract() {
            let _ = writeln!(
                output,
                "impl recording::ModelResult for {name} {{ type Model = Self; type Mode = Exact; }}"
            );
        }
        let descendants = concrete_descendants(projection, id)?;
        if descendants.len() >= 2 || (model.declaration().is_abstract() && !descendants.is_empty())
        {
            let _ = writeln!(
                output,
                "impl recording::ModelResult for {name}Family {{ type Model = {name}; type Mode = Subtypes; }}"
            );
        }
    }
    Ok(output)
}

fn creates(
    output: &mut String,
    projection: &RuntimeProjection,
    model: &type_bridge_contract::projection::ModelProjection,
    token_type: &str,
    roles: &str,
) -> Result<(), Diagnostic> {
    if !crate::supports_scalar_plan_writes(model) {
        return Ok(());
    }
    let name = model.target_name().as_str();
    if model.id().kind() == TypeKind::Entity {
        let _ = writeln!(output, "impl {name} {{");
        for (method, put) in [("__insert_many", false), ("__put_many", true)] {
            let _ = writeln!(
                output,
                "#[doc(hidden)]\npub fn {method}(p: &recording::Recording<AppSchema>, rows: impl IntoIterator<Item = crate::create::{name}New<recording::LiteralInput>>) -> Plan<Vec<Self>> {{\nlet rows = rows.into_iter().map(|values| {{"
            );
            if model.create().fields().is_empty() {
                output.push_str("let _ = values; Vec::new()\n");
            } else {
                output.push_str("vec![\n");
                for field in model.create().fields() {
                    let name = model.query_tokens().fields()[field.token()]
                        .target_name()
                        .as_str();
                    if field.multiplicity().required() {
                        let path = super::render::field_path(
                            model.id(),
                            model.query_tokens().fields()[field.token()].declaring_id(),
                        );
                        let _ = writeln!(
                            output,
                            "values.{name}.map(recording::Scalar::into_plan_scalar).or_else(|| {{ p.missing_required(type_bridge::ErrorCode::MISSING_REQUIRED_FIELD, {path:?}); None }}),"
                        );
                    } else {
                        let _ = writeln!(
                            output,
                            "values.{name}.map(recording::Scalar::into_plan_scalar),"
                        );
                    }
                }
                output.push_str("]\n");
            }
            let columns = model
                .create()
                .fields()
                .iter()
                .map(|field| {
                    let name = model.query_tokens().fields()[field.token()]
                        .target_name()
                        .as_str();
                    format!("{token_type}::{}.owns_id_json()", name.to_ascii_uppercase())
                })
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(
                output,
                "}}).collect();\np.bulk::<Self>({put}, &[{columns}], rows).models(p, {roles})\n}}"
            );
        }
        output.push_str("}\n");
    }
    let _ = writeln!(output, "impl {name} {{");
    for (method, put) in [("__insert", false), ("__put", true)] {
        let _ = writeln!(
            output,
            "#[doc(hidden)]\npub fn {method}(p: &recording::Recording<AppSchema>, values: impl recording::WriteInputFor<crate::create::{name}New<recording::RecordingInput>>) -> Plan<Vec<{name}>> {{\nlet values = recording::WriteInputFor::into_write_input(values); let created = p.create::<Self>({put});"
        );
        if model.create().fields().is_empty() && model.create().roles().is_empty() {
            output.push_str("let _ = values;\n");
        }
        for field in model.create().fields() {
            let ty = scalar(projection, field.token())?;
            let field_name = model.query_tokens().fields()[field.token()]
                .target_name()
                .as_str();
            if field.multiplicity().required() {
                let token = field_name.to_ascii_uppercase();
                let path = super::render::field_path(
                    model.id(),
                    model.query_tokens().fields()[field.token()].declaring_id(),
                );
                let _ = writeln!(
                    output,
                    "if let Some(value) = values.{field_name} {{ created.field::<{ty}>(p, {token_type}::{token}.owns_id_json(), value); }} else {{ p.missing_required(type_bridge::ErrorCode::MISSING_REQUIRED_FIELD, {path:?}); }}"
                );
            } else {
                let token = field_name.to_ascii_uppercase();
                let _ = writeln!(
                    output,
                    "if let Some(value) = values.{field_name} {{ created.field::<{ty}>(p, {token_type}::{token}.owns_id_json(), value); }}"
                );
            }
        }
        for (id, create) in model.create().roles() {
            let field = model.query_tokens().roles()[id].target_name().as_str();
            let missing_role = format!(
                "p.missing_required(type_bridge::ErrorCode::MISSING_REQUIRED_ROLE, {:?});",
                super::render::role_path(model.id(), model.query_tokens().roles()[id].role())
            );
            let token = field.to_ascii_uppercase();
            let statement = format!("created.player_reference(p, {token_type}::{token}, value);");
            if create.multiplicity().container() != ProjectedContainer::Scalar {
                let missing = if create.multiplicity().required() {
                    format!(" else {{ {missing_role} }}")
                } else {
                    String::new()
                };
                let _ = writeln!(
                    output,
                    "if let Some(players) = values.{field} {{ for value in players {{ {statement} }} }}{missing}"
                );
            } else if !create.multiplicity().required() {
                let _ = writeln!(
                    output,
                    "if let Some(value) = values.{field} {{ {statement} }}"
                );
            } else {
                let token = field.to_ascii_uppercase();
                let _ = writeln!(
                    output,
                    "if let Some(value) = values.{field} {{ created.player_reference(p, {token_type}::{token}, value); }} else {{ {missing_role} }}"
                );
            }
        }
        let _ = writeln!(output, "created.models(p, {roles})\n}}");
    }
    output.push_str("}\n");
    Ok(())
}
