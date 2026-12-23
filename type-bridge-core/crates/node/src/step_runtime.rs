//! N-API seam for statements written as steps.
//!
//! Each class wraps one immutable core value of
//! [`type_bridge_contract::query_steps`]: a thing keeps its identity across
//! refinements because the wrapper holds the core's `Arc`, not a copy.
//! JavaScript passes identities as the canonical JSON the plan builder
//! takes and vocabulary as its spellings. [`NodeStepProgram`] builds a step
//! under a plan authority or a generated package's runtime projection,
//! explains it without a connection and stages it on a native staged
//! transaction; the outcome is the positional JSON of
//! [`type_bridge_orm::step_rows`]. Internal: the TypeScript step surface is
//! built on it.

use napi::bindgen_prelude::{ClassInstance, Env, Unknown};
use napi_derive::napi;
use std::sync::Arc;
use type_bridge_contract::codec::from_canonical_json;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{AttributeId, FunctionId, RoleId, TypeId};
use type_bridge_contract::migration_assertion::ValueComparator;
use type_bridge_contract::query_plan::{ArithOp, Builtin, OrderDirection, Reducer};
use type_bridge_contract::query_steps::{
    Column, Condition, ResultColumn, Step, StepResult, Thing, Value,
};
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::sdk_diagnostic::SdkProviderOperation;
use type_bridge_orm::_registry::DescriptorRegistry;
use type_bridge_orm::step_program::{StagedStep, StepError, StepOutcome, StepProgram};
use type_bridge_orm::step_rows::{RowModels, step_rows};
use type_bridge_orm::{InstalledRuntimeProjection, ProjectedQueryOrigin};

use crate::plan_builder_runtime::{identity_error, spelling};
use crate::plan_runtime::{NodePlanAuthority, napi_error};
use crate::runtime_projection::NodeRuntimeProjection;
use crate::staged_transaction_runtime::NodeStagedTransaction;

fn check<T>(result: Result<T, Diagnostic>) -> napi::Result<T> {
    result.map_err(|diagnostic| napi_error(&diagnostic))
}

fn type_id(json: &str) -> napi::Result<TypeId> {
    check(
        from_canonical_json(json.as_bytes())
            .map_err(|_| identity_error(ErrorCode::INVALID_MODEL_IDENTITY)),
    )
}

fn role_id(json: &str) -> napi::Result<RoleId> {
    check(
        from_canonical_json(json.as_bytes())
            .map_err(|_| identity_error(ErrorCode::INVALID_ROLE_IDENTITY)),
    )
}

fn attribute(label: &str) -> napi::Result<AttributeId> {
    check(AttributeId::new(label).map_err(|_| identity_error(ErrorCode::INVALID_FIELD_IDENTITY)))
}

/// A field identity as the plan builder takes it: `{owner, attribute}`.
pub(crate) fn owns_id(json: &str) -> napi::Result<OwnsFactId> {
    let owns = (|| {
        let value: serde_json::Value = serde_json::from_str(json).ok()?;
        let owner: TypeId = serde_json::from_value(value.get("owner")?.clone()).ok()?;
        let attribute = AttributeId::new(value.get("attribute")?.as_str()?).ok()?;
        OwnsFactId::new(owner, attribute).ok()
    })();
    owns.ok_or_else(|| napi_error(&identity_error(ErrorCode::INVALID_FIELD_IDENTITY)))
}

fn vocabulary<T: std::str::FromStr>(spelling: &str) -> napi::Result<T>
where
    Diagnostic: From<T::Err>,
{
    check(spelling.parse::<T>().map_err(Diagnostic::from))
}

fn owns_ids(owns: &[String]) -> napi::Result<Vec<OwnsFactId>> {
    owns.iter().map(|owns| owns_id(owns)).collect()
}

