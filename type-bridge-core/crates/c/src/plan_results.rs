//! Owned model results and borrowed field views over the core's published proof.
pub(crate) mod rows;
mod views;

use std::collections::BTreeMap;
use std::ffi::CString;
use std::mem::size_of;
use std::ptr;
use std::sync::{Arc, OnceLock};
use type_bridge_contract::error_code::ErrorCode;

use crate::abi::{SchemaPackageState, TypeBridgeStatus, guarded};
use crate::execution_diagnostic::{TypeBridgeExecutionDiagnostics, return_execution_error};
use crate::generated_preflight::{
    BorrowedRangeVisitor, DirectOutputPreflight, RetainedRangeIndex, direct_output_preflight,
};
use crate::projected_token::TypeBridgeProjectedTokenV1;
use crate::staged::invalid;
use type_bridge_contract::id::{RoleId, TypeId};
use type_bridge_contract::projection::ProjectedTokenIdentity;
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic;
use type_bridge_contract::value::CanonicalValue;
use type_bridge_orm::match_request::OwnedPlanFetchResult;
use type_bridge_orm::{
    ProjectedAttributeValue, ProjectedQuerySlotValue, ProjectedQueryValue, ProjectedRolePlayer,
    ProjectedThing,
};

/// Owned snapshot retaining one published model proof and its borrowed views.
pub(crate) struct ModelResultState {
    package: Arc<SchemaPackageState>,
    proof: Arc<OwnedPlanFetchResult>,
    projected: ProjectedQueryValue,
    models: Vec<Vec<ModelViewData>>,
    views: Option<views::ViewStorage>,
    retained_index: OnceLock<Result<RetainedRangeIndex, TypeBridgeStatus>>,
}

