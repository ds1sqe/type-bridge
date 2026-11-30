//! Statements written as steps on the plan object.
//!
//! The plan builder handle is also a step list under construction. Things,
//! values, conditions and steps are immutable core step values
//! ([`type_bridge_contract::query_steps`]) named by dense ids, like the
//! builder's identities and values, which they reuse: a step thing has a
//! registered type, a field a registered ownership, a literal a registered
//! value. [`type_bridge_plan_builder_build_step`] records a step through the
//! same core flatten every SDK uses and builds it into a program under a
//! schema package; the program explains without a connection and stages on
//! a direct or proxy transaction.
//!
//! As with the builder, calls never fail on content: the first invalid id
//! or constant is kept and reported when a step is built.

use super::*;
use type_bridge_contract::query_plan::OrderDirection;
use type_bridge_contract::query_steps::{
    Column, Condition, Step, Thing, Value, insert, insert_many, plan, put, put_many, select,
};
use type_bridge_orm::step_program::{StagedStep, StepProgram};

/// Thing roots accepted by [`type_bridge_plan_step_thing`].
pub const TYPE_BRIDGE_PLAN_STEP_EXACT: u32 = 1;
pub const TYPE_BRIDGE_PLAN_STEP_SUBTYPES: u32 = 2;

/// Column kinds accepted by [`type_bridge_plan_step_select`].
pub const TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL: u32 = 1;
pub const TYPE_BRIDGE_PLAN_STEP_COLUMN_OPTIONAL: u32 = 2;
pub const TYPE_BRIDGE_PLAN_STEP_COLUMN_VALUE: u32 = 3;
pub const TYPE_BRIDGE_PLAN_STEP_COLUMN_COLLECT: u32 = 4;

/// Results accepted by [`type_bridge_plan_step_result`].
pub const TYPE_BRIDGE_PLAN_STEP_FIRST: u32 = 1;
pub const TYPE_BRIDGE_PLAN_STEP_ONE: u32 = 2;
pub const TYPE_BRIDGE_PLAN_STEP_COUNT: u32 = 3;
pub const TYPE_BRIDGE_PLAN_STEP_EXISTS: u32 = 4;

/// A row cell of [`type_bridge_plan_step_insert_rows`] whose field the row
/// omits.
pub const TYPE_BRIDGE_PLAN_STEP_NO_VALUE: u32 = u32::MAX;
/// Sort directions accepted by [`type_bridge_plan_step_sort`].
pub const TYPE_BRIDGE_PLAN_STEP_ASCENDING: u32 = 1;
pub const TYPE_BRIDGE_PLAN_STEP_DESCENDING: u32 = 2;

/// The step values recorded on one plan object.
#[derive(Default)]
pub(crate) struct StepValues {
    things: Vec<Option<Thing>>,
    values: Vec<Option<Value>>,
    conditions: Vec<Option<Condition>>,
    steps: Vec<Option<Step>>,
}

/// A statement built under a schema package.
pub struct TypeBridgeStepProgram {
    program: Arc<StepProgram>,
    /// The package whose projection and registry give its models.
    package: Arc<crate::abi::SchemaPackageState>,
    registry: Arc<type_bridge_orm::_registry::DescriptorRegistry>,
}

/// A statement staged on a transaction; its outcome resolves after commit.
pub struct TypeBridgeStagedStep {
    staged: StagedStep,
    program: Arc<StepProgram>,
    package: Arc<crate::abi::SchemaPackageState>,
    registry: Arc<type_bridge_orm::_registry::DescriptorRegistry>,
    origin: type_bridge_orm::ProjectedQueryOrigin,
}

impl TypeBridgePlanBuilder {
    fn step_thing(&mut self, id: u32) -> Option<Thing> {
        self.get(|b| &b.steps.things, id)
    }

    fn step_value(&mut self, id: u32) -> Option<Value> {
        self.get(|b| &b.steps.values, id)
    }

    fn step_condition(&mut self, id: u32) -> Option<Condition> {
        self.get(|b| &b.steps.conditions, id)
    }

    fn step_of(&mut self, id: u32) -> Option<Step> {
        self.get(|b| &b.steps.steps, id)
    }

    fn constant<T>(&mut self, value: Option<T>) -> Option<T> {
        if value.is_none() {
            self.fail(constant_invalid());
        }
        value
    }

    fn push_thing(&mut self, thing: Option<Thing>) -> u32 {
        push(&mut self.steps.things, thing)
    }

    fn push_value(&mut self, value: Option<Value>) -> u32 {
        push(&mut self.steps.values, value)
    }

