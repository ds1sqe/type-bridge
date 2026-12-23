//! Statements written as steps on the plan object.
//!
//! The plan builder handle is also the owner of step values. Things,
//! values, conditions and steps are immutable core step values
//! ([`type_bridge_contract::query_steps`]) named by dense ids, like the
//! builder's identities, which they reuse: a step thing has a registered
//! type, a field a registered ownership. Values and conditions are written
//! with the typed carriers (`tb_integer_64_t`, `tb_cond_t`, ..., see
//! `idioms`); `*_step_value` names a value by its id, and conditions
//! pass as `tb_cond_t` in and out of the condition calls.
//!
//! A statement is the list of plan-owned steps handed to `read`, `write`, `stage`
//! or `explain`, with how its last step answers (rows, first, one, count,
//! exists). The ids join in order through the core flatten every SDK uses,
//! and the statement is built under the target's schema package. Firing
//! neither consumes nor freezes the plan.
//!
//! As with the builder, calls never fail on content: the first invalid id
//! or constant is kept and reported when a statement is fired or explained.

use super::idioms::TypeBridgePlanCondition;
use super::*;
use crate::plan_results::ModelSource;
use crate::plan_results::rows::{RowsResultState, TypeBridgeRowsResult};
use crate::query::{NamedQueryLimits, TypeBridgeProxyConnection};
use crate::runtime::TypeBridgeDatabase;
use crate::staged::TypeBridgeStagedTransaction;
use std::sync::OnceLock;
use type_bridge_contract::query_plan::{OrderDirection, Reducer};
use type_bridge_contract::query_steps::{
    Column, Condition, Row, Step, Thing, Value, cross, insert, insert_many, plan, put, put_exact,
    put_exact_many, put_many, select,
};
use type_bridge_contract::sdk_diagnostic::SdkDiagnosticPathSegment;
use type_bridge_orm::_registry::DescriptorRegistry;
use type_bridge_orm::session::staged::{TransactionKind, TransactionOptions};
use type_bridge_orm::step_program::{StagedStep, StepError, StepOutcome, StepProgram};

/// Thing roots accepted by [`type_bridge_plan_step_thing`].
pub const TYPE_BRIDGE_PLAN_STEP_EXACT: u32 = 1;
pub const TYPE_BRIDGE_PLAN_STEP_SUBTYPES: u32 = 2;

/// Column kinds accepted by [`type_bridge_plan_step_select`].
pub const TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL: u32 = 1;
pub const TYPE_BRIDGE_PLAN_STEP_COLUMN_OPTIONAL: u32 = 2;
pub const TYPE_BRIDGE_PLAN_STEP_COLUMN_VALUE: u32 = 3;
pub const TYPE_BRIDGE_PLAN_STEP_COLUMN_COLLECT: u32 = 4;

/// How a fired statement answers: all its rows, at most one, exactly one,
/// their number, or whether a read matches any.
pub const TYPE_BRIDGE_PLAN_STEP_ROWS: u32 = 0;
pub const TYPE_BRIDGE_PLAN_STEP_FIRST: u32 = 1;
pub const TYPE_BRIDGE_PLAN_STEP_ONE: u32 = 2;
pub const TYPE_BRIDGE_PLAN_STEP_COUNT: u32 = 3;
pub const TYPE_BRIDGE_PLAN_STEP_EXISTS: u32 = 4;

/// A row cell of [`type_bridge_plan_step_insert_rows`] whose field the row
/// omits.
pub const TYPE_BRIDGE_PLAN_STEP_NO_VALUE: u32 = u32::MAX;
/// Reducers accepted by [`type_bridge_plan_step_reduce`].
pub const TYPE_BRIDGE_PLAN_STEP_REDUCE_COUNT: u32 = 1;
pub const TYPE_BRIDGE_PLAN_STEP_REDUCE_SUM: u32 = 2;
pub const TYPE_BRIDGE_PLAN_STEP_REDUCE_MIN: u32 = 3;
pub const TYPE_BRIDGE_PLAN_STEP_REDUCE_MAX: u32 = 4;
pub const TYPE_BRIDGE_PLAN_STEP_REDUCE_MEAN: u32 = 5;
pub const TYPE_BRIDGE_PLAN_STEP_REDUCE_MEDIAN: u32 = 6;
pub const TYPE_BRIDGE_PLAN_STEP_REDUCE_STD: u32 = 7;

/// Sort directions accepted by [`type_bridge_plan_step_sort`].
pub const TYPE_BRIDGE_PLAN_STEP_ASCENDING: u32 = 1;
pub const TYPE_BRIDGE_PLAN_STEP_DESCENDING: u32 = 2;

/// A statement step borrowed from its recording plan.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TypeBridgePlanStep {
    recording: *const c_void,
    id: u32,
}

/// The step values recorded on one plan object.
#[derive(Default)]
pub(crate) struct StepValues {
    things: Vec<Option<Thing>>,
    values: Vec<Option<Value>>,
    /// The value whose refused literal is the plan's recorded error, until
    /// a field-bound statement names the field it is written to.
    refused: Option<u32>,
    /// The field each field-read value reads, so a refused literal compared
    /// with it names that field.
    reads: Vec<(u32, OwnsFactId)>,
    conditions: Vec<Option<Condition>>,
    steps: Vec<Option<Step>>,
}

/// A statement built under a schema package, with what its rows need.
pub(crate) struct BuiltStep {
    program: Arc<StepProgram>,
    package: Arc<crate::abi::SchemaPackageState>,
    registry: Arc<DescriptorRegistry>,
    view_layouts: Option<Arc<type_bridge_contract::projection::c_view::CViewLayouts>>,
}

impl BuiltStep {
    /// The committed outcome as rows, with models from `origin` built
    /// within `limits`.
    fn rows(
        &self,
        origin: type_bridge_orm::ProjectedQueryOrigin,
        limits: type_bridge_orm::QueryExecutionResourceLimits,
        outcome: StepOutcome,
    ) -> Result<Arc<RowsResultState>, SdkExecutionDiagnostic> {
        let source = ModelSource {
            package: &self.package,
            registry: &self.registry,
            view_layouts: self.view_layouts.as_deref(),
            origin,
            budget: limits.projected(),
        };
        RowsResultState::from_step(source, &self.program, outcome).map(Arc::new)
    }
}

/// A statement staged on a transaction; its rows resolve after commit.
pub struct TypeBridgeStagedStep {
    staged: StagedStep,
    built: BuiltStep,
    origin: type_bridge_orm::ProjectedQueryOrigin,
    limits: type_bridge_orm::QueryExecutionResourceLimits,
    rows: OnceLock<Arc<RowsResultState>>,
}

fn outcome_error(error: StepError) -> (TypeBridgeStatus, SdkExecutionDiagnostic) {
    match error {
        StepError::Pending(error) => (
            crate::staged::answer_status(&error),
            crate::staged::pending_diagnostic(&error),
        ),
        StepError::Commit(error) => {
            let diagnostic = error.diagnostic();
            (
                crate::execution_diagnostic::status_for(&diagnostic),
                diagnostic,
            )
        }
        StepError::Answer(error) => {
            let diagnostic = contract_error(&error, "the answer breaks the statement's result");
            (
                crate::execution_diagnostic::status_for(&diagnostic),
                diagnostic,
            )
        }
    }
}

impl TypeBridgePlanBuilder {
    pub(super) fn step_thing(&mut self, id: u32) -> Option<Thing> {
        self.get(|b| &b.steps.things, id)
    }

    pub(super) fn step_value(&mut self, id: u32) -> Option<Value> {
        self.get(|b| &b.steps.values, id)
    }

    pub(super) fn step_condition(&mut self, id: u32) -> Option<Condition> {
        self.get(|b| &b.steps.conditions, id)
    }