/// Borrowed model view. This object and all returned strings borrow a result owner.
/// Never free it; freeing the result invalidates this and every nested view.
struct ModelViewData {
    package: Arc<SchemaPackageState>,
    type_id: TypeId,
    iid: CString,
    deleted: bool,
    fields: BTreeMap<OwnsFactId, Vec<Scalar>>,
    roles: BTreeMap<RoleId, Vec<ModelViewData>>,
}
/// One field value in the C spelling model views and loaded records share.
pub(crate) enum Scalar {
    Long(i64),
    Double(f64),
    Boolean(bool),
    Text(CString),
    Vector(Box<[f32]>),
}
impl Scalar {
    fn new(value: &CanonicalValue) -> Result<Self, SdkExecutionDiagnostic> {
        Ok(match value {
            CanonicalValue::Long(value) => Self::Long(*value),
            CanonicalValue::Double(value) => Self::Double(value.get()),
            CanonicalValue::Boolean(value) => Self::Boolean(*value),
            CanonicalValue::String(value) => Self::Text(c_string(value.as_str().as_bytes())?),
            CanonicalValue::Decimal(value) => Self::Text(c_string(value.as_str().as_bytes())?),
            CanonicalValue::Vector(value) => Self::Vector(value.elements().collect()),
            value => {
                let text = crate::projected_value::InlineCanonicalText::new(value)
                    .expect("temporal scalar");
                Self::Text(c_string(text.as_bytes())?)
            }
        })
    }
}
impl Scalar {
    /// Check the bytes a view or reader lends from this value.
    pub(crate) fn fence(&self, outputs: &dyn BorrowedRangeVisitor) -> Result<(), TypeBridgeStatus> {
        match self {
            Self::Text(text) => {
                outputs.check_bytes(text.as_ptr().cast(), text.as_bytes_with_nul().len())
            }
            Self::Vector(elements) => {
                outputs.check_bytes(elements.as_ptr().cast(), size_of_val(&**elements))
            }
            Self::Long(_) | Self::Double(_) | Self::Boolean(_) => Ok(()),
        }
    }
}
fn c_string(bytes: &[u8]) -> Result<CString, SdkExecutionDiagnostic> {
    CString::new(bytes).map_err(|_| {
        invalid(
            ErrorCode::C_PLAN_VIEW_EMBEDDED_NUL,
            "A C model-view string contains an embedded NUL",
        )
    })
}
/// Field values in their C spellings, strings NUL-terminated.
pub(crate) fn scalar_fields(
    values: &BTreeMap<OwnsFactId, Vec<ProjectedAttributeValue>>,
) -> Result<BTreeMap<OwnsFactId, Vec<Scalar>>, SdkExecutionDiagnostic> {
    values
        .iter()
        .map(|(field, values)| {
            Ok((
                field.clone(),
                values
                    .iter()
                    .map(|value| Scalar::new(value.value()))
                    .collect::<Result<_, _>>()?,
            ))
        })
        .collect()
}
impl ModelViewData {
    fn root(
        package: &Arc<SchemaPackageState>,
        thing: &ProjectedThing,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Ok(Self {
            package: Arc::clone(package),
            type_id: thing.type_id().clone(),
            iid: c_string(thing.iid().as_bytes())?,
            deleted: thing.is_deleted(),
            fields: scalar_fields(thing.fields())?,
            roles: thing
                .roles()
                .iter()
                .map(|(role, players)| {
                    Ok((
                        role.clone(),
                        players
                            .iter()
                            .map(|player| Self::player(package, player))
                            .collect::<Result<_, _>>()?,
                    ))
                })
                .collect::<Result<_, SdkExecutionDiagnostic>>()?,
        })
    }
    fn player(
        package: &Arc<SchemaPackageState>,
        player: &ProjectedRolePlayer,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let mut values = scalar_fields(player.fields())?;
        for (field, value) in player.keys() {
            if !values.contains_key(field) {
                values.insert(field.clone(), vec![Scalar::new(value.value())?]);
            }
        }
        Ok(Self {
            package: Arc::clone(package),
            type_id: player.type_id().clone(),
            iid: c_string(player.iid().as_bytes())?,
            deleted: false,
            fields: values,
            roles: BTreeMap::new(),
        })
    }
    fn fence(&self, outputs: &dyn BorrowedRangeVisitor) -> Result<(), TypeBridgeStatus> {
        outputs.check_bytes((self as *const Self).cast(), size_of::<Self>())?;
        outputs.check_package_borrowed_ranges(&self.package)?;
        outputs.check_bytes(self.iid.as_ptr().cast(), self.iid.as_bytes_with_nul().len())?;
        for values in self.fields.values() {
            for value in values {
                value.fence(outputs)?;
            }
        }
        for players in self.roles.values() {
            for player in players {
                player.fence(outputs)?;
            }
        }
        Ok(())
    }
}
/// Where a model answer's views come from: the package that proved it, its
/// model registry and the generated view layouts admitted at `plan_open`.
pub(crate) struct ModelSource<'a> {
    pub(crate) package: &'a Arc<SchemaPackageState>,
    pub(crate) registry: &'a type_bridge_orm::_registry::DescriptorRegistry,
    pub(crate) view_layouts: Option<&'a type_bridge_contract::projection::c_view::CViewLayouts>,
    pub(crate) origin: type_bridge_orm::ProjectedQueryOrigin,
    /// What building the models may spend: the answer's own limits.
    pub(crate) budget: type_bridge_orm::ProjectedQueryMaterializationLimits,
}
impl ModelResultState {
    /// Materialize `proof` once; `declared` names each proof slot's declared
    /// model, in proof-slot order.
    pub(crate) fn build(
        source: ModelSource<'_>,
        proof: Arc<OwnedPlanFetchResult>,
        declared: &[TypeId],
    ) -> Result<Self, SdkExecutionDiagnostic> {
        if declared.len() != proof.model_bindings().len() {
            return Err(SdkExecutionDiagnostic::internal_failure());
        }
        let held = Arc::clone(&proof);
        Self::materialize(source, proof, held.request(), held.result(), declared)
    }
    /// The models of `proof`'s optional or collected `column`, proved on
    /// their own: one proof row per distinct model of `declared`.
    pub(crate) fn column(
        source: ModelSource<'_>,
        proof: Arc<OwnedPlanFetchResult>,
        column: &type_bridge_orm::match_request::ColumnModels,
        declared: TypeId,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::materialize(
            source,
            proof,
            column.request(),
            column.result(),
            &[declared],
        )
    }
    fn materialize(
        source: ModelSource<'_>,
        proof: Arc<OwnedPlanFetchResult>,
        request: &type_bridge_orm::match_request::ValidatedMatchRequest,
        result: &type_bridge_orm::match_request::ValidatedMatchResult,
        declared: &[TypeId],
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let (projected, _) = source.origin.materialize_borrowed_with_budget(
            &source.package.installed_projection,
            source.registry,
            request,
            result,
            source.budget,
            &Default::default(),
            None,
        )?;
        let ProjectedQueryValue::Rows { rows } = &projected else {
            return Err(SdkExecutionDiagnostic::internal_failure());
        };
        let models = rows
            .iter()
            .map(|row| {
                row.slots()
                    .iter()
                    .map(|slot| {
                        let ProjectedQuerySlotValue::One(thing) = slot.value() else {
                            return Err(SdkExecutionDiagnostic::internal_failure());
                        };
                        ModelViewData::root(source.package, thing)
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        let views = source
            .view_layouts
            .map(|layouts| views::ViewStorage::build_columns(layouts, declared, &models))
            .transpose()?;
        Ok(Self {
            package: Arc::clone(source.package),
            proof,
            projected,
            models,
            views,
            retained_index: OnceLock::new(),
        })
    }
    /// The read thing whose root view starts at `view`, with the model its
    /// column declares, if this result holds that view.
    fn thing_at_view(&self, view: *const std::ffi::c_void) -> Option<(&TypeId, &ProjectedThing)> {
        let views = self.views.as_ref()?;
        let (row, slot) = views.locate(view)?;
        let ProjectedQueryValue::Rows { rows } = &self.projected else {
            return None;
        };
        match rows.get(row)?.slots().get(slot)?.value() {
            ProjectedQuerySlotValue::One(thing) => Some((views.slot_model(slot)?, thing)),
            _ => None,
        }
    }
    pub(crate) fn fence(&self, outputs: &DirectOutputPreflight) -> Result<(), TypeBridgeStatus> {
        outputs.check_package_borrowed_ranges(&self.package)?;
        if let Some(views) = &self.views {
            views.fence(outputs)?;
        }
        self.retained_index
            .get_or_init(|| {
                RetainedRangeIndex::collect(|collector| {
                    for row in &self.models {
                        for model in row {
                            model.fence(collector)?;
                        }
                    }
                    Ok(())
                })
            })
            .as_ref()
            .map_err(|status| *status)?
            .check(outputs)
    }
}
#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
#[path = "plan_results/view_tests.rs"]
mod view_tests;