fn values(values: &[ClassInstance<'_, NodeStepValue>]) -> Vec<Value> {
    values.iter().map(|value| value.inner.clone()).collect()
}

fn fields(
    owns: Vec<String>,
    values: Vec<ClassInstance<'_, NodeStepValue>>,
) -> napi::Result<Vec<(OwnsFactId, Value)>> {
    if owns.len() != values.len() {
        return Err(napi_error(&Diagnostic::new(
            ErrorCode::PLAN_BUILDER_ROW_ARITY,
            "each field needs one value",
        )));
    }
    owns.iter()
        .zip(&values)
        .map(|(owns, value)| Ok((owns_id(owns)?, value.inner.clone())))
        .collect()
}

fn players(
    roles: Vec<String>,
    things: Vec<ClassInstance<'_, NodeStepThing>>,
) -> napi::Result<Vec<(RoleId, Thing)>> {
    if roles.len() != things.len() {
        return Err(napi_error(&Diagnostic::new(
            ErrorCode::PLAN_BUILDER_ROW_ARITY,
            "each role needs one player",
        )));
    }
    roles
        .iter()
        .zip(&things)
        .map(|(role, thing)| Ok((role_id(role)?, thing.inner.clone())))
        .collect()
}

/// A TypeQL variable of one type.
#[napi]
pub struct NodeStepThing {
    inner: Thing,
}

#[napi]
impl NodeStepThing {
    /// Things of exactly the type `type_json`.
    #[napi]
    pub fn exact(type_json: String) -> napi::Result<Self> {
        Ok(Self {
            inner: Thing::exact(type_id(&type_json)?),
        })
    }

    /// Things of the type or any subtype.
    #[napi]
    pub fn subtypes(type_json: String) -> napi::Result<Self> {
        Ok(Self {
            inner: Thing::subtypes(type_id(&type_json)?),
        })
    }

    /// Things whose field `key` equals `value`: one by a key, every match
    /// by any other field.
    #[napi]
    pub fn get(
        type_json: String,
        key: String,
        value: &NodeStepValue,
        exact: Option<bool>,
    ) -> napi::Result<Self> {
        let get = if exact.unwrap_or(false) {
            Thing::get_exact
        } else {
            Thing::get
        };
        let type_id = type_id(&type_json)?;
        Ok(Self {
            inner: get(type_id, attribute(&key)?, value.inner.clone()),
        })
    }

    /// The same thing, also satisfying `condition`.
    #[napi]
    pub fn and(&self, condition: &NodeStepCondition) -> Self {
        Self {
            inner: self.inner.and(condition.inner.clone()),
        }
    }

    /// Whether both name the same variable.
    #[napi]
    pub fn same(&self, other: &NodeStepThing) -> bool {
        self.inner.same(&other.inner)
    }

    /// The value of the thing's attribute `label`.
    #[napi]
    pub fn field(&self, label: String) -> napi::Result<NodeStepValue> {
        Ok(NodeStepValue {
            inner: self.inner.field(attribute(&label)?),
        })
    }

    /// The thing's IID.
    #[napi]
    pub fn iid(&self) -> NodeStepValue {
        NodeStepValue {
            inner: self.inner.iid(),
        }
    }

    /// This relation links `player` in the role `role_json`.
    #[napi]
    pub fn links(
        &self,
        role_json: String,
        player: &NodeStepThing,
    ) -> napi::Result<NodeStepCondition> {
        Ok(NodeStepCondition {
            inner: self.inner.links(role_id(&role_json)?, &player.inner),
        })
    }

    /// The thing owns a value of attribute `label`.
    #[napi]
    pub fn has(&self, label: String) -> napi::Result<NodeStepCondition> {
        Ok(NodeStepCondition {
            inner: self.inner.has(attribute(&label)?),
        })
    }

    /// The thing owns no value of attribute `label`.
    #[napi]
    pub fn lacks(&self, label: String) -> napi::Result<NodeStepCondition> {
        Ok(NodeStepCondition {
            inner: self.inner.lacks(attribute(&label)?),
        })
    }

    /// The thing is of `type_json` (or a subtype when `subtypes`).
    #[napi]
    pub fn is(&self, type_json: String, subtypes: bool) -> napi::Result<NodeStepCondition> {
        Ok(NodeStepCondition {
            inner: self.inner.is(type_id(&type_json)?, subtypes),
        })
    }

    /// The thing as a plan: rows of its model.
    #[napi]
    pub fn step(&self) -> NodeStep {
        NodeStep {
            inner: self.inner.step(),
        }
    }

    /// Write the fields (`owns_json` identities with their values).
    #[napi]
    pub fn set(
        &self,
        owns: Vec<String>,
        values: Vec<ClassInstance<'_, NodeStepValue>>,
    ) -> napi::Result<NodeStep> {
        Ok(NodeStep {
            inner: self.inner.set(fields(owns, values)?),
        })
    }

    /// Delete every matched thing.
    #[napi]
    pub fn delete(&self) -> NodeStep {
        NodeStep {
            inner: self.inner.delete(),
        }
    }

    /// Remove the fields (`owns_json` identities) from every matched thing;
    /// the typed surface's `set` of an absent value.
    #[napi]
    pub fn unset(&self, owns: Vec<String>) -> napi::Result<NodeStep> {
        Ok(NodeStep {
            inner: self.inner.unset(owns_ids(&owns)?),
        })
    }
}

/// An expression over things.
#[napi]
pub struct NodeStepValue {
    inner: Value,
}

#[napi]
impl NodeStepValue {
    /// A constant of the value type `value_type`, converted like a bound value.
    #[napi]
    pub fn literal(env: Env, value_type: String, value: Unknown) -> napi::Result<Self> {
        let value_type = type_bridge_orm::plan_scalar::plan_value_type(&value_type)
            .map_err(|e| napi_error(&e))?;
        Ok(Self {
            inner: Value::literal(crate::plan_runtime::node_scalar(&env, value_type, value)?),
        })
    }

    /// `lhs op rhs`, `op` one of `add`, `sub`, `mul`, `div`, `mod`, `pow`.
    #[napi]
    pub fn arith(op: String, lhs: &NodeStepValue, rhs: &NodeStepValue) -> napi::Result<Self> {
        let op = spelling::<ArithOp>(&op).ok_or_else(|| {
            napi_error(&Diagnostic::new(
                ErrorCode::PLAN_BUILDER_EXPR_INVALID,
                "unknown arithmetic operator",
            ))
        })?;
        Ok(Self {
            inner: Value::arith(op, lhs.inner.clone(), rhs.inner.clone()),
        })
    }

    /// A builtin over `args`.
    #[napi]
    pub fn call(func: String, args: Vec<ClassInstance<'_, NodeStepValue>>) -> napi::Result<Self> {
        let func = spelling::<Builtin>(&func).ok_or_else(|| {
            napi_error(&Diagnostic::new(
                ErrorCode::PLAN_BUILDER_EXPR_INVALID,
                "unknown builtin function",
            ))
        })?;
        Ok(Self {
            inner: Value::call(func, values(&args)),
        })
    }

    /// `thing` itself, as a schema function's argument.
    #[napi]
    pub fn thing(thing: &NodeStepThing) -> Self {
        Self {
            inner: Value::thing(&thing.inner),
        }
    }

    /// The scalar a schema function returns for `args`.
    #[napi]
    pub fn function(
        name: String,
        args: Vec<ClassInstance<'_, NodeStepValue>>,
    ) -> napi::Result<Self> {
        Ok(Self {
            inner: Value::function(check(FunctionId::new(name))?, values(&args)),
        })
    }

    /// `self comparator other`.
    #[napi]
    pub fn compare(
        &self,
        comparator: String,
        other: &NodeStepValue,
    ) -> napi::Result<NodeStepCondition> {
        Ok(NodeStepCondition {
            inner: self
                .inner
                .compare(vocabulary::<ValueComparator>(&comparator)?, &other.inner),
        })
    }
}

/// A pattern a plan's rows satisfy.
#[napi]
pub struct NodeStepCondition {
    inner: Condition,
}

#[napi]
impl NodeStepCondition {
    /// Every condition holds.
    #[napi]
    pub fn all(conditions: Vec<ClassInstance<'_, NodeStepCondition>>) -> Self {
        Self {
            inner: Condition::all(conditions.iter().map(|c| c.inner.clone()).collect()),
        }
    }

    /// At least one condition holds.
    #[napi]
    pub fn any(conditions: Vec<ClassInstance<'_, NodeStepCondition>>) -> Self {
        Self {
            inner: Condition::any(conditions.iter().map(|c| c.inner.clone()).collect()),
        }
    }

    /// The condition does not hold.
    #[napi]
    pub fn not(&self) -> Self {
        Self {
            inner: self.inner.not(),
        }
    }

    /// `target` is reachable from `source` in `min..=max` hops of `relation`.
    #[napi]
    #[allow(clippy::too_many_arguments)]
    pub fn reachable(
        source: &NodeStepThing,
        target: &NodeStepThing,
        relation_json: String,
        from_json: String,
        to_json: String,
        min: u32,
        max: u32,
    ) -> napi::Result<Self> {
        let hops = |hops: u32| {
            u8::try_from(hops).map_err(|_| {
                napi_error(&Diagnostic::new(
                    ErrorCode::PLAN_BUILDER_EXPR_INVALID,
                    "hop count out of range",
                ))
            })
        };
        Ok(Self {
            inner: Condition::reachable(
                &source.inner,
                &target.inner,
                type_id(&relation_json)?,
                role_id(&from_json)?,
                role_id(&to_json)?,
                hops(min)?..=hops(max)?,
            ),
        })
    }
}

/// One stage of a statement, or the result it ends with.
#[napi]
pub struct NodeStep {
    inner: Step,
}

#[napi]
impl NodeStep {
    /// Order the rows by `keys`, each with its `directions` spelling.
    #[napi]
    pub fn sort(
        &self,
        keys: Vec<ClassInstance<'_, NodeStepValue>>,
        directions: Vec<String>,
    ) -> napi::Result<Self> {
        if keys.len() != directions.len() {
            return Err(napi_error(&Diagnostic::new(
                ErrorCode::PLAN_BUILDER_ROW_ARITY,
                "each sort key needs one direction",
            )));
        }
        let terms = keys
            .iter()
            .zip(&directions)
            .map(|(key, direction)| {
                Ok((key.inner.clone(), vocabulary::<OrderDirection>(direction)?))
            })
            .collect::<napi::Result<Vec<_>>>()?;
        Ok(Self {
            inner: self.inner.sort(terms),
        })
    }

    /// Keep one row per combination of handles in scope.
    #[napi]
    pub fn distinct(&self) -> Self {
        Self {
            inner: self.inner.distinct(),
        }
    }

    /// Skip `rows` rows.
    #[napi]
    pub fn offset(&self, rows: u32) -> Self {
        Self {
            inner: self.inner.offset(u64::from(rows)),
        }
    }

    /// Keep at most `rows` rows.
    #[napi]
    pub fn limit(&self, rows: u32) -> Self {
        Self {
            inner: self.inner.limit(u64::from(rows)),
        }
    }

    /// Write the fields on `thing` once per row.
    #[napi]
    pub fn set(
        &self,
        thing: &NodeStepThing,
        owns: Vec<String>,
        values: Vec<ClassInstance<'_, NodeStepValue>>,
    ) -> napi::Result<Self> {
        Ok(Self {
            inner: self.inner.set(&thing.inner, fields(owns, values)?),
        })
    }

    /// Remove the fields from `thing` once per row: the typed surface's
    /// `set` of null, which changes single-valued fields only.
    #[napi]
    pub fn unset(
        &self,
        projection: &NodeRuntimeProjection,
        thing: &NodeStepThing,
        owns: Vec<String>,
    ) -> napi::Result<Self> {
        let owns = owns_ids(&owns)?;
        if projection.has_many_values(thing.inner.type_id(), &owns) {
            return Err(crate::plan_runtime::table_error(
                ErrorCode::QUERY_PLAN_UPDATE_CARDINALITY,
            ));
        }
        Ok(Self {
            inner: self.inner.unset(&thing.inner, owns),
        })
    }

    /// Delete `thing` once per row.
    #[napi]
    pub fn delete(&self, thing: &NodeStepThing) -> Self {
        Self {
            inner: self.inner.delete(&thing.inner),
        }
    }

    /// Link (or unlink) `player` in `relation`'s role `role_json` once per row.
    #[napi]
    pub fn link(
        &self,
        relation: &NodeStepThing,
        role_json: String,
        player: &NodeStepThing,
        unlink: bool,
    ) -> napi::Result<Self> {
        Ok(Self {
            inner: self
                .inner
                .link(&relation.inner, role_id(&role_json)?, &player.inner, unlink),
        })
    }

    /// At most one row.
    #[napi]
    pub fn first(&self) -> Self {
        Self {
            inner: self.inner.first(),
        }
    }

    /// Exactly one row.
    #[napi]
    pub fn one(&self) -> Self {
        Self {
            inner: self.inner.one(),
        }
    }

    /// The number of rows: matched by a read, or written by a write.
    #[napi]
    pub fn count(&self) -> Self {
        Self {
            inner: self.inner.count(),
        }
    }

    /// Whether a read matches any row.
    #[napi]
    pub fn exists(&self) -> Self {
        Self {
            inner: self.inner.exists(),
        }
    }

    /// Reduce the rows: one row without `groups`, one per group with them.
    /// `inputs[i]` is the value `reducers[i]` reads; `count` reads none.
    #[napi]
    pub fn reduce(
        &self,
        groups: Vec<ClassInstance<'_, NodeStepValue>>,
        reducers: Vec<String>,
        inputs: Vec<Option<ClassInstance<'_, NodeStepValue>>>,
    ) -> napi::Result<Self> {
        if reducers.len() != inputs.len() {
            return Err(napi_error(&Diagnostic::new(
                ErrorCode::PLAN_BUILDER_ROW_ARITY,
                "each reducer needs one input slot",
            )));
        }
        let reducers = reducers
            .iter()
            .zip(&inputs)
            .map(|(reducer, input)| {
                Ok((
                    vocabulary::<Reducer>(reducer)?,
                    input.as_ref().map(|value| value.inner.clone()),
                ))
            })
            .collect::<napi::Result<Vec<_>>>()?;
        Ok(Self {
            inner: self.inner.reduce(values(&groups), reducers),
        })
    }
}

/// A step and the thing it creates.
#[napi(object, object_from_js = false)]
pub struct NodeStepCreated {
    pub step: NodeStep,
    pub thing: NodeStepThing,
}

fn created((step, thing): (Step, Thing)) -> NodeStepCreated {
    NodeStepCreated {
        step: NodeStep { inner: step },
        thing: NodeStepThing { inner: thing },
    }
}

/// Insert a thing of `type_json` once per row.
#[napi(js_name = "stepInsert")]
pub fn step_insert(
    type_json: String,
    owns: Vec<String>,
    values: Vec<ClassInstance<'_, NodeStepValue>>,
    roles: Vec<String>,
    things: Vec<ClassInstance<'_, NodeStepThing>>,
) -> napi::Result<NodeStepCreated> {
    Ok(created(type_bridge_contract::query_steps::insert(
        type_id(&type_json)?,
        fields(owns, values)?,
        players(roles, things)?,
    )))
}

/// Insert one thing of `type_json` per row; `owns[i]` names the fields of
/// row `i`, `values[i]` their literals, `roles[i]` its roles and
/// `things[i]` their players, as `stepInsert` takes them. A statement of
/// its own.
#[napi(js_name = "stepInsertMany")]
pub fn step_insert_many(
    type_json: String,
    owns: Vec<Vec<String>>,
    values: Vec<Vec<ClassInstance<'_, NodeStepValue>>>,
    roles: Vec<Vec<String>>,
    things: Vec<Vec<ClassInstance<'_, NodeStepThing>>>,
) -> napi::Result<NodeStep> {
    Ok(NodeStep {
        inner: type_bridge_contract::query_steps::insert_many(
            type_id(&type_json)?,
            rows(owns, values, roles, things)?,
        ),
    })
}

/// `stepInsertMany` as TypeQL `put`.
#[napi(js_name = "stepPutMany")]
pub fn step_put_many(
    type_json: String,
    owns: Vec<Vec<String>>,
    values: Vec<Vec<ClassInstance<'_, NodeStepValue>>>,
    roles: Vec<Vec<String>>,
    things: Vec<Vec<ClassInstance<'_, NodeStepThing>>>,
    exact: Option<bool>,
) -> napi::Result<NodeStep> {
    use type_bridge_contract::query_steps as steps;
    let put = if exact.unwrap_or(false) {
        steps::put_exact_many
    } else {
        steps::put_many
    };
    Ok(NodeStep {
        inner: put(type_id(&type_json)?, rows(owns, values, roles, things)?),
    })
}

fn rows(
    owns: Vec<Vec<String>>,
    values: Vec<Vec<ClassInstance<'_, NodeStepValue>>>,
    roles: Vec<Vec<String>>,
    things: Vec<Vec<ClassInstance<'_, NodeStepThing>>>,
) -> napi::Result<Vec<type_bridge_contract::query_steps::Row>> {
    if owns.len() != values.len() || owns.len() != roles.len() || owns.len() != things.len() {
        return Err(napi_error(&Diagnostic::new(
            ErrorCode::PLAN_BUILDER_ROW_ARITY,
            "each row needs its fields, values, roles and players",
        )));
    }
    owns.into_iter()
        .zip(values)
        .zip(roles.into_iter().zip(things))
        .map(|((owns, values), (roles, things))| {
            Ok(type_bridge_contract::query_steps::Row {
                fields: fields(owns, values)?,
                players: players(roles, things)?,
            })
        })
        .collect()
}

/// Insert a thing of `type_json` unless an equal one exists (TypeQL `put`).
#[napi(js_name = "stepPut")]
pub fn step_put(
    type_json: String,
    owns: Vec<String>,
    values: Vec<ClassInstance<'_, NodeStepValue>>,
    roles: Vec<String>,
    things: Vec<ClassInstance<'_, NodeStepThing>>,
    exact: Option<bool>,
) -> napi::Result<NodeStepCreated> {
    use type_bridge_contract::query_steps as steps;
    let put = if exact.unwrap_or(false) {
        steps::put_exact
    } else {
        steps::put
    };
    Ok(created(put(
        type_id(&type_json)?,
        fields(owns, values)?,
        players(roles, things)?,
    )))
}

/// Select columns: `kinds[i]` is `model`, `optional` or `collect` (with
/// `things[i]`) or `value` (with `values[i]`). A collected column lists,
/// per row, the models of its thing that match there.
#[napi(js_name = "stepSelect")]
pub fn step_select(
    kinds: Vec<String>,
    things: Vec<Option<ClassInstance<'_, NodeStepThing>>>,
    values: Vec<Option<ClassInstance<'_, NodeStepValue>>>,
) -> napi::Result<NodeStep> {
    let unknown = || {
        napi_error(&Diagnostic::new(
            ErrorCode::PLAN_BUILDER_HANDLE_UNKNOWN,
            "a selected column is malformed",
        ))
    };
    if kinds.len() != things.len() || kinds.len() != values.len() {
        return Err(unknown());
    }
    let columns = kinds
        .iter()
        .zip(things.iter().zip(&values))
        .map(
            |(kind, (thing, value))| match (kind.as_str(), thing, value) {
                ("model", Some(thing), _) => Ok(Column::Model(thing.inner.clone())),
                ("optional", Some(thing), _) => Ok(Column::Optional(thing.inner.clone())),
                ("collect", Some(thing), _) => Ok(Column::Collect(thing.inner.clone())),
                ("value", _, Some(value)) => Ok(Column::Value(value.inner.clone())),
                _ => Err(unknown()),
            },
        )
        .collect::<napi::Result<Vec<_>>>()?;
    Ok(NodeStep {
        inner: type_bridge_contract::query_steps::select(columns),
    })
}

/// Select `left` and `right` although nothing connects them.
#[napi(js_name = "stepCross")]
pub fn step_cross(left: &NodeStepThing, right: &NodeStepThing) -> NodeStep {
    NodeStep {
        inner: type_bridge_contract::query_steps::cross(&left.inner, &right.inner),
    }
}

/// Join `steps` into one statement; the last step is the result.
#[napi(js_name = "stepPlan")]
pub fn step_plan(steps: Vec<ClassInstance<'_, NodeStep>>) -> NodeStep {
    let steps: Vec<Step> = steps.iter().map(|step| step.inner.clone()).collect();
    NodeStep {
        inner: type_bridge_contract::query_steps::plan(&steps),
    }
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
        StepResult::Values { groups, reducers } => serde_json::json!({
            "kind": "values",
            "groups": groups,
            "reducers": reducers.iter().map(|reducer| reducer.spelling()).collect::<Vec<_>>(),
        }),
    }
}

