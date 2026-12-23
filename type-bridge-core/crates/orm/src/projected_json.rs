//! A model in application JSON: an object keyed by the schema's labels,
//! each value spelled as TypeDB's `fetch` prints it.
//!
//! Loading ends in [`ProjectedCreate::try_new`], so a JSON document meets
//! exactly the checks every other create value meets, with the same codes.

use std::collections::BTreeMap;

use serde_json::value::RawValue;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{RoleId, TypeId};
use type_bridge_contract::projection::{CreateRoleProjection, ProjectedContainer};
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticDetailValue, SdkDiagnosticName, SdkDiagnosticPathSegment, SdkExecutionDiagnostic,
    SdkQueryDiagnosticIdentity,
};
use type_bridge_contract::value::ValueTypeTag;
use type_bridge_schema_compat::{parse_json_value, print_json_value};

use crate::projected_model::{
    ProjectedAttributeValue, ProjectedCreate, ProjectedReference, ProjectedThing,
    attribute_type_for_field, diagnostic_at, field_path, require_creatable_thing_model, role_path,
};
use crate::runtime_projection::InstalledRuntimeProjection;

impl ProjectedCreate {
    /// Read a JSON array of records for one standalone list write.
    /// The scalar parser receives each field's original text, as for one record.
    pub fn step_rows_from_json(
        installed: &InstalledRuntimeProjection,
        type_id: &TypeId,
        json: &str,
    ) -> Result<Vec<type_bridge_contract::query_steps::Row>, SdkExecutionDiagnostic> {
        require_creatable_thing_model(installed, type_id)?;
        let path = vec![SdkDiagnosticPathSegment::Type(type_id.clone())];
        let texts = serde_json::from_str::<Vec<&RawValue>>(json).map_err(|_| {
            diagnostic_at(
                ErrorCode::RECORD_JSON_MALFORMED,
                "The list write requires an array of records",
                path,
            )
        })?;
        texts
            .into_iter()
            .enumerate()
            .map(|(index, raw)| {
                Self::try_from_json(installed, type_id.clone(), raw.get())
                    .and_then(|create| create.step_row(installed))
                    .map_err(|error| {
                        error
                            .try_with_path_prefix([SdkDiagnosticPathSegment::Index(index as u64)])
                            .unwrap_or_else(|_| SdkExecutionDiagnostic::internal_failure())
                    })
            })
            .collect()
    }

