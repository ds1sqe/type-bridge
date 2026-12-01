//! The match projection and the identities that determine how often writes run.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FieldRead {
    Required,
    Selected,
    GroupKey,
    Sort,
    Reducer,
}

#[derive(Default)]
pub(super) struct Reads {
    pub(super) things: Vec<Thing>,
    values: Vec<(Value, FieldRead)>,
    literals: Vec<(Option<Thing>, OwnsFactId, Value)>,
}

impl Reads {
    pub(super) fn values(&self) -> impl Iterator<Item = &Value> {
        self.values.iter().map(|(value, _)| value)
    }

    fn columns(&mut self, columns: &[Column]) {
        for column in columns {
            match column {
                Column::Model(thing) | Column::Optional(thing) => self.things.push(thing.clone()),
                Column::Value(value) => self.values.push((value.clone(), FieldRead::Selected)),
                Column::Collect(_) => {}
            }
        }
    }

    pub(super) fn result(shape: &Shape) -> Self {
        let mut reads = Self::default();
        match shape {
            Shape::Written(thing) | Shape::Created(thing) => reads.things.push(thing.clone()),
            Shape::Rows(cols) | Shape::Count(cols) | Shape::Exists(cols) => reads.columns(cols),
            Shape::Reduce {
                columns,
                groups,
                reducers,
            } => {
                reads.columns(columns);
                reads.values.extend(
                    groups
                        .iter()
                        .cloned()
                        .map(|value| (value, FieldRead::GroupKey)),
                );
                reads.values.extend(
                    reducers
                        .iter()
                        .filter_map(|(_, value)| value.clone())
                        .map(|value| (value, FieldRead::Reducer)),
                );
            }
        }
        reads
    }

    fn fields(&mut self, owner: Option<&Thing>, fields: &[(OwnsFactId, Value)]) {
        for (field, value) in fields {
            self.values.push((value.clone(), FieldRead::Required));
            if matches!(value.0.as_ref(), ValueNode::Literal(_)) {
                self.literals
                    .push((owner.cloned(), field.clone(), value.clone()));
            }
        }
    }

    fn stage(stage: &Stage) -> Self {
        let mut reads = Self::default();
        match stage {
            Stage::Sort(terms) => reads.values.extend(
                terms
                    .iter()
                    .map(|(value, _)| (value.clone(), FieldRead::Sort)),
            ),
            Stage::Set(thing, fields) => {
                reads.things.push(thing.clone());
                reads.fields(Some(thing), fields);
            }
            Stage::Unset(thing, _) | Stage::Delete(thing) => reads.things.push(thing.clone()),
            Stage::Create {
                fields, players, ..
            } => {
                reads.fields(None, fields);
                reads
                    .things
                    .extend(players.iter().map(|(_, thing)| thing.clone()));
            }
            Stage::Link {
                relation, player, ..
            } => reads.things.extend([relation.clone(), player.clone()]),
            Stage::Limit(_) | Stage::Offset(_) => {}
            Stage::CreateRows { .. } => unreachable!("standalone rows"),
        }
        reads
    }
}

impl Stage {
    pub(super) fn writes(&self) -> bool {
        !matches!(self, Stage::Sort(_) | Stage::Limit(_) | Stage::Offset(_))
    }

    pub(super) fn can_add_rows(&self) -> bool {
        matches!(
            self,
            Stage::Create { put: true, .. } | Stage::Unset(..) | Stage::Link { unlink: true, .. }
        )
    }
}

pub(crate) fn split_statement() -> Diagnostic {
    Diagnostic::new(
        ErrorCode::QUERY_PLAN_STEP_WRITE_MULTIPLIES,
        ErrorCode::QUERY_PLAN_STEP_WRITE_MULTIPLIES.message(),
    )
}

/// Inputs of the leading match and the common tuple consumed by the writes.
#[derive(Default)]
pub(super) struct StatementReads {
    pub columns: BTreeSet<BindingId>,
    pub unpinned: BTreeSet<usize>,
    pub first_once: Option<usize>,
    pub lone_insert: bool,
}

fn different_literal_pins(a: &Thing, b: &Thing) -> bool {
    if let (Some(left), Some(right)) = (pinned_iid(a), pinned_iid(b))
        && left != right
    {
        return true;
    }
    let (Some((left_key, left)), Some((right_key, right))) = (pinned_key(a), pinned_key(b)) else {
        return false;
    };
    left_key == right_key && left.value_type() == right.value_type() && left != right
}

