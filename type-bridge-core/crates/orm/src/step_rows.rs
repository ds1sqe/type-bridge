//! A committed statement's answer as positional JSON, for bindings that
//! build host models from it without validating it again.
//!
//! [`step_rows`] materializes a [`StepOutcome`]'s models through the
//! installed projection once (the core proves them there) and writes every
//! row as an array of cells in the statement's column order:
//!
//! - a model: `[label, iid, deleted, field.., role..]`, its fields and roles
//!   in the projection's complete-read order. A field or role is its value
//!   or `null` when it holds at most one, else a list.
//! - a role player: `[label, iid, field..]` for a complete player (its
//!   complete-read fields) or `[label, iid, key..]` for a reference (its
//!   reference keys); the role's projection says which.
//! - a value: a string, a decimal string for an integer, a number for a
//!   double (`"-0"` for negative zero), a boolean, or the canonical string
//!   of a decimal, date, datetime or duration, or a vector's elements as
//!   an array of numbers. `null` is an empty column.
//! - a collected column: a list of model cells, in IID order; empty when
//!   no member matches the row.
//!
//! Counts and existence stay `{"kind": "count" | "exists", "value": ..}`;
//! rows are `{"kind": "rows", "rows": [[cell, ..], ..]}`.

use serde_json::{Value as Json, json};
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::TypeId;
use type_bridge_contract::projection::{
    ModelProjection, ProjectedContainer, ProjectedModelForm, ProjectedMultiplicity,
};
use type_bridge_contract::query_plan::QueryOutput;
use type_bridge_contract::query_remote::RemoteValue;
use type_bridge_contract::query_steps::{ResultColumn, StepResult};
use type_bridge_contract::sdk_diagnostic::{SdkDiagnosticMessage, SdkExecutionDiagnostic};
use type_bridge_contract::value::CanonicalValue;

use crate::_registry::DescriptorRegistry;
use crate::AnswerCancellation;
use crate::match_request::PlanFetchCell;
use crate::projected_model::{ProjectedAttributeValue, ProjectedRolePlayer, ProjectedThing};
use crate::projected_query::{ProjectedQueryOrigin, ProjectedQuerySlotValue, ProjectedQueryValue};
use crate::query_plan_exec::PlanAnswer;
use crate::runtime_projection::{InstalledRuntimeProjection, attribute_value_from_canonical};
use crate::step_program::{StepOutcome, StepProgram};
use crate::value::AttributeValue;

fn invariant(message: &'static str) -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::new(
        ErrorCode::INTERNAL_FAILURE,
        SdkDiagnosticMessage::new(message).expect("static step-row message is valid"),
    )
}

/// The projection a statement's models materialize through: the one its
/// [`StepProgram::new`] registry came from.
pub struct RowModels<'a> {
    /// The installed projection.
    pub installed: &'a InstalledRuntimeProjection,
    /// Its model registry.
    pub registry: &'a DescriptorRegistry,
    /// The connection target the models came from.
    pub origin: ProjectedQueryOrigin,
}

/// `outcome` of `program` as positional JSON (see the module docs).
/// `models` is needed only when the statement answers models.
///
/// # Errors
///
/// Returns materialization failures, or `query_remote_answer_kind` when the
/// answer does not have the statement's shape.
pub fn step_rows(
    program: &StepProgram,
    outcome: &StepOutcome,
    models: Option<RowModels<'_>>,
) -> Result<Json, SdkExecutionDiagnostic> {
    step_rows_with_limits(program, outcome, models, Default::default())
}

