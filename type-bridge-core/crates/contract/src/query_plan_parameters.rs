//! Value provenance for inspection of generated and remotely received plans.
//! Executable canonical bytes never include this metadata.

use super::*;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ParameterPosition {
    Assignment {
        stage: usize,
        pattern: usize,
    },
    NestedIid {
        stage: usize,
        binding: BindingId,
        occurrence: usize,
    },
    Comparison {
        stage: usize,
        binding: BindingId,
        occurrence: usize,
    },
    Iid {
        stage: usize,
        pattern: usize,
    },
    Field {
        stage: usize,
        thing: usize,
        field: usize,
    },
}

// A sealed manager plan records the operand at each named slot. Freshly
// decoded or constructed plans have no seal and receive blanket redaction.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct InspectionDomains {
    expected_count: usize,
    pub(super) authored_literals: bool,
    operands: BTreeMap<String, InspectionOperand<'static>>,
}

#[derive(Clone, PartialEq, Eq)]
enum InspectionOperand<'a> {
    Iid(std::borrow::Cow<'a, str>),
    Scalar(std::borrow::Cow<'a, CanonicalValue>),
}

impl InspectionOperand<'_> {
    fn into_owned(self) -> InspectionOperand<'static> {
        match self {
            Self::Iid(iid) => InspectionOperand::Iid(std::borrow::Cow::Owned(iid.into_owned())),
            Self::Scalar(value) => {
                InspectionOperand::Scalar(std::borrow::Cow::Owned(value.into_owned()))
            }
        }
    }
}

impl ParameterPosition {
    fn stage_mut(&mut self) -> &mut usize {
        match self {
            Self::Assignment { stage, .. }
            | Self::NestedIid { stage, .. }
            | Self::Comparison { stage, .. }
            | Self::Iid { stage, .. }
            | Self::Field { stage, .. } => stage,
        }
    }

    fn resolve<'a>(&self, plan: &'a QueryPlan) -> Option<InspectionOperand<'a>> {
        use ParameterPosition::*;
        fn literal(operand: &QueryOperand) -> Option<InspectionOperand<'_>> {
            match operand {
                QueryOperand::Literal { value } => {
                    Some(InspectionOperand::Scalar(std::borrow::Cow::Borrowed(value)))
                }
                _ => None,
            }
        }
        match *self {
            Iid { stage, pattern } => {
                let Stage::Match { patterns } = plan.pipeline.get(stage)? else {
                    return None;
                };
                let Pattern::Iid { iid, .. } = patterns.get(pattern)? else {
                    return None;
                };
                Some(InspectionOperand::Iid(std::borrow::Cow::Borrowed(iid)))
            }
            Assignment { stage, pattern } => {
                let Stage::Match { patterns } = plan.pipeline.get(stage)? else {
                    return None;
                };
                let Pattern::Let {
                    expr: Expr::Operand(operand),
                    ..
                } = patterns.get(pattern)?
                else {
                    return None;
                };
                literal(operand)
            }
            NestedIid {
                stage,
                binding,
                occurrence,
            }
            | Comparison {
                stage,
                binding,
                occurrence,
            } => {
                let Stage::Match { patterns } = plan.pipeline.get(stage)? else {
                    return None;
                };
                let comparison = matches!(self, Comparison { .. });
                let mut remaining = occurrence;
                patterns.iter().find_map(|p| match p {
                    Pattern::Read(read) => {
                        read_operand(read, binding, comparison, &mut remaining).and_then(literal)
                    }
                    _ => None,
                })
            }
            Field {
                stage,
                thing,
                field,
            } => {
                let operand = match plan.pipeline.get(stage)? {
                    Stage::Insert { things } | Stage::Put { things, .. } => {
                        &things.get(thing)?.fields.get(field)?.1
                    }
                    Stage::Update { sets } if thing == 0 => {
                        let Set::Field { operand, .. } = sets.get(field)? else {
                            return None;
                        };
                        operand
                    }
                    Stage::Attach { items } if thing == 0 => {
                        let AttachItem::Has { operand, .. } = items.get(field)? else {
                            return None;
                        };
                        operand
                    }
                    _ => return None,
                };
                literal(operand)
            }
        }
    }
}

