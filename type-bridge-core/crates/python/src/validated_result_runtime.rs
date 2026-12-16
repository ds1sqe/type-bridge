//! Fine-grained PyO3 views over one exact-invocation validated match result.
//!
//! No class in this module is Python-constructible. Every child view retains
//! the same proof owner and rechecks request-token and shape lineage before it
//! exposes one row, slot, thing, attribute, role, or role player.

use std::sync::Arc;

use pyo3::exceptions::{PyIndexError, PyRuntimeError};
use pyo3::prelude::*;
use pythonize::pythonize;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticMessage, SdkDiagnosticPathSegment, SdkExecutionDiagnostic,
    SdkQueryDiagnosticPathKind,
};
use type_bridge_orm::_registry::DescriptorRegistry;
#[cfg(test)]
use type_bridge_orm::QueryExecutionResourceLimits;
use type_bridge_orm::{
    AnswerCancellation, AttributeValue, DescriptorId, FetchShape, HydratedAttribute, HydratedRole,
    HydratedRolePlayer, HydratedThing, MatchOperation, MatchResult, MatchRow,
    ProjectedQuerySlotValue, ProjectedQueryValue, ProjectedThing, QueryExecutionDeadline,
    ReducedValue, ReductionRow, SlotValue, ThingKind, ValidatedMatchRequest, ValidatedMatchResult,
    Window,
};

use crate::match_runtime::{py_match_error, py_sdk_diagnostic};

#[allow(clippy::large_enum_variant)] // Keep immediate proofs in their existing allocation.
pub(crate) enum MatchInvocation {
    Owned {
        request: ValidatedMatchRequest,
        result: ValidatedMatchResult,
    },
    Shared {
        request: Arc<ValidatedMatchRequest>,
        result: Arc<ValidatedMatchResult>,
    },
}
impl MatchInvocation {
    pub(crate) fn request(&self) -> &ValidatedMatchRequest {
        match self {
            Self::Owned { request, .. } => request,
            Self::Shared { request, .. } => request,
        }
    }
    pub(crate) fn result(&self) -> &ValidatedMatchResult {
        match self {
            Self::Owned { result, .. } => result,
            Self::Shared { result, .. } => result,
        }
    }
}

struct ValidatedResultProof {
    invocation: MatchInvocation,
    registry: Arc<DescriptorRegistry>,
    projected: Option<Arc<ProjectedQueryValue>>,
    deadline: QueryExecutionDeadline,
    cancellation: AnswerCancellation,
}

impl ValidatedResultProof {
    fn result(&self) -> PyResult<&MatchResult> {
        self.deadline
            .check(&self.cancellation)
            .map_err(py_sdk_diagnostic)?;
        self.invocation
            .result()
            .for_request(self.invocation.request())
            .map_err(py_match_error)
    }

    fn rows(&self) -> PyResult<&[MatchRow]> {
        match (
            &self.invocation.request().request().operation,
            self.result()?,
        ) {
            (MatchOperation::FetchRows { .. }, MatchResult::Rows { rows }) => Ok(rows),
            _ => Err(access_error(
                "validated selected-row handle contains a non-row result",
            )),
        }
    }

    fn page(&self) -> PyResult<(&[MatchRow], Window, Option<u64>)> {
        match (
            &self.invocation.request().request().operation,
            self.result()?,
        ) {
            (
                MatchOperation::PageBy {
                    root: expected_root,
                    window: expected_window,
                    include_total,
                    ..
                },
                MatchResult::Page {
                    root,
                    entries,
                    window,
                    total,
                },
            ) => {
                if root != expected_root || window != expected_window {
                    return Err(access_error(
                        "validated page result no longer matches its operation root and window",
                    ));
                }
                if *include_total != total.is_some() {
                    return Err(access_error(
                        "validated page total presence no longer matches its operation",
                    ));
                }
                Ok((entries, *window, *total))
            }
            _ => Err(access_error(
                "validated page handle contains a non-page result",
            )),
        }
    }

    fn count(&self) -> PyResult<u64> {
        match (
            &self.invocation.request().request().operation,
            self.result()?,
        ) {
            (
                MatchOperation::CountBy {
                    root: expected_root,
                },
                MatchResult::Count { root, value },
            ) if root == expected_root => Ok(*value),
            _ => Err(access_error(
                "validated count handle contains a non-count or foreign-root result",
            )),
        }
    }

    fn exists(&self) -> PyResult<bool> {
        match (
            &self.invocation.request().request().operation,
            self.result()?,
        ) {
            (
                MatchOperation::ExistsBy {
                    root: expected_root,
                },
                MatchResult::Exists { root, value },
            ) if root == expected_root => Ok(*value),
            _ => Err(access_error(
                "validated exists handle contains a non-exists or foreign-root result",
            )),
        }
    }

    fn reduction(&self) -> PyResult<&[ReductionRow]> {
        match (
            &self.invocation.request().request().operation,
            self.result()?,
        ) {
            (
                MatchOperation::ReduceBy {
                    root: expected_root,
                    group: expected_group,
                    ..
                },
                MatchResult::Reduction { root, group, rows },
            ) if root == expected_root && group == expected_group => Ok(rows),
            (
                MatchOperation::ReduceByField {
                    root: expected_root,
                    group: expected_group,
                    ..
                },
                MatchResult::FieldReduction { root, group, rows },
            ) if root == expected_root && group == expected_group => Ok(rows),
            (
                MatchOperation::ReduceByFields {
                    root: expected_root,
                    groups: expected_groups,
                    ..
                },
                MatchResult::FieldTupleReduction { root, groups, rows },
            ) if root == expected_root && groups == expected_groups => Ok(rows),
            _ => Err(access_error(
                "validated reduction handle contains a non-reduction or foreign result",
            )),
        }
    }

    fn reduction_row(&self, index: usize) -> PyResult<&ReductionRow> {
        self.reduction()?
            .get(index)
            .ok_or_else(|| index_error("reduction row", index))
    }

    fn reduced_value(&self, row: usize, value: usize) -> PyResult<&ReducedValue> {
        self.reduction_row(row)?
            .values()
            .get(value)
            .ok_or_else(|| index_error("reduction value", value))
    }

    fn shape(&self) -> PyResult<&FetchShape> {
        match &self.invocation.request().request().operation {
            MatchOperation::FetchRows { output, .. } | MatchOperation::PageBy { output, .. } => {
                Ok(output)
            }
            _ => Err(access_error(
                "validated selected output handle contains a scalar request",
            )),
        }
    }

    fn selected_rows(&self) -> PyResult<&[MatchRow]> {
        match &self.invocation.request().request().operation {
            MatchOperation::FetchRows { .. } => self.rows(),
            MatchOperation::PageBy { .. } => self.page().map(|(entries, _, _)| entries),
            _ => Err(access_error(
                "validated selected output handle contains a scalar result",
            )),
        }
    }