/// The projection a program's models materialize through.
type Models = Option<(Arc<InstalledRuntimeProjection>, Arc<DescriptorRegistry>)>;

/// A statement built under a plan authority or a runtime projection: its
/// plans, ready to explain and stage.
#[derive(Clone)]
#[napi]
pub struct NodeStepProgram {
    inner: Arc<StepProgram>,
    models: Models,
}

impl NodeStepProgram {
    fn rows_json(
        &self,
        outcome: &StepOutcome,
        origin: ProjectedQueryOrigin,
    ) -> napi::Result<String> {
        let models = self.models.as_ref().map(|(installed, registry)| RowModels {
            installed,
            registry,
            origin,
        });
        step_rows(&self.inner, outcome, models)
            .map(|rows| rows.to_string())
            .map_err(crate::match_runtime::napi_sdk_diagnostic)
    }
}

#[cfg(test)]
impl NodeStepProgram {
    /// A built program that answers no models, as `withAuthority` gives.
    pub(crate) fn without_models(program: StepProgram) -> Self {
        Self {
            inner: Arc::new(program),
            models: None,
        }
    }
}

#[napi]
impl NodeStepProgram {
    /// Build `step`, which answers no models, under `authority`.
    #[napi(js_name = "withAuthority")]
    pub fn with_authority(authority: &NodePlanAuthority, step: &NodeStep) -> napi::Result<Self> {
        let recorded = check(step.inner.record())?;
        Ok(Self {
            inner: Arc::new(check(StepProgram::without_models(
                &authority.authority(),
                recorded,
            ))?),
            models: None,
        })
    }