    fn push_condition(&mut self, condition: Option<Condition>) -> u32 {
        push(&mut self.steps.conditions, condition)
    }

    fn push_step(&mut self, step: Option<Step>) -> u32 {
        push(&mut self.steps.steps, step)
    }

    /// Field assignments: registered ownerships paired with step values.
    fn assignments(&mut self, fields: &[u32], values: &[u32]) -> Option<Vec<(OwnsFactId, Value)>> {
        let mut out = Some(Vec::with_capacity(fields.len()));
        for (field, value) in fields.iter().zip(values) {
            match (self.field_id(*field), self.step_value(*value), out.as_mut()) {
                (Some(field), Some(value), Some(list)) => list.push((field, value)),
                _ => out = None,
            }
        }
        out
    }
}

/// Run a call that writes two ids, fenced like [`run`].
///
/// # Safety
/// As [`run`]; both outputs name one writable, possibly unaligned, slot.
unsafe fn run_two(
    builder: *mut TypeBridgePlanBuilder,
    first: *mut u32,
    second: *mut u32,
    inputs: &[(*const c_void, usize)],
    call: impl FnOnce(&mut TypeBridgePlanBuilder) -> (u32, u32),
) -> TypeBridgeStatus {
    let mut fenced = inputs.to_vec();
    fenced.push((second.cast_const().cast(), size_of::<u32>()));
    // SAFETY: the second slot is fenced against the first and every input.
    if let Err(status) = unsafe { enter(builder, Some(first), &fenced) } {
        return status;
    }
    if second.is_null() {
        return TypeBridgeStatus::InvalidArgument;
    }
    // SAFETY: writable by contract and disjoint from every fenced range.
    unsafe { second.write_unaligned(0) };
    guarded(|| {
        // SAFETY: a live handle, fenced against both output slots.
        let recorder = unsafe { &mut *builder };
        if let Err(status) = recorder.require_open() {
            return status;
        }
        let (a, b) = call(recorder);
        // SAFETY: both slots were fenced and cleared above.
        unsafe {
            first.write_unaligned(a);
            second.write_unaligned(b);
        }
        TypeBridgeStatus::Ok
    })
}

/// Name things of the registered type: `mode` is EXACT or SUBTYPES.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_thing(
    builder: *mut TypeBridgePlanBuilder,
    mode: u32,
    type_id: u32,
    out_thing: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_thing), &[], |b| {
            let root = match mode {
                TYPE_BRIDGE_PLAN_STEP_EXACT => Some(Thing::exact as fn(TypeId) -> Thing),
                TYPE_BRIDGE_PLAN_STEP_SUBTYPES => Some(Thing::subtypes as fn(TypeId) -> Thing),
                _ => None,
            };
            let root = b.constant(root);
            let thing = match (root, b.type_id(type_id)) {
                (Some(root), Some(type_id)) => Some(root(type_id)),
                _ => None,
            };
            b.push_thing(thing)
        })
    }
}

/// Name the thing of the registered type whose key `field` equals the step
/// value `value`. A literal identifies at most one thing. A field value
/// joins the lookup to its owner. Build checks the key ownership.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_thing_key(
    builder: *mut TypeBridgePlanBuilder,
    type_id: u32,
    field: u32,
    value: u32,
    out_thing: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_thing), &[], |b| {
            let thing = match (b.type_id(type_id), b.field_id(field), b.step_value(value)) {
                (Some(type_id), Some(field), Some(value)) => {
                    Some(Thing::get(type_id, field.attribute().clone(), value))
                }
                _ => None,
            };
            b.push_thing(thing)
        })
    }
}

/// The same thing, also satisfying `condition`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_thing_and(
    builder: *mut TypeBridgePlanBuilder,
    thing: u32,
    condition: u32,
    out_thing: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_thing), &[], |b| {
            let refined = match (b.step_thing(thing), b.step_condition(condition)) {
                (Some(thing), Some(condition)) => Some(thing.and(condition)),
                _ => None,
            };
            b.push_thing(refined)
        })
    }
}

/// The value of a step thing's registered field.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_field(
    builder: *mut TypeBridgePlanBuilder,
    thing: u32,
    field: u32,
    out_value: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_value), &[], |b| {
            let value = match (b.step_thing(thing), b.field_id(field)) {
                (Some(thing), Some(field)) => Some(thing.field(field.attribute().clone())),
                _ => None,
            };
            b.push_value(value)
        })
    }
}

/// A registered value as a step value; it travels as a parameter.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_literal(
    builder: *mut TypeBridgePlanBuilder,
    value: u32,
    out_value: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_value), &[], |b| {
            let literal = b.get(|b| &b.values, value).map(Value::literal);
            b.push_value(literal)
        })
    }
}