    fn step_of(&mut self, step: TypeBridgePlanStep) -> Result<Option<Step>, TypeBridgeStatus> {
        if !ptr::eq(step.recording, ptr::from_ref(self).cast()) {
            return Err(TypeBridgeStatus::InvalidArgument);
        }
        Ok(self.get(|b| &b.steps.steps, step.id))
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

    pub(super) fn push_value(&mut self, value: Option<Value>) -> u32 {
        push(&mut self.steps.values, value)
    }

    /// A value whose literal was refused as the plan's recorded error.
    pub(super) fn push_refused_value(&mut self) -> u32 {
        let id = self.push_value(None);
        self.steps.refused = Some(id);
        id
    }

    /// The step value `value` written to `field`. When its literal's
    /// refusal is the recorded error, the error names the declaring owner
    /// and the field.
    fn field_value(&mut self, field: &OwnsFactId, value: u32) -> Option<Value> {
        let found = self.step_value(value);
        if found.is_none() && self.steps.refused == Some(value) {
            self.steps.refused = None;
            self.name_field(field);
        }
        found
    }

    /// Prefix the recorded error's path with the declaring owner and
    /// `field`.
    pub(super) fn name_field(&mut self, field: &OwnsFactId) {
        if let Some(error) = self.error.take() {
            let path = [
                SdkDiagnosticPathSegment::Type(field.owner().clone()),
                SdkDiagnosticPathSegment::Field(field.clone()),
            ];
            self.error = Some(error.clone().try_with_path_prefix(path).unwrap_or(error));
        }
    }

    /// A value reading `field`.
    pub(super) fn push_field_read(&mut self, value: Value, field: OwnsFactId) -> u32 {
        let id = self.push_value(Some(value));
        self.steps.reads.push((id, field));
        id
    }

    /// The field the step value `value` reads, when it is a field read.
    pub(super) fn read_field(&self, value: u32) -> Option<OwnsFactId> {
        self.steps
            .reads
            .iter()
            .find(|(id, _)| *id == value)
            .map(|(_, field)| field.clone())
    }

    pub(super) fn push_condition(&mut self, condition: Option<Condition>) -> u32 {
        push(&mut self.steps.conditions, condition)
    }

    fn push_step(&mut self, step: Option<Step>) -> TypeBridgePlanStep {
        TypeBridgePlanStep {
            recording: ptr::from_ref(self).cast(),
            id: push(&mut self.steps.steps, step),
        }
    }

    /// Field assignments: registered ownerships paired with step values.
    fn assignments(&mut self, fields: &[u32], values: &[u32]) -> Option<Vec<(OwnsFactId, Value)>> {
        let mut out = Some(Vec::with_capacity(fields.len()));
        for (field, value) in fields.iter().zip(values) {
            let field = self.field_id(*field);
            let value = match &field {
                Some(field) => self.field_value(field, *value),
                None => self.step_value(*value),
            };
            match (field, value, out.as_mut()) {
                (Some(field), Some(value), Some(list)) => list.push((field, value)),
                _ => out = None,
            }
        }
        out
    }

    fn set_fields(&mut self, thing: u32, fields: &[u32], values: &[u32]) -> Option<Step> {
        let thing = self.step_thing(thing)?;
        let mut assignments = Vec::new();
        let mut clears = Vec::new();
        for (&field, &value) in fields.iter().zip(values) {
            let field = self.field_id(field)?;
            if value == TYPE_BRIDGE_PLAN_STEP_NO_VALUE {
                clears.push(field);
            } else {
                let value = self.field_value(&field, value)?;
                assignments.push((field, value));
            }
        }
        Some(if clears.is_empty() {
            thing.set(assignments)
        } else if assignments.is_empty() {
            thing.unset(clears)
        } else {
            plan(&[thing.set(assignments), thing.unset(clears)])
        })
    }

    /// The statement `steps` (joined in order) answering as `result`.
    fn statement(&self, steps: &[u32], result: u32) -> Result<Step, SdkExecutionDiagnostic> {
        if steps.is_empty() {
            return Err(id_unknown());
        }
        let mut joined = Vec::with_capacity(steps.len());
        for &id in steps {
            let step = self.steps.steps.get(id as usize).cloned().flatten();
            joined.push(step.ok_or_else(id_unknown)?);
        }
        let statement = plan(&joined);
        match result {
            TYPE_BRIDGE_PLAN_STEP_ROWS => Ok(statement),
            TYPE_BRIDGE_PLAN_STEP_FIRST => Ok(statement.first()),
            TYPE_BRIDGE_PLAN_STEP_ONE => Ok(statement.one()),
            TYPE_BRIDGE_PLAN_STEP_COUNT => Ok(statement.count()),
            TYPE_BRIDGE_PLAN_STEP_EXISTS => Ok(statement.exists()),
            _ => Err(constant_invalid()),
        }
    }

    /// Build the statement under `package`: its plan and, when it answers
    /// models, the statements that fetch them. `connection` are the query
    /// limits its connection named.
    fn build_statement(
        &self,
        steps: &[u32],
        result: u32,
        package: &Arc<crate::abi::SchemaPackageState>,
        connection: &NamedQueryLimits,
    ) -> Result<BuiltStep, SdkExecutionDiagnostic> {
        let statement = self.statement(steps, result)?;
        // The plan's tokens name the package it captured.
        if self
            .package
            .as_ref()
            .is_some_and(|captured| !crate::projected_value::same_package_brand(captured, package))
        {
            return Err(SdkExecutionDiagnostic::generated_token_package_mismatch());
        }
        let recorded = statement
            .record_with_limits(self.limits.resolved_with(connection))
            .map_err(|error| contract_error(&error, "the statement cannot be recorded"))?;
        // A literal of another value type than its field (a vector of
        // another length) is refused at the field, as a host value is.
        package
            .installed_projection
            .validate_written_literals(&statement)?;
        let registry = package
            .installed_projection
            .shared_match_registry()
            .map_err(|_| {
                invalid(
                    ErrorCode::PLAN_MODEL_REGISTRY_INVALID,
                    "The captured model registry is invalid",
                )
            })?;
        let program = StepProgram::new(Arc::clone(&registry), recorded)
            .map_err(|error| contract_error(&error, "the statement is invalid"))?;
        Ok(BuiltStep {
            program: Arc::new(program),
            package: Arc::clone(package),
            registry,
            view_layouts: self.view_layouts.clone(),
        })
    }
}

/// Run a call that writes a step and a thing id, fenced like [`run`].
///
/// # Safety
/// As [`run`]; both outputs name one writable, possibly unaligned, slot.
unsafe fn run_two(
    builder: *mut TypeBridgePlanBuilder,
    first: *mut TypeBridgePlanStep,
    second: *mut u32,
    inputs: &[(*const c_void, usize)],
    call: impl FnOnce(&mut TypeBridgePlanBuilder) -> (TypeBridgePlanStep, u32),
) -> TypeBridgeStatus {
    // SAFETY: both slots are fenced against each other and every input.
    if let Err(status) =
        unsafe { enter(builder, &[output_slot(first), output_slot(second)], inputs) }
    {
        return status;
    }
    guarded(|| {
        // SAFETY: a live handle, fenced against both output slots.
        let recorder = unsafe { &mut *builder };
        let (a, b) = call(recorder);
        // SAFETY: both slots were fenced and cleared above.
        unsafe {
            first.write_unaligned(a);
            second.write_unaligned(b);
        }
        TypeBridgeStatus::Ok
    })
}

/// Run a call that gives a step condition as a typed condition. A null
/// plan or invalid array poisons; content failures
/// are kept on the plan and poison too.
///
/// # Safety
/// `builder` is null or live and exclusively borrowed; each input range is
/// readable for the call.
unsafe fn condition(
    builder: *mut TypeBridgePlanBuilder,
    inputs: &[(*const c_void, usize)],
    call: impl FnOnce(&mut TypeBridgePlanBuilder) -> Option<Condition>,
) -> TypeBridgePlanCondition {
    // SAFETY: forwarded caller contract; no output slot.
    if unsafe { enter(builder, &[], inputs) }.is_err() {
        return TypeBridgePlanCondition::poisoned();
    }
    let mut result = TypeBridgePlanCondition::poisoned();
    let _ = guarded(|| {
        // SAFETY: a live handle, exclusively borrowed by contract.
        let recorder = unsafe { &mut *builder };
        if let Some(condition) = call(recorder) {
            result =
                TypeBridgePlanCondition::step(builder, recorder.push_condition(Some(condition)));
        }
        TypeBridgeStatus::Ok
    });
    result
}

/// `combine` over `count` typed conditions.
///
/// # Safety
/// As [`condition`]; `conditions` names `count` readable conditions.
unsafe fn combine(
    builder: *mut TypeBridgePlanBuilder,
    conditions: *const TypeBridgePlanCondition,
    count: usize,
    combine: fn(Vec<Condition>) -> Condition,
) -> TypeBridgePlanCondition {
    let Some(length) = count.checked_mul(size_of::<TypeBridgePlanCondition>()) else {
        return TypeBridgePlanCondition::poisoned();
    };
    // SAFETY: the array is read only after the pointer contract holds.
    unsafe {
        condition(builder, &[(conditions.cast(), length)], |b| {
            if count == 0 {
                b.fail(SdkExecutionDiagnostic::from_code(
                    ErrorCode::EMPTY_PREDICATE,
                ));
                return None;
            }
            (0..count)
                .map(|index| b.lower_condition(builder, conditions.add(index).read_unaligned()))
                .collect::<Option<Vec<_>>>()
                .map(combine)
        })
    }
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

/// Name the things of the registered type whose field `field` equals the
/// step value `value`: one by a key, every match by any other field. A
/// field value joins the lookup to its owner.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_thing_key(
    builder: *mut TypeBridgePlanBuilder,
    mode: u32,
    type_id: u32,
    field: u32,
    value: u32,
    out_thing: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_thing), &[], |b| {
            let (type_id, field) = (b.type_id(type_id), b.field_id(field));
            let value = match &field {
                Some(field) => b.field_value(field, value),
                None => b.step_value(value),
            };
            let lookup = b.constant(match mode {
                TYPE_BRIDGE_PLAN_STEP_SUBTYPES => Some(Thing::get as fn(_, _, _) -> Thing),
                TYPE_BRIDGE_PLAN_STEP_EXACT => Some(Thing::get_exact as fn(_, _, _) -> Thing),
                _ => None,
            });
            let thing = match (lookup, type_id, field, value) {
                (Some(lookup), Some(type_id), Some(field), Some(value)) => {
                    Some(lookup(type_id, field.attribute().clone(), value))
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
    condition: TypeBridgePlanCondition,
    out_thing: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_thing), &[], |b| {
            let refined = match (b.step_thing(thing), b.lower_condition(builder, condition)) {
                (Some(thing), Some(condition)) => Some(thing.and(condition)),
                _ => None,
            };
            b.push_thing(refined)
        })
    }
}

/// The thing itself as a step value: a reduce's group, whose rows then
/// hold its model (TypeQL's `groupby $x`), or a schema function's
/// argument. Anywhere else the statement refuses it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_thing_value(
    builder: *mut TypeBridgePlanBuilder,
    thing: u32,
    out_value: *mut u32,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_value), &[], |b| {
            let value = b.step_thing(thing).map(|thing| Value::thing(&thing));
            b.push_value(value)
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
) -> TypeBridgePlanCondition {
    // SAFETY: forwarded pointer contract.
    unsafe {
        condition(builder, &[], |b| {
            match (
                b.step_thing(relation),
                b.role_id(role),
                b.step_thing(player),
            ) {
                (Some(relation), Some(role), Some(player)) => Some(relation.links(role, &player)),
                _ => None,
            }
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
) -> TypeBridgePlanCondition {
    // SAFETY: forwarded pointer contract.
    unsafe {
        condition(builder, &[], |b| {
            let present = b.constant(match present {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            });
            match (b.step_thing(thing), b.field_id(field), present) {
                (Some(thing), Some(field), Some(true)) => {
                    Some(thing.has(field.attribute().clone()))
                }
                (Some(thing), Some(field), Some(false)) => {
                    Some(thing.lacks(field.attribute().clone()))
                }
                _ => None,
            }
        })
    }
}

/// The condition does not hold.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_not(
    builder: *mut TypeBridgePlanBuilder,
    negated: TypeBridgePlanCondition,
) -> TypeBridgePlanCondition {
    // SAFETY: forwarded pointer contract.
    unsafe {
        condition(builder, &[], |b| {
            b.lower_condition(builder, negated)
                .map(|negated| negated.not())
        })
    }
}

/// At least one of `count` conditions holds.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_any(
    builder: *mut TypeBridgePlanBuilder,
    conditions: *const TypeBridgePlanCondition,
    count: usize,
) -> TypeBridgePlanCondition {
    // SAFETY: forwarded pointer contract.
    unsafe { combine(builder, conditions, count, Condition::any) }
}

/// The thing's IID is one of `count` IIDs, as TypeQL's
/// `{ $x iid A; } or { $x iid B; }`; one IID is `$x iid A;`. An empty set
/// matches nothing: a statement whose leading match holds it answers no
/// rows and is not sent.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_iid_in(
    builder: *mut TypeBridgePlanBuilder,
    thing: u32,
    iids: *const *const crate::iid::TypeBridgeIid,
    count: usize,
) -> TypeBridgePlanCondition {
    let Some(length) = count.checked_mul(size_of::<*const crate::iid::TypeBridgeIid>()) else {
        return TypeBridgePlanCondition::poisoned();
    };
    // SAFETY: the array is read only after the pointer contract holds; each
    // IID handle is live by contract.
    unsafe {
        condition(builder, &[(iids.cast(), length)], |b| {
            let thing = b.step_thing(thing)?;
            let pins = (0..count)
                .map(|index| {
                    let iid = iids.add(index).read_unaligned();
                    let iid = b.constant((!iid.is_null()).then(|| (*iid).as_str().to_owned()))?;
                    let text = type_bridge_contract::value::CanonicalString::new(iid).ok()?;
                    Some(thing.iid().compare(
                        type_bridge_contract::migration_assertion::ValueComparator::Equal,
                        &Value::literal(type_bridge_contract::value::CanonicalValue::String(text)),
                    ))
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Condition::any(pins))
        })
    }
}

/// The thing as a statement: rows of its model.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_of(
    builder: *mut TypeBridgePlanBuilder,
    thing: u32,
    out_step: *mut TypeBridgePlanStep,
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
    out_step: *mut TypeBridgePlanStep,
) -> TypeBridgeStatus {
    let ranges = match (array_range(fields, count), array_range(values, count)) {
        (Ok(fields), Ok(values)) => [fields, values],
        (Err(status), _) | (_, Err(status)) => return status,
    };
    // SAFETY: both arrays are read only after the pointer contract holds.
    unsafe {
        run(builder, Some(out_step), &ranges, |b| {
            let step = b.set_fields(thing, &ids(fields, count), &ids(values, count));
            b.push_step(step)
        })
    }
}