    /// Build `step` under a generated package's `projection`, whose model
    /// registry fetches the models it answers, within the query limits a
    /// connection was given.
    #[napi(js_name = "withProjection")]
    pub fn with_projection(
        projection: &NodeRuntimeProjection,
        step: &NodeStep,
        limits: Option<&crate::match_runtime::NodeQueryLimits>,
    ) -> napi::Result<Self> {
        let limits = limits.map(|limits| limits.inner()).unwrap_or_default();
        let recorded = check(step.inner.record_with_limits(limits))?;
        let (installed, registry) = projection.models()?;
        Ok(Self {
            inner: Arc::new(check(StepProgram::new(Arc::clone(&registry), recorded))?),
            models: Some((installed, registry)),
        })
    }

    /// What the statement answers, as JSON.
    #[napi(js_name = "resultJson")]
    pub fn result_json(&self) -> String {
        result_json(self.inner.result()).to_string()
    }

    /// The canonical bytes of each plan, in execution order.
    #[napi(js_name = "planBytes")]
    pub fn plan_bytes(&self) -> napi::Result<Vec<napi::bindgen_prelude::Buffer>> {
        self.inner
            .plans()
            .iter()
            .map(|plan| check(plan.canonical_bytes()).map(Into::into))
            .collect()
    }