    fn selected_row(&self, index: usize) -> PyResult<&MatchRow> {
        self.selected_rows()?
            .get(index)
            .ok_or_else(|| index_error("row", index))
    }

    fn projected_thing(&self, path: ThingPath) -> PyResult<Option<Arc<ProjectedThing>>> {
        let Some(projected) = &self.projected else {
            return Ok(None);
        };
        let hydrated = self.thing(path)?;
        let row = match (path.source, projected.as_ref()) {
            (ThingSource::Slot(slot), ProjectedQueryValue::Rows { rows }) => rows.get(slot.row),
            (ThingSource::Slot(slot), ProjectedQueryValue::Page { entries, .. }) => {
                entries.get(slot.row)
            }
            (ThingSource::ReductionGroup { row }, ProjectedQueryValue::Reduction { rows, .. }) => {
                let projected = rows.get(row).and_then(|row| match row.group() {
                    Some(type_bridge_orm::ProjectedReductionGroup::Thing(thing))
                        if path.thing == 0 =>
                    {
                        Some(Arc::clone(thing))
                    }
                    _ => None,
                });
                return projected
                    .ok_or_else(projected_companion_mismatch)
                    .and_then(|projected| {
                        self.ensure_projected_thing_matches(hydrated, &projected)?;
                        Ok(Some(projected))
                    });
            }
            _ => None,
        }
        .ok_or_else(projected_companion_mismatch)?;
        let ThingSource::Slot(slot) = path.source else {
            return Err(projected_companion_mismatch());
        };
        let value = row
            .slots()
            .get(slot.slot)
            .ok_or_else(projected_companion_mismatch)?
            .value();
        let projected = match value {
            ProjectedQuerySlotValue::One(thing) if path.thing == 0 => Some(Arc::clone(thing)),
            ProjectedQuerySlotValue::Many(things) => things.get(path.thing).cloned(),
            ProjectedQuerySlotValue::One(_) => None,
        }
        .ok_or_else(projected_companion_mismatch)?;
        self.ensure_projected_thing_matches(hydrated, &projected)?;
        Ok(Some(projected))
    }

    fn ensure_projected_thing_matches(
        &self,
        hydrated: &HydratedThing,
        projected: &ProjectedThing,
    ) -> PyResult<()> {
        let hydrated_label = self.descriptor_type_name(hydrated.concrete_descriptor())?;
        let kind_matches = matches!(
            (hydrated.kind(), projected.type_id().kind()),
            (
                ThingKind::Entity,
                type_bridge_contract::id::TypeKind::Entity
            ) | (
                ThingKind::Relation,
                type_bridge_contract::id::TypeKind::Relation
            )
        );
        if !kind_matches
            || hydrated_label != projected.type_id().label().as_str()
            || hydrated.concept_id().as_str() != projected.iid()
        {
            return Err(projected_companion_mismatch());
        }
        Ok(())
    }

    fn slot(&self, path: SlotPath) -> PyResult<&SlotValue> {
        let slot = self
            .selected_row(path.row)?
            .slots()
            .get(path.slot)
            .ok_or_else(|| index_error("slot", path.slot))?;
        let expected_collection = match self.shape()? {
            FetchShape::Positional { slots } => slots
                .get(path.slot)
                .ok_or_else(|| index_error("shape slot", path.slot))?
                .is_collection(),
            FetchShape::Named { slots } => slots
                .get(path.slot)
                .ok_or_else(|| index_error("shape slot", path.slot))?
                .slot
                .is_collection(),
        };
        if expected_collection != matches!(slot, SlotValue::Many(_)) {
            return Err(access_error(
                "validated result slot cardinality no longer matches its request",
            ));
        }
        Ok(slot)
    }

    fn slot_name(&self, index: usize) -> PyResult<Option<String>> {
        match self.shape()? {
            FetchShape::Positional { slots } => {
                slots
                    .get(index)
                    .ok_or_else(|| index_error("shape slot", index))?;
                Ok(None)
            }
            FetchShape::Named { slots } => Ok(Some(
                slots
                    .get(index)
                    .ok_or_else(|| index_error("shape slot", index))?
                    .name
                    .clone(),
            )),
        }
    }

    fn thing(&self, path: ThingPath) -> PyResult<&HydratedThing> {
        match path.source {
            ThingSource::Slot(slot) => match self.slot(slot)? {
                SlotValue::One(thing) if path.thing == 0 => Ok(thing),
                SlotValue::One(_) => Err(index_error("singular slot thing", path.thing)),
                SlotValue::Many(things) => things
                    .get(path.thing)
                    .ok_or_else(|| index_error("collection thing", path.thing)),
            },
            ThingSource::ReductionGroup { row } => {
                if path.thing != 0 {
                    return Err(index_error("reduction group thing", path.thing));
                }
                self.reduction_row(row)?.group().ok_or_else(|| {
                    access_error("ungrouped reduction row carries no group evidence")
                })
            }
        }
    }

    fn role(&self, path: RolePath) -> PyResult<&HydratedRole> {
        self.thing(path.thing)?
            .roles()
            .get(path.role)
            .ok_or_else(|| index_error("role", path.role))
    }

    fn role_player(&self, path: RolePlayerPath) -> PyResult<&HydratedRolePlayer> {
        self.role(path.role)?
            .players()
            .get(path.player)
            .ok_or_else(|| index_error("role player", path.player))
    }

    fn attribute(&self, path: AttributePath) -> PyResult<&HydratedAttribute> {
        let attributes = match path.owner {
            AttributeOwnerPath::Thing(thing) => self.thing(thing)?.attributes(),
            AttributeOwnerPath::RolePlayer(player) => self.role_player(player)?.attributes(),
        };
        attributes
            .get(path.attribute)
            .ok_or_else(|| index_error("attribute", path.attribute))
    }

    fn descriptor_type_name(&self, descriptor: &DescriptorId) -> PyResult<String> {
        self.registry
            .descriptor_type_name(descriptor)
            .ok_or_else(|| access_error("validated result descriptor is no longer registered"))
    }
}

#[derive(Clone, Copy)]
struct SlotPath {
    row: usize,
    slot: usize,
}

#[derive(Clone, Copy)]
enum ThingSource {
    Slot(SlotPath),
    ReductionGroup { row: usize },
}

#[derive(Clone, Copy)]
struct ThingPath {
    source: ThingSource,
    thing: usize,
}

#[derive(Clone, Copy)]
struct RolePath {
    thing: ThingPath,
    role: usize,
}

#[derive(Clone, Copy)]
struct RolePlayerPath {
    role: RolePath,
    player: usize,
}

#[derive(Clone, Copy)]
enum AttributeOwnerPath {
    Thing(ThingPath),
    RolePlayer(RolePlayerPath),
}

#[derive(Clone, Copy)]
struct AttributePath {
    owner: AttributeOwnerPath,
    attribute: usize,
}

