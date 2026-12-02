//! The match projection and the identities that determine how often writes run.
use super::*;

use crate::query_plan::FieldRead;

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
                Column::Value(value) => self.values.push((value.clone(), FieldRead::Scalar)),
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
                reads.values.extend(
                    groups
                        .iter()
                        .cloned()
                        .map(|value| (value, FieldRead::GroupKey)),
                );
                reads.columns(columns);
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
                    .map(|(value, _)| (value.clone(), FieldRead::Scalar)),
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

fn step_write_value() -> Diagnostic {
    Diagnostic::new(
        ErrorCode::QUERY_PLAN_STEP_WRITE_VALUE,
        "a later stage or answer may read a field written earlier. Use separate statements in one transaction",
    )
}

fn split_statement() -> Diagnostic {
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
    conflict: fn() -> Diagnostic,
) -> Result<(), Diagnostic> {
    let same_attribute = |field: &OwnsFactId| field.attribute() == attribute;
    for stage in earlier {
        let owner = match stage {
            Stage::Set(t, fields) if fields.iter().any(|(f, _)| same_attribute(f)) => t,
            Stage::Unset(t, fields) if fields.iter().any(same_attribute) => t,
            _ => continue,
        };
        if !different_literal_pins(owner, thing) {
            builder.require_disjoint_step_types(owner.type_id(), thing.type_id(), conflict)?;
        }
    }
    Ok(())
}

fn check_value<'a>(
    value: &'a Value,
    writing: bool,
    read: &mut impl FnMut(&'a Thing, Option<&'a AttributeId>) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    match value.0.as_ref() {
        ValueNode::Field { thing, attribute } => read(thing, Some(attribute))?,
        ValueNode::Thing(thing) | ValueNode::Iid(thing) => read(thing, None)?,
        ValueNode::Arith { lhs, rhs, .. } => {
            check_value(lhs, writing, read)?;
            check_value(rhs, writing, read)?;
        }
        ValueNode::Function { .. } if writing => return Err(split_statement()),
        ValueNode::Call { args, .. } | ValueNode::Function { args, .. } => {
            for arg in args {
                check_value(arg, writing, read)?;
            }
        }
        ValueNode::Literal(_) => {}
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
        let after_write = earlier.iter().any(Stage::writes);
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
            let mut operands = Vec::new();
            if let Root::Matched {
                key: Some((attribute, value)),
                ..
            } = thing.root.as_ref()
                && keys.insert(identity(thing))
            {
                check_attribute(thing, attribute, earlier, builder, step_write_value)?;
                operands.push(value);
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
                    condition.visit_reads(
                        false,
                        &mut |owner, field, _| visit(owner, field),
                        &mut |value, _, _| operands.push(value),
                    );
                }
            }
            for value in operands {
                check_value(value, after_write, &mut |owner, field| {
                    visit(owner, field);
                    Ok(())
                })?;
            }
        }
        for (thing, field) in fields {
            check_attribute(thing, field, earlier, builder, step_write_value)?;
        }
    }
    Ok(())
}

impl Flatten {
    fn read_operand(
        &mut self,
        value: &Value,
        usage: FieldRead,
    ) -> Result<QueryOperand, Diagnostic> {
        let key = value_key(value);
        if let Some(operand) = self.operands.get(&key) {
            return Ok(operand.clone());
        }
        if usage == FieldRead::GroupKey || matches!(value.0.as_ref(), ValueNode::Literal(_)) {
            return self.operand(value);
        }
        self.nested(PlanBuilder::optional, true);
        let previous = std::mem::replace(&mut self.fresh, true);
        let operand = self.operand(value)?;
        self.fresh = previous;
        self.end();
        if self.depth() == 0 {
            self.builder.step_read();
        }
        self.operands.insert(key, operand.clone());
        Ok(operand)
    }

    pub(super) fn sort_operand(&mut self, value: &Value) -> Result<BindingId, Diagnostic> {
        binding_of(
            self.read_operand(value, FieldRead::Scalar)?,
            "a sort key must read a thing",
        )
    }