fn check_attribute(
    thing: &Thing,
    attribute: &AttributeId,
    earlier: &[Stage],
    builder: &mut PlanBuilder,
) -> Result<(), Diagnostic> {
    let reads_attribute = |field: &OwnsFactId| field.attribute() == attribute;
    for stage in earlier {
        let owner = match stage {
            Stage::Set(t, fields) if fields.iter().any(|(f, _)| reads_attribute(f)) => t,
            Stage::Unset(t, fields) if fields.iter().any(reads_attribute) => t,
            _ => continue,
        };
        if !different_literal_pins(owner, thing) {
            builder.require_disjoint_step_types(owner.type_id(), thing.type_id())?;
        }
    }
    Ok(())
}

fn check_value(
    value: &Value,
    earlier: &[Stage],
    flatten: &mut Flatten,
    writing: bool,
    answer: bool,
    usage: FieldRead,
) -> Result<(), Diagnostic> {
    match value.0.as_ref() {
        ValueNode::Field { thing, attribute } => {
            if writing && matches!(thing.root.as_ref(), Root::Created { .. }) {
                return Err(Diagnostic::new(
                    ErrorCode::QUERY_PLAN_WRITE_BINDING_NOT_FRESH,
                    "pass the value that was written instead of reading a newly created field",
                ));
            }
            check_attribute(thing, attribute, earlier, &mut flatten.builder)?;
            if answer {
                check_deleted_owner(thing, earlier, &mut flatten.builder)?;
            }
            if usage != FieldRead::GroupKey {
                flatten.builder.step_field(
                    OwnsFactId::new(thing.type_id().clone(), attribute.clone())
                        .expect("thing owner"),
                );
            }
        }
        ValueNode::Arith { lhs, rhs, .. } => {
            check_value(lhs, earlier, flatten, writing, answer, usage)?;
            check_value(rhs, earlier, flatten, writing, answer, usage)?;
        }
        ValueNode::Function { .. } if writing => return Err(split_statement()),
        ValueNode::Call { args, .. } | ValueNode::Function { args, .. } => {
            for arg in args {
                check_value(arg, earlier, flatten, writing, answer, usage)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// A carried condition or lookup filters once, where it was first mentioned.
fn check_conditions(
    node: &StepNode,
    reads: &[(usize, Reads)],
    builder: &mut PlanBuilder,
) -> Result<(), Diagnostic> {
    let mut conditions = BTreeSet::new();
    let mut keys = BTreeSet::new();
    let mut mentions = node.mentions.iter().peekable();
    for (i, read) in reads {
        let earlier = &node.stages[..*i];
        let mut pending: Vec<_> = read.things.iter().collect();
        while let Some((_, thing)) = mentions.next_if(|(stage, _)| stage == i) {
            pending.push(thing);
        }
        for value in read.values() {
            visit_owners(value, &mut |thing, _| pending.push(thing));
        }
        let mut fields = Vec::new();
        while let Some(thing) = pending.pop() {
            let mut visit = |owner, field| {
                pending.push(owner);
                if let Some(field) = field {
                    fields.push((owner, field));
                }
            };
            if let Root::Matched {
                key: Some((attribute, value)),
                ..
            } = thing.root.as_ref()
                && keys.insert(identity(thing))
            {
                check_attribute(thing, attribute, earlier, builder)?;
                visit_owners(value, &mut visit);
            }
            let mut clauses: Vec<_> = thing.conditions.iter().collect();
            while let Some(condition) = clauses.pop() {
                if !conditions.insert(condition_identity(condition)) {
                    continue;
                }
                // Conjunction adds its conditions to the same match scope.
                if let ConditionNode::All(parts) = condition.0.as_ref() {
                    clauses.extend(parts);
                } else {
                    condition.visit_reads(false, &mut |owner, field, _| visit(owner, field));
                }
            }
        }
        for (thing, field) in fields {
            check_attribute(thing, field, earlier, builder)?;
        }
    }
    Ok(())
}

fn check_deleted_owner(
    thing: &Thing,
    stages: &[Stage],
    builder: &mut PlanBuilder,
) -> Result<(), Diagnostic> {
    for stage in stages {
        if let Stage::Delete(deleted) = stage
            && !different_literal_pins(deleted, thing)
        {
            builder.require_disjoint_step_types(deleted.type_id(), thing.type_id())?;
        }
    }
    Ok(())
}

pub(super) fn late_answer(node: &StepNode, writing: bool) -> bool {
    writing
        || node
            .stages
            .iter()
            .any(|s| matches!(s, Stage::Limit(_) | Stage::Offset(_)))
        || matches!(&node.shape, Shape::Reduce { groups, .. } if !groups.is_empty())
}

/// The TypeQL expression assignment is outside the optional match.
pub(crate) fn check_expression_input(
    code: Option<ErrorCode>,
    nullable: bool,
) -> Result<(), Diagnostic> {
    if nullable && let Some(code) = code {
        return Err(Diagnostic::new(code, code.message()));
    }
    Ok(())
}

impl Flatten {
    fn read_operand(
        &mut self,
        value: &Value,
        usage: FieldRead,
    ) -> Result<QueryOperand, Diagnostic> {
        if matches!(
            usage,
            FieldRead::Selected | FieldRead::Sort | FieldRead::Reducer
        ) {
            let mut fields = Vec::new();
            visit_value_owners(value, &mut |leaf, thing, field| {
                if let Some(field) = field {
                    fields.push((value_key(leaf), thing, field));
                }
            });
            let expression = matches!(
                value.0.as_ref(),
                ValueNode::Arith { .. } | ValueNode::Call { .. } | ValueNode::Function { .. }
            )
            .then_some(if usage == FieldRead::Selected || fields.is_empty() {
                ErrorCode::QUERY_PLAN_EXPRESSION_OPTIONAL_INPUT
            } else {
                ErrorCode::QUERY_PLAN_STEP_FIELD_PRESENCE
            });
            if self.optional_values.contains(&value_key(value)) {
                check_expression_input(expression, true)?;
                return self.operand(value);
            }
            for (key, thing, attribute) in fields {
                let owner = self.thing(thing)?;
                let field = OwnsFactId::new(thing.type_id().clone(), attribute.clone())
                    .expect("thing owner");
                let binding = self.builder.step_optional_field(
                    owner,
                    field,
                    usage == FieldRead::Reducer,
                    expression,
                );
                self.operands.insert(key, QueryOperand::Binding { binding });
            }
        }
        self.operand(value)
    }

    pub(super) fn read_answer(
        &mut self,
        node: &StepNode,
        writing: bool,
    ) -> Result<bool, Diagnostic> {
        if !late_answer(node, writing) {
            return Ok(false);
        }
        let reads = Reads::result(&node.shape);
        let values: Vec<_> = reads
            .values
            .iter()
            .filter(|(v, _)| !self.optional_values.contains(&value_key(v)))
            .collect();
        if values.is_empty() {
            return Ok(false);
        }
        self.builder.rematch();
        self.operands
            .retain(|key, _| self.optional_values.contains(key));
        for &(value, usage) in &values {
            let mut things = Vec::new();
            owners(value, &mut things);
            for thing in things {
                if self.things.contains_key(&identity(&thing)) {
                    continue;
                }
                if *usage == FieldRead::GroupKey {
                    self.thing(&thing)?;
                    continue;
                }
                // The pin and its fields belong to one optional scope. A
                // missing pin leaves the input row and all its cells absent.
                self.nested(PlanBuilder::optional, false);
                self.thing(&thing)?;
                for &(v, _) in &values {
                    let mut reads_pin = false;
                    visit_owners(v, &mut |owner, _| reads_pin |= owner.same(&thing));
                    if !reads_pin {
                        continue;
                    }
                    self.optional_values.insert(value_key(v));
                    if matches!(v.0.as_ref(), ValueNode::Field { .. }) {
                        self.nested(PlanBuilder::optional, false);
                        let operand = self.operand(v)?;
                        self.end();
                        self.operands.insert(value_key(v), operand);
                    }
                }
                self.end();
            }
            self.read_operand(value, *usage)?;
        }
        Ok(true)
    }
}

impl StatementReads {
    pub(super) fn new(
        flatten: &mut Flatten,
        node: &StepNode,
        writing: bool,
    ) -> Result<Self, Diagnostic> {
        let mut uses = Self::default();
        let mut reads: Vec<_> = node
            .stages
            .iter()
            .map(Reads::stage)
            .chain(std::iter::once(Reads::result(&node.shape)))
            .enumerate()
            .collect();
        if writing {
            check_conditions(node, &reads, &mut flatten.builder)?;
        }
        // Only the leading conditions have bound fields here. A set operand
        // must not count its own field read as proof of presence.
        if node.stages.iter().filter(|s| s.writes()).nth(1).is_some() {
            for stage in &node.stages {
                if let Stage::Set(_, fields) = stage {
                    for (_, value) in fields {
                        visit_owners(value, &mut |thing, field| {
                            if let Some(field) = field
                                && let Some(&owner) = flatten.things.get(&identity(thing))
                            {
                                flatten.builder.step_set_input(
                                    owner,
                                    OwnsFactId::new(thing.type_id().clone(), field.clone())
                                        .expect("thing owner"),
                                );
                            }
                        });
                    }
                }
            }
        }
        // Record the answer's columns first, then the stages in order.
        reads.rotate_right(1);
        let matched = |thing: &Thing| matches!(thing.root.as_ref(), Root::Matched { .. });
        let anchor = reads
            .iter()
            .flat_map(|(_, r)| &r.things)
            .find(|t| matched(t))
            .cloned();
        if let Some(anchor) = &anchor {
            for (_, read) in &reads {
                for (owner, field, value) in &read.literals {
                    let owner = owner.as_ref().filter(|t| matched(t)).unwrap_or(anchor);
                    let site = Site::new(flatten.thing(owner)?, field.attribute().label().as_str());
                    let ValueNode::Literal(literal) = value.0.as_ref() else {
                        unreachable!()
                    };
                    let binding = flatten.builder.let_value(
                        site,
                        Expr::Operand(QueryOperand::Literal {
                            value: literal.clone(),
                        }),
                    );
                    flatten
                        .operands
                        .insert(value_key(value), QueryOperand::Binding { binding });
                    uses.columns.insert(binding);
                }
            }
        }
        let late = late_answer(node, writing);
        let mut outside = BTreeSet::new();
        let mut created_per_match = BTreeSet::new();
        for (i, read) in &mut reads {
            let stage = node.stages.get(*i);
            let mut dependencies = Vec::new();
            for (value, usage) in &read.values {
                if writing || matches!(usage, FieldRead::Sort | FieldRead::Selected) {
                    check_value(
                        value,
                        &node.stages[..*i],
                        flatten,
                        writing,
                        stage.is_none(),
                        *usage,
                    )?;
                }
                owners(value, &mut dependencies);
                if *usage == FieldRead::Required
                    && let QueryOperand::Binding { binding } = flatten.operand(value)?
                {
                    uses.columns.insert(binding);
                }
            }
            if let Some(Stage::Set(target, _)) = stage
                && dependencies.iter().any(|t| !target.same(t) && !pinned(t))
            {
                return Err(split_statement());
            }
            let mut unpinned = BTreeSet::new();
            for thing in read.things.iter().chain(&dependencies) {
                if matched(thing) && !pinned(thing) {
                    unpinned.insert(identity(thing));
                } else if created_per_match.contains(&identity(thing)) {
                    unpinned.extend(&uses.unpinned);
                }
            }
            if stage.is_some_and(Stage::writes) {
                uses.lone_insert = flatten.matched
                    && matches!(stage, Some(Stage::Create { put: false, .. }))
                    && unpinned.is_empty()
                    && (!uses.unpinned.is_empty()
                        || read.things.is_empty() && dependencies.is_empty());
                if unpinned.is_empty() {
                    uses.first_once.get_or_insert(*i);
                } else if uses.first_once.is_some()
                    || !uses.unpinned.is_empty() && unpinned != uses.unpinned
                {
                    return Err(split_statement());
                } else {
                    if let Some(Stage::Create { thing, .. }) = stage {
                        created_per_match.insert(identity(thing));
                    }
                    uses.unpinned = unpinned;
                }
            } else {
                outside.extend(unpinned);
            }
            if !matches!(stage, Some(Stage::Create { put: true, .. })) {
                read.things.extend(dependencies);
            }
        }
        if writing && !outside.is_subset(&uses.unpinned) {
            return Err(split_statement());
        }
        reads.rotate_left(1); // Bind sort terms before the answer that may reuse them.
        for (i, read) in reads {
            for (value, usage) in &read.values {
                if (*usage == FieldRead::Sort
                    || i == node.stages.len()
                        && (!late || flatten.optional_values.contains(&value_key(value))))
                    && let QueryOperand::Binding { binding } =
                        flatten.read_operand(value, *usage)?
                {
                    uses.columns.insert(binding);
                }
            }
            for thing in read.things {
                if matched(&thing)
                    && (i != node.stages.len()
                        || !late
                        || flatten.things.contains_key(&identity(&thing)))
                {
                    uses.columns.insert(flatten.thing(&thing)?);
                }
            }
        }
        Ok(uses)
    }
}

pub(super) fn check_stage_order(node: &StepNode) -> Result<(), Diagnostic> {
    let Some(first) = node.stages.iter().position(Stage::writes) else {
        return Ok(());
    };
    let last = node.stages.iter().rposition(Stage::writes).unwrap();
    if matches!(node.shape, Shape::Exists(_))
        || node.stages[first..last]
            .iter()
            .any(|s| !s.writes() || s.can_add_rows())
        || first != last && matches!(node.stages[last], Stage::Create { put: true, .. })
    {
        return Err(split_statement());
    }
    if let Stage::Create { put: true, .. } = &node.stages[last] {
        let mut answer = Reads::result(&node.shape);
        for (value, _) in &answer.values {
            owners(value, &mut answer.things);
        }
        // A source identity in the answer would also enter the put's
        // input projection and turn equal written tuples into two writes.
        if answer
            .things
            .iter()
            .any(|thing| matches!(thing.root.as_ref(), Root::Matched { .. }))
        {
            return Err(split_statement());
        }
    }
    Ok(())
}
