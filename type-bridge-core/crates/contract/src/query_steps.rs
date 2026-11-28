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
//! one variable. Every matched thing a plan mentions is declared once, in
//! the leading match, just before its own conditions, in the order the
//! plan first mentions it (its stages in order, then its result); steps
//! become stages in plan order. So a plan's bytes follow from its steps,
//! not from the order its values were made in. A read keeps one row per distinct tuple of what it returns, sorts
//! by and reduces (with the things those values read), as typed reads do;
//! write stages run once per matched row, as in TypeQL.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;
use std::sync::Arc;

use crate::diagnostic::Diagnostic;
use crate::error_code::ErrorCode;
use crate::id::{AttributeId, FunctionId, RoleId, TypeId};
use crate::migration_assertion::{BindingId, ValueComparator};
use crate::query_plan::{
    ArithOp, Builtin, Expr, OrderDirection, OrderTerm, PlanBuilder, QueryOperand, Reducer, Site,
};
use crate::schema::OwnsFactId;
use crate::value::CanonicalValue;

#[derive(Debug)]
enum Root {
    Matched {
        type_id: TypeId,
        subtypes: bool,
        key: Option<(AttributeId, Value)>,
    },
    Created {
        type_id: TypeId,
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

    /// The thing whose key attribute `key` equals `value`: at most one.
    /// Generated code names the type's key attribute.
    #[must_use]
    pub fn get(type_id: TypeId, key: AttributeId, value: Value) -> Self {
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
            Root::Matched { type_id, .. } | Root::Created { type_id } => type_id,
        }
    }