fn read_operand<'a>(
    pattern: &'a QueryPattern,
    binding: BindingId,
    comparison: bool,
    remaining: &mut usize,
) -> Option<&'a QueryOperand> {
    let operand = match pattern {
        QueryPattern::Iid {
            binding: owner,
            iid: operand @ QueryOperand::Literal { .. },
        } if !comparison && *owner == binding => operand,
        QueryPattern::Value {
            left: QueryOperand::Binding { binding: owner },
            right: operand @ QueryOperand::Literal { .. },
            ..
        } if comparison && *owner == binding => operand,
        QueryPattern::Or { branches } => {
            return branches
                .iter()
                .flatten()
                .find_map(|p| read_operand(p, binding, comparison, remaining));
        }
        QueryPattern::Try { patterns } | QueryPattern::Not { patterns } => {
            return patterns
                .iter()
                .find_map(|p| read_operand(p, binding, comparison, remaining));
        }
        _ => return None,
    };
    if *remaining == 0 {
        Some(operand)
    } else {
        *remaining -= 1;
        None
    }
}

impl QueryPlan {
    /// Seal the origins assigned by the local manager builder.
    #[doc(hidden)]
    pub fn seal_manager_parameters(&mut self) {
        let mut operands = BTreeMap::new();
        for (position, name) in &self.literal_parameters {
            let Some(operand) = position.resolve(self) else {
                self.inspection_domains = None;
                return;
            };
            if operands
                .insert(name.clone(), operand.into_owned())
                .is_some()
            {
                self.inspection_domains = None;
                return;
            }
        }
        self.inspection_domains = Some(Box::new(InspectionDomains {
            expected_count: self.literal_parameters.len(),
            authored_literals: true,
            operands,
        }));
    }

    /// Whether the plan contains manager-supplied inspection marks.
    #[doc(hidden)]
    pub fn has_literal_parameters(&self) -> bool {
        !self.literal_parameters.is_empty()
    }

    /// Whether local inspection may retain authored literals.
    #[doc(hidden)]
    pub fn known_inspection(&self) -> bool {
        self.inspection_domains.as_ref().is_some_and(|seal| {
            !self.remote_inspection
                && self.literal_parameters.len() == seal.expected_count
                && self.literal_parameters.iter().all(|(position, name)| {
                    seal.operands
                        .get(name)
                        .is_some_and(|expected| position.resolve(self).as_ref() == Some(expected))
                })
        })
    }

    /// Only an unchanged, sealed manager pipeline can vouch for unnamed literals.
    #[doc(hidden)]
    pub fn retains_authored_literals(&self) -> bool {
        self.known_inspection()
            && self
                .inspection_domains
                .as_ref()
                .is_some_and(|seal| seal.authored_literals)
    }

    pub(super) fn shift_parameter_stages(&mut self, insertion: usize) {
        self.literal_parameters = std::mem::take(&mut self.literal_parameters)
            .into_iter()
            .map(|(mut position, name)| {
                let stage = position.stage_mut();
                if *stage >= insertion {
                    *stage += 1;
                }
                (position, name)
            })
            .collect();
    }