/// Serialize a committed answer using the same materialization ceilings as its proof.
#[doc(hidden)]
pub fn step_rows_with_limits(
    program: &StepProgram,
    outcome: &StepOutcome,
    models: Option<RowModels<'_>>,
    limits: crate::projected_query::ProjectedQueryMaterializationLimits,
) -> Result<Json, SdkExecutionDiagnostic> {
    match outcome {
        StepOutcome::Count(count) => Ok(json!({"kind": "count", "value": count})),
        StepOutcome::Exists(exists) => Ok(json!({"kind": "exists", "value": exists})),
        StepOutcome::Values(answer) => match answer.as_ref() {
            PlanAnswer::Count(count) | PlanAnswer::Matched(count) => {
                Ok(json!({"kind": "count", "value": count}))
            }
            PlanAnswer::Exists(exists) => Ok(json!({"kind": "exists", "value": exists})),
            PlanAnswer::Rows(rows) => value_rows(program, rows),
            PlanAnswer::Documents(_) => Err(answer_kind()),
        },
        StepOutcome::Models(proof) => {
            let RowModels {
                installed,
                registry,
                origin,
            } = models
                .ok_or_else(|| invariant("a statement answering models needs its projection"))?;
            let (projected, _) = origin.clone().materialize_borrowed_with_budget(
                installed,
                registry,
                proof.request(),
                proof.result(),
                limits,
                &AnswerCancellation::default(),
                None,
            )?;
            let ProjectedQueryValue::Rows { rows: models } = projected else {
                return Err(invariant("a step's models materialize as rows"));
            };
            // Each collected or optional column's models, proved on their own.
            let own_models = |column: &crate::match_request::ColumnModels| {
                let (projected, _) = origin.clone().materialize_borrowed_with_budget(
                    installed,
                    registry,
                    column.request(),
                    column.result(),
                    limits,
                    &AnswerCancellation::default(),
                    None,
                )?;
                let ProjectedQueryValue::Rows { rows } = projected else {
                    return Err(invariant("a step's members materialize as rows"));
                };
                rows.iter()
                    .map(|row| match row.slots().first().map(|slot| slot.value()) {
                        Some(ProjectedQuerySlotValue::One(thing)) => model_cell(installed, thing),
                        _ => Err(invariant("a member cell holds one model")),
                    })
                    .collect::<Result<Vec<_>, _>>()
            };
            let members = proof
                .collections()
                .iter()
                .map(own_models)
                .collect::<Result<Vec<_>, _>>()?;
            let optionals = proof
                .optionals()
                .iter()
                .map(|column| Ok((column, own_models(column)?)))
                .collect::<Result<Vec<_>, SdkExecutionDiagnostic>>()?;
            let shapes = result_columns(program.result());
            let rows = (0..proof.row_count())
                .map(|row| {
                    // The proof's columns are the row's own; collected
                    // columns come from their proofs, in column order.
                    let mut own = proof.columns().iter();
                    let mut collected = proof.collections().iter().zip(&members);
                    shapes
                        .iter()
                        .map(|shape| {
                            if let ResultColumn::Collect { .. } = shape {
                                let (collected, cells) =
                                    collected.next().ok_or_else(answer_kind)?;
                                return collected
                                    .members(row)
                                    .iter()
                                    .map(|member| {
                                        cells.get(*member).cloned().ok_or_else(|| {
                                            invariant("a member cell is outside its proof")
                                        })
                                    })
                                    .collect::<Result<Vec<_>, _>>()
                                    .map(Json::Array);
                            }
                            let binding = own.next().ok_or_else(answer_kind)?;
                            if let Some((column, cells)) = optionals
                                .iter()
                                .find(|(column, _)| column.binding() == *binding)
                            {
                                return match column.members(row) {
                                    [] => Ok(Json::Null),
                                    [model] => cells.get(*model).cloned().ok_or_else(|| {
                                        invariant("an optional cell is outside its proof")
                                    }),
                                    _ => Err(invariant("an optional cell holds one model")),
                                };
                            }
                            match proof.cell(row, *binding) {
                                Some(PlanFetchCell::Scalar(value)) => Ok(scalar(value)),
                                Some(PlanFetchCell::Model { row, slot }) => {
                                    let slot = models
                                        .get(row)
                                        .and_then(|row| row.slots().get(slot))
                                        .ok_or_else(|| {
                                            invariant("a model cell is outside its proof")
                                        })?;
                                    let ProjectedQuerySlotValue::One(thing) = slot.value() else {
                                        return Err(invariant("a model cell holds one model"));
                                    };
                                    model_cell(installed, thing)
                                }
                                None if matches!(
                                    shape,
                                    ResultColumn::Model { optional: true, .. }
                                        | ResultColumn::Value { optional: true }
                                ) =>
                                {
                                    Ok(Json::Null)
                                }
                                None => Err(answer_kind()),
                            }
                        })
                        .collect::<Result<Vec<_>, _>>()
                        .map(Json::Array)
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(json!({"kind": "rows", "rows": rows}))
        }
    }
}

fn answer_kind() -> SdkExecutionDiagnostic {
    SdkExecutionDiagnostic::new(
        ErrorCode::QUERY_REMOTE_ANSWER_KIND,
        SdkDiagnosticMessage::new("answer kind does not match its validated plan")
            .expect("static step-row message is valid"),
    )
}

fn result_columns(result: &StepResult) -> &[ResultColumn] {
    match result {
        StepResult::Rows(columns) | StepResult::Optional(columns) | StepResult::One(columns) => {
            columns
        }
        _ => &[],
    }
}

/// Rows of values (reductions and value selections), in output order.
fn value_rows(program: &StepProgram, rows: &[Json]) -> Result<Json, SdkExecutionDiagnostic> {
    let [plan] = program.plans() else {
        return Err(invariant("a statement answering values has one plan"));
    };
    let QueryOutput::Rows { columns } = plan.output() else {
        return Err(answer_kind());
    };
    let names = columns
        .iter()
        .map(|column| crate::plan_lowering::local_variable(plan.bindings(), *column))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| answer_kind())?;
    let rows = rows
        .iter()
        .map(|row| {
            names
                .iter()
                .map(|name| {
                    match crate::query_plan_exec::row_value(row, name, plan.limits().codec)
                        .map_err(|_| answer_kind())?
                    {
                        RemoteValue::Value { value } | RemoteValue::Attribute { value, .. } => {
                            Ok(scalar(&value))
                        }
                        RemoteValue::Absent => Ok(Json::Null),
                        RemoteValue::Thing { .. } | RemoteValue::Collection { .. } => {
                            Err(answer_kind())
                        }
                    }
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Json::Array)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({"kind": "rows", "rows": rows}))
}

/// One scalar as the module docs describe.
fn scalar(value: &CanonicalValue) -> Json {
    match attribute_value_from_canonical(value) {
        AttributeValue::Long(value) => Json::String(value.to_string()),
        AttributeValue::Double(value) if value == 0.0 && value.is_sign_negative() => {
            Json::String("-0".to_owned())
        }
        // Canonical doubles are finite.
        AttributeValue::Double(value) => serde_json::Number::from_f64(value)
            .map(Json::Number)
            .unwrap_or(Json::Null),
        AttributeValue::Boolean(value) => Json::Bool(value),
        AttributeValue::String(value)
        | AttributeValue::Date(value)
        | AttributeValue::DateTime(value)
        | AttributeValue::DateTimeTZ(value)
        | AttributeValue::Decimal(value)
        | AttributeValue::Duration(value) => Json::String(value),
        // TypeDB prints a vector as an array of its float32 elements.
        AttributeValue::Vector(elements) => Json::Array(
            elements
                .into_iter()
                .filter_map(|element| serde_json::Number::from_f64(f64::from(element)))
                .map(Json::Number)
                .collect(),
        ),
    }
}

fn member(values: Vec<Json>, multiplicity: ProjectedMultiplicity) -> Json {
    // Things are validated against the projection when built, cardinality
    // included; the multiplicity only picks the shape here.
    match multiplicity.container() {
        ProjectedContainer::Scalar => values.into_iter().next().unwrap_or(Json::Null),
        ProjectedContainer::Sequence => Json::Array(values),
    }
}

fn values(values: &[ProjectedAttributeValue]) -> Vec<Json> {
    values.iter().map(|value| scalar(value.value())).collect()
}

fn model<'a>(
    installed: &'a InstalledRuntimeProjection,
    type_id: &TypeId,
) -> Result<&'a ModelProjection, SdkExecutionDiagnostic> {
    installed
        .projection()
        .models()
        .get(type_id)
        .ok_or_else(|| invariant("a projected model is absent from its projection"))
}

/// `[label, iid, deleted, field.., role..]`.
fn model_cell(
    installed: &InstalledRuntimeProjection,
    thing: &ProjectedThing,
) -> Result<Json, SdkExecutionDiagnostic> {
    thing.validate_for(installed)?;
    let model = model(installed, thing.type_id())?;
    let mut cell = vec![
        Json::String(thing.type_id().label().as_str().to_owned()),
        Json::String(thing.iid().to_owned()),
        Json::Bool(thing.is_deleted()),
    ];
    for read in model.complete_read().fields() {
        let projected = thing
            .fields()
            .get(read.token())
            .ok_or_else(|| invariant("a projected model omitted a read field"))?;
        cell.push(member(values(projected), read.multiplicity()));
    }
    for (role, read) in model.complete_read().roles() {
        let players = thing
            .roles()
            .get(role)
            .ok_or_else(|| invariant("a projected model omitted a read role"))?
            .iter()
            .map(|player| player_cell(installed, player))
            .collect::<Result<Vec<_>, _>>()?;
        cell.push(member(players, read.multiplicity()));
    }
    Ok(Json::Array(cell))
}

/// `[label, iid, field..]` (complete) or `[label, iid, key..]` (reference).
fn player_cell(
    installed: &InstalledRuntimeProjection,
    player: &ProjectedRolePlayer,
) -> Result<Json, SdkExecutionDiagnostic> {
    let model = model(installed, player.type_id())?;
    let mut cell = vec![
        Json::String(player.type_id().label().as_str().to_owned()),
        Json::String(player.iid().to_owned()),
    ];
    match player.exact_form() {
        Some(ProjectedModelForm::Complete) => {
            for read in model.complete_read().fields() {
                let projected = player
                    .fields()
                    .get(read.token())
                    .ok_or_else(|| invariant("a complete player omitted a read field"))?;
                cell.push(member(values(projected), read.multiplicity()));
            }
        }
        Some(ProjectedModelForm::Reference) => {
            for key in model.reference_read().key_fields() {
                let value = player
                    .keys()
                    .get(key)
                    .ok_or_else(|| invariant("a reference player omitted a key"))?;
                cell.push(scalar(value.value()));
            }
        }
        None => return Err(invariant("a role player has no exact form")),
    }
    Ok(Json::Array(cell))
}

#[cfg(test)]
mod tests {
    use super::*;
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::id::{RoleId, TypeKind};
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
    use type_bridge_contract::schema::{DocumentId, OwnsFactId};
    use type_bridge_contract::value::{CanonicalDouble, CanonicalString};
    use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

    use crate::projected_model::ProjectedReference;

    const SCHEMA: &str = r#"format: typebridge.schema/v2
attributes:
  name: { value: string }
  score: { value: integer }
  ratio: { value: double }
  tag: { value: string }
entities:
  person:
    owns:
      name: { key: true }
      score: { card: { min: 0, max: 1 } }
      ratio: { card: { min: 0, max: 1 } }
      tag: { card: { min: 0, max: 3 } }
relations:
  friendship:
    owns:
      score: { card: { min: 0, max: 1 } }
    relates:
      friend: { card: { min: 1, max: 2 } }
plays:
  person:
    friendship: [friend]
"#;

    fn installed() -> InstalledRuntimeProjection {
        let documents =
            SchemaDocumentSet::parse([(DocumentId::new("schema.yaml").unwrap(), SCHEMA)]).unwrap();
        let resolved = resolve(
            &normalize_documents(&documents).unwrap(),
            &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        )
        .unwrap();
        let runtime = project(
            &resolved,
            BindingTarget::TypeScript,
            &ProjectionConfig::typescript(),
            &[ProjectionHandler::typescript_v2()],
            &[],
        )
        .unwrap();
        InstalledRuntimeProjection::try_new(runtime).unwrap()
    }

    fn id(kind: TypeKind, label: &str) -> TypeId {
        TypeId::new(kind, label).unwrap()
    }

    fn owns(owner: &TypeId, attribute: &str) -> OwnsFactId {
        OwnsFactId::new(
            owner.clone(),
            type_bridge_contract::id::AttributeId::new(attribute).unwrap(),
        )
        .unwrap()
    }

    fn value(
        installed: &InstalledRuntimeProjection,
        attribute: &str,
        value: CanonicalValue,
    ) -> ProjectedAttributeValue {
        ProjectedAttributeValue::try_new(installed, id(TypeKind::Attribute, attribute), value)
            .unwrap()
    }

    fn text(value: &str) -> CanonicalValue {
        CanonicalValue::String(CanonicalString::new(value).unwrap())
    }

    /// A person's complete-read fields, in projection order, with Ann's values.
    fn ann(
        installed: &InstalledRuntimeProjection,
    ) -> (Vec<(OwnsFactId, Vec<ProjectedAttributeValue>)>, Vec<Json>) {
        let person = id(TypeKind::Entity, "person");
        let mut fields = Vec::new();
        let mut expected = Vec::new();
        for read in installed.projection().models()[&person]
            .complete_read()
            .fields()
        {
            let (values, json) = match read.token().attribute().label().as_str() {
                "name" => (vec![value(installed, "name", text("Ann"))], json!("Ann")),
                "score" => (
                    vec![value(installed, "score", CanonicalValue::Long(i64::MAX))],
                    json!("9223372036854775807"),
                ),
                "ratio" => (
                    vec![value(
                        installed,
                        "ratio",
                        CanonicalValue::Double(CanonicalDouble::new(-0.0).unwrap()),
                    )],
                    json!("-0"),
                ),
                "tag" => (
                    vec![
                        value(installed, "tag", text("a")),
                        value(installed, "tag", text("b")),
                    ],
                    json!(["a", "b"]),
                ),
                other => panic!("unexpected field {other}"),
            };
            fields.push((
                owns(&person, read.token().attribute().label().as_str()),
                values,
            ));
            expected.push(json);
        }
        (fields, expected)
    }

    #[test]
    fn a_model_cell_is_label_iid_deleted_then_fields_in_read_order() {
        let installed = installed();
        let (fields, values) = ann(&installed);
        let thing = ProjectedThing::try_new(
            &installed,
            id(TypeKind::Entity, "person"),
            "0x1".into(),
            fields,
            vec![],
        )
        .unwrap();
        let mut expected = vec![json!("person"), json!("0x1"), json!(false)];
        expected.extend(values);
        assert_eq!(
            model_cell(&installed, &thing).unwrap(),
            Json::Array(expected)
        );

        // An absent optional field is null; an absent list is empty.
        let person = id(TypeKind::Entity, "person");
        let bare = ProjectedThing::try_new(
            &installed,
            person.clone(),
            "0x2".into(),
            installed.projection().models()[&person]
                .complete_read()
                .fields()
                .iter()
                .map(|read| {
                    let values = if read.token().attribute().label().as_str() == "name" {
                        vec![value(&installed, "name", text("Bo"))]
                    } else {
                        vec![]
                    };
                    (read.token().clone(), values)
                })
                .collect(),
            vec![],
        )
        .unwrap();
        let cell = model_cell(&installed, &bare).unwrap();
        let fields = installed.projection().models()[&person]
            .complete_read()
            .fields();
        for (read, value) in fields.iter().zip(&cell.as_array().unwrap()[3..]) {
            let expected = match read.token().attribute().label().as_str() {
                "name" => json!("Bo"),
                "tag" => json!([]),
                _ => Json::Null,
            };
            assert_eq!(
                value,
                &expected,
                "{}",
                read.token().attribute().label().as_str()
            );
        }
    }

    #[test]
    fn a_relation_cell_ends_with_its_players_in_their_read_form() {
        let installed = installed();
        let friendship = id(TypeKind::Relation, "friendship");
        let person = id(TypeKind::Entity, "person");
        let role = RoleId::new("friendship", "friend").unwrap();
        let read_role = &installed.projection().models()[&friendship]
            .complete_read()
            .roles()[&role];
        let form = read_role.players().iter().next().unwrap().form();
        let (fields, values) = ann(&installed);
        let key = fields
            .iter()
            .find(|(field, _)| field.attribute().label().as_str() == "name")
            .map(|(field, values)| (field.clone(), values[0].clone()))
            .unwrap();
        let reference =
            ProjectedReference::try_new(&installed, person.clone(), Some("0x1".into()), vec![key])
                .unwrap();
        let (player, player_values) = match form {
            ProjectedModelForm::Complete => (
                ProjectedRolePlayer::try_new_complete_for_hydration(
                    &installed, read_role, reference, fields,
                )
                .unwrap(),
                values,
            ),
            ProjectedModelForm::Reference => (
                ProjectedRolePlayer::try_new_reference_for_hydration(
                    &installed, read_role, reference,
                )
                .unwrap(),
                vec![json!("Ann")],
            ),
        };
        let relation = ProjectedThing::try_new(
            &installed,
            friendship.clone(),
            "0x9".into(),
            vec![(
                owns(&friendship, "score"),
                vec![value(&installed, "score", CanonicalValue::Long(-3))],
            )],
            vec![(role, vec![player])],
        )
        .unwrap();
        let mut player_cell = vec![json!("person"), json!("0x1")];
        player_cell.extend(player_values);
        assert_eq!(
            model_cell(&installed, &relation).unwrap(),
            json!(["friendship", "0x9", false, "-3", [player_cell]]),
        );
    }

    #[test]
    fn scalars_keep_exact_values_as_strings_where_json_cannot() {
        assert_eq!(scalar(&CanonicalValue::Long(-7)), json!("-7"));
        assert_eq!(
            scalar(&CanonicalValue::Double(CanonicalDouble::new(1.5).unwrap())),
            json!(1.5)
        );
        assert_eq!(scalar(&CanonicalValue::Boolean(true)), json!(true));
        assert_eq!(scalar(&text("x")), json!("x"));
        assert_eq!(
            scalar(&"2024-02-29".parse().map(CanonicalValue::Date).unwrap()),
            json!("2024-02-29")
        );
    }
}