/// Insert (0), put (1) or put exact (2) rows of the registered type.
/// `values` holds `row_count` rows of `field_count` step values, one per
/// field, and `players` holds `row_count` rows of `role_count` step things,
/// one per role of `roles`; TYPE_BRIDGE_PLAN_STEP_NO_VALUE omits that field
/// or player from its row. Each row takes literal fields and its players
/// as `type_bridge_plan_step_insert` takes them. This standalone
/// statement answers an entity's rows without players in input order;
/// rows of a relation answer the things each statement writes, in TypeDB's
/// order. Put answers the models TypeDB answers for its rows.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn type_bridge_plan_step_insert_rows(
    builder: *mut TypeBridgePlanBuilder,
    type_id: u32,
    put_flag: u8,
    fields: *const u32,
    field_count: usize,
    values: *const u32,
    roles: *const u32,
    role_count: usize,
    players: *const u32,
    row_count: usize,
    out_step: *mut TypeBridgePlanStep,
) -> TypeBridgeStatus {
    let (Some(cells), Some(seats)) = (
        field_count.checked_mul(row_count),
        role_count.checked_mul(row_count),
    ) else {
        return TypeBridgeStatus::InvalidArgument;
    };
    let ranges = match (
        array_range(fields, field_count),
        array_range(values, cells),
        array_range(roles, role_count),
        array_range(players, seats),
    ) {
        (Ok(a), Ok(b), Ok(c), Ok(d)) => [a, b, c, d],
        _ => return TypeBridgeStatus::InvalidArgument,
    };
    // SAFETY: the arrays are read only after the pointer contract holds.
    unsafe {
        run(builder, Some(out_step), &ranges, |b| {
            let create = b.constant(match put_flag {
                0 => Some(insert_many as fn(_, _) -> Step),
                1 => Some(put_many as fn(_, _) -> Step),
                2 => Some(put_exact_many as fn(_, _) -> Step),
                _ => None,
            });
            let type_id = b.type_id(type_id);
            let fields = ids(fields, field_count);
            let values = ids(values, cells);
            let roles = ids(roles, role_count);
            let players = ids(players, seats);
            let mut rows = Some(Vec::with_capacity(row_count));
            for index in 0..row_count {
                let row_values = &values[index * field_count..(index + 1) * field_count];
                let (row_fields, row_values): (Vec<u32>, Vec<u32>) = fields
                    .iter()
                    .zip(row_values)
                    .filter(|(_, value)| **value != TYPE_BRIDGE_PLAN_STEP_NO_VALUE)
                    .map(|(field, value)| (*field, *value))
                    .unzip();
                let row_players = &players[index * role_count..(index + 1) * role_count];
                let mut cast = Some(Vec::with_capacity(role_count));
                for (role, player) in roles.iter().zip(row_players) {
                    if *player == TYPE_BRIDGE_PLAN_STEP_NO_VALUE {
                        continue;
                    }
                    match (b.role_id(*role), b.step_thing(*player), cast.as_mut()) {
                        (Some(role), Some(player), Some(list)) => list.push((role, player)),
                        _ => cast = None,
                    }
                }
                match (b.assignments(&row_fields, &row_values), cast, rows.as_mut()) {
                    (Some(fields), Some(players), Some(list)) => {
                        list.push(Row { fields, players });
                    }
                    _ => rows = None,
                }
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
    out_step: *mut TypeBridgePlanStep,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_step), &[], |b| {
            let step = b.step_thing(thing).map(|thing| thing.delete());
            b.push_step(step)
        })
    }
}

/// Insert (0), put (1) or put exact (2) a thing of the registered type with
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
    out_step: *mut TypeBridgePlanStep,
    out_thing: *mut u32,
) -> TypeBridgeStatus {
    let ranges = match (
        array_range(fields, field_count),
        array_range(values, field_count),
        array_range(roles, player_count),
        array_range(players, player_count),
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
                2 => Some(put_exact as fn(_, _, _) -> (Step, Thing)),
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

/// Record a single JSON object or a standalone JSON array without
/// requiring an intermediate C layout for player key objects.
///
/// # Safety
/// `builder` is null or exclusively borrowed. The view lends its bytes
/// for the call. Both output slots are writable and may be unaligned.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_record_json(
    builder: *mut TypeBridgePlanBuilder,
    type_id: u32,
    put_flag: u8,
    many: u8,
    json: TypeBridgeByteView,
    out_step: *mut TypeBridgePlanStep,
    out_thing: *mut u32,
) -> TypeBridgeStatus {
    if json.length > isize::MAX as usize {
        return TypeBridgeStatus::InvalidArgument;
    }
    // SAFETY: run_two fences the outputs before borrowing the view.
    unsafe {
        run_two(builder, out_step, out_thing, &[view_range(json)], |b| {
            let bytes = if json.length == 0 {
                &[][..]
            } else {
                std::slice::from_raw_parts(json.data, json.length)
            };
            let row =
                b.type_id(type_id)
                    .and_then(|id| match record_json(b, id, put_flag, many, bytes) {
                        Ok(row) => Some(row),
                        Err(error) => {
                            b.fail(error);
                            None
                        }
                    });
            let (step, thing) = row.map_or((None, None), |(step, thing)| (Some(step), thing));
            let handle = if many == 0 { b.push_thing(thing) } else { 0 };
            (b.push_step(step), handle)
        })
    }
}

fn record_json(
    builder: &TypeBridgePlanBuilder,
    id: TypeId,
    mode: u8,
    many: u8,
    bytes: &[u8],
) -> Result<(Step, Option<Thing>), SdkExecutionDiagnostic> {
    use type_bridge_orm::ProjectedCreate;
    let package = builder.package.as_ref().ok_or_else(|| {
        invalid(
            ErrorCode::PLAN_CONTEXT_MISSING,
            "Open the plan with the generated package constructor",
        )
    })?;
    if bytes.len() > type_bridge_contract::limits::MAX_CANONICAL_BYTES {
        return Err(invalid(
            ErrorCode::PROJECTED_MODEL_BYTE_LIMIT_EXCEEDED,
            "The record JSON exceeds the input byte limit",
        ));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| {
        invalid(
            ErrorCode::RECORD_JSON_MALFORMED,
            "A record JSON document is not UTF-8",
        )
    })?;
    let installed = &package.installed_projection;
    match many {
        0 => {
            let create = match mode {
                0 => insert,
                1 => put,
                2 => put_exact,
                _ => return Err(constant_invalid()),
            };
            let row =
                ProjectedCreate::try_from_json(installed, id.clone(), text)?.step_row(installed)?;
            let (step, thing) = create(id, row.fields, row.players);
            Ok((step, Some(thing)))
        }
        1 => {
            let create = match mode {
                0 => insert_many,
                1 => put_many,
                2 => put_exact_many,
                _ => return Err(constant_invalid()),
            };
            let rows = ProjectedCreate::step_rows_from_json(installed, &id, text)?;
            Ok((create(id, rows), None))
        }
        _ => Err(constant_invalid()),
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
    out_step: *mut TypeBridgePlanStep,
) -> TypeBridgeStatus {
    let ranges = match (array_range(kinds, count), array_range(columns, count)) {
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
    step: TypeBridgePlanStep,
    values: *const u32,
    directions: *const u32,
    count: usize,
    out_step: *mut TypeBridgePlanStep,
) -> TypeBridgeStatus {
    let ranges = match (array_range(values, count), array_range(directions, count)) {
        (Ok(values), Ok(directions)) => [values, directions],
        (Err(status), _) | (_, Err(status)) => return status,
    };
    // SAFETY: both arrays are read only after the pointer contract holds.
    unsafe {
        run_checked(builder, Some(out_step), &ranges, |b| {
            let base = b.step_of(step)?;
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
            Ok(b.push_step(sorted))
        })
    }
}

/// Keep one row per combination of handles in scope.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_distinct(
    builder: *mut TypeBridgePlanBuilder,
    step: TypeBridgePlanStep,
    out_step: *mut TypeBridgePlanStep,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run_checked(builder, Some(out_step), &[], |b| {
            let step = b.step_of(step)?.map(|step| step.distinct());
            Ok(b.push_step(step))
        })
    }
}

/// Skip the step's first `rows` sorted rows.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_offset(
    builder: *mut TypeBridgePlanBuilder,
    step: TypeBridgePlanStep,
    rows: u64,
    out_step: *mut TypeBridgePlanStep,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run_checked(builder, Some(out_step), &[], |b| {
            let step = b.step_of(step)?.map(|step| step.offset(rows));
            Ok(b.push_step(step))
        })
    }
}

/// Keep at most `rows` of the step's sorted rows.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_limit(
    builder: *mut TypeBridgePlanBuilder,
    step: TypeBridgePlanStep,
    rows: u64,
    out_step: *mut TypeBridgePlanStep,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run_checked(builder, Some(out_step), &[], |b| {
            let step = b.step_of(step)?.map(|step| step.limit(rows));
            Ok(b.push_step(step))
        })
    }
}

/// The thing is of the registered type, or of a subtype when `subtypes` is 1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_is(
    builder: *mut TypeBridgePlanBuilder,
    thing: u32,
    type_id: u32,
    subtypes: u8,
) -> TypeBridgePlanCondition {
    // SAFETY: forwarded pointer contract.
    unsafe {
        condition(builder, &[], |b| {
            let subtypes = b.constant(match subtypes {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            });
            match (b.step_thing(thing), b.type_id(type_id), subtypes) {
                (Some(thing), Some(type_id), Some(subtypes)) => Some(thing.is(type_id, subtypes)),
                _ => None,
            }
        })
    }
}

/// Every one of `count` conditions holds.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_all(
    builder: *mut TypeBridgePlanBuilder,
    conditions: *const TypeBridgePlanCondition,
    count: usize,
) -> TypeBridgePlanCondition {
    // SAFETY: forwarded pointer contract.
    unsafe { combine(builder, conditions, count, Condition::all) }
}

/// `target` is reachable from `source` in `min_depth..=max_depth` hops of
/// the registered relation type, each from its `from` player to its `to`
/// player (registered roles).
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn type_bridge_plan_step_reachable(
    builder: *mut TypeBridgePlanBuilder,
    source: u32,
    target: u32,
    relation: u32,
    from: u32,
    to: u32,
    min_depth: u8,
    max_depth: u8,
) -> TypeBridgePlanCondition {
    // SAFETY: forwarded pointer contract.
    unsafe {
        // The core answers bounds it refuses, reversed ones included.
        condition(builder, &[], |b| {
            match (
                b.step_thing(source),
                b.step_thing(target),
                b.type_id(relation),
                b.role_id(from),
                b.role_id(to),
            ) {
                (Some(source), Some(target), Some(relation), Some(from), Some(to)) => {
                    Some(Condition::reachable(
                        &source,
                        &target,
                        relation,
                        from,
                        to,
                        min_depth..=max_depth,
                    ))
                }
                _ => None,
            }
        })
    }
}

/// Link (`unlink` 0) or unlink (`unlink` 1) the player thing in the
/// relation thing's registered role, once per matched row; the statement
/// answers the relations it wrote.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_link(
    builder: *mut TypeBridgePlanBuilder,
    relation: u32,
    role: u32,
    player: u32,
    unlink: u8,
    out_step: *mut TypeBridgePlanStep,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_step), &[], |b| {
            let unlink = b.constant(match unlink {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            });
            let step = match (
                b.step_thing(relation),
                b.role_id(role),
                b.step_thing(player),
                unlink,
            ) {
                (Some(relation), Some(role), Some(player), Some(unlink)) => {
                    Some(relation.step().link(&relation, role, &player, unlink))
                }
                _ => None,
            };
            b.push_step(step)
        })
    }
}

/// Rows of every pair of `left` and `right` things, which nothing need
/// connect. Before another step it declares the pair for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_cross(
    builder: *mut TypeBridgePlanBuilder,
    left: u32,
    right: u32,
    out_step: *mut TypeBridgePlanStep,
) -> TypeBridgeStatus {
    // SAFETY: forwarded pointer contract.
    unsafe {
        run(builder, Some(out_step), &[], |b| {
            let step = match (b.step_thing(left), b.step_thing(right)) {
                (Some(left), Some(right)) => Some(cross(&left, &right)),
                _ => None,
            };
            b.push_step(step)
        })
    }
}