    /// Carry caller positions from the first match into a derived match.
    /// Each pair identifies the same cloned pattern before and after the edit.
    pub(super) fn remap_first_match_parameters(
        &mut self,
        source: &Self,
        stage: usize,
        indices: &[(usize, usize)],
    ) {
        use ParameterPosition::{Assignment, Comparison, Iid, NestedIid};
        let valid_copy = match (source.pipeline.first(), self.pipeline.get(stage)) {
            (Some(Stage::Match { patterns: original }), Some(Stage::Match { patterns: copy })) => {
                let mut destinations = BTreeSet::new();
                indices.iter().all(|(old, new)| {
                    destinations.insert(*new)
                        && original
                            .get(*old)
                            .is_some_and(|pattern| copy.get(*new) == Some(pattern))
                })
            }
            _ => false,
        };
        if !valid_copy {
            self.inspection_domains = None;
            return;
        }
        if stage == 0 {
            self.literal_parameters.retain(|key, _| {
                !matches!(
                    key,
                    Iid { stage: 0, .. }
                        | Assignment { stage: 0, .. }
                        | NestedIid { stage: 0, .. }
                        | Comparison { stage: 0, .. }
                )
            });
        }
        for (key, name) in &source.literal_parameters {
            let mut next = key.clone();
            match &mut next {
                Iid { stage: s, pattern } | Assignment { stage: s, pattern } if *s == 0 => {
                    let Some((_, new)) = indices.iter().find(|(old, _)| old == pattern) else {
                        continue;
                    };
                    *pattern = *new;
                    *s = stage;
                }
                NestedIid { stage: s, .. } | Comparison { stage: s, .. }
                    if *s == 0 && !indices.is_empty() =>
                {
                    *s = stage
                }
                _ => continue,
            }
            self.literal_parameters.insert(next, name.clone());
        }
        if let Some(seal) = &mut self.inspection_domains {
            seal.expected_count = self.literal_parameters.len();
        }
    }

    pub(crate) fn enable_remote_inspection(&mut self) {
        self.remote_inspection = true;
    }

    /// Whether the receiving server must conceal every bindable literal.
    #[doc(hidden)]
    pub const fn remote_inspection(&self) -> bool {
        self.remote_inspection
    }

    /// Mark a validated manager root IID for local inspection.
    #[doc(hidden)]
    pub fn mark_root_iid_parameter(
        &mut self,
        stage: usize,
        pattern: usize,
    ) -> Result<(), Diagnostic> {
        self.mark_iid_parameter(stage, pattern, "root_iid")
    }

    /// Mark the caller's IID in an identity guard.
    #[doc(hidden)]
    pub fn mark_probe_iid_parameter(
        &mut self,
        stage: usize,
        pattern: usize,
    ) -> Result<(), Diagnostic> {
        self.mark_iid_parameter(stage, pattern, "probe_iid")
    }