/// A step thing's IID.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_iid(
    builder: *mut TypeBridgePlanBuilder,
    thing: u32,
    out_value: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_value), &[], |b| {
            let value = b.step_thing(thing).map(|thing| thing.iid());
            b.push_value(value)
        })
    }
}

/// `left op right` over step values; `op` is a TYPE_BRIDGE_PLAN_ARITH_* constant.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_arith(
    builder: *mut TypeBridgePlanBuilder,
    op: u32,
    left: u32,
    right: u32,
    out_value: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_value), &[], |b| {
            let op = match op {
                1 => Some(ArithOp::Add),
                2 => Some(ArithOp::Sub),
                3 => Some(ArithOp::Mul),
                4 => Some(ArithOp::Div),
                5 => Some(ArithOp::Mod),
                6 => Some(ArithOp::Pow),
                _ => None,
            };
            let op = b.constant(op);
            let value = match (op, b.step_value(left), b.step_value(right)) {
                (Some(op), Some(left), Some(right)) => Some(Value::arith(op, left, right)),
                _ => None,
            };
            b.push_value(value)
        })
    }
}

/// `left comparator right` over step values; `comparator` is a
/// TYPE_BRIDGE_PLAN_COMPARATOR_* constant.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_compare(
    builder: *mut TypeBridgePlanBuilder,
    left: u32,
    comparator: u32,
    right: u32,
    out_condition: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_condition), &[], |b| {
            let comparator = match comparator {
                1 => Some(ValueComparator::Equal),
                2 => Some(ValueComparator::NotEqual),
                3 => Some(ValueComparator::Less),
                4 => Some(ValueComparator::LessOrEqual),
                5 => Some(ValueComparator::Greater),
                6 => Some(ValueComparator::GreaterOrEqual),
                _ => None,
            };
            let comparator = b.constant(comparator);
            let condition = match (b.step_value(left), comparator, b.step_value(right)) {
                (Some(left), Some(comparator), Some(right)) => {
                    Some(left.compare(comparator, &right))
                }
                _ => None,
            };
            b.push_condition(condition)
        })
    }
}

/// The relation thing links the player thing in the registered role.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_links(
    builder: *mut TypeBridgePlanBuilder,
    relation: u32,
    role: u32,
    player: u32,
    out_condition: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_condition), &[], |b| {
            let condition = match (
                b.step_thing(relation),
                b.role_id(role),
                b.step_thing(player),
            ) {
                (Some(relation), Some(role), Some(player)) => Some(relation.links(role, &player)),
                _ => None,
            };
            b.push_condition(condition)
        })
    }
}

/// The thing owns (`present` 1) or lacks (`present` 0) a value of the
/// registered field.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_has(
    builder: *mut TypeBridgePlanBuilder,
    thing: u32,
    field: u32,
    present: u8,
    out_condition: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_condition), &[], |b| {
            let present = b.constant(match present {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            });
            let condition = match (b.step_thing(thing), b.field_id(field), present) {
                (Some(thing), Some(field), Some(true)) => {
                    Some(thing.has(field.attribute().clone()))
                }
                (Some(thing), Some(field), Some(false)) => {
                    Some(thing.lacks(field.attribute().clone()))
                }
                _ => None,
            };
            b.push_condition(condition)
        })
    }
}

/// The condition does not hold.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_not(
    builder: *mut TypeBridgePlanBuilder,
    condition: u32,
    out_condition: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_condition), &[], |b| {
            let negated = b.step_condition(condition).map(|condition| condition.not());
            b.push_condition(negated)
        })
    }
}

/// At least one of `count` conditions holds.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_any(
    builder: *mut TypeBridgePlanBuilder,
    conditions: *const u32,
    count: usize,
    out_condition: *mut u32,
) -> TypeBridgeStatus {
    let range = match id_range(conditions, count) {
        Ok(range) => range,
        Err(status) => return status,
    };
    // SAFETY: the array is read only after the pointer contract holds.
    unsafe {
        run(builder, Some(out_condition), &[range], |b| {
            let any = ids(conditions, count)
                .into_iter()
                .map(|id| b.step_condition(id))
                .collect::<Option<Vec<_>>>()
                .map(Condition::any);
            b.push_condition(any)
        })
    }
}

/// The thing as a statement: rows of its model.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_of(
    builder: *mut TypeBridgePlanBuilder,
    thing: u32,
    out_step: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_step), &[], |b| {
            let step = b.step_thing(thing).map(|thing| thing.step());
            b.push_step(step)
        })
    }
}

