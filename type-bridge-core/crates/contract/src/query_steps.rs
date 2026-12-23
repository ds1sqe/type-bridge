//! A statement as a list of steps.
//!
//! The SDKs build plans from plain immutable values: a [`Thing`] is a
//! TypeQL variable of one type, a [`Value`] an expression over things, a
//! [`Condition`] a pattern, and a [`Step`] one stage of a pipeline or the
//! result it ends with. [`plan`] joins steps in order and the last step
//! decides the result; [`Step::record`] turns the list into one
//! [`PlanBuilder`] recording, the plans' one constructor.
//!
//! A thing's identity is its root constructor ([`Thing::exact`],
//! [`Thing::subtypes`], [`Thing::get`], or the thing an [`insert`] or [`put`]
//! creates). [`Thing::and`] refines a thing without changing its identity,
//! so a plan that mentions several refinements puts all their conditions on
//! one variable. A thing, and a refinement's conditions, are matched where
//! the plan first mentions them: the first match is the leading match, and
//! after a write, window or `select` a later mention opens a new `match`
//! stage at its position. Sort keys are read before the sort. Answer-only
//! values and collected models share one trailing match. A missing scalar
//! leaves its cell absent.
//!
//! The statement's rows are TypeDB's rows: the lowering adds no `select`
//! or `distinct`, and each write runs once per row. A field a set, insert
//! or put value reads is bound with `has` in the match before the write, as
//! TypeQL does: a row whose thing lacks the field drops out, a value bound
//! before an earlier write keeps the value it read, and a field first read
//! after a write reads the written value. A `select` keeps only the handles
//! it names and a `delete` drops its thing; a thing mentioned after that is
//! matched afresh.
//!
//! A value handle is one TypeQL variable, bound in the innermost block that
//! holds every read of it while it is live, as TypeQL written with one
//! variable must bind it: read only inside one `not`, `or` branch or
//! column `try`, it is bound there; read anywhere else too, it is bound at
//! the top level of the first match that reads it, whatever order the
//! conditions are written in. It is live from its first read until a
//! `select` drops its binding or a `reduce` does not group by it; read
//! again after that, it is read afresh. A
//! `delete` does not end it: a value read before the delete keeps what it
//! read. A dropped thing matched afresh reads the handles of its own
//! conditions afresh, on the new thing. A live handle names no thing. A
//! later step that names a reduce's group thing keeps its conditions; the
//! group is the thing's variable, required there as a later `match` makes
//! it.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;
use std::sync::Arc;

use crate::diagnostic::Diagnostic;
use crate::error_code::ErrorCode;
use crate::id::{AttributeId, FunctionId, RoleId, TypeId, TypeKind};
use crate::limits::QueryLimits;
use crate::migration_assertion::{BindingId, ValueComparator};
use crate::query_plan::{
    ArithOp, AttachItem, Builtin, Creation, DeleteItem, Expr, OrderDirection, OrderTerm,
    PlanBuilder, QueryOperand, Reducer, Set, Site,
};
use crate::schema::OwnsFactId;
use crate::value::CanonicalValue;

use crate::query_plan::FieldRead;

#[derive(Debug)]
enum Root {
    Matched {
        type_id: TypeId,
        subtypes: bool,
        key: Option<(AttributeId, Value)>,
    },
    Created {
        type_id: TypeId,
        subtypes: bool,
    },
}

/// A TypeQL variable of one type, with the conditions it carries.
#[derive(Clone, Debug)]
pub struct Thing {
    root: Arc<Root>,
    conditions: Arc<[Condition]>,
}

impl Thing {
    fn matched(type_id: TypeId, subtypes: bool, key: Option<(AttributeId, Value)>) -> Self {
        Self {
            root: Arc::new(Root::Matched {
                type_id,
                subtypes,
                key,
            }),
            conditions: Arc::from([]),
        }
    }

    /// Things of exactly `type_id`.
    #[must_use]
    pub fn exact(type_id: TypeId) -> Self {
        Self::matched(type_id, false, None)
    }

    /// Things of `type_id` or any of its subtypes.
    #[must_use]
    pub fn subtypes(type_id: TypeId) -> Self {
        Self::matched(type_id, true, None)
    }

    /// Match things of `type_id` or its subtypes whose `key` equals `value`:
    /// every match, one row each, as TypeQL's `has` lookup answers (a key
    /// identifies at most one thing; any other field may match several).
    /// A field of another thing joins the two matches.
    #[must_use]
    pub fn get(type_id: TypeId, key: AttributeId, value: Value) -> Self {
        Self::matched(type_id, true, Some((key, value)))
    }

    /// A keyed or field lookup restricted to exactly `type_id`.
    #[must_use]
    pub fn get_exact(type_id: TypeId, key: AttributeId, value: Value) -> Self {
        Self::matched(type_id, false, Some((key, value)))
    }

    /// The same thing, also satisfying `condition`.
    #[must_use]
    pub fn and(&self, condition: Condition) -> Self {
        let mut conditions = self.conditions.to_vec();
        conditions.push(condition);
        Self {
            root: Arc::clone(&self.root),
            conditions: Arc::from(conditions),
        }
    }

    /// The thing's type.
    #[must_use]
    pub fn type_id(&self) -> &TypeId {
        match self.root.as_ref() {
            Root::Matched { type_id, .. } | Root::Created { type_id, .. } => type_id,
        }
    }

    /// Whether two values name the same variable.
    #[must_use]
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.root, &other.root)
    }

    /// The value of the thing's `attribute`, bound with `has` where the
    /// handle rule (see the module) binds it when a condition, a write value,
    /// a sort key or a group key reads it: a row whose thing lacks it drops
    /// out there. Read only as answer columns or reducer inputs, it is read
    /// in a `try`: the row keeps its place and the value is absent.
    #[must_use]
    pub fn field(&self, attribute: AttributeId) -> Value {
        Value(Arc::new(ValueNode::Field {
            thing: self.clone(),
            attribute,
            optional: false,
        }))
    }

    /// The value of the thing's `attribute`, bound in a TypeQL `try` of its
    /// own where the handle rule (see the module) binds it, and read there
    /// by every step that reads it: a row whose thing lacks it keeps its
    /// place and the value is absent. TypeDB reads an absent value as a sort key
    /// (first ascending), an answer cell, a group key and a reducer input;
    /// it refuses a comparison over it (`REP44`). The library refuses the
    /// other shapes TypeDB refuses before sending them, with codes of its
    /// own: a computed value over it (`query_plan_expression_binding`) and
    /// a read inside `not` (`query_plan_try_not_root`), both `REP44`, and
    /// a write value read from it (`query_plan_write_optional_operand`,
    /// `REP252`).
    #[must_use]
    pub fn optional_field(&self, attribute: AttributeId) -> Value {
        Value(Arc::new(ValueNode::Field {
            thing: self.clone(),
            attribute,
            optional: true,
        }))
    }

    /// The thing's IID.
    #[must_use]
    pub fn iid(&self) -> Value {
        Value(Arc::new(ValueNode::Iid(self.clone())))
    }

    /// This relation links `player` in `role`.
    #[must_use]
    pub fn links(&self, role: RoleId, player: &Thing) -> Condition {
        Condition(Arc::new(ConditionNode::Links {
            relation: self.clone(),
            role,
            player: player.clone(),
        }))
    }

    /// The thing owns a value of `attribute`.
    #[must_use]
    pub fn has(&self, attribute: AttributeId) -> Condition {
        Condition(Arc::new(ConditionNode::Has {
            thing: self.clone(),
            attribute,
            present: true,
        }))
    }

    /// The thing owns no value of `attribute`.
    #[must_use]
    pub fn lacks(&self, attribute: AttributeId) -> Condition {
        Condition(Arc::new(ConditionNode::Has {
            thing: self.clone(),
            attribute,
            present: false,
        }))
    }

    /// The thing is of `type_id` (or a subtype when `subtypes`).
    #[must_use]
    pub fn is(&self, type_id: TypeId, subtypes: bool) -> Condition {
        Condition(Arc::new(ConditionNode::Is {
            thing: self.clone(),
            type_id,
            subtypes,
        }))
    }

    /// The thing as a plan: rows of its model.
    #[must_use]
    pub fn step(&self) -> Step {
        Step::new(vec![], Shape::Rows(vec![Column::Model(self.clone())]))
    }

    /// Write `fields` on every matched thing; the plan answers the models it
    /// wrote.
    #[must_use]
    pub fn set(&self, fields: Vec<(OwnsFactId, Value)>) -> Step {
        self.step().set(self, fields)
    }

    /// Delete every matched thing; the plan answers the deleted models.
    #[must_use]
    pub fn delete(&self) -> Step {
        self.step().delete(self)
    }

    /// Remove `fields` from every matched thing, keeping a thing without
    /// them; the plan answers the models it wrote. The SDKs spell this
    /// `set(field=None)`.
    #[must_use]
    pub fn unset(&self, fields: Vec<OwnsFactId>) -> Step {
        self.step().unset(self, fields)
    }
}

#[derive(Debug)]
enum ValueNode {
    Field {
        thing: Thing,
        attribute: AttributeId,
        /// Bound in a `try`.
        optional: bool,
    },
    Literal(CanonicalValue),
    Iid(Thing),
    /// A thing itself, as a schema function's argument.
    Thing(Thing),
    Arith {
        op: ArithOp,
        lhs: Value,
        rhs: Value,
    },
    Call {
        func: Builtin,
        args: Vec<Value>,
    },
    Function {
        function: FunctionId,
        args: Vec<Value>,
    },
    /// An output of a reduce: the variable its reducer assigns, read only
    /// by the steps after the reduce.
    Output,
    /// A value read as present: `let $v = <value>;` at the top level of a
    /// match, which keeps only the rows where it is.
    Required(Value),
}

/// An expression over things: a field, a literal, arithmetic, a builtin or
/// a schema function. Every literal travels as a parameter.
#[derive(Clone, Debug)]
pub struct Value(Arc<ValueNode>);

impl Value {
    /// A constant.
    #[must_use]
    pub fn literal(value: CanonicalValue) -> Self {
        Self(Arc::new(ValueNode::Literal(value)))
    }

    /// `lhs op rhs`.
    #[must_use]
    pub fn arith(op: ArithOp, lhs: Value, rhs: Value) -> Self {
        Self(Arc::new(ValueNode::Arith { op, lhs, rhs }))
    }

    /// A builtin over `args`.
    #[must_use]
    pub fn call(func: Builtin, args: Vec<Value>) -> Self {
        Self(Arc::new(ValueNode::Call { func, args }))
    }

    /// `thing` itself: a reduce's group ([`Step::reduce`]), or the
    /// argument of a schema function that takes a thing
    /// ([`Value::function`]); anywhere else it is refused
    /// (`query_plan_step_thing_value`).
    #[must_use]
    pub fn thing(thing: &Thing) -> Self {
        Self(Arc::new(ValueNode::Thing(thing.clone())))
    }

    /// A scalar schema-function result. As a selected cell it is nullable even for present arguments.
    #[must_use]
    pub fn function(function: FunctionId, args: Vec<Value>) -> Self {
        Self(Arc::new(ValueNode::Function { function, args }))
    }

    /// This value where it is present: `let $v = $value;` at the top level
    /// of a later match, which TypeDB runs only on the rows where `$value`
    /// is set. A reduce's `min`, `max`, `mean`, `median` or `std` output is
    /// absent for a group with no input; read through `required()`, it is
    /// present, so a plain write takes it. Arithmetic over such an output
    /// already drops the rows where it is absent, as TypeDB does, so there
    /// `required()` adds nothing. Read in the match that binds the value in
    /// a `try`, TypeDB refuses it (`REP44`), and so does the plan
    /// (`query_plan_expression_binding`).
    #[must_use]
    pub fn required(&self) -> Self {
        Self(Arc::new(ValueNode::Required(self.clone())))
    }

    /// `self comparator other`.
    #[must_use]
    pub fn compare(&self, comparator: ValueComparator, other: &Value) -> Condition {
        Condition(Arc::new(ConditionNode::Compare {
            left: self.clone(),
            comparator,
            right: other.clone(),
        }))
    }
}

#[derive(Debug)]
enum ConditionNode {
    Compare {
        left: Value,
        comparator: ValueComparator,
        right: Value,
    },
    Links {
        relation: Thing,
        role: RoleId,
        player: Thing,
    },
    Has {
        thing: Thing,
        attribute: AttributeId,
        present: bool,
    },
    Is {
        thing: Thing,
        type_id: TypeId,
        subtypes: bool,
    },
    Reachable {
        source: Thing,
        target: Thing,
        relation: TypeId,
        from: RoleId,
        to: RoleId,
        depth: RangeInclusive<u8>,
    },
    All(Vec<Condition>),
    Any(Vec<Condition>),
    Not(Condition),
}

/// A pattern a plan's rows satisfy.
#[derive(Clone, Debug)]
pub struct Condition(Arc<ConditionNode>);

impl Condition {
    /// Every condition holds.
    #[must_use]
    pub fn all(conditions: Vec<Condition>) -> Self {
        Self(Arc::new(ConditionNode::All(conditions)))
    }

    /// At least one condition holds. Arms retain their order because it
    /// can affect row multiplicity. An `any` of one condition is that
    /// condition, as TypeQL's one-branch `{ P; }` is `P;`.
    #[must_use]
    pub fn any(mut conditions: Vec<Condition>) -> Self {
        match conditions.pop() {
            Some(only) if conditions.is_empty() => only,
            last => {
                conditions.extend(last);
                Self(Arc::new(ConditionNode::Any(conditions)))
            }
        }
    }

    /// The condition does not hold.
    #[must_use]
    pub fn not(&self) -> Self {
        Self(Arc::new(ConditionNode::Not(self.clone())))
    }

    /// `target` is reachable from `source` in `depth` hops of `relation`,
    /// each from its `from` player to its `to` player.
    #[must_use]
    pub fn reachable(
        source: &Thing,
        target: &Thing,
        relation: TypeId,
        from: RoleId,
        to: RoleId,
        depth: RangeInclusive<u8>,
    ) -> Self {
        Self(Arc::new(ConditionNode::Reachable {
            source: source.clone(),
            target: target.clone(),
            relation,
            from,
            to,
            depth,
        }))
    }
}

/// One column of a selected row.
#[derive(Clone, Debug)]
pub enum Column {
    /// The model of a thing.
    Model(Thing),
    /// The model of a thing that may be absent (TypeQL `try`).
    Optional(Thing),
    /// A value.
    Value(Value),
    /// The distinct models of a thing that match with each row, in IID
    /// order; empty when none does. It neither filters nor multiplies
    /// rows: a window, `first`, `one`, `count` and a [`select`] before
    /// another step see the rows of the other columns, and only the answer
    /// reads it. The thing, and what only its conditions reach, is read by
    /// this column alone.
    Collect(Thing),
}

#[derive(Clone, Debug)]
enum Stage {
    /// The things an earlier step's result reads, mentioned where a later
    /// step follows it: matched here unless already in scope.
    Match(Vec<Thing>),
    /// TypeQL's `select`: every row, with only these columns' handles.
    Select(Vec<Column>),
    /// TypeQL's `distinct`.
    Distinct,
    Sort(Vec<(Value, OrderDirection)>),
    /// The IID of every thing in scope, and every value a row can hold
    /// several of, appended to the sort right before it.
    TieBreak,
    Offset(u64),
    Limit(u64),
    Set(Thing, Vec<(OwnsFactId, Value)>),
    Unset(Thing, Vec<OwnsFactId>),
    Delete(Thing),
    Create {
        thing: Thing,
        mode: Creation,
        fields: Vec<(OwnsFactId, Value)>,
        players: Vec<(RoleId, Thing)>,
    },
    Link {
        relation: Thing,
        role: RoleId,
        player: Thing,
        unlink: bool,
    },
    /// TypeQL's `reduce` before another step: one row per group, keeping
    /// only the groups and the outputs.
    Reduce(Reduce),
    /// A write whose items are optional ([`optional`]).
    Optional(Box<Stage>),
    /// A standalone insert or put over rows.
    CreateRows {
        thing: Thing,
        mode: Creation,
        rows: Vec<Row>,
    },
}

#[derive(Clone, Debug)]
enum Shape {
    Rows(Vec<Column>),
    Written(Thing),
    Created(Thing),
    /// The rows counted, and the count's output when a step follows.
    Count(Vec<Column>, Value),
    Exists(Vec<Column>),
    Reduce {
        /// What the reduced step returned: each of its rows is counted.
        columns: Vec<Column>,
        reduce: Reduce,
    },
}

/// A reduce's groups, its reducers and the handles of their outputs.
#[derive(Clone, Debug)]
struct Reduce {
    groups: Vec<Value>,
    reducers: Vec<(Reducer, Option<Value>)>,
    outputs: Vec<Value>,
}

fn output() -> Value {
    Value(Arc::new(ValueNode::Output))
}

impl Reduce {
    fn new(groups: Vec<Value>, reducers: Vec<(Reducer, Option<Value>)>) -> Self {
        let outputs = reducers.iter().map(|_| output()).collect();
        Self {
            groups,
            reducers,
            outputs,
        }
    }

    /// The rows after the reduce: its groups, a thing as its model, then
    /// its outputs.
    fn columns(&self) -> Vec<Column> {
        self.groups
            .iter()
            .map(|group| match group.0.as_ref() {
                ValueNode::Thing(thing) => Column::Model(thing.clone()),
                _ => Column::Value(group.clone()),
            })
            .chain(self.outputs.iter().cloned().map(Column::Value))
            .collect()
    }

    fn inputs(&self) -> impl Iterator<Item = &Value> {
        self.reducers.iter().filter_map(|(_, value)| value.as_ref())
    }

    /// Its group things, and the group values and inputs that read things.
    fn reads(&self, reads: &mut Reads) {
        for group in &self.groups {
            match group.0.as_ref() {
                ValueNode::Thing(thing) => reads.things.push(thing.clone()),
                _ => reads.values.push((group.clone(), FieldRead::GroupKey)),
            }
        }
        reads.values.extend(
            self.inputs()
                .cloned()
                .map(|value| (value, FieldRead::ReducerInput)),
        );
    }
}

