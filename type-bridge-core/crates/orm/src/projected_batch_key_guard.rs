//! Key proofs shared by native postflight and proxy dependency gates.
use super::*;
use crate::plan_builders::{ValueTransport, authority::PlanAuthority};
use type_bridge_contract::migration_assertion::ValueComparator;
use type_bridge_contract::query_plan::{
    Expr, InputRow, Operation, OrderDirection, OrderTerm, Pattern, QueryOperand, QueryOutput,
    QueryPattern, Stage,
};
use type_bridge_contract::query_remote::{StagedPlan, StagedResultRef};

pub(super) struct KeyGuard {
    pub(super) entries: Vec<StagedPlan>,
    rows: Vec<(usize, String)>,
    proofs: Vec<(usize, std::ops::Range<usize>)>,
}

impl KeyGuard {
    pub(super) fn proofs(
        &self,
    ) -> impl ExactSizeIterator<Item = (&StagedPlan, &[(usize, String)])> {
        self.proofs
            .iter()
            .map(|(entry, rows)| (&self.entries[*entry], &self.rows[rows.clone()]))
    }

    pub(super) fn proof(&self, entry: usize) -> Option<(&StagedPlan, &[(usize, String)])> {
        self.proofs
            .iter()
            .find(|(index, _)| *index == entry)
            .map(|(index, rows)| (&self.entries[*index], &self.rows[rows.clone()]))
    }
}

pub(super) fn postflight_refusal(
    answer: type_bridge_contract::query_remote::StagedAnswer,
    expected: &[(usize, String)],
    model: &TypeId,
) -> Result<Option<SdkExecutionDiagnostic>, SdkExecutionDiagnostic> {
    let type_bridge_contract::query_remote::StagedAnswer::Rows { rows } = answer else {
        return Err(SdkExecutionDiagnostic::internal_failure());
    };
    if rows.len() != expected.len() {
        return Err(SdkExecutionDiagnostic::internal_failure());
    }
    for (values, (ordinal, iid)) in rows.iter().zip(expected) {
        if !matches!(
            values.first(),
            Some(type_bridge_contract::query_remote::RemoteValue::Value {
                value: CanonicalValue::Long(actual),
            }) if usize::try_from(*actual).ok() == Some(*ordinal)
        ) {
            return Err(SdkExecutionDiagnostic::internal_failure());
        }
        if matches!(
            values.get(1),
            Some(type_bridge_contract::query_remote::RemoteValue::Thing { .. })
        ) && matches!(
            values.get(2),
            Some(type_bridge_contract::query_remote::RemoteValue::Absent)
        ) {
            return Ok(Some(crate::projected_crud::key_update_refused_at_row(
                model, *ordinal, iid, false,
            )));
        }
    }
    Ok(None)
}

type CheckedRow = (usize, String, BTreeMap<OwnsFactId, CanonicalValue>);

fn checked_chunks<'a>(
    checked: &'a [CheckedRow],
    authority: &PlanAuthority,
) -> impl Iterator<Item = &'a [CheckedRow]> {
    let limit = authority
        .query_limits()
        .structural
        .input_rows
        .clamp(1, crate::plan_builders::bulk_write::INDEXED_IID_ROWS);
    // Replacements carry every key, so this partition has one group today.
    // With partial maps, group non-adjacent equal key sets first to avoid
    // making a separate proof for each row.
    checked
        .chunk_by(|left, right| left.2.keys().eq(right.2.keys()))
        .flat_map(move |group| group.chunks(limit))
}

pub(super) fn build(
    authority: &PlanAuthority,
    model: &type_bridge_contract::projection::ModelProjection,
    rows: &[(usize, &ProjectedBatchRow)],
) -> std::result::Result<Option<KeyGuard>, SdkExecutionDiagnostic> {
    build_checked(authority, model, checked_rows(model, rows))
}

fn checked_rows(
    model: &type_bridge_contract::projection::ModelProjection,
    rows: &[(usize, &ProjectedBatchRow)],
) -> Vec<CheckedRow> {
    let mut checked = Vec::new();
    for &(ordinal, row) in rows {
        let ProjectedBatchRow::Update { iid, replacement } = row else {
            continue;
        };
        let keys = replacement
            .fields()
            .iter()
            .filter_map(|(field, values)| {
                model
                    .query_tokens()
                    .fields()
                    .get(field)
                    .filter(|token| token.is_key())
                    .and_then(|token| {
                        values
                            .first()
                            .map(|value| (token.declaring_id().clone(), value.value().clone()))
                    })
            })
            .collect::<BTreeMap<_, _>>();
        if keys.is_empty() {
            continue;
        }
        checked.push((ordinal, iid.clone(), keys));
    }
    checked
}