/// Reduce the step's rows: one row without groups, one per distinct value
/// of the `group_count` group values with them. A group is a value, or a
/// thing from [`type_bridge_plan_step_thing_value`], whose row cell is its
/// model. Each of `reducer_count` reducers is a
/// TYPE_BRIDGE_PLAN_STEP_REDUCE_* constant over a step value, or over no
/// value (`UINT32_MAX`) for COUNT. The groups come first in a row, then the
/// reductions in order.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn type_bridge_plan_step_reduce(
    builder: *mut TypeBridgePlanBuilder,
    step: TypeBridgePlanStep,
    groups: *const u32,
    group_count: usize,
    reducers: *const u32,
    values: *const u32,
    reducer_count: usize,
    out_step: *mut TypeBridgePlanStep,
) -> TypeBridgeStatus {
    let ranges = match (
        array_range(groups, group_count),
        array_range(reducers, reducer_count),
        array_range(values, reducer_count),
    ) {
        (Ok(a), Ok(b), Ok(c)) => [a, b, c],
        _ => return TypeBridgeStatus::InvalidArgument,
    };
    // SAFETY: the arrays are read only after the pointer contract holds.
    unsafe {
        run_checked(builder, Some(out_step), &ranges, |b| {
            let base = b.step_of(step)?;
            let grouped = ids(groups, group_count)
                .into_iter()
                .map(|id| b.step_value(id))
                .collect::<Option<Vec<_>>>();
            let mut terms = Some(Vec::with_capacity(reducer_count));
            for (reducer, value) in ids(reducers, reducer_count)
                .into_iter()
                .zip(ids(values, reducer_count))
            {
                let reducer = b.constant(match reducer {
                    TYPE_BRIDGE_PLAN_STEP_REDUCE_COUNT => Some(Reducer::Count),
                    TYPE_BRIDGE_PLAN_STEP_REDUCE_SUM => Some(Reducer::Sum),
                    TYPE_BRIDGE_PLAN_STEP_REDUCE_MIN => Some(Reducer::Min),
                    TYPE_BRIDGE_PLAN_STEP_REDUCE_MAX => Some(Reducer::Max),
                    TYPE_BRIDGE_PLAN_STEP_REDUCE_MEAN => Some(Reducer::Mean),
                    TYPE_BRIDGE_PLAN_STEP_REDUCE_MEDIAN => Some(Reducer::Median),
                    TYPE_BRIDGE_PLAN_STEP_REDUCE_STD => Some(Reducer::Std),
                    _ => None,
                });
                let value = if value == u32::MAX {
                    Some(None)
                } else {
                    b.step_value(value).map(Some)
                };
                match (reducer, value, terms.as_mut()) {
                    (Some(reducer), Some(value), Some(list)) => list.push((reducer, value)),
                    _ => terms = None,
                }
            }
            let reduced = match (base, grouped, terms) {
                (Some(base), Some(groups), Some(terms)) => Some(base.reduce(groups, terms)),
                _ => None,
            };
            Ok(b.push_step(reduced))
        })
    }
}

/// What a fire call runs on.
#[derive(Clone, Copy)]
enum Target {
    Database(*const TypeBridgeDatabase),
    Proxy(*const TypeBridgeProxyConnection),
    Migration(*const crate::runtime::TypeBridgeWriteTransaction),
}

/// Report the plan's first build error before checking which plan owns the steps.
///
/// # Safety
/// `steps` names `count` readable, possibly unaligned steps. The diagnostics
/// slot has been fenced against every input and initialized.
unsafe fn step_ids(
    builder: &TypeBridgePlanBuilder,
    steps: *const TypeBridgePlanStep,
    count: usize,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> Result<Vec<u32>, TypeBridgeStatus> {
    if let Some(error) = &builder.error {
        return Err(guarded(|| {
            return_execution_error(error.clone(), out_diagnostics)
        }));
    }
    (0..count)
        .map(|index| {
            // SAFETY: the caller has checked the array range.
            let step = unsafe { steps.add(index).read_unaligned() };
            if step.recording != ptr::from_ref(builder).cast() {
                return Err(TypeBridgeStatus::InvalidArgument);
            }
            Ok(step.id)
        })
        .collect()
}

/// Fence a fire call's two outputs against the plan, the step array and
/// the target, then clear them.
///
/// # Safety
/// Non-null handles are live; `steps` names `count` readable steps.
unsafe fn prepare_fire<T>(
    builder: *const TypeBridgePlanBuilder,
    steps: *const TypeBridgePlanStep,
    count: usize,
    target: Option<Target>,
    out_handle: *mut *mut T,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> Result<Vec<u32>, TypeBridgeStatus> {
    let (pointer, length) = array_range(steps, count)?;
    let inputs = |outputs: &DirectOutputPreflight| {
        if !builder.is_null() {
            outputs.check_bytes(builder.cast(), size_of::<TypeBridgePlanBuilder>())?;
            // SAFETY: the caller lends this live builder and its captured package.
            unsafe { &*builder }.check_borrowed_ranges(outputs)?;
        }
        if !pointer.is_null() {
            outputs.check_bytes(pointer, length)?;
        }
        match target {
            Some(Target::Database(database)) if !database.is_null() => {
                outputs.check_bytes(database.cast(), size_of::<TypeBridgeDatabase>())?;
                // SAFETY: the complete database handle was fenced above.
                crate::runtime::check_database_borrowed_ranges(outputs, unsafe { &*database })
            }
            Some(Target::Proxy(proxy)) if !proxy.is_null() => {
                outputs.check_bytes(proxy.cast(), size_of::<TypeBridgeProxyConnection>())?;
                // SAFETY: the complete connection handle was fenced above.
                unsafe { &*proxy }.check_borrowed_ranges(outputs)
            }
            Some(Target::Migration(transaction)) if !transaction.is_null() => {
                outputs.check_bytes(
                    transaction.cast(),
                    size_of::<crate::runtime::TypeBridgeWriteTransaction>(),
                )?;
                // SAFETY: the complete transaction handle was fenced above.
                crate::runtime::check_write_transaction_borrowed_ranges(outputs, unsafe {
                    &*transaction
                })
            }
            _ => Ok(()),
        }
    };
    // SAFETY: the outputs are fenced against every input first.
    unsafe { prepare_handle_outputs(out_handle, out_diagnostics, inputs) }?;
    let target_null = match target {
        Some(Target::Database(database)) => database.is_null(),
        Some(Target::Proxy(proxy)) => proxy.is_null(),
        Some(Target::Migration(transaction)) => transaction.is_null(),
        None => false,
    };
    if builder.is_null() || target_null || (steps.is_null() && count != 0) {
        return Err(TypeBridgeStatus::InvalidArgument);
    }
    // SAFETY: the plan is live, the step array readable and the diagnostics slot fenced.
    unsafe { step_ids(&*builder, steps, count, out_diagnostics) }
}

/// Publish rows as an owned result handle.
///
/// # Safety
/// Both output slots must already be fenced and initialized.
unsafe fn publish_rows(
    rows: Result<Arc<RowsResultState>, (TypeBridgeStatus, SdkExecutionDiagnostic)>,
    out_rows: *mut *mut TypeBridgeRowsResult,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let state = match rows {
        Ok(state) => state,
        Err((status, error)) => {
            let _ = return_execution_error(error, out_diagnostics);
            return status;
        }
    };
    match crate::allocation::try_box(
        crate::allocation::AllocationSite::PlanRowsResultHandle,
        TypeBridgeRowsResult { state },
    ) {
        Ok(handle) => {
            // SAFETY: the output slot was fenced and initialized by the caller.
            unsafe { out_rows.write_unaligned(Box::into_raw(handle)) };
            TypeBridgeStatus::Ok
        }
        Err(_) => {
            return_execution_error(crate::allocation::allocation_exhausted(), out_diagnostics)
        }
    }
}

/// Run one statement in its own transaction and commit it.
///
/// # Safety
/// As the exported fire calls.
#[allow(clippy::too_many_arguments)]
unsafe fn fire(
    target: Target,
    kind: TransactionKind,
    builder: *mut TypeBridgePlanBuilder,
    steps: *const TypeBridgePlanStep,
    count: usize,
    result: u32,
    out_rows: *mut *mut TypeBridgeRowsResult,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let entry = crate::perf_stages::entry();
    let _entered = entry.enter();
    // SAFETY: forwarded caller contract.
    let steps = match unsafe {
        prepare_fire(
            builder,
            steps,
            count,
            Some(target),
            out_rows,
            out_diagnostics,
        )
    } {
        Ok(steps) => steps,
        Err(status) => return status,
    };
    guarded(|| {
        let options = TransactionOptions::default().with_kind(kind);
        // SAFETY: live, fenced handles; the plan is exclusively borrowed.
        let opened = unsafe {
            match target {
                Target::Database(database) => {
                    TypeBridgeStagedTransaction::open_database(&*database, options)
                }
                Target::Proxy(proxy) => TypeBridgeStagedTransaction::open_proxy(&*proxy, options),
                Target::Migration(_) => unreachable!("a migration statement fires in place"),
            }
        };
        let mut transaction = match opened {
            Ok(transaction) => transaction,
            Err(error) => return return_execution_error(error, out_diagnostics),
        };
        // SAFETY: as above.
        let recorder = unsafe { &*builder };
        let rows = recorder
            .build_statement(
                &steps,
                result,
                transaction.package_state(),
                transaction.query_limits(),
            )
            .map_err(|error| (crate::execution_diagnostic::status_for(&error), error))
            .and_then(|built| {
                let staged = transaction
                    .stage_step(&built.program)
                    .map_err(|error| (crate::execution_diagnostic::status_for(&error), error))?;
                transaction
                    .commit_now(&entry)
                    .map_err(|error| (crate::execution_diagnostic::status_for(&error), error))?;
                let outcome = staged.outcome().map_err(outcome_error)?;
                built
                    .rows(
                        transaction.projected_origin(),
                        transaction.answer_limits(),
                        outcome,
                    )
                    .map_err(|error| (crate::execution_diagnostic::status_for(&error), error))
            });
        transaction.close();
        // SAFETY: both output slots were fenced and initialized above.
        unsafe { publish_rows(rows, out_rows, out_diagnostics) }
    })
}

/// Read: run the statement of `count` steps, answering as `result`
/// (TYPE_BRIDGE_PLAN_STEP_ROWS, _FIRST, _ONE, _COUNT or _EXISTS), in its
/// own read transaction on the database. A statement that writes is
/// refused. Free the rows with `type_bridge_rows_result_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_database_read(
    database: *const TypeBridgeDatabase,
    builder: *mut TypeBridgePlanBuilder,
    steps: *const TypeBridgePlanStep,
    count: usize,
    result: u32,
    out_rows: *mut *mut TypeBridgeRowsResult,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded caller contract.
    unsafe {
        fire(
            Target::Database(database),
            TransactionKind::Read,
            builder,
            steps,
            count,
            result,
            out_rows,
            out_diagnostics,
        )
    }
}

/// Write: as [`type_bridge_database_read`] in a write transaction, which
/// commits. Written models are read back in the same transaction; COUNT
/// answers only their number.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_database_write(
    database: *const TypeBridgeDatabase,
    builder: *mut TypeBridgePlanBuilder,
    steps: *const TypeBridgePlanStep,
    count: usize,
    result: u32,
    out_rows: *mut *mut TypeBridgeRowsResult,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded caller contract.
    unsafe {
        fire(
            Target::Database(database),
            TransactionKind::Write,
            builder,
            steps,
            count,
            result,
            out_rows,
            out_diagnostics,
        )
    }
}