    /// Load a create value from one JSON object keyed by the schema's labels.
    ///
    /// Each key is the label of an attribute the model owns, as `fetch`
    /// prints it (`in-stock`, not `in_stock`). A value is one JSON value or
    /// an array of them, spelled as
    /// [`parse_json_value`]
    /// reads it; `null` is the same as leaving the key out. A document from
    /// `fetch { $x.* }` loads as it is. Unknown keys and values that do not
    /// spell their field's value type are refused here, naming the key or
    /// the field. A role holds one key object or an array of key objects.
    /// Add `"$type"` with the schema type label to disambiguate players
    /// that have the same key label. [`Self::try_new`] checks the result.
    pub fn try_from_json(
        installed: &InstalledRuntimeProjection,
        type_id: TypeId,
        json: &str,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let model = require_creatable_thing_model(installed, &type_id)?;
        let object = members(json, &[SdkDiagnosticPathSegment::Type(type_id.clone())])?;
        let mut fields = Vec::new();
        let mut roles = Vec::new();
        for (key, json) in object {
            let field = model
                .create()
                .fields()
                .iter()
                .find(|field| field.token().attribute().label().as_str() == key);
            if let Some((id, role)) = model
                .create()
                .roles()
                .iter()
                .find(|(id, _)| id.label().as_str() == key)
            {
                let path = role_path(&type_id, id);
                if field.is_some() {
                    return Err(ambiguous_member(path));
                }
                if json.get() == "null" {
                    continue;
                }
                let players = if json.get().starts_with('[') {
                    let list: Vec<&RawValue> =
                        serde_json::from_str(json.get()).map_err(|_| malformed(&path))?;
                    let mut players = Vec::with_capacity(list.len());
                    for (index, value) in list.into_iter().enumerate() {
                        let mut path = path.clone();
                        path.push(SdkDiagnosticPathSegment::Index(index as u64));
                        players.push(read_player(installed, role, value, path)?);
                    }
                    players
                } else {
                    vec![read_player(installed, role, json, path)?]
                };
                roles.push((id.clone(), players));
                continue;
            }
            let Some(field) = field else {
                return Err(unknown_key(&type_id, &key));
            };
            let field_id = field.token();
            let path = field_path(&type_id, field_id);
            let value_type = domain(installed, field_id, &path)?;
            let array = match json.get().as_bytes().first() {
                Some(b'n') => continue,
                Some(b'[') => Some(
                    serde_json::from_str::<Vec<&RawValue>>(json.get())
                        .expect("a JSON array holds JSON values"),
                ),
                _ => None,
            };
            // Only a collection of vectors can use [] for zero values.
            let list = array.filter(|items| {
                value_type.vector_length().is_none()
                    || if items.is_empty() {
                        field.multiplicity().container() != ProjectedContainer::Scalar
                    } else {
                        items.iter().all(|item| item.get().starts_with('['))
                    }
            });
            let indexed = list.is_some();
            let texts = list.unwrap_or_else(|| vec![json]);
            let mut values = Vec::with_capacity(texts.len());
            for (index, text) in texts.into_iter().enumerate() {
                let mut path = path.clone();
                if indexed {
                    path.push(SdkDiagnosticPathSegment::Index(
                        u64::try_from(index).unwrap_or(u64::MAX),
                    ));
                }
                let value = parse_attribute(installed, field_id, value_type, text, path)?;
                values.push(value);
            }
            fields.push((field_id.clone(), values));
        }
        Self::try_new(installed, type_id, fields, roles)
    }
}

impl ProjectedThing {
    /// Print this thing as one JSON object keyed by the schema's labels,
    /// the way `fetch { $x.* }` prints it.
    ///
    /// Keys are sorted, a field with no value is left out, and a field
    /// that may hold more than one value prints an array. Values print as
    /// [`print_json_value`]
    /// prints them. [`ProjectedCreate::try_from_json`] loads the result.
    pub fn to_json(
        &self,
        installed: &InstalledRuntimeProjection,
    ) -> Result<String, SdkExecutionDiagnostic> {
        self.validate_for(installed)?;
        print_record(
            installed,
            self.type_id(),
            self.fields(),
            self.roles()
                .iter()
                .map(|(role, players)| (role, players.iter().map(|player| player.reference()))),
        )
    }
}

impl ProjectedCreate {
    /// Print the same application JSON for an authored record as for a read model.
    pub fn to_json(
        &self,
        installed: &InstalledRuntimeProjection,
    ) -> Result<String, SdkExecutionDiagnostic> {
        self.validate_for(installed)?;
        print_record(
            installed,
            self.type_id(),
            self.fields(),
            self.roles()
                .iter()
                .map(|(role, players)| (role, players.iter())),
        )
    }
}

