//! PyO3 seam for statements written as steps: the native layer under the
//! typed step surface, not a public API.
//!
//! Each class wraps one immutable core step value, so a Python step list
//! records the same plan as the same steps in Rust, TypeScript or C.
//! Identities (types, attributes, fields, roles) are the generated token
//! JSON the plan builder takes, and vocabularies (comparators, operators,
//! reducers, directions) their core spellings. A program builds the steps
//! under a plan authority (statements that answer no models) or a runtime
//! projection's model registry, explains them without a connection and
//! stages them on a transaction. An installed projection hydrates each committed
//! result from the shared positional row format.

use std::sync::Arc;

use crate::runtime_projection::StepProjection;
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{AttributeId, FunctionId, RoleId, TypeId};
use type_bridge_contract::migration_assertion::ValueComparator;
use type_bridge_contract::query_plan::{ArithOp, Builtin, OrderDirection, Reducer};
use type_bridge_contract::query_steps::{
    Column, Condition, ResultColumn, Step, StepResult, Thing, Value,
};
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::value::CanonicalValue;
use type_bridge_orm::plan_scalar::plan_value_type;
use type_bridge_orm::session::staged::PendingError;
use type_bridge_orm::step_program::{StagedStep, StepError, StepProgram};

use crate::errors::contract_error;

fn invalid(code: ErrorCode, message: &'static str) -> PyErr {
    contract_error(&Diagnostic::new(code, message))
}

fn identity(code: ErrorCode) -> PyErr {
    invalid(code, "generated token identity is not canonical")
}

fn type_id(type_json: &str) -> PyResult<TypeId> {
    serde_json::from_str(type_json).map_err(|_| identity(ErrorCode::INVALID_MODEL_IDENTITY))
}

fn attribute(name: &str) -> PyResult<AttributeId> {
    AttributeId::new(name).map_err(|error| contract_error(&error))
}

fn owns_id(owns_json: &str) -> PyResult<OwnsFactId> {
    (|| {
        let value: serde_json::Value = serde_json::from_str(owns_json).ok()?;
        let owner: TypeId = serde_json::from_value(value.get("owner")?.clone()).ok()?;
        let attribute = AttributeId::new(value.get("attribute")?.as_str()?).ok()?;
        OwnsFactId::new(owner, attribute).ok()
    })()
    .ok_or_else(|| identity(ErrorCode::INVALID_FIELD_IDENTITY))
}

fn role_id(role_json: &str) -> PyResult<RoleId> {
    serde_json::from_str(role_json).map_err(|_| identity(ErrorCode::INVALID_ROLE_IDENTITY))
}

/// A closed vocabulary spelling the core parses.
fn parsed<T: std::str::FromStr>(value: &str) -> PyResult<T>
where
    Diagnostic: From<T::Err>,
{
    value
        .parse()
        .map_err(|error| contract_error(&Diagnostic::from(error)))
}

/// A closed vocabulary spelling, as the core serializes it.
fn spelling<T: serde::de::DeserializeOwned>(value: &str, message: &'static str) -> PyResult<T> {
    serde_json::from_value(serde_json::Value::String(value.to_owned()))
        .map_err(|_| invalid(ErrorCode::PLAN_BUILDER_EXPR_INVALID, message))
}