/// How a result's rows are narrowed: all of them, at most one, or exactly
/// one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Narrow {
    All,
    First,
    One,
}

#[derive(Clone, Debug)]
struct StepNode {
    stages: Vec<Stage>,
    shape: Shape,
    narrow: Narrow,
    crosses: Vec<(Thing, Thing)>,
    /// A `first` or `one` that another step follows: refused, since the
    /// narrowing would be lost.
    narrowed_early: bool,
    /// The step is an `exists`, and one that another step follows:
    /// refused, since only the last step decides the result. A count or
    /// reduce another step follows is a reduce stage.
    is_result: bool,
    result_early: bool,
    /// The `select` stage that is the answer: only sorts and windows follow
    /// it, so the answer's columns stand for it, also when a count, exists
    /// or reduce ends the statement.
    answer_select: Option<usize>,
}

impl Shape {
    fn columns(&self) -> &[Column] {
        match self {
            Self::Rows(cols)
            | Self::Count(cols, _)
            | Self::Exists(cols)
            | Self::Reduce { columns: cols, .. } => cols,
            _ => &[],
        }
    }

    fn optional_models(&self) -> impl Iterator<Item = &Thing> {
        self.columns().iter().filter_map(|c| match c {
            Column::Optional(t) => Some(t),
            _ => None,
        })
    }
}

/// A result keeps its models' things when another step follows. A write's
/// thing is its stage's, and a `select` stage matches its own columns.
fn shape_things(shape: &Shape) -> Vec<Thing> {
    shape
        .columns()
        .iter()
        .filter_map(|column| match column {
            Column::Model(thing) => Some(thing.clone()),
            _ => None,
        })
        .collect()
}

/// The things a step's result names for the step after it. A reduce
/// stage's group things, with only `distinct` and windows after it, are
/// kept by the reduce and not named again, so an optional column's thing
/// stays optional, as TypeQL keeps an absent group.
fn result_things(stages: &[Stage], shape: &Shape) -> Vec<Thing> {
    let groups: Vec<&Thing> = match stages.iter().rev().find(|stage| {
        !matches!(
            stage,
            Stage::Distinct | Stage::Sort(_) | Stage::TieBreak | Stage::Offset(_) | Stage::Limit(_)
        )
    }) {
        Some(Stage::Reduce(reduce)) => reduce
            .groups
            .iter()
            .filter_map(|group| match group.0.as_ref() {
                ValueNode::Thing(thing) => Some(thing),
                _ => None,
            })
            .collect(),
        _ => vec![],
    };
    shape_things(shape)
        .into_iter()
        .filter(|thing| !groups.iter().any(|group| group.same(thing)))
        .collect()
}

/// The stage that mentions `things`, if any.
/// Whether `left` and `right` are the same columns, as one `select` wrote
/// them: the answer of `select(..).distinct()` is that select's.
fn same_columns(left: &[Column], right: &[Column]) -> bool {
    !left.is_empty()
        && left.len() == right.len()
        && left.iter().zip(right).all(|pair| match pair {
            (Column::Model(a), Column::Model(b))
            | (Column::Optional(a), Column::Optional(b))
            | (Column::Collect(a), Column::Collect(b)) => {
                a.same(b) && Arc::ptr_eq(&a.conditions, &b.conditions)
            }
            (Column::Value(a), Column::Value(b)) => Arc::ptr_eq(&a.0, &b.0),
            _ => false,
        })
}

/// Whether the sort key `key` reads the cell of the value column `column`:
/// the same handle, or a handle of the same field of the same thing.
fn same_cell(column: &Value, key: &Value) -> bool {
    Arc::ptr_eq(&column.0, &key.0)
        || matches!(
            (column.0.as_ref(), key.0.as_ref()),
            (
                ValueNode::Field { thing: a, attribute: x, .. },
                ValueNode::Field { thing: b, attribute: y, .. },
            ) if a.same(b) && x == y
        )
}

/// The value column of `columns` whose cell the sort key `key` reads.
fn cell_of<'a>(columns: &'a [Column], key: &Value) -> Option<&'a Value> {
    columns.iter().find_map(|column| match column {
        Column::Value(value) if same_cell(value, key) => Some(value),
        _ => None,
    })
}

/// The `select` stage that is the statement's answer: the one the node
/// names, or one with the answer's columns followed only by `distinct`,
/// windows and the mentions they add.
fn answering_select(node: &StepNode) -> Option<usize> {
    node.answer_select.or_else(|| {
        node.stages
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, stage)| {
                let Stage::Select(columns) = stage else {
                    return None;
                };
                (same_columns(node.shape.columns(), columns)
                    && node.stages[index + 1..].iter().all(|stage| {
                        matches!(
                            stage,
                            Stage::Match(_)
                                | Stage::Distinct
                                | Stage::Sort(_)
                                | Stage::TieBreak
                                | Stage::Offset(_)
                                | Stage::Limit(_)
                        )
                    }))
                .then_some(index)
            })
    })
}

fn mention(things: Vec<Thing>) -> Option<Stage> {
    (!things.is_empty()).then_some(Stage::Match(things))
}

/// One stage of a statement, or the result it ends with. A single step is
/// already a plan.
#[derive(Clone, Debug)]
pub struct Step(Arc<StepNode>);

impl Step {
    fn new(stages: Vec<Stage>, shape: Shape) -> Self {
        Self(Arc::new(StepNode {
            stages,
            shape,
            narrow: Narrow::All,
            crosses: vec![],
            narrowed_early: false,
            is_result: false,
            result_early: false,
            answer_select: None,
        }))
    }

    /// A step that replaces this one's result.
    fn replaced(&self, stage: Option<Stage>, shape: Shape, is_result: bool) -> Self {
        let mut step = self.then(stage, shape);
        let node = Arc::get_mut(&mut step.0).expect("a fresh step");
        node.result_early |= self.0.is_result;
        node.is_result = is_result;
        step
    }

    fn then(&self, stage: Option<Stage>, shape: Shape) -> Self {
        self.narrowed(stage, shape, Narrow::All)
    }

    /// This step before another: a count or reduce is TypeQL's `reduce`
    /// stage, after which the rows are its groups and outputs.
    fn staged(&self) -> Self {
        let reduce = match &self.0.shape {
            Shape::Reduce { reduce, .. } => reduce.clone(),
            Shape::Count(_, output) => Reduce {
                groups: vec![],
                reducers: vec![(Reducer::Count, None)],
                outputs: vec![output.clone()],
            },
            _ => return self.clone(),
        };
        let mut stages = self.0.stages.clone();
        stages.extend(mention(result_things(&self.0.stages, &self.0.shape)));
        let shape = Shape::Rows(reduce.columns());
        stages.push(Stage::Reduce(reduce));
        Self(Arc::new(StepNode {
            stages,
            shape,
            narrow: Narrow::All,
            crosses: self.0.crosses.clone(),
            narrowed_early: self.0.narrowed_early || self.0.narrow != Narrow::All,
            is_result: false,
            result_early: self.0.result_early,
            answer_select: None,
        }))
    }

    fn narrowed(&self, stage: Option<Stage>, shape: Shape, narrow: Narrow) -> Self {
        let answer_select = self.0.answer_select.filter(|_| {
            stage.as_ref().is_none_or(|stage| {
                matches!(
                    stage,
                    Stage::Sort(_) | Stage::TieBreak | Stage::Offset(_) | Stage::Limit(_)
                )
            })
        });
        let mut stages = self.0.stages.clone();
        if stage.is_some() {
            stages.extend(mention(result_things(&self.0.stages, &self.0.shape)));
        }
        stages.extend(stage);
        Self(Arc::new(StepNode {
            stages,
            shape,
            narrow,
            crosses: self.0.crosses.clone(),
            narrowed_early: self.0.narrowed_early || self.0.narrow != Narrow::All,
            is_result: self.0.is_result,
            result_early: self.0.result_early,
            answer_select,
        }))
    }

    /// Remove equal rows (TypeQL `distinct`): rows are equal when every
    /// handle in scope is, or, after a [`select`], every selected handle.
    /// It can follow any step, a write too.
    #[must_use]
    pub fn distinct(&self) -> Self {
        let base = self.staged();
        base.then(Some(Stage::Distinct), base.0.shape.clone())
    }

    /// Order by `terms`; rows equal on every term keep TypeDB's order
    /// ([`Step::tie_break`] orders them). A key
    /// binds its field with `has` where the sort is written, so a row whose
    /// thing lacks it is not a row after the sort; a value already bound is
    /// that binding. A key on an optional column's thing is read in its
    /// `try`, or after a `select` stage in a `try` of its own, and keeps the
    /// row; an absent key sorts first ascending. A key written with
    /// [`Thing::optional_field`] keeps the row the same way.
    #[must_use]
    pub fn sort(&self, terms: Vec<(Value, OrderDirection)>) -> Self {
        let base = self.staged();
        base.then(Some(Stage::Sort(terms)), base.0.shape.clone())
    }

    /// Order rows the sort right before this step leaves tied: the IID of
    /// every thing in scope, then every value a thing in scope can own
    /// several of, become its last ascending terms. An optional thing's IID
    /// is read in a `try` and, absent, sorts first. Written anywhere but
    /// right after [`Step::sort`] it is refused when recorded
    /// (`query_plan_step_tie_break_without_sort`).
    #[must_use]
    pub fn tie_break(&self) -> Self {
        let mut stages = self.0.stages.clone();
        stages.push(Stage::TieBreak);
        Self(Arc::new(StepNode {
            stages,
            ..self.0.as_ref().clone()
        }))
    }

    /// Skip `rows` rows.
    #[must_use]
    pub fn offset(&self, rows: u64) -> Self {
        let base = self.staged();
        base.then(Some(Stage::Offset(rows)), base.0.shape.clone())
    }

    /// Keep at most `rows` rows.
    #[must_use]
    pub fn limit(&self, rows: u64) -> Self {
        let base = self.staged();
        base.then(Some(Stage::Limit(rows)), base.0.shape.clone())
    }

    /// Write `fields` on `thing` once per row; the plan answers the models
    /// it wrote. An optional column's thing is written as it is bound, by
    /// this and every other write ([`Step::unset`], [`Step::delete`],
    /// [`Step::link`], an [`insert`]'s players): only under [`optional`],
    /// as TypeDB refuses `update $o has ..;` of an optional `$o` (`REP252`).
    #[must_use]
    pub fn set(&self, thing: &Thing, fields: Vec<(OwnsFactId, Value)>) -> Self {
        self.staged().replaced(
            Some(Stage::Set(thing.clone(), fields)),
            Shape::Written(thing.clone()),
            false,
        )
    }

    /// Remove `fields` from `thing` once per row; the plan answers the
    /// models it wrote.
    #[must_use]
    pub fn unset(&self, thing: &Thing, fields: Vec<OwnsFactId>) -> Self {
        self.staged().replaced(
            Some(Stage::Unset(thing.clone(), fields)),
            Shape::Written(thing.clone()),
            false,
        )
    }

    /// Delete `thing` once per row. As the last step it answers, with a
    /// read-only prefix, the deleted snapshots; its count counts the rows it
    /// ran on. A later step that names `thing` again matches it afresh, as
    /// TypeQL does, for rows, a count or a reduce alike. An optional
    /// column's thing is deleted as it is bound, as every write writes it:
    /// see [`Step::set`].
    #[must_use]
    pub fn delete(&self, thing: &Thing) -> Self {
        self.staged().replaced(
            Some(Stage::Delete(thing.clone())),
            Shape::Written(thing.clone()),
            false,
        )
    }

    /// Link (or unlink) `player` in `relation`'s `role` once per row.
    #[must_use]
    pub fn link(&self, relation: &Thing, role: RoleId, player: &Thing, unlink: bool) -> Self {
        self.staged().replaced(
            Some(Stage::Link {
                relation: relation.clone(),
                role,
                player: player.clone(),
                unlink,
            }),
            Shape::Written(relation.clone()),
            false,
        )
    }

    /// At most one row: of a read, or of the models a write wrote. Only
    /// the last step of a plan narrows; `limit` narrows before another.
    #[must_use]
    pub fn first(&self) -> Self {
        self.narrowed(None, self.0.shape.clone(), Narrow::First)
    }

    /// Exactly one row; anything else is refused. Only the last step of a
    /// plan narrows.
    #[must_use]
    pub fn one(&self) -> Self {
        self.narrowed(None, self.0.shape.clone(), Narrow::One)
    }

    /// The number of rows the statement ends with, after its window. As the
    /// last step it answers that number (`reduce $n = count;`); before
    /// another step it is TypeQL's `reduce` stage, and its output, read
    /// through [`Step::outputs`], is the count.
    #[must_use]
    pub fn count(&self) -> Self {
        let base = self.staged();
        base.replaced(None, Shape::Count(base.columns(), output()), false)
    }

    /// Whether the statement ends with any row: a read's match, or the
    /// rows a write ran on (its count above zero). Only the last step of a
    /// plan answers it (`query_plan_step_result_early`).
    #[must_use]
    pub fn exists(&self) -> Self {
        let base = self.staged();
        base.replaced(None, Shape::Exists(base.columns()), true)
    }

    /// Reduce the rows: one row without `groups`, one per group with them.
    /// Reducers reading the same field of one thing for the first time
    /// share one `has`, so each value contributes once per incoming row.
    /// A group is a value, or a thing as [`Value::thing`]. As the last
    /// step it answers the groups and the reducers' outputs. Before another
    /// step it is TypeQL's `reduce` stage: the rows after it are its groups
    /// and outputs, each output a handle ([`Step::outputs`]) a later step
    /// reads as any value. Every other handle ends there, as TypeQL drops
    /// its variable: read again, a handle is read afresh, and a thing that
    /// is not a group is matched afresh where a later step names it.
    #[must_use]
    pub fn reduce(&self, groups: Vec<Value>, reducers: Vec<(Reducer, Option<Value>)>) -> Self {
        let base = self.staged();
        base.replaced(
            None,
            Shape::Reduce {
                columns: base.columns(),
                reduce: Reduce::new(groups, reducers),
            },
            false,
        )
    }

    /// The outputs of a [`Step::count`] or [`Step::reduce`], one per
    /// reducer: the variables a later step reads. Read outside the steps
    /// after the reduce, an output is refused
    /// (`query_plan_reduce_dropped_binding`). Any other step has none.
    #[must_use]
    pub fn outputs(&self) -> Vec<Value> {
        match &self.0.shape {
            Shape::Count(_, output) => vec![output.clone()],
            Shape::Reduce { reduce, .. } => reduce.outputs.clone(),
            _ => vec![],
        }
    }

    fn columns(&self) -> Vec<Column> {
        match &self.0.shape {
            Shape::Rows(columns) | Shape::Count(columns, _) | Shape::Exists(columns) => {
                columns.clone()
            }
            // A write's count or reduce is over the rows it ran on: the
            // shape names no thing to match again. A reduce input that
            // reads the deleted thing still names it, so it is matched
            // afresh.
            Shape::Written(_) | Shape::Created(_) | Shape::Reduce { .. } => vec![],
        }
    }
}

/// Insert a thing of `type_id` once per row that reaches the step (once
/// when no step before it matches); returns the step and the thing it
/// creates. A plan ending here answers one model per row.
#[must_use]
pub fn insert(
    type_id: TypeId,
    fields: Vec<(OwnsFactId, Value)>,
    players: Vec<(RoleId, Thing)>,
) -> (Step, Thing) {
    create(type_id, Creation::Insert, fields, players)
}

/// Match an equal thing of `type_id` or a subtype, or insert a `type_id` (TypeQL `put ... isa`).
#[must_use]
pub fn put(
    type_id: TypeId,
    fields: Vec<(OwnsFactId, Value)>,
    players: Vec<(RoleId, Thing)>,
) -> (Step, Thing) {
    create(type_id, Creation::Put, fields, players)
}

/// As [`put`], restricted to exactly `type_id` (TypeQL `put ... isa!`).
#[must_use]
pub fn put_exact(
    type_id: TypeId,
    fields: Vec<(OwnsFactId, Value)>,
    players: Vec<(RoleId, Thing)>,
) -> (Step, Thing) {
    create(type_id, Creation::PutExact, fields, players)
}

/// One row of [`insert_many`] or [`put_many`]: literal fields, and the
/// players the single [`insert`] takes.
#[derive(Clone, Debug, Default)]
pub struct Row {
    /// The row's fields, each a literal.
    pub fields: Vec<(OwnsFactId, Value)>,
    /// The row's players, as [`insert`] takes them.
    pub players: Vec<(RoleId, Thing)>,
}

impl From<Vec<(OwnsFactId, Value)>> for Row {
    fn from(fields: Vec<(OwnsFactId, Value)>) -> Self {
        Self {
            fields,
            players: vec![],
        }
    }
}

/// Insert one thing of `type_id` per row, answering their models. A
/// statement of its own: joined with another step it is refused
/// (`query_plan_step_rows_alone`), as is a field that is not a literal
/// (`query_plan_step_rows_literal`). Rows of an entity without players
/// share a statement per run of one field shape, at most 4096 rows a
/// statement, and answer their models in row order. Rows of a relation, or
/// with players, are each recorded as the single [`insert`] and consecutive
/// rows whose statements differ only in their given rows share one; a row
/// whose player matches nothing writes nothing. The statements run in row
/// order. What TypeDB does with equal given rows is TypeDB's (the
/// query-plan reference, "How often a write runs").
/// They answer the things each statement created, in statement order and
/// TypeDB's order. Its [`Step::count`] is the rows written, `reduce $n =
/// count;` after each statement, summed; its [`Step::exists`] whether that
/// sum is above zero.
#[must_use]
pub fn insert_many(type_id: TypeId, rows: Vec<Row>) -> Step {
    create_rows(type_id, Creation::Insert, rows)
}