/// Run one statement on a migration callback's transaction: no transaction
/// of its own and no commit, as the engine commits the callback's
/// transaction when the callback succeeds.
///
/// # Safety
/// As the exported migration fire calls.
#[allow(clippy::too_many_arguments)]
unsafe fn fire_in_migration(
    transaction: *const crate::runtime::TypeBridgeWriteTransaction,
    read_only: bool,
    builder: *mut TypeBridgePlanBuilder,
    steps: *const TypeBridgePlanStep,
    count: usize,
    result: u32,
    out_rows: *mut *mut TypeBridgeRowsResult,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;
    // SAFETY: forwarded caller contract.
    let steps = match unsafe {
        prepare_fire(
            builder,
            steps,
            count,
            Some(Target::Migration(transaction)),
            out_rows,
            out_diagnostics,
        )
    } {
        Ok(steps) => steps,
        Err(status) => return status,
    };
    guarded(|| {
        // SAFETY: live, fenced handles; the plan is exclusively borrowed.
        let (transaction, recorder) = unsafe { (&*transaction, &*builder) };
        if !transaction.is_engine_owned() {
            return TypeBridgeStatus::InvalidArgument;
        }
        let rows = (|| {
            let context = transaction
                .context()
                .ok_or_else(type_bridge_orm::query_resource_closed_diagnostic)?;
            let built = recorder.build_statement(
                &steps,
                result,
                transaction.package_state(),
                transaction.query_limits(),
            )?;
            let operation = if built.program.writes() {
                if read_only {
                    return Err(invalid(
                        ErrorCode::QUERY_PLAN_READ_ONLY,
                        "A migration read runs no statement that writes",
                    ));
                }
                SdkProviderOperation::Write
            } else {
                SdkProviderOperation::Read
            };
            let lower = |error| type_bridge_orm::lower_execution_error(error, operation);
            let (limits, signal, deadline) = context.step_execution_budget().map_err(lower)?;
            let origin = type_bridge_orm::ProjectedQueryOrigin::for_transaction(context)?;
            let outcome = transaction
                .block_on(built.program.execute(context, limits, &signal, deadline))
                .map_err(lower)?;
            built.rows(origin, limits, outcome)
        })()
        .map_err(|error| (crate::execution_diagnostic::status_for(&error), error));
        // SAFETY: both output slots were fenced and initialized above.
        unsafe { publish_rows(rows, out_rows, out_diagnostics) }
    })
}

/// Read in a migration callback: run the statement of `count` steps on the
/// callback's transaction, answering as `result`. It sees the callback's
/// earlier writes. A statement that writes is refused
/// (`query_plan_read_only`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_migration_transaction_read(
    transaction: *const crate::runtime::TypeBridgeWriteTransaction,
    builder: *mut TypeBridgePlanBuilder,
    steps: *const TypeBridgePlanStep,
    count: usize,
    result: u32,
    out_rows: *mut *mut TypeBridgeRowsResult,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded caller contract.
    unsafe {
        fire_in_migration(
            transaction,
            true,
            builder,
            steps,
            count,
            result,
            out_rows,
            out_diagnostics,
        )
    }
}

/// Write in a migration callback: as
/// [`type_bridge_migration_transaction_read`], and the statement may
/// write. Its writes commit with the callback's transaction.
/// `insert_many` and `put_many` rows need a staged transaction and are
/// refused (`plan_batch_requires_staging`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_migration_transaction_write(
    transaction: *const crate::runtime::TypeBridgeWriteTransaction,
    builder: *mut TypeBridgePlanBuilder,
    steps: *const TypeBridgePlanStep,
    count: usize,
    result: u32,
    out_rows: *mut *mut TypeBridgeRowsResult,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded caller contract.
    unsafe {
        fire_in_migration(
            transaction,
            false,
            builder,
            steps,
            count,
            result,
            out_rows,
            out_diagnostics,
        )
    }
}

/// [`type_bridge_database_read`] over a proxy connection.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_proxy_connection_read(
    proxy: *const TypeBridgeProxyConnection,
    builder: *mut TypeBridgePlanBuilder,
    steps: *const TypeBridgePlanStep,
    count: usize,
    result: u32,
    out_rows: *mut *mut TypeBridgeRowsResult,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded caller contract.
    unsafe {
        fire(
            Target::Proxy(proxy),
            TransactionKind::Read,
            builder,
            steps,
            count,
            result,
            out_rows,
            out_diagnostics,
        )
    }
}

/// [`type_bridge_database_write`] over a proxy connection: one signed
/// exchange that commits.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_proxy_connection_write(
    proxy: *const TypeBridgeProxyConnection,
    builder: *mut TypeBridgePlanBuilder,
    steps: *const TypeBridgePlanStep,
    count: usize,
    result: u32,
    out_rows: *mut *mut TypeBridgeRowsResult,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded caller contract.
    unsafe {
        fire(
            Target::Proxy(proxy),
            TransactionKind::Write,
            builder,
            steps,
            count,
            result,
            out_rows,
            out_diagnostics,
        )
    }
}

/// Explain the statement of `count` steps answering as `result` without I/O.
/// The owned UTF-8 text lists provider statements in dispatch order, separated
/// by a blank line. Close the buffer with `type_bridge_canonical_bytes_close`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_explain(
    builder: *mut TypeBridgePlanBuilder,
    steps: *const TypeBridgePlanStep,
    count: usize,
    result: u32,
    out_bytes: *mut *mut crate::canonical_archive::TypeBridgeCanonicalBytes,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded caller contract.
    let steps =
        match unsafe { prepare_fire(builder, steps, count, None, out_bytes, out_diagnostics) } {
            Ok(steps) => steps,
            Err(status) => return status,
        };
    guarded(|| {
        // SAFETY: the caller lends a live, fenced plan.
        let recorder = unsafe { &*builder };
        let text = match &recorder.package {
            Some(package) => recorder.build_statement(&steps, result, package, &Default::default()),
            None => Err(invalid(
                ErrorCode::PLAN_CONTEXT_MISSING,
                "Explaining a statement requires a plan opened under a package",
            )),
        }
        .and_then(|built| {
            built
                .program
                .explain()
                .map(|explanation| explanation.text().into_bytes())
                .map_err(|error| contract_error(&error, "the statement cannot be explained"))
        });
        // SAFETY: both output slots were fenced and initialized above.
        unsafe { crate::staged::publish_canonical_bytes(text, out_bytes, out_diagnostics) }
    })
}

/// The canonical bytes of each plan the statement of `count` steps answering
/// as `result` runs, without I/O: one plan's canonical JSON per line, each
/// line ending in a newline, in execution order. These are the bytes every
/// SDK gives for the same statement, and what a capture build records for
/// each plan it dispatches. Close the buffer with
/// `type_bridge_canonical_bytes_close`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_plan_step_plan_bytes(
    builder: *mut TypeBridgePlanBuilder,
    steps: *const TypeBridgePlanStep,
    count: usize,
    result: u32,
    out_bytes: *mut *mut crate::canonical_archive::TypeBridgeCanonicalBytes,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded caller contract.
    let steps =
        match unsafe { prepare_fire(builder, steps, count, None, out_bytes, out_diagnostics) } {
            Ok(steps) => steps,
            Err(status) => return status,
        };
    guarded(|| {
        // SAFETY: the caller lends a live, fenced plan.
        let recorder = unsafe { &*builder };
        let lines = match &recorder.package {
            Some(package) => recorder.build_statement(&steps, result, package, &Default::default()),
            None => Err(invalid(
                ErrorCode::PLAN_CONTEXT_MISSING,
                "Encoding a statement's plans requires a plan opened under a package",
            )),
        }
        .and_then(|built| {
            let mut lines = Vec::new();
            for plan in built.program.plans() {
                // Canonical JSON escapes control characters, so a plan
                // never holds a newline.
                lines.extend(plan.canonical_bytes().map_err(|error| {
                    contract_error(&error, "the statement's plans cannot be encoded")
                })?);
                lines.push(b'\n');
            }
            Ok(lines)
        });
        // SAFETY: both output slots were fenced and initialized above.
        unsafe { crate::staged::publish_canonical_bytes(lines, out_bytes, out_diagnostics) }
    })
}

/// Stage the statement of `count` steps answering as `result` on a direct
/// or proxy transaction; its rows resolve after commit. Models over the
/// transaction's answer limits refuse the commit. Free the handle with
/// `type_bridge_staged_step_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_staged_transaction_stage_step(
    transaction: *mut crate::staged::TypeBridgeStagedTransaction,
    builder: *mut TypeBridgePlanBuilder,
    steps: *const TypeBridgePlanStep,
    count: usize,
    result: u32,
    out_staged: *mut *mut TypeBridgeStagedStep,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let (pointer, length) = match array_range(steps, count) {
        Ok(range) => range,
        Err(status) => return status,
    };
    let inputs = |outputs: &DirectOutputPreflight| {
        // SAFETY: a non-null transaction is live by contract.
        unsafe { crate::staged::check_transaction(outputs, transaction) }?;
        if !builder.is_null() {
            outputs.check_bytes(builder.cast(), size_of::<TypeBridgePlanBuilder>())?;
            // SAFETY: the caller lends this live builder and its captured package.
            unsafe { &*builder }.check_borrowed_ranges(outputs)?;
        }
        if !pointer.is_null() {
            outputs.check_bytes(pointer, length)?;
        }
        Ok(())
    };
    // SAFETY: the outputs are fenced against every input first.
    if let Err(status) = unsafe { prepare_handle_outputs(out_staged, out_diagnostics, inputs) } {
        return status;
    }
    if transaction.is_null() || builder.is_null() || (steps.is_null() && count != 0) {
        return TypeBridgeStatus::InvalidArgument;
    }
    // SAFETY: the plan is live, the step array readable and the diagnostics slot fenced.
    let steps = match unsafe { step_ids(&*builder, steps, count, out_diagnostics) } {
        Ok(ids) => ids,
        Err(status) => return status,
    };
    guarded(|| {
        // SAFETY: live handles, not shared across threads, by contract.
        let (transaction, recorder) = unsafe { (&mut *transaction, &*builder) };
        let staged = recorder
            .build_statement(
                &steps,
                result,
                transaction.package_state(),
                transaction.query_limits(),
            )
            .and_then(|built| {
                let staged = transaction.stage_step(&built.program)?;
                Ok(TypeBridgeStagedStep {
                    staged,
                    built,
                    origin: transaction.projected_origin(),
                    limits: transaction.answer_limits(),
                    rows: OnceLock::new(),
                })
            });
        match staged {
            Ok(staged) => {
                let handle = Box::new(staged);
                // SAFETY: the output slot was fenced and initialized above.
                unsafe { out_staged.write_unaligned(Box::into_raw(handle)) };
                TypeBridgeStatus::Ok
            }
            Err(error) => return_execution_error(error, out_diagnostics),
        }
    })
}

/// The rows of a staged statement after its transaction committed; the
/// handle keeps them, so repeated calls share one answer. Before a
/// successful commit, or when the answer breaks the statement's result
/// (`query_model_exactly_one`), the diagnostics say why. Free the rows with
/// `type_bridge_rows_result_free`; they outlive the staged handle and its
/// transaction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_staged_step_rows(
    staged: *const TypeBridgeStagedStep,
    out_rows: *mut *mut TypeBridgeRowsResult,
    out_diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let inputs = |outputs: &DirectOutputPreflight| {
        if staged.is_null() {
            return Ok(());
        }
        outputs.check_bytes(staged.cast(), size_of::<TypeBridgeStagedStep>())
    };
    // SAFETY: the outputs are fenced against the staged handle first.
    if let Err(status) = unsafe { prepare_handle_outputs(out_rows, out_diagnostics, inputs) } {
        return status;
    }
    if staged.is_null() {
        return TypeBridgeStatus::InvalidArgument;
    }
    guarded(|| {
        // SAFETY: a live staged handle by contract.
        let staged = unsafe { &*staged };
        let rows = match staged.rows.get() {
            Some(rows) => Ok(Arc::clone(rows)),
            None => staged
                .staged
                .outcome()
                .map_err(outcome_error)
                .and_then(|outcome| {
                    staged
                        .built
                        .rows(staged.origin.clone(), staged.limits, outcome)
                        .map_err(|error| (crate::execution_diagnostic::status_for(&error), error))
                })
                .map(|rows| Arc::clone(staged.rows.get_or_init(|| rows))),
        };
        // SAFETY: both output slots were fenced and initialized above.
        unsafe { publish_rows(rows, out_rows, out_diagnostics) }
    })
}

