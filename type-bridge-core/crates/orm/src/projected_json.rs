//! A model in application JSON: an object keyed by the schema's labels,
//! each value spelled as TypeDB's `fetch` prints it.
//!
//! Loading ends in [`ProjectedCreate::try_new`], so a JSON document meets
//! exactly the checks every other create value meets, with the same codes.

use std::collections::BTreeMap;

use serde_json::value::RawValue;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::TypeId;
use type_bridge_contract::projection::ProjectedContainer;
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticDetailValue, SdkDiagnosticName, SdkDiagnosticPathSegment, SdkExecutionDiagnostic,
    SdkQueryDiagnosticIdentity,
};
use type_bridge_schema_compat::{parse_json_value, print_json_value};

use crate::projected_model::{
    ProjectedAttributeValue, ProjectedCreate, ProjectedThing, attribute_type_for_field,
    diagnostic_at, field_path, require_creatable_thing_model,
};
use crate::runtime_projection::InstalledRuntimeProjection;

impl ProjectedCreate {
    /// Load a create value from one JSON object keyed by the schema's labels.
    ///
    /// Each key is the label of an attribute the model owns, as `fetch`
    /// prints it (`in-stock`, not `in_stock`). A value is one JSON value or
    /// an array of them, spelled as
    /// [`parse_json_value`]
    /// reads it; `null` is the same as leaving the key out. A document from
    /// `fetch { $x.* }` loads as it is. Unknown keys and values that do not
    /// spell their field's value type are refused here, naming the key or
    /// the field; every schema rule is then checked by [`Self::try_new`].
    pub fn try_from_json(
        installed: &InstalledRuntimeProjection,
        type_id: TypeId,
        json: &str,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let model = require_creatable_thing_model(installed, &type_id)?;
        let malformed = || {
            diagnostic_at(
                ErrorCode::RECORD_JSON_MALFORMED,
                "The record JSON is not one JSON object with distinct keys",
                vec![SdkDiagnosticPathSegment::Type(type_id.clone())],
            )
        };
        let Entries(entries) = serde_json::from_str(json).map_err(|_| malformed())?;
        // `fetch` never prints a key twice; keeping either value would drop the other.
        let mut object = BTreeMap::new();
        for (key, value) in entries {
            if object.insert(key, value).is_some() {
                return Err(malformed());
            }
        }
        let mut fields = Vec::new();
        for (key, json) in object {
            let Some(field) = model
                .create()
                .fields()
                .iter()
                .find(|field| field.token().attribute().label().as_str() == key)
            else {
                return Err(unknown_key(&type_id, &key));
            };
            let field_id = field.token();
            let path = field_path(&type_id, field_id);
            let attribute_type = attribute_type_for_field(field_id);
            let value_type = installed
                .projection()
                .models()
                .get(&attribute_type)
                .and_then(|attribute| attribute.declaration().value_type())
                .ok_or_else(|| {
                    diagnostic_at(
                        ErrorCode::PROJECTED_ATTRIBUTE_DOMAIN_MISSING,
                        "The projected attribute omits its canonical scalar domain",
                        path.clone(),
                    )
                })?;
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
                let value =
                    ProjectedAttributeValue::try_new(installed, attribute_type.clone(), value)
                        .map_err(|diagnostic| {
                            diagnostic
                                .try_with_path_prefix(path.clone())
                                .expect("a field path fits the SDK contract")
                        })?;
                values.push(value);
            }
            fields.push((field_id.clone(), values));
        }
        // Role players attach here, as `(RoleId, Vec<ProjectedReference>)`
        // pairs, once the record form names players by their key fields.
        Self::try_new(installed, type_id, fields, Vec::new())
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
        let model = installed.projection().models().get(self.type_id());
        let mut members = BTreeMap::new();
        for (field_id, values) in self.fields() {
            if values.is_empty() {
                continue;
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
        // Role players attach here, once a player prints by its key fields.
        let members = members
            .into_iter()
            .map(|(label, value)| {
                let label = serde_json::to_string(label).expect("a label serializes");
                format!("{label}:{value}")
            })
            .collect::<Vec<_>>();
        Ok(format!("{{{}}}", members.join(",")))
    }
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
        "The record JSON key is not the label of a field of the model",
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