#[pyclass(name = "ValidatedMatchResultHandle", frozen, from_py_object)]
#[derive(Clone)]
pub(crate) struct PyValidatedMatchResultHandle {
    proof: Arc<ValidatedResultProof>,
}

impl PyValidatedMatchResultHandle {
    pub(crate) fn with_shared_budget(
        &self,
        deadline: QueryExecutionDeadline,
        cancellation: AnswerCancellation,
    ) -> Self {
        let MatchInvocation::Shared { request, result } = &self.proof.invocation else {
            unreachable!("only staged query handles renew their invocation budget")
        };
        Self {
            proof: Arc::new(ValidatedResultProof {
                invocation: MatchInvocation::Shared {
                    request: Arc::clone(request),
                    result: Arc::clone(result),
                },
                registry: Arc::clone(&self.proof.registry),
                projected: self.proof.projected.as_ref().map(Arc::clone),
                deadline,
                cancellation,
            }),
        }
    }

    #[cfg(test)]
    pub(crate) fn new(
        request: ValidatedMatchRequest,
        result: ValidatedMatchResult,
        registry: Arc<DescriptorRegistry>,
    ) -> Self {
        Self::new_with_budget(
            request,
            result,
            registry,
            QueryExecutionDeadline::for_limits(QueryExecutionResourceLimits::default()),
            AnswerCancellation::default(),
        )
    }

    #[cfg(test)]
    pub(crate) fn new_with_budget(
        request: ValidatedMatchRequest,
        result: ValidatedMatchResult,
        registry: Arc<DescriptorRegistry>,
        deadline: QueryExecutionDeadline,
        cancellation: AnswerCancellation,
    ) -> Self {
        Self {
            proof: Arc::new(ValidatedResultProof {
                invocation: MatchInvocation::Owned { request, result },
                registry,
                projected: None,
                deadline,
                cancellation,
            }),
        }
    }

    #[cfg(test)]
    pub(crate) fn new_with_projected_budget(
        request: ValidatedMatchRequest,
        result: ValidatedMatchResult,
        registry: Arc<DescriptorRegistry>,
        projected: ProjectedQueryValue,
        deadline: QueryExecutionDeadline,
        cancellation: AnswerCancellation,
    ) -> Self {
        Self {
            proof: Arc::new(ValidatedResultProof {
                invocation: MatchInvocation::Owned { request, result },
                registry,
                projected: Some(Arc::new(projected)),
                deadline,
                cancellation,
            }),
        }
    }
    pub(crate) fn from_invocation(
        invocation: MatchInvocation,
        registry: Arc<DescriptorRegistry>,
        projected: Option<ProjectedQueryValue>,
        deadline: QueryExecutionDeadline,
        cancellation: AnswerCancellation,
    ) -> Self {
        Self {
            proof: Arc::new(ValidatedResultProof {
                invocation,
                registry,
                projected: projected.map(Arc::new),
                deadline,
                cancellation,
            }),
        }
    }
}

#[pymethods]
impl PyValidatedMatchResultHandle {
    fn row_count(&self) -> PyResult<usize> {
        Ok(self.proof.rows()?.len())
    }

    fn row(&self, index: usize) -> PyResult<PyValidatedMatchRowHandle> {
        self.proof.rows()?;
        self.proof.selected_row(index)?;
        Ok(PyValidatedMatchRowHandle {
            proof: Arc::clone(&self.proof),
            row: index,
        })
    }

    fn page_entry_count(&self) -> PyResult<usize> {
        Ok(self.proof.page()?.0.len())
    }

    fn page_entry(&self, index: usize) -> PyResult<PyValidatedMatchRowHandle> {
        self.proof.page()?;
        self.proof.selected_row(index)?;
        Ok(PyValidatedMatchRowHandle {
            proof: Arc::clone(&self.proof),
            row: index,
        })
    }

    fn page_offset(&self) -> PyResult<u64> {
        Ok(self.proof.page()?.1.offset)
    }

    fn page_limit(&self) -> PyResult<u64> {
        Ok(self.proof.page()?.1.limit)
    }

    fn page_total(&self) -> PyResult<Option<u64>> {
        Ok(self.proof.page()?.2)
    }

    fn count_value(&self) -> PyResult<u64> {
        self.proof.count()
    }

    fn exists_value(&self) -> PyResult<bool> {
        self.proof.exists()
    }

    fn reduction_row_count(&self) -> PyResult<usize> {
        Ok(self.proof.reduction()?.len())
    }

    fn reduction_value_count(&self, row: usize) -> PyResult<usize> {
        Ok(self.proof.reduction_row(row)?.values().len())
    }

    fn reduction_value_kind(&self, row: usize, index: usize) -> PyResult<&'static str> {
        Ok(match self.proof.reduced_value(row, index)? {
            ReducedValue::Count(_) => "count",
            ReducedValue::Long(_) => "long",
            ReducedValue::Double(_) => "double",
        })
    }

    fn reduction_value(&self, py: Python<'_>, row: usize, index: usize) -> PyResult<Py<PyAny>> {
        let value = match self.proof.reduced_value(row, index)? {
            ReducedValue::Count(value) => pythonize(py, value),
            ReducedValue::Long(value) => pythonize(py, value),
            ReducedValue::Double(value) => pythonize(py, value),
        }
        .map_err(|error| PyRuntimeError::new_err(error.to_string()))?;
        Ok(value.unbind())
    }

    fn reduction_group(&self, row: usize) -> PyResult<PyValidatedMatchThingHandle> {
        let path = ThingPath {
            source: ThingSource::ReductionGroup { row },
            thing: 0,
        };
        self.proof.thing(path)?;
        Ok(PyValidatedMatchThingHandle {
            proof: Arc::clone(&self.proof),
            path,
        })
    }

    fn reduction_group_value(&self, py: Python<'_>, row: usize) -> PyResult<Py<PyAny>> {
        let value = self
            .proof
            .reduction_row(row)?
            .field_group()
            .ok_or_else(|| access_error("reduction row carries no field group evidence"))?;
        attribute_value_to_py(py, value)
    }

    fn reduction_group_values(&self, py: Python<'_>, row: usize) -> PyResult<Vec<Py<PyAny>>> {
        self.proof
            .reduction_row(row)?
            .field_groups()
            .ok_or_else(|| access_error("reduction row carries no tuple field group evidence"))?
            .iter()
            .map(|value| attribute_value_to_py(py, value))
            .collect()
    }
}

#[pyclass(name = "ValidatedMatchRowHandle", frozen, from_py_object)]
#[derive(Clone)]
struct PyValidatedMatchRowHandle {
    proof: Arc<ValidatedResultProof>,
    row: usize,
}

#[pymethods]
impl PyValidatedMatchRowHandle {
    fn slot_count(&self) -> PyResult<usize> {
        Ok(self.proof.selected_row(self.row)?.slots().len())
    }