/// Free a staged step and null its owner slot. A null slot is a no-op.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_staged_step_free(staged: *mut *mut TypeBridgeStagedStep) {
    // SAFETY: forwarded owner-slot contract.
    unsafe { crate::staged::free_slot(staged) }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::execution_diagnostic::{
        TypeBridgeExecutionDiagnosticViewV1, type_bridge_execution_diagnostics_close,
        type_bridge_execution_diagnostics_get_v1,
    };
    use crate::test_support::{COMMIT_SUCCESS, fixture, package};
    use std::mem::MaybeUninit;

    #[test]
    fn step_layout_matches_the_c_header() {
        assert_eq!(size_of::<TypeBridgePlanStep>(), 16);
        assert_eq!(align_of::<TypeBridgePlanStep>(), 8);
        assert_eq!(std::mem::offset_of!(TypeBridgePlanStep, recording), 0);
        assert_eq!(std::mem::offset_of!(TypeBridgePlanStep, id), 8);
    }

    /// The first diagnostic's code; closes the handle.
    pub(crate) fn code(mut diagnostics: *mut TypeBridgeExecutionDiagnostics) -> String {
        let mut view = MaybeUninit::<TypeBridgeExecutionDiagnosticViewV1>::uninit();
        // SAFETY: a live diagnostics handle owned here; the view borrows it.
        unsafe {
            assert_eq!(
                type_bridge_execution_diagnostics_get_v1(diagnostics, 0, view.as_mut_ptr()),
                TypeBridgeStatus::Ok
            );
            let view = view.assume_init();
            let code = std::slice::from_raw_parts(view.code.data, view.code.length).to_vec();
            type_bridge_execution_diagnostics_close(&mut diagnostics);
            String::from_utf8(code).unwrap()
        }
    }

    #[cfg(all(
        target_os = "linux",
        target_arch = "x86_64",
        target_pointer_width = "64",
        target_endian = "little"
    ))]
    pub(crate) fn program(
        builder: &TypeBridgePlanBuilder,
        step: TypeBridgePlanStep,
    ) -> Arc<StepProgram> {
        assert_eq!(step.recording, ptr::from_ref(builder).cast());
        assert!(builder.error.is_none());
        builder
            .build_statement(
                &[step.id],
                TYPE_BRIDGE_PLAN_STEP_ROWS,
                builder.package.as_ref().unwrap(),
                &Default::default(),
            )
            .unwrap()
            .program
    }

    /// Use the generated names' ordinals, just as the package header does.
    pub(super) fn model<const N: usize>(
        b: &mut TypeBridgePlanBuilder,
        p: &TypeBridgeSchemaPackage,
        name: &str,
        fields: [&str; N],
    ) -> (u32, [u32; N]) {
        use crate::plan_builder::context::{
            type_bridge_plan_builder_model_field, type_bridge_plan_builder_type_token,
        };
        let (id, model) = p
            .state()
            ._projection
            .models()
            .iter()
            .find(|(id, _)| id.label().as_str() == name)
            .unwrap();
        let token = crate::test_support::model_token(p, id.clone());
        let mut model_id = u32::MAX;
        // SAFETY: the token, captured package and output slot live for the call.
        unsafe {
            assert_eq!(
                type_bridge_plan_builder_type_token(
                    b,
                    &token,
                    crate::test_support::byte_view(b"model_open"),
                    &mut model_id
                ),
                TypeBridgeStatus::Ok
            );
            let ids = fields.map(|name| {
                let index = model
                    .query_tokens()
                    .fields()
                    .keys()
                    .position(|field| field.attribute().label().as_str() == name)
                    .unwrap();
                let field = type_bridge_plan_builder_model_field(b, token.ordinal, index as u32);
                assert_ne!(field, u32::MAX);
                field
            });
            (model_id, ids)
        }
    }

    pub(super) fn item_package() -> TypeBridgeSchemaPackage {
        crate::test_support::package_from_source(
            "shop",
            &crate::test_support::purchase_package::keyed_source(),
        )
    }

    /// Rows of every person, on a plan captured under `package`.
    pub(crate) fn people(
        package: &crate::abi::TypeBridgeSchemaPackage,
    ) -> (Box<TypeBridgePlanBuilder>, TypeBridgePlanStep) {
        let mut builder = Box::new(TypeBridgePlanBuilder::new());
        builder.package = Some(Arc::clone(package.state()));
        let (person, []) = model(&mut builder, package, "person", []);
        let (mut thing, mut rows) = (u32::MAX, TypeBridgePlanStep::default());
        // SAFETY: a live builder and one writable slot per call.
        unsafe {
            assert_eq!(
                type_bridge_plan_step_thing(
                    &mut *builder,
                    TYPE_BRIDGE_PLAN_STEP_SUBTYPES,
                    person,
                    &mut thing
                ),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_plan_step_of(&mut *builder, thing, &mut rows),
                TypeBridgeStatus::Ok
            );
        }
        (builder, rows)
    }

    pub(crate) type Statement = (Box<TypeBridgePlanBuilder>, TypeBridgePlanStep);

    pub(crate) fn identifiers(p: &TypeBridgeSchemaPackage) -> (Statement, u32) {
        use crate::plan_builder::idioms::*;
        let (mut b, mut step) = people(p);
        let (_, [field]) = model(&mut b, p, "person", ["identifier"]);
        let mut value = u32::MAX;
        // SAFETY: people records the root at index zero and all carriers live here.
        unsafe {
            let column = type_bridge_plan_string_step_field(&mut *b, 0, field);
            assert_eq!(
                type_bridge_plan_string_step_value(&mut *b, column, &mut value),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_plan_step_select(
                    &mut *b,
                    &TYPE_BRIDGE_PLAN_STEP_COLUMN_VALUE,
                    &value,
                    1,
                    &mut step
                ),
                TypeBridgeStatus::Ok
            );
        }
        ((b, step), value)
    }

    pub(crate) fn delete_people(package: &TypeBridgeSchemaPackage) -> Statement {
        let (mut b, _) = people(package);
        let mut step = TypeBridgePlanStep::default();
        let iids = ["0x1e00000000000000000001", "0x1e00000000000000000002"]
            .map(|text| crate::iid::TypeBridgeIid::new(text).unwrap());
        let pointers = iids.each_ref().map(ptr::from_ref);
        // SAFETY: the IID list lives through the call that snapshots it.
        unsafe {
            let condition = type_bridge_plan_step_iid_in(&mut *b, 0, pointers.as_ptr(), 2);
            let mut target = u32::MAX;
            assert_eq!(
                type_bridge_plan_step_thing_and(&mut *b, 0, condition, &mut target),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_plan_step_delete(&mut *b, target, &mut step),
                TypeBridgeStatus::Ok
            );
        }
        (b, step)
    }

    pub(crate) fn person_pairs(package: &TypeBridgeSchemaPackage) -> Statement {
        let (mut b, _) = people(package);
        let mut step = TypeBridgePlanStep::default();
        // SAFETY: the first person root and the model are both id zero.
        unsafe {
            let mut second = u32::MAX;
            assert_eq!(
                type_bridge_plan_step_thing(
                    &mut *b,
                    TYPE_BRIDGE_PLAN_STEP_SUBTYPES,
                    0,
                    &mut second
                ),
                TypeBridgeStatus::Ok
            );
            let columns = [0, second];
            assert_eq!(
                type_bridge_plan_step_select(
                    &mut *b,
                    [TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL; 2].as_ptr(),
                    columns.as_ptr(),
                    2,
                    &mut step
                ),
                TypeBridgeStatus::Ok
            );
        }
        (b, step)
    }

    pub(crate) fn stage_count(
        tx: *mut TypeBridgeStagedTransaction,
        statement: &mut Statement,
    ) -> *mut TypeBridgeStagedStep {
        let (mut pending, mut d) = (ptr::dangling_mut(), ptr::dangling_mut());
        // SAFETY: callers hold the transaction; the statement owns its plan.
        let status = unsafe {
            type_bridge_staged_transaction_stage_step(
                tx,
                &mut *statement.0,
                &statement.1,
                1,
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                &mut pending,
                &mut d,
            )
        };
        assert_eq!(
            status,
            TypeBridgeStatus::Ok,
            "{:?}",
            crate::test_support::diagnostic(d)
        );
        assert!(d.is_null() && !pending.is_null());
        pending
    }

    pub(crate) fn read_count(
        pending: *const TypeBridgeStagedStep,
    ) -> Result<i64, TypeBridgeStatus> {
        use crate::plan_results::rows::*;
        let (mut rows, mut d) = (ptr::dangling_mut(), ptr::null_mut());
        // SAFETY: the caller holds the staged step; this helper releases its snapshot.
        unsafe {
            let status = type_bridge_staged_step_rows(pending, &mut rows, &mut d);
            if status != TypeBridgeStatus::Ok {
                assert!(rows.is_null());
                crate::test_support::close_diagnostics(&mut d);
                return Err(status);
            }
            let mut n = -1;
            assert_eq!(
                type_bridge_rows_result_integer_64(rows, 0, 0, &mut n, &mut d),
                TypeBridgeStatus::Ok
            );
            type_bridge_rows_result_free(&mut rows);
            Ok(n)
        }
    }

    /// A read staged on a handle derived with a cancellation that is
    /// requested before the commit: the commit answers `provider_cancelled`
    /// and opens no transaction, so nothing is sent.
    #[test]
    fn a_step_read_cancelled_before_dispatch_sends_nothing() {
        use crate::runtime::{
            type_bridge_cancellation_close, type_bridge_cancellation_open,
            type_bridge_cancellation_request, type_bridge_database_close,
            type_bridge_database_with_cancellation,
        };
        let fixture = fixture(vec![], COMMIT_SUCCESS);
        let (mut builder, rows) = people(&fixture.package);
        let (mut cancellation, mut cancelled, mut tx, mut staged, mut diagnostics) = (
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        // SAFETY: live handles and distinct writable slots; each owner is
        // released here.
        unsafe {
            assert_eq!(
                type_bridge_cancellation_open(&mut cancellation),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_database_with_cancellation(
                    &*fixture.database,
                    cancellation,
                    &mut cancelled,
                    &mut diagnostics,
                ),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                crate::staged::type_bridge_database_transaction(
                    cancelled,
                    crate::staged::TYPE_BRIDGE_TRANSACTION_READ,
                    &mut tx,
                    &mut diagnostics,
                ),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_staged_transaction_stage_step(
                    tx,
                    &mut *builder,
                    &rows,
                    1,
                    TYPE_BRIDGE_PLAN_STEP_COUNT,
                    &mut staged,
                    &mut diagnostics,
                ),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_cancellation_request(cancellation),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                crate::staged::type_bridge_staged_transaction_commit(tx, &mut diagnostics),
                TypeBridgeStatus::Cancelled
            );
            assert_eq!(code(diagnostics), "provider_cancelled");
            type_bridge_staged_step_free(&mut staged);
            crate::staged::type_bridge_staged_transaction_close(&mut tx);
            let mut diagnostics = ptr::null_mut();
            assert_eq!(
                type_bridge_database_close(&mut cancelled, &mut diagnostics),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_cancellation_close(&mut cancellation),
                TypeBridgeStatus::Ok
            );
        }
        assert!(fixture.state.opened_transactions().is_empty());
        assert_eq!(fixture.state.query_count(), 0);
    }

    /// An employment with its employee and employer read as three models:
    /// the root statement and one fetch per model column, four in all.
    const EMPLOYMENT: &str = r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
entities:
  person:
    owns:
      identifier: { key: true }
  company:
    owns:
      identifier: { key: true }
relations:
  employment:
    relates:
      employee: { card: 1 }
      employer: { card: 1 }
plays:
  person:
    employment: [employee]
  company:
    employment: [employer]
"#;

    fn employments_with_players(
        package: &crate::abi::TypeBridgeSchemaPackage,
    ) -> (Box<TypeBridgePlanBuilder>, TypeBridgePlanStep) {
        let mut b = Box::new(TypeBridgePlanBuilder::new());
        b.package = Some(Arc::clone(package.state()));
        let (person, []) = model(&mut b, package, "person", []);
        let (company, []) = model(&mut b, package, "company", []);
        let (employment, []) = model(&mut b, package, "employment", []);
        let relation = type_bridge_contract::id::TypeId::new(
            type_bridge_contract::id::TypeKind::Relation,
            "employment",
        )
        .unwrap();
        let roles = package.state()._projection.models()[&relation]
            .query_tokens()
            .roles();
        let token = crate::test_support::model_token(package, relation);
        let [employee, employer] = ["employee", "employer"].map(|label| {
            let index = roles
                .keys()
                .position(|role| role.label().as_str() == label)
                .unwrap();
            // SAFETY: employment was admitted under this token above.
            unsafe {
                crate::plan_builder::context::type_bridge_plan_builder_model_role(
                    &mut *b,
                    token.ordinal,
                    index as u32,
                )
            }
        });
        let (mut worker, mut firm, mut job) = (u32::MAX, u32::MAX, u32::MAX);
        let mut rows = TypeBridgePlanStep::default();
        // SAFETY: a live builder and one writable slot per call.
        unsafe {
            for (type_id, thing) in [
                (person, &mut worker),
                (company, &mut firm),
                (employment, &mut job),
            ] {
                assert_eq!(
                    type_bridge_plan_step_thing(
                        &mut *b,
                        TYPE_BRIDGE_PLAN_STEP_SUBTYPES,
                        type_id,
                        thing
                    ),
                    TypeBridgeStatus::Ok
                );
            }
            for (role, player) in [(employee, worker), (employer, firm)] {
                let linked = type_bridge_plan_step_links(&mut *b, job, role, player);
                assert_eq!(
                    type_bridge_plan_step_thing_and(&mut *b, job, linked, &mut job),
                    TypeBridgeStatus::Ok
                );
            }
            let kinds = [TYPE_BRIDGE_PLAN_STEP_COLUMN_MODEL; 3];
            let columns = [job, worker, firm];
            assert_eq!(
                type_bridge_plan_step_select(
                    &mut *b,
                    kinds.as_ptr(),
                    columns.as_ptr(),
                    3,
                    &mut rows
                ),
                TypeBridgeStatus::Ok
            );
        }
        (b, rows)
    }

    /// A relation with two players has four plans, but an empty selection
    /// spends a single statement. Zero still refuses before dispatch.
    #[test]
    fn the_default_descriptor_reads_a_relation_with_its_players_and_zero_still_refuses() {
        use crate::policy::QUERY_STATEMENTS_UNSET;
        use crate::query::TypeBridgeQueryExecutionLimitsV1;
        use crate::runtime::{type_bridge_database_close, type_bridge_database_with_limits};
        let default = TypeBridgeQueryExecutionLimitsV1 {
            struct_size: size_of::<TypeBridgeQueryExecutionLimitsV1>() as u32,
            version: 1,
            timeout_milliseconds: type_bridge_orm::DEFAULT_PROXY_QUERY_TIMEOUT_MILLISECONDS as i64,
            items: type_bridge_orm::DEFAULT_PROXY_QUERY_ITEMS,
            bytes: type_bridge_orm::DEFAULT_PROXY_QUERY_BYTES,
            graph_nodes: type_bridge_orm::DEFAULT_PROXY_QUERY_GRAPH_NODES,
            attribute_values: type_bridge_orm::DEFAULT_PROXY_QUERY_ATTRIBUTE_VALUES,
            collection_members: type_bridge_orm::DEFAULT_PROXY_QUERY_COLLECTION_MEMBERS,
            role_players: type_bridge_orm::DEFAULT_PROXY_QUERY_ROLE_PLAYERS,
            statements: QUERY_STATEMENTS_UNSET,
            collect_phase_timestamps: 0,
            reserved: [0; 4],
        };
        for (statements, refused) in [
            (QUERY_STATEMENTS_UNSET, false),
            (type_bridge_orm::DEFAULT_DIRECT_QUERY_STATEMENTS, false),
            (1, false),
            (0, true),
        ] {
            // No employment matches, so none of the fetches may run.
            let fixture = crate::test_support::fixture_from_source(
                EMPLOYMENT,
                vec![crate::test_support::Response::Result(
                    type_bridge_orm::session::backend::QueryResult::Rows(vec![]),
                )],
                COMMIT_SUCCESS,
            );
            let (mut builder, rows) = employments_with_players(&fixture.package);
            let limits = TypeBridgeQueryExecutionLimitsV1 {
                statements,
                ..default
            };
            let (mut limited, mut tx, mut staged, mut answer, mut diagnostics) = (
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            );
            // SAFETY: live handles and distinct writable slots; each owner
            // is released here.
            unsafe {
                let mut explanation = ptr::null_mut();
                assert_eq!(
                    type_bridge_plan_step_explain(
                        &mut *builder,
                        &rows,
                        1,
                        TYPE_BRIDGE_PLAN_STEP_ROWS,
                        &mut explanation,
                        &mut diagnostics,
                    ),
                    TypeBridgeStatus::Ok
                );
                let text = String::from_utf8((*explanation).bytes.clone()).unwrap();
                crate::canonical_archive::type_bridge_canonical_bytes_close(&mut explanation);
                assert_eq!(text.split("\n\n").count(), 4, "{text}");
                assert_eq!(
                    type_bridge_database_with_limits(
                        &*fixture.database,
                        &limits,
                        &mut limited,
                        &mut diagnostics,
                    ),
                    TypeBridgeStatus::Ok
                );
                assert_eq!(
                    crate::staged::type_bridge_database_transaction(
                        limited,
                        crate::staged::TYPE_BRIDGE_TRANSACTION_READ,
                        &mut tx,
                        &mut diagnostics,
                    ),
                    TypeBridgeStatus::Ok
                );
                let stage = type_bridge_staged_transaction_stage_step(
                    tx,
                    &mut *builder,
                    &rows,
                    1,
                    TYPE_BRIDGE_PLAN_STEP_ROWS,
                    &mut staged,
                    &mut diagnostics,
                );
                if refused {
                    assert_eq!(stage, TypeBridgeStatus::ResourceLimit, "{statements}");
                    assert_eq!(code(diagnostics), "statement_count_limit");
                } else {
                    assert_eq!(stage, TypeBridgeStatus::Ok);
                    assert_eq!(
                        crate::staged::type_bridge_staged_transaction_commit(tx, &mut diagnostics),
                        TypeBridgeStatus::Ok
                    );
                    assert_eq!(
                        type_bridge_staged_step_rows(staged, &mut answer, &mut diagnostics),
                        TypeBridgeStatus::Ok
                    );
                    crate::plan_results::rows::type_bridge_rows_result_free(&mut answer);
                }
                type_bridge_staged_step_free(&mut staged);
                crate::staged::type_bridge_staged_transaction_close(&mut tx);
                let mut diagnostics = ptr::null_mut();
                assert_eq!(
                    type_bridge_database_close(&mut limited, &mut diagnostics),
                    TypeBridgeStatus::Ok
                );
            }
            assert_eq!(
                fixture.state.query_count(),
                usize::from(!refused),
                "{statements}: {:?}",
                fixture.state.query_texts()
            );
        }
    }

    /// The code and the path, one `kind:text/text` per segment, of the
    /// first diagnostic; closes the handle.
    fn refusal(mut diagnostics: *mut TypeBridgeExecutionDiagnostics) -> (String, Vec<String>) {
        use crate::execution_diagnostic::{
            TypeBridgeExecutionDiagnosticPathViewV1, type_bridge_execution_diagnostics_path_get_v1,
        };
        let text = |view: TypeBridgeByteView| {
            if view.length == 0 {
                return String::new();
            }
            // SAFETY: the view borrows the live diagnostics handle.
            String::from_utf8(
                unsafe { std::slice::from_raw_parts(view.data, view.length) }.to_vec(),
            )
            .unwrap()
        };
        let mut path = Vec::new();
        loop {
            let mut view = MaybeUninit::<TypeBridgeExecutionDiagnosticPathViewV1>::uninit();
            // SAFETY: a live diagnostics handle and one writable view.
            if unsafe {
                type_bridge_execution_diagnostics_path_get_v1(
                    diagnostics,
                    0,
                    path.len(),
                    view.as_mut_ptr(),
                )
            } != TypeBridgeStatus::Ok
            {
                break;
            }
            // SAFETY: initialized by the successful call.
            let view = unsafe { view.assume_init() };
            path.push(format!(
                "{}:{}/{}/{}",
                view.kind as u32,
                text(view.primary),
                text(view.secondary),
                text(view.tertiary)
            ));
        }
        (
            code(std::mem::replace(&mut diagnostics, ptr::null_mut())),
            path,
        )
    }

    /// A double that is not finite and a Boolean other than zero or one
    /// are one refusal, `wrong_scalar_domain`, wherever they are written:
    /// a step insert, set, lookup or field comparison names the declaring
    /// owner and the field, and construction names the attribute.
    #[test]
    fn a_wrong_host_value_is_one_refusal_naming_its_field() {
        use crate::plan_builder::idioms::{
            type_bridge_plan_bool_literal, type_bridge_plan_bool_step_value,
            type_bridge_plan_double_64_add, type_bridge_plan_double_64_gt,
            type_bridge_plan_double_64_literal, type_bridge_plan_double_64_step_field,
            type_bridge_plan_double_64_step_value,
        };
        let package = crate::test_support::package_from_source(
            "hostvalue",
            "format: typebridge.schema/v2
attributes:
  code: { value: string }
  level: { value: double }
  flag: { value: boolean }
entities:
  gauge:
    owns:
      code: { key: true }
      level: { card: { min: 0, max: 1 } }
      flag: { card: { min: 0, max: 1 } }
",
        );
        let builder = || {
            let mut builder = Box::new(TypeBridgePlanBuilder::new());
            builder.package = Some(Arc::clone(package.state()));
            let (gauge, [level, flag]) = model(&mut builder, &package, "gauge", ["level", "flag"]);
            (builder, gauge, level, flag)
        };
        // The statement's refusal, read through explain.
        let explained = |builder: &mut TypeBridgePlanBuilder, step: TypeBridgePlanStep| {
            let (mut out, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
            // SAFETY: a live plan, a one-step array and distinct output slots.
            let status = unsafe {
                type_bridge_plan_step_explain(
                    builder,
                    &step,
                    1,
                    TYPE_BRIDGE_PLAN_STEP_ROWS,
                    &mut out,
                    &mut diagnostics,
                )
            };
            assert_eq!(status, TypeBridgeStatus::InvalidArgument);
            assert!(out.is_null());
            refusal(diagnostics)
        };
        let named = |field: &str| {
            (
                "wrong_scalar_domain".to_owned(),
                vec![
                    "3:entity/gauge/".to_owned(),
                    format!("4:entity/gauge/{field}"),
                ],
            )
        };
        // SAFETY (every block): live builders and one writable slot per call.
        let (mut b, gauge, level, _) = builder();
        let (mut value, mut thing, mut step) = (u32::MAX, u32::MAX, TypeBridgePlanStep::default());
        unsafe {
            type_bridge_plan_double_64_step_value(
                &mut *b,
                type_bridge_plan_double_64_literal(f64::NAN),
                &mut value,
            );
            type_bridge_plan_step_insert(
                &mut *b,
                gauge,
                0,
                &level,
                &value,
                1,
                ptr::null(),
                ptr::null(),
                0,
                &mut step,
                &mut thing,
            );
        }
        assert_eq!(explained(&mut b, step), named("level"), "insert");

        let (mut b, gauge, _, flag) = builder();
        unsafe {
            type_bridge_plan_bool_step_value(&mut *b, type_bridge_plan_bool_literal(2), &mut value);
            type_bridge_plan_step_thing(&mut *b, TYPE_BRIDGE_PLAN_STEP_SUBTYPES, gauge, &mut thing);
            type_bridge_plan_step_set(&mut *b, thing, &flag, &value, 1, &mut step);
        }
        assert_eq!(explained(&mut b, step), named("flag"), "set");

        let (mut b, gauge, level, _) = builder();
        unsafe {
            type_bridge_plan_double_64_step_value(
                &mut *b,
                type_bridge_plan_double_64_literal(f64::INFINITY),
                &mut value,
            );
            type_bridge_plan_step_thing_key(
                &mut *b,
                TYPE_BRIDGE_PLAN_STEP_SUBTYPES,
                gauge,
                level,
                value,
                &mut thing,
            );
            type_bridge_plan_step_of(&mut *b, thing, &mut step);
        }
        assert_eq!(explained(&mut b, step), named("level"), "get");

        let (mut b, gauge, level, _) = builder();
        unsafe {
            type_bridge_plan_step_thing(&mut *b, TYPE_BRIDGE_PLAN_STEP_SUBTYPES, gauge, &mut thing);
            let above = type_bridge_plan_double_64_gt(
                type_bridge_plan_double_64_literal(f64::NAN),
                type_bridge_plan_double_64_step_field(&mut *b, thing, level),
            );
            type_bridge_plan_step_thing_and(&mut *b, thing, above, &mut thing);
            type_bridge_plan_step_of(&mut *b, thing, &mut step);
        }
        assert_eq!(explained(&mut b, step), named("level"), "comparison");

        // Refused inside another operand, the literal is not the compared
        // one: the refusal keeps its own path.
        let (mut b, gauge, level, _) = builder();
        unsafe {
            type_bridge_plan_step_thing(&mut *b, TYPE_BRIDGE_PLAN_STEP_SUBTYPES, gauge, &mut thing);
            let read = type_bridge_plan_double_64_step_field(&mut *b, thing, level);
            let above = type_bridge_plan_double_64_gt(
                read,
                type_bridge_plan_double_64_add(read, type_bridge_plan_double_64_literal(f64::NAN)),
            );
            type_bridge_plan_step_thing_and(&mut *b, thing, above, &mut thing);
            type_bridge_plan_step_of(&mut *b, thing, &mut step);
        }
        assert_eq!(
            explained(&mut b, step),
            ("wrong_scalar_domain".to_owned(), vec![]),
            "another operand"
        );

        for (attribute, open) in [("level", f64::NAN.to_bits()), ("flag", 2)] {
            let token = crate::test_support::model_token(
                &package,
                type_bridge_contract::id::TypeId::new(
                    type_bridge_contract::id::TypeKind::Attribute,
                    attribute,
                )
                .unwrap(),
            );
            let (mut out, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
            // SAFETY: a live package and token and distinct output slots.
            let status = unsafe {
                if attribute == "level" {
                    crate::projected_value::type_bridge_projected_value_double_64_open(
                        &package,
                        &token,
                        open,
                        &mut out,
                        &mut diagnostics,
                    )
                } else {
                    crate::projected_value::type_bridge_projected_value_boolean_open(
                        &package,
                        &token,
                        open as u8,
                        &mut out,
                        &mut diagnostics,
                    )
                }
            };
            assert_ne!(status, TypeBridgeStatus::Ok);
            assert!(out.is_null());
            assert_eq!(
                refusal(diagnostics),
                (
                    "wrong_scalar_domain".to_owned(),
                    vec![format!("3:attribute/{attribute}/")]
                ),
                "construction of {attribute}"
            );
        }
    }

    #[test]
    fn a_statement_fires_only_on_its_plans_package_and_before_any_io() {
        let fixture = fixture(vec![], COMMIT_SUCCESS);
        let other = package("other");
        let (mut builder, rows) = people(&other);
        let (mut out, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: live handles, a one-id array and two distinct output slots.
        let status = unsafe {
            type_bridge_database_read(
                &*fixture.database,
                &mut *builder,
                &rows,
                1,
                TYPE_BRIDGE_PLAN_STEP_COUNT,
                &mut out,
                &mut diagnostics,
            )
        };
        assert_ne!(status, TypeBridgeStatus::Ok);
        assert!(out.is_null());
        assert_eq!(code(diagnostics), "generated_token_package_mismatch");
        assert_eq!(fixture.state.query_count(), 0);
    }

    #[test]
    fn only_recorded_build_errors_persist_across_statements() {
        let fixture = fixture(vec![], COMMIT_SUCCESS);
        let (mut builder, rows) = people(&fixture.package);
        let unknown = TypeBridgePlanStep { id: 7, ..rows };
        let explain_error =
            |builder: &mut TypeBridgePlanBuilder, steps: &[TypeBridgePlanStep], result| {
                let (mut out, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
                // SAFETY: live plan, readable ids and distinct output slots.
                let status = unsafe {
                    type_bridge_plan_step_explain(
                        builder,
                        steps.as_ptr(),
                        steps.len(),
                        result,
                        &mut out,
                        &mut diagnostics,
                    )
                };
                assert_eq!(status, TypeBridgeStatus::InvalidArgument);
                assert!(out.is_null());
                code(diagnostics)
            };
        for (steps, result, expected) in [
            (
                &[unknown][..],
                TYPE_BRIDGE_PLAN_STEP_ROWS,
                "c_plan_builder_id_unknown",
            ),
            (&[], TYPE_BRIDGE_PLAN_STEP_ROWS, "c_plan_builder_id_unknown"),
            (&[rows], 9, "c_plan_builder_constant_invalid"),
        ] {
            assert_eq!(explain_error(&mut builder, steps, result), expected);
            assert!(builder.error.is_none());
        }
        let ((mut keyed, selected), value) = identifiers(&fixture.package);
        let (person, [identifier]) = model(&mut keyed, &fixture.package, "person", ["identifier"]);
        let mut handle = u32::MAX;
        // SAFETY: live builder and one distinct, writable handle.
        unsafe {
            assert_eq!(
                type_bridge_plan_step_thing_key(
                    &mut *keyed,
                    9,
                    person,
                    identifier,
                    value,
                    &mut handle,
                ),
                TypeBridgeStatus::Ok
            );
        }
        assert_eq!(
            explain_error(&mut keyed, &[selected], TYPE_BRIDGE_PLAN_STEP_ROWS),
            "c_plan_builder_constant_invalid"
        );

        let mut unused = TypeBridgePlanStep::default();
        // SAFETY: live plan and a distinct writable step slot.
        unsafe {
            assert_eq!(
                type_bridge_plan_step_distinct(&mut *builder, unknown, &mut unused),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_plan_step_offset(&mut *builder, unknown, 1, &mut unused),
                TypeBridgeStatus::Ok
            );
        }
        for result in [TYPE_BRIDGE_PLAN_STEP_ROWS, TYPE_BRIDGE_PLAN_STEP_COUNT] {
            assert_eq!(
                explain_error(&mut builder, &[rows], result),
                "c_plan_builder_id_unknown"
            );
        }
        assert_eq!(fixture.state.query_count(), 0);
    }

    /// A staged step's rows after its transaction rolled back, and after a
    /// commit whose earlier statement failed: what happened, not a lifecycle
    /// refusal.
    #[test]
    fn staged_rows_after_a_rollback_or_a_failed_commit_say_what_happened() {
        use crate::test_support::Response;
        let fixture = fixture(vec![Response::Error], COMMIT_SUCCESS);
        let (mut builder, rows) = people(&fixture.package);
        let mut stage = |tx| {
            let (mut staged, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
            // SAFETY: live handles and distinct writable slots.
            let status = unsafe {
                type_bridge_staged_transaction_stage_step(
                    tx,
                    &mut *builder,
                    &rows,
                    1,
                    TYPE_BRIDGE_PLAN_STEP_COUNT,
                    &mut staged,
                    &mut diagnostics,
                )
            };
            assert_eq!(status, TypeBridgeStatus::Ok);
            staged
        };
        let rows_code = |staged| {
            let (mut out, mut diagnostics) = (ptr::null_mut(), ptr::null_mut());
            // SAFETY: a live staged step and distinct writable slots.
            let status =
                unsafe { type_bridge_staged_step_rows(staged, &mut out, &mut diagnostics) };
            assert_ne!(status, TypeBridgeStatus::Ok);
            assert!(out.is_null());
            code(diagnostics)
        };
        let mut tx = ptr::null_mut();
        let mut diagnostics = ptr::null_mut();
        // SAFETY: live handles; every owner is released here.
        unsafe {
            assert_eq!(
                crate::staged::type_bridge_database_transaction(
                    &*fixture.database,
                    crate::staged::TYPE_BRIDGE_TRANSACTION_READ,
                    &mut tx,
                    &mut diagnostics,
                ),
                TypeBridgeStatus::Ok
            );
            let mut discarded = stage(tx);
            assert_eq!(
                crate::staged::type_bridge_staged_transaction_rollback(tx),
                TypeBridgeStatus::Ok
            );
            assert_eq!(rows_code(discarded), "transaction_rolled_back");
            type_bridge_staged_step_free(&mut discarded);
            let (mut failing, mut later) = (stage(tx), stage(tx));
            assert_ne!(
                crate::staged::type_bridge_staged_transaction_commit(tx, &mut diagnostics),
                TypeBridgeStatus::Ok
            );
            assert!(!(*diagnostics).callback_cause().contains("provider-secret"));
            assert_eq!(code(diagnostics), "provider_operation_failed");
            assert_eq!(rows_code(later), "provider_operation_failed");
            type_bridge_staged_step_free(&mut failing);
            type_bridge_staged_step_free(&mut later);
            crate::staged::type_bridge_staged_transaction_close(&mut tx);
        }
        // The failing statement was sent; the later one was not.
        assert_eq!(fixture.state.query_count(), 1);
    }

    #[test]
    fn staged_rows_are_refused_before_commit_and_the_handle_frees_once() {
        let fixture = fixture(vec![], COMMIT_SUCCESS);
        let (mut builder, rows) = people(&fixture.package);
        let (_other, foreign) = people(&fixture.package);
        let (mut tx, mut staged, mut out, mut diagnostics) = (
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        // SAFETY: live handles and distinct writable slots; each owner is
        // released here.
        unsafe {
            assert_eq!(
                crate::staged::type_bridge_database_transaction(
                    &*fixture.database,
                    crate::staged::TYPE_BRIDGE_TRANSACTION_READ,
                    &mut tx,
                    &mut diagnostics,
                ),
                TypeBridgeStatus::Ok
            );
            let mixed = [rows, foreign];
            assert_eq!(
                type_bridge_staged_transaction_stage_step(
                    tx,
                    &mut *builder,
                    mixed.as_ptr(),
                    mixed.len(),
                    TYPE_BRIDGE_PLAN_STEP_COUNT,
                    &mut staged,
                    &mut diagnostics,
                ),
                TypeBridgeStatus::InvalidArgument
            );
            assert!(staged.is_null() && diagnostics.is_null());
            assert_eq!(
                type_bridge_staged_transaction_stage_step(
                    tx,
                    &mut *builder,
                    &rows,
                    1,
                    TYPE_BRIDGE_PLAN_STEP_COUNT,
                    &mut staged,
                    &mut diagnostics,
                ),
                TypeBridgeStatus::Ok
            );
            assert_eq!(
                type_bridge_staged_step_rows(staged, &mut out, &mut diagnostics),
                TypeBridgeStatus::InUse
            );
            assert!(out.is_null());
            assert_eq!(code(diagnostics), "staged_not_committed");
            type_bridge_staged_step_free(&mut staged);
            assert!(staged.is_null());
            type_bridge_staged_step_free(&mut staged);
            crate::staged::type_bridge_staged_transaction_close(&mut tx);
        }
        assert_eq!(fixture.state.query_count(), 0);
    }
}

#[cfg(test)]
mod authoring_tests;
#[cfg(test)]
pub(crate) mod bulk_tests;