    pub(super) fn sort(&mut self, terms: &[(Value, OrderDirection)]) -> Result<(), Diagnostic> {
        let mut keys = Vec::with_capacity(terms.len());
        for (value, direction) in terms {
            keys.push(OrderTerm::new(self.sort_operand(value)?, *direction));
        }
        self.builder.step_sort(keys);
        Ok(())
    }

    pub(super) fn read_answer(&mut self, shape: &Shape) -> Result<(), Diagnostic> {
        let reads = Reads::result(shape);
        if reads.values.is_empty()
            && !matches!(shape, Shape::Rows(cols) if cols.iter().any(|c| matches!(c, Column::Collect(_))))
        {
            return Ok(());
        }
        self.builder.rematch();
        self.operands.clear();
        for (value, usage) in reads.values {
            self.read_operand(&value, usage)?;
        }
        Ok(())
    }
}

impl StatementReads {
    pub(super) fn new(
        flatten: &mut Flatten,
        node: &StepNode,
        writing: bool,
    ) -> Result<Self, Diagnostic> {
        flatten.builder.end_step_conditions();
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
        let mut outside = BTreeSet::new();
        let mut created_per_match = BTreeSet::new();
        for (i, read) in &mut reads {
            let stage = node.stages.get(*i);
            let earlier = &node.stages[..*i];
            if let Some(Stage::Unset(thing, fields)) = stage {
                for field in fields {
                    check_attribute(
                        thing,
                        field.attribute(),
                        earlier,
                        &mut flatten.builder,
                        split_statement,
                    )?;
                }
            }
            let mut dependencies = Vec::new();
            for (value, usage) in &read.values {
                check_value(value, writing, &mut |thing, attribute| {
                    dependencies.push(thing.clone());
                    let Some(attribute) = attribute else {
                        return Ok(());
                    };
                    if writing && matches!(thing.root.as_ref(), Root::Created { .. }) {
                        return Err(Diagnostic::new(
                            ErrorCode::QUERY_PLAN_WRITE_BINDING_NOT_FRESH,
                            "pass the value that was written instead of reading a newly created field",
                        ));
                    }
                    check_attribute(
                        thing,
                        attribute,
                        earlier,
                        &mut flatten.builder,
                        step_write_value,
                    )?;
                    if *usage == FieldRead::Required {
                        let owner = flatten.thing(thing)?;
                        flatten.builder.step_write_input(owner, attribute);
                    }
                    flatten.builder.step_field(
                        OwnsFactId::new(thing.type_id().clone(), attribute.clone())
                            .expect("thing owner"),
                        *usage,
                        identity(thing),
                    );
                    Ok(())
                })?;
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
        for (_, read) in reads {
            for thing in read.things {
                if matched(&thing) && flatten.things.contains_key(&identity(&thing)) {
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
    if let Some(index) = node
        .stages
        .iter()
        .position(|s| matches!(s, Stage::Delete(_)))
    {
        let tail = &node.stages[index..];
        let deleted = |thing: &Thing| {
            tail.iter()
                .any(|s| matches!(s, Stage::Delete(t) if t.same(thing)))
        };
        let allowed = match &node.shape {
            Shape::Count(_) => true,
            Shape::Reduce {
                groups, reducers, ..
            } => groups.is_empty() && reducers.iter().all(|r| matches!(r, (Reducer::Count, None))),
            Shape::Written(t) => deleted(t),
            Shape::Rows(cols) => cols
                .iter()
                .all(|col| matches!(col, Column::Model(t) if deleted(t))),
            _ => false,
        };
        if !allowed
            || tail
                .iter()
                .any(|s| matches!(s, Stage::Sort(terms) if !terms.is_empty()))
        {
            return Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_STEP_WRITE_VALUE,
                "read the value in a statement before the delete, in the same transaction",
            ));
        }
    }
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