fn print_record<'a, I>(
    installed: &InstalledRuntimeProjection,
    id: &TypeId,
    fields: &BTreeMap<OwnsFactId, Vec<ProjectedAttributeValue>>,
    roles: impl Iterator<Item = (&'a RoleId, I)>,
) -> Result<String, SdkExecutionDiagnostic>
where
    I: ExactSizeIterator<Item = &'a ProjectedReference>,
{
    let model = installed.projection().models().get(id);
    let mut members = BTreeMap::new();
    for (field_id, values) in fields {
        if values.is_empty() {
            continue;
        }
        if let Some(role) = model.and_then(|model| {
            model
                .create()
                .roles()
                .keys()
                .find(|role| role.label().as_str() == field_id.attribute().label().as_str())
        }) {
            return Err(ambiguous_member(role_path(id, role)));
        }
        let printed = values
            .iter()
            .map(|value| print_json_value(value.value()))
            .collect::<Vec<_>>();
        let container = model
            .and_then(|model| model.query_tokens().fields().get(field_id))
            .map(|token| token.multiplicity().container());
        let text = match (container, printed.as_slice()) {
            (Some(ProjectedContainer::Scalar), [value]) => value.clone(),
            _ => format!("[{}]", printed.join(",")),
        };
        members.insert(field_id.attribute().label().as_str(), text);
    }
    for (role, players) in roles {
        if players.len() == 0 {
            continue;
        }
        let path = role_path(id, role);
        let label = role.label().as_str();
        if model.is_some_and(|model| {
            model
                .create()
                .fields()
                .iter()
                .any(|field| field.token().attribute().label().as_str() == label)
        }) {
            return Err(ambiguous_member(path));
        }
        let input = model
            .and_then(|model| model.create().roles().get(role))
            .ok_or_else(|| {
                diagnostic_at(
                    ErrorCode::ROLE_NOT_CREATABLE,
                    "The role has no record input",
                    path.clone(),
                )
            })?;
        let mut printed = Vec::with_capacity(players.len());
        for player in players {
            let (field, key) = player.player_key(installed)?;
            let name = field.attribute().label().as_str();
            let value = print_json_value(key.value());
            let label = serde_json::to_string(name).expect("a label serializes");
            let tag = if unique_player(installed, input, name, None) == Some(player.type_id()) {
                String::new()
            } else {
                let name = serde_json::to_string(player.type_id().label().as_str())
                    .expect("a label serializes");
                format!("\"$type\":{name},")
            };
            printed.push(format!("{{{tag}{label}:{value}}}"));
        }
        let text = match (input.multiplicity().container(), printed.as_slice()) {
            (ProjectedContainer::Scalar, [one]) => one.clone(),
            _ => format!("[{}]", printed.join(",")),
        };
        members.insert(label, text);
    }
    let members = members
        .into_iter()
        .map(|(label, value)| {
            let label = serde_json::to_string(label).expect("a label serializes");
            format!("{label}:{value}")
        })
        .collect::<Vec<_>>();
    Ok(format!("{{{}}}", members.join(",")))
}

fn malformed(path: &[SdkDiagnosticPathSegment]) -> SdkExecutionDiagnostic {
    diagnostic_at(
        ErrorCode::RECORD_JSON_MALFORMED,
        "The record JSON requires an object with distinct keys",
        path.to_vec(),
    )
}

fn ambiguous_member(path: Vec<SdkDiagnosticPathSegment>) -> SdkExecutionDiagnostic {
    diagnostic_at(
        ErrorCode::RECORD_JSON_MALFORMED,
        "A role and a field share a label. Pass named step inputs",
        path,
    )
}

fn members<'a>(
    json: &'a str,
    path: &[SdkDiagnosticPathSegment],
) -> Result<BTreeMap<String, &'a RawValue>, SdkExecutionDiagnostic> {
    let Entries(entries) = serde_json::from_str(json).map_err(|_| malformed(path))?;
    let mut object = BTreeMap::new();
    for (key, value) in entries {
        if object.insert(key, value).is_some() {
            return Err(malformed(path));
        }
    }
    Ok(object)
}

fn domain(
    installed: &InstalledRuntimeProjection,
    field: &OwnsFactId,
    path: &[SdkDiagnosticPathSegment],
) -> Result<ValueTypeTag, SdkExecutionDiagnostic> {
    let attribute_type = attribute_type_for_field(field);
    installed
        .projection()
        .models()
        .get(&attribute_type)
        .and_then(|attribute| attribute.declaration().value_type())
        .ok_or_else(|| {
            diagnostic_at(
                ErrorCode::PROJECTED_ATTRIBUTE_DOMAIN_MISSING,
                "The projected attribute omits its canonical scalar domain",
                path.to_vec(),
            )
        })
}