/// Describe the same checked-key projection without choosing missing rows.
pub(super) fn explain_postflight(
    authority: &PlanAuthority,
    model: &type_bridge_contract::projection::ModelProjection,
    rows: &[(usize, &ProjectedBatchRow)],
) -> Option<crate::execution_program::ExplainedStep> {
    use crate::execution_program::{ExplainedStep, StatementCountRange};
    let checked = checked_rows(model, rows);
    if checked.is_empty() {
        return None;
    }
    // Missing outputs may belong solely to rows without supplied keys.
    let minimum = usize::from(checked.len() == rows.len());
    let maximum = checked_chunks(&checked, authority).count();
    let inputs = checked.into_iter().map(|(ordinal, _, keys)| serde_json::json!({
        "ordinal":ordinal,
        "keys":keys.into_iter().map(|(field,value)| serde_json::json!({"field":field,"value_type":value.value_type()})).collect::<Vec<_>>(),
    })).collect::<Vec<_>>();
    Some(ExplainedStep::Conditional {
        condition: serde_json::json!({"kind":"missing_update_output_ordinals","body_scope":0}),
        known: None,
        when_true: vec![ExplainedStep::DeferredProgram {
            template: serde_json::json!({"kind":"update_key_guard","model":model.id(),"inputs":inputs,"input_selection":"missing_output_ordinals","on_mismatch":"refuse_changed_update_keys"}),
            read_statements: StatementCountRange {
                min: minimum,
                max: Some(maximum),
            },
            write_statements: StatementCountRange::exact(0),
        }],
        when_false: vec![],
    })
}