/// Put each row of literal fields and answer the models TypeDB answers:
/// each row's put runs on its own, so equal rows that match nothing insert
/// one thing each (or fail a key, `CNT9`). The models are read by a
/// `match` after the put, which keeps one of equal rows. Grouped, split
/// and counted as [`insert_many`].
#[must_use]
pub fn put_many(type_id: TypeId, rows: Vec<Row>) -> Step {
    create_rows(type_id, Creation::Put, rows)
}

/// As [`put_many`], matching exactly `type_id` for every row.
#[must_use]
pub fn put_exact_many(type_id: TypeId, rows: Vec<Row>) -> Step {
    create_rows(type_id, Creation::PutExact, rows)
}

fn create_rows(type_id: TypeId, mode: Creation, rows: Vec<Row>) -> Step {
    let thing = Thing {
        root: Arc::new(Root::Created {
            type_id,
            subtypes: mode == Creation::Put,
        }),
        conditions: Arc::from([]),
    };
    Step::new(
        vec![Stage::CreateRows {
            thing: thing.clone(),
            mode,
            rows,
        }],
        Shape::Created(thing),
    )
}

fn create(
    type_id: TypeId,
    mode: Creation,
    fields: Vec<(OwnsFactId, Value)>,
    players: Vec<(RoleId, Thing)>,
) -> (Step, Thing) {
    let thing = Thing {
        root: Arc::new(Root::Created {
            type_id,
            subtypes: mode == Creation::Put,
        }),
        conditions: Arc::from([]),
    };
    let step = Step::new(
        vec![Stage::Create {
            thing: thing.clone(),
            mode,
            fields,
            players,
        }],
        Shape::Created(thing.clone()),
    );
    (step, thing)
}

/// Select one or more columns (TypeQL `select`): every row, with only
/// these columns. As the last step, with nothing but a window after it, the
/// columns are the answer, a tuple per row; a count, exists or reduce of it
/// is over those rows. Before another step (or
/// [`Step::distinct`]) the later steps see only the selected handles, and
/// [`Step::distinct`] then removes rows equal on them.
#[must_use]
pub fn select(columns: Vec<Column>) -> Step {
    let mut step = Step::new(vec![Stage::Select(columns.clone())], Shape::Rows(columns));
    Arc::get_mut(&mut step.0)
        .expect("a fresh step")
        .answer_select = Some(0);
    step
}

/// Select `left` and `right` although nothing connects them: every pair of
/// their matches is a row.
#[must_use]
pub fn cross(left: &Thing, right: &Thing) -> Step {
    Step(Arc::new(StepNode {
        stages: vec![],
        shape: Shape::Rows(vec![
            Column::Model(left.clone()),
            Column::Model(right.clone()),
        ]),
        narrow: Narrow::All,
        crosses: vec![(left.clone(), right.clone())],
        narrowed_early: false,
        is_result: false,
        result_early: false,
        answer_select: None,
    }))
}

/// Join `steps` into one statement: their stages run in order, and the
/// last step is the result.
#[must_use]
pub fn plan(steps: &[Step]) -> Step {
    let mut stages = Vec::new();
    let mut crosses = Vec::new();
    let mut narrowed_early = false;
    let mut result_early = false;
    let mut answer_select = None;
    for (index, step) in steps.iter().enumerate() {
        let step = &if index + 1 < steps.len() {
            step.staged()
        } else {
            step.clone()
        };
        let start = stages.len();
        answer_select = step.0.answer_select.map(|i| start + i);
        stages.extend(step.0.stages.iter().cloned());
        crosses.extend(step.0.crosses.iter().cloned());
        narrowed_early |= step.0.narrowed_early;
        result_early |= step.0.result_early;
        if index + 1 < steps.len() {
            stages.extend(mention(result_things(&step.0.stages, &step.0.shape)));
            narrowed_early |= step.0.narrow != Narrow::All;
            result_early |= step.0.is_result;
        } else if index > 0 && step.0.stages.is_empty() {
            // A last step with no stage of its own names its things here,
            // as a later TypeQL `match` does: with their conditions, and a
            // reduce's group thing, kept as its variable, required.
            stages.extend(mention(shape_things(&step.0.shape)));
        }
    }
    let (shape, narrow) = steps
        .last()
        .map_or((Shape::Rows(vec![]), Narrow::All), |step| {
            (step.0.shape.clone(), step.0.narrow)
        });
    Step(Arc::new(StepNode {
        stages,
        shape,
        narrow,
        crosses,
        narrowed_early,
        is_result: steps.last().is_some_and(|step| step.0.is_result),
        result_early,
        answer_select,
    }))
}

/// Run each write item only in rows where its optional inputs are present.
/// Other rows continue through the pipeline. TypeDB 3.16 spells the guard
/// `if { isset $o; } then { .. };`. Without it, writing an optional value
/// such as a `min` result fails at build time (`query_plan_write_optional_operand`),
/// just as TypeDB refuses the unguarded write (`REP252`).
///
/// Each set, unset, link or unlink has its own guard. An insert attaches
/// optional fields and players after creating the thing. A put has no
/// optional items and cannot use an optional player. Put filters on an
/// optional thing in its column and select any field needed for the write.
#[must_use]
pub fn optional(write: &Step) -> Step {
    let mut node = write.0.as_ref().clone();
    for stage in &mut node.stages {
        if matches!(
            stage,
            Stage::Set(..)
                | Stage::Unset(..)
                | Stage::Delete(..)
                | Stage::Link { .. }
                | Stage::Create {
                    mode: Creation::Insert,
                    ..
                }
        ) {
            *stage = Stage::Optional(Box::new(stage.clone()));
        }
    }
    Step(Arc::new(node))
}

/// What a recorded statement answers, for the SDKs to decode and type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepResult {
    /// Any number of rows.
    Rows(Vec<ResultColumn>),
    /// At most one row.
    Optional(Vec<ResultColumn>),
    /// Exactly one row.
    One(Vec<ResultColumn>),
    /// A number.
    Count,
    /// Whether any row matched.
    Exists,
    /// Reduced values: one row without groups, one per group with them.
    Values {
        /// How many leading columns are group keys.
        groups: usize,
        /// The reducers, in order.
        reducers: Vec<Reducer>,
    },
}

/// One column of a result row, in output order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResultColumn {
    /// A model of this declared type.
    Model {
        /// Declared type.
        type_id: TypeId,
        /// Absent in rows where its optional pattern does not match.
        optional: bool,
    },
    /// A value.
    Value {
        /// Whether this cell can be absent, including a missing field, pin or function result.
        optional: bool,
    },
    /// The models of this declared type that match with the row, in IID
    /// order.
    Collect {
        /// Declared type.
        type_id: TypeId,
    },
}

/// How the recorded plan returns its models.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Models {
    /// No models.
    None,
    /// The listed output columns are models, fetched after the rows.
    Columns,
    /// One written thing, fetched in place (a snapshot before a delete).
    Written {
        /// The written binding.
        thing: BindingId,
        /// Its declared type.
        type_id: TypeId,
    },
    /// Models fetched from a standalone bulk write. Build the bound rows
    /// with `PlanBuilder::build_step_row_models`.
    Rows {
        /// The created binding.
        thing: BindingId,
        /// Its declared type.
        type_id: TypeId,
    },
}

/// A statement recorded into its one builder.
#[derive(Clone, Debug)]
pub struct Recorded {
    /// The recording; build it with the schema authority.
    pub builder: PlanBuilder,
    /// The recorded shape. Value-column optionality is resolved when the plan is built.
    pub result: StepResult,
    /// How its models come back.
    pub models: Models,
    /// The read had no limit of its own and got the default window: an
    /// answer of more than [`DEFAULT_ROWS`] rows is refused.
    pub default_window: bool,
    /// The leading match holds a condition no row satisfies, such as an
    /// empty set of IIDs: the statement answers no rows without being sent.
    pub matches_nothing: bool,
}

impl Recorded {
    /// Whether the plan's last `limit` is the library's own, `one()`'s
    /// `limit 2` or the default row cap, not the caller's: lints skip it.
    #[must_use]
    pub fn utility_window(&self) -> bool {
        self.default_window || matches!(self.result, StepResult::One(_))
    }

    /// Whether the caller wrote a window: an `offset`, or a `limit` or
    /// `first` the library did not write. Only such a window can lint.
    #[must_use]
    pub fn caller_window(&self) -> bool {
        self.builder.windows() > usize::from(self.utility_window())
    }
}

/// The rows a read returns without a limit of its own: the default window,
/// one more row so that a truncated answer is refused.
pub const DEFAULT_ROWS: u64 = 100_000;

/// A pattern block a value can be read in: a `not`, one branch of an
/// `or`, or a `try` that matches a thing (an optional or collected
/// column's). The `try` the library writes around one value it binds is
/// not a block: nothing else is read in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block {
    Not(usize),
    Branch(usize, usize),
    Try(usize),
}

impl Block {
    /// The pattern that opens the block: one `or` opens all its branches.
    fn opener(self) -> (u8, usize) {
        match self {
            Self::Not(id) => (0, id),
            Self::Branch(id, _) => (1, id),
            Self::Try(id) => (2, id),
        }
    }
}

/// Where a value is read or bound: the match it belongs to, counted by
/// the stages before it, and the blocks around it there.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    stage: usize,
    blocks: Vec<Block>,
}

impl Place {
    /// Whether a variable bound here is in scope at `read`, as TypeQL
    /// scopes it: a `not` or an `or` branch keeps its variables to itself,
    /// a `try` keeps them for what follows it, and a later match sees the
    /// earlier matches' variables.
    fn sees(&self, read: &Place) -> bool {
        let mut scope = self.blocks.as_slice();
        while let [outer @ .., Block::Try(_)] = scope {
            scope = outer;
        }
        if self.stage == read.stage {
            read.blocks.starts_with(scope)
        } else {
            self.stage < read.stage && scope.is_empty()
        }
    }
}

/// A live value handle: its binding and where it was bound.
struct Handle {
    value: Value,
    operand: QueryOperand,
    place: Place,
}

/// One read of a handle, in reading order.
struct Read {
    value: Value,
    /// Which live range of the handle it reads.
    range: usize,
    place: Place,
    /// Where the field's thing is matched, when that is inside a `try`.
    pinned: Option<Place>,
}

/// A handle's binding moved out of the block its first read is in.
#[derive(Clone)]
struct Hoist {
    value: Value,
    /// Where it is bound.
    place: Place,
    /// The block, directly inside `place`, that holds its first read: it
    /// is bound just before that block opens.
    opens: Block,
    /// Its first read's position in the reads, for a stable order.
    order: usize,
}

/// The bindings [`hoists`] moves, by handle and live range.
type Hoists = BTreeMap<(usize, usize), Hoist>;

/// For every handle read in more than one place, where TypeQL with one
/// variable must bind it: in the innermost block that holds every read of
/// its live range, in the first match that reads it. A field of a thing
/// matched inside a `try` stays inside that `try`, where its thing is.
/// Only bindings that move out of their first read's block are listed.
fn hoists(reads: &[Read]) -> BTreeMap<(usize, usize), Hoist> {
    let mut ranges: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (index, read) in reads.iter().enumerate() {
        ranges
            .entry((value_key(&read.value), read.range))
            .or_default()
            .push(index);
    }
    let mut hoists = BTreeMap::new();
    for (key, indices) in ranges {
        let first = &reads[indices[0]];
        let mut place = first.place.clone();
        for read in indices[1..].iter().map(|index| &reads[*index]) {
            let shared = if read.place.stage == place.stage {
                place
                    .blocks
                    .iter()
                    .zip(&read.place.blocks)
                    .take_while(|(a, b)| a == b)
                    .count()
            } else {
                0
            };
            place.blocks.truncate(shared);
        }
        if let Some(pinned) = indices
            .iter()
            .find_map(|index| reads[*index].pinned.as_ref())
            && pinned.stage == place.stage
            && let Some(last) = pinned
                .blocks
                .iter()
                .rposition(|block| matches!(block, Block::Try(_)))
            && pinned.blocks[..=last].starts_with(&place.blocks)
        {
            place.blocks = pinned.blocks[..=last].to_vec();
        }
        if first.place.stage == place.stage
            && first.place.blocks.len() > place.blocks.len()
            && first.place.blocks.starts_with(&place.blocks)
        {
            let opens = first.place.blocks[place.blocks.len()];
            hoists.insert(
                key,
                Hoist {
                    value: first.value.clone(),
                    place,
                    opens,
                    order: indices[0],
                },
            );
        }
    }
    hoists
}

/// One pattern scope: the leading match, or a nested `not`, `or` branch or
/// `try`.
#[derive(Default)]
struct Scope {
    /// Things declared here; a `not` or `or` keeps them to itself.
    things: Vec<usize>,
    /// Conditions emitted here, by identity, with the thing whose
    /// conditions they are.
    conditions: BTreeMap<usize, usize>,
    local: bool,
    /// The block this scope is, if values are read in it.
    block: Option<Block>,
}

struct Flatten {
    builder: PlanBuilder,
    things: BTreeMap<usize, BindingId>,
    /// Where each thing was matched.
    thing_places: BTreeMap<usize, Place>,
    keyed: BTreeSet<usize>,
    /// Live handles, by value identity: a handle is one variable from its
    /// first read until a `select` or `reduce` drops its binding, or until
    /// its dropped thing is matched afresh with the conditions that read
    /// it.
    handles: BTreeMap<usize, Handle>,
    /// How many live ranges of each handle have ended.
    ranges: BTreeMap<usize, usize>,
    /// Every read of a handle, logged for [`hoists`].
    reads: Vec<Read>,
    logging: bool,
    /// The bindings [`hoists`] moved out of their first read's block.
    hoists: BTreeMap<(usize, usize), Hoist>,
    /// The match the next pattern belongs to, counted by the stages
    /// recorded before it.
    stage: usize,
    /// Things a `select` or `delete` dropped: named again, each is
    /// matched afresh, and the handles that read it are read afresh.
    dropped: BTreeSet<usize>,
    /// The stage that dropped each dropped thing, to name it in a
    /// diagnostic.
    dropped_by: BTreeMap<usize, &'static str>,
    /// The things the answering `select` drops, with their bindings, when
    /// `distinct` follows it: a diagnostic names them by variable.
    answer_dropped: BTreeMap<usize, BindingId>,
    /// The leading match first; the innermost nested scope last.
    scopes: Vec<Scope>,
    /// Optional columns' things matched inside their `try`.
    in_try: BTreeSet<usize>,
    /// Bindings that `let` a value reading no thing: they make no row.
    constants: BTreeSet<BindingId>,
    /// Things read inside a `not` or `any`, for refinements of matched
    /// things to join the scope that matches them.
    nested: Vec<Thing>,
    /// Refinements placed in a scope's pending list, and those emitted.
    planned: BTreeSet<(usize, usize)>,
    refined: BTreeSet<(usize, usize)>,
    /// Things the statement deletes, by identity, with their binding: out of
    /// scope after their delete; a delete that is itself the answer fetches
    /// that binding's snapshot.
    deleted: Vec<(usize, BindingId)>,
    /// A stage other than a match was recorded since the open match: the
    /// next pattern opens a new `match` stage.
    closed: bool,
    /// The leading match's conditions are complete.
    conditions_ended: bool,
    /// The thing whose conditions are being emitted.
    owner: usize,
    /// Cross pairs recorded, by binding.
    crossed: BTreeSet<(BindingId, BindingId)>,
    /// The leading match holds a condition no row satisfies.
    nothing: bool,
    /// The bindings the answer's `select` keeps when `distinct` follows it.
    distinct_select: Option<Vec<BindingId>>,
}