    /// The program every target runs, without a connection, as JSON.
    #[napi(js_name = "explainJson")]
    pub fn explain_json(&self) -> napi::Result<String> {
        let bytes = check(
            self.inner
                .explain()
                .and_then(|program| program.canonical_bytes()),
        )?;
        String::from_utf8(bytes).map_err(|error| {
            crate::plan_runtime::coded_error(ErrorCode::INTERNAL_FAILURE, error.to_string())
        })
    }

    /// The program's provider statements as text, the same in every SDK.
    #[napi(js_name = "explainText")]
    pub fn explain_text(&self) -> napi::Result<String> {
        Ok(check(self.inner.explain())?.text())
    }

    /// Execute on the migration engine's borrowed transaction.
    #[napi(js_name = "executeBorrowed", ts_return_type = "Promise<string>")]
    pub fn execute_borrowed(
        &self,
        env: Env,
        transaction: &crate::NodeRustTransactionContext,
        read_only: bool,
    ) -> napi::Result<napi::bindgen_prelude::Object<'static>> {
        let operation = match (self.inner.writes(), read_only) {
            (true, true) => {
                return Err(crate::plan_runtime::table_error(
                    ErrorCode::QUERY_PLAN_READ_ONLY,
                ));
            }
            (true, false) => SdkProviderOperation::Write,
            (false, _) => SdkProviderOperation::Read,
        };
        let (context, runtime) = transaction.handles();
        let program = self.clone();
        crate::proxy_connection_runtime::settle(&env, &runtime, async move {
            let origin = ProjectedQueryOrigin::for_transaction(&context)
                .map_err(crate::match_runtime::napi_sdk_diagnostic)?;
            let lower = |error| {
                crate::match_runtime::napi_sdk_diagnostic(type_bridge_orm::lower_execution_error(
                    error, operation,
                ))
            };
            let (limits, signal, deadline) = context.step_execution_budget().map_err(lower)?;
            let outcome = program
                .inner
                .execute(&context, limits, &signal, deadline)
                .await
                .map_err(lower)?;
            program.rows_json(&outcome, origin)
        })
    }

    /// Queue the statement in `transaction`; its outcome resolves at commit.
    #[napi]
    pub fn stage(&self, transaction: &NodeStagedTransaction) -> napi::Result<NodeStagedStep> {
        let staged = self
            .inner
            .stage(&mut *transaction.lock()?, transaction.limits())
            .map_err(|error| crate::staged_transaction_runtime::pending_error(&error))?;
        Ok(NodeStagedStep {
            inner: staged,
            program: self.clone(),
            origin: transaction.origin(),
        })
    }
}

/// A queued statement.
#[napi]
pub struct NodeStagedStep {
    inner: StagedStep,
    program: NodeStepProgram,
    origin: ProjectedQueryOrigin,
}

#[napi]
impl NodeStagedStep {
    /// The committed outcome as positional JSON (`{"kind": "count", "value":
    /// 1}`, `{"kind": "rows", "rows": [..]}`).
    #[napi(js_name = "outcomeJson")]
    pub fn outcome_json(&self) -> napi::Result<String> {
        match self.inner.outcome() {
            Ok(outcome) => self.program.rows_json(&outcome, self.origin.clone()),
            Err(StepError::Pending(error)) => {
                Err(crate::staged_transaction_runtime::pending_error(&error))
            }
            Err(StepError::Commit(error)) => Err(crate::match_runtime::napi_sdk_diagnostic(
                error.diagnostic(),
            )),
            Err(StepError::Answer(diagnostic)) => Err(napi_error(&diagnostic)),
        }
    }
}
