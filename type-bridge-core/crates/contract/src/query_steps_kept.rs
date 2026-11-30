//! Columns carried between write stages, with the stages that consume them.
use super::*;

#[derive(Default)]
struct Reads {
    things: Vec<Thing>,
    values: Vec<Value>,
    literals: Vec<(Option<Thing>, OwnsFactId, Value)>,
}

impl Reads {
    fn columns(&mut self, columns: &[Column]) {
        for column in columns {
            match column {
                Column::Model(thing) | Column::Optional(thing) => self.things.push(thing.clone()),
                Column::Value(value) => self.values.push(value.clone()),
                Column::Collect(_) => {}
            }
        }
    }

    fn result(shape: &Shape) -> Self {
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
                reads.values.extend(groups.iter().cloned());
                reads
                    .values
                    .extend(reducers.iter().filter_map(|(_, value)| value.clone()));
            }
        }
        reads
    }

    fn fields(&mut self, owner: Option<&Thing>, fields: &[(OwnsFactId, Value)]) {
        for (field, value) in fields {
            self.values.push(value.clone());
            if matches!(value.0.as_ref(), ValueNode::Literal(_)) {
                self.literals
                    .push((owner.cloned(), field.clone(), value.clone()));
            }
        }
    }

    fn stage(stage: &Stage) -> Self {
        let mut reads = Self::default();
        match stage {
            Stage::Sort(terms) => reads
                .values
                .extend(terms.iter().map(|(value, _)| value.clone())),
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

/// A scalar expression is fixed per owner tuple if every input field is
/// single-valued. Its owners are also columns and checked independently.
#[derive(Clone, Debug)]
pub(crate) enum Multiplicity {
    Single,
    Fields(Vec<OwnsFactId>),
    Many,
}

impl Multiplicity {
    fn value(value: &Value) -> Self {
        fn fields(value: &Value, out: &mut Vec<OwnsFactId>) -> bool {
            match value.0.as_ref() {
                ValueNode::Field { thing, attribute } => {
                    out.push(
                        OwnsFactId::new(thing.type_id().clone(), attribute.clone())
                            .expect("thing owner"),
                    );
                    true
                }
                ValueNode::Arith { lhs, rhs, .. } => fields(lhs, out) && fields(rhs, out),
                ValueNode::Call { args, .. } => args.iter().all(|arg| fields(arg, out)),
                ValueNode::Literal(_) | ValueNode::Iid(_) | ValueNode::Thing(_) => true,
                ValueNode::Function { .. } => false,
            }
        }
        let mut inputs = Vec::new();
        if !fields(value, &mut inputs) {
            Self::Many
        } else if inputs.is_empty() {
            Self::Single
        } else {
            Self::Fields(inputs)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    Matched(BindingId),
    Created(usize),
}

struct ColumnUse {
    stages: BTreeSet<usize>,
    multiplicity: Multiplicity,
}

#[derive(Default)]
pub(super) struct StatementReads {
    columns: BTreeMap<Source, ColumnUse>,
    pub(super) creates_without_matched_reads: BTreeSet<usize>,
}

impl StatementReads {
    fn add(&mut self, source: Source, stage: usize, multiplicity: Multiplicity) {
        let col = self.columns.entry(source).or_insert_with(|| ColumnUse {
            stages: BTreeSet::new(),
            multiplicity: multiplicity.clone(),
        });
        // A refinement used only in another step is not a pin here.
        if matches!(multiplicity, Multiplicity::Many) {
            col.multiplicity = Multiplicity::Many;
        }
        col.stages.insert(stage);
    }

    pub(super) fn new(flatten: &mut Flatten, node: &StepNode) -> Result<Self, Diagnostic> {
        // Result first preserves the binding order of the canonical read.
        let mut reads: Vec<_> = std::iter::once((node.stages.len(), Reads::result(&node.shape)))
            .chain(
                node.stages
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (i, Reads::stage(s))),
            )
            .collect();
        let matched = |thing: &Thing| matches!(thing.root.as_ref(), Root::Matched { .. });
        let anchor = reads
            .iter()
            .flat_map(|(_, r)| &r.things)
            .find(|t| matched(t))
            .cloned();
        let mut uses = Self::default();
        if let Some(ref anchor) = anchor {
            for (stage, read) in &reads {
                for (owner, field, value) in &read.literals {
                    let owner = owner
                        .as_ref()
                        .filter(|owner| matched(owner))
                        .unwrap_or(anchor);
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
                    uses.add(Source::Matched(binding), *stage, Multiplicity::Single);
                }
            }
        }
        // Allocate expression bindings before the remaining things, as in a read.
        for (i, read) in &mut reads {
            for value in &read.values {
                let mut dependencies = Vec::new();
                owners(value, &mut dependencies);
                let available = dependencies.iter().all(matched);
                read.things.extend(dependencies);
                if available && let QueryOperand::Binding { binding } = flatten.operand(value)? {
                    uses.add(Source::Matched(binding), *i, Multiplicity::value(value));
                }
            }
        }
        let mut after_expander = false;
        let mut unit = None;
        for (i, read) in reads {
            if let Some(stage) = node.stages.get(i)
                && stage.writes()
            {
                // An independent write still consumes the presence of its input
                // row. TypeQL has no zero-column select. Carry one constant
                // through the projections when that tuple has no binding.
                if after_expander
                    && read.things.is_empty()
                    && (read.values.is_empty() || anchor.is_none())
                {
                    let binding = *unit.get_or_insert_with(|| flatten.builder.step_unit());
                    uses.add(Source::Matched(binding), i, Multiplicity::Single);
                }
                after_expander = stage.can_add_rows();
            }
            if !read.things.iter().any(matched)
                && matches!(node.stages.get(i), Some(Stage::Create { .. }))
            {
                uses.creates_without_matched_reads.insert(i);
            }
            for thing in read.things {
                if matched(&thing) {
                    let binding = flatten.thing(&thing)?;
                    uses.add(
                        Source::Matched(binding),
                        i,
                        if pinned(&thing) {
                            Multiplicity::Single
                        } else {
                            Multiplicity::Many
                        },
                    );
                } else {
                    uses.add(Source::Created(identity(&thing)), i, Multiplicity::Many);
                }
            }
        }
        Ok(uses)
    }

    /// Build K for this stretch from columns available here and used at
    /// or after its start. A put result enters K only after its own stage.
    pub(super) fn stretch(
        &self,
        start: usize,
        stages: &[Stage],
        things: &BTreeMap<usize, BindingId>,
    ) -> Kept {
        let mut writes = BTreeSet::new();
        for (offset, stage) in stages[start..].iter().enumerate() {
            if stage.writes() {
                writes.insert(start + offset);
            }
            if stage.can_add_rows() {
                break;
            }
        }
        let columns = self
            .columns
            .iter()
            .filter_map(|(source, col)| {
                col.stages.range(start..).next()?;
                let binding = match source {
                    Source::Matched(binding) => *binding,
                    Source::Created(id) => *things.get(id)?,
                };
                Some((
                    binding,
                    KeptColumn {
                        read_by_all: writes.is_subset(&col.stages),
                        multiplicity: col.multiplicity.clone(),
                    },
                ))
            })
            .collect();
        Kept { columns }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct KeptColumn {
    pub(crate) read_by_all: bool,
    pub(crate) multiplicity: Multiplicity,
}

/// Each column carries the proof required when some write does not read it.
#[derive(Clone, Debug)]
pub(crate) struct Kept {
    pub(crate) columns: BTreeMap<BindingId, KeptColumn>,
}