impl StepNode {
    /// A rows step, which is a statement of its own: its thing inserted or
    /// put once per row, its rows bound as literals.
    fn record_rows(&self, limits: QueryLimits) -> Result<Option<Recorded>, Diagnostic> {
        let Some(index) = self
            .stages
            .iter()
            .position(|stage| matches!(stage, Stage::CreateRows { .. }))
        else {
            return Ok(None);
        };
        let Stage::CreateRows { thing, mode, rows } = &self.stages[index] else {
            unreachable!("found above")
        };
        // Its rows as models, or their number: TypeQL's `reduce $n =
        // count;` after the write, whether any row was written from it.
        let counted = match &self.shape {
            Shape::Created(created) if created.same(thing) => Some(None),
            Shape::Count(columns, _) if columns.is_empty() => Some(Some(StepResult::Count)),
            Shape::Exists(columns) if columns.is_empty() => Some(Some(StepResult::Exists)),
            _ => None,
        };
        let alone = self.stages.len() == 1
            && self.crosses.is_empty()
            && self.narrow == Narrow::All
            && !self.narrowed_early
            && !self.result_early;
        let (Some(counted), true) = (counted, alone) else {
            return Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_STEP_ROWS_ALONE,
                "insert_many and put_many are a statement of their own",
            ));
        };
        let literals = rows
            .iter()
            .map(|row| {
                row.fields
                    .iter()
                    .map(|(field, value)| match value.0.as_ref() {
                        ValueNode::Literal(literal) => Ok((field.clone(), literal.clone())),
                        _ => Err(Diagnostic::new(
                            ErrorCode::QUERY_PLAN_STEP_ROWS_LITERAL,
                            "insert_many and put_many rows hold literal fields only",
                        )),
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut builder = PlanBuilder::with_limits(limits);
        let type_id = thing.type_id().clone();
        let binding = builder.new_thing(type_id.clone(), *mode);
        if type_id.kind() == TypeKind::Relation || rows.iter().any(|row| !row.players.is_empty()) {
            // Each row as the single insert records it.
            let statements = rows
                .iter()
                .map(|row| {
                    let (step, _) = create(
                        type_id.clone(),
                        *mode,
                        row.fields.clone(),
                        row.players.clone(),
                    );
                    let recorded = step.record_with_limits(limits)?;
                    let Models::Written { thing, .. } = recorded.models else {
                        unreachable!("a single insert answers the thing it writes")
                    };
                    Ok((recorded.builder, thing))
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            builder.bind_statement_rows(statements);
        } else {
            builder.bind_model_rows(binding, literals);
        }
        if let Some(result) = counted {
            builder.count();
            return Ok(Some(Recorded {
                builder,
                result,
                models: Models::None,
                default_window: false,
                matches_nothing: false,
            }));
        }
        Ok(Some(Recorded {
            builder,
            result: StepResult::Rows(vec![ResultColumn::Model {
                type_id: type_id.clone(),
                optional: false,
            }]),
            models: Models::Rows {
                thing: binding,
                type_id,
            },
            default_window: false,
            matches_nothing: false,
        }))
    }
}

fn refinement(thing: &Thing) -> (usize, usize) {
    (
        identity(thing),
        Arc::as_ptr(&thing.conditions) as *const () as usize,
    )
}

fn identity(thing: &Thing) -> usize {
    Arc::as_ptr(&thing.root) as *const () as usize
}

fn condition_identity(condition: &Condition) -> usize {
    Arc::as_ptr(&condition.0) as *const () as usize
}

/// The things a value reads.
fn owners(value: &Value, out: &mut Vec<Thing>) {
    visit_owners(value, &mut |thing, _| out.push(thing.clone()));
}

fn visit_owners<'a>(value: &'a Value, visit: &mut impl FnMut(&'a Thing, Option<&'a AttributeId>)) {
    match value.0.as_ref() {
        ValueNode::Field {
            thing, attribute, ..
        } => visit(thing, Some(attribute)),
        ValueNode::Iid(thing) | ValueNode::Thing(thing) => visit(thing, None),
        ValueNode::Literal(_) | ValueNode::Output => {}
        ValueNode::Required(value) => visit_owners(value, visit),
        ValueNode::Arith { lhs, rhs, .. } => {
            visit_owners(lhs, visit);
            visit_owners(rhs, visit);
        }
        ValueNode::Call { args, .. } | ValueNode::Function { args, .. } => {
            for arg in args {
                visit_owners(arg, visit);
            }
        }
    }
}

/// Whether no row satisfies `condition`: an `any` of no condition, or
/// one that needs such an `any`.
fn matches_nothing(condition: &Condition) -> bool {
    match condition.0.as_ref() {
        ConditionNode::Any(conditions) => conditions.iter().all(matches_nothing),
        ConditionNode::All(conditions) => conditions.iter().any(matches_nothing),
        _ => false,
    }
}

/// The thing and IID text of `iid` compared to the literal `other`.
fn iid_literal<'a>(iid: &'a Value, other: &'a Value) -> Option<(&'a Thing, &'a str)> {
    match (iid.0.as_ref(), other.0.as_ref()) {
        (ValueNode::Iid(thing), ValueNode::Literal(CanonicalValue::String(text))) => {
            Some((thing, text.as_str()))
        }
        _ => None,
    }
}

/// A value's identity, as the handles are keyed.
fn value_key(value: &Value) -> usize {
    Arc::as_ptr(&value.0) as *const () as usize
}

/// Every value a condition compares, with the values each is computed
/// from.
fn condition_values(condition: &Condition, visit: &mut impl FnMut(&Value)) {
    fn values(value: &Value, visit: &mut impl FnMut(&Value)) {
        visit(value);
        match value.0.as_ref() {
            ValueNode::Arith { lhs, rhs, .. } => {
                values(lhs, visit);
                values(rhs, visit);
            }
            ValueNode::Required(value) => values(value, visit),
            ValueNode::Call { args, .. } | ValueNode::Function { args, .. } => {
                for arg in args {
                    values(arg, visit);
                }
            }
            ValueNode::Field { .. }
            | ValueNode::Literal(_)
            | ValueNode::Iid(_)
            | ValueNode::Thing(_)
            | ValueNode::Output => {}
        }
    }
    match condition.0.as_ref() {
        ConditionNode::Compare { left, right, .. } => {
            values(left, visit);
            values(right, visit);
        }
        ConditionNode::All(conditions) | ConditionNode::Any(conditions) => {
            for condition in conditions {
                condition_values(condition, visit);
            }
        }
        ConditionNode::Not(condition) => condition_values(condition, visit),
        ConditionNode::Links { .. }
        | ConditionNode::Has { .. }
        | ConditionNode::Is { .. }
        | ConditionNode::Reachable { .. } => {}
    }
}

/// The identities of `value` and of every value it reads, literals (and
/// so inputs) aside.
fn read_keys(value: &Value, out: &mut BTreeSet<usize>) {
    match value.0.as_ref() {
        ValueNode::Literal(_) => return,
        ValueNode::Required(inner) => read_keys(inner, out),
        ValueNode::Arith { lhs, rhs, .. } => {
            read_keys(lhs, out);
            read_keys(rhs, out);
        }
        ValueNode::Call { args, .. } | ValueNode::Function { args, .. } => {
            for arg in args {
                read_keys(arg, out);
            }
        }
        ValueNode::Field { .. } | ValueNode::Iid(_) | ValueNode::Thing(_) | ValueNode::Output => {}
    }
    out.insert(value_key(value));
}

/// Whether a `select` of `columns` reads `value` in `thing`'s `try`: the
/// value reads `thing`, an optional column there, and does not require a
/// field.
fn tried_in(columns: &[Column], value: &Value, thing: &Thing) -> bool {
    !requires(value)
        && reads_thing(value, identity(thing))
        && columns
            .iter()
            .any(|column| matches!(column, Column::Optional(optional) if optional.same(thing)))
}

/// Whether `value` is read through [`Value::required`], directly or through
/// the values it is computed from.
fn requires(value: &Value) -> bool {
    match value.0.as_ref() {
        ValueNode::Required(_) => true,
        ValueNode::Arith { lhs, rhs, .. } => requires(lhs) || requires(rhs),
        ValueNode::Call { args, .. } | ValueNode::Function { args, .. } => {
            args.iter().any(requires)
        }
        ValueNode::Field { .. }
        | ValueNode::Literal(_)
        | ValueNode::Iid(_)
        | ValueNode::Thing(_)
        | ValueNode::Output => false,
    }
}

/// Whether `value` reads `thing`, directly or through the values it is
/// computed from.
fn reads_thing(value: &Value, thing: usize) -> bool {
    let mut reads = false;
    visit_owners(value, &mut |owner, _| reads |= identity(owner) == thing);
    reads
}

impl Flatten {
    fn new(hoists: BTreeMap<(usize, usize), Hoist>, limits: QueryLimits) -> Self {
        Self {
            builder: PlanBuilder::with_limits(limits),
            things: BTreeMap::new(),
            thing_places: BTreeMap::new(),
            keyed: BTreeSet::new(),
            handles: BTreeMap::new(),
            ranges: BTreeMap::new(),
            reads: Vec::new(),
            logging: true,
            hoists,
            stage: 0,
            dropped: BTreeSet::new(),
            dropped_by: BTreeMap::new(),
            answer_dropped: BTreeMap::new(),
            scopes: vec![Scope::default()],
            in_try: BTreeSet::new(),
            constants: BTreeSet::new(),
            nested: Vec::new(),
            planned: BTreeSet::new(),
            refined: BTreeSet::new(),
            deleted: Vec::new(),
            closed: false,
            conditions_ended: false,
            owner: 0,
            crossed: BTreeSet::new(),
            nothing: false,
            distinct_select: None,
        }
    }

    fn depth(&self) -> usize {
        self.scopes.len() - 1
    }

    /// A refinement matched, with its conditions, in the current scope.
    fn in_scope(&self, thing: &Thing) -> bool {
        self.things.contains_key(&identity(thing)) && self.refined.contains(&refinement(thing))
    }

    /// Where the next pattern goes.
    fn place(&self) -> Place {
        Place {
            stage: self.stage,
            blocks: self.scopes.iter().filter_map(|scope| scope.block).collect(),
        }
    }

    /// A live handle: it is its binding, and names its things no more.
    fn live(&self, value: &Value) -> bool {
        self.handles.contains_key(&value_key(value))
    }

    fn range(&self, key: usize) -> usize {
        self.ranges.get(&key).copied().unwrap_or(0)
    }

    /// The binding of a live handle, where it is in scope.
    fn visible(&self, key: usize) -> Option<QueryOperand> {
        let place = self.place();
        self.handles
            .get(&key)
            .filter(|handle| handle.place.sees(&place))
            .map(|handle| handle.operand.clone())
    }

    /// A read of a live handle in scope: its binding.
    fn reuse(&mut self, value: &Value) -> Option<QueryOperand> {
        let operand = self.visible(value_key(value))?;
        self.log(value);
        Some(operand)
    }

    /// Log a read of a handle here.
    fn log(&mut self, value: &Value) {
        if !self.logging || matches!(value.0.as_ref(), ValueNode::Literal(_)) {
            return;
        }
        let pinned = match value.0.as_ref() {
            ValueNode::Field { thing, .. } => self
                .thing_places
                .get(&identity(thing))
                .filter(|place| place.blocks.iter().any(|b| matches!(b, Block::Try(_))))
                .cloned(),
            _ => None,
        };
        self.reads.push(Read {
            value: value.clone(),
            range: self.range(value_key(value)),
            place: self.place(),
            pinned,
        });
    }

    /// End the live ranges of the handles `ends` picks: read again, each
    /// is read afresh.
    fn end_handles(&mut self, ends: impl Fn(&Handle) -> bool) {
        let ended: Vec<usize> = self
            .handles
            .iter()
            .filter(|(_, handle)| ends(handle))
            .map(|(key, _)| *key)
            .collect();
        for key in ended {
            self.handles.remove(&key);
            *self.ranges.entry(key).or_default() += 1;
        }
    }

    /// Dropped things matched afresh, each named by its refinements here:
    /// the handles of the thing that its own conditions read are read
    /// afresh, on the new thing. Any other handle keeps what it read, as a
    /// TypeQL variable outlives the `delete` or `select` of its owner.
    fn afresh(&mut self, refinements: &[&Thing]) {
        let mut reread = BTreeSet::new();
        for thing in refinements {
            if !self.dropped.contains(&identity(thing)) {
                continue;
            }
            for condition in thing.conditions.iter() {
                condition_values(condition, &mut |value| {
                    if reads_thing(value, identity(thing)) {
                        reread.insert(value_key(value));
                    }
                });
            }
        }
        for thing in refinements {
            self.dropped.remove(&identity(thing));
        }
        self.end_handles(|handle| reread.contains(&value_key(&handle.value)));
    }

    /// The things `value` reads through handles that are not live.
    fn unread_owners(&self, value: &Value, out: &mut Vec<Thing>) {
        if self.live(value) {
            return;
        }
        match value.0.as_ref() {
            ValueNode::Field { thing, .. } | ValueNode::Iid(thing) | ValueNode::Thing(thing) => {
                out.push(thing.clone())
            }
            ValueNode::Literal(_) | ValueNode::Output => {}
            ValueNode::Required(value) => self.unread_owners(value, out),
            ValueNode::Arith { lhs, rhs, .. } => {
                self.unread_owners(lhs, out);
                self.unread_owners(rhs, out);
            }
            ValueNode::Call { args, .. } | ValueNode::Function { args, .. } => {
                for arg in args {
                    self.unread_owners(arg, out);
                }
            }
        }
    }

    /// The things a collected `thing`'s members join: those its key and
    /// conditions read, and what theirs read, stopping at things in scope.
    /// [`Self::close`] without its side effects. Also the live handles
    /// they read: values already in the row, which they compare with as
    /// the row has them, and those `later` names, which a later stage binds
    /// in the row before they are read.
    fn members_join(&self, thing: &Thing, later: &BTreeSet<usize>) -> (Vec<Thing>, Vec<Value>) {
        let mut pending = vec![thing.clone()];
        let mut values = Vec::new();
        let mut seen = 0;
        while seen < pending.len() {
            let next = pending[seen].clone();
            seen += 1;
            if self.in_scope(&next) {
                continue;
            }
            let mut read = Vec::new();
            if let Root::Matched {
                key: Some((_, value)),
                ..
            } = next.root.as_ref()
            {
                self.unread_owners(value, &mut read);
                self.live_values(value, later, &mut values);
            }
            for condition in next.conditions.iter() {
                if !self.emitted(condition) {
                    self.condition_live_values(condition, later, &mut values);
                    let mut things = Vec::new();
                    self.condition_things(condition, false, &mut things);
                    read.extend(things.into_iter().map(|(thing, _)| thing));
                }
            }
            for thing in read {
                if !pending.iter().any(|seen| {
                    seen.same(&thing) && Arc::ptr_eq(&seen.conditions, &thing.conditions)
                }) {
                    pending.push(thing);
                }
            }
        }
        (pending, values)
    }

    /// The live handles `value` reads, where [`Self::unread_owners`] stops,
    /// and the values in `later`.
    fn live_values(&self, value: &Value, later: &BTreeSet<usize>, out: &mut Vec<Value>) {
        if self.live(value) || later.contains(&value_key(value)) {
            out.push(value.clone());
            return;
        }
        match value.0.as_ref() {
            ValueNode::Required(value) => self.live_values(value, later, out),
            ValueNode::Arith { lhs, rhs, .. } => {
                self.live_values(lhs, later, out);
                self.live_values(rhs, later, out);
            }
            ValueNode::Call { args, .. } | ValueNode::Function { args, .. } => {
                for arg in args {
                    self.live_values(arg, later, out);
                }
            }
            ValueNode::Field { .. }
            | ValueNode::Iid(_)
            | ValueNode::Thing(_)
            | ValueNode::Literal(_)
            | ValueNode::Output => {}
        }
    }

    /// The live handles a condition's values read.
    fn condition_live_values(
        &self,
        condition: &Condition,
        later: &BTreeSet<usize>,
        out: &mut Vec<Value>,
    ) {
        match condition.0.as_ref() {
            ConditionNode::Compare { left, right, .. } => {
                self.live_values(left, later, out);
                self.live_values(right, later, out);
            }
            ConditionNode::All(conditions) | ConditionNode::Any(conditions) => {
                for condition in conditions {
                    self.condition_live_values(condition, later, out);
                }
            }
            ConditionNode::Not(condition) => self.condition_live_values(condition, later, out),
            ConditionNode::Links { .. }
            | ConditionNode::Has { .. }
            | ConditionNode::Is { .. }
            | ConditionNode::Reachable { .. } => {}
        }
    }

    /// `thing` as a diagnostic names it: its type, and the variable of its
    /// binding, which tells two things of one type apart. A thing a stage
    /// before the answering `select` dropped has no variable the plan still
    /// uses: that stage is named instead.
    fn thing_name(&self, thing: &Thing) -> String {
        let label = thing.type_id().label().as_str();
        let variable = self
            .things
            .get(&identity(thing))
            .or_else(|| self.answer_dropped.get(&identity(thing)))
            .and_then(|binding| self.builder.variable_name(*binding));
        match (variable, self.dropped_by.get(&identity(thing))) {
            (Some(variable), _) => format!("{label} `${variable}`"),
            (None, Some(stage)) => format!("{label} (dropped by an earlier {stage})"),
            (None, None) => label.to_owned(),
        }
    }

    /// The things a condition reads, in order, each with whether it is
    /// read inside a `not` or `any`.
    fn condition_things(&self, condition: &Condition, nested: bool, out: &mut Vec<(Thing, bool)>) {
        match condition.0.as_ref() {
            ConditionNode::Compare { left, right, .. } => {
                let mut read = Vec::new();
                self.unread_owners(left, &mut read);
                self.unread_owners(right, &mut read);
                out.extend(read.into_iter().map(|thing| (thing, nested)));
            }
            ConditionNode::Links {
                relation: source,
                player: target,
                ..
            }
            | ConditionNode::Reachable { source, target, .. } => {
                out.push((source.clone(), nested));
                out.push((target.clone(), nested));
            }
            ConditionNode::Has { thing, .. } | ConditionNode::Is { thing, .. } => {
                out.push((thing.clone(), nested))
            }
            ConditionNode::All(conditions) => {
                for condition in conditions {
                    self.condition_things(condition, nested, out);
                }
            }
            ConditionNode::Any(conditions) => {
                for condition in conditions {
                    self.condition_things(condition, true, out);
                }
            }
            ConditionNode::Not(condition) => self.condition_things(condition, true, out),
        }
    }

    /// The things a write stage writes ([`Stage::written`]) and the things
    /// its values read, in first-mention order: a set's target before its
    /// values, an insert's values before its players.
    fn write_inputs(&self, stage: &Stage) -> Vec<Thing> {
        let mut read = self.write_reads(stage);
        let written = stage.written().into_iter().cloned();
        if matches!(stage, Stage::Create { .. }) {
            read.extend(written);
            read
        } else {
            written.chain(read).collect()
        }
    }

    /// The things a write stage's values read through handles not live.
    fn write_reads(&self, stage: &Stage) -> Vec<Thing> {
        let mut read = Vec::new();
        if let Stage::Set(_, fields) | Stage::Create { fields, .. } = stage {
            for (_, value) in fields {
                self.unread_owners(value, &mut read);
            }
        }
        read
    }

    /// Whether `stage` writes `thing` as it is bound, an optional column's
    /// thing still in its `try`: it is not matched again for the write.
    fn writes_as_bound(&self, stage: &Stage, thing: &Thing) -> bool {
        let stage = match stage {
            Stage::Optional(write) => write.as_ref(),
            stage => stage,
        };
        self.in_try.contains(&identity(thing))
            && stage
                .written()
                .iter()
                .any(|written| identity(written) == identity(thing))
    }

    /// Whether naming `thing` adds patterns: a refinement of a matched
    /// thing whose conditions are not matched yet.
    fn refines(&self, thing: &Thing) -> bool {
        let key = refinement(thing);
        !thing.conditions.is_empty() && !self.refined.contains(&key) && !self.planned.contains(&key)
    }

    /// Before a pattern at the top level: after a write, window or `select`
    /// it opens a new `match` stage.
    fn open(&mut self) {
        if self.closed && self.depth() == 0 {
            self.builder.rematch();
            self.closed = false;
        }
    }

    /// A stage other than a match was recorded: the next pattern opens a
    /// new `match`.
    fn close_match(&mut self) {
        if !self.closed {
            self.closed = true;
            self.stage += 1;
        }
    }

    /// The leading match's conditions end before the first value a stage
    /// binds; a field they bind is known present.
    fn end_conditions(&mut self) {
        if !self.conditions_ended {
            self.conditions_ended = true;
            self.builder.end_step_conditions();
        }
    }

    /// Forget the things a `select`, `delete` or `reduce` drops: a later
    /// mention matches them afresh, with their conditions.
    fn drop_things(&mut self, by: &'static str, keep: impl Fn(BindingId) -> bool) {
        let dropped: BTreeSet<usize> = self
            .things
            .iter()
            .filter(|(_, binding)| !keep(**binding))
            .map(|(thing, _)| *thing)
            .collect();
        for thing in &dropped {
            self.dropped_by.insert(*thing, by);
        }
        self.things.retain(|thing, _| !dropped.contains(thing));
        self.keyed.retain(|thing| !dropped.contains(thing));
        self.in_try.retain(|thing| !dropped.contains(thing));
        self.dropped.extend(dropped.iter().copied());
        self.planned.retain(|(thing, _)| !dropped.contains(thing));
        self.refined.retain(|(thing, _)| !dropped.contains(thing));
        let leading = &mut self.scopes[0];
        leading.things.retain(|thing| !dropped.contains(thing));
        // A kept thing's rows still satisfy its conditions.
        leading
            .conditions
            .retain(|_, owner| !dropped.contains(owner));
    }

    /// Note a thing the statement mentions, in first-mention order; each
    /// refinement once, so conditions that mention each other end.
    fn mention(&mut self, thing: &Thing, pending: &mut Vec<Thing>) {
        if !pending
            .iter()
            .any(|seen| seen.same(thing) && Arc::ptr_eq(&seen.conditions, &thing.conditions))
        {
            pending.push(thing.clone());
        }
    }

    /// The binding of `thing`, declaring a matched thing where it is first
    /// needed, as generated code does: in the current scope, with its key
    /// and conditions. The canonical form keeps the ids of matched things,
    /// so declaring each just before its own conditions gives the bytes of
    /// the same statement recorded call by call.
    fn thing(&mut self, thing: &Thing) -> Result<BindingId, Diagnostic> {
        if let Some(binding) = self.things.get(&identity(thing)).copied() {
            // A refinement first read here: its conditions join the scope
            // that matches the thing, or this one when it is that scope.
            if self.refines(thing) {
                let here = self
                    .scopes
                    .last()
                    .is_some_and(|scope| scope.things.contains(&identity(thing)));
                if !here {
                    return Err(Diagnostic::new(
                        ErrorCode::QUERY_PLAN_STEP_REFINEMENT_SCOPE,
                        "a refinement of a thing matched in an enclosing not or any must be read in that scope",
                    ));
                }
                self.emit_conditions(thing)?;
            }
            return Ok(binding);
        }
        let Root::Matched {
            type_id, subtypes, ..
        } = thing.root.as_ref()
        else {
            return Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_STEP_NOT_CREATED,
                "a step uses a thing before the step that inserts or puts it",
            ));
        };
        self.open();
        self.afresh(&[thing]);
        let binding = if *subtypes {
            self.builder.subtypes(type_id.clone())
        } else {
            self.builder.exact(type_id.clone())
        };
        self.things.insert(identity(thing), binding);
        self.thing_places.insert(identity(thing), self.place());
        self.scopes
            .last_mut()
            .expect("the leading scope")
            .things
            .push(identity(thing));
        self.emit_conditions(thing)?;
        Ok(binding)
    }

    /// Mention the things a value reads through handles not yet live.
    fn mention_value(&mut self, value: &Value, pending: &mut Vec<Thing>) {
        let mut things = Vec::new();
        self.unread_owners(value, &mut things);
        for thing in &things {
            self.mention(thing, pending);
        }
    }

    /// A thing first read inside a `not` or `any` is matched there.
    fn mention_condition(&mut self, condition: &Condition, pending: &mut Vec<Thing>) {
        let mut things = Vec::new();
        self.condition_things(condition, false, &mut things);
        for (thing, nested) in &things {
            if *nested {
                self.mention_nested(thing);
            } else {
                self.mention(thing, pending);
            }
        }
    }

    fn mention_nested(&mut self, thing: &Thing) {
        if self
            .nested
            .iter()
            .any(|seen| refinement(seen) == refinement(thing))
        {
            return;
        }
        let mut read = Vec::new();
        for condition in thing.conditions.iter() {
            self.condition_things(condition, true, &mut read);
        }
        for (t, _) in &read {
            self.mention_nested(t);
        }
        if let Root::Matched {
            key: Some((_, value)),
            ..
        } = thing.root.as_ref()
        {
            let mut keyed = Vec::new();
            self.mention_value(value, &mut keyed);
            self.nested.extend(keyed);
        }
        self.nested.push(thing.clone());
    }

    /// Close `pending` and add every refinement read inside a `not` or
    /// `any` whose thing `pending` matches, until nothing is new: the union
    /// rule puts all of a thing's conditions where it is matched.
    fn settle(&mut self, pending: &mut Vec<Thing>, also: &dyn Fn(&Self, usize) -> bool) {
        loop {
            self.close(pending);
            let matched: BTreeSet<usize> = pending.iter().map(identity).collect();
            let joining: Vec<Thing> = self
                .nested
                .iter()
                .filter(|thing| {
                    (matched.contains(&identity(thing)) || also(self, identity(thing)))
                        && !pending
                            .iter()
                            .any(|seen| refinement(seen) == refinement(thing))
                })
                .cloned()
                .collect();
            if joining.is_empty() {
                break;
            }
            pending.extend(joining);
        }
        for thing in pending.iter() {
            self.planned.insert(refinement(thing));
        }
    }

    /// Mention what conditions and keys mention, until nothing is new.
    fn close(&mut self, pending: &mut Vec<Thing>) {
        let mut seen = 0;
        while seen < pending.len() {
            let thing = pending[seen].clone();
            seen += 1;
            // A refinement already matched in scope brings nothing new.
            if self.in_scope(&thing) {
                continue;
            }
            if let Root::Matched {
                key: Some((_, value)),
                ..
            } = thing.root.as_ref()
            {
                self.mention_value(value, pending);
            }
            // A condition already emitted is not emitted again, so what
            // it reads is not matched again either.
            for condition in thing.conditions.iter() {
                if !self.emitted(condition) {
                    self.mention_condition(condition, pending);
                }
            }
        }
    }

    /// The operand a value reads: a field, a literal, or a `let` over them.
    fn operand(&mut self, value: &Value) -> Result<QueryOperand, Diagnostic> {
        // One handle is one variable, as in TypeQL: bound where its live
        // range is first read (or before the block, when [`hoists`] moved
        // it out), and that variable wherever it is read again.
        if let Some(operand) = self.reuse(value) {
            return Ok(operand);
        }
        if !matches!(value.0.as_ref(), ValueNode::Literal(_)) {
            self.open();
        }
        let operand = match value.0.as_ref() {
            ValueNode::Literal(value) => QueryOperand::Literal {
                value: value.clone(),
            },
            ValueNode::Field {
                thing,
                attribute,
                optional,
            } => {
                let owner = self.thing(thing)?;
                QueryOperand::Binding {
                    // A handle first read is bound with its own `has`: two
                    // handles of a multi-valued field are two of its
                    // values, wherever they are read.
                    binding: if *optional {
                        self.optional_field(owner, attribute)
                    } else {
                        self.builder.field(owner, attribute.clone())
                    },
                }
            }
            ValueNode::Function { function, args } => {
                let args = args
                    .iter()
                    .map(|arg| match arg.0.as_ref() {
                        ValueNode::Thing(thing) => Ok(QueryOperand::Binding {
                            binding: self.thing(thing)?,
                        }),
                        ValueNode::Field { .. } => {
                            let site = self.site(arg)?;
                            let value = self.operand(arg)?;
                            Ok(QueryOperand::Binding {
                                binding: self.let_at(site, Expr::Operand(value)),
                            })
                        }
                        _ => self.operand(arg),
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                QueryOperand::Binding {
                    binding: self.builder.function_call(function.clone(), args),
                }
            }
            ValueNode::Thing(_) => {
                return Err(Diagnostic::new(
                    ErrorCode::QUERY_PLAN_STEP_THING_VALUE,
                    "a thing is a value only as a reduce's group or a schema function's argument",
                ));
            }
            // Live, an output is its reduce's variable: here it is read
            // outside the steps after its reduce.
            ValueNode::Output => {
                return Err(Diagnostic::new(
                    ErrorCode::QUERY_PLAN_REDUCE_DROPPED_BINDING,
                    "a reduce's output is read only by the steps after its reduce",
                ));
            }
            // TypeDB keeps the rows where a top-level `let` reads a
            // present value: `let $v = $m;` in a later match.
            ValueNode::Required(inner) => {
                let operand = self.operand(inner)?;
                let QueryOperand::Binding { binding } = operand else {
                    return Ok(operand);
                };
                self.open();
                // TypeDB's `REP44`: a `let` reads no value its own match
                // binds in a `try`.
                if self.handles.get(&value_key(inner)).is_some_and(|handle| {
                    handle.place.stage == self.stage
                        && (matches!(inner.0.as_ref(), ValueNode::Field { optional: true, .. })
                            || handle
                                .place
                                .blocks
                                .iter()
                                .any(|b| matches!(b, Block::Try(_))))
                }) {
                    return Err(Diagnostic::new(
                        ErrorCode::QUERY_PLAN_EXPRESSION_BINDING,
                        "a required value is read in the match that binds it in a `try`, which TypeDB refuses (REP44): require it in a later step, or read it with `field`",
                    ));
                }
                QueryOperand::Binding {
                    binding: self
                        .builder
                        .let_value(Site::new(binding, "required"), Expr::Operand(operand)),
                }
            }
            ValueNode::Iid(_) | ValueNode::Arith { .. } | ValueNode::Call { .. } => {
                let site = self.site(value)?;
                let expr = self.expr(value)?;
                QueryOperand::Binding {
                    binding: self.let_at(site, expr),
                }
            }
        };
        self.keep(value, operand.clone());
        self.log(value);
        Ok(operand)
    }

    /// Keep `operand` as the binding of handle `value`, bound here.
    fn keep(&mut self, value: &Value, operand: QueryOperand) {
        let place = self.place();
        self.handles.insert(
            value_key(value),
            Handle {
                value: value.clone(),
                operand,
                place,
            },
        );
    }

    fn expr(&mut self, value: &Value) -> Result<Expr, Diagnostic> {
        Ok(match value.0.as_ref() {
            ValueNode::Iid(thing) => Expr::Iid {
                binding: self.thing(thing)?,
            },
            ValueNode::Arith { op, lhs, rhs } => Expr::Arith {
                op: *op,
                lhs: Box::new(self.expr(lhs)?),
                rhs: Box::new(self.expr(rhs)?),
            },
            ValueNode::Call { func, args } => Expr::Call {
                func: *func,
                args: args
                    .iter()
                    .map(|arg| self.expr(arg))
                    .collect::<Result<Vec<_>, _>>()?,
            },
            _ => Expr::Operand(self.operand(value)?),
        })
    }

    /// `let` a value, named after its site, or `value` when it reads no
    /// thing (TypeQL's `let $value = 1;`).
    fn let_at(&mut self, site: Option<Site>, expr: Expr) -> BindingId {
        match site {
            Some(site) => self.builder.let_value(site, expr),
            None => {
                let binding = self.builder.let_fresh("value", expr);
                self.constants.insert(binding);
                binding
            }
        }
    }

    /// Whether the statement so far binds a thing or a value read from
    /// one: constants alone make one row.
    fn binds_rows(&self) -> bool {
        !self.things.is_empty()
            || self.handles.values().any(|handle| {
                matches!(handle.operand, QueryOperand::Binding { binding }
                    if !self.constants.contains(&binding))
            })
    }

    /// The binding a value is read as. A constant is bound with `let` where
    /// it is first read, as a computed value is.
    fn binding(&mut self, value: &Value) -> Result<BindingId, Diagnostic> {
        let operand = self.operand(value)?;
        Ok(self.bind_operand(value, operand))
    }

    fn bind_operand(&mut self, value: &Value, operand: QueryOperand) -> BindingId {
        if let QueryOperand::Binding { binding } = operand {
            return binding;
        }
        self.open();
        let binding = self.builder.let_fresh("value", Expr::Operand(operand));
        self.constants.insert(binding);
        self.keep(value, QueryOperand::Binding { binding });
        binding
    }

    /// Where a computed value is named: the first field it reads, else the
    /// first thing's IID; none when it reads no thing.
    fn site(&mut self, value: &Value) -> Result<Option<Site>, Diagnostic> {
        fn first(value: &Value) -> Option<(Thing, String)> {
            match value.0.as_ref() {
                ValueNode::Field {
                    thing, attribute, ..
                } => Some((thing.clone(), attribute.label().as_str().to_owned())),
                ValueNode::Iid(thing) | ValueNode::Thing(thing) => {
                    Some((thing.clone(), "iid".to_owned()))
                }
                ValueNode::Arith { lhs, rhs, .. } => first(lhs).or_else(|| first(rhs)),
                ValueNode::Call { args, .. } | ValueNode::Function { args, .. } => {
                    args.iter().find_map(first)
                }
                ValueNode::Required(value) => first(value),
                ValueNode::Literal(_) | ValueNode::Output => None,
            }
        }
        let Some((thing, field)) = first(value) else {
            return Ok(None);
        };
        Ok(Some(Site::new(self.thing(&thing)?, field)))
    }

    fn nested(&mut self, open: fn(&mut PlanBuilder) -> &mut PlanBuilder, local: bool) {
        self.open();
        open(&mut self.builder);
        self.scopes.push(Scope {
            local,
            ..Scope::default()
        });
    }

    /// Open `block`, after binding the handles [`hoists`] placed here
    /// whose first read is inside it.
    fn block(
        &mut self,
        open: fn(&mut PlanBuilder) -> &mut PlanBuilder,
        local: bool,
        block: Block,
    ) -> Result<(), Diagnostic> {
        self.open();
        let here = self.place();
        let mut due: Vec<&Hoist> = self
            .hoists
            .iter()
            .filter(|((key, range), hoist)| {
                hoist.place == here
                    && hoist.opens.opener() == block.opener()
                    && self.range(*key) == *range
                    && self.visible(*key).is_none()
            })
            .map(|(_, hoist)| hoist)
            .collect();
        due.sort_by_key(|hoist| hoist.order);
        let due: Vec<Value> = due.into_iter().map(|hoist| hoist.value.clone()).collect();
        // Binding before the block is not a read.
        let logging = std::mem::replace(&mut self.logging, false);
        let bound = due
            .iter()
            .try_for_each(|value| self.operand(value).map(drop));
        self.logging = logging;
        bound?;
        self.nested(open, local);
        self.scopes.last_mut().expect("the block").block = Some(block);
        Ok(())
    }

    /// Forget the things the current scope declared: at its end, or at
    /// the next branch of an `or`.
    fn clear_scope(&mut self) {
        let scope = self.scopes.last_mut().expect("a nested scope");
        let things = std::mem::take(&mut scope.things);
        scope.conditions.clear();
        for thing in things {
            self.things.remove(&thing);
            self.keyed.remove(&thing);
        }
    }

    fn end(&mut self) {
        if self.scopes.last().is_some_and(|scope| scope.local) {
            self.clear_scope();
        }
        let scope = self.scopes.pop().expect("a nested scope");
        // A `try` keeps its things and conditions for what follows.
        if !scope.local
            && let Some(outer) = self.scopes.last_mut()
        {
            outer.things.extend(scope.things);
            outer.conditions.extend(scope.conditions);
        }
        self.builder.end();
    }

    fn condition(&mut self, condition: &Condition) -> Result<(), Diagnostic> {
        match condition.0.as_ref() {
            ConditionNode::Compare {
                left,
                comparator,
                right,
            } => {
                // An IID equal to a literal is the thing's IID pattern: a
                // lookup, not a scan of its type.
                if *comparator == ValueComparator::Equal
                    && let Some((thing, iid)) =
                        iid_literal(left, right).or(iid_literal(right, left))
                {
                    if !crate::id::is_entity_or_relation_iid(iid) {
                        return Err(Diagnostic::new(
                            ErrorCode::QUERY_PLAN_INVALID_IID,
                            "a thing's IID is 0x and 22 lower-case hexadecimal digits",
                        ));
                    }
                    let binding = self.thing(thing)?;
                    self.builder.by_iid(binding, iid);
                    return Ok(());
                }
                let left = self.operand(left)?;
                let right = self.operand(right)?;
                self.builder.compare(left, *comparator, right);
            }
            ConditionNode::Links {
                relation,
                role,
                player,
            } => {
                let relation = self.thing(relation)?;
                let player = self.thing(player)?;
                self.builder.links(relation, role.clone(), player);
            }
            ConditionNode::Has {
                thing,
                attribute,
                present,
            } => {
                let owner = self.thing(thing)?;
                if *present {
                    self.builder.field(owner, attribute.clone());
                } else {
                    let block = Block::Not(condition_identity(condition));
                    self.block(PlanBuilder::not, true, block)?;
                    self.builder.field(owner, attribute.clone());
                    self.end();
                }
            }
            ConditionNode::Is {
                thing,
                type_id,
                subtypes,
            } => {
                let binding = self.thing(thing)?;
                self.builder.isa(binding, type_id.clone(), *subtypes);
            }
            ConditionNode::Reachable {
                source,
                target,
                relation,
                from,
                to,
                depth,
            } => {
                let source = self.thing(source)?;
                let target = self.thing(target)?;
                self.builder.reachable(
                    source,
                    target,
                    relation.clone(),
                    from.clone(),
                    to.clone(),
                    depth.clone(),
                );
            }
            ConditionNode::All(conditions) => {
                for condition in conditions {
                    self.once(condition)?;
                }
            }
            ConditionNode::Any(conditions) => {
                // A branch that matches nothing adds no rows to the `or`.
                let conditions: Vec<_> = conditions
                    .iter()
                    .filter(|condition| !matches_nothing(condition))
                    .collect();
                if conditions.is_empty() {
                    return self.nothing();
                }
                let id = condition_identity(condition);
                self.block(PlanBuilder::or, true, Block::Branch(id, 0))?;
                for (index, condition) in conditions.into_iter().enumerate() {
                    if index > 0 {
                        self.builder.or_branch();
                        self.clear_scope();
                        self.scopes.last_mut().expect("the or").block =
                            Some(Block::Branch(id, index));
                    }
                    self.once(condition)?;
                }
                self.end();
            }
            // Not matching nothing holds for every row.
            ConditionNode::Not(inner) if matches_nothing(inner) => {}
            ConditionNode::Not(inner) => {
                let block = Block::Not(condition_identity(condition));
                self.block(PlanBuilder::not, true, block)?;
                self.once(inner)?;
                self.end();
            }
        }
        Ok(())
    }

    /// A condition no row satisfies, such as an empty set of IIDs: TypeQL
    /// has no empty `or`, so a statement whose leading match holds it
    /// answers no rows and is not sent. Elsewhere its rows would still
    /// reach TypeDB, which cannot spell it.
    fn nothing(&mut self) -> Result<(), Diagnostic> {
        if self.scopes.len() > 1 || self.stage > 0 {
            let code = ErrorCode::QUERY_PLAN_STEP_EMPTY_SET;
            return Err(Diagnostic::new(code, code.message()));
        }
        self.nothing = true;
        Ok(())
    }

    /// Whether this scope or an enclosing one has emitted `condition`.
    fn emitted(&self, condition: &Condition) -> bool {
        let key = condition_identity(condition);
        self.scopes
            .iter()
            .any(|scope| scope.conditions.contains_key(&key))
    }

    /// Emit a condition unless this scope or an enclosing one already has.
    fn once(&mut self, condition: &Condition) -> Result<(), Diagnostic> {
        if self.emitted(condition) {
            return Ok(());
        }
        let key = condition_identity(condition);
        self.scopes
            .last_mut()
            .expect("the leading scope")
            .conditions
            .insert(key, self.owner);
        self.open();
        self.condition(condition)
    }

    /// A thing's key and conditions, each once.
    fn emit_conditions(&mut self, thing: &Thing) -> Result<(), Diagnostic> {
        // A refinement in scope has its conditions where it was matched.
        if self.in_scope(thing) {
            return Ok(());
        }
        self.refined.insert(refinement(thing));
        let owner = self.thing(thing)?;
        if let Root::Matched {
            key: Some((attribute, value)),
            ..
        } = thing.root.as_ref()
            && self.keyed.insert(identity(thing))
        {
            self.open();
            let field = self.builder.field(owner, attribute.clone());
            let value = self.operand(value);
            self.builder.compare(
                QueryOperand::Binding { binding: field },
                ValueComparator::Equal,
                value?,
            );
        }
        let owner = std::mem::replace(&mut self.owner, identity(thing));
        let emitted = thing
            .conditions
            .iter()
            .try_for_each(|condition| self.once(condition));
        self.owner = owner;
        emitted
    }

    fn columns(
        &mut self,
        columns: &[Column],
    ) -> Result<(Vec<BindingId>, Vec<ResultColumn>), Diagnostic> {
        let mut bindings = Vec::with_capacity(columns.len());
        let mut shapes = Vec::with_capacity(columns.len());
        for column in columns {
            match column {
                Column::Model(thing) | Column::Optional(thing) => {
                    bindings.push(self.thing(thing)?);
                    shapes.push(ResultColumn::Model {
                        type_id: thing.type_id().clone(),
                        // Optional only where the plan matched it in a `try`.
                        optional: self.in_try.contains(&identity(thing)),
                    });
                }
                Column::Value(value) => {
                    bindings.push(self.binding(value)?);
                    // StepProgram fills value presence from the built output.
                    shapes.push(ResultColumn::Value { optional: false });
                }
                // Bound after the window, by `collect`.
                Column::Collect(thing) => {
                    bindings.push(BindingId::new(0).expect("zero is a valid binding"));
                    shapes.push(ResultColumn::Collect {
                        type_id: thing.type_id().clone(),
                    });
                }
            }
        }
        Ok((bindings, shapes))
    }

    /// Match each collected column's thing after the window, in a `try`
    /// of its own, with what only its conditions reach, then keep the
    /// row's columns with its members. Fills the collected `bindings`.
    fn collect(
        &mut self,
        columns: &[Column],
        bindings: &mut [BindingId],
        writes: bool,
    ) -> Result<(), Diagnostic> {
        if !columns
            .iter()
            .any(|column| matches!(column, Column::Collect(_)))
        {
            return Ok(());
        }
        let scope = || {
            Diagnostic::new(
                ErrorCode::QUERY_PLAN_STEP_COLLECT_SCOPE,
                "a collected thing is read only by its own column and joins only things its row keeps",
            )
        };
        if columns
            .iter()
            .all(|column| matches!(column, Column::Collect(_)))
        {
            return Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_STEP_COLLECT_SCOPE,
                "a collected column needs another column: its members belong to a row of the others",
            ));
        }
        // The writing query returns one list per column in a nested fetch.
        // Keep its member scopes separate from the answer's outer match.
        if writes {
            self.close_match();
            self.open();
        }
        // A value live here is the row's: every member compares with it.
        // One a member reads first is bound in that member's `try`, and
        // read afresh by the next, so no read lifts it out of the `try`s.
        let row_values: BTreeSet<usize> = self.handles.keys().copied().collect();
        let mut collected = BTreeSet::new();
        let mut members = Vec::new();
        for (index, column) in columns.iter().enumerate() {
            let Column::Collect(thing) = column else {
                continue;
            };
            // Collected twice, the thing would belong to two `try` blocks.
            if !collected.insert(identity(thing)) {
                return Err(scope());
            }
            let mut inner = Vec::new();
            self.mention(thing, &mut inner);
            self.settle(&mut inner, &|flatten, thing| {
                flatten.things.contains_key(&thing)
            });
            self.block(PlanBuilder::optional, false, Block::Try(identity(thing)))?;
            for other in &inner {
                if matches!(other.root.as_ref(), Root::Matched { .. }) {
                    self.emit_conditions(other)?;
                }
            }
            self.end();
            self.end_handles(|handle| !row_values.contains(&value_key(&handle.value)));
            bindings[index] = self.thing(thing)?;
            members.push(bindings[index]);
        }
        if writes {
            self.builder.collect_members(members);
            return Ok(());
        }
        let mut selected = bindings.to_vec();
        selected.sort();
        selected.dedup();
        self.builder.select(selected).distinct();
        Ok(())
    }
}