/// Write `count` registered fields of the thing from step values, once per
/// matched row; the statement answers the models it wrote.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_set(
    builder: *mut TypeBridgePlanBuilder,
    thing: u32,
    fields: *const u32,
    values: *const u32,
    count: usize,
    out_step: *mut u32,
) -> TypeBridgeStatus {
    let ranges = match (id_range(fields, count), id_range(values, count)) {
        (Ok(fields), Ok(values)) => [fields, values],
        (Err(status), _) | (_, Err(status)) => return status,
    };
    // SAFETY: both arrays are read only after the pointer contract holds.
    unsafe {
        run(builder, Some(out_step), &ranges, |b| {
            let thing = b.step_thing(thing);
            let assignments = b.assignments(&ids(fields, count), &ids(values, count));
            let step = match (thing, assignments) {
                (Some(thing), Some(assignments)) => Some(thing.set(assignments)),
                _ => None,
            };
            b.push_step(step)
        })
    }
}

/// Remove `count` registered fields from the thing once per matched row;
/// the statement answers the models it wrote. A thing already without a
/// field is kept.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_unset(
    builder: *mut TypeBridgePlanBuilder,
    thing: u32,
    fields: *const u32,
    count: usize,
    out_step: *mut u32,
) -> TypeBridgeStatus {
    let range = match id_range(fields, count) {
        Ok(range) => range,
        Err(status) => return status,
    };
    // SAFETY: the array is read only after the pointer contract holds.
    unsafe {
        run(builder, Some(out_step), &[range], |b| {
            let thing = b.step_thing(thing);
            let mut owns = Some(Vec::with_capacity(count));
            for field in ids(fields, count) {
                match (b.field_id(field), owns.as_mut()) {
                    (Some(field), Some(list)) => list.push(field),
                    _ => owns = None,
                }
            }
            let step = match (thing, owns) {
                (Some(thing), Some(owns)) => Some(thing.unset(owns)),
                _ => None,
            };
            b.push_step(step)
        })
    }
}

/// Insert (`put` 0) or put (`put` 1) one thing of the registered type per
/// row: `values` holds `row_count` rows of `field_count` step values, one
/// per field, and TYPE_BRIDGE_PLAN_STEP_NO_VALUE omits that field from its
/// row. The values are literals; the statement is one of its own and
/// answers the models in row order.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn type_bridge_plan_step_insert_rows(
    builder: *mut TypeBridgePlanBuilder,
    type_id: u32,
    put_flag: u8,
    fields: *const u32,
    field_count: usize,
    values: *const u32,
    row_count: usize,
    out_step: *mut u32,
) -> TypeBridgeStatus {
    let Some(cells) = field_count.checked_mul(row_count) else {
        return TypeBridgeStatus::InvalidArgument;
    };
    let ranges = match (id_range(fields, field_count), id_range(values, cells)) {
        (Ok(fields), Ok(values)) => [fields, values],
        (Err(status), _) | (_, Err(status)) => return status,
    };
    // SAFETY: both arrays are read only after the pointer contract holds.
    unsafe {
        run(builder, Some(out_step), &ranges, |b| {
            let create = b.constant(match put_flag {
                0 => Some(insert_many as fn(_, _) -> Step),
                1 => Some(put_many as fn(_, _) -> Step),
                _ => None,
            });
            let type_id = b.type_id(type_id);
            let fields = ids(fields, field_count);
            let values = ids(values, cells);
            let mut rows = Some(Vec::with_capacity(row_count));
            for row in values.chunks(field_count.max(1)).take(row_count) {
                let present: Vec<(u32, u32)> = fields
                    .iter()
                    .zip(row)
                    .filter(|(_, value)| **value != TYPE_BRIDGE_PLAN_STEP_NO_VALUE)
                    .map(|(field, value)| (*field, *value))
                    .collect();
                let (row_fields, row_values): (Vec<u32>, Vec<u32>) = present.into_iter().unzip();
                match (b.assignments(&row_fields, &row_values), rows.as_mut()) {
                    (Some(row), Some(list)) => list.push(row),
                    _ => rows = None,
                }
            }
            if field_count == 0 {
                rows = rows.map(|_| vec![vec![]; row_count]);
            }
            let step = match (create, type_id, rows) {
                (Some(create), Some(type_id), Some(rows)) => Some(create(type_id, rows)),
                _ => None,
            };
            b.push_step(step)
        })
    }
}