    fn slot(&self, index: usize) -> PyResult<PyValidatedMatchSlotHandle> {
        let path = SlotPath {
            row: self.row,
            slot: index,
        };
        self.proof.slot(path)?;
        Ok(PyValidatedMatchSlotHandle {
            proof: Arc::clone(&self.proof),
            path,
        })
    }
}

#[pyclass(name = "ValidatedMatchSlotHandle", frozen, from_py_object)]
#[derive(Clone)]
struct PyValidatedMatchSlotHandle {
    proof: Arc<ValidatedResultProof>,
    path: SlotPath,
}

#[pymethods]
impl PyValidatedMatchSlotHandle {
    fn name(&self) -> PyResult<Option<String>> {
        self.proof.slot(self.path)?;
        self.proof.slot_name(self.path.slot)
    }

    fn is_collection(&self) -> PyResult<bool> {
        Ok(matches!(self.proof.slot(self.path)?, SlotValue::Many(_)))
    }

    fn thing_count(&self) -> PyResult<usize> {
        match self.proof.slot(self.path)? {
            SlotValue::One(_) => Ok(1),
            SlotValue::Many(things) => Ok(things.len()),
        }
    }

    fn thing(&self, index: usize) -> PyResult<PyValidatedMatchThingHandle> {
        let path = ThingPath {
            source: ThingSource::Slot(self.path),
            thing: index,
        };
        self.proof.thing(path)?;
        Ok(PyValidatedMatchThingHandle {
            proof: Arc::clone(&self.proof),
            path,
        })
    }
}

#[pyclass(name = "ValidatedMatchThingHandle", frozen, from_py_object)]
#[derive(Clone)]
pub(crate) struct PyValidatedMatchThingHandle {
    proof: Arc<ValidatedResultProof>,
    path: ThingPath,
}

impl PyValidatedMatchThingHandle {
    pub(crate) fn hydrated(&self) -> PyResult<&HydratedThing> {
        self.proof.thing(self.path)
    }

    pub(crate) fn descriptor_type_name(&self, descriptor: &DescriptorId) -> PyResult<String> {
        self.proof.descriptor_type_name(descriptor)
    }

    pub(crate) fn projected(&self) -> PyResult<Option<Arc<ProjectedThing>>> {
        self.proof.projected_thing(self.path)
    }
}

#[pymethods]
impl PyValidatedMatchThingHandle {
    fn iid(&self) -> PyResult<String> {
        Ok(self
            .proof
            .thing(self.path)?
            .concept_id()
            .as_str()
            .to_owned())
    }

    fn declared_type_name(&self) -> PyResult<String> {
        self.proof
            .descriptor_type_name(self.proof.thing(self.path)?.declared_descriptor())
    }

    fn concrete_type_name(&self) -> PyResult<String> {
        self.proof
            .descriptor_type_name(self.proof.thing(self.path)?.concrete_descriptor())
    }

    fn kind(&self) -> PyResult<&'static str> {
        Ok(kind_name(self.proof.thing(self.path)?.kind()))
    }

    fn attribute_count(&self) -> PyResult<usize> {
        Ok(self.proof.thing(self.path)?.attributes().len())
    }

    fn attribute(&self, index: usize) -> PyResult<PyValidatedMatchAttributeHandle> {
        let path = AttributePath {
            owner: AttributeOwnerPath::Thing(self.path),
            attribute: index,
        };
        self.proof.attribute(path)?;
        Ok(PyValidatedMatchAttributeHandle {
            proof: Arc::clone(&self.proof),
            path,
        })
    }

    fn role_count(&self) -> PyResult<usize> {
        Ok(self.proof.thing(self.path)?.roles().len())
    }

    fn role(&self, index: usize) -> PyResult<PyValidatedMatchRoleHandle> {
        let path = RolePath {
            thing: self.path,
            role: index,
        };
        self.proof.role(path)?;
        Ok(PyValidatedMatchRoleHandle {
            proof: Arc::clone(&self.proof),
            path,
        })
    }
}

#[pyclass(name = "ValidatedMatchAttributeHandle", frozen, from_py_object)]
#[derive(Clone)]
struct PyValidatedMatchAttributeHandle {
    proof: Arc<ValidatedResultProof>,
    path: AttributePath,
}

#[pymethods]
impl PyValidatedMatchAttributeHandle {
    fn field_name(&self) -> PyResult<String> {
        Ok(self.proof.attribute(self.path)?.field().name.clone())
    }

    fn value_count(&self) -> PyResult<usize> {
        Ok(self.proof.attribute(self.path)?.values().len())
    }

    fn value_type(&self, index: usize) -> PyResult<String> {
        Ok(self
            .proof
            .attribute(self.path)?
            .values()
            .get(index)
            .ok_or_else(|| index_error("attribute value", index))?
            .value_type_name()
            .into_owned())
    }

    fn value(&self, py: Python<'_>, index: usize) -> PyResult<Py<PyAny>> {
        let value = self
            .proof
            .attribute(self.path)?
            .values()
            .get(index)
            .ok_or_else(|| index_error("attribute value", index))?;
        attribute_value_to_py(py, value)
    }
}

#[pyclass(name = "ValidatedMatchRoleHandle", frozen, from_py_object)]
#[derive(Clone)]
struct PyValidatedMatchRoleHandle {
    proof: Arc<ValidatedResultProof>,
    path: RolePath,
}

#[pymethods]
impl PyValidatedMatchRoleHandle {
    fn role_name(&self) -> PyResult<String> {
        Ok(self.proof.role(self.path)?.role().name.clone())
    }

    fn player_count(&self) -> PyResult<usize> {
        Ok(self.proof.role(self.path)?.players().len())
    }

    fn player(&self, index: usize) -> PyResult<PyValidatedMatchRolePlayerHandle> {
        let path = RolePlayerPath {
            role: self.path,
            player: index,
        };
        self.proof.role_player(path)?;
        Ok(PyValidatedMatchRolePlayerHandle {
            proof: Arc::clone(&self.proof),
            path,
        })
    }
}

#[pyclass(name = "ValidatedMatchRolePlayerHandle", frozen, from_py_object)]
#[derive(Clone)]
struct PyValidatedMatchRolePlayerHandle {
    proof: Arc<ValidatedResultProof>,
    path: RolePlayerPath,
}

#[pymethods]
impl PyValidatedMatchRolePlayerHandle {
    fn iid(&self) -> PyResult<String> {
        Ok(self
            .proof
            .role_player(self.path)?
            .concept_id()
            .as_str()
            .to_owned())
    }

    fn declared_type_name(&self) -> PyResult<String> {
        self.proof
            .descriptor_type_name(self.proof.role_player(self.path)?.declared_descriptor())
    }

    fn concrete_type_name(&self) -> PyResult<String> {
        self.proof
            .descriptor_type_name(self.proof.role_player(self.path)?.concrete_descriptor())
    }