    fn mark_iid_parameter(
        &mut self,
        stage: usize,
        pattern: usize,
        role: &str,
    ) -> Result<(), Diagnostic> {
        if !matches!(self.pipeline.get(stage), Some(Stage::Match { patterns }) if matches!(patterns.get(pattern), Some(Pattern::Iid { .. })))
            || self.root_iid_parameter(stage, pattern).is_some()
        {
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "query_plan_literal_parameter",
                "IID parameter must identify a distinct IID pattern",
            ));
        }
        let ordinal = self
            .literal_parameters
            .values()
            .filter(|name| name.starts_with(role))
            .count();
        self.literal_parameters.insert(
            ParameterPosition::Iid { stage, pattern },
            format!("{role}_{ordinal}"),
        );
        Ok(())
    }

    /// Return the durable inspection name for a marked literal IID.
    #[doc(hidden)]
    pub fn root_iid_parameter(&self, stage: usize, pattern: usize) -> Option<&str> {
        self.literal_parameters
            .get(&ParameterPosition::Iid { stage, pattern })
            .map(String::as_str)
    }

    /// Record identity literals under the lexical match scopes of a generated
    /// root or player. The binding is allocated exclusively by that helper.
    #[doc(hidden)]
    pub fn mark_manager_iids(&mut self, binding: BindingId, player: bool) {
        let role = if player { "player_iid" } else { "root_iid" };
        let mut ordinal = self
            .literal_parameters
            .values()
            .filter(|name| name.starts_with(role))
            .count();
        for (stage, node) in self.pipeline.iter().enumerate() {
            if let Stage::Match { patterns } = node {
                let mut occurrence = 0;
                for (pattern, entry) in patterns.iter().enumerate() {
                    match entry {
                        Pattern::Iid { binding: owner, .. } if *owner == binding => {
                            let position = ParameterPosition::Iid { stage, pattern };
                            if let std::collections::btree_map::Entry::Vacant(slot) =
                                self.literal_parameters.entry(position)
                            {
                                slot.insert(format!("{role}_{ordinal}"));
                                ordinal += 1;
                            }
                        }
                        Pattern::Read(read) => {
                            for _ in 0..count_parameter_reads(read, binding, false) {
                                let position = ParameterPosition::NestedIid {
                                    stage,
                                    binding,
                                    occurrence,
                                };
                                self.literal_parameters
                                    .insert(position, format!("{role}_{ordinal}"));
                                occurrence += 1;
                                ordinal += 1;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// Return the inspection name of a scoped literal identity constraint.
    #[doc(hidden)]
    pub fn nested_iid_parameter(
        &self,
        stage: usize,
        binding: BindingId,
        occurrence: usize,
    ) -> Option<&str> {
        self.literal_parameters
            .get(&ParameterPosition::NestedIid {
                stage,
                binding,
                occurrence,
            })
            .map(String::as_str)
    }

    /// Identify caller comparisons on a helper-owned attribute, including
    /// repeated occurrences in disjoint alternatives of a compact guard.
    #[doc(hidden)]
    pub fn mark_comparison_parameter(&mut self, binding: BindingId, role: QueryVariable) {
        let role = role.as_str();
        let mut ordinal = self
            .literal_parameters
            .values()
            .filter(|name| name.starts_with(role))
            .count();
        for (stage, node) in self.pipeline.iter().enumerate() {
            if let Stage::Match { patterns } = node {
                let count: usize = patterns
                    .iter()
                    .map(|p| match p {
                        Pattern::Read(read) => count_parameter_reads(read, binding, true),
                        _ => 0,
                    })
                    .sum();
                for occurrence in 0..count {
                    self.literal_parameters.insert(
                        ParameterPosition::Comparison {
                            stage,
                            binding,
                            occurrence,
                        },
                        format!("{role}_{ordinal}"),
                    );
                    ordinal += 1;
                }
            }
        }
    }

    /// Inspection parameter at a scoped literal comparison.
    #[doc(hidden)]
    pub fn comparison_parameter(
        &self,
        stage: usize,
        binding: BindingId,
        occurrence: usize,
    ) -> Option<&str> {
        self.literal_parameters
            .get(&ParameterPosition::Comparison {
                stage,
                binding,
                occurrence,
            })
            .map(String::as_str)
    }

    /// Record a caller scalar retained by a generated write assignment.
    #[doc(hidden)]
    pub fn mark_write_assignment(&mut self, binding: BindingId) {
        let ordinal = self
            .literal_parameters
            .values()
            .filter(|name| name.starts_with("write_value_"))
            .count();
        for (stage, node) in self.pipeline.iter().enumerate() {
            if let Stage::Match { patterns } = node
                && let Some(pattern) = patterns.iter().position(|p| matches!(p, Pattern::Let { binding: owner, expr: Expr::Operand(QueryOperand::Literal {..}) } if *owner == binding))
            {
                self.literal_parameters.insert(ParameterPosition::Assignment { stage, pattern }, format!("write_value_{ordinal}"));
                break;
            }
        }
    }

    /// Parameter for a helper-owned literal assignment at this match position.
    #[doc(hidden)]
    pub fn assignment_parameter(&self, stage: usize, pattern: usize) -> Option<&str> {
        self.literal_parameters
            .get(&ParameterPosition::Assignment { stage, pattern })
            .map(String::as_str)
    }

    /// Mark the fields of a manager-generated write whose literal field
    /// operands all originate in caller-supplied attributes.
    #[doc(hidden)]
    pub fn mark_write_fields(&mut self) {
        let mut ordinal = self
            .literal_parameters
            .values()
            .filter(|name| name.starts_with("write_value_"))
            .count();
        let mut record = |stage, thing, field, operand: &QueryOperand| {
            if matches!(operand, QueryOperand::Literal { .. }) {
                let position = ParameterPosition::Field {
                    stage,
                    thing,
                    field,
                };
                self.literal_parameters
                    .insert(position, format!("write_value_{ordinal}"));
                ordinal += 1;
            }
        };
        for (stage, node) in self.pipeline.iter().enumerate() {
            match node {
                Stage::Insert { things } | Stage::Put { things, .. } => {
                    for (thing, item) in things.iter().enumerate() {
                        for (field, (_, operand)) in item.fields.iter().enumerate() {
                            record(stage, thing, field, operand);
                        }
                    }
                }
                Stage::Update { sets } => {
                    for (field, item) in sets.iter().enumerate() {
                        if let Set::Field { operand, .. } = item {
                            record(stage, 0, field, operand);
                        }
                    }
                }
                Stage::Attach { items } => {
                    for (field, item) in items.iter().enumerate() {
                        if let AttachItem::Has { operand, .. } = item {
                            record(stage, 0, field, operand);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Inspection name for a caller value at the exact write-field position.
    #[doc(hidden)]
    pub fn write_field_parameter(&self, stage: usize, thing: usize, field: usize) -> Option<&str> {
        self.literal_parameters
            .get(&ParameterPosition::Field {
                stage,
                thing,
                field,
            })
            .map(String::as_str)
    }

    /// Value-free structural serialization shared by explanations and their fingerprints.
    #[doc(hidden)]
    pub fn inspection_shape_bytes(&self) -> Result<Vec<u8>, Diagnostic> {
        let mut shape = self.clone();
        shape.given_rows = None;
        if !self.retains_authored_literals() {
            let mut structure = crate::codec::json_value(&shape)?;
            conceal_literal_values(&mut structure);
            return to_canonical_json_with_limits(&structure, self.limits.codec);
        }
        let mut has_write_fields = false;
        for position in self.literal_parameters.keys() {
            match *position {
                ParameterPosition::Iid { stage, pattern } => {
                    if let Stage::Match { patterns } = &mut shape.pipeline[stage]
                        && let Pattern::Iid { iid, .. } = &mut patterns[pattern]
                    {
                        iid.clear();
                    }
                }
                ParameterPosition::Assignment { .. }
                | ParameterPosition::NestedIid { .. }
                | ParameterPosition::Field { .. }
                | ParameterPosition::Comparison { .. } => has_write_fields = true,
            }
        }
        if has_write_fields || self.remote_inspection {
            let mut structure = crate::codec::json_value(&shape)?;
            for position in self.literal_parameters.keys() {
                if let ParameterPosition::Assignment { stage, pattern } = *position {
                    conceal_literal_values(
                        &mut structure["pipeline"][stage]["patterns"][pattern]["expr"]["value"],
                    );
                }
                if let ParameterPosition::Field {
                    stage,
                    thing,
                    field,
                } = *position
                {
                    let node = &mut structure["pipeline"][stage];
                    let operand = match &shape.pipeline[stage] {
                        Stage::Attach { .. } => &mut node["items"][field]["operand"],
                        Stage::Update { .. } => &mut node["sets"][field]["operand"],
                        _ => &mut node["things"][thing]["fields"][field][1],
                    };
                    conceal_literal_values(operand);
                }
            }
            if let Some(stages) = structure["pipeline"].as_array_mut() {
                for (stage, value) in stages.iter_mut().enumerate() {
                    let mut counts = BTreeMap::new();
                    if let Some(patterns) = value.get_mut("patterns") {
                        conceal_local_reads(patterns, stage, &self.literal_parameters, &mut counts);
                    }
                }
            }
            if self.remote_inspection {
                conceal_literal_values(&mut structure);
            }
            to_canonical_json_with_limits(&structure, self.limits.codec)
        } else {
            shape.canonical_bytes()
        }
    }

    /// Fingerprint the structural program for diagnostics in a separate domain.
    pub fn shape_fingerprint(&self) -> Result<Fingerprint, Diagnostic> {
        let bytes = self.inspection_shape_bytes()?;
        Ok(Fingerprint::compute(
            FingerprintDomain::new(QUERY_PLAN_SHAPE_FINGERPRINT_DOMAIN)?,
            CanonicalizationVersion::new(QUERY_PLAN_CANONICALIZATION)?,
            None,
            &bytes,
        ))
    }
}

fn count_parameter_reads(pattern: &QueryPattern, binding: BindingId, comparison: bool) -> usize {
    match pattern {
        QueryPattern::Iid {
            binding: owner,
            iid: QueryOperand::Literal { .. },
        } => usize::from(!comparison && *owner == binding),
        QueryPattern::Value {
            left: QueryOperand::Binding { binding: owner },
            right: QueryOperand::Literal { .. },
            ..
        } => usize::from(comparison && *owner == binding),
        QueryPattern::Or { branches } => branches
            .iter()
            .flatten()
            .map(|p| count_parameter_reads(p, binding, comparison))
            .sum(),
        QueryPattern::Try { patterns } | QueryPattern::Not { patterns } => patterns
            .iter()
            .map(|p| count_parameter_reads(p, binding, comparison))
            .sum(),
        _ => 0,
    }
}

fn conceal_local_reads(
    node: &mut serde_json::Value,
    stage: usize,
    parameters: &BTreeMap<ParameterPosition, String>,
    counts: &mut BTreeMap<(BindingId, bool), usize>,
) {
    match node {
        serde_json::Value::Array(items) => {
            for item in items {
                conceal_local_reads(item, stage, parameters, counts);
            }
        }
        serde_json::Value::Object(fields) => {
            let location = match fields.get("kind").and_then(serde_json::Value::as_str) {
                Some("iid") => fields.get("binding").map(|id| (id, "iid", false)),
                Some("value") => fields
                    .get("left")
                    .and_then(|left| left.get("binding"))
                    .map(|id| (id, "right", true)),
                _ => None,
            };
            if let Some((id, key, comparison)) = location
                && let Some(id) = id.as_u64().and_then(|id| u16::try_from(id).ok())
                && let Ok(binding) = BindingId::new(id)
                && let Some(literal) = fields.get_mut(key)
                && literal.get("kind").and_then(serde_json::Value::as_str) == Some("literal")
            {
                let count = counts.entry((binding, comparison)).or_default();
                let occurrence = *count;
                *count += 1;
                let position = if comparison {
                    ParameterPosition::Comparison {
                        stage,
                        binding,
                        occurrence,
                    }
                } else {
                    ParameterPosition::NestedIid {
                        stage,
                        binding,
                        occurrence,
                    }
                };
                if parameters.contains_key(&position) {
                    conceal_literal_values(literal);
                }
            }
            for key in ["patterns", "branches"] {
                if let Some(children) = fields.get_mut(key) {
                    conceal_local_reads(children, stage, parameters, counts);
                }
            }
        }
        _ => {}
    }
}

// The shape is built from the validated canonical vocabulary, which uses
// the same operand encoding in function bodies, nested predicates and writes.
fn conceal_literal_values(node: &mut serde_json::Value) {
    match node {
        serde_json::Value::Object(fields) => {
            if fields.get("kind").and_then(serde_json::Value::as_str) == Some("literal")
                && let Some(value) = fields.get_mut("value")
                && let Some(kind) = value.get("kind").and_then(serde_json::Value::as_str)
            {
                *value = serde_json::Value::String(kind.to_owned());
                return;
            }
            if let Some(serde_json::Value::String(iid)) = fields.get_mut("iid") {
                iid.clear();
            }
            fields.values_mut().for_each(conceal_literal_values);
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(conceal_literal_values),
        _ => {}
    }
}