/// How many times a statement is recorded again to move handle bindings
/// out of their first read's block.
const HOIST_RUNS: usize = 4;

impl Step {
    /// Each literal the statement writes to a field: the written thing's
    /// type, the field and the value. A binding checks them against the
    /// fields before recording, as it checks a host value given for a
    /// field.
    #[must_use]
    pub fn written_literals(&self) -> Vec<(&TypeId, &OwnsFactId, &CanonicalValue)> {
        fn written<'a>(
            stage: &'a Stage,
            out: &mut Vec<(&'a TypeId, &'a OwnsFactId, &'a CanonicalValue)>,
        ) {
            let mut fields = |thing: &'a Thing, fields: &'a [(OwnsFactId, Value)]| {
                for (field, value) in fields {
                    if let ValueNode::Literal(literal) = value.0.as_ref() {
                        out.push((thing.type_id(), field, literal));
                    }
                }
            };
            match stage {
                Stage::Set(thing, values)
                | Stage::Create {
                    thing,
                    fields: values,
                    ..
                } => {
                    fields(thing, values);
                }
                Stage::CreateRows { thing, rows, .. } => {
                    rows.iter().for_each(|row| fields(thing, &row.fields));
                }
                Stage::Optional(stage) => written(stage, out),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for stage in &self.0.stages {
            written(stage, &mut out);
        }
        out
    }

    /// Record the statement into one builder.
    ///
    /// # Errors
    ///
    /// Refuses `first` or `one` before another step
    /// (`query_plan_step_narrowed_early`) or a thing used before the step
    /// that creates it (`query_plan_step_not_created`); plan validation runs
    /// when the recording is built.
    pub fn record(&self) -> Result<Recorded, Diagnostic> {
        self.record_with_limits(QueryLimits::CANONICAL)
    }

    /// [`Self::record`] under the query `limits` its plans are recorded and
    /// validated with.
    ///
    /// # Errors
    ///
    /// As [`Self::record`], and a plan past `limits`.
    pub fn record_with_limits(&self, limits: QueryLimits) -> Result<Recorded, Diagnostic> {
        let node = self.0.as_ref();
        // A reduce grouped by a thing answers its groups as rows, a thing
        // as its model: the reduce stage, then those rows as the answer.
        if let Shape::Reduce { reduce, .. } = &node.shape
            && reduce
                .groups
                .iter()
                .any(|group| matches!(group.0.as_ref(), ValueNode::Thing(_)))
        {
            let staged = self.staged();
            return Self(Arc::new(StepNode {
                stages: staged.0.stages.clone(),
                shape: staged.0.shape.clone(),
                narrow: node.narrow,
                crosses: staged.0.crosses.clone(),
                narrowed_early: node.narrowed_early,
                is_result: node.is_result,
                result_early: node.result_early,
                answer_select: None,
            }))
            .record_with_limits(limits);
        }
        if matches!(&node.shape, Shape::Rows(columns) if columns.is_empty()) {
            let code = ErrorCode::QUERY_PLAN_OUTPUT_LIMIT;
            return Err(Diagnostic::new(code, code.message()));
        }
        if let Some(recorded) = node.record_rows(limits)? {
            return Ok(recorded);
        }
        if node.stages.iter().enumerate().any(|(index, stage)| {
            matches!(stage, Stage::TieBreak)
                && !matches!(
                    index.checked_sub(1).map(|i| &node.stages[i]),
                    Some(Stage::Sort(_))
                )
        }) {
            let code = ErrorCode::QUERY_PLAN_STEP_TIE_BREAK_WITHOUT_SORT;
            return Err(Diagnostic::new(code, code.message()));
        }
        if node.narrowed_early {
            return Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_STEP_NARROWED_EARLY,
                "first and one narrow only the last step of a plan; use limit to narrow before another step",
            ));
        }
        if node.result_early {
            return Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_STEP_RESULT_EARLY,
                "an exists decides the result only as the last step of a plan",
            ));
        }
        let writes = node.stages.iter().any(Stage::writes);
        // An optional column matches its thing in a `try`; a created thing
        // is not matched, it is there.
        if let Shape::Rows(columns) = &node.shape
            && columns.iter().any(|column| {
                matches!(column, Column::Optional(thing)
                    if matches!(thing.root.as_ref(), Root::Created { .. }))
            })
        {
            return Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_STEP_OPTIONAL_CREATED,
                "an optional column's thing is matched; select a created thing as a model",
            ));
        }
        // The first recording logs where each handle is read; when one is
        // read outside the block its first read is in, the statement is
        // recorded again with that handle bound where every read sees it.
        // A binding moved out can move its thing out, and with it the
        // reads of that thing's conditions, so the log is checked again.
        // A binding moved out reads its thing first at the outer level, so
        // two runs settle every shape measured; a log still moving after
        // the bound would leave a handle two variables, so it is refused.
        // A count or exists reads no members, yet answers the rows the
        // members' reads bind their handles for: it binds each handle
        // where the rows statement does, whatever its own reads would
        // choose. Its reads are the rows' reads less the members', so
        // the rows' bindings cover every handle it reads in two places.
        let seed = match &node.shape {
            Shape::Count(columns, _) | Shape::Exists(columns)
                if columns
                    .iter()
                    .any(|column| matches!(column, Column::Collect(_))) =>
            {
                let rows = StepNode {
                    shape: Shape::Rows(columns.clone()),
                    ..node.clone()
                };
                rows.settle(writes, BTreeMap::new(), limits)
                    .map(|(_, hoisted)| hoisted)
                    .unwrap_or_default()
            }
            _ => BTreeMap::new(),
        };
        node.settle(writes, seed, limits)
            .map(|(recorded, _)| recorded)
    }
}

