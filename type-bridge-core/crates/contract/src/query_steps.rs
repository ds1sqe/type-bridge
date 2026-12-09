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

    /// Match things of `type_id` or its subtypes by their declared key.
    /// A literal identifies at most one thing. A field of another thing joins
    /// the two matches. Generated code names the type's key attribute.
    #[must_use]
    pub fn get(type_id: TypeId, key: AttributeId, value: Value) -> Self {
        Self::matched(type_id, true, Some((key, value)))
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

    /// The value of the thing's `attribute`, bound with `has` where a step
    /// first reads it in a condition, a write value or a sort key: a row
    /// whose thing lacks it drops out there. First read as an answer
    /// column or a reducer input, it is read in a `try`: the row keeps its
    /// place and the value is absent.
    #[must_use]
    pub fn field(&self, attribute: AttributeId) -> Value {
        Value(Arc::new(ValueNode::Field {
            thing: self.clone(),
            attribute,
            optional: false,
        }))
    }

    /// The value of the thing's `attribute`, bound in a TypeQL `try` where a
    /// step first reads it: a row whose thing lacks it keeps its place and
    /// the value is absent. TypeDB reads an absent value as a sort key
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

    /// A scalar schema-function result. As a selected cell it is nullable even for present arguments.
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
    /// Visit direct thing reads and comparison operands in their pattern scope.
    fn visit_reads<'a, V>(
        &'a self,
        nested: bool,
        visit: &mut V,
        value: &mut impl FnMut(&'a Value, bool, &mut V),
    ) where
        V: FnMut(&'a Thing, Option<&'a AttributeId>, bool),
    {
        match self.0.as_ref() {
            ConditionNode::Compare { left, right, .. } => {
                value(left, nested, visit);
                value(right, nested, visit);
            }
            ConditionNode::Links {
                relation: source,
                player: target,
                ..
            }
            | ConditionNode::Reachable { source, target, .. } => {
                visit(source, None, nested);
                visit(target, None, nested);
            }
            ConditionNode::Has {
                thing, attribute, ..
            } => visit(thing, Some(attribute), nested),
            ConditionNode::Is { thing, .. } => visit(thing, None, nested),
            ConditionNode::All(conditions) | ConditionNode::Any(conditions) => {
                let nested = nested || matches!(self.0.as_ref(), ConditionNode::Any(_));
                for condition in conditions {
                    condition.visit_reads(nested, visit, value);
                }
            }
            ConditionNode::Not(condition) => condition.visit_reads(true, visit, value),
        }
    }

    fn visit_things<'a>(&'a self, mut visit: impl FnMut(&'a Thing, bool)) {
        self.visit_reads(
            false,
            &mut |thing, _, nested| visit(thing, nested),
            &mut |value, nested, visit| {
                visit_owners(value, &mut |thing, field| visit(thing, field, nested))
            },
        );
    }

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
    /// A standalone insert or put over literal rows.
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
    /// A `first` or `one` that another step follows: refused, since the
    /// narrowing would be lost.
    narrowed_early: bool,
    /// The step is a result (a count, exists or reduce), and one that
    /// another step follows: refused, since only the last step decides the
    /// result.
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
            | Self::Count(cols)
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

/// The stage that mentions `things`, if any.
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

    fn narrowed(&self, stage: Option<Stage>, shape: Shape, narrow: Narrow) -> Self {
        let answer_select = self.0.answer_select.filter(|_| {
            stage.as_ref().is_none_or(|stage| {
                matches!(stage, Stage::Sort(_) | Stage::Offset(_) | Stage::Limit(_))
            })
        });
        let mut stages = self.0.stages.clone();
        if stage.is_some() {
            stages.extend(mention(shape_things(&self.0.shape)));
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
        self.then(Some(Stage::Distinct), self.0.shape.clone())
    }

    /// Order by single-valued terms, with row IIDs breaking ties. A key
    /// binds its field with `has` where the sort is written, so a row whose
    /// thing lacks it is not a row after the sort; a value already bound is
    /// that binding. A key on an optional column's thing is read in its
    /// `try`, or after a `select` stage in a `try` of its own, and keeps the
    /// row; an absent key sorts first ascending. A key written with
    /// [`Thing::optional_field`] keeps the row the same way.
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

    /// Delete `thing` once per row. As the last step it answers, with a
    /// read-only prefix, the deleted snapshots; its count counts the rows it
    /// ran on. A later step that names `thing` again matches it afresh, as
    /// TypeQL does, for rows, a count or a reduce alike.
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

    /// The number of rows the statement ends with, after its window.
    #[must_use]
    pub fn count(&self) -> Self {
        self.replaced(None, Shape::Count(self.columns()), true)
    }

    /// Whether the statement ends with any row: a read's match, or the
    /// rows a write ran on (its count above zero).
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

/// Put each row of literal fields and answer every distinct model matched
/// or inserted across the rows.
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
        let start = stages.len();
        answer_select = step.0.answer_select.map(|i| start + i);
        stages.extend(step.0.stages.iter().cloned());
        crosses.extend(step.0.crosses.iter().cloned());
        narrowed_early |= step.0.narrowed_early;
        result_early |= step.0.result_early;
        if index + 1 < steps.len() {
            stages.extend(mention(shape_things(&step.0.shape)));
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
        narrowed_early,
        is_result: steps.last().is_some_and(|step| step.0.is_result),
        result_early,
        answer_select,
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
    /// Conditions emitted here, by identity, with the thing whose
    /// conditions they are.
    conditions: BTreeMap<usize, usize>,
    /// Handles first read here; a `not` or `or` keeps them to itself.
    operands: Vec<usize>,
    local: bool,
}

struct Flatten {
    builder: PlanBuilder,
    things: BTreeMap<usize, BindingId>,
    keyed: BTreeSet<usize>,
    /// Operands reusable in the current match, keyed by value identity.
    operands: BTreeMap<usize, QueryOperand>,
    /// Things a `select` or `delete` dropped: named again, each is
    /// matched afresh, and its conditions read their handles afresh.
    dropped: BTreeSet<usize>,
    /// The leading match first; the innermost nested scope last.
    scopes: Vec<Scope>,
    /// Handles read at the top level of the open match, by its stages or
    /// its things' conditions: one read inside a `not` or `any` too is
    /// bound at the top level before the block, whatever the order the
    /// conditions are written in.
    top: BTreeSet<usize>,
    /// Inside a condition a handle first read is bound with its own
    /// `has`, not shared with another handle of the same field: two
    /// handles of a multi-valued field are two of its values, and one
    /// handle compared twice is one value.
    fresh: bool,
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
}

impl StepNode {
    /// The handles read at the top level of the match that opens at stage
    /// `start`: by its stages up to the next stage that is not a mention,
    /// by the things they mention, and by the answer's things when the
    /// answer joins there.
    fn segment_handles(&self, start: usize, answer: usize) -> BTreeSet<usize> {
        let end = self.stages[start..]
            .iter()
            .position(|stage| !matches!(stage, Stage::Match(_)))
            .map_or(self.stages.len(), |offset| start + offset + 1);
        let mut things = Vec::new();
        let mut values = Vec::new();
        for (index, stage) in self.stages.iter().enumerate().take(end).skip(start) {
            if self.answer_select == Some(index) {
                continue;
            }
            things.extend(write_inputs(stage));
            match stage {
                Stage::Match(mentioned) => things.extend(mentioned.iter().cloned()),
                Stage::Select(columns) => {
                    things.extend(columns.iter().filter_map(|column| match column {
                        Column::Model(thing) => Some(thing.clone()),
                        _ => None,
                    }))
                }
                _ => {}
            }
            values.extend(Reads::stage(stage).values().cloned());
        }
        // The answer joins at its index, or after the last stage while
        // the match is open.
        let open = end == start || matches!(self.stages[end - 1], Stage::Match(_));
        if (start..end).contains(&answer) || answer == end && open {
            things.extend(shape_things(&self.shape));
        }
        top_handles(things, values)
    }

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
    visit_owners(value, &mut |thing, _| out.push(thing.clone()));
}

fn visit_owners<'a>(value: &'a Value, visit: &mut impl FnMut(&'a Thing, Option<&'a AttributeId>)) {
    match value.0.as_ref() {
        ValueNode::Field {
            thing, attribute, ..
        } => visit(thing, Some(attribute)),
        ValueNode::Iid(thing) | ValueNode::Thing(thing) => visit(thing, None),
        ValueNode::Literal(_) => {}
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

/// Stage targets, players and value owners in first-mention order.
fn write_inputs(stage: &Stage) -> Vec<Thing> {
    let mut things = Vec::new();
    match stage {
        Stage::Set(thing, fields) => {
            things.push(thing.clone());
            for (_, value) in fields {
                owners(value, &mut things);
            }
        }
        Stage::Unset(thing, _) | Stage::Delete(thing) => things.push(thing.clone()),
        Stage::Create {
            fields, players, ..
        } => {
            for (_, value) in fields {
                owners(value, &mut things);
            }
            things.extend(players.iter().map(|(_, player)| player.clone()));
        }
        Stage::Link {
            relation, player, ..
        } => things.extend([relation.clone(), player.clone()]),
        Stage::Match(_)
        | Stage::Select(_)
        | Stage::Distinct
        | Stage::Sort(_)
        | Stage::Offset(_)
        | Stage::Limit(_)
        | Stage::CreateRows { .. } => {}
    }
    things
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

/// Forget the bindings of `value` and the values it is computed from that
/// read `thing`: the handles of other things keep theirs.
fn forget(operands: &mut BTreeMap<usize, QueryOperand>, value: &Value, thing: usize) {
    visit_values(value, &mut |value| {
        let mut reads = false;
        visit_owners(value, &mut |owner, _| reads |= identity(owner) == thing);
        if reads {
            operands.remove(&value_key(value));
        }
    });
}

/// A value's identity, as the operand cache keys it.
fn value_key(value: &Value) -> usize {
    Arc::as_ptr(&value.0) as *const () as usize
}

/// Visit `value` and the values it is computed from.
fn visit_values<'a>(value: &'a Value, visit: &mut impl FnMut(&'a Value)) {
    visit(value);
    match value.0.as_ref() {
        ValueNode::Arith { lhs, rhs, .. } => {
            visit_values(lhs, visit);
            visit_values(rhs, visit);
        }
        ValueNode::Call { args, .. } | ValueNode::Function { args, .. } => {
            for arg in args {
                visit_values(arg, visit);
            }
        }
        ValueNode::Field { .. }
        | ValueNode::Literal(_)
        | ValueNode::Iid(_)
        | ValueNode::Thing(_) => {}
    }
}

/// The handles read outside every `not` and `any`: by `values`, and by
/// the conditions and keys of `things` and of the things those read at
/// the top level.
fn top_handles(things: Vec<Thing>, values: Vec<Value>) -> BTreeSet<usize> {
    let mut handles = BTreeSet::new();
    let mut things = things;
    let mut add = |value: &Value, things: &mut Vec<Thing>| {
        visit_values(value, &mut |value| {
            if matches!(
                value.0.as_ref(),
                ValueNode::Field {
                    optional: false,
                    ..
                }
            ) {
                handles.insert(value_key(value));
            }
        });
        owners(value, things);
    };
    for value in &values {
        add(value, &mut things);
    }
    let mut seen = BTreeSet::new();
    while let Some(thing) = things.pop() {
        if !seen.insert(refinement(&thing)) {
            continue;
        }
        if let Root::Matched {
            key: Some((_, value)),
            ..
        } = thing.root.as_ref()
        {
            add(value, &mut things);
        }
        for condition in thing.conditions.iter() {
            let mut read = Vec::new();
            let mut values = Vec::new();
            condition.visit_reads(
                false,
                &mut |thing: &Thing, _, nested| {
                    if !nested {
                        read.push(thing.clone());
                    }
                },
                &mut |value, nested, _| {
                    if !nested {
                        values.push(value.clone());
                    }
                },
            );
            things.extend(read);
            for value in &values {
                add(value, &mut things);
            }
        }
    }
    handles
}

impl Flatten {
    fn new() -> Self {
        Self {
            builder: PlanBuilder::new(),
            things: BTreeMap::new(),
            keyed: BTreeSet::new(),
            operands: BTreeMap::new(),
            dropped: BTreeSet::new(),
            scopes: vec![Scope::default()],
            top: BTreeSet::new(),
            fresh: false,
            in_try: BTreeSet::new(),
            constants: BTreeSet::new(),
            nested: Vec::new(),
            planned: BTreeSet::new(),
            refined: BTreeSet::new(),
            deleted: Vec::new(),
            closed: false,
            conditions_ended: false,
            owner: 0,
        }
    }

    fn depth(&self) -> usize {
        self.scopes.len() - 1
    }

    /// A refinement matched, with its conditions, in the current scope.
    fn in_scope(&self, thing: &Thing) -> bool {
        self.things.contains_key(&identity(thing)) && self.refined.contains(&refinement(thing))
    }

    /// A value bound in scope: a later read of the same value is that
    /// binding, and does not match its things again.
    fn bound(&self, value: &Value) -> bool {
        self.operands.contains_key(&value_key(value))
    }

    /// Before a pattern at the top level: after a write, window or `select`
    /// it opens a new `match` stage.
    fn open(&mut self) {
        if self.closed && self.depth() == 0 {
            self.builder.rematch();
            self.closed = false;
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

    /// Forget the things a `select` or `delete` drops: a later mention
    /// matches them afresh, with their conditions.
    fn drop_things(&mut self, keep: impl Fn(BindingId) -> bool) {
        let dropped: BTreeSet<usize> = self
            .things
            .iter()
            .filter(|(_, binding)| !keep(**binding))
            .map(|(thing, _)| *thing)
            .collect();
        self.things.retain(|thing, _| !dropped.contains(thing));
        self.keyed.retain(|thing| !dropped.contains(thing));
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
        self.open();
        let binding = if *subtypes {
            self.builder.subtypes(type_id.clone())
        } else {
            self.builder.exact(type_id.clone())
        };
        self.things.insert(identity(thing), binding);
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

    /// A thing first read inside a `not` or `any` is matched there.
    fn mention_condition(&mut self, condition: &Condition, pending: &mut Vec<Thing>) {
        condition.visit_things(|thing, nested| {
            if nested {
                self.mention_nested(thing);
            } else {
                self.mention(thing, pending);
            }
        });
    }

    fn mention_nested(&mut self, thing: &Thing) {
        if self
            .nested
            .iter()
            .any(|seen| refinement(seen) == refinement(thing))
        {
            return;
        }
        for condition in thing.conditions.iter() {
            condition.visit_things(|t, _| self.mention_nested(t));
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
            for condition in thing.conditions.iter() {
                self.mention_condition(condition, pending);
            }
        }
    }

    /// The operand a value reads: a field, a literal, or a `let` over them.
    fn operand(&mut self, value: &Value) -> Result<QueryOperand, Diagnostic> {
        let key = value_key(value);
        // One handle is one variable, as in TypeQL: bound where it is first
        // read, and that variable wherever it is read again, inside a
        // `not`, `any` or `try` too.
        if let Some(operand) = self.operands.get(&key) {
            return Ok(operand.clone());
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
                    binding: if *optional {
                        self.optional_field(owner, attribute)
                    } else if self.fresh {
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
                    "a thing is a value only as a schema function's argument",
                ));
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
        Ok(operand)
    }

    /// Keep `operand` as the binding of handle `value` in the current
    /// scope.
    fn keep(&mut self, value: &Value, operand: QueryOperand) {
        let key = value_key(value);
        self.operands.insert(key, operand);
        if self.depth() > 0 {
            self.scopes
                .last_mut()
                .expect("a nested scope")
                .operands
                .push(key);
        }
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
            || self.operands.values().any(|operand| {
                matches!(operand, QueryOperand::Binding { binding }
                    if !self.constants.contains(binding))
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
                ValueNode::Literal(_) => None,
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

    /// Forget what the current scope declared: at its end, or at the next
    /// branch of an `or`.
    fn clear_scope(&mut self) {
        let scope = self.scopes.last_mut().expect("a nested scope");
        let things = std::mem::take(&mut scope.things);
        let operands = std::mem::take(&mut scope.operands);
        scope.conditions.clear();
        for thing in things {
            self.things.remove(&thing);
            self.keyed.remove(&thing);
        }
        for key in operands {
            self.operands.remove(&key);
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
            outer.operands.extend(scope.operands);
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
                self.bind_top_reads(condition)?;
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
            ConditionNode::Not(inner) => {
                self.bind_top_reads(inner)?;
                self.nested(PlanBuilder::not, true);
                self.once(inner)?;
                self.end();
            }
        }
        Ok(())
    }

    /// Before a `not` or `any` at the top level, bind the handles it reads
    /// that the open match also reads at the top level: one handle is one
    /// variable, the top-level one.
    fn bind_top_reads(&mut self, condition: &Condition) -> Result<(), Diagnostic> {
        if self.depth() > 0 {
            return Ok(());
        }
        let mut values = Vec::new();
        condition.visit_reads(true, &mut |_, _, _| {}, &mut |value, _, _| {
            visit_values(value, &mut |value| values.push(value.clone()));
        });
        for value in values {
            if self.top.contains(&value_key(&value)) && !self.bound(&value) {
                self.operand(&value)?;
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
            .any(|scope| scope.conditions.contains_key(&key))
        {
            return Ok(());
        }
        self.scopes
            .last_mut()
            .expect("the leading scope")
            .conditions
            .insert(key, self.owner);
        self.open();
        let fresh = std::mem::replace(&mut self.fresh, true);
        let emitted = self.condition(condition);
        self.fresh = fresh;
        emitted
    }

    /// A thing's key and conditions, each once.
    fn emit_conditions(&mut self, thing: &Thing) -> Result<(), Diagnostic> {
        // A refinement in scope has its conditions where it was matched.
        if self.in_scope(thing) {
            return Ok(());
        }
        self.refined.insert(refinement(thing));
        // A dropped thing matched afresh: its conditions hold for the new
        // thing, so its own handles they read are bound afresh, not as on
        // the dropped thing's row. A handle of a kept thing keeps what it
        // read.
        if self.dropped.contains(&identity(thing)) {
            for condition in thing.conditions.iter() {
                condition.visit_reads(false, &mut |_, _, _| {}, &mut |value, _, _| {
                    forget(&mut self.operands, value, identity(thing))
                });
            }
        }
        let owner = self.thing(thing)?;
        if let Root::Matched {
            key: Some((attribute, value)),
            ..
        } = thing.root.as_ref()
            && self.keyed.insert(identity(thing))
        {
            self.open();
            let fresh = std::mem::replace(&mut self.fresh, true);
            self.builder.step_key(thing.type_id(), attribute);
            let field = self.builder.field(owner, attribute.clone());
            let value = self.operand(value);
            self.fresh = fresh;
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
    /// (`query_plan_step_narrowed_early`) or a thing used before the step
    /// that creates it (`query_plan_step_not_created`); plan validation runs
    /// when the recording is built.
    pub fn record(&self) -> Result<Recorded, Diagnostic> {
        let node = self.0.as_ref();
        if matches!(&node.shape, Shape::Rows(columns) if columns.is_empty()) {
            let code = ErrorCode::QUERY_PLAN_OUTPUT_LIMIT;
            return Err(Diagnostic::new(code, code.message()));
        }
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
                "a count, exists or reduce decides the result only as the last step of a plan",
            ));
        }
        let writes = node.stages.iter().any(Stage::writes);
        // TypeDB answers a collect after a write, but the model fetch reads
        // a collected column with plans of their own that would run the
        // write again: the library's limit.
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

        let mut flatten = Flatten::new();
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
        while answer > 0 && matches!(node.stages[answer - 1], Stage::Sort(_) | Stage::Match(_)) {
            answer -= 1;
        }
        let mut windowed = false;
        for (index, stage) in node.stages.iter().enumerate() {
            if index == 0 || !matches!(node.stages[index - 1], Stage::Match(_)) {
                flatten.top = node.segment_handles(index, answer);
            }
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
            }
            if node.answer_select == Some(index) {
                continue;
            }
            let mut things = write_inputs(stage);
            match stage {
                Stage::Match(mentioned) => things.extend(mentioned.iter().cloned()),
                Stage::Select(columns) => {
                    for column in columns {
                        match column {
                            Column::Model(thing) => things.push(thing.clone()),
                            Column::Value(value) if !flatten.bound(value) => {
                                owners(value, &mut things);
                            }
                            // Matched in its `try` below, or by the answer.
                            Column::Optional(_) | Column::Collect(_) | Column::Value(_) => {}
                        }
                    }
                }
                Stage::Sort(terms) => {
                    for (value, _) in terms.iter().filter(|(value, _)| !flatten.bound(value)) {
                        // An optional column's thing keeps its `try`.
                        visit_owners(value, &mut |owner, _| {
                            if !node.shape.optional_models().any(|t| t.same(owner)) {
                                things.push(owner.clone());
                            }
                        });
                    }
                }
                _ => {}
            }
            flatten.join(&things)?;
            if !matches!(stage, Stage::Match(_)) {
                flatten.end_conditions();
            }
            match stage {
                Stage::Match(_) => {}
                Stage::Select(columns) => {
                    let mut selected = Vec::with_capacity(columns.len());
                    for column in columns {
                        match column {
                            Column::Model(thing) => selected.push(flatten.thing(thing)?),
                            Column::Optional(thing) => {
                                if !flatten.things.contains_key(&identity(thing)) {
                                    flatten.optional(thing, &[])?;
                                }
                                selected.push(flatten.thing(thing)?);
                            }
                            Column::Value(value) => selected.push(flatten.binding(value)?),
                            // Read after the answer's window: rows are the
                            // other columns'.
                            Column::Collect(_) => {}
                        }
                    }
                    flatten.builder.select(selected.clone());
                    flatten.drop_things(|binding| selected.contains(&binding));
                    flatten.operands.retain(|_, operand| match operand {
                        QueryOperand::Binding { binding } => selected.contains(binding),
                        _ => true,
                    });
                }
                Stage::Distinct => {
                    flatten.builder.distinct();
                }
                Stage::Sort(terms) => flatten.sort(terms)?,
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
                    flatten.deleted.push((identity(thing), binding));
                    flatten.drop_things(|kept| kept != binding);
                }
                Stage::Create {
                    thing,
                    put,
                    fields,
                    players,
                } => {
                    let operands = flatten.bind_values(None, fields, &anchors)?;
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
                    flatten.scopes[0].things.push(identity(thing));
                    for ((field, _), operand) in fields.iter().zip(operands) {
                        flatten.builder.thing_field(binding, field.clone(), operand);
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
            if !matches!(stage, Stage::Match(_)) {
                flatten.closed = true;
            }
        }
        if answer == node.stages.len() {
            if node
                .stages
                .last()
                .is_none_or(|stage| !matches!(stage, Stage::Match(_)))
            {
                flatten.top = node.segment_handles(answer, answer);
            }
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
    ) -> Result<Recorded, Diagnostic> {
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
            Shape::Count(_) => {
                self.builder.count();
                (StepResult::Count, Models::None)
            }
            // A write answers whether it ran on any row from its count.
            Shape::Exists(_) if writes => {
                self.builder.count();
                (StepResult::Exists, Models::None)
            }
            Shape::Exists(_) => {
                self.builder.exists();
                (StepResult::Exists, Models::None)
            }
            Shape::Reduce {
                groups, reducers, ..
            } => {
                self.read_answer(&node.shape)?;
                let groups = groups
                    .iter()
                    .map(|value| self.binding(value))
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                let inputs = reducers
                    .iter()
                    .map(|(reducer, value)| {
                        let input = match value {
                            Some(value) => Some(self.binding(value)?),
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
                        .map(|value| (value, FieldRead::Value)),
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
            Stage::Match(_) | Stage::Distinct | Stage::Limit(_) | Stage::Offset(_) => {}
            Stage::CreateRows { .. } => unreachable!("standalone rows"),
        }
        reads
    }
}

impl Stage {
    fn writes(&self) -> bool {
        !matches!(
            self,
            Stage::Match(_)
                | Stage::Select(_)
                | Stage::Distinct
                | Stage::Sort(_)
                | Stage::Limit(_)
                | Stage::Offset(_)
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
                        builder.step_field(
                            OwnsFactId::new(thing.type_id().clone(), attribute.clone())
                                .expect("thing owner"),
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
            let operand = if let Some(operand) = self.operands.get(&value_key(value)) {
                operand.clone()
            } else {
                let bound = |thing: &&Thing| self.things.contains_key(&identity(thing));
                let site = owner
                    .filter(|thing| matches!(thing.root.as_ref(), Root::Matched { .. }))
                    .filter(bound)
                    .or_else(|| anchors.iter().find(bound))
                    .cloned();
                match site {
                    Some(site) if !self.closed => {
                        let site =
                            Site::new(self.thing(&site)?, field.attribute().label().as_str());
                        let binding = self.builder.let_value(
                            site,
                            Expr::Operand(QueryOperand::Literal {
                                value: literal.clone(),
                            }),
                        );
                        let operand = QueryOperand::Binding { binding };
                        self.operands.insert(value_key(value), operand.clone());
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
        let mut things: Vec<Thing> = shape_things(&node.shape);
        let reads = Reads::result(&node.shape);
        for value in reads.values().filter(|value| !self.bound(value)) {
            visit_owners(value, &mut |owner, _| {
                if !optional.iter().any(|thing| thing.same(owner)) {
                    things.push(owner.clone());
                }
            });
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
        // Constants alone are bound where the answer joins: the window,
        // count or exists after them runs on the one row their `let` makes.
        if self.things.is_empty() && self.operands.is_empty() {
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
        // A cross's things are its step's columns, matched where it is.
        for (left, right) in &node.crosses {
            if let (Some(left), Some(right)) = (
                self.things.get(&identity(left)),
                self.things.get(&identity(right)),
            ) {
                self.builder.cross(*left, *right);
            }
        }
        Ok(())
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
        self.nested(PlanBuilder::optional, false);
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
        let key = value_key(value);
        if let Some(operand) = self.operands.get(&key) {
            return Ok(operand.clone());
        }
        if usage == FieldRead::GroupKey
            || matches!(
                value.0.as_ref(),
                ValueNode::Literal(_) | ValueNode::Field { optional: true, .. }
            )
        {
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
    /// read as [`Thing::optional_field`].
    fn sort(&mut self, terms: &[(Value, OrderDirection)]) -> Result<(), Diagnostic> {
        let mut keys = Vec::with_capacity(terms.len());
        for (value, direction) in terms {
            let operand = match value.0.as_ref() {
                ValueNode::Field {
                    thing, attribute, ..
                } if !self.bound(value) && self.in_try.contains(&identity(thing)) => {
                    let owner = self.thing(thing)?;
                    self.open();
                    let operand = QueryOperand::Binding {
                        binding: self.optional_field(owner, attribute),
                    };
                    self.keep(value, operand.clone());
                    operand
                }
                _ => self.operand(value)?,
            };
            let key = self.bind_operand(value, operand);
            keys.push(OrderTerm::new(key, *direction));
        }
        self.builder.step_sort(keys);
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
        if !self.things.is_empty() || !self.operands.is_empty() {
            self.closed = true;
        }
        for (value, usage) in reads.values {
            self.read_operand(&value, usage)?;
        }
        Ok(())
    }
}