fn build_checked(
    authority: &PlanAuthority,
    model: &type_bridge_contract::projection::ModelProjection,
    checked: Vec<CheckedRow>,
) -> std::result::Result<Option<KeyGuard>, SdkExecutionDiagnostic> {
    if checked.is_empty() {
        return Ok(None);
    }
    let build = |checked: &[CheckedRow],
                 source_plan: usize|
     -> std::result::Result<
        (StagedPlan, StagedPlan),
        type_bridge_contract::diagnostic::Diagnostic,
    > {
        let fields = &checked[0].2;
        let mut draft = authority.draft(ValueTransport::Given);
        let ordinal = draft.bind("ordinal")?;
        let actual = draft.bind("actual")?;
        let matched = draft.bind("matched")?;
        let ordinal_input = draft.input(
            "ordinal",
            type_bridge_contract::value::ValueTypeTag::Long,
            false,
        )?;
        let iid_input = draft.input(
            "iid",
            type_bridge_contract::value::ValueTypeTag::String,
            false,
        )?;
        let isa_iid = |binding| {
            vec![
                QueryPattern::Isa {
                    binding,
                    type_id: model.id().clone(),
                    include_subtypes: false,
                },
                QueryPattern::Iid {
                    binding,
                    iid: iid_input.clone(),
                },
            ]
        };
        let mut matched_patterns = isa_iid(matched);
        for (index, (field, sample)) in fields.iter().enumerate() {
            let input = draft.input(&format!("key{index}"), sample.value_type(), false)?;
            let value = draft.bind("key_value")?;
            matched_patterns.extend([
                QueryPattern::Has {
                    owner: matched,
                    attribute: value,
                    attribute_id: field.attribute().clone(),
                },
                QueryPattern::Value {
                    comparator: ValueComparator::Equal,
                    left: QueryOperand::Binding { binding: value },
                    right: input,
                },
            ]);
        }
        let input_rows = checked
            .iter()
            .map(|(index, iid, keys)| {
                let mut values = vec![
                    Some(CanonicalValue::Long(*index as i64)),
                    Some(CanonicalValue::String(
                        type_bridge_contract::value::CanonicalString::new(iid.clone())?,
                    )),
                ];
                values.extend(fields.keys().map(|field| keys.get(field).cloned()));
                Ok(InputRow::new(values))
            })
            .collect::<std::result::Result<Vec<_>, type_bridge_contract::diagnostic::Diagnostic>>(
            )?;
        let proof = draft.finish_rows(
            authority,
            vec![
                Stage::Match {
                    patterns: vec![
                        Pattern::Let {
                            binding: ordinal,
                            expr: Expr::Operand(ordinal_input),
                        },
                        QueryPattern::Try {
                            patterns: isa_iid(actual),
                        }
                        .into(),
                        QueryPattern::Try {
                            patterns: matched_patterns,
                        }
                        .into(),
                    ],
                },
                Stage::Sort {
                    terms: vec![OrderTerm::new(ordinal, OrderDirection::Ascending)],
                },
            ],
            Operation::Rows,
            QueryOutput::Rows {
                columns: vec![ordinal, actual, matched],
            },
            Some(input_rows),
        )?;
        let proof = StagedPlan::new(
            proof.local(),
            proof.local().given_rows().unwrap().to_vec(),
            authority.declared(),
        )?;
        let mut gate = authority.draft(ValueTransport::Given);
        let input = gate.input(
            "key_guard_iid",
            type_bridge_contract::value::ValueTypeTag::String,
            false,
        )?;
        let value = gate.bind("guard")?;
        let gate = gate.finish_rows(
            authority,
            vec![Stage::Match {
                patterns: vec![Pattern::Let {
                    binding: value,
                    expr: Expr::Operand(input),
                }],
            }],
            Operation::Rows,
            QueryOutput::Rows {
                columns: vec![value],
            },
            None,
        )?;
        let gate = StagedPlan::new_with_result_refs(
            gate.local(),
            vec![InputRow::new(vec![None])],
            vec![StagedResultRef {
                input: type_bridge_contract::query_plan::InputColumnId::new(0),
                source_plan: source_plan as u32,
                source_column: 2,
                expected_types: vec![model.id().clone()],
            }],
            authority.declared(),
        )?;
        Ok((proof, gate))
    };
    let mut entries = Vec::new();
    let mut proofs = Vec::new();
    let mut offset = 0;
    for chunk in checked_chunks(&checked, authority) {
        let (proof, gate) = build(chunk, entries.len())
            .map_err(crate::execution_diagnostic::lower_remote_query_diagnostic)?;
        proofs.push((entries.len(), offset..offset + chunk.len()));
        entries.extend([proof, gate]);
        offset += chunk.len();
    }
    Ok(Some(KeyGuard {
        entries,
        proofs,
        rows: checked
            .into_iter()
            .map(|(ordinal, iid, _)| (ordinal, iid))
            .collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn single_postflight_requires_one_row_at_the_expected_ordinal() {
        use type_bridge_contract::query_remote::{RemoteValue, StagedAnswer};
        let model = TypeId::new(TypeKind::Entity, "person").unwrap();
        let row = |ordinal| {
            vec![
                RemoteValue::Value {
                    value: CanonicalValue::Long(ordinal),
                },
                RemoteValue::Absent,
                RemoteValue::Absent,
            ]
        };
        let expected = [(0, "0x10".to_owned())];
        for rows in [vec![], vec![row(1)], vec![row(0), row(0)]] {
            assert_eq!(
                postflight_refusal(StagedAnswer::Rows { rows }, &expected, &model).unwrap_err(),
                SdkExecutionDiagnostic::internal_failure()
            );
        }
        assert!(
            postflight_refusal(StagedAnswer::Rows { rows: vec![row(0)] }, &expected, &model)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn synthetic_partial_key_maps_cover_partition_helper() {
        use type_bridge_contract::fingerprint::SemanticProfileId;
        use type_bridge_contract::projection::{
            BindingTarget, ProjectionConfig, ProjectionHandler,
        };
        use type_bridge_contract::schema::DocumentId;
        use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};
        let documents = SchemaDocumentSet::parse([(DocumentId::new("composite.yaml").unwrap(), "format: typebridge.schema/v2\nattributes:\n  first-key: { value: string }\n  second-key: { value: string }\nentities:\n  person:\n    owns:\n      first-key: { key: true }\n      second-key: { key: true }\n")]).unwrap();
        let declared = normalize_documents(&documents).unwrap();
        let resolved = resolve(
            &declared,
            &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        )
        .unwrap();
        let installed = InstalledRuntimeProjection::try_new(
            project(
                &resolved,
                BindingTarget::Python,
                &ProjectionConfig::python(),
                &[ProjectionHandler::python_v1()],
                &[],
            )
            .unwrap(),
        )
        .unwrap();
        let kind = TypeId::new(TypeKind::Entity, "person").unwrap();
        let authority = installed.plan_authority().unwrap();
        let rows = (0..130)
            .map(|index| ProjectedBatchRow::Update {
                iid: format!("0x{:x}", index + 16),
                replacement: crate::ProjectedCreate::try_new(
                    &installed,
                    kind.clone(),
                    ["first-key", "second-key"]
                        .into_iter()
                        .map(|name| {
                            (
                                OwnsFactId::new(
                                    kind.clone(),
                                    type_bridge_contract::id::AttributeId::new(name).unwrap(),
                                )
                                .unwrap(),
                                vec![
                                    crate::ProjectedAttributeValue::try_new(
                                        &installed,
                                        TypeId::new(TypeKind::Attribute, name).unwrap(),
                                        CanonicalValue::String(
                                            type_bridge_contract::value::CanonicalString::new(
                                                format!("{name}-{index}"),
                                            )
                                            .unwrap(),
                                        ),
                                    )
                                    .unwrap(),
                                ],
                            )
                        })
                        .collect(),
                    vec![],
                )
                .unwrap(),
            })
            .collect::<Vec<_>>();
        // Helper coverage only: public ProjectedCreate requires both keys.
        let checked = rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let ProjectedBatchRow::Update { iid, replacement } = row else {
                    unreachable!()
                };
                let keys = replacement
                    .fields()
                    .iter()
                    .enumerate()
                    .filter(|(part, _)| (index / 65) % 2 == *part)
                    .map(|(_, (field, values))| (field.clone(), values[0].value().clone()))
                    .collect();
                (index, iid.clone(), keys)
            })
            .collect();
        let guard = build_checked(
            &authority,
            installed.projection().models().get(&kind).unwrap(),
            checked,
        )
        .unwrap()
        .unwrap();
        assert_eq!(guard.entries.len(), 8);
        for (proof, expected) in guard.proofs() {
            assert_eq!(proof.rows().len(), expected.len());
            assert_eq!(proof.plan().inputs().len(), 3);
            assert!(
                proof
                    .rows()
                    .iter()
                    .all(|row| row.values().iter().all(Option::is_some))
            );
        }
    }
}