impl StepNode {
    /// Record the statement until its handles' bindings settle, starting
    /// from the bindings `seed` fixes; returns the recording and the
    /// settled bindings. A seeded binding is never replaced: the
    /// statement's own reads only add bindings for handles it lacks.
    fn settle(
        &self,
        writes: bool,
        seed: Hoists,
        limits: QueryLimits,
    ) -> Result<(Recorded, Hoists), Diagnostic> {
        let mut hoisted = seed.clone();
        for _ in 0..=HOIST_RUNS {
            let (recorded, reads) = self.lower(writes, hoisted.clone(), limits)?;
            let mut moved = false;
            for (key, hoist) in hoists(&reads) {
                let known = seed.contains_key(&key)
                    || hoisted.get(&key).is_some_and(|known: &Hoist| {
                        known.place == hoist.place && known.opens == hoist.opens
                    });
                if !known {
                    hoisted.insert(key, hoist);
                    moved = true;
                }
            }
            if !moved {
                return Ok((recorded, hoisted));
            }
        }
        Err(Diagnostic::new(
            ErrorCode::QUERY_PLAN_STEP_HANDLES_UNSETTLED,
            "the handles' bindings did not settle within the recording bound",
        ))
    }

    /// Record the statement once, binding the handles `hoists` moves out
    /// of their first read's block where it places them; returns the
    /// recording and every handle read it made.
    fn lower(
        &self,
        writes: bool,
        hoists: BTreeMap<(usize, usize), Hoist>,
        limits: QueryLimits,
    ) -> Result<(Recorded, Vec<Read>), Diagnostic> {
        let node = self;
        let mut flatten = Flatten::new(hoists, limits);
        flatten.declare_reads(node);
        // A literal write value is a `let` on a matched thing's row.
        let anchors: Vec<Thing> = std::iter::once(Reads::result(&node.shape))
            .chain(node.stages.iter().map(Reads::stage))
            .flat_map(|reads| reads.things)
            .filter(|thing| matches!(thing.root.as_ref(), Root::Matched { .. }))
            .collect();
        // The answer's things join where its `select` is written, else
        // after the last stage, but before the sorts just ahead of it: a
        // sort's key binding and the answer's match are both patterns on
        // the same rows, so the order they apply in gives the same rows,
        // and the sorts then order the answer's (a later match would not
        // keep their order).
        let mut answer = node.answer_select.unwrap_or(node.stages.len());
        while answer > 0
            && matches!(
                node.stages[answer - 1],
                Stage::Sort(_) | Stage::TieBreak | Stage::Match(_)
            )
        {
            answer -= 1;
        }
        // A sort written on the answering selection reads a column's cell
        // where its key is one.
        let answering = answering_select(node);
        let on_answer = |index: usize| answering.is_some_and(|select| select < index);
        let mut windowed = false;
        for (index, stage) in node.stages.iter().enumerate() {
            let (stage, optional) = match stage {
                Stage::Optional(write) => (write.as_ref(), true),
                stage => (stage, false),
            };
            if index == answer {
                // The mentions between the sorts join with the answer.
                let ahead: Vec<Thing> = node.stages[index..node.answer_select.unwrap_or(index)]
                    .iter()
                    .filter_map(|stage| match stage {
                        Stage::Match(things) => Some(things.iter().cloned()),
                        _ => None,
                    })
                    .flatten()
                    .collect();
                flatten.join(&ahead)?;
                // Only windows follow: every sort key on an optional
                // column's thing is read in its `try`.
                let keys: Vec<Value> = node.stages[index..]
                    .iter()
                    .filter_map(|stage| match stage {
                        Stage::Sort(terms) => Some(terms.iter().map(|(value, _)| value.clone())),
                        _ => None,
                    })
                    .flatten()
                    .collect();
                flatten.join_answer(node, &keys)?;
                // A collected column's members follow the window, which
                // bounds the rows: each value of the other columns is a
                // row before it.
                if let Shape::Rows(columns) = &node.shape
                    && columns.iter().any(|c| matches!(c, Column::Collect(_)))
                {
                    flatten.read_operands(&Reads::result(&node.shape))?;
                }
            }
            if node.answer_select == Some(index) {
                continue;
            }
            let mut things = flatten.write_inputs(stage);
            match stage {
                // A write step names the thing it writes before its write
                // (`item.set(..)` as a later step): an optional column's
                // thing stays as it is bound for that write, as below.
                Stage::Match(mentioned) => {
                    let write = node.stages[index + 1..]
                        .iter()
                        .find(|stage| !matches!(stage, Stage::Match(_)));
                    things.extend(
                        mentioned
                            .iter()
                            .filter(|thing| {
                                !write.is_some_and(|write| flatten.writes_as_bound(write, thing))
                            })
                            .cloned(),
                    );
                }
                Stage::Select(columns) => {
                    for column in columns {
                        match column {
                            Column::Model(thing) => things.push(thing.clone()),
                            // A field of an optional column's thing is read in
                            // that column's `try` below, as the answer reads it.
                            Column::Value(value) => {
                                let mut read = Vec::new();
                                flatten.unread_owners(value, &mut read);
                                things.extend(read.into_iter().filter(|owner| {
                                    !tried_in(columns, value, owner)
                                        || flatten.things.contains_key(&identity(owner))
                                }));
                            }
                            // Matched in its `try` below, or by the answer.
                            Column::Optional(_) | Column::Collect(_) => {}
                        }
                    }
                }
                // Its group things and the things its values read are
                // matched, required, before it. An optional column's thing
                // stays in its `try`: TypeQL groups by an absent variable.
                Stage::Reduce(reduce) => {
                    let mut reads = Reads::default();
                    reduce.reads(&mut reads);
                    for value in reads.values() {
                        flatten.unread_owners(value, &mut things);
                    }
                    reads
                        .things
                        .retain(|thing| !flatten.in_try.contains(&identity(thing)));
                    things.splice(0..0, reads.things);
                }
                Stage::Sort(terms) => {
                    for (value, _) in terms {
                        // A column's cell is read where the column is.
                        if on_answer(index) && cell_of(node.shape.columns(), value).is_some() {
                            continue;
                        }
                        let mut read = Vec::new();
                        flatten.unread_owners(value, &mut read);
                        // `distinct` keeps only the columns, so any other
                        // key reads a thing a column shows.
                        if on_answer(index)
                            && flatten.distinct_select.is_some()
                            && let Some(owner) = read
                                .iter()
                                .find(|owner| !flatten.things.contains_key(&identity(owner)))
                        {
                            return Err(Diagnostic::new(
                                ErrorCode::QUERY_PLAN_STEP_COLLECT_SCOPE,
                                format!(
                                    "with `distinct`, a sort key that is not a column reads only \
                                     things a model or optional column shows: select the {} as a \
                                     column, or sort by a column",
                                    flatten.thing_name(owner)
                                ),
                            ));
                        }
                        // An optional column's thing keeps its `try`.
                        things.extend(
                            read.into_iter().filter(|owner| {
                                !node.shape.optional_models().any(|t| t.same(owner))
                            }),
                        );
                    }
                }
                _ => {}
            }
            // A write reads an optional column's thing it writes as it is
            // bound, as TypeQL's write stage reads `$o`: plain, it is refused
            // as TypeDB refuses it (`REP252`); under
            // `optional(..)` it writes where the thing is present.
            let written = stage.written();
            // Filtered further, or read for a field the `select` did not
            // keep, that thing would be matched again after its `try`:
            // TypeQL reads `$o` in the write stage only as it is bound.
            let reads = flatten.write_reads(stage);
            if written.iter().any(|thing| {
                flatten.in_try.contains(&identity(thing))
                    && (flatten.refines(thing)
                        || reads.iter().any(|owner| identity(owner) == identity(thing)))
            }) {
                return Err(Diagnostic::new(
                    ErrorCode::QUERY_PLAN_WRITE_UNBOUND_TARGET,
                    "a write filters, or reads a field of, an optional column's thing it \
                     writes: put the filter in the optional column, or read the field as a \
                     value column of the select",
                ));
            }
            things.retain(|thing| !flatten.writes_as_bound(stage, thing));
            flatten.join(&things)?;
            if !matches!(stage, Stage::Match(_)) {
                flatten.end_conditions();
            }
            match stage {
                Stage::Match(_) => {}
                Stage::Select(columns) => {
                    // A select that is the statement's answer, followed
                    // only by `distinct` and windows written on it (and
                    // the mentions of its things they add), reads a field
                    // it keeps in a `try`, as the answer reads it: a row
                    // without the value keeps its place.
                    let answers = answering == Some(index);
                    let values: Vec<Value> = columns
                        .iter()
                        .filter_map(|column| match column {
                            Column::Value(value) if !requires(value) => Some(value.clone()),
                            _ => None,
                        })
                        .collect();
                    let mut selected = Vec::with_capacity(columns.len());
                    for column in columns {
                        match column {
                            Column::Model(thing) => selected.push(flatten.thing(thing)?),
                            Column::Optional(thing) => {
                                if !flatten.things.contains_key(&identity(thing)) {
                                    flatten.optional(thing, &values)?;
                                }
                                selected.push(flatten.thing(thing)?);
                            }
                            Column::Value(value) => {
                                // Its optional column's `try`, if that column
                                // comes after it.
                                for column in columns {
                                    if let Column::Optional(thing) = column
                                        && tried_in(columns, value, thing)
                                        && !flatten.things.contains_key(&identity(thing))
                                    {
                                        flatten.optional(thing, &values)?;
                                    }
                                }
                                if answers && !requires(value) {
                                    flatten.read_operand(value, FieldRead::Value)?;
                                }
                                selected.push(flatten.binding(value)?)
                            }
                            // Read after the answer's window: rows are the
                            // other columns'.
                            Column::Collect(_) => {}
                        }
                    }
                    if answers
                        && node.stages[index + 1..]
                            .iter()
                            .any(|stage| matches!(stage, Stage::Distinct))
                    {
                        let dropped: BTreeSet<usize> = flatten
                            .things
                            .iter()
                            .filter(|(_, binding)| !selected.contains(binding))
                            .map(|(thing, _)| *thing)
                            .collect();
                        flatten.answer_dropped = dropped
                            .iter()
                            .map(|thing| (*thing, flatten.things[thing]))
                            .collect();
                        // `distinct` merges rows equal on their columns, so
                        // what a collected column's members read from the
                        // row must be columns: each thing they join a model
                        // or optional column, each row value they compare
                        // with a value column. Then equal rows have equal
                        // lists. A count or exists, which reads no members,
                        // is refused with the rows. A sort after `distinct`
                        // binds, in the row the members read, a key that is
                        // no column and every value that key reads.
                        let mut later = BTreeSet::new();
                        for (key, _) in node.stages[index + 1..]
                            .iter()
                            .skip_while(|stage| !matches!(stage, Stage::Distinct))
                            .filter_map(|stage| match stage {
                                Stage::Sort(terms) => Some(terms),
                                _ => None,
                            })
                            .flatten()
                            .filter(|(key, _)| cell_of(columns, key).is_none())
                        {
                            read_keys(key, &mut later);
                        }
                        for column in columns {
                            let Column::Collect(thing) = column else {
                                continue;
                            };
                            let (joined, values) = flatten.members_join(thing, &later);
                            if values.iter().any(|value| {
                                flatten.handles.get(&value_key(value)).is_none_or(|handle| {
                                    matches!(handle.operand, QueryOperand::Binding { binding }
                                        if !selected.contains(&binding)
                                            && !flatten.constants.contains(&binding))
                                })
                            }) {
                                return Err(Diagnostic::new(
                                    ErrorCode::QUERY_PLAN_STEP_COLLECT_SCOPE,
                                    "with `distinct`, a collected column's members compare only \
                                     with row values a value column shows: select the value as \
                                     a column",
                                ));
                            }
                            if let Some(other) = joined.iter().find(|other| {
                                !other.same(thing) && dropped.contains(&identity(other))
                            }) {
                                return Err(Diagnostic::new(
                                    ErrorCode::QUERY_PLAN_STEP_COLLECT_SCOPE,
                                    format!(
                                        "with `distinct`, a collected column's members join \
                                         only things a model or optional column shows: select \
                                         the {} as a column",
                                        flatten.thing_name(other)
                                    ),
                                ));
                            }
                        }
                        flatten.distinct_select = Some(selected.clone());
                    }
                    flatten.builder.select(selected.clone());
                    flatten.drop_things("select", |binding| selected.contains(&binding));
                    flatten.end_handles(|handle| {
                        matches!(handle.operand, QueryOperand::Binding { binding }
                            if !selected.contains(&binding))
                    });
                }
                Stage::Distinct => {
                    // A key a sort bound since the answer's `select` is not
                    // a column: rows equal on the columns are merged.
                    if let (Some(select), Some(selected)) = (answering, &flatten.distinct_select)
                        && node.stages[select + 1..index].iter().any(|stage| {
                            matches!(stage, Stage::Sort(terms) if terms
                                .iter()
                                .any(|(key, _)| cell_of(node.shape.columns(), key).is_none()))
                        })
                    {
                        let selected = selected.clone();
                        flatten.builder.select(selected.clone());
                        flatten.end_handles(|handle| {
                            matches!(handle.operand, QueryOperand::Binding { binding }
                                if !selected.contains(&binding))
                        });
                    }
                    flatten.builder.distinct();
                }
                Stage::Sort(terms) => {
                    let columns = if on_answer(index) {
                        node.shape.columns()
                    } else {
                        &[]
                    };
                    flatten.sort(terms, columns)?
                }
                Stage::TieBreak => flatten.builder.tie_break(),
                Stage::Offset(rows) => {
                    flatten.builder.offset(*rows);
                }
                Stage::Limit(rows) => {
                    windowed = true;
                    flatten.builder.limit(*rows);
                }
                Stage::Set(thing, fields) => {
                    let owner = flatten.thing(thing)?;
                    let operands = flatten.bind_values(Some(thing), fields, &anchors)?;
                    for ((field, _), operand) in fields.iter().zip(operands) {
                        flatten.builder.push_set(Set::Field {
                            optional,
                            owner,
                            field: field.clone(),
                            operand,
                        });
                    }
                }
                Stage::Unset(thing, fields) => {
                    let owner = flatten.thing(thing)?;
                    for field in fields {
                        flatten.builder.push_delete(DeleteItem::Has {
                            optional,
                            owner,
                            field: field.clone(),
                        });
                    }
                }
                Stage::Delete(thing) => {
                    let binding = flatten.thing(thing)?;
                    flatten
                        .builder
                        .push_delete(DeleteItem::Thing { optional, binding });
                    flatten.deleted.push((identity(thing), binding));
                    flatten.drop_things("delete", |kept| kept != binding);
                }
                Stage::Create {
                    thing,
                    mode,
                    fields,
                    players,
                } => {
                    let operands = flatten.bind_values(None, fields, &anchors)?;
                    let players = players
                        .iter()
                        .map(|(role, player)| {
                            let may_be_absent = flatten.in_try.contains(&identity(player));
                            Ok((role.clone(), flatten.thing(player)?, may_be_absent))
                        })
                        .collect::<Result<Vec<_>, Diagnostic>>()?;
                    let binding = flatten.builder.new_thing(thing.type_id().clone(), *mode);
                    flatten.things.insert(identity(thing), binding);
                    flatten.scopes[0].things.push(identity(thing));
                    for ((field, _), operand) in fields.iter().zip(operands) {
                        // An optional insert attaches its fields after it,
                        // each in an optional item (TypeQL's `insert $n isa
                        // note; try { $n has low == $m; };`).
                        if optional {
                            flatten.builder.push_attach(AttachItem::Has {
                                optional,
                                owner: binding,
                                field: field.clone(),
                                operand,
                            });
                        } else {
                            flatten.builder.thing_field(binding, field.clone(), operand);
                        }
                    }
                    for (role, player, may_be_absent) in players {
                        // An optional insert attaches a player that may be
                        // absent after it, in an optional item (TypeQL's
                        // `insert $l isa line; try { $l links (order: $o); };`).
                        if optional && may_be_absent {
                            flatten.builder.push_attach(AttachItem::Links {
                                optional,
                                relation: binding,
                                role,
                                player,
                            });
                        } else {
                            flatten.builder.thing_player(binding, role, player);
                        }
                    }
                }
                Stage::Link {
                    relation,
                    role,
                    player,
                    unlink,
                } => {
                    let relation = flatten.thing(relation)?;
                    let player = flatten.thing(player)?;
                    let role = role.clone();
                    if *unlink {
                        flatten.builder.push_delete(DeleteItem::Links {
                            optional,
                            relation,
                            role,
                            player,
                        });
                    } else {
                        flatten.builder.push_attach(AttachItem::Links {
                            optional,
                            relation,
                            role,
                            player,
                        });
                    }
                }
                Stage::Reduce(reduce) => {
                    flatten.cross(&node.crosses);
                    flatten.reduce_stage(reduce)?
                }
                Stage::CreateRows { .. } => unreachable!("rows are a statement of their own"),
                Stage::Optional(_) => unreachable!("unwrapped above"),
            }
            if !matches!(stage, Stage::Match(_)) {
                flatten.close_match();
            }
        }
        if answer == node.stages.len() {
            flatten.join_answer(node, &[])?;
        }
        // A collected thing matched outside its column is read elsewhere.
        if let Shape::Rows(columns) = &node.shape
            && columns.iter().any(|column| {
                matches!(column, Column::Collect(thing)
                    if flatten.things.contains_key(&identity(thing)))
            })
        {
            return Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_STEP_COLLECT_SCOPE,
                "a collected thing is read only by its own column and joins only things its row keeps",
            ));
        }
        flatten.end_conditions();
        flatten.finish(node, writes, windowed)
    }
}