    /// Whether two values name the same variable.
    #[must_use]
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.root, &other.root)
    }

    /// The value of the thing's `attribute`.
    #[must_use]
    pub fn field(&self, attribute: AttributeId) -> Value {
        Value(Arc::new(ValueNode::Field {
            thing: self.clone(),
            attribute,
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

    /// `thing` itself, for a schema function that takes a thing: valid
    /// only among [`Value::function`]'s arguments
    /// (`query_plan_step_thing_value` elsewhere).
    #[must_use]
    pub fn thing(thing: &Thing) -> Self {
        Self(Arc::new(ValueNode::Thing(thing.clone())))
    }

    /// The scalar a schema function returns for `args`.
    #[must_use]
    pub fn function(function: FunctionId, args: Vec<Value>) -> Self {
        Self(Arc::new(ValueNode::Function { function, args }))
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

    /// At least one condition holds.
    #[must_use]
    pub fn any(conditions: Vec<Condition>) -> Self {
        Self(Arc::new(ConditionNode::Any(conditions)))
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
    /// rows: a window, `first`, `one` and `count` count the rows of the
    /// other columns. The thing, and what only its conditions reach, is
    /// read by this column alone.
    Collect(Thing),
}

#[derive(Clone, Debug)]
enum Stage {
    Sort(Vec<(Value, OrderDirection)>),
    Offset(u64),
    Limit(u64),
    Set(Thing, Vec<(OwnsFactId, Value)>),
    Unset(Thing, Vec<OwnsFactId>),
    Delete(Thing),
    Create {
        thing: Thing,
        put: bool,
        fields: Vec<(OwnsFactId, Value)>,
        players: Vec<(RoleId, Thing)>,
    },
    Link {
        relation: Thing,
        role: RoleId,
        player: Thing,
        unlink: bool,
    },
    /// One thing per row of literal fields; a statement of its own.
    CreateRows {
        thing: Thing,
        put: bool,
        rows: Vec<Vec<(OwnsFactId, Value)>>,
    },
}

#[derive(Clone, Debug)]
enum Shape {
    Rows(Vec<Column>),
    Written(Thing),
    Created(Thing),
    Count(Vec<Column>),
    Exists(Vec<Column>),
    Reduce {
        /// What the reduced step returned: each of its rows is counted.
        columns: Vec<Column>,
        groups: Vec<Value>,
        reducers: Vec<(Reducer, Option<Value>)>,
    },
}

/// How a result's rows are narrowed: all of them, at most one, or exactly
/// one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Narrow {
    All,
    First,
    One,
}

#[derive(Debug)]
struct StepNode {
    stages: Vec<Stage>,
    shape: Shape,
    narrow: Narrow,
    crosses: Vec<(Thing, Thing)>,
    /// The things earlier and parent steps' results read: a later step
    /// replaces the result, but they still filter the rows.
    mentions: Vec<Thing>,
    /// A `first` or `one` that another step follows: refused, since the
    /// narrowing would be lost.
    narrowed_early: bool,
    /// The step is a result (a count, exists, reduce or select), and one
    /// that another step follows: refused, since only the last step
    /// decides the result.
    is_result: bool,
    result_early: bool,
}

/// The things a result reads; an optional column does not filter.
fn shape_things(shape: &Shape) -> Vec<Thing> {
    let mut things = Vec::new();
    match shape {
        Shape::Rows(columns) | Shape::Count(columns) | Shape::Exists(columns) => {
            // A value reading an optional column's thing keeps it optional.
            let optional: Vec<usize> = columns
                .iter()
                .filter_map(|column| match column {
                    Column::Optional(thing) => Some(identity(thing)),
                    _ => None,
                })
                .collect();
            for column in columns {
                match column {
                    Column::Model(thing) => things.push(thing.clone()),
                    Column::Value(value) => {
                        let mut read = Vec::new();
                        owners(value, &mut read);
                        things.extend(
                            read.into_iter()
                                .filter(|thing| !optional.contains(&identity(thing))),
                        );
                    }
                    Column::Optional(_) | Column::Collect(_) => {}
                }
            }
        }
        Shape::Written(thing) | Shape::Created(thing) => things.push(thing.clone()),
        Shape::Reduce {
            columns,
            groups,
            reducers,
        } => {
            things.extend(shape_things(&Shape::Rows(columns.clone())));
            for value in groups
                .iter()
                .chain(reducers.iter().filter_map(|(_, value)| value.as_ref()))
            {
                owners(value, &mut things);
            }
        }
    }
    things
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
            mentions: vec![],
            narrowed_early: false,
            is_result: false,
            result_early: false,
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

    fn narrowed(&self, stage: Option<Stage>, shape: Shape, narrow: Narrow) -> Self {
        let mut stages = self.0.stages.clone();
        stages.extend(stage);
        let mut mentions = self.0.mentions.clone();
        mentions.extend(shape_things(&self.0.shape));
        Self(Arc::new(StepNode {
            stages,
            shape,
            narrow,
            crosses: self.0.crosses.clone(),
            mentions,
            narrowed_early: self.0.narrowed_early || self.0.narrow != Narrow::All,
            is_result: self.0.is_result,
            result_early: self.0.result_early,
        }))
    }

    /// Order the rows.
    #[must_use]
    pub fn sort(&self, terms: Vec<(Value, OrderDirection)>) -> Self {
        self.then(Some(Stage::Sort(terms)), self.0.shape.clone())
    }

    /// Skip `rows` rows.
    #[must_use]
    pub fn offset(&self, rows: u64) -> Self {
        self.then(Some(Stage::Offset(rows)), self.0.shape.clone())
    }

    /// Keep at most `rows` rows.
    #[must_use]
    pub fn limit(&self, rows: u64) -> Self {
        self.then(Some(Stage::Limit(rows)), self.0.shape.clone())
    }

    /// Write `fields` on `thing` once per row; the plan answers the models
    /// it wrote.
    #[must_use]
    pub fn set(&self, thing: &Thing, fields: Vec<(OwnsFactId, Value)>) -> Self {
        self.replaced(
            Some(Stage::Set(thing.clone(), fields)),
            Shape::Written(thing.clone()),
            false,
        )
    }

    /// Remove `fields` from `thing` once per row; the plan answers the
    /// models it wrote.
    #[must_use]
    pub fn unset(&self, thing: &Thing, fields: Vec<OwnsFactId>) -> Self {
        self.replaced(
            Some(Stage::Unset(thing.clone(), fields)),
            Shape::Written(thing.clone()),
            false,
        )
    }

    /// Delete `thing` once per row; the plan answers the deleted models.
    #[must_use]
    pub fn delete(&self, thing: &Thing) -> Self {
        self.replaced(
            Some(Stage::Delete(thing.clone())),
            Shape::Written(thing.clone()),
            false,
        )
    }

    /// Link (or unlink) `player` in `relation`'s `role` once per row.
    #[must_use]
    pub fn link(&self, relation: &Thing, role: RoleId, player: &Thing, unlink: bool) -> Self {
        self.replaced(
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

    /// The number of rows: matched by a read, or written by a write (which
    /// then reads nothing back).
    #[must_use]
    pub fn count(&self) -> Self {
        self.replaced(None, Shape::Count(self.columns()), true)
    }

    /// Whether a read matches any row.
    #[must_use]
    pub fn exists(&self) -> Self {
        self.replaced(None, Shape::Exists(self.columns()), true)
    }

    /// Reduce the rows: one row without `groups`, one per group with them.
    #[must_use]
    pub fn reduce(&self, groups: Vec<Value>, reducers: Vec<(Reducer, Option<Value>)>) -> Self {
        self.replaced(
            None,
            Shape::Reduce {
                columns: self.columns(),
                groups,
                reducers,
            },
            true,
        )
    }

    fn columns(&self) -> Vec<Column> {
        match &self.0.shape {
            Shape::Rows(columns) | Shape::Count(columns) | Shape::Exists(columns) => {
                columns.clone()
            }
            Shape::Written(thing) | Shape::Created(thing) => {
                vec![Column::Model(thing.clone())]
            }
            Shape::Reduce { .. } => vec![],
        }
    }
}

/// Insert a thing of `type_id` once per distinct match of what it reads;
/// returns the step and the thing it creates. An insert that reads no
/// matched thing runs at most once. A plan ending here answers one model
/// when it matches nothing, at most one when the insert reads no matched
/// thing, else a row per match.
#[must_use]
pub fn insert(
    type_id: TypeId,
    fields: Vec<(OwnsFactId, Value)>,
    players: Vec<(RoleId, Thing)>,
) -> (Step, Thing) {
    create(type_id, false, fields, players)
}

/// Insert a thing of `type_id` unless an equal one exists (TypeQL `put`).
#[must_use]
pub fn put(
    type_id: TypeId,
    fields: Vec<(OwnsFactId, Value)>,
    players: Vec<(RoleId, Thing)>,
) -> (Step, Thing) {
    create(type_id, true, fields, players)
}

/// Insert one thing of `type_id` per row of literal fields, answering
/// their models in row order. A statement of its own: joined with another
/// step it is refused (`query_plan_step_rows_alone`), as is a field that
/// is not a literal (`query_plan_step_rows_literal`). Rows of one field
/// shape share a statement, at most 4096 rows a statement.
#[must_use]
pub fn insert_many(type_id: TypeId, rows: Vec<Vec<(OwnsFactId, Value)>>) -> Step {
    create_rows(type_id, false, rows)
}

/// [`insert_many`] as TypeQL `put`: each row's thing unless an equal one
/// exists.
#[must_use]
pub fn put_many(type_id: TypeId, rows: Vec<Vec<(OwnsFactId, Value)>>) -> Step {
    create_rows(type_id, true, rows)
}

fn create_rows(type_id: TypeId, put: bool, rows: Vec<Vec<(OwnsFactId, Value)>>) -> Step {
    let thing = Thing {
        root: Arc::new(Root::Created { type_id }),
        conditions: Arc::from([]),
    };
    Step::new(
        vec![Stage::CreateRows {
            thing: thing.clone(),
            put,
            rows,
        }],
        Shape::Created(thing),
    )
}

fn create(
    type_id: TypeId,
    put: bool,
    fields: Vec<(OwnsFactId, Value)>,
    players: Vec<(RoleId, Thing)>,
) -> (Step, Thing) {
    let thing = Thing {
        root: Arc::new(Root::Created { type_id }),
        conditions: Arc::from([]),
    };
    let step = Step::new(
        vec![Stage::Create {
            thing: thing.clone(),
            put,
            fields,
            players,
        }],
        Shape::Created(thing.clone()),
    );
    (step, thing)
}

/// Select `columns` as the result: one tuple per row.
#[must_use]
pub fn select(columns: Vec<Column>) -> Step {
    let mut step = Step::new(vec![], Shape::Rows(columns));
    Arc::get_mut(&mut step.0).expect("a fresh step").is_result = true;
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
        mentions: vec![],
        narrowed_early: false,
        is_result: false,
        result_early: false,
    }))
}

/// Join `steps` into one statement: their stages run in order, and the
/// last step is the result.
#[must_use]
pub fn plan(steps: &[Step]) -> Step {
    let mut stages = Vec::new();
    let mut crosses = Vec::new();
    let mut mentions = Vec::new();
    let mut narrowed_early = false;
    let mut result_early = false;
    for (index, step) in steps.iter().enumerate() {
        stages.extend(step.0.stages.iter().cloned());
        crosses.extend(step.0.crosses.iter().cloned());
        mentions.extend(step.0.mentions.iter().cloned());
        narrowed_early |= step.0.narrowed_early;
        result_early |= step.0.result_early;
        if index + 1 < steps.len() {
            mentions.extend(shape_things(&step.0.shape));
            narrowed_early |= step.0.narrow != Narrow::All;
            result_early |= step.0.is_result;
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
        mentions,
        narrowed_early,
        is_result: steps.last().is_some_and(|step| step.0.is_result),
        result_early,
    }))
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
        /// Absent in rows without the optional column's thing it reads.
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
    /// One created thing per bound row (`PlanBuilder::bind_model_rows`),
    /// fetched in place, in row order: build it with
    /// `PlanBuilder::build_plans`.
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
    /// What the plan answers.
    pub result: StepResult,
    /// How its models come back.
    pub models: Models,
    /// The read had no limit of its own and got the default window: an
    /// answer of more than [`DEFAULT_ROWS`] rows is refused.
    pub default_window: bool,
}

/// The rows a read returns without a limit of its own: the default window,
/// one more row so that a truncated answer is refused.
pub const DEFAULT_ROWS: u64 = 100_000;

/// One pattern scope: the leading match, or a nested `not`, `or` branch or
/// `try`.
#[derive(Default)]
struct Scope {
    /// Things declared here; a `not` or `or` keeps them to itself.
    things: Vec<usize>,
    /// Conditions emitted here, by identity.
    conditions: BTreeSet<usize>,
    local: bool,
}

struct Flatten {
    builder: PlanBuilder,
    things: BTreeMap<usize, BindingId>,
    keyed: BTreeSet<usize>,
    /// Operands recorded in the leading match, by value identity, so a
    /// value used twice (a sort key that is also selected) is one binding.
    operands: BTreeMap<usize, QueryOperand>,
    /// The leading match first; the innermost nested scope last.
    scopes: Vec<Scope>,
    /// Inside a condition every field read is a fresh binding, as typed
    /// reads record a predicate: two comparisons of a multi-valued
    /// attribute are about two values.
    fresh: bool,
    /// The leading match matches a thing, so the plan runs once per row.
    matched: bool,
    /// Optional columns' things matched inside their `try`.
    in_try: BTreeSet<usize>,
    /// The things of the statement's optional columns.
    optional: BTreeSet<usize>,
    /// Values read inside an optional column's `try`, by value identity.
    optional_values: BTreeSet<usize>,
    /// Things read inside a `not` or `any`, for refinements of matched
    /// things to join the scope that matches them.
    nested: Vec<Thing>,
    /// Refinements placed in a scope's pending list, and those emitted.
    planned: BTreeSet<(usize, usize)>,
    refined: BTreeSet<(usize, usize)>,
    /// The bindings the window keeps: a collected thing joins only these.
    kept: Vec<BindingId>,
    /// Things the statement deletes.
    deleted: Vec<BindingId>,
}

impl StepNode {
    /// A rows step, which is a statement of its own: its thing inserted or
    /// put once per row, its rows bound as literals.
    fn record_rows(&self) -> Result<Option<Recorded>, Diagnostic> {
        let Some(index) = self
            .stages
            .iter()
            .position(|stage| matches!(stage, Stage::CreateRows { .. }))
        else {
            return Ok(None);
        };
        let Stage::CreateRows { thing, put, rows } = &self.stages[index] else {
            unreachable!("found above")
        };
        if self.stages.len() != 1
            || !self.mentions.is_empty()
            || !self.crosses.is_empty()
            || self.narrow != Narrow::All
            || self.narrowed_early
            || self.result_early
            || !matches!(&self.shape, Shape::Created(created) if created.same(thing))
        {
            return Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_STEP_ROWS_ALONE,
                "insert_many and put_many are a statement of their own",
            ));
        }
        let rows = rows
            .iter()
            .map(|row| {
                row.iter()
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
        let mut builder = PlanBuilder::new();
        let type_id = thing.type_id().clone();
        let binding = if *put {
            builder.put(type_id.clone())
        } else {
            builder.insert(type_id.clone())
        };
        builder.bind_model_rows(binding, rows);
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
    match value.0.as_ref() {
        ValueNode::Field { thing, .. } | ValueNode::Iid(thing) | ValueNode::Thing(thing) => {
            out.push(thing.clone())
        }
        ValueNode::Literal(_) => {}
        ValueNode::Arith { lhs, rhs, .. } => {
            owners(lhs, out);
            owners(rhs, out);
        }
        ValueNode::Call { args, .. } | ValueNode::Function { args, .. } => {
            for arg in args {
                owners(arg, out);
            }
        }
    }
}

/// The things a statement's write stages write, read or create, by
/// identity.
fn written_things(node: &StepNode) -> BTreeSet<usize> {
    let mut things = Vec::new();
    for stage in &node.stages {
        match stage {
            Stage::Set(thing, fields) => {
                things.push(thing.clone());
                for (_, value) in fields {
                    owners(value, &mut things);
                }
            }
            Stage::Unset(thing, _) | Stage::Delete(thing) => things.push(thing.clone()),
            Stage::Create {
                thing,
                fields,
                players,
                ..
            } => {
                things.push(thing.clone());
                for (_, value) in fields {
                    owners(value, &mut things);
                }
                things.extend(players.iter().map(|(_, player)| player.clone()));
            }
            Stage::Link {
                relation, player, ..
            } => things.extend([relation.clone(), player.clone()]),
            Stage::Sort(_) | Stage::Offset(_) | Stage::Limit(_) | Stage::CreateRows { .. } => {}
        }
    }
    things.iter().map(identity).collect()
}

/// An entity or relation IID as TypeDB 3 writes it: `0x`, a prefix byte,
/// two type bytes and eight object bytes, in lower-case hexadecimal.
fn is_thing_iid_text(text: &str) -> bool {
    text.strip_prefix("0x").is_some_and(|digits| {
        digits.len() == 22
            && digits
                .bytes()
                .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// A thing that matches at most one: by its key, or by an IID literal.
fn pinned(thing: &Thing) -> bool {
    matches!(thing.root.as_ref(), Root::Matched { key: Some(_), .. })
        || thing.conditions.iter().any(|condition| {
            matches!(condition.0.as_ref(), ConditionNode::Compare {
                left,
                comparator: ValueComparator::Equal,
                right,
            } if iid_literal(left, right)
                .or(iid_literal(right, left))
                .is_some_and(|(iid, _)| iid.same(thing)))
        })
}

/// The matched things `things` and `values` read that are not pinned, by
/// identity.
fn matched_reads(things: &[Thing], values: &[&Value]) -> BTreeSet<usize> {
    let mut read = things.to_vec();
    for value in values {
        owners(value, &mut read);
    }
    read.iter()
        .filter(|thing| matches!(thing.root.as_ref(), Root::Matched { .. }) && !pinned(thing))
        .map(identity)
        .collect()
}

/// A writing statement keeps distinct, before its first write, one tuple
/// of the matched things its steps read, and each write runs once per
/// tuple. So its sorts, groups, reductions and counts read only things its
/// steps write, read or create, and every write step reads each matched
/// thing another reads, unless it is pinned to one by key or IID: else a
/// write would run once per match of what it does not read.
fn check_write_reads(node: &StepNode) -> Result<(), Diagnostic> {
    let multiplies =
        |message| Diagnostic::new(ErrorCode::QUERY_PLAN_STEP_WRITE_MULTIPLIES, message);
    let written = written_things(node);
    let outside = |things: &[Thing], values: &[&Value]| {
        matched_reads(things, values)
            .iter()
            .any(|thing| !written.contains(thing))
    };
    let columns = |columns: &[Column]| {
        let mut things = Vec::new();
        let mut values = Vec::new();
        for column in columns {
            match column {
                Column::Model(thing) | Column::Optional(thing) | Column::Collect(thing) => {
                    things.push(thing.clone());
                }
                Column::Value(value) => values.push(value.clone()),
            }
        }
        (things, values)
    };
    let sorted: Vec<&Value> = node
        .stages
        .iter()
        .filter_map(|stage| match stage {
            Stage::Sort(terms) => Some(terms.iter().map(|(value, _)| value)),
            _ => None,
        })
        .flatten()
        .collect();
    let (shape_things, shape_values) = match &node.shape {
        Shape::Count(selected) | Shape::Exists(selected) => columns(selected),
        Shape::Reduce {
            columns: selected,
            groups,
            reducers,
        } => {
            let (things, mut values) = columns(selected);
            values.extend(groups.iter().cloned());
            values.extend(reducers.iter().filter_map(|(_, value)| value.clone()));
            (things, values)
        }
        Shape::Rows(_) | Shape::Written(_) | Shape::Created(_) => (vec![], vec![]),
    };
    let mut read: Vec<&Value> = sorted;
    read.extend(shape_values.iter());
    if outside(&shape_things, &read) {
        return Err(multiplies(
            "a writing statement sorts, groups, reduces and counts only things its steps write, read or create",
        ));
    }
    let stages: Vec<BTreeSet<usize>> = node
        .stages
        .iter()
        .filter_map(|stage| match stage {
            Stage::Set(thing, fields) => Some(matched_reads(
                std::slice::from_ref(thing),
                &fields.iter().map(|(_, value)| value).collect::<Vec<_>>(),
            )),
            Stage::Unset(thing, _) | Stage::Delete(thing) => {
                Some(matched_reads(std::slice::from_ref(thing), &[]))
            }
            Stage::Create {
                fields, players, ..
            } => Some(matched_reads(
                &players
                    .iter()
                    .map(|(_, player)| player.clone())
                    .collect::<Vec<_>>(),
                &fields.iter().map(|(_, value)| value).collect::<Vec<_>>(),
            )),
            Stage::Link {
                relation, player, ..
            } => Some(matched_reads(&[relation.clone(), player.clone()], &[])),
            Stage::Sort(_) | Stage::Offset(_) | Stage::Limit(_) | Stage::CreateRows { .. } => None,
        })
        .collect();
    let every: BTreeSet<usize> = stages.iter().flatten().copied().collect();
    // A write reading no matched thing runs at most once (`limit 1`).
    if stages
        .iter()
        .any(|reads| !reads.is_empty() && *reads != every)
    {
        return Err(multiplies(
            "each write step must read every matched thing another write step reads, or run once per match of it: split the plan",
        ));
    }
    Ok(())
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

/// A value's identity, as the operand cache keys it.
fn value_key(value: &Value) -> usize {
    Arc::as_ptr(&value.0) as *const () as usize
}

fn unbound(message: &'static str) -> Diagnostic {
    Diagnostic::new(ErrorCode::QUERY_PLAN_STEP_VALUE_UNBOUND, message)
}

fn binding_of(operand: QueryOperand, message: &'static str) -> Result<BindingId, Diagnostic> {
    match operand {
        QueryOperand::Binding { binding } => Ok(binding),
        _ => Err(unbound(message)),
    }
}

impl Flatten {
    fn new() -> Self {
        Self {
            builder: PlanBuilder::new(),
            things: BTreeMap::new(),
            keyed: BTreeSet::new(),
            operands: BTreeMap::new(),
            scopes: vec![Scope::default()],
            fresh: false,
            matched: false,
            in_try: BTreeSet::new(),
            optional: BTreeSet::new(),
            optional_values: BTreeSet::new(),
            nested: Vec::new(),
            planned: BTreeSet::new(),
            refined: BTreeSet::new(),
            kept: Vec::new(),
            deleted: Vec::new(),
        }
    }

    fn depth(&self) -> usize {
        self.scopes.len() - 1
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
            let key = refinement(thing);
            if !thing.conditions.is_empty()
                && !self.refined.contains(&key)
                && !self.planned.contains(&key)
            {
                let here = self
                    .scopes
                    .last()
                    .is_some_and(|scope| scope.things.contains(&key.0));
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
        let binding = if *subtypes {
            self.builder.subtypes(type_id.clone())
        } else {
            self.builder.exact(type_id.clone())
        };
        self.things.insert(identity(thing), binding);
        self.matched |= self.depth() == 0;
        self.scopes
            .last_mut()
            .expect("the leading scope")
            .things
            .push(identity(thing));
        self.emit_conditions(thing)?;
        Ok(binding)
    }

    /// Mention a value's things.
    fn mention_value(&mut self, value: &Value, pending: &mut Vec<Thing>) {
        let mut things = Vec::new();
        owners(value, &mut things);
        for thing in &things {
            self.mention(thing, pending);
        }
    }

    /// Mention what a selected or sorted value reads, but an optional
    /// column's thing: the value is read inside that thing's `try`.
    fn mention_beside_optional(&mut self, value: &Value, pending: &mut Vec<Thing>) {
        let mut things = Vec::new();
        owners(value, &mut things);
        for thing in &things {
            if !self.optional.contains(&identity(thing)) {
                self.mention(thing, pending);
            }
        }
    }

    /// Mention what a condition reads in its own scope: a thing first read
    /// inside a `not` or `any` is matched there, not in the leading match.
    fn mention_condition(&mut self, condition: &Condition, pending: &mut Vec<Thing>) {
        match condition.0.as_ref() {
            ConditionNode::Compare { left, right, .. } => {
                self.mention_value(left, pending);
                self.mention_value(right, pending);
            }
            ConditionNode::Links {
                relation, player, ..
            } => {
                self.mention(relation, pending);
                self.mention(player, pending);
            }
            ConditionNode::Has { thing, .. } | ConditionNode::Is { thing, .. } => {
                self.mention(thing, pending);
            }
            ConditionNode::Reachable { source, target, .. } => {
                self.mention(source, pending);
                self.mention(target, pending);
            }
            ConditionNode::All(conditions) => {
                for condition in conditions {
                    self.mention_condition(condition, pending);
                }
            }
            ConditionNode::Any(conditions) => {
                for condition in conditions {
                    self.mention_nested(condition);
                }
            }
            ConditionNode::Not(condition) => self.mention_nested(condition),
        }
    }

    /// Note every thing a nested condition reads, at any depth.
    fn mention_nested(&mut self, condition: &Condition) {
        let mut things = Vec::new();
        let mut inner = Vec::new();
        match condition.0.as_ref() {
            ConditionNode::Any(conditions) | ConditionNode::All(conditions) => {
                for condition in conditions {
                    self.mention_nested(condition);
                }
            }
            ConditionNode::Not(condition) => self.mention_nested(condition),
            _ => self.mention_condition(condition, &mut inner),
        }
        things.extend(inner);
        for thing in things {
            if !self
                .nested
                .iter()
                .any(|seen| refinement(seen) == refinement(&thing))
            {
                for condition in thing.conditions.iter() {
                    self.mention_nested(condition);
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
                self.nested.push(thing);
            }
        }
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
            if let Root::Matched {
                key: Some((_, value)),
                ..
            } = thing.root.as_ref()
            {
                self.mention_value(value, pending);
            }
            for condition in thing.conditions.iter() {
                self.mention_condition(condition, pending);
            }
        }
    }

    fn mention_columns(&mut self, columns: &[Column], pending: &mut Vec<Thing>) {
        for column in columns {
            match column {
                Column::Model(thing) => self.mention(thing, pending),
                Column::Value(value) => self.mention_beside_optional(value, pending),
                // Matched in its `try`, after the window for a collect.
                Column::Optional(_) | Column::Collect(_) => {}
            }
        }
    }

    /// The operand a value reads: a field, a literal, or a `let` over them.
    fn operand(&mut self, value: &Value) -> Result<QueryOperand, Diagnostic> {
        let key = Arc::as_ptr(&value.0) as *const () as usize;
        let cached = self.depth() == 0 && !self.fresh;
        if cached && let Some(operand) = self.operands.get(&key) {
            return Ok(operand.clone());
        }
        let operand = match value.0.as_ref() {
            ValueNode::Literal(value) => QueryOperand::Literal {
                value: value.clone(),
            },
            ValueNode::Field { thing, attribute } => {
                let owner = self.thing(thing)?;
                QueryOperand::Binding {
                    binding: if self.fresh {
                        self.builder.field(owner, attribute.clone())
                    } else {
                        self.builder.field_value(owner, attribute.clone())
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
                    "a thing is a value only as a schema function's argument",
                ));
            }
            ValueNode::Iid(_) | ValueNode::Arith { .. } | ValueNode::Call { .. } => {
                let site = self.site(value)?;
                let expr = self.expr(value)?;
                QueryOperand::Binding {
                    binding: self.builder.let_value(site, expr),
                }
            }
        };
        if cached {
            self.operands.insert(key, operand.clone());
        }
        Ok(operand)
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

    /// Where a computed value is named: the first field it reads, else the
    /// first thing's IID.
    fn site(&mut self, value: &Value) -> Result<Site, Diagnostic> {
        fn first(value: &Value) -> Option<(Thing, String)> {
            match value.0.as_ref() {
                ValueNode::Field { thing, attribute } => {
                    Some((thing.clone(), attribute.label().as_str().to_owned()))
                }
                ValueNode::Iid(thing) | ValueNode::Thing(thing) => {
                    Some((thing.clone(), "iid".to_owned()))
                }
                ValueNode::Arith { lhs, rhs, .. } => first(lhs).or_else(|| first(rhs)),
                ValueNode::Call { args, .. } | ValueNode::Function { args, .. } => {
                    args.iter().find_map(first)
                }
                ValueNode::Literal(_) => None,
            }
        }
        let Some((thing, field)) = first(value) else {
            return Err(unbound("a computed value must read at least one thing"));
        };
        Ok(Site::new(self.thing(&thing)?, field))
    }

    fn nested(&mut self, open: fn(&mut PlanBuilder) -> &mut PlanBuilder, local: bool) {
        open(&mut self.builder);
        self.scopes.push(Scope {
            local,
            ..Scope::default()
        });
    }

    /// Forget what the current scope declared: at its end, or at the next
    /// branch of an `or`.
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
                    if !is_thing_iid_text(iid) {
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
                    self.nested(PlanBuilder::not, true);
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
                self.nested(PlanBuilder::or, true);
                for (index, condition) in conditions.iter().enumerate() {
                    if index > 0 {
                        self.builder.or_branch();
                        self.clear_scope();
                    }
                    self.once(condition)?;
                }
                self.end();
            }
            ConditionNode::Not(condition) => {
                self.nested(PlanBuilder::not, true);
                self.once(condition)?;
                self.end();
            }
        }
        Ok(())
    }

    /// Emit a condition unless this scope or an enclosing one already has.
    fn once(&mut self, condition: &Condition) -> Result<(), Diagnostic> {
        let key = condition_identity(condition);
        if self
            .scopes
            .iter()
            .any(|scope| scope.conditions.contains(&key))
        {
            return Ok(());
        }
        self.scopes
            .last_mut()
            .expect("the leading scope")
            .conditions
            .insert(key);
        let fresh = std::mem::replace(&mut self.fresh, true);
        let emitted = self.condition(condition);
        self.fresh = fresh;
        emitted
    }

    /// A thing's key and conditions, each once.
    fn emit_conditions(&mut self, thing: &Thing) -> Result<(), Diagnostic> {
        self.refined.insert(refinement(thing));
        let owner = self.thing(thing)?;
        if let Root::Matched {
            key: Some((attribute, value)),
            ..
        } = thing.root.as_ref()
            && self.keyed.insert(identity(thing))
        {
            let fresh = std::mem::replace(&mut self.fresh, true);
            let field = self.builder.field(owner, attribute.clone());
            let value = self.operand(value);
            self.fresh = fresh;
            self.builder.compare(
                QueryOperand::Binding { binding: field },
                ValueComparator::Equal,
                value?,
            );
        }
        for condition in thing.conditions.iter() {
            self.once(condition)?;
        }
        Ok(())
    }

    /// The bindings a plan keeps distinct: what it returns, sorts by,
    /// reduces and writes, with every matched thing those values read. A
    /// write then runs once per distinct match of what it reads, not once
    /// per combination of other values a condition read.
    fn kept(&mut self, node: &StepNode) -> Result<Vec<BindingId>, Diagnostic> {
        let mut values = Vec::new();
        let mut things = Vec::new();
        match &node.shape {
            Shape::Rows(columns) | Shape::Count(columns) | Shape::Exists(columns) => {
                for column in columns {
                    match column {
                        Column::Model(thing) | Column::Optional(thing) => {
                            things.push(thing.clone())
                        }
                        Column::Value(value) => values.push(value.clone()),
                        Column::Collect(_) => {}
                    }
                }
            }
            Shape::Reduce {
                columns,
                groups,
                reducers,
            } => {
                // Each row of the reduced step counts, as a typed reduction
                // keeps its root: not each distinct group.
                for column in columns {
                    match column {
                        Column::Model(thing) | Column::Optional(thing) => {
                            things.push(thing.clone())
                        }
                        Column::Value(value) => values.push(value.clone()),
                        Column::Collect(_) => {}
                    }
                }
                values.extend(groups.iter().cloned());
                values.extend(reducers.iter().filter_map(|(_, value)| value.clone()));
            }
            Shape::Written(thing) => things.push(thing.clone()),
            Shape::Created(_) => {}
        }
        // Literal values written after the `select`: a `let` in the match
        // keeps each one, as the `select` drops the plan's parameters.
        let mut literals: Vec<(Option<Thing>, &OwnsFactId, &Value)> = Vec::new();
        for stage in &node.stages {
            match stage {
                Stage::Sort(terms) => values.extend(terms.iter().map(|(value, _)| value.clone())),
                Stage::Offset(_) | Stage::Limit(_) => {}
                Stage::Set(thing, fields) => {
                    things.push(thing.clone());
                    for (field, value) in fields {
                        values.push(value.clone());
                        literals.push((Some(thing.clone()), field, value));
                    }
                }
                Stage::Unset(thing, _) | Stage::Delete(thing) => things.push(thing.clone()),
                Stage::Create {
                    fields, players, ..
                } => {
                    values.extend(fields.iter().map(|(_, value)| value.clone()));
                    literals.extend(fields.iter().map(|(field, value)| (None, field, value)));
                    things.extend(players.iter().map(|(_, player)| player.clone()));
                }
                Stage::Link {
                    relation, player, ..
                } => {
                    things.push(relation.clone());
                    things.push(player.clone());
                }
                Stage::CreateRows { .. } => unreachable!("rows are a statement of their own"),
            }
        }
        // A thing the plan creates is bound only by its step.
        let matched = |thing: &Thing| matches!(thing.root.as_ref(), Root::Matched { .. });
        let mut kept = Vec::new();
        // Without a matched thing nothing is selected, and literals stay.
        let anchor = things.iter().find(|thing| matched(thing)).cloned();
        if let Some(anchor) = anchor {
            for (owner, field, value) in literals {
                let ValueNode::Literal(literal) = value.0.as_ref() else {
                    continue;
                };
                let owner = owner.filter(matched).unwrap_or_else(|| anchor.clone());
                let site = Site::new(self.thing(&owner)?, field.attribute().label().as_str());
                let binding = self.builder.let_value(
                    site,
                    Expr::Operand(QueryOperand::Literal {
                        value: literal.clone(),
                    }),
                );
                self.operands.insert(
                    Arc::as_ptr(&value.0) as *const () as usize,
                    QueryOperand::Binding { binding },
                );
                kept.push(binding);
            }
        }
        for value in &values {
            let mut read = Vec::new();
            owners(value, &mut read);
            if !read.iter().all(matched) {
                continue;
            }
            things.extend(read);
            if let QueryOperand::Binding { binding } = self.operand(value)? {
                kept.push(binding);
            }
        }
        for thing in things.iter().filter(|thing| matched(thing)) {
            kept.push(self.thing(thing)?);
        }
        Ok(kept)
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
                    let operand = self.operand(value)?;
                    bindings.push(binding_of(operand, "a selected value must read a thing")?);
                    shapes.push(ResultColumn::Value {
                        optional: self.optional_values.contains(&value_key(value)),
                    });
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
        let kept: BTreeSet<BindingId> = self.kept.iter().copied().collect();
        let outside = self.things.clone();
        self.builder.rematch();
        let mut collected = BTreeSet::new();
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
            // A thing of the leading match the window drops would be a new
            // variable here, not the row's own.
            if inner.iter().any(|other| {
                outside
                    .get(&identity(other))
                    .is_some_and(|binding| !kept.contains(binding))
            }) {
                return Err(scope());
            }
            self.nested(PlanBuilder::optional, false);
            for other in &inner {
                if matches!(other.root.as_ref(), Root::Matched { .. }) {
                    self.emit_conditions(other)?;
                }
            }
            self.end();
            bindings[index] = self.thing(thing)?;
        }
        let mut selected = bindings.to_vec();
        selected.sort();
        selected.dedup();
        self.builder.select(selected).distinct();
        Ok(())
    }
}

impl Step {
    /// Record the statement into one builder.
    ///
    /// # Errors
    ///
    /// Refuses `first` or `one` before another step
    /// (`query_plan_step_narrowed_early`), a thing used before the step that
    /// creates it (`query_plan_step_not_created`), or a sorted, selected,
    /// grouped, reduced or computed value that reads no thing
    /// (`query_plan_step_value_unbound`); plan validation runs when the
    /// recording is built.
    pub fn record(&self) -> Result<Recorded, Diagnostic> {
        let node = self.0.as_ref();
        if let Some(recorded) = node.record_rows()? {
            return Ok(recorded);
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
                "a count, exists, reduce or select decides the result only as the last step of a plan",
            ));
        }
        let mut flatten = Flatten::new();
        if let Shape::Rows(columns) = &node.shape {
            flatten.optional = columns
                .iter()
                .filter_map(|column| match column {
                    Column::Optional(thing) => Some(identity(thing)),
                    _ => None,
                })
                .collect();
        }
        // Things, in first-mention order: earlier and parent steps' results,
        // stages in order, then the result.
        let mut pending = Vec::new();
        for thing in &node.mentions {
            flatten.mention(thing, &mut pending);
        }
        let mut writes = false;
        for stage in &node.stages {
            match stage {
                Stage::Sort(terms) => {
                    for (value, _) in terms {
                        flatten.mention_beside_optional(value, &mut pending);
                    }
                }
                Stage::Offset(_) | Stage::Limit(_) => {}
                Stage::Set(thing, fields) => {
                    writes = true;
                    flatten.mention(thing, &mut pending);
                    for (_, value) in fields {
                        flatten.mention_value(value, &mut pending);
                    }
                }
                Stage::Unset(thing, _) | Stage::Delete(thing) => {
                    writes = true;
                    flatten.mention(thing, &mut pending);
                }
                Stage::Create {
                    fields, players, ..
                } => {
                    writes = true;
                    for (_, value) in fields {
                        flatten.mention_value(value, &mut pending);
                    }
                    for (_, player) in players {
                        flatten.mention(player, &mut pending);
                    }
                }
                Stage::Link {
                    relation, player, ..
                } => {
                    writes = true;
                    flatten.mention(relation, &mut pending);
                    flatten.mention(player, &mut pending);
                }
                Stage::CreateRows { .. } => unreachable!("rows are a statement of their own"),
            }
        }
        if writes
            && matches!(&node.shape, Shape::Rows(columns)
                if columns.iter().any(|column| matches!(column, Column::Collect(_))))
        {
            return Err(Diagnostic::new(
                ErrorCode::QUERY_PLAN_STEP_COLLECT_WRITE,
                "a collected column is read only by a plan that does not write",
            ));
        }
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
        if writes {
            check_write_reads(node)?;
        }
        // Selected and sorted values: one reading an optional column's
        // thing is read inside its `try`, absent with it.
        let mut values: Vec<&Value> = node
            .stages
            .iter()
            .filter_map(|stage| match stage {
                Stage::Sort(terms) => Some(terms.iter().map(|(value, _)| value)),
                _ => None,
            })
            .flatten()
            .collect();
        if let Shape::Rows(columns) = &node.shape {
            values.extend(columns.iter().filter_map(|column| match column {
                Column::Value(value) => Some(value),
                _ => None,
            }));
        }
        let mut optional: Vec<Thing> = Vec::new();
        match &node.shape {
            Shape::Rows(columns) | Shape::Count(columns) | Shape::Exists(columns) => {
                flatten.mention_columns(columns, &mut pending);
                for column in columns {
                    if let Column::Optional(thing) = column {
                        optional.push(thing.clone());
                    }
                }
            }
            Shape::Written(thing) | Shape::Created(thing) => {
                flatten.mention(thing, &mut pending);
            }
            Shape::Reduce {
                columns,
                groups,
                reducers,
            } => {
                flatten.mention_columns(columns, &mut pending);
                for value in groups {
                    flatten.mention_value(value, &mut pending);
                }
                for value in reducers.iter().filter_map(|(_, value)| value.as_ref()) {
                    flatten.mention_value(value, &mut pending);
                }
            }
        }
        for (left, right) in &node.crosses {
            flatten.mention(left, &mut pending);
            flatten.mention(right, &mut pending);
        }
        flatten.settle(&mut pending, &|_, _| false);
        // An optional column refining a thing the plan matches is that
        // thing, required, with its conditions.
        let joining: Vec<Thing> = optional
            .iter()
            .filter(|thing| pending.iter().any(|seen| seen.same(thing)))
            .cloned()
            .collect();
        if !joining.is_empty() {
            pending.extend(joining);
            flatten.settle(&mut pending, &|_, _| false);
        }
        for thing in &pending {
            // A created thing is declared by its step and is not matched.
            if matches!(thing.root.as_ref(), Root::Matched { .. }) {
                flatten.emit_conditions(thing)?;
            } else if !thing.conditions.is_empty() {
                return Err(Diagnostic::new(
                    ErrorCode::QUERY_PLAN_STEP_NOT_CREATED,
                    "a step uses a thing before the step that inserts or puts it",
                ));
            }
        }
        // An optional column's thing, and what only its conditions mention,
        // sit in its `try`; refinements of things matched outside keep
        // their conditions outside, and a thing the plan also requires is
        // required.
        optional.retain(|thing| !flatten.things.contains_key(&identity(thing)));
        for thing in &optional {
            let mut inner = Vec::new();
            flatten.mention(thing, &mut inner);
            flatten.settle(&mut inner, &|flatten, thing| {
                flatten.things.contains_key(&thing)
            });
            for other in &inner {
                if !other.same(thing) && flatten.things.contains_key(&identity(other)) {
                    flatten.emit_conditions(other)?;
                }
            }
            flatten.nested(PlanBuilder::optional, false);
            for other in &inner {
                if matches!(other.root.as_ref(), Root::Matched { .. }) {
                    flatten.emit_conditions(other)?;
                }
            }
            for value in &values {
                let mut read = Vec::new();
                owners(value, &mut read);
                if !read.iter().any(|other| other.same(thing)) {
                    continue;
                }
                // Each `try` binds only its own thing.
                if read.iter().any(|other| {
                    !other.same(thing) && optional.iter().any(|tried| tried.same(other))
                }) {
                    return Err(Diagnostic::new(
                        ErrorCode::QUERY_PLAN_STEP_OPTIONAL_VALUE,
                        "a value reads the things of two optional columns",
                    ));
                }
                // In a `try` of its own: the thing is there without it.
                flatten.nested(PlanBuilder::optional, false);
                let operand = flatten.operand(value);
                flatten.end();
                flatten.operands.insert(value_key(value), operand?);
                flatten.optional_values.insert(value_key(value));
            }
            flatten.end();
            flatten.in_try.insert(identity(thing));
        }
        for (left, right) in &node.crosses {
            let (left, right) = (flatten.thing(left)?, flatten.thing(right)?);
            flatten.builder.cross(left, right);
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
        let kept = flatten.kept(node)?;
        flatten.kept.clone_from(&kept);
        if !kept.is_empty() {
            flatten.builder.select(kept).distinct();
        }
        // Stages, in plan order. Only a limit bounds the rows a read
        // answers; an offset alone leaves the default window.
        let mut windowed = false;
        // Whether a stage reads a matched thing: a stage that reads none
        // runs at most once.
        let matched = |thing: &Thing| matches!(thing.root.as_ref(), Root::Matched { .. });
        let value_matched = |value: &Value| {
            let mut read = Vec::new();
            owners(value, &mut read);
            read.iter().any(matched)
        };
        let reads_matched = |stage: &Stage| match stage {
            Stage::Sort(terms) => terms.iter().any(|(value, _)| value_matched(value)),
            Stage::Offset(_) | Stage::Limit(_) => false,
            Stage::Set(thing, _) | Stage::Unset(thing, _) | Stage::Delete(thing) => matched(thing),
            Stage::Create {
                fields, players, ..
            } => {
                fields.iter().any(|(_, value)| value_matched(value))
                    || players.iter().any(|(_, player)| matched(player))
            }
            Stage::Link {
                relation, player, ..
            } => matched(relation) || matched(player),
            Stage::CreateRows { .. } => unreachable!("rows are a statement of their own"),
        };
        let result_reads_matched = match &node.shape {
            Shape::Written(thing) => matched(thing),
            Shape::Created(_) => false,
            Shape::Rows(columns) | Shape::Count(columns) | Shape::Exists(columns) => {
                columns.iter().any(|column| match column {
                    Column::Model(thing) | Column::Optional(thing) | Column::Collect(thing) => {
                        matched(thing)
                    }
                    Column::Value(value) => value_matched(value),
                })
            }
            Shape::Reduce { .. } => true,
        };
        let mut lone_insert = false;
        for (index, stage) in node.stages.iter().enumerate() {
            // An insert that reads no matched thing runs at most once, when
            // the match is non-empty; nothing after it may read the match.
            if matches!(stage, Stage::Create { .. }) && !reads_matched(stage) && flatten.matched {
                if node.stages[index + 1..].iter().any(reads_matched) || result_reads_matched {
                    return Err(Diagnostic::new(
                        ErrorCode::QUERY_PLAN_STAGE_ORDER,
                        "an insert that reads no matched thing must follow every step that reads the match",
                    ));
                }
                flatten.builder.limit(1);
                lone_insert = true;
            }
            match stage {
                Stage::Sort(terms) => {
                    let terms = terms
                        .iter()
                        .map(|(value, direction)| {
                            let operand = flatten.operand(value)?;
                            Ok(OrderTerm::new(
                                binding_of(operand, "a sort key must read a thing")?,
                                *direction,
                            ))
                        })
                        .collect::<Result<Vec<_>, Diagnostic>>()?;
                    flatten.builder.sort(terms);
                }
                Stage::Offset(rows) => {
                    flatten.builder.offset(*rows);
                }
                Stage::Limit(rows) => {
                    windowed = true;
                    flatten.builder.limit(*rows);
                }
                Stage::Set(thing, fields) => {
                    let owner = flatten.thing(thing)?;
                    for (field, value) in fields {
                        let operand = flatten.operand(value)?;
                        flatten.builder.update(owner, field.clone(), operand);
                    }
                }
                Stage::Unset(thing, fields) => {
                    let owner = flatten.thing(thing)?;
                    for field in fields {
                        flatten.builder.delete_field(owner, field.clone());
                    }
                }
                Stage::Delete(thing) => {
                    let binding = flatten.thing(thing)?;
                    flatten.builder.delete(binding);
                    flatten.deleted.push(binding);
                }
                Stage::Create {
                    thing,
                    put,
                    fields,
                    players,
                } => {
                    let operands = fields
                        .iter()
                        .map(|(field, value)| Ok((field.clone(), flatten.operand(value)?)))
                        .collect::<Result<Vec<_>, Diagnostic>>()?;
                    let players = players
                        .iter()
                        .map(|(role, player)| Ok((role.clone(), flatten.thing(player)?)))
                        .collect::<Result<Vec<_>, Diagnostic>>()?;
                    let binding = if *put {
                        flatten.builder.put(thing.type_id().clone())
                    } else {
                        flatten.builder.insert(thing.type_id().clone())
                    };
                    flatten.things.insert(identity(thing), binding);
                    for (field, operand) in operands {
                        flatten.builder.thing_field(binding, field, operand);
                    }
                    for (role, player) in players {
                        flatten.builder.thing_player(binding, role, player);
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
                    if *unlink {
                        flatten
                            .builder
                            .delete_player(relation, role.clone(), player);
                    } else {
                        flatten.builder.link(relation, role.clone(), player);
                    }
                }
                Stage::CreateRows { .. } => unreachable!("rows are a statement of their own"),
            }
        }
        flatten.finish(node, writes, windowed, lone_insert)
    }
}

impl Flatten {
    fn finish(
        mut self,
        node: &StepNode,
        writes: bool,
        windowed: bool,
        lone_insert: bool,
    ) -> Result<Recorded, Diagnostic> {
        let narrow_rows = |narrow: Narrow| match narrow {
            Narrow::All => None,
            Narrow::First => Some(1),
            Narrow::One => Some(2),
        };
        let mut default_window = false;
        let (result, models) = match &node.shape {
            Shape::Rows(columns) => {
                // A write runs once per distinct tuple of what its stages
                // read: it answers those things, or the things it creates,
                // read back after it. Any other thing would multiply its
                // rows.
                if writes {
                    let written = written_things(node);
                    if columns.iter().any(|column| {
                        matches!(column, Column::Model(thing) | Column::Optional(thing)
                            if !written.contains(&identity(thing)))
                    }) {
                        return Err(Diagnostic::new(
                            ErrorCode::PLAN_RETURNING_MODELS_AFTER_WRITE,
                            "a write answers only the things its steps write, read or create",
                        ));
                    }
                    // Its models are read back after it; a value would be
                    // the one read before it.
                    if columns
                        .iter()
                        .any(|column| matches!(column, Column::Value(_)))
                    {
                        return Err(Diagnostic::new(
                            ErrorCode::QUERY_PLAN_STEP_WRITE_VALUE,
                            "a write answers models read back after it; a value comes from a read",
                        ));
                    }
                }
                let (bindings, shapes) = self.columns(columns)?;
                // A key lookup returning its own thing answers at most one.
                let keyed = matches!(columns.as_slice(), [Column::Model(thing)]
                    if matches!(thing.root.as_ref(), Root::Matched { key: Some(_), .. }));
                let narrow = match node.narrow {
                    Narrow::All if keyed => Narrow::One,
                    narrow => narrow,
                };
                match narrow_rows(narrow) {
                    Some(rows) => {
                        self.builder.limit(rows);
                    }
                    None if !windowed && !writes => {
                        default_window = true;
                        self.builder.limit(DEFAULT_ROWS + 1);
                    }
                    None => {}
                }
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
                    && written.is_none()
                    && columns.iter().zip(&bindings).any(|(column, binding)| {
                        matches!(column, Column::Model(_) | Column::Optional(_))
                            && self.deleted.contains(binding)
                    })
                {
                    return Err(Diagnostic::new(
                        ErrorCode::QUERY_PLAN_FETCH_NOT_LAST,
                        "a write's selected models are read after it, so none can be a thing it deletes",
                    ));
                }
                let mut bindings = bindings;
                self.collect(columns, &mut bindings)?;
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
                    Narrow::All if keyed => StepResult::Optional(shapes),
                    Narrow::All => StepResult::Rows(shapes),
                    Narrow::First => StepResult::Optional(shapes),
                    Narrow::One => StepResult::One(shapes),
                };
                (result, models)
            }
            Shape::Written(thing) | Shape::Created(thing) => {
                if let Some(rows) = narrow_rows(node.narrow) {
                    self.builder.limit(rows);
                }
                let binding = self.thing(thing)?;
                let column = vec![ResultColumn::Model {
                    type_id: thing.type_id().clone(),
                    optional: false,
                }];
                // An insert answers one model when nothing is matched, at
                // most one when it reads no matched thing (it runs once),
                // and otherwise one per distinct match.
                let one = matches!(node.shape, Shape::Created(_)) && !self.matched;
                let result = match node.narrow {
                    Narrow::All if one => StepResult::One(column),
                    Narrow::All if lone_insert => StepResult::Optional(column),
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
            Shape::Count(_) => {
                self.builder.count();
                (StepResult::Count, Models::None)
            }
            Shape::Exists(_) => {
                self.builder.exists();
                (StepResult::Exists, Models::None)
            }
            Shape::Reduce {
                groups, reducers, ..
            } => {
                let groups = groups
                    .iter()
                    .map(|value| {
                        let operand = self.operand(value)?;
                        binding_of(operand, "a group key must read a thing")
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                let inputs = reducers
                    .iter()
                    .map(|(reducer, value)| {
                        let input = match value {
                            Some(value) => {
                                let operand = self.operand(value)?;
                                Some(binding_of(operand, "a reduced value must read a thing")?)
                            }
                            None => None,
                        };
                        Ok((*reducer, input))
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                let mut columns = groups.clone();
                columns.extend(self.builder.reduce(groups.clone(), &inputs));
                self.builder.returning(columns);
                (
                    StepResult::Values {
                        groups: groups.len(),
                        reducers: reducers.iter().map(|(reducer, _)| *reducer).collect(),
                    },
                    Models::None,
                )
            }
        };
        Ok(Recorded {
            builder: self.builder,
            result,
            models,
            default_window,
        })
    }
}