/// Delete the thing once per matched row; the statement answers the
/// deleted models.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_delete(
    builder: *mut TypeBridgePlanBuilder,
    thing: u32,
    out_step: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_step), &[], |b| {
            let step = b.step_thing(thing).map(|thing| thing.delete());
            b.push_step(step)
        })
    }
}

/// Insert (`put` 0) or put (`put` 1) a thing of the registered type with
/// `field_count` fields from step values and `player_count` role players;
/// returns the step and the thing it creates.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn type_bridge_plan_step_insert(
    builder: *mut TypeBridgePlanBuilder,
    type_id: u32,
    put_flag: u8,
    fields: *const u32,
    values: *const u32,
    field_count: usize,
    roles: *const u32,
    players: *const u32,
    player_count: usize,
    out_step: *mut u32,
    out_thing: *mut u32,
) -> TypeBridgeStatus {
    let ranges = match (
        id_range(fields, field_count),
        id_range(values, field_count),
        id_range(roles, player_count),
        id_range(players, player_count),
    ) {
        (Ok(a), Ok(b), Ok(c), Ok(d)) => [a, b, c, d],
        _ => return TypeBridgeStatus::InvalidArgument,
    };
    // SAFETY: the arrays are read only after the pointer contract holds.
    unsafe {
        run_two(builder, out_step, out_thing, &ranges, |b| {
            let create = b.constant(match put_flag {
                0 => Some(insert as fn(_, _, _) -> (Step, Thing)),
                1 => Some(put as fn(_, _, _) -> (Step, Thing)),
                _ => None,
            });
            let type_id = b.type_id(type_id);
            let assignments = b.assignments(&ids(fields, field_count), &ids(values, field_count));
            let mut cast = Some(Vec::with_capacity(player_count));
            for (role, player) in ids(roles, player_count)
                .into_iter()
                .zip(ids(players, player_count))
            {
                match (b.role_id(role), b.step_thing(player), cast.as_mut()) {
                    (Some(role), Some(player), Some(list)) => list.push((role, player)),
                    _ => cast = None,
                }
            }
            let (step, thing) = match (create, type_id, assignments, cast) {
                (Some(create), Some(type_id), Some(fields), Some(players)) => {
                    let (step, thing) = create(type_id, fields, players);
                    (Some(step), Some(thing))
                }
                _ => (None, None),
            };
            (b.push_step(step), b.push_thing(thing))
        })
    }
}

/// Select `count` columns as the result, one tuple per row: each a step
/// thing's model (MODEL), an optional model (OPTIONAL), a step value
/// (VALUE) or the models of a step thing that match with the row
/// (COLLECT).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_select(
    builder: *mut TypeBridgePlanBuilder,
    kinds: *const u32,
    columns: *const u32,
    count: usize,
    out_step: *mut u32,
) -> TypeBridgeStatus {
    let ranges = match (id_range(kinds, count), id_range(columns, count)) {
        (Ok(kinds), Ok(columns)) => [kinds, columns],
        (Err(status), _) | (_, Err(status)) => return status,
    };
    // SAFETY: both arrays are read only after the pointer contract holds.
    unsafe {
        run(builder, Some(out_step), &ranges, |b| {
            let mut out = Some(Vec::with_capacity(count));
            for (kind, id) in ids(kinds, count).into_iter().zip(ids(columns, count)) {
                let column = match kind {
                    TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL => b.step_thing(id).map(Column::Model),
                    TYPE_BRIDGE_PLAN_STEP_COLUMN_OPTIONAL => b.step_thing(id).map(Column::Optional),
                    TYPE_BRIDGE_PLAN_STEP_COLUMN_VALUE => b.step_value(id).map(Column::Value),
                    TYPE_BRIDGE_PLAN_STEP_COLUMN_COLLECT => b.step_thing(id).map(Column::Collect),
                    _ => b.constant(None),
                };
                match (column, out.as_mut()) {
                    (Some(column), Some(list)) => list.push(column),
                    _ => out = None,
                }
            }
            let step = out.map(select);
            b.push_step(step)
        })
    }
}