impl Flatten {
    fn finish(
        mut self,
        node: &StepNode,
        writes: bool,
        windowed: bool,
    ) -> Result<(Recorded, Vec<Read>), Diagnostic> {
        let narrow_rows = |narrow: Narrow| match narrow {
            Narrow::All => None,
            Narrow::First => Some(1),
            Narrow::One => Some(2),
        };
        let mut default_window = false;
        let (result, models) = match &node.shape {
            Shape::Rows(columns) => {
                match narrow_rows(node.narrow) {
                    Some(rows) => {
                        self.builder.step_limit(rows);
                    }
                    // A match that binds nothing yet, or constants
                    // alone, makes one row.
                    None if !windowed && !writes && self.binds_rows() => {
                        default_window = true;
                        self.builder.limit(DEFAULT_ROWS + 1);
                    }
                    None => {}
                }
                self.read_answer(&node.shape)?;
                self.builder.step_answer();
                let (bindings, shapes) = self.columns(columns)?;
                // A write's one model is fetched in place, its snapshot
                // before a delete; several are read back after the write,
                // so none may be a thing it deletes.
                let written = match columns.as_slice() {
                    [Column::Model(thing)] if writes => Some(Models::Written {
                        thing: bindings[0],
                        type_id: thing.type_id().clone(),
                    }),
                    _ => None,
                };
                if writes
                    && columns.iter().zip(&bindings).any(|(column, binding)| {
                        matches!(column, Column::Model(_) | Column::Optional(_))
                            && self.deleted.iter().any(|(_, deleted)| deleted == binding)
                    })
                {
                    return Err(Diagnostic::new(
                        ErrorCode::QUERY_PLAN_FETCH_NOT_LAST,
                        "a write's selected models are read after it, so none can be a thing it deletes",
                    ));
                }
                let mut bindings = bindings;
                self.collect(columns, &mut bindings, writes)?;
                if written.is_none() {
                    self.builder.returning(bindings);
                }
                let models = if let Some(written) = written {
                    written
                } else if shapes.iter().any(|shape| {
                    matches!(
                        shape,
                        ResultColumn::Model { .. } | ResultColumn::Collect { .. }
                    )
                }) {
                    Models::Columns
                } else {
                    Models::None
                };
                let result = match node.narrow {
                    Narrow::All => StepResult::Rows(shapes),
                    Narrow::First => StepResult::Optional(shapes),
                    Narrow::One => StepResult::One(shapes),
                };
                (result, models)
            }
            Shape::Written(thing) | Shape::Created(thing) => {
                if let Some(rows) = narrow_rows(node.narrow) {
                    self.builder.step_limit(rows);
                }
                // A deleted thing's answer is its snapshot.
                let binding = match self
                    .deleted
                    .iter()
                    .find(|(deleted, _)| *deleted == identity(thing))
                {
                    Some((_, binding)) => *binding,
                    None => self.thing(thing)?,
                };
                let column = vec![ResultColumn::Model {
                    type_id: thing.type_id().clone(),
                    optional: false,
                }];
                let result = match node.narrow {
                    Narrow::All => StepResult::Rows(column),
                    Narrow::First => StepResult::Optional(column),
                    Narrow::One => StepResult::One(column),
                };
                (
                    result,
                    Models::Written {
                        thing: binding,
                        type_id: thing.type_id().clone(),
                    },
                )
            }
            // A count or exists answers the rows the answer would: a scalar
            // column is read as for the rows, so each of its values is a row,
            // and the window counts those rows.
            Shape::Count(..) => {
                self.count_answer(&node.shape)?;
                self.builder.count();
                (StepResult::Count, Models::None)
            }
            // A write answers whether it ran on any row from its count.
            Shape::Exists(_) if writes => {
                self.count_answer(&node.shape)?;
                self.builder.count();
                (StepResult::Exists, Models::None)
            }
            Shape::Exists(_) => {
                self.count_answer(&node.shape)?;
                self.builder.exists();
                (StepResult::Exists, Models::None)
            }
            Shape::Reduce { reduce, .. } => {
                self.read_answer(&node.shape)?;
                let (groups, outputs) = self.reduce(reduce)?;
                // A reduce without groups answers one row over no rows,
                // which only TypeDB computes.
                if groups.is_empty() && self.nothing {
                    let code = ErrorCode::QUERY_PLAN_STEP_EMPTY_SET;
                    return Err(Diagnostic::new(code, code.message()));
                }
                // One row per group: `first` and `one` narrow them as a
                // `limit` after the reduce, which the window rules then
                // read as any other. Without groups there is one row.
                if !groups.is_empty()
                    && let Some(rows) = narrow_rows(node.narrow)
                {
                    self.builder.step_limit(rows);
                }
                let mut columns = groups.clone();
                columns.extend(outputs);
                self.builder.returning(columns);
                (
                    StepResult::Values {
                        groups: groups.len(),
                        reducers: reduce
                            .reducers
                            .iter()
                            .map(|(reducer, _)| *reducer)
                            .collect(),
                    },
                    Models::None,
                )
            }
        };
        Ok((
            Recorded {
                builder: self.builder,
                result,
                models,
                default_window,
                matches_nothing: self.nothing,
            },
            self.reads,
        ))
    }
}

/// The things and values a stage or the answer reads.
#[derive(Default)]
struct Reads {
    things: Vec<Thing>,
    values: Vec<(Value, FieldRead)>,
}

impl Reads {
    fn values(&self) -> impl Iterator<Item = &Value> {
        self.values.iter().map(|(value, _)| value)
    }

    fn columns(&mut self, columns: &[Column]) {
        for column in columns {
            match column {
                Column::Model(thing) | Column::Optional(thing) => self.things.push(thing.clone()),
                Column::Value(value) => self.values.push((value.clone(), FieldRead::Value)),
                Column::Collect(_) => {}
            }
        }
    }