fn parse_attribute(
    installed: &InstalledRuntimeProjection,
    field: &OwnsFactId,
    value_type: ValueTypeTag,
    text: &RawValue,
    path: Vec<SdkDiagnosticPathSegment>,
) -> Result<ProjectedAttributeValue, SdkExecutionDiagnostic> {
    let attribute_type = attribute_type_for_field(field);
    // The SDK diagnostic carries no free text: the core's code is the reason.
    let value = parse_json_value(value_type, text).map_err(|error| {
        SdkExecutionDiagnostic::from_code(error.code())
            .try_with_path_prefix(path.clone())
            .and_then(|diagnostic| {
                diagnostic.try_with_detail(
                    SdkDiagnosticName::new("expected_value_type")
                        .expect("the static detail name is canonical"),
                    SdkDiagnosticDetailValue::ValueType(value_type),
                )
            })
            .expect("a field path and one detail fit the SDK contract")
    })?;
    let value = ProjectedAttributeValue::try_new(installed, attribute_type, value).map_err(
        |diagnostic| {
            diagnostic
                .try_with_path_prefix(path.clone())
                .expect("a field path fits the SDK contract")
        },
    )?;

    Ok(value)
}

fn unique_player<'a>(
    installed: &InstalledRuntimeProjection,
    role: &'a CreateRoleProjection,
    name: &str,
    tag: Option<&str>,
) -> Option<&'a TypeId> {
    let mut candidates = role
        .players()
        .iter()
        .map(|player| player.id())
        .filter(|id| {
            tag.is_none_or(|ty| id.label().as_str() == ty)
                && installed
                    .projection()
                    .step_key(id)
                    .is_some_and(|key| key.attribute().label().as_str() == name)
        });
    let first = candidates.next()?;
    candidates.all(|other| other == first).then_some(first)
}

fn read_player(
    installed: &InstalledRuntimeProjection,
    role: &CreateRoleProjection,
    text: &RawValue,
    mut path: Vec<SdkDiagnosticPathSegment>,
) -> Result<ProjectedReference, SdkExecutionDiagnostic> {
    let mut object = members(text.get(), &path)?;
    let tag = object
        .remove("$type")
        .map(|value| serde_json::from_str::<String>(value.get()))
        .transpose()
        .map_err(|_| malformed(&path))?;
    let Some((label, text)) = object.pop_first() else {
        return Err(diagnostic_at(
            ErrorCode::MISSING_REFERENCE_IDENTITY,
            "A player object needs its key",
            path,
        ));
    };
    if !object.is_empty() {
        return Err(diagnostic_at(
            ErrorCode::AMBIGUOUS_REFERENCE_KEYS,
            "A player object takes one key",
            path,
        ));
    }
    let id = unique_player(installed, role, &label, tag.as_deref()).ok_or_else(|| {
        diagnostic_at(
            ErrorCode::INCOMPATIBLE_ROLE_PLAYER,
            "The key must select one player type. Name the type with $type or pass a binding",
            path.clone(),
        )
    })?;
    let field = installed
        .projection()
        .step_key(id)
        .expect("selected by this key");
    let prefix = path.clone();
    path.extend(field_path(id, field));
    let tag = domain(installed, field, &path)?;
    let value = parse_attribute(installed, field, tag, text, path)?;
    ProjectedReference::try_new(installed, id.clone(), None, vec![(field.clone(), value)]).map_err(
        |error| {
            error
                .try_with_path_prefix(prefix)
                .unwrap_or_else(|_| SdkExecutionDiagnostic::internal_failure())
        },
    )
}

fn unknown_key(type_id: &TypeId, key: &str) -> SdkExecutionDiagnostic {
    let mut path = vec![SdkDiagnosticPathSegment::Type(type_id.clone())];
    // A key that cannot be an identity (it holds a space, say) is still
    // reported, without the key.
    if let Ok(key) = SdkQueryDiagnosticIdentity::new(key) {
        path.push(SdkDiagnosticPathSegment::ContractField(key));
    }
    diagnostic_at(
        ErrorCode::RECORD_JSON_UNKNOWN_KEY,
        "The record JSON key must name a field or role of the model",
        path,
    )
}

/// A JSON object's members in document order, duplicates kept.
struct Entries<'a>(Vec<(String, &'a RawValue)>);

impl<'de: 'a, 'a> serde::Deserialize<'de> for Entries<'a> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Entries<'de>;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = map.next_entry()? {
                    entries.push(entry);
                }
                Ok(Entries(entries))
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}