fn fields(fields: Vec<(String, PyRef<'_, PyStepValue>)>) -> PyResult<Vec<(OwnsFactId, Value)>> {
    fields
        .into_iter()
        .map(|(owns, value)| Ok((owns_id(&owns)?, value.0.clone())))
        .collect()
}

fn owns_ids(fields: Vec<String>) -> PyResult<Vec<OwnsFactId>> {
    fields.iter().map(|field| owns_id(field)).collect()
}

fn values(values: Vec<PyRef<'_, PyStepValue>>) -> Vec<Value> {
    values.into_iter().map(|value| value.0.clone()).collect()
}

/// A TypeQL variable of one type, with its conditions.
#[pyclass(name = "_StepThing", module = "type_bridge_core", frozen)]
pub(crate) struct PyStepThing(pub(crate) Thing);

#[pymethods]
impl PyStepThing {
    /// Things of exactly `type_json`.
    #[staticmethod]
    fn exact(type_json: &str) -> PyResult<Self> {
        Ok(Self(Thing::exact(type_id(type_json)?)))
    }

    /// Things of `type_json` or a subtype.
    #[staticmethod]
    fn subtypes(type_json: &str) -> PyResult<Self> {
        Ok(Self(Thing::subtypes(type_id(type_json)?)))
    }

    /// Things whose field `key` equals `value`: one by a key, every match
    /// by any other field.
    #[staticmethod]
    #[pyo3(signature = (type_json, key, value, *, exact=false))]
    fn get(
        type_json: &str,
        key: &str,
        value: PyRef<'_, PyStepValue>,
        exact: bool,
    ) -> PyResult<Self> {
        let get = if exact { Thing::get_exact } else { Thing::get };
        Ok(Self(get(
            type_id(type_json)?,
            attribute(key)?,
            value.0.clone(),
        )))
    }

    /// The same thing, also satisfying `condition`.
    fn and_(&self, condition: PyRef<'_, PyStepCondition>) -> Self {
        Self(self.0.and(condition.0.clone()))
    }

    /// Whether both name the same variable.
    fn same(&self, other: PyRef<'_, Self>) -> bool {
        self.0.same(&other.0)
    }

    /// The value of the thing's `attribute`.
    fn field(&self, attribute_name: &str) -> PyResult<PyStepValue> {
        Ok(PyStepValue(self.0.field(attribute(attribute_name)?)))
    }

    /// The thing's IID.
    fn iid(&self) -> PyStepValue {
        PyStepValue(self.0.iid())
    }

    /// This relation links `player` in `role_json`.
    fn links(&self, role_json: &str, player: PyRef<'_, Self>) -> PyResult<PyStepCondition> {
        Ok(PyStepCondition(
            self.0.links(role_id(role_json)?, &player.0),
        ))
    }

    /// The thing owns a value of `attribute`.
    fn has(&self, attribute_name: &str) -> PyResult<PyStepCondition> {
        Ok(PyStepCondition(self.0.has(attribute(attribute_name)?)))
    }

    /// The thing owns no value of `attribute`.
    fn lacks(&self, attribute_name: &str) -> PyResult<PyStepCondition> {
        Ok(PyStepCondition(self.0.lacks(attribute(attribute_name)?)))
    }

    /// The thing is of `type_json`, or of a subtype when `subtypes`.
    fn is_(&self, type_json: &str, subtypes: bool) -> PyResult<PyStepCondition> {
        Ok(PyStepCondition(self.0.is(type_id(type_json)?, subtypes)))
    }

    /// The thing as a plan: rows of its model.
    fn step(&self) -> PyStep {
        PyStep(self.0.step())
    }

    /// Write `fields` on every matched thing.
    fn set(&self, fields: Vec<(String, PyRef<'_, PyStepValue>)>) -> PyResult<PyStep> {
        Ok(PyStep(self.0.set(self::fields(fields)?)))
    }

    /// Delete every matched thing.
    fn delete(&self) -> PyStep {
        PyStep(self.0.delete())
    }

    /// Remove the fields `owns_json` from every matched thing; the typed
    /// surface's `set(field=None)`.
    fn unset(&self, fields: Vec<String>) -> PyResult<PyStep> {
        Ok(PyStep(self.0.unset(owns_ids(fields)?)))
    }
}

/// An expression over things.
#[pyclass(name = "_StepValue", module = "type_bridge_core", frozen)]
pub(crate) struct PyStepValue(pub(crate) Value);

fn literal_value(domain: &str, value: &Bound<'_, PyAny>) -> PyResult<CanonicalValue> {
    // `vector` names the family: a vector literal has its elements' length.
    if domain == "vector" {
        return crate::plan_runtime::python_vector(value);
    }
    let tag = plan_value_type(domain).map_err(|error| contract_error(&error))?;
    crate::plan_builder_runtime::plan_scalar(tag, value)
}

impl PyStepValue {
    pub(crate) fn field_literal(
        projection: &type_bridge_orm::InstalledRuntimeProjection,
        owns_json: &str,
        domain: &str,
        value: &Bound<'_, PyAny>,
    ) -> PyResult<Self> {
        let field = owns_id(owns_json)?;
        let value = literal_value(domain, value)?;
        // A vector's length is part of its type, which the plan compares with
        // the field's (the one check); a vector takes no value constraint.
        if !matches!(value, CanonicalValue::Vector(_)) {
            projection
                .validate_canonical_field_value(field.owner(), &field, &value)
                .map_err(|error| crate::errors::sdk_error(&error))?;
        }
        Ok(Self(Value::literal(value)))
    }
}

#[pymethods]
impl PyStepValue {
    /// A constant of `value_type`, converted as the plan builder does.
    #[staticmethod]
    fn literal(value_type: &str, value: &Bound<'_, PyAny>) -> PyResult<Self> {
        Ok(Self(Value::literal(literal_value(value_type, value)?)))
    }

    /// Offset-independent identity for a zoned value outside Python's native range.
    #[staticmethod]
    fn zoned_instant_nanoseconds(value: &str) -> PyResult<i128> {
        type_bridge_schema::parse_provider_datetime_tz_evidence(value)
            .map(|value| value.semantic_utc_nanoseconds())
            .map_err(|error| contract_error(&error))
    }

    /// Compare lossless loaded temporal values without passing through the
    /// microsecond resolution and year range of Python's datetime classes.
    #[staticmethod]
    fn compare_temporal(
        domain: &str,
        left: &Bound<'_, PyAny>,
        comparator: &str,
        right: &Bound<'_, PyAny>,
    ) -> PyResult<bool> {
        let left = literal_value(domain, left)?;
        let right = literal_value(domain, right)?;
        let order = left.semantic_cmp_same_domain(&right);
        Ok(match comparator {
            "equal" => order.map_or(left == right, |o| o.is_eq()),
            "not_equal" => order.map_or(left != right, |o| !o.is_eq()),
            "less" => order.is_some_and(|o| o.is_lt()),
            "less_or_equal" => order.is_some_and(|o| o.is_le()),
            "greater" => order.is_some_and(|o| o.is_gt()),
            "greater_or_equal" => order.is_some_and(|o| o.is_ge()),
            _ => {
                return Err(invalid(
                    ErrorCode::PLAN_BUILDER_EXPR_INVALID,
                    "unknown temporal comparator",
                ));
            }
        })
    }

    /// `lhs op rhs`, `op` one of `add`, `sub`, `mul`, `div`, `mod`, `pow`.
    #[staticmethod]
    fn arith(op: &str, lhs: PyRef<'_, Self>, rhs: PyRef<'_, Self>) -> PyResult<Self> {
        Ok(Self(Value::arith(
            spelling::<ArithOp>(op, "unknown arithmetic operator")?,
            lhs.0.clone(),
            rhs.0.clone(),
        )))
    }

    /// A builtin call over `args`.
    #[staticmethod]
    fn call(func: &str, args: Vec<PyRef<'_, Self>>) -> PyResult<Self> {
        Ok(Self(Value::call(
            spelling::<Builtin>(func, "unknown builtin function")?,
            values(args),
        )))
    }

    /// `thing` itself, as a schema function's argument.
    #[staticmethod]
    fn thing(thing: PyRef<'_, PyStepThing>) -> Self {
        Self(Value::thing(&thing.0))
    }

    /// The scalar a schema function returns for `args`.
    #[staticmethod]
    fn function(function: &str, args: Vec<PyRef<'_, Self>>) -> PyResult<Self> {
        let function = FunctionId::new(function).map_err(|error| contract_error(&error))?;
        Ok(Self(Value::function(function, values(args))))
    }

    /// `self comparator other`.
    fn compare(&self, comparator: &str, other: PyRef<'_, Self>) -> PyResult<PyStepCondition> {
        let comparator: ValueComparator = parsed(comparator)?;
        Ok(PyStepCondition(self.0.compare(comparator, &other.0)))
    }
}

/// A pattern rows satisfy.
#[pyclass(name = "_StepCondition", module = "type_bridge_core", frozen)]
pub(crate) struct PyStepCondition(Condition);

#[pymethods]
impl PyStepCondition {
    /// Every condition holds.
    #[staticmethod]
    fn all_(conditions: Vec<PyRef<'_, Self>>) -> Self {
        Self(Condition::all(
            conditions.into_iter().map(|c| c.0.clone()).collect(),
        ))
    }

    /// At least one condition holds.
    #[staticmethod]
    fn any_(conditions: Vec<PyRef<'_, Self>>) -> Self {
        Self(Condition::any(
            conditions.into_iter().map(|c| c.0.clone()).collect(),
        ))
    }

    /// The condition does not hold.
    fn not_(&self) -> Self {
        Self(self.0.not())
    }

    /// `target` is reachable from `source` in `minimum..=maximum` hops of
    /// `relation_json`, each from its `from_json` to its `to_json` player.
    #[staticmethod]
    fn reachable(
        source: PyRef<'_, PyStepThing>,
        target: PyRef<'_, PyStepThing>,
        relation_json: &str,
        from_json: &str,
        to_json: &str,
        minimum: i64,
        maximum: i64,
    ) -> PyResult<Self> {
        // The core refuses a reversed range and a depth past its ceiling;
        // only a hop count no plan can hold is refused here, as in Node.
        let hops = |hops: i64| {
            u8::try_from(hops).map_err(|_| {
                invalid(
                    ErrorCode::PLAN_BUILDER_EXPR_INVALID,
                    "hop count out of range",
                )
            })
        };
        Ok(Self(Condition::reachable(
            &source.0,
            &target.0,
            type_id(relation_json)?,
            role_id(from_json)?,
            role_id(to_json)?,
            hops(minimum)?..=hops(maximum)?,
        )))
    }
}

/// One stage of a statement, or the result it ends with.
#[pyclass(name = "_Step", module = "type_bridge_core", frozen)]
pub(crate) struct PyStep(pub(crate) Step);

#[pymethods]
impl PyStep {
    /// Order the rows by `(value, "ascending" | "descending")` terms.
    fn sort(&self, terms: Vec<(PyRef<'_, PyStepValue>, String)>) -> PyResult<Self> {
        let terms = terms
            .into_iter()
            .map(|(value, direction)| Ok((value.0.clone(), parsed::<OrderDirection>(&direction)?)))
            .collect::<PyResult<Vec<_>>>()?;
        Ok(Self(self.0.sort(terms)))
    }

    /// Keep one row per combination of handles in scope.
    fn distinct(&self) -> Self {
        Self(self.0.distinct())
    }

    /// Skip `rows` rows.
    fn offset(&self, rows: u64) -> Self {
        Self(self.0.offset(rows))
    }

    /// Keep at most `rows` rows.
    fn limit(&self, rows: u64) -> Self {
        Self(self.0.limit(rows))
    }

    /// Write `fields` on `thing` once per row.
    fn set(
        &self,
        thing: PyRef<'_, PyStepThing>,
        fields: Vec<(String, PyRef<'_, PyStepValue>)>,
    ) -> PyResult<Self> {
        Ok(Self(self.0.set(&thing.0, self::fields(fields)?)))
    }

    /// Delete `thing` once per row.
    fn unset(&self, thing: PyRef<'_, PyStepThing>, fields: Vec<String>) -> PyResult<Self> {
        Ok(Self(self.0.unset(&thing.0, owns_ids(fields)?)))
    }

    fn delete(&self, thing: PyRef<'_, PyStepThing>) -> Self {
        Self(self.0.delete(&thing.0))
    }

    /// Link (or unlink) `player` in `relation`'s `role_json` once per row.
    #[pyo3(signature = (relation, role_json, player, unlink=false))]
    fn link(
        &self,
        relation: PyRef<'_, PyStepThing>,
        role_json: &str,
        player: PyRef<'_, PyStepThing>,
        unlink: bool,
    ) -> PyResult<Self> {
        Ok(Self(self.0.link(
            &relation.0,
            role_id(role_json)?,
            &player.0,
            unlink,
        )))
    }

    /// At most one row.
    fn first(&self) -> Self {
        Self(self.0.first())
    }

    /// Exactly one row.
    fn one(&self) -> Self {
        Self(self.0.one())
    }

    /// The number of rows.
    fn count(&self) -> Self {
        Self(self.0.count())
    }

    /// Whether a read matches any row.
    fn exists(&self) -> Self {
        Self(self.0.exists())
    }

    /// Reduce the rows: `reducers` are `(spelling, value or None)`.
    fn reduce(
        &self,
        groups: Vec<PyRef<'_, PyStepValue>>,
        reducers: Vec<(String, Option<PyRef<'_, PyStepValue>>)>,
    ) -> PyResult<Self> {
        let reducers = reducers
            .into_iter()
            .map(|(reducer, value)| {
                Ok((
                    parsed::<Reducer>(&reducer)?,
                    value.map(|value| value.0.clone()),
                ))
            })
            .collect::<PyResult<Vec<_>>>()?;
        Ok(Self(self.0.reduce(values(groups), reducers)))
    }
}

/// Insert a thing of `type_json`; returns the step and the thing it creates.
#[pyfunction]
fn _step_insert(
    type_json: &str,
    fields: Vec<(String, PyRef<'_, PyStepValue>)>,
    players: Vec<(String, PyRef<'_, PyStepThing>)>,
) -> PyResult<(PyStep, PyStepThing)> {
    create(
        type_json,
        fields,
        players,
        type_bridge_contract::query_steps::insert,
    )
}

/// Insert a thing of `type_json` unless an equal one exists.
#[pyfunction]
#[pyo3(signature = (type_json, fields, players, *, exact=false))]
fn _step_put(
    type_json: &str,
    fields: Vec<(String, PyRef<'_, PyStepValue>)>,
    players: Vec<(String, PyRef<'_, PyStepThing>)>,
    exact: bool,
) -> PyResult<(PyStep, PyStepThing)> {
    use type_bridge_contract::query_steps::{put, put_exact};
    create(
        type_json,
        fields,
        players,
        if exact { put_exact } else { put },
    )
}

/// Insert one thing of `type_json` per row: each row its literal fields and
/// its players, as `_step_insert` takes them. A statement of its own.
#[pyfunction]
fn _step_insert_many(type_json: &str, rows: Vec<PyRow<'_>>) -> PyResult<PyStep> {
    Ok(PyStep(type_bridge_contract::query_steps::insert_many(
        type_id(type_json)?,
        many(rows)?,
    )))
}

/// `_step_insert_many` as TypeQL `put`.
#[pyfunction]
#[pyo3(signature = (type_json, rows, *, exact=false))]
fn _step_put_many(type_json: &str, rows: Vec<PyRow<'_>>, exact: bool) -> PyResult<PyStep> {
    use type_bridge_contract::query_steps::{put_exact_many, put_many};
    let put = if exact { put_exact_many } else { put_many };
    Ok(PyStep(put(type_id(type_json)?, many(rows)?)))
}

type PyRow<'py> = (
    Vec<(String, PyRef<'py, PyStepValue>)>,
    Vec<(String, PyRef<'py, PyStepThing>)>,
);

fn many(rows: Vec<PyRow<'_>>) -> PyResult<Vec<type_bridge_contract::query_steps::Row>> {
    rows.into_iter()
        .map(|(row_fields, row_players)| {
            Ok(type_bridge_contract::query_steps::Row {
                fields: fields(row_fields)?,
                players: players(row_players)?,
            })
        })
        .collect()
}

fn players(players: Vec<(String, PyRef<'_, PyStepThing>)>) -> PyResult<Vec<(RoleId, Thing)>> {
    players
        .into_iter()
        .map(|(role, player)| Ok((role_id(&role)?, player.0.clone())))
        .collect()
}

fn create(
    type_json: &str,
    fields: Vec<(String, PyRef<'_, PyStepValue>)>,
    players: Vec<(String, PyRef<'_, PyStepThing>)>,
    create: impl FnOnce(TypeId, Vec<(OwnsFactId, Value)>, Vec<(RoleId, Thing)>) -> (Step, Thing),
) -> PyResult<(PyStep, PyStepThing)> {
    let players = self::players(players)?;
    let (step, thing) = create(type_id(type_json)?, self::fields(fields)?, players);
    Ok((PyStep(step), PyStepThing(thing)))
}

/// Select `columns` as the result: `("model" | "optional" | "collect",
/// thing)` or `("value", value)`. A collected column lists, per row, the
/// models of its thing that match there.
#[pyfunction]
fn _step_select(columns: Vec<(String, Bound<'_, PyAny>)>) -> PyResult<PyStep> {
    let columns = columns
        .into_iter()
        .map(|(kind, column)| {
            Ok(match kind.as_str() {
                "model" => Column::Model(column.cast::<PyStepThing>()?.get().0.clone()),
                "optional" => Column::Optional(column.cast::<PyStepThing>()?.get().0.clone()),
                "collect" => Column::Collect(column.cast::<PyStepThing>()?.get().0.clone()),
                "value" => Column::Value(column.cast::<PyStepValue>()?.get().0.clone()),
                _ => {
                    return Err(invalid(
                        ErrorCode::PLAN_BUILDER_HANDLE_UNKNOWN,
                        "a column is a model, an optional model, a value or a collected model",
                    ));
                }
            })
        })
        .collect::<PyResult<Vec<_>>>()?;
    Ok(PyStep(type_bridge_contract::query_steps::select(columns)))
}

/// Select `left` and `right` although nothing connects them.
#[pyfunction]
fn _step_cross(left: PyRef<'_, PyStepThing>, right: PyRef<'_, PyStepThing>) -> PyStep {
    PyStep(type_bridge_contract::query_steps::cross(&left.0, &right.0))
}

/// Join `steps` into one statement; the last step is the result.
#[pyfunction]
fn _step_plan(steps: Vec<PyRef<'_, PyStep>>) -> PyStep {
    let steps: Vec<Step> = steps.into_iter().map(|step| step.0.clone()).collect();
    PyStep(type_bridge_contract::query_steps::plan(&steps))
}

fn result_json(result: &StepResult) -> serde_json::Value {
    let columns = |columns: &[ResultColumn]| {
        columns
            .iter()
            .map(|column| match column {
                ResultColumn::Model { type_id, optional } => {
                    serde_json::json!({"kind": "model", "type": type_id, "optional": optional})
                }
                ResultColumn::Value { optional } => {
                    serde_json::json!({"kind": "value", "optional": optional})
                }
                ResultColumn::Collect { type_id } => {
                    serde_json::json!({"kind": "collect", "type": type_id})
                }
            })
            .collect::<Vec<_>>()
    };
    match result {
        StepResult::Rows(shape) => serde_json::json!({"kind": "rows", "columns": columns(shape)}),
        StepResult::Optional(shape) => {
            serde_json::json!({"kind": "optional", "columns": columns(shape)})
        }
        StepResult::One(shape) => serde_json::json!({"kind": "one", "columns": columns(shape)}),
        StepResult::Count => serde_json::json!({"kind": "count"}),
        StepResult::Exists => serde_json::json!({"kind": "exists"}),
        StepResult::Values { groups, reducers } => {
            serde_json::json!({"kind": "values", "groups": groups, "reducers": reducers})
        }
    }
}

/// The transaction a statement is built for.
#[derive(FromPyObject)]
enum StepTransaction<'py> {
    Staged(PyRef<'py, crate::staged_transaction_runtime::PyStagedTransaction>),
    Borrowed(PyRef<'py, crate::orm_runtime::PyTransactionContext>),
}

/// A statement built for one schema: its plans and the statements that
/// fetch its models.
#[pyclass(name = "_StepProgram", module = "type_bridge_core", frozen)]
pub(crate) struct PyStepProgram {
    program: Arc<StepProgram>,
    projection: Option<StepProjection>,
}

#[pymethods]
impl PyStepProgram {
    /// Build `step` under a `PlanAuthority` (a statement answering no
    /// models) or the model registry of either generated family, within the
    /// query limits `transaction`'s connection was given.
    #[new]
    #[pyo3(signature = (step, schema, transaction = None))]
    fn new(
        step: PyRef<'_, PyStep>,
        schema: &Bound<'_, PyAny>,
        transaction: Option<StepTransaction<'_>>,
    ) -> PyResult<Self> {
        let limits = match transaction {
            Some(StepTransaction::Staged(transaction)) => {
                transaction.with(|transaction| Ok(transaction.given_query_limits()))?
            }
            Some(StepTransaction::Borrowed(transaction)) => {
                transaction.handles().0.given_query_limits()
            }
            None => None,
        };
        let recorded = step
            .0
            .record_with_limits(limits.unwrap_or_default())
            .map_err(|error| contract_error(&error))?;
        let (program, projection) =
            if let Ok(authority) = schema.cast::<crate::plan_runtime::PyPlanAuthority>() {
                (
                    StepProgram::without_models(&authority.get().authority(), recorded),
                    None,
                )
            } else {
                let projection = StepProjection::from_schema(schema)?;
                (
                    StepProgram::new(projection.registry()?, recorded),
                    Some(projection),
                )
            };
        Ok(Self {
            program: Arc::new(program.map_err(|e| contract_error(&e))?),
            projection,
        })
    }

    /// What the statement answers, as JSON.
    fn result_json(&self) -> String {
        result_json(self.program.result()).to_string()
    }

    /// Whether the statement writes.
    fn writes(&self) -> bool {
        self.program.writes()
    }

    /// The canonical bytes of each plan, in execution order.
    fn plan_bytes<'py>(&self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyBytes>>> {
        self.program
            .plans()
            .iter()
            .map(|plan| {
                let bytes = plan
                    .canonical_bytes()
                    .map_err(|error| contract_error(&error))?;
                Ok(PyBytes::new(py, &bytes))
            })
            .collect()
    }

    /// The program every target runs, without a connection, as canonical
    /// JSON.
    fn explain_json(&self) -> PyResult<String> {
        let explanation = self
            .program
            .explain()
            .map_err(|error| contract_error(&error))?;
        let bytes = explanation
            .canonical_bytes()
            .map_err(|error| contract_error(&error))?;
        String::from_utf8(bytes).map_err(|_| pyo3::exceptions::PyValueError::new_err("utf-8"))
    }

    /// The program's provider statements as text, the same in every SDK.
    fn explain_text(&self) -> PyResult<String> {
        Ok(self
            .program
            .explain()
            .map_err(|error| contract_error(&error))?
            .text())
    }

    /// Execute in the callback owner's context and hydrate the provisional answer.
    fn execute(
        &self,
        py: Python<'_>,
        transaction: &crate::orm_runtime::PyTransactionContext,
        layout: Option<crate::runtime_projection::StepLayout>,
    ) -> PyResult<Py<PyAny>> {
        let projection = self.projection.as_ref().ok_or_else(missing_projection)?;
        let (context, runtime) = transaction.handles();
        let origin = type_bridge_orm::ProjectedQueryOrigin::for_transaction(&context)
            .map_err(crate::match_runtime::py_sdk_diagnostic)?;
        let (limits, signal, deadline) = context
            .step_execution_budget()
            .map_err(crate::orm_runtime::py_orm_error)?;
        let outcome = crate::orm_runtime::provider_block_on(
            py,
            &runtime,
            self.program.execute(&context, limits, &signal, deadline),
        )
        .map_err(crate::orm_runtime::py_orm_error)?;
        projection.result(py, &self.program, &outcome, origin, limits, layout.as_ref())
    }

    /// Queue the statement in `transaction`; its outcome resolves at commit.
    fn stage(
        &self,
        transaction: PyRef<'_, crate::staged_transaction_runtime::PyStagedTransaction>,
    ) -> PyResult<PyStagedStep> {
        transaction
            .stage_step(&self.program)
            .map(|pending| PyStagedStep {
                pending,
                program: Arc::clone(&self.program),
                projection: self.projection.clone(),
                origin: transaction.origin(),
                limits: transaction.step_limits(),
            })
    }
}

/// A staged statement.
#[pyclass(name = "_StagedStep", module = "type_bridge_core", frozen)]
pub(crate) struct PyStagedStep {
    pending: StagedStep,
    program: Arc<StepProgram>,
    projection: Option<StepProjection>,
    origin: type_bridge_orm::ProjectedQueryOrigin,
    limits: type_bridge_orm::QueryExecutionResourceLimits,
}

#[pymethods]
impl PyStagedStep {
    /// Decode the committed result through the same installed model registry as the plan.
    #[pyo3(signature = (layout=None))]
    fn result(
        &self,
        py: Python<'_>,
        layout: Option<crate::runtime_projection::StepLayout>,
    ) -> PyResult<Py<PyAny>> {
        let outcome = self.pending.outcome().map_err(|error| match error {
            // Read inside the block, before its commit. After the block, the
            // handle answers what happened: its rollback or the commit's failure.
            StepError::Pending(PendingError::NotCommitted) => {
                crate::errors::table_error(ErrorCode::STAGED_NOT_COMMITTED)
            }
            other => step_error(other),
        })?;
        let projection = self.projection.as_ref().ok_or_else(missing_projection)?;
        projection.result(
            py,
            &self.program,
            &outcome,
            self.origin.clone(),
            self.limits,
            layout.as_ref(),
        )
    }

    /// The committed outcome as JSON; raises the staged failure.
    fn outcome_json(&self) -> PyResult<String> {
        Ok(self
            .pending
            .outcome()
            .map_err(step_error)?
            .to_json()
            .to_string())
    }
}

fn missing_projection() -> PyErr {
    invalid(
        ErrorCode::PLAN_RETURNING_MODELS_SHAPE,
        "step result hydration requires an installed projection",
    )
}

fn step_error(error: StepError) -> PyErr {
    match error {
        StepError::Pending(error) => crate::staged_transaction_runtime::pending_error(&error),
        StepError::Commit(error) => crate::staged_transaction_runtime::commit_error(&error),
        StepError::Answer(diagnostic) => contract_error(&diagnostic),
    }
}

/// Render an offline explanation, including one restored from JSON.
#[pyfunction]
fn _program_explanation_text(json: &str) -> PyResult<String> {
    let explanation: type_bridge_orm::execution_program::ExecutionProgramExplanation =
        serde_json::from_str(json)
            .map_err(|error| pyo3::exceptions::PyValueError::new_err(error.to_string()))?;
    Ok(explanation.text())
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<PyStepThing>()?;
    module.add_class::<PyStepValue>()?;
    module.add_class::<PyStepCondition>()?;
    module.add_class::<PyStep>()?;
    module.add_class::<PyStepProgram>()?;
    module.add_class::<PyStagedStep>()?;
    module.add_function(wrap_pyfunction!(_step_insert, module)?)?;
    module.add_function(wrap_pyfunction!(_step_put, module)?)?;
    module.add_function(wrap_pyfunction!(_step_insert_many, module)?)?;
    module.add_function(wrap_pyfunction!(_step_put_many, module)?)?;
    module.add_function(wrap_pyfunction!(_step_select, module)?)?;
    module.add_function(wrap_pyfunction!(_step_cross, module)?)?;
    module.add_function(wrap_pyfunction!(_step_plan, module)?)?;
    module.add_function(wrap_pyfunction!(_program_explanation_text, module)?)?;
    Ok(())
}