    fn result(shape: &Shape) -> Self {
        let mut reads = Self::default();
        match shape {
            Shape::Written(thing) | Shape::Created(thing) => reads.things.push(thing.clone()),
            Shape::Rows(cols) | Shape::Count(cols, _) | Shape::Exists(cols) => reads.columns(cols),
            Shape::Reduce { columns, reduce } => {
                let mut own = Reads::default();
                reduce.reads(&mut own);
                reads.things.extend(own.things);
                reads.values.extend(
                    own.values
                        .iter()
                        .filter(|(_, usage)| *usage == FieldRead::GroupKey)
                        .cloned(),
                );
                reads.columns(columns);
                reads.values.extend(
                    own.values
                        .into_iter()
                        .filter(|(_, usage)| *usage != FieldRead::GroupKey),
                );
            }
        }
        reads
    }

    fn fields(&mut self, fields: &[(OwnsFactId, Value)]) {
        for (_, value) in fields {
            self.values.push((value.clone(), FieldRead::Value));
        }
    }

    fn stage(stage: &Stage) -> Self {
        let mut reads = Self::default();
        match stage {
            Stage::Optional(write) => return Self::stage(write),
            Stage::Sort(terms) => reads.values.extend(
                terms
                    .iter()
                    .map(|(value, _)| (value.clone(), FieldRead::Value)),
            ),
            Stage::Set(thing, fields) => {
                reads.things.push(thing.clone());
                reads.fields(fields);
            }
            Stage::Unset(thing, _) | Stage::Delete(thing) => reads.things.push(thing.clone()),
            Stage::Create {
                fields, players, ..
            } => {
                reads.fields(fields);
                reads
                    .things
                    .extend(players.iter().map(|(_, thing)| thing.clone()));
            }
            Stage::Link {
                relation, player, ..
            } => reads.things.extend([relation.clone(), player.clone()]),
            // A selected value is bound in the match, as a write's input.
            Stage::Select(columns) => {
                reads
                    .values
                    .extend(columns.iter().filter_map(|column| match column {
                        Column::Value(value) => Some((value.clone(), FieldRead::Value)),
                        _ => None,
                    }))
            }
            Stage::Reduce(reduce) => reduce.reads(&mut reads),
            Stage::Match(_)
            | Stage::Distinct
            | Stage::TieBreak
            | Stage::Limit(_)
            | Stage::Offset(_) => {}
            Stage::CreateRows { .. } => unreachable!("standalone rows"),
        }
        reads
    }
}

impl Stage {
    /// The things a write writes: its target, a link's relation and
    /// player, an insert's or a put's players. The one list of them: the
    /// lowering matches a write's inputs from it.
    fn written(&self) -> Vec<&Thing> {
        match self {
            Stage::Set(thing, _) | Stage::Unset(thing, _) | Stage::Delete(thing) => vec![thing],
            Stage::Link {
                relation, player, ..
            } => vec![relation, player],
            Stage::Create { players, .. } => players.iter().map(|(_, player)| player).collect(),
            _ => vec![],
        }
    }

    fn writes(&self) -> bool {
        !matches!(
            self,
            Stage::Match(_)
                | Stage::Select(_)
                | Stage::Distinct
                | Stage::Sort(_)
                | Stage::TieBreak
                | Stage::Limit(_)
                | Stage::Offset(_)
                | Stage::Reduce(_)
        )
    }
}

impl Flatten {
    /// Declare every field the stages and the answer read, for the
    /// builder's ownership checks.
    fn declare_reads(&mut self, node: &StepNode) {
        let reads = std::iter::once(Reads::result(&node.shape)).chain(
            node.stages
                .iter()
                .enumerate()
                .filter(|(index, _)| node.answer_select != Some(*index))
                .map(|(_, stage)| Reads::stage(stage)),
        );
        for read in reads {
            for value in read.values() {
                let builder = &mut self.builder;
                visit_owners(value, &mut |thing, attribute| {
                    if let Some(attribute) = attribute {
                        let subtypes = matches!(
                            thing.root.as_ref(),
                            Root::Matched { subtypes: true, .. }
                                | Root::Created { subtypes: true, .. }
                        );
                        builder.step_field(
                            OwnsFactId::new(thing.type_id().clone(), attribute.clone())
                                .expect("thing owner"),
                            subtypes,
                        );
                    }
                });
            }
        }
    }

    /// Bind a write's values in the match before it: a field with `has`,
    /// so a row whose thing lacks it drops out, a computed value with
    /// `let`. A literal is a `let` on a matched thing's row while that
    /// match is open, else written as it is.
    fn bind_values(
        &mut self,
        owner: Option<&Thing>,
        fields: &[(OwnsFactId, Value)],
        anchors: &[Thing],
    ) -> Result<Vec<QueryOperand>, Diagnostic> {
        // Literals first, then the fields and computed values.
        let mut operands = vec![None; fields.len()];
        for (index, (field, value)) in fields.iter().enumerate() {
            let ValueNode::Literal(literal) = value.0.as_ref() else {
                continue;
            };
            let operand = if let Some(operand) = self.reuse(value) {
                operand
            } else {
                let bound = |thing: &&Thing| self.things.contains_key(&identity(thing));
                let site = owner
                    .filter(|thing| matches!(thing.root.as_ref(), Root::Matched { .. }))
                    .filter(bound)
                    .or_else(|| anchors.iter().find(bound))
                    .cloned();
                // TypeDB evaluates no expression over a vector (CEX21), so
                // a vector is written as it is, not through a `let`.
                let vector = matches!(literal, CanonicalValue::Vector(_));
                match site {
                    Some(site) if !self.closed && !vector => {
                        let site =
                            Site::new(self.thing(&site)?, field.attribute().label().as_str());
                        let binding = self.builder.let_value(
                            site,
                            Expr::Operand(QueryOperand::Literal {
                                value: literal.clone(),
                            }),
                        );
                        let operand = QueryOperand::Binding { binding };
                        self.keep(value, operand.clone());
                        operand
                    }
                    _ => QueryOperand::Literal {
                        value: literal.clone(),
                    },
                }
            };
            operands[index] = Some(operand);
        }
        for ((_, value), operand) in fields.iter().zip(&mut operands) {
            if operand.is_none() {
                *operand = Some(self.operand(value)?);
            }
        }
        Ok(operands.into_iter().flatten().collect())
    }

    /// Match `things` where a stage mentions them: those not in scope, and
    /// refinements whose conditions are new, with what they read.
    fn join(&mut self, things: &[Thing]) -> Result<(), Diagnostic> {
        let mut pending = Vec::new();
        for thing in things {
            self.mention(thing, &mut pending);
        }
        self.settle(&mut pending, &|_, _| false);
        self.emit(&pending)
    }

    fn emit(&mut self, pending: &[Thing]) -> Result<(), Diagnostic> {
        // A dropped thing this match names again is matched afresh: every
        // read in the match of a handle that reads it is read on the new
        // thing, whatever order the conditions are written in.
        if self.depth() == 0 {
            let named: Vec<&Thing> = pending
                .iter()
                .filter(|thing| !self.things.contains_key(&identity(thing)))
                .collect();
            self.afresh(&named);
        }
        for thing in pending {
            // An optional column's thing that a later step names is
            // required there, as a later TypeQL `match` of it is.
            if let Root::Matched {
                type_id, subtypes, ..
            } = thing.root.as_ref()
                && self.depth() == 0
                && self.in_try.remove(&identity(thing))
            {
                let binding = self.things[&identity(thing)];
                self.open();
                self.builder.isa(binding, type_id.clone(), *subtypes);
            }
            let created = matches!(thing.root.as_ref(), Root::Created { .. });
            if !created || self.things.contains_key(&identity(thing)) {
                self.emit_conditions(thing)?;
            } else if !thing.conditions.is_empty() {
                // A created thing is declared by its step and is not matched.
                return Err(Diagnostic::new(
                    ErrorCode::QUERY_PLAN_STEP_NOT_CREATED,
                    "a step uses a thing before the step that inserts or puts it",
                ));
            }
        }
        Ok(())
    }

    /// Match the answer's things, its optional columns in their `try`
    /// blocks with the sort `keys` that read them, and its crosses.
    fn join_answer(&mut self, node: &StepNode, keys: &[Value]) -> Result<(), Diagnostic> {
        let mut optional: Vec<Thing> = node.shape.optional_models().cloned().collect();
        let mut things: Vec<Thing> = result_things(&node.stages, &node.shape);
        let reads = Reads::result(&node.shape);
        // A group thing of an optional column stays in its `try`, as an
        // optional value read only by the answer does.
        if let Shape::Reduce { reduce, .. } = &node.shape {
            let mut own = Reads::default();
            reduce.reads(&mut own);
            things.extend(
                own.things
                    .into_iter()
                    .filter(|owner| !optional.iter().any(|thing| thing.same(owner))),
            );
        }
        for value in reads.values() {
            let mut read = Vec::new();
            self.unread_owners(value, &mut read);
            things.extend(
                read.into_iter()
                    .filter(|owner| !optional.iter().any(|thing| thing.same(owner))),
            );
        }
        let mut pending = Vec::new();
        for thing in &things {
            self.mention(thing, &mut pending);
        }
        self.settle(&mut pending, &|_, _| false);
        // An optional column refining a thing the plan matches is that
        // thing, required, with its conditions.
        let joining: Vec<Thing> = optional
            .iter()
            .filter(|thing| {
                (self.things.contains_key(&identity(thing))
                    && !self.in_try.contains(&identity(thing)))
                    || pending.iter().any(|seen| seen.same(thing))
            })
            .cloned()
            .collect();
        if !joining.is_empty() {
            pending.extend(joining);
            self.settle(&mut pending, &|_, _| false);
        }
        self.emit(&pending)?;
        // An optional column's thing, and what only its conditions mention,
        // sit in its `try`; refinements of things matched outside keep
        // their conditions outside, and a thing the plan also requires is
        // required.
        optional.retain(|thing| !self.things.contains_key(&identity(thing)));
        for thing in &optional {
            self.optional(thing, keys)?;
        }
        // A required value filters the rows the answer holds: its `let` is
        // in the match before the window, so a window, count or exists of
        // the answer is over the rows it answers.
        for column in node.shape.columns() {
            if let Column::Value(value) = column
                && requires(value)
            {
                self.binding(value)?;
            }
        }
        // Constants alone are bound where the answer joins: the window,
        // count or exists after them runs on the one row their `let` makes,
        // or on none when a schema function there returns nothing.
        if self.things.is_empty() && self.handles.is_empty() {
            for column in node.shape.columns() {
                if let Column::Value(value) = column {
                    let mut read = Vec::new();
                    owners(value, &mut read);
                    if read.is_empty() {
                        self.binding(value)?;
                    }
                }
            }
        }
        self.cross(&node.crosses);
        Ok(())
    }

    /// A cross's things are its step's columns: once both are matched,
    /// before a reduce stage or the answer, the pair is a row.
    fn cross(&mut self, crosses: &[(Thing, Thing)]) {
        for (left, right) in crosses {
            if let (Some(left), Some(right)) = (
                self.things.get(&identity(left)).copied(),
                self.things.get(&identity(right)).copied(),
            ) && self.crossed.insert((left, right))
            {
                self.builder.cross(left, right);
            }
        }
    }

    /// Match an optional column's `thing` in a `try`, with what only its
    /// conditions mention and the sort `keys` that read it.
    fn optional(&mut self, thing: &Thing, keys: &[Value]) -> Result<(), Diagnostic> {
        let mut inner = Vec::new();
        self.mention(thing, &mut inner);
        self.settle(&mut inner, &|flatten, thing| {
            flatten.things.contains_key(&thing)
        });
        for other in &inner {
            if !other.same(thing) && self.things.contains_key(&identity(other)) {
                self.emit_conditions(other)?;
            }
        }
        self.block(PlanBuilder::optional, false, Block::Try(identity(thing)))?;
        for other in &inner {
            if matches!(other.root.as_ref(), Root::Matched { .. }) {
                self.emit_conditions(other)?;
            }
        }
        for value in keys {
            let mut read = Vec::new();
            owners(value, &mut read);
            if read.iter().any(|owner| owner.same(thing)) {
                self.read_operand(value, FieldRead::Value)?;
            }
        }
        self.end();
        self.in_try.insert(identity(thing));
        Ok(())
    }

    fn read_operand(
        &mut self,
        value: &Value,
        usage: FieldRead,
    ) -> Result<QueryOperand, Diagnostic> {
        if let Some(operand) = self.reuse(value) {
            return Ok(operand);
        }
        if usage == FieldRead::GroupKey
            || matches!(
                value.0.as_ref(),
                ValueNode::Literal(_)
                    | ValueNode::Field { optional: true, .. }
                    | ValueNode::Required(_)
            )
        {
            return self.operand(value);
        }
        self.nested(PlanBuilder::optional, true);
        let operand = self.operand(value)?;
        self.end();
        if self.depth() == 0 {
            self.builder.step_read();
        }
        self.keep(value, operand.clone());
        Ok(operand)
    }

    /// A field read in a `try` of its own: the row keeps its place when the
    /// thing lacks it.
    fn optional_field(&mut self, owner: BindingId, attribute: &AttributeId) -> BindingId {
        self.nested(PlanBuilder::optional, true);
        let binding = self.builder.field(owner, attribute.clone());
        self.end();
        binding
    }

    /// A sort key is bound in the match where the sort is written, as a
    /// condition's value is: a row without it is not a row after the sort.
    /// A key an optional column's `try` already read stays optional, and a
    /// key of an optional column's thing read after that `try` closed is
    /// read as [`Thing::optional_field`]. A key that is one of the answer's
    /// `columns` (a sort written on the selection) sorts by that column's
    /// cell, read as the answer reads it: the sort adds and drops no row.
    fn sort(
        &mut self,
        terms: &[(Value, OrderDirection)],
        columns: &[Column],
    ) -> Result<(), Diagnostic> {
        let mut keys = Vec::with_capacity(terms.len());
        for (value, direction) in terms {
            let cell = cell_of(columns, value);
            let operand = match (self.reuse(value), value.0.as_ref()) {
                (Some(operand), _) => operand,
                (None, _) if cell.is_some_and(|cell| self.live(cell)) => {
                    let operand = self.read_operand(cell.expect("a cell"), FieldRead::Value)?;
                    self.keep(value, operand.clone());
                    operand
                }
                (
                    None,
                    ValueNode::Field {
                        thing, attribute, ..
                    },
                ) if self.in_try.contains(&identity(thing)) => {
                    let owner = self.thing(thing)?;
                    self.open();
                    let operand = QueryOperand::Binding {
                        binding: self.optional_field(owner, attribute),
                    };
                    self.keep(value, operand.clone());
                    self.log(value);
                    operand
                }
                (None, _) => match cell {
                    Some(cell) => {
                        let operand = self.read_operand(cell, FieldRead::Value)?;
                        self.keep(value, operand.clone());
                        operand
                    }
                    None => self.operand(value)?,
                },
            };
            let key = self.bind_operand(value, operand);
            keys.push(OrderTerm::new(key, *direction));
        }
        self.builder.sort(keys);
        Ok(())
    }

    /// Record `reduce` over the bindings in scope: its groups' bindings
    /// and its outputs'.
    fn reduce(&mut self, reduce: &Reduce) -> Result<(Vec<BindingId>, Vec<BindingId>), Diagnostic> {
        let groups = reduce
            .groups
            .iter()
            .map(|group| match group.0.as_ref() {
                ValueNode::Thing(thing) => self.thing(thing),
                _ => self.binding(group),
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        let inputs = reduce
            .reducers
            .iter()
            .map(|(reducer, value)| {
                let input = match value {
                    Some(value) => Some(self.binding(value)?),
                    None => None,
                };
                Ok((*reducer, input))
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        let outputs = self.builder.reduce(groups.clone(), &inputs);
        Ok((groups, outputs))
    }

    /// A reduce stage: its group keys are read as a stage reads, its input
    /// fields in a `try` each. After it only its groups
    /// and outputs are in scope, as in TypeQL: every other handle ends, and
    /// each output is a live handle bound to its variable.
    fn reduce_stage(&mut self, reduce: &Reduce) -> Result<(), Diagnostic> {
        let mut reads = Reads::default();
        reduce.reads(&mut reads);
        self.read_operands(&reads)?;
        let (groups, outputs) = self.reduce(reduce)?;
        self.drop_things("reduce", |binding| groups.contains(&binding));
        self.end_handles(|handle| {
            !matches!(handle.operand, QueryOperand::Binding { binding }
                if groups.contains(&binding))
        });
        for (output, binding) in reduce.outputs.iter().zip(outputs) {
            self.keep(output, QueryOperand::Binding { binding });
        }
        Ok(())
    }

    fn read_answer(&mut self, shape: &Shape) -> Result<(), Diagnostic> {
        let reads = Reads::result(shape);
        if reads.values.is_empty()
            && !matches!(shape, Shape::Rows(cols) if cols.iter().any(|c| matches!(c, Column::Collect(_))))
        {
            return Ok(());
        }
        // A value bound in scope is that binding; any other is read in a
        // new match after the window, or in the leading match when nothing
        // is matched yet.
        if !self.things.is_empty() || !self.handles.is_empty() {
            self.close_match();
        }
        self.read_operands(&reads)
    }

    /// The answer's columns read for a count or exists, as for its rows.
    fn count_answer(&mut self, shape: &Shape) -> Result<(), Diagnostic> {
        self.read_answer(shape)?;
        if !Reads::result(shape).values.is_empty() {
            self.builder.step_answer();
        }
        Ok(())
    }

    fn read_operands(&mut self, reads: &Reads) -> Result<(), Diagnostic> {
        // Two fresh reads of one field for the same reduce would match
        // every pair of its values. Keep existing variables independent.
        let mut inputs = BTreeMap::<_, QueryOperand>::new();
        for (value, usage) in &reads.values {
            if *usage == FieldRead::ReducerInput
                && let ValueNode::Field {
                    thing, attribute, ..
                } = value.0.as_ref()
                && !self.live(value)
            {
                let key = (identity(thing), attribute);
                if let Some(operand) = inputs.get(&key) {
                    self.keep(value, operand.clone());
                } else {
                    inputs.insert(key, self.read_operand(value, *usage)?);
                }
            } else {
                self.read_operand(value, *usage)?;
            }
        }
        Ok(())
    }
}