/// Order the step's rows by `count` step values, each ASCENDING or
/// DESCENDING, the first most significant.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_sort(
    builder: *mut TypeBridgePlanBuilder,
    step: u32,
    values: *const u32,
    directions: *const u32,
    count: usize,
    out_step: *mut u32,
) -> TypeBridgeStatus {
    let ranges = match (id_range(values, count), id_range(directions, count)) {
        (Ok(values), Ok(directions)) => [values, directions],
        (Err(status), _) | (_, Err(status)) => return status,
    };
    // SAFETY: both arrays are read only after the pointer contract holds.
    unsafe {
        run(builder, Some(out_step), &ranges, |b| {
            let base = b.step_of(step);
            let mut terms = Some(Vec::with_capacity(count));
            for (value, direction) in ids(values, count).into_iter().zip(ids(directions, count)) {
                let direction = b.constant(match direction {
                    TYPE_BRIDGE_PLAN_STEP_ASCENDING => Some(OrderDirection::Ascending),
                    TYPE_BRIDGE_PLAN_STEP_DESCENDING => Some(OrderDirection::Descending),
                    _ => None,
                });
                match (b.step_value(value), direction, terms.as_mut()) {
                    (Some(value), Some(direction), Some(list)) => list.push((value, direction)),
                    _ => terms = None,
                }
            }
            let sorted = match (base, terms) {
                (Some(base), Some(terms)) => Some(base.sort(terms)),
                _ => None,
            };
            b.push_step(sorted)
        })
    }
}

/// Skip the step's first `rows` sorted rows.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_offset(
    builder: *mut TypeBridgePlanBuilder,
    step: u32,
    rows: u64,
    out_step: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_step), &[], |b| {
            let step = b.step_of(step).map(|step| step.offset(rows));
            b.push_step(step)
        })
    }
}

/// Keep at most `rows` of the step's sorted rows.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_limit(
    builder: *mut TypeBridgePlanBuilder,
    step: u32,
    rows: u64,
    out_step: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_step), &[], |b| {
            let step = b.step_of(step).map(|step| step.limit(rows));
            b.push_step(step)
        })
    }
}

/// End the step in a result: FIRST (at most one row), ONE (exactly one),
/// COUNT (the rows read, or written by a write) or EXISTS (a read matched).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_result(
    builder: *mut TypeBridgePlanBuilder,
    step: u32,
    result: u32,
    out_step: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_step), &[], |b| {
            let narrow = b.constant(match result {
                TYPE_BRIDGE_PLAN_STEP_FIRST => Some(Step::first as fn(&Step) -> Step),
                TYPE_BRIDGE_PLAN_STEP_ONE => Some(Step::one as fn(&Step) -> Step),
                TYPE_BRIDGE_PLAN_STEP_COUNT => Some(Step::count as fn(&Step) -> Step),
                TYPE_BRIDGE_PLAN_STEP_EXISTS => Some(Step::exists as fn(&Step) -> Step),
                _ => None,
            });
            let step = match (b.step_of(step), narrow) {
                (Some(step), Some(narrow)) => Some(narrow(&step)),
                _ => None,
            };
            b.push_step(step)
        })
    }
}

/// Join `count` steps into one statement: their stages run in order and
/// the last step is the result.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_join(
    builder: *mut TypeBridgePlanBuilder,
    steps: *const u32,
    count: usize,
    out_step: *mut u32,
) -> TypeBridgeStatus {
    let range = match id_range(steps, count) {
        Ok(range) => range,
        Err(status) => return status,
    };
    // SAFETY: the array is read only after the pointer contract holds.
    unsafe {
        run(builder, Some(out_step), &[range], |b| {
            let joined = ids(steps, count)
                .into_iter()
                .map(|id| b.step_of(id))
                .collect::<Option<Vec<_>>>()
                .map(|steps| plan(&steps));
            b.push_step(joined)
        })
    }
}

