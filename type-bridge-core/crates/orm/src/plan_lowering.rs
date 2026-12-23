//! Shared deterministic TypeQL lowering for query plans.

use crate::migration_assertion::render_comparator;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::migration_assertion::BindingId;
use type_bridge_contract::query_plan::{
    InputColumn, InputRow, LocalFunction, QueryOperand, QueryPattern,
};
use type_bridge_core_lib::__internal as tql;

pub(crate) fn lower_functions(
    inputs: &[InputColumn],
    functions: &[LocalFunction],
) -> Result<Vec<tql::FunctionDefinition>, Diagnostic> {
    let mut output = Vec::new();
    for function in functions {
        let arguments = function
            .parameters()
            .iter()
            .enumerate()
            .map(|(index, label)| {
                Ok((
                    local_variable(
                        function.bindings(),
                        BindingId::new(u16::try_from(index).expect("dense parameter ordinal"))?,
                    )?,
                    label.as_str(),
                ))
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        let body = lower_scoped_patterns(inputs, function.bindings(), function.body(), None)?;
        let reducer = ast(tql::reducer(
            reducer_keyword(function.returns().reducer()),
            Some(local_variable(
                function.bindings(),
                function.returns().input(),
            )?),
        ))?;
        output.push(ast(tql::function_definition(
            function.name().label().as_str(),
            &arguments,
            function.returns().value_type(),
            vec![tql::match_stage(body)],
            reducer,
        ))?);
    }
    Ok(output)
}

/// Build the driver-transported rows for one exact `given` invocation.
///
/// The portable given vocabulary transports absence and every scalar domain
/// the active driver can carry without narrowing. Provider-domain durations
/// use exact unsigned components after preflight rejects negative or wider
/// contract values.
pub(crate) fn given_rows_spec(
    inputs: &[InputColumn],
    rows: &[type_bridge_contract::query_plan::InputRow],
) -> Result<crate::session::backend::GivenRowsSpec, Diagnostic> {
    let variables = inputs
        .iter()
        .map(|column| column.public_name().as_str().to_owned())
        .collect();
    let rows = rows
        .iter()
        .map(|row| {
            row.values()
                .iter()
                .map(|value| match value {
                    None => Ok(crate::session::backend::GivenValue::Empty),
                    Some(value) => given_value(value).ok_or_else(|| {
                        Diagnostic::new(
                            ErrorCode::QUERY_GIVEN_VALUE_UNSUPPORTED,
                            "this input value has no lossless given transport",
                        )
                    }),
                })
                .collect::<Result<Vec<_>, Diagnostic>>()
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    Ok(crate::session::backend::GivenRowsSpec { variables, rows })
}

fn given_value(
    value: &type_bridge_contract::value::CanonicalValue,
) -> Option<crate::session::backend::GivenValue> {
    use crate::session::backend::GivenValue;
    use type_bridge_contract::value::CanonicalValue;
    match value {
        CanonicalValue::Boolean(value) => Some(GivenValue::Boolean(*value)),
        CanonicalValue::Long(value) => Some(GivenValue::Integer(*value)),
        CanonicalValue::Double(value) => Some(GivenValue::Double(value.get())),
        CanonicalValue::String(value) => Some(GivenValue::String(value.as_str().to_owned())),
        CanonicalValue::Date(value) => Some(GivenValue::Date(value.to_string())),
        CanonicalValue::DateTime(value) => Some(GivenValue::Datetime(value.to_string())),
        CanonicalValue::DateTimeTz(value) => Some(GivenValue::DatetimeTzExact {
            local: value.local().to_string(),
            named_zone: match value.zone() {
                type_bridge_contract::temporal::TimeZoneDesignator::Named(name) => {
                    Some(name.clone())
                }
                type_bridge_contract::temporal::TimeZoneDesignator::Utc
                | type_bridge_contract::temporal::TimeZoneDesignator::OffsetSeconds(_) => None,
            },
            effective_offset_seconds: value.effective_offset_seconds(),
        }),
        CanonicalValue::Decimal(value) => Some(GivenValue::Decimal(value.as_str().to_owned())),
        CanonicalValue::Duration(value) => {
            let (negative, months, days, seconds, nanosecond) = value.components();
            let months = u32::try_from(months).ok()?;
            let days = u32::try_from(days).ok()?;
            let nanos = seconds
                .checked_mul(1_000_000_000)?
                .checked_add(u64::from(nanosecond))?;
            (!negative).then_some(GivenValue::Duration {
                months,
                days,
                nanos,
            })
        }
        CanonicalValue::Vector(value) => Some(GivenValue::Vector(value.elements().collect())),
    }
}

pub(crate) fn ast<T>(result: Result<T, tql::TqlError>) -> Result<T, Diagnostic> {
    result.map_err(|_| {
        Diagnostic::new(
            ErrorCode::QUERY_AST_LOWERING,
            "validated query cannot be represented by the TypeQL adapter",
        )
    })
}

pub(crate) fn reducer_keyword(reducer: type_bridge_contract::query_plan::Reducer) -> &'static str {
    use type_bridge_contract::query_plan::Reducer;
    match reducer {
        Reducer::Count => "count",
        Reducer::Sum => "sum",
        Reducer::Max => "max",
        Reducer::Mean => "mean",
        Reducer::Median => "median",
        Reducer::Min => "min",
        Reducer::Std => "std",
    }
}

pub(crate) fn lower_scoped_patterns(
    inputs: &[InputColumn],
    bindings: &[type_bridge_contract::migration_assertion::AssertionBinding],
    patterns: &[QueryPattern],
    row: Option<&InputRow>,
) -> Result<Vec<tql::Pattern>, Diagnostic> {
    lower_scoped_patterns_with_values(inputs, bindings, patterns, row, None, None, None)
}

pub(crate) fn lower_scoped_patterns_with_values(
    inputs: &[InputColumn],
    bindings: &[type_bridge_contract::migration_assertion::AssertionBinding],
    patterns: &[QueryPattern],
    row: Option<&InputRow>,
    validated: Option<&type_bridge_contract::query_plan::QueryPlan>,
    values: Option<&[InputRow]>,
    literal_policy: Option<&crate::query_plan_exec::LiteralComparisonPolicy<'_>>,
) -> Result<Vec<tql::Pattern>, Diagnostic> {
    lower_scoped_patterns_inner(
        inputs,
        bindings,
        patterns,
        row,
        validated,
        values,
        literal_policy,
        &mut PatternScope::default(),
    )
}

/// Lower the trailing `try` bodies as separate fetch subqueries. Share
/// occurrence counters so inspection redacts the exact same parameters.
pub(crate) fn lower_member_matches(
    plan: &type_bridge_contract::query_plan::QueryPlan,
    patterns: &[type_bridge_contract::query_plan::Pattern],
    policy: &crate::query_plan_exec::LiteralComparisonPolicy<'_>,
) -> Result<std::collections::BTreeMap<BindingId, Vec<tql::Pattern>>, Diagnostic> {
    let mut scope = PatternScope::default();
    patterns
        .iter()
        .zip(plan.collected_bindings())
        .enumerate()
        .map(|(i, (pattern, id))| {
            let type_bridge_contract::query_plan::Pattern::Read(QueryPattern::Try { patterns }) =
                pattern
            else {
                let code = ErrorCode::QUERY_PLAN_STEP_COLLECT_SCOPE;
                return Err(Diagnostic::new(code, code.message()));
            };
            let body = scope.nested(&format!("{i}t"), |scope| {
                lower_scoped_patterns_inner(
                    plan.inputs(),
                    plan.bindings(),
                    patterns,
                    None,
                    Some(plan),
                    plan.given_rows(),
                    Some(policy),
                    scope,
                )
            })?;
            Ok((*id, body))
        })
        .collect()
}

#[derive(Default)]
struct PatternScope {
    comparison_counts:
        std::collections::BTreeMap<type_bridge_contract::migration_assertion::BindingId, usize>,
    literal_iids:
        std::collections::BTreeMap<type_bridge_contract::migration_assertion::BindingId, usize>,
    negative_depth: usize,
    next_iid: usize,
    /// The path of the nested conjunction being lowered, empty at the root:
    /// a pattern index and block letter per level (`2o1_` for branch 1 of
    /// the `or` at index 2). Hidden reachability names carry it, so a
    /// nested one never shares a name with another scope's.
    path: String,
}

impl PatternScope {
    /// Lower `body` as the nested conjunction `segment` of this scope.
    fn nested<T>(&mut self, segment: &str, body: impl FnOnce(&mut Self) -> T) -> T {
        let outer = self.path.len();
        self.path.push_str(segment);
        self.path.push('_');
        let lowered = body(self);
        self.path.truncate(outer);
        lowered
    }
}

fn lower_input_iids(
    inputs: &[InputColumn],
    bindings: &[type_bridge_contract::migration_assertion::AssertionBinding],
    binding: type_bridge_contract::migration_assertion::BindingId,
    column: type_bridge_contract::query_plan::InputColumnId,
    rows: &[InputRow],
    policy: Option<&crate::query_plan_exec::LiteralComparisonPolicy<'_>>,
) -> Result<tql::Pattern, Diagnostic> {
    use type_bridge_contract::value::CanonicalValue;
    let mut seen = std::collections::BTreeSet::new();
    let mut branches = Vec::new();
    let fallback = std::cell::Cell::new(
        type_bridge_contract::limits::QueryLimits::default()
            .codec
            .max_bytes,
    );
    let remaining = policy.map_or(&fallback, |policy| &policy.remaining);
    for row in rows {
        let Some(Some(CanonicalValue::String(iid))) = row.values().get(usize::from(column.get()))
        else {
            continue;
        };
        if !seen.insert(iid.as_str()) {
            continue;
        }
        let variable = local_variable(bindings, binding)?;
        let input = inputs[usize::from(column.get())].public_name().as_str();
        let name = format!("{input}_iid_{}", branches.len());
        if let Some(policy) = policy {
            policy.record_literal(&name);
        }
        let redacted = policy.is_some_and(|policy| policy.redact_inputs);
        let literal = if redacted {
            ast(tql::thing(
                variable,
                vec![ast(tql::iid_placeholder(&name))?],
            ))?
        } else {
            crate::iid_hydration::literal_anchor(variable, iid.as_str())?
        };
        if rows.len() == 1 {
            return Ok(literal);
        }
        let guard_value = if redacted {
            type_bridge_contract::value::CanonicalString::new(format!("{{{name}}}"))?
        } else {
            iid.clone()
        };
        let guard = ast(tql::compare(
            lower_operand(inputs, bindings, &QueryOperand::Input { column }, None)?,
            "==",
            lower_operand(
                inputs,
                bindings,
                &QueryOperand::Literal {
                    value: CanonicalValue::String(guard_value),
                },
                None,
            )?,
        ))?;
        let bytes =
            ast(tql::render_pattern(&guard))?.len() + ast(tql::render_pattern(&literal))?.len();
        let next = remaining.get().checked_sub(bytes).ok_or_else(|| {
            Diagnostic::new(
                ErrorCode::QUERY_PLAN_LOWERED_TYPEQL_BYTE_LIMIT,
                "literal IID terms exceed the lowered TypeQL byte ceiling",
            )
        })?;
        remaining.set(next);
        branches.push(vec![guard, literal]);
    }
    if branches.is_empty() {
        let input = lower_operand(inputs, bindings, &QueryOperand::Input { column }, None)?;
        return ast(tql::compare(input.clone(), "!=", input));
    }
    Ok(tql::or(branches))
}

/// One `links` per relation variable, type and subtype mode in a conjunction: the first
/// occurrence carries every player (`Some`), later ones are dropped (`None`).
/// Roles of distinct families need distinct edges, so the merge cannot change
/// which relations match. A repeated role, or two roles related by
/// specialization (`relates b as a`), stays split: one edge can play both
/// in separate constraints, while one links demands two edges. Without
/// validated schema evidence nothing merges.
fn merged_links(
    patterns: &[QueryPattern],
    validated: Option<&type_bridge_contract::query_plan::QueryPlan>,
) -> std::collections::BTreeMap<
    usize,
    Option<Vec<type_bridge_contract::migration_assertion::AssertionRolePlayer>>,
> {
    let Some(plan) = validated else {
        return std::collections::BTreeMap::new();
    };
    let mut groups = std::collections::BTreeMap::<_, Vec<usize>>::new();
    for (index, pattern) in patterns.iter().enumerate() {
        if let QueryPattern::Links {
            include_subtypes,
            relation,
            relation_id,
            ..
        } = pattern
        {
            groups
                .entry((*relation, relation_id, *include_subtypes))
                .or_default()
                .push(index);
        }
    }
    let mut merged = std::collections::BTreeMap::new();
    for indices in groups.into_values().filter(|indices| indices.len() > 1) {
        let players = indices
            .iter()
            .flat_map(|index| match &patterns[*index] {
                QueryPattern::Links { players, .. } => players.iter().cloned(),
                _ => unreachable!("grouped links pattern"),
            })
            .collect::<Vec<_>>();
        let roles = players
            .iter()
            .map(|player| plan.role_family(player.role()))
            .collect::<std::collections::BTreeSet<_>>();
        if roles.len() != players.len() {
            continue;
        }
        merged.insert(indices[0], Some(players));
        for index in &indices[1..] {
            merged.insert(*index, None);
        }
    }
    merged
}

#[allow(clippy::too_many_arguments)]
fn lower_scoped_patterns_inner(
    inputs: &[InputColumn],
    bindings: &[type_bridge_contract::migration_assertion::AssertionBinding],
    patterns: &[QueryPattern],
    row: Option<&InputRow>,
    validated: Option<&type_bridge_contract::query_plan::QueryPlan>,
    values: Option<&[InputRow]>,
    literal_policy: Option<&crate::query_plan_exec::LiteralComparisonPolicy<'_>>,
    scope: &mut PatternScope,
) -> Result<Vec<tql::Pattern>, Diagnostic> {
    let mut output = Vec::new();
    let merged_links = merged_links(patterns, validated);
    // `$r isa! T, links (...)` already implies a standalone `$r isa T;` or
    // `$r isa! T;` in the same conjunction, and `$r isa T, links (...)`
    // implies `$r isa T;`, so that standalone type adds nothing.
    let linked = patterns
        .iter()
        .filter_map(|pattern| match pattern {
            QueryPattern::Links {
                include_subtypes,
                relation,
                relation_id,
                ..
            } => Some((*relation, relation_id, *include_subtypes)),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    for (pattern_index, pattern) in patterns.iter().enumerate() {
        if let QueryPattern::Isa {
            binding,
            type_id,
            include_subtypes,
        } = pattern
            && (linked.contains(&(*binding, type_id, false))
                || (*include_subtypes && linked.contains(&(*binding, type_id, true))))
        {
            continue;
        }
        if let QueryPattern::Value {
            comparator,
            left: left @ QueryOperand::Binding { binding },
            right: QueryOperand::Literal { .. },
        } = pattern
            && let Some(policy) = literal_policy
        {
            let count = scope.comparison_counts.entry(*binding).or_default();
            let name = validated
                .and_then(|plan| plan.comparison_parameter(policy.stage.get(), *binding, *count));
            *count += 1;
            if let Some(name) = name {
                policy.record_literal(name);
                if policy.redact_inputs {
                    output.push(ast(tql::compare(
                        lower_operand(inputs, bindings, left, row)?,
                        render_comparator(*comparator),
                        ast(tql::literal_placeholder(name))?,
                    ))?);
                    continue;
                }
            }
        }
        match pattern {
            QueryPattern::Iid { binding, iid } => {
                if let QueryOperand::Literal {
                    value: type_bridge_contract::value::CanonicalValue::String(iid),
                } = iid
                {
                    let occurrence = scope.literal_iids.entry(*binding).or_default();
                    let name = literal_policy.and_then(|policy| {
                        validated?.nested_iid_parameter(policy.stage.get(), *binding, *occurrence)
                    });
                    *occurrence += 1;
                    if let (Some(name), Some(policy)) = (name, literal_policy) {
                        policy.record_literal(name);
                        if policy.redact_inputs {
                            output.push(ast(tql::thing(
                                local_variable(bindings, *binding)?,
                                vec![ast(tql::iid_placeholder(name))?],
                            ))?);
                            continue;
                        }
                    }
                    output.push(crate::iid_hydration::literal_anchor(
                        local_variable(bindings, *binding)?,
                        iid.as_str(),
                    )?);
                } else if let QueryOperand::Input { column } = iid
                    && scope.negative_depth == 0
                    && let Some(rows) = values
                {
                    output.push(lower_input_iids(
                        inputs,
                        bindings,
                        *binding,
                        *column,
                        rows,
                        literal_policy,
                    )?);
                } else if scope.negative_depth > 0 {
                    // TypeDB 3.12.3 drops the connection for direct iid() filters in negated disjunctions.
                    let actual = format!("PlanNestedIid{}", scope.next_iid);
                    scope.next_iid += 1;
                    output.push(ast(tql::let_value(
                        &[&actual],
                        ast(tql::function(
                            "iid",
                            vec![ast(tql::var(local_variable(bindings, *binding)?))?],
                        ))?,
                        false,
                    ))?);
                    output.push(ast(tql::compare(
                        ast(tql::var(&actual))?,
                        "==",
                        lower_operand(inputs, bindings, iid, row)?,
                    ))?);
                } else {
                    output.push(ast(tql::compare(
                        ast(tql::function(
                            "iid",
                            vec![ast(tql::var(local_variable(bindings, *binding)?))?],
                        ))?,
                        "==",
                        lower_operand(inputs, bindings, iid, row)?,
                    ))?);
                }
            }
            QueryPattern::Isa {
                binding,
                include_subtypes,
                type_id,
            } => output.push(ast(tql::thing(
                local_variable(bindings, *binding)?,
                vec![ast(tql::isa(type_id.label().as_str(), !*include_subtypes))?],
            ))?),
            QueryPattern::Has {
                attribute,
                attribute_id,
                owner,
            }
            | QueryPattern::HasType {
                attribute,
                attribute_id,
                owner,
                ..
            } => {
                let exact = !matches!(
                    pattern,
                    QueryPattern::HasType {
                        mode: type_bridge_contract::query_plan::TypeMatchMode::Isa,
                        ..
                    }
                );
                let attribute = local_variable(bindings, *attribute)?;
                output.push(ast(tql::thing(
                    local_variable(bindings, *owner)?,
                    vec![ast(tql::has(
                        attribute_id.label().as_str(),
                        ast(tql::var(attribute))?,
                    ))?],
                ))?);
                // `has A $v` already types `$v` as A or a subtype of A, so the
                // type constraint only narrows when A has subtypes. Without
                // validated schema evidence keep the exact form.
                if exact && validated.is_none_or(|plan| plan.attribute_has_subtypes(attribute_id)) {
                    output.push(ast(tql::thing(
                        attribute,
                        vec![ast(tql::isa(attribute_id.label().as_str(), true))?],
                    ))?);
                }
            }
            QueryPattern::Links {
                include_subtypes,
                players,
                relation,
                relation_id,
            } => {
                let players = match merged_links.get(&pattern_index) {
                    Some(Some(players)) => players.as_slice(),
                    Some(None) => continue,
                    None => players.as_slice(),
                };
                let players = players
                    .iter()
                    .map(|player| {
                        Ok((
                            player.role().label().as_str(),
                            local_variable(bindings, player.player())?,
                        ))
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                output.push(ast(tql::thing(
                    local_variable(bindings, *relation)?,
                    vec![
                        ast(tql::isa(relation_id.label().as_str(), !*include_subtypes))?,
                        ast(tql::links(players))?,
                    ],
                ))?);
            }
            QueryPattern::Value {
                comparator,
                left,
                right,
            } if matches!(
                comparator,
                type_bridge_contract::migration_assertion::ValueComparator::StartsWith
                    | type_bridge_contract::migration_assertion::ValueComparator::EndsWith
                    | type_bridge_contract::migration_assertion::ValueComparator::Like
            ) =>
            {
                output.push(crate::query_plan_exec::string_comparison(
                    inputs,
                    bindings,
                    *comparator,
                    left,
                    right,
                    values.unwrap_or(&[]),
                    literal_policy,
                )?);
            }
            QueryPattern::Value {
                comparator,
                left,
                right,
            } => output.push(ast(tql::compare(
                lower_operand(inputs, bindings, left, row)?,
                render_comparator(*comparator),
                lower_operand(inputs, bindings, right, row)?,
            ))?),
            QueryPattern::Or { branches } => output.push(tql::or(
                branches
                    .iter()
                    .enumerate()
                    .map(|(branch_index, branch)| {
                        scope.nested(&format!("{pattern_index}o{branch_index}"), |scope| {
                            lower_scoped_patterns_inner(
                                inputs,
                                bindings,
                                branch,
                                row,
                                validated,
                                values,
                                literal_policy,
                                scope,
                            )
                        })
                    })
                    .collect::<Result<_, _>>()?,
            )),
            QueryPattern::Not { patterns } => {
                scope.negative_depth += 1;
                let nested = scope.nested(&format!("{pattern_index}n"), |scope| {
                    lower_scoped_patterns_inner(
                        inputs,
                        bindings,
                        patterns,
                        row,
                        validated,
                        values,
                        literal_policy,
                        scope,
                    )
                });
                scope.negative_depth -= 1;
                output.push(tql::not(nested?));
            }
            QueryPattern::Try { patterns } => output.push(tql::optional(scope.nested(
                &format!("{pattern_index}t"),
                |scope| {
                    lower_scoped_patterns_inner(
                        inputs,
                        bindings,
                        patterns,
                        row,
                        validated,
                        values,
                        literal_policy,
                        scope,
                    )
                },
            )?)),
            QueryPattern::Reachable {
                min_depth,
                max_depth,
                relation,
                role_from,
                role_to,
                source,
                target,
            } => {
                let source_id = *source;
                let source = local_variable(bindings, source_id)?;
                let target = local_variable(bindings, *target)?;
                // Root names (`R0l1h1`) keep their bytes; a nested scope's
                // path (`R1n_0l1h1`) keeps them apart from every other scope.
                let prefix = format!("R{}{pattern_index}", scope.path);
                let mut branches = Vec::new();
                for length in usize::from(*min_depth)..=usize::from(*max_depth) {
                    if length == 0 {
                        // TypeDB requires an exact typed witness in each identity branch.
                        let validated = validated.ok_or_else(|| Diagnostic::new(ErrorCode::QUERY_REACHABLE_SCOPE, "a validated reachable pattern appears outside the root query scope"))?;
                        let domain = validated
                            .binding_types(source_id)
                            .filter(|domain| !domain.is_empty())
                            .ok_or_else(|| {
                                Diagnostic::new(
                                    ErrorCode::QUERY_REACHABLE_SOURCE_DOMAIN,
                                    "a validated reachable source has no schema-derived domain",
                                )
                            })?;
                        // Distinct witness names keep mutually exclusive branches independent.
                        for (ordinal, type_id) in domain.iter().enumerate() {
                            let name = format!("{prefix}z{ordinal}");
                            branches.push(vec![
                                ast(tql::thing(
                                    &name,
                                    vec![ast(tql::isa(type_id.label().as_str(), true))?],
                                ))?,
                                ast(tql::identity(source, &name))?,
                                ast(tql::identity(target, &name))?,
                            ]);
                        }
                        continue;
                    }
                    let mut branch = Vec::new();
                    let hop_var = |hop: usize| format!("{prefix}l{length}h{hop}");
                    for hop in 1..=length {
                        let from = if hop == 1 {
                            source.to_owned()
                        } else {
                            hop_var(hop - 1)
                        };
                        let to = if hop == length {
                            target.to_owned()
                        } else {
                            hop_var(hop)
                        };
                        branch.push(ast(tql::anonymous_relation(
                            vec![
                                (role_from.label().as_str(), &from),
                                (role_to.label().as_str(), &to),
                            ],
                            vec![ast(tql::isa(relation.label().as_str(), true))?],
                        ))?);
                    }
                    branches.push(branch);
                }
                if branches.len() == 1 {
                    output.extend(branches.pop().expect("one branch"));
                } else {
                    output.push(tql::or(branches));
                }
            }
            QueryPattern::Let { binding, expr } => {
                output.push(ast(tql::let_value(
                    &[local_variable(bindings, *binding)?],
                    crate::query_plan_exec::lower_expr(inputs, bindings, expr, row)?,
                    false,
                ))?);
            }
            QueryPattern::FunctionCall {
                arguments,
                assigned,
                function,
            } => {
                let arguments = arguments
                    .iter()
                    .map(|argument| lower_operand(inputs, bindings, argument, row))
                    .collect::<Result<_, _>>()?;
                output.push(ast(tql::let_value(
                    &[local_variable(bindings, *assigned)?],
                    ast(tql::function(function.label().as_str(), arguments))?,
                    false,
                ))?);
            }
        }
    }
    Ok(output)
}

pub(crate) fn lower_operand(
    inputs: &[InputColumn],
    bindings: &[type_bridge_contract::migration_assertion::AssertionBinding],
    operand: &QueryOperand,
    row: Option<&InputRow>,
) -> Result<tql::Expr, Diagnostic> {
    match operand {
        QueryOperand::Binding { binding } => ast(tql::var(local_variable(bindings, *binding)?)),
        QueryOperand::Literal { value } => ast(tql::literal(value)),
        QueryOperand::Input { column } => match row {
            Some(row) => ast(tql::literal(
                row.values()
                    .get(usize::from(column.get()))
                    .and_then(Option::as_ref)
                    .ok_or_else(|| {
                        Diagnostic::new(
                            ErrorCode::QUERY_MISSING_INPUT_VALUE,
                            "pattern reads an input column absent from the bound row",
                        )
                    })?,
            )),
            None => ast(tql::var(
                inputs
                    .get(usize::from(column.get()))
                    .ok_or_else(|| {
                        Diagnostic::new(
                            ErrorCode::QUERY_MISSING_INPUT_VALUE,
                            "pattern reads an undeclared input column",
                        )
                    })?
                    .public_name()
                    .as_str(),
            )),
        },
    }
}

pub(crate) fn local_variable(
    bindings: &[type_bridge_contract::migration_assertion::AssertionBinding],
    binding: BindingId,
) -> Result<&str, Diagnostic> {
    bindings
        .get(usize::from(binding.get()))
        .map(|binding| binding.variable().as_str())
        .ok_or_else(|| {
            Diagnostic::new(
                ErrorCode::QUERY_UNKNOWN_BINDING,
                "validated plan references an unknown binding",
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multirow_given_iids_keep_each_literal_correlated_and_redacted() {
        use crate::query_plan_exec::{lower, lower_redacted, race};
        use type_bridge_contract::value::{CanonicalString, CanonicalValue};
        let rows = ["0x0123", "0xabcd", "0x0123"].map(|iid| {
            InputRow::new(vec![Some(CanonicalValue::String(
                CanonicalString::new(iid).unwrap(),
            ))])
        });
        let plan = race::scoped_given_iid("0x0123", false, false)
            .with_given_rows(rows.to_vec(), &race::schema())
            .unwrap();
        for display in [format!("{plan:?}"), format!("{plan:#?}")] {
            assert!(display.contains("row_count"));
            assert!(!display.contains("0x0123") && !display.contains("0xabcd"));
        }
        let query = tql::render(&lower(&plan).unwrap().query).unwrap();
        for iid in ["0x0123", "0xabcd"] {
            assert!(
                query.contains(&format!(
                    "{{ $wanted_iid == \"{iid}\"; $buyer iid {iid}; }}"
                )),
                "{query}"
            );
            assert!(query.contains(&format!("$buyer iid {iid}")), "{query}");
        }
        assert!(!query.contains("iid($buyer)"), "{query}");
        let redacted = tql::render(&lower_redacted(&plan).unwrap().query).unwrap();
        assert!(
            !redacted.contains("0x0123") && !redacted.contains("0xabcd"),
            "{redacted}"
        );
        let staged = crate::query_plan_exec::staged_query(&plan, true).unwrap();
        assert!(!staged.redacted_typeql.unwrap().contains("0xabcd"));
        let negative = race::scoped_given_iid("0x0123", true, false)
            .with_given_rows(rows.to_vec(), &race::schema())
            .unwrap();
        let query = tql::render(&lower(&negative).unwrap().query).unwrap();
        assert!(
            query.contains("$PlanNestedIid0 == $wanted_iid") && !query.contains("0x0123"),
            "{query}"
        );
    }

    #[test]
    fn null_and_uppercase_inputs_cannot_match_a_negative_textual_identity() {
        use crate::query_plan_exec::{lower, race};
        use crate::session::backend::GivenValue;
        use type_bridge_contract::value::{CanonicalString, CanonicalValue};
        let upper = CanonicalValue::String(CanonicalString::new("0xABCD").unwrap());
        let rows = vec![InputRow::new(vec![None]), InputRow::new(vec![Some(upper)])];
        let plan = race::scoped_given_iid_input("0xabcd", true, false, true)
            .with_given_rows(rows, &race::schema())
            .unwrap();
        let lowered = lower(&plan).unwrap();
        let text = tql::render(&lowered.query).unwrap();
        assert!(text.contains("$PlanNestedIid0 == $wanted_iid"));
        assert!(!text.contains("0xabcd") && !text.contains("0xABCD"));
        assert_eq!(
            lowered.given.unwrap().rows,
            [
                vec![GivenValue::Empty],
                vec![GivenValue::String("0xABCD".into())]
            ]
        );
    }

    #[test]
    fn singleton_given_iids_use_checked_literals_without_changing_negation() {
        use crate::query_plan_exec::{lower, lower_redacted, race};
        let plan = race::scoped_given_iid("0x0123", false, false);
        let query = tql::render(&lower(&plan).unwrap().query).unwrap();
        assert!(query.contains("iid 0x0123"), "{query}");
        let redacted = tql::render(&lower_redacted(&plan).unwrap().query).unwrap();
        assert!(!redacted.contains("0x0123"), "{redacted}");
        let staged = crate::query_plan_exec::staged_query(&plan, true).unwrap();
        assert!(staged.typeql.contains("iid 0x0123"));
        assert!(!staged.redacted_typeql.as_ref().unwrap().contains("0x0123"));
        let negative = race::scoped_given_iid("0x0123", true, false);
        let query = tql::render(&lower(&negative).unwrap().query).unwrap();
        assert!(query.contains("$PlanNestedIid0 == $wanted_iid"), "{query}");
        assert!(!query.contains("0x0123"), "{query}");
        assert!(tql::iid("0x01; delete $x;").is_err());
    }
}