    fn kind(&self) -> PyResult<&'static str> {
        Ok(kind_name(self.proof.role_player(self.path)?.kind()))
    }

    fn attribute_count(&self) -> PyResult<usize> {
        Ok(self.proof.role_player(self.path)?.attributes().len())
    }

    fn attribute(&self, index: usize) -> PyResult<PyValidatedMatchAttributeHandle> {
        let path = AttributePath {
            owner: AttributeOwnerPath::RolePlayer(self.path),
            attribute: index,
        };
        self.proof.attribute(path)?;
        Ok(PyValidatedMatchAttributeHandle {
            proof: Arc::clone(&self.proof),
            path,
        })
    }
}

fn kind_name(kind: ThingKind) -> &'static str {
    match kind {
        ThingKind::Entity => "entity",
        ThingKind::Relation => "relation",
    }
}

fn attribute_value_to_py(py: Python<'_>, value: &AttributeValue) -> PyResult<Py<PyAny>> {
    let value = match value {
        AttributeValue::String(value)
        | AttributeValue::Date(value)
        | AttributeValue::DateTime(value)
        | AttributeValue::DateTimeTZ(value)
        | AttributeValue::Decimal(value)
        | AttributeValue::Duration(value) => pythonize(py, value),
        AttributeValue::Long(value) => pythonize(py, value),
        AttributeValue::Double(value) => pythonize(py, value),
        AttributeValue::Boolean(value) => pythonize(py, value),
        AttributeValue::Vector(value) => {
            return crate::runtime_projection::python_vector(py, value.iter().copied());
        }
    }
    .map_err(|error| PyRuntimeError::new_err(error.to_string()))?;
    Ok(value.unbind())
}

fn access_error(message: &'static str) -> PyErr {
    PyRuntimeError::new_err(message)
}

fn projected_companion_mismatch() -> PyErr {
    let diagnostic = SdkExecutionDiagnostic::new(
        ErrorCode::PROJECTED_QUERY_RESULT_MISMATCH,
        SdkDiagnosticMessage::new(
            "Typed query evidence cannot be projected as the validated result shape",
        )
        .expect("static projected-query message is canonical"),
    )
    .try_at(SdkDiagnosticPathSegment::Query(
        SdkQueryDiagnosticPathKind::Result,
    ))
    .expect("static projected-query path is bounded");
    py_sdk_diagnostic(diagnostic)
}