/// Record `step` and build it under `package`: its plan and, when it
/// answers models, the statements that fetch them. The first invalid C
/// argument, else the recording's or the plan's validation failure, is
/// returned as diagnostics. Free the program with
/// `type_bridge_step_program_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_builder_build_step(
    builder: *const TypeBridgePlanBuilder,
    step: u32,
    package: *const TypeBridgeSchemaPackage,
    out_program: *mut *mut TypeBridgeStepProgram,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let inputs = |outputs: &DirectOutputPreflight| {
        if !builder.is_null() {
            outputs.check_bytes(builder.cast(), size_of::<TypeBridgePlanBuilder>())?;
            // SAFETY: the caller lends this live builder and its captured package.
            unsafe { &*builder }.check_borrowed_ranges(outputs)?;
        }
        outputs.check_object_kind(GENERATED_INPUT_SCHEMA_PACKAGE, package.cast())?;
        if !package.is_null() {
            // SAFETY: the complete package object was fenced above.
            outputs.check_package_borrowed_ranges(unsafe { &*package }.state())?;
        }
        Ok(())
    };
    // SAFETY: the outputs are fenced against the builder and package first.
    if let Err(status) = unsafe { prepare_handle_outputs(out_program, out_diagnostics, inputs) } {
        return status;
    }
    if builder.is_null() || package.is_null() {
        return TypeBridgeStatus::InvalidArgument;
    }
    guarded(|| {
        // SAFETY: live handles by contract.
        let (builder, package) = unsafe { (&*builder, &*package) };
        if let Some(error) = &builder.error {
            return return_execution_error(error.clone(), out_diagnostics);
        }
        // The step list's tokens name the package it captured, as for build.
        if builder.package.as_ref().is_some_and(|captured| {
            !crate::projected_value::same_package_brand(captured, package.state())
        }) {
            return return_execution_error(
                SdkExecutionDiagnostic::generated_token_package_mismatch(),
                out_diagnostics,
            );
        }
        let Some(Some(step)) = usize::try_from(step)
            .ok()
            .and_then(|index| builder.steps.steps.get(index))
        else {
            return return_execution_error(id_unknown(), out_diagnostics);
        };
        let program = step
            .record()
            .map_err(|error| contract_error(&error, "the statement cannot be recorded"))
            .and_then(|recorded| {
                let registry = package
                    .state()
                    .installed_projection
                    .shared_match_registry()
                    .map_err(|_| {
                        invalid(
                            ErrorCode::PLAN_MODEL_REGISTRY_INVALID,
                            "The captured model registry is invalid",
                        )
                    })?;
                StepProgram::new(Arc::clone(&registry), recorded)
                    .map(|program| (program, registry))
                    .map_err(|error| contract_error(&error, "the statement is invalid"))
            });
        match program {
            Ok((program, registry)) => {
                let handle = Box::new(TypeBridgeStepProgram {
                    program: Arc::new(program),
                    package: Arc::clone(package.state()),
                    registry,
                });
                // SAFETY: the output slot was fenced and initialized above.
                unsafe { out_program.write_unaligned(Box::into_raw(handle)) };
                TypeBridgeStatus::Ok
            }
            Err(error) => return_execution_error(error, out_diagnostics),
        }
    })
}

/// Explain a step program as owned canonical
/// `typebridge.execution-program-explanation/v1` JSON: the program every
/// target runs. Performs no I/O. Close the buffer with
/// `type_bridge_canonical_bytes_close`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_step_program_explain(
    program: *const TypeBridgeStepProgram,
    out_bytes: *mut *mut crate::canonical_archive::TypeBridgeCanonicalBytes,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let inputs = |outputs: &DirectOutputPreflight| {
        if program.is_null() {
            return Ok(());
        }
        outputs.check_bytes(program.cast(), size_of::<TypeBridgeStepProgram>())
    };
    // SAFETY: the outputs are fenced against the program first.
    if let Err(status) = unsafe { prepare_handle_outputs(out_bytes, out_diagnostics, inputs) } {
        return status;
    }
    if program.is_null() {
        return TypeBridgeStatus::InvalidArgument;
    }
    guarded(|| {
        // SAFETY: a live program by contract.
        let explained = unsafe { &*program }
            .program
            .explain()
            .map_err(|error| contract_error(&error, "the statement cannot be explained"));
        // SAFETY: both output slots were fenced and initialized above.
        unsafe { crate::staged::publish_explanation(explained, out_bytes, out_diagnostics) }
    })
}

/// A step program's provider statements as owned UTF-8 text, in dispatch
/// order and separated by a blank line: the same text every SDK prints.
/// Performs no I/O. Close the buffer with
/// `type_bridge_canonical_bytes_close`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_step_program_explain_text(
    program: *const TypeBridgeStepProgram,
    out_bytes: *mut *mut crate::canonical_archive::TypeBridgeCanonicalBytes,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let inputs = |outputs: &DirectOutputPreflight| {
        if program.is_null() {
            return Ok(());
        }
        outputs.check_bytes(program.cast(), size_of::<TypeBridgeStepProgram>())
    };
    // SAFETY: the outputs are fenced against the program first.
    if let Err(status) = unsafe { prepare_handle_outputs(out_bytes, out_diagnostics, inputs) } {
        return status;
    }
    if program.is_null() {
        return TypeBridgeStatus::InvalidArgument;
    }
    guarded(|| {
        // SAFETY: a live program by contract.
        let text = unsafe { &*program }
            .program
            .explain()
            .map(|explained| explained.text().into_bytes())
            .map_err(|error| contract_error(&error, "the statement cannot be explained"));
        // SAFETY: both output slots were fenced and initialized above.
        unsafe { crate::staged::publish_canonical_bytes(text, out_bytes, out_diagnostics) }
    })
}

/// Free a step program and null its owner slot. A null slot is a no-op.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_step_program_free(program: *mut *mut TypeBridgeStepProgram) {
    // SAFETY: forwarded owner-slot contract.
    unsafe { crate::staged::free_slot(program) }
}