fn index_error(kind: &'static str, index: usize) -> PyErr {
    PyIndexError::new_err(format!("validated {kind} index {index} is out of range"))
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<PyValidatedMatchResultHandle>()?;
    module.add_class::<PyValidatedMatchRowHandle>()?;
    module.add_class::<PyValidatedMatchSlotHandle>()?;
    module.add_class::<PyValidatedMatchThingHandle>()?;
    module.add_class::<PyValidatedMatchAttributeHandle>()?;
    module.add_class::<PyValidatedMatchRoleHandle>()?;
    module.add_class::<PyValidatedMatchRolePlayerHandle>()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use type_bridge_core_lib::ast::{
        TypedFetchRows, TypedHydrateThings, TypedPageRematch, TypedRootScan,
    };
    use type_bridge_orm::_descriptor::{EntityDescriptor, OwnedAttributeDescriptor};
    use type_bridge_orm::_entity::Annotation;
    use type_bridge_orm::_registry::DescriptorRegistry;
    use type_bridge_orm::session::backend::{
        AnswerConsumer, AnswerControl, AnswerItem, BoundedAnswerLimits, BoundedAnswerReader,
        BoundedAnswerStats, BoxFuture, DriverBackend, QueryResult, TransactionOps, TxType,
    };
    use type_bridge_orm::{
        Database, OrmError, Reduction, RowCardinality, SessionHandle, ValueType, Window,
    };

    use super::*;

    struct AccessorBackend;

    impl DriverBackend for AccessorBackend {
        fn match_capabilities(&self) -> type_bridge_orm::CapabilitySet {
            type_bridge_orm::CapabilitySet::all()
        }

        fn open_transaction(
            &self,
            _database: &str,
            _tx_type: TxType,
        ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
            Box::pin(async { Ok(Box::new(AccessorTransaction) as Box<dyn TransactionOps>) })
        }

        fn is_open(&self) -> bool {
            true
        }
    }

    struct AccessorTransaction;

    impl TransactionOps for AccessorTransaction {
        fn query(&mut self, typeql: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
            let result = if typeql.contains("fetch") {
                QueryResult::Documents(vec![
                    serde_json::json!({"_iid":"0x01","_type":"person","attributes":{"person-name":"Alice"}}),
                ])
            } else if typeql.contains("reduce $") {
                let name = typeql
                    .split("reduce $")
                    .nth(1)
                    .unwrap()
                    .split_whitespace()
                    .next()
                    .unwrap();
                QueryResult::Rows(vec![
                    serde_json::json!({name: {"category":"Value","value_type":"integer","value":1}}),
                ])
            } else {
                QueryResult::Rows(vec![
                    serde_json::json!({"person":{"category":"Entity","label":"person","iid":"0x01"}}),
                ])
            };
            Box::pin(async move { Ok(result) })
        }

        fn query_typed_bounded<'a>(
            &'a mut self,
            _query: &'a TypedFetchRows,
            limits: BoundedAnswerLimits,
            consumer: &'a mut dyn AnswerConsumer,
        ) -> BoxFuture<'a, Result<BoundedAnswerStats, OrmError>> {
            Box::pin(async move {
                feed(
                    vec![AnswerItem::Row(serde_json::json!({
                        "bindings": [{"binding": 0, "concept_id": "0x01"}],
                        "satisfied_role_edges": [],
                    }))],
                    limits,
                    consumer,
                )
            })
        }

        fn query_tuple_typed_bounded<'a>(
            &'a mut self,
            _query: &'a TypedFetchRows,
            limits: BoundedAnswerLimits,
            consumer: &'a mut dyn AnswerConsumer,
        ) -> BoxFuture<'a, Result<BoundedAnswerStats, OrmError>> {
            Box::pin(async move {
                feed(
                    vec![AnswerItem::Row(serde_json::json!({
                        "bindings": [{"binding": 0, "concept_id": "0x01"}],
                        "satisfied_role_edges": [],
                    }))],
                    limits,
                    consumer,
                )
            })
        }

        fn hydrate_typed_bounded<'a>(
            &'a mut self,
            _query: &'a TypedHydrateThings,
            limits: BoundedAnswerLimits,
            consumer: &'a mut dyn AnswerConsumer,
        ) -> BoxFuture<'a, Result<BoundedAnswerStats, OrmError>> {
            Box::pin(async move {
                feed(
                    vec![AnswerItem::Document(serde_json::json!({
                        "binding": 0,
                        "concept_id": "0x01",
                        "concrete_type": "person",
                        "kind": "entity",
                        "attributes": [{
                            "field": "name",
                            "value_type": "string",
                            "values": ["Alice"],
                        }],
                        "roles": [],
                    }))],
                    limits,
                    consumer,
                )
            })
        }

        fn query_root_typed_bounded<'a>(
            &'a mut self,
            _query: &'a TypedRootScan,
            limits: BoundedAnswerLimits,
            consumer: &'a mut dyn AnswerConsumer,
        ) -> BoxFuture<'a, Result<BoundedAnswerStats, OrmError>> {
            Box::pin(async move {
                feed(
                    vec![AnswerItem::Row(serde_json::json!({
                        "bindings": [{"binding": 0, "concept_id": "0x01"}],
                        "satisfied_role_edges": [],
                    }))],
                    limits,
                    consumer,
                )
            })
        }

        fn rematch_page_typed_bounded<'a>(
            &'a mut self,
            _query: &'a TypedPageRematch,
            limits: BoundedAnswerLimits,
            consumer: &'a mut dyn AnswerConsumer,
        ) -> BoxFuture<'a, Result<BoundedAnswerStats, OrmError>> {
            Box::pin(async move {
                feed(
                    vec![AnswerItem::Document(serde_json::json!({
                        "bindings": [{
                            "binding": 0,
                            "concept_id": "0x01",
                            "concrete_type": "person",
                            "kind": "entity",
                            "attributes": [{
                                "field": "name",
                                "value_type": "string",
                                "values": ["Alice"],
                            }],
                            "roles": [],
                        }],
                        "satisfied_role_edges": [],
                    }))],
                    limits,
                    consumer,
                )
            })
        }

        fn commit(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            Box::pin(async { Ok(()) })
        }

        fn rollback(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            Box::pin(async { Ok(()) })
        }

        fn close(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn feed(
        items: Vec<AnswerItem>,
        limits: BoundedAnswerLimits,
        consumer: &mut dyn AnswerConsumer,
    ) -> Result<BoundedAnswerStats, OrmError> {
        let mut reader = BoundedAnswerReader::new(limits);
        reader.check_before_read()?;
        for item in items {
            if reader.accept(item, consumer)? == AnswerControl::Stop {
                break;
            }
        }
        Ok(reader.stats())
    }

    fn registry() -> Arc<DescriptorRegistry> {
        let registry = Arc::new(DescriptorRegistry::new());
        registry
            .register_entity(EntityDescriptor {
                type_name: "person".into(),
                is_abstract: false,
                parent_type: None,
                owned_attributes: vec![OwnedAttributeDescriptor {
                    field_name: "name".into(),
                    attr_name: "person-name".into(),
                    value_type: ValueType::String,
                    annotations: vec![Annotation::Key],
                    is_optional: false,
                    is_ordered: false,
                    doc: None,
                    meta: Default::default(),
                }],
                doc: None,
                meta: Default::default(),
            })
            .unwrap();
        registry
    }

    fn reduction_registry() -> Arc<DescriptorRegistry> {
        let registry = Arc::new(DescriptorRegistry::new());
        registry
            .register_entity(EntityDescriptor {
                type_name: "person".into(),
                is_abstract: false,
                parent_type: None,
                owned_attributes: vec![
                    OwnedAttributeDescriptor {
                        field_name: "name".into(),
                        attr_name: "person-name".into(),
                        value_type: ValueType::String,
                        annotations: vec![Annotation::Key],
                        is_optional: false,
                        is_ordered: false,
                        doc: None,
                        meta: Default::default(),
                    },
                    OwnedAttributeDescriptor {
                        field_name: "age".into(),
                        attr_name: "person-age".into(),
                        value_type: ValueType::Long,
                        annotations: vec![Annotation::Card(0, Some(1))],
                        is_optional: true,
                        is_ordered: false,
                        doc: None,
                        meta: Default::default(),
                    },
                ],
                doc: None,
                meta: Default::default(),
            })
            .unwrap();
        registry
            .register_entity(EntityDescriptor {
                type_name: "team".into(),
                is_abstract: false,
                parent_type: None,
                owned_attributes: vec![OwnedAttributeDescriptor {
                    field_name: "name".into(),
                    attr_name: "team-name".into(),
                    value_type: ValueType::String,
                    annotations: vec![Annotation::Key],
                    is_optional: false,
                    is_ordered: false,
                    doc: None,
                    meta: Default::default(),
                }],
                doc: None,
                meta: Default::default(),
            })
            .unwrap();
        registry
    }

    fn executed_handle() -> PyValidatedMatchResultHandle {
        let registry = registry();
        let session = SessionHandle::new(Arc::clone(&registry));
        let person = session.exact("person").unwrap();
        let shape = session.positional([person.one()]).unwrap();
        let query = session.query(shape).unwrap();
        let validated = query
            .validate_fetch_rows(
                &[],
                Window {
                    offset: 0,
                    limit: 1,
                },
                RowCardinality::ExactlyOne,
            )
            .unwrap();
        let database = Database::with_backend(Box::new(AccessorBackend), "test");
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let result = runtime
            .block_on(database.execute_match(&registry, &validated))
            .unwrap();
        PyValidatedMatchResultHandle::new(validated, result, registry)
    }

    fn executed_page_handle() -> PyValidatedMatchResultHandle {
        let registry = registry();
        let session = SessionHandle::new(Arc::clone(&registry));
        let person = session.exact("person").unwrap();
        let shape = session.positional([person.one()]).unwrap();
        let query = session.query(shape).unwrap();
        let validated = query
            .validate_page_by(
                &person,
                &[],
                Window {
                    offset: 0,
                    limit: 1,
                },
                false,
            )
            .unwrap();
        execute_handle(registry, validated)
    }

    fn executed_count_handle() -> PyValidatedMatchResultHandle {
        let registry = registry();
        let session = SessionHandle::new(Arc::clone(&registry));
        let person = session.exact("person").unwrap();
        let shape = session.positional([person.one()]).unwrap();
        let query = session.query(shape).unwrap();
        let validated = query.validate_count_by(&person).unwrap();
        execute_handle(registry, validated)
    }

    fn executed_exists_handle() -> PyValidatedMatchResultHandle {
        let registry = registry();
        let session = SessionHandle::new(Arc::clone(&registry));
        let person = session.exact("person").unwrap();
        let shape = session.positional([person.one()]).unwrap();
        let query = session.query(shape).unwrap();
        let validated = query.validate_exists_by(&person).unwrap();
        execute_handle(registry, validated)
    }

    fn execute_handle(
        registry: Arc<DescriptorRegistry>,
        validated: ValidatedMatchRequest,
    ) -> PyValidatedMatchResultHandle {
        execute_handle_with(Box::new(AccessorBackend), registry, validated)
    }

    fn execute_handle_with(
        backend: Box<dyn DriverBackend>,
        registry: Arc<DescriptorRegistry>,
        validated: ValidatedMatchRequest,
    ) -> PyValidatedMatchResultHandle {
        let database = Database::with_backend(backend, "test");
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let result = runtime
            .block_on(database.execute_match(&registry, &validated))
            .unwrap();
        PyValidatedMatchResultHandle::new(validated, result, registry)
    }

    struct ReductionBackend {
        roots: Vec<serde_json::Value>,
        rematch: Vec<serde_json::Value>,
    }

    impl DriverBackend for ReductionBackend {
        fn match_capabilities(&self) -> type_bridge_orm::CapabilitySet {
            type_bridge_orm::CapabilitySet::all()
        }

        fn open_transaction(
            &self,
            _database: &str,
            _tx_type: TxType,
        ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
            let roots = self.roots.clone();
            let rematch = self.rematch.clone();
            Box::pin(async move {
                Ok(Box::new(ReductionTransaction { roots, rematch }) as Box<dyn TransactionOps>)
            })
        }

        fn is_open(&self) -> bool {
            true
        }
    }

    struct ReductionTransaction {
        roots: Vec<serde_json::Value>,
        rematch: Vec<serde_json::Value>,
    }

    impl TransactionOps for ReductionTransaction {
        fn query(&mut self, typeql: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
            let result = if typeql.contains("fetch") {
                QueryResult::Documents(vec![
                    serde_json::json!({"_iid":"0x1a","_type":"team","attributes":{"team-name":"Alpha"}}),
                ])
            } else {
                let mut row = serde_json::Map::new();
                if typeql.contains("groupby $team") {
                    row.insert("team".into(),serde_json::json!({"kind":"thing","iid":"0x1a","type_id":{"kind":"entity","label":"team"}}));
                }
                let mut sums = 0;
                for assignment in typeql
                    .split("reduce ")
                    .nth(1)
                    .unwrap()
                    .split(';')
                    .next()
                    .unwrap()
                    .split(',')
                {
                    let (name, expression) = assignment.trim().split_once(" = ").unwrap();
                    let value = if expression.starts_with("sum(") {
                        sums += 1;
                        if sums == 1 { 70 } else { 0 }
                    } else {
                        2
                    };
                    row.insert(name.trim_start_matches('$').to_owned(),serde_json::json!({"category":"Value","value_type":"integer","value":value}));
                }
                QueryResult::Rows(vec![serde_json::Value::Object(row)])
            };
            Box::pin(async move { Ok(result) })
        }

        fn query_typed_bounded<'a>(
            &'a mut self,
            _query: &'a TypedFetchRows,
            _limits: BoundedAnswerLimits,
            _consumer: &'a mut dyn AnswerConsumer,
        ) -> BoxFuture<'a, Result<BoundedAnswerStats, OrmError>> {
            Box::pin(async { panic!("reduction accessor test used the selected-row lane") })
        }

        fn query_tuple_typed_bounded<'a>(
            &'a mut self,
            _query: &'a TypedFetchRows,
            _limits: BoundedAnswerLimits,
            _consumer: &'a mut dyn AnswerConsumer,
        ) -> BoxFuture<'a, Result<BoundedAnswerStats, OrmError>> {
            Box::pin(async { panic!("reduction accessor test used the tuple lane") })
        }

        fn hydrate_typed_bounded<'a>(
            &'a mut self,
            _query: &'a TypedHydrateThings,
            _limits: BoundedAnswerLimits,
            _consumer: &'a mut dyn AnswerConsumer,
        ) -> BoxFuture<'a, Result<BoundedAnswerStats, OrmError>> {
            Box::pin(async { panic!("reduction accessor test used the hydration lane") })
        }

        fn query_root_typed_bounded<'a>(
            &'a mut self,
            _query: &'a TypedRootScan,
            limits: BoundedAnswerLimits,
            consumer: &'a mut dyn AnswerConsumer,
        ) -> BoxFuture<'a, Result<BoundedAnswerStats, OrmError>> {
            let items = self.roots.iter().cloned().map(AnswerItem::Row).collect();
            Box::pin(async move { feed(items, limits, consumer) })
        }

        fn rematch_page_typed_bounded<'a>(
            &'a mut self,
            _query: &'a TypedPageRematch,
            limits: BoundedAnswerLimits,
            consumer: &'a mut dyn AnswerConsumer,
        ) -> BoxFuture<'a, Result<BoundedAnswerStats, OrmError>> {
            let items = self
                .rematch
                .iter()
                .cloned()
                .map(AnswerItem::Document)
                .collect();
            Box::pin(async move { feed(items, limits, consumer) })
        }

        fn commit(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            Box::pin(async { Ok(()) })
        }

        fn rollback(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            Box::pin(async { Ok(()) })
        }

        fn close(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn root_row(concept_id: &str) -> serde_json::Value {
        serde_json::json!({
            "bindings": [{"binding": 0, "concept_id": concept_id}],
            "satisfied_role_edges": [],
        })
    }

    fn person_binding(concept_id: &str, name: &str, age: i64) -> serde_json::Value {
        serde_json::json!({
            "binding": 0,
            "concept_id": concept_id,
            "concrete_type": "person",
            "kind": "entity",
            "attributes": [
                {"field": "name", "value_type": "string", "values": [name]},
                {"field": "age", "value_type": "long", "values": [age]},
            ],
            "roles": [],
        })
    }

    fn team_binding(concept_id: &str, name: &str) -> serde_json::Value {
        serde_json::json!({
            "binding": 1,
            "concept_id": concept_id,
            "concrete_type": "team",
            "kind": "entity",
            "attributes": [
                {"field": "name", "value_type": "string", "values": [name]},
            ],
            "roles": [],
        })
    }

    fn executed_reduction_handle() -> PyValidatedMatchResultHandle {
        let registry = reduction_registry();
        let session = SessionHandle::new(Arc::clone(&registry));
        let person = session.exact("person").unwrap();
        let age = person.field("age").unwrap();
        let shape = session.positional([person.one()]).unwrap();
        let query = session.query(shape).unwrap();
        let validated = query
            .validate_reduce_by(
                &person,
                None,
                &[
                    (Reduction::Count, None),
                    (Reduction::Sum, Some(&age)),
                    (Reduction::Mean, Some(&age)),
                ],
            )
            .unwrap();
        let backend = ReductionBackend {
            roots: vec![root_row("0x01"), root_row("0x02")],
            rematch: vec![
                serde_json::json!({
                    "bindings": [person_binding("0x01", "Alice", 30)],
                    "satisfied_role_edges": [],
                }),
                serde_json::json!({
                    "bindings": [person_binding("0x02", "Bob", 40)],
                    "satisfied_role_edges": [],
                }),
            ],
        };
        execute_handle_with(Box::new(backend), registry, validated)
    }

    fn executed_grouped_reduction_handle() -> PyValidatedMatchResultHandle {
        let registry = reduction_registry();
        let session = SessionHandle::new(Arc::clone(&registry));
        let person = session.exact("person").unwrap();
        let team = session.exact("team").unwrap();
        let shape = session.positional([person.one()]).unwrap();
        let query = session
            .query(shape)
            .unwrap()
            .add_hidden(team.clone())
            .unwrap()
            .allow_cross_join(&person, &team)
            .unwrap();
        let validated = query
            .validate_reduce_by(&person, Some(&team), &[(Reduction::Count, None)])
            .unwrap();
        let backend = ReductionBackend {
            roots: vec![root_row("0x01"), root_row("0x02")],
            rematch: vec![
                serde_json::json!({
                    "bindings": [person_binding("0x01", "Alice", 30), team_binding("0x1a", "Alpha")],
                    "satisfied_role_edges": [],
                }),
                serde_json::json!({
                    "bindings": [person_binding("0x02", "Bob", 40), team_binding("0x1a", "Alpha")],
                    "satisfied_role_edges": [],
                }),
            ],
        };
        execute_handle_with(Box::new(backend), registry, validated)
    }

    #[test]
    fn exact_lineage_handle_exposes_only_fine_grained_validated_accessors() {
        let handle = executed_handle();
        assert_eq!(handle.row_count().unwrap(), 1);
        let row = handle.row(0).unwrap();
        assert_eq!(row.slot_count().unwrap(), 1);
        let slot = row.slot(0).unwrap();
        assert_eq!(slot.name().unwrap(), None);
        assert!(!slot.is_collection().unwrap());
        assert_eq!(slot.thing_count().unwrap(), 1);
        let thing = slot.thing(0).unwrap();
        assert_eq!(thing.iid().unwrap(), "0x01");
        assert_eq!(thing.declared_type_name().unwrap(), "person");
        assert_eq!(thing.concrete_type_name().unwrap(), "person");
        assert_eq!(thing.kind().unwrap(), "entity");
        assert_eq!(thing.attribute_count().unwrap(), 1);
        assert_eq!(thing.role_count().unwrap(), 0);
        let attribute = thing.attribute(0).unwrap();
        assert_eq!(attribute.field_name().unwrap(), "name");
        assert_eq!(attribute.value_count().unwrap(), 1);
        assert_eq!(attribute.value_type(0).unwrap(), "string");

        crate::test_python::initialize();
        Python::attach(|py| {
            assert_eq!(
                attribute
                    .value(py, 0)
                    .unwrap()
                    .extract::<String>(py)
                    .unwrap(),
                "Alice"
            );
        });
    }

    #[test]
    fn registered_accessor_types_are_nonconstructible_and_frozen() {
        let handle = executed_handle();
        crate::test_python::initialize();
        Python::attach(|py| {
            let module = PyModule::new(py, "validated_result_test").unwrap();
            register(&module).unwrap();
            for name in [
                "ValidatedMatchResultHandle",
                "ValidatedMatchRowHandle",
                "ValidatedMatchSlotHandle",
                "ValidatedMatchThingHandle",
                "ValidatedMatchAttributeHandle",
                "ValidatedMatchRoleHandle",
                "ValidatedMatchRolePlayerHandle",
            ] {
                assert!(module.getattr(name).unwrap().call0().is_err(), "{name}");
            }

            let object = Py::new(py, handle).unwrap();
            let object = object.bind(py);
            assert!(object.getattr("__dict__").is_err());
            assert!(object.setattr("proof", py.None()).is_err());
            assert!(!object.hasattr("result").unwrap());
            assert!(!object.hasattr("request_token").unwrap());
        });
    }

    #[test]
    fn page_count_and_exists_accessors_are_operation_specific_and_lossless() {
        let page = executed_page_handle();
        assert_eq!(page.page_entry_count().unwrap(), 1);
        assert_eq!(page.page_entry(0).unwrap().slot_count().unwrap(), 1);
        assert_eq!(page.page_offset().unwrap(), 0);
        assert_eq!(page.page_limit().unwrap(), 1);
        assert_eq!(page.page_total().unwrap(), None);
        assert!(page.row_count().is_err());
        assert!(page.count_value().is_err());

        let count = executed_count_handle();
        assert_eq!(count.count_value().unwrap(), 1);
        assert!(count.page_entry_count().is_err());
        assert!(count.exists_value().is_err());

        let exists = executed_exists_handle();
        assert!(exists.exists_value().unwrap());
        assert!(exists.count_value().is_err());
        assert!(exists.row_count().is_err());
    }

    #[test]
    fn ungrouped_reduction_accessors_expose_typed_values() {
        let handle = executed_reduction_handle();
        assert_eq!(handle.reduction_row_count().unwrap(), 1);
        assert_eq!(handle.reduction_value_count(0).unwrap(), 3);
        assert_eq!(handle.reduction_value_kind(0, 0).unwrap(), "count");
        assert_eq!(handle.reduction_value_kind(0, 1).unwrap(), "long");
        assert_eq!(handle.reduction_value_kind(0, 2).unwrap(), "double");

        crate::test_python::initialize();
        Python::attach(|py| {
            assert_eq!(
                handle
                    .reduction_value(py, 0, 0)
                    .unwrap()
                    .extract::<u64>(py)
                    .unwrap(),
                2
            );
            assert_eq!(
                handle
                    .reduction_value(py, 0, 1)
                    .unwrap()
                    .extract::<i64>(py)
                    .unwrap(),
                70
            );
            assert_eq!(
                handle
                    .reduction_value(py, 0, 2)
                    .unwrap()
                    .extract::<f64>(py)
                    .unwrap(),
                35.0
            );
        });

        assert!(handle.reduction_group(0).is_err());
        assert!(handle.reduction_value_kind(0, 3).is_err());
        assert!(handle.count_value().is_err());
        assert!(handle.row_count().is_err());

        let count = executed_count_handle();
        assert!(count.reduction_row_count().is_err());
    }

    #[test]
    fn grouped_reduction_exposes_validated_group_evidence() {
        let handle = executed_grouped_reduction_handle();
        assert_eq!(handle.reduction_row_count().unwrap(), 1);
        assert_eq!(handle.reduction_value_count(0).unwrap(), 1);
        assert_eq!(handle.reduction_value_kind(0, 0).unwrap(), "count");

        crate::test_python::initialize();
        Python::attach(|py| {
            assert_eq!(
                handle
                    .reduction_value(py, 0, 0)
                    .unwrap()
                    .extract::<u64>(py)
                    .unwrap(),
                2
            );
        });

        let group = handle.reduction_group(0).unwrap();
        assert_eq!(group.iid().unwrap(), "0x1a");
        assert_eq!(group.declared_type_name().unwrap(), "team");
        assert_eq!(group.concrete_type_name().unwrap(), "team");
        assert_eq!(group.kind().unwrap(), "entity");
        assert_eq!(group.attribute_count().unwrap(), 1);
        assert_eq!(group.attribute(0).unwrap().field_name().unwrap(), "name");
        assert!(handle.reduction_group(1).is_err());
    }
}