/// Stage a step program on a direct or proxy transaction; its outcome
/// resolves after commit. Models over the transaction's answer limits
/// refuse the commit. Free the handle with `type_bridge_staged_step_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_staged_transaction_stage_step(
    transaction: *mut crate::staged::TypeBridgeStagedTransaction,
    program: *const TypeBridgeStepProgram,
    out_staged: *mut *mut TypeBridgeStagedStep,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let inputs = |outputs: &DirectOutputPreflight| {
        // SAFETY: a non-null transaction is live by contract.
        unsafe { crate::staged::check_transaction(outputs, transaction) }?;
        if program.is_null() {
            return Ok(());
        }
        outputs.check_bytes(program.cast(), size_of::<TypeBridgeStepProgram>())
    };
    // SAFETY: the outputs are fenced against both live handles first.
    if let Err(status) = unsafe { prepare_handle_outputs(out_staged, out_diagnostics, inputs) } {
        return status;
    }
    if transaction.is_null() || program.is_null() {
        return TypeBridgeStatus::InvalidArgument;
    }
    guarded(|| {
        // SAFETY: live handles, not shared across threads, by contract.
        let (transaction, program) = unsafe { (&mut *transaction, &*program) };
        match transaction.stage_step(&program.program) {
            Ok(staged) => {
                let handle = Box::new(TypeBridgeStagedStep {
                    staged,
                    program: Arc::clone(&program.program),
                    package: Arc::clone(&program.package),
                    registry: Arc::clone(&program.registry),
                    origin: transaction.projected_origin(),
                });
                // SAFETY: the output slot was fenced and initialized above.
                unsafe { out_staged.write_unaligned(Box::into_raw(handle)) };
                TypeBridgeStatus::Ok
            }
            Err(error) => return_execution_error(error, out_diagnostics),
        }
    })
}

/// The committed outcome of a staged step as owned canonical JSON, the
/// positional rows of `type_bridge_orm::step_rows`:
/// `{"kind":"count"|"exists","value":..}` or `{"kind":"rows","rows":[..]}`,
/// each row an array of cells in column order (a model
/// `[label, iid, deleted, field.., role..]`, a value, or a collected
/// column's list of model cells). Before a successful commit,
/// or when the answer breaks the statement's result shape, the diagnostics
/// say why. Close the buffer with `type_bridge_canonical_bytes_close`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_staged_step_outcome(
    staged: *const TypeBridgeStagedStep,
    out_bytes: *mut *mut crate::canonical_archive::TypeBridgeCanonicalBytes,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let inputs = |outputs: &DirectOutputPreflight| {
        if staged.is_null() {
            return Ok(());
        }
        outputs.check_bytes(staged.cast(), size_of::<TypeBridgeStagedStep>())
    };
    // SAFETY: the outputs are fenced against the staged handle first.
    if let Err(status) = unsafe { prepare_handle_outputs(out_bytes, out_diagnostics, inputs) } {
        return status;
    }
    if staged.is_null() {
        return TypeBridgeStatus::InvalidArgument;
    }
    guarded(|| {
        use type_bridge_orm::step_program::StepError;
        // SAFETY: a live staged handle by contract.
        let staged = unsafe { &*staged };
        let outcome = match staged.staged.outcome() {
            Ok(outcome) => type_bridge_orm::step_rows::step_rows(
                &staged.program,
                &outcome,
                Some(type_bridge_orm::step_rows::RowModels {
                    installed: &staged.package.installed_projection,
                    registry: &staged.registry,
                    origin: staged.origin.clone(),
                }),
            )
            .and_then(|rows| {
                type_bridge_contract::codec::to_canonical_json(&rows)
                    .map_err(|error| contract_error(&error, "the outcome cannot be encoded"))
            }),
            Err(StepError::Pending(error)) => Err(crate::staged::pending_diagnostic(&error)),
            Err(StepError::Commit(error)) => Err(error.diagnostic()),
            Err(StepError::Answer(error)) => Err(contract_error(
                &error,
                "the answer breaks the statement's result",
            )),
        };
        // SAFETY: both output slots were fenced and initialized above.
        unsafe { crate::staged::publish_canonical_bytes(outcome, out_bytes, out_diagnostics) }
    })
}

/// Free a staged step and null its owner slot. A null slot is a no-op.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_staged_step_free(staged: *mut *mut TypeBridgeStagedStep) {
    // SAFETY: forwarded owner-slot contract.
    unsafe { crate::staged::free_slot(staged) }
}
