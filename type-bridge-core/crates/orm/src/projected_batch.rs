//! Immutable binding-neutral projected mutation batches and provider-free policy checks.

use std::cmp::Ordering;
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{TypeId, TypeKind, is_canonical_thing_iid};
use type_bridge_contract::limits::MAX_CANONICAL_COLLECTION_LEN;
use type_bridge_contract::projection::ModelProjection;
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticDetailValue, SdkDiagnosticMessage, SdkDiagnosticName, SdkDiagnosticPathSegment,
    SdkExecutionDiagnostic,
};
use type_bridge_contract::value::CanonicalValue;

use crate::projected_model::{ProjectedCreate, ProjectionBrand};
use crate::query_execution_limits::{
    DEFAULT_DIRECT_QUERY_ATTRIBUTE_VALUES, DEFAULT_DIRECT_QUERY_BYTES,
    DEFAULT_DIRECT_QUERY_COLLECTION_MEMBERS, DEFAULT_DIRECT_QUERY_GRAPH_NODES,
    DEFAULT_DIRECT_QUERY_ITEMS, DEFAULT_DIRECT_QUERY_ROLE_PLAYERS, DEFAULT_DIRECT_QUERY_STATEMENTS,
    QueryExecutionDeadline, QueryExecutionResourceLimits,
};
use crate::runtime_projection::InstalledRuntimeProjection;
use crate::session::backend::AnswerCancellation;

/// One closed projected mutation operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectedBatchOperation {
    /// Insert every complete create input.
    Insert,
    /// Put every complete keyed create input.
    Put,
    /// Replace every exact IID with a complete create input.
    Update,
    /// Delete every exact IID.
    Delete,
}

/// One caller-controlled row in a projected mutation batch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProjectedBatchRow {
    /// A complete insert or put input.
    Create(ProjectedCreate),
    /// An exact update target and complete replacement input.
    Update {
        /// Canonical TypeDB thing IID.
        iid: String,
        /// Complete exact-model replacement input.
        replacement: ProjectedCreate,
    },
    /// An exact delete target.
    Delete {
        /// Canonical TypeDB thing IID.
        iid: String,
    },
}

/// Allocation-free cached resource measure for one projected batch.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProjectedBatchResourceMeasure {
    items: u64,
    bytes: u64,
    graph_nodes: u64,
    attribute_values: u64,
    collection_members: u64,
    role_players: u64,
    statements: u32,
}

impl ProjectedBatchResourceMeasure {
    /// Return the number of input rows.
    #[must_use]
    pub const fn items(self) -> u64 {
        self.items
    }
    /// Return recursively charged projected and IID bytes.
    #[must_use]
    pub const fn bytes(self) -> u64 {
        self.bytes
    }
    /// Return target things plus embedded role-player references.
    #[must_use]
    pub const fn graph_nodes(self) -> u64 {
        self.graph_nodes
    }
    /// Return owner scalars plus embedded reference-key scalars.
    #[must_use]
    pub const fn attribute_values(self) -> u64 {
        self.attribute_values
    }
    /// Return nested field scalars, role references, and reference-key scalars.
    #[must_use]
    pub const fn collection_members(self) -> u64 {
        self.collection_members
    }
    /// Return embedded role-player references.
    #[must_use]
    pub const fn role_players(self) -> u64 {
        self.role_players
    }
    /// Return the whole-batch provider-call forecast.
    #[must_use]
    pub const fn statements(self) -> u32 {
        self.statements
    }
}

#[derive(Debug)]
struct NormalizedProjectedBatchRow {
    ordinal: usize,
    row: ProjectedBatchRow,
}

/// One deterministic owned-vector reservation site.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ProjectedBatchReservationSite {
    /// Normalized row storage.
    Rows,
    /// Exact-IID duplicate index storage.
    Targets,
    /// Effective-key duplicate index storage.
    Keys,
}

/// Deterministic reservation-failure probe for provider-free tests.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct ProjectedBatchReservationProbe {
    fail_at: Option<ProjectedBatchReservationSite>,
}

impl ProjectedBatchReservationProbe {
    /// Fail the selected reservation site before the real allocator is called.
    #[must_use]
    #[cfg(test)]
    const fn failing_at(site: ProjectedBatchReservationSite) -> Self {
        Self {
            fail_at: Some(site),
        }
    }

    fn check(self, site: ProjectedBatchReservationSite) -> Result<(), SdkExecutionDiagnostic> {
        if self.fail_at == Some(site) {
            Err(allocation_failure(site))
        } else {
            Ok(())
        }
    }
}

/// Immutable exact-model projected mutation batch.
#[derive(Debug)]
pub struct ProjectedBatch {
    brand: ProjectionBrand,
    model: TypeId,
    operation: ProjectedBatchOperation,
    rows: Vec<NormalizedProjectedBatchRow>,
    measure: ProjectedBatchResourceMeasure,
    resource_ceiling: QueryExecutionResourceLimits,
    single_write: bool,
}

#[derive(Debug)]
struct ProjectedBatchBudgetState {
    brand: ProjectionBrand,
    model: TypeId,
    operation: ProjectedBatchOperation,
    row_count: usize,
    measure: ProjectedBatchResourceMeasure,
}

impl ProjectedBatchBudgetState {
    fn try_new(
        installed: &InstalledRuntimeProjection,
        model: TypeId,
        operation: ProjectedBatchOperation,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        require_batch_model(installed, &model, operation)?;
        Ok(Self {
            brand: ProjectionBrand::from_installed(installed),
            model,
            operation,
            row_count: 0,
            measure: ProjectedBatchResourceMeasure::default(),
        })
    }

    fn try_add_row(
        &mut self,
        installed: &InstalledRuntimeProjection,
        row: &ProjectedBatchRow,
        control: Option<&ProjectedBatchInvocationControl>,
    ) -> Result<(), SdkExecutionDiagnostic> {
        let projected_model = require_batch_model(installed, &self.model, self.operation)?;
        check_control(control)?;

        let next_row_count = self.row_count.checked_add(1).ok_or_else(|| {
            saturated_limit_failure(limit_failure(
                ErrorCode::BATCH_ITEM_LIMIT,
                "items",
                u64::MAX,
                control.map_or(DEFAULT_DIRECT_QUERY_ITEMS, |control| control.limits.items),
            ))
        })?;
        let limits = control.map_or(QueryExecutionResourceLimits::default(), |control| {
            control.limits
        });
        let item_count = validate_row_count(next_row_count, limits.items)?;
        check_control(control)?;
        validate_row(installed, &self.model, self.operation, self.row_count, row)?;
        // Keep one budget tied to the package that opened it, but preserve the
        // authoritative constructor's model/control/row diagnostic precedence
        // when a binding accidentally supplies another installed projection.
        self.brand
            .validate(installed, type_path(&self.model))
            .map_err(|error| prefix_row(error, self.row_count))?;

        let mut next_measure = self.measure;
        charge_row(
            projected_model,
            &mut next_measure,
            row,
            self.row_count,
            control,
        )?;
        next_measure.items = item_count;
        next_measure.statements = statement_forecast(next_row_count);
        check_control(control)?;
        validate_limits(next_measure, limits)?;

        self.row_count = next_row_count;
        self.measure = next_measure;
        Ok(())
    }
}

/// Non-retaining cumulative policy gate for binding-owned batch row storage.
///
/// A binding must call [`Self::try_add_row`] before it retains each lowered row,
/// then construct the authoritative [`ProjectedBatch`] after every row has
/// passed. This budget intentionally does not detect duplicate targets or keys;
/// final batch construction remains mandatory. A control or resource failure
/// at the first crossing row is returned before that row is retained, even when
/// the rejected row would also duplicate an accepted prefix. This bounded
/// ingress precedence is intentional; duplicate authority applies only after
/// every row has passed the non-retaining gate.
#[doc(hidden)]
#[derive(Debug)]
pub struct ProjectedBatchBindingBudget<'control> {
    state: ProjectedBatchBudgetState,
    control: Option<&'control ProjectedBatchInvocationControl>,
}

impl ProjectedBatchBindingBudget<'static> {
    /// Open a cumulative budget with the common hard/default policy.
    pub fn try_new(
        installed: &InstalledRuntimeProjection,
        model: TypeId,
        operation: ProjectedBatchOperation,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new_internal(installed, model, operation, None)
    }
}

impl<'control> ProjectedBatchBindingBudget<'control> {
    /// Open a cumulative budget against one already captured invocation control.
    ///
    /// The binding must reuse this exact control for final batch construction
    /// and execution so streamed lowering cannot restart the absolute deadline.
    pub fn try_new_for_invocation(
        installed: &InstalledRuntimeProjection,
        model: TypeId,
        operation: ProjectedBatchOperation,
        control: &'control ProjectedBatchInvocationControl,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new_internal(installed, model, operation, Some(control))
    }

    fn try_new_internal(
        installed: &InstalledRuntimeProjection,
        model: TypeId,
        operation: ProjectedBatchOperation,
        control: Option<&'control ProjectedBatchInvocationControl>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Ok(Self {
            state: ProjectedBatchBudgetState::try_new(installed, model, operation)?,
            control,
        })
    }

    /// Recheck the captured cancellation owner and absolute deadline.
    ///
    /// Bindings use this allocation-free checkpoint while lowering a large row,
    /// before a complete [`ProjectedBatchRow`] exists. Empty callers do not need
    /// to checkpoint.
    pub fn checkpoint(&self) -> Result<(), SdkExecutionDiagnostic> {
        check_control(self.control)
    }

    /// Validate and charge one row before the binding retains it.
    ///
    /// Failure leaves the row ordinal and cumulative measure unchanged. A
    /// successful call authorizes only binding-owned retention; it does not
    /// replace final [`ProjectedBatch`] construction.
    pub fn try_add_row(
        &mut self,
        installed: &InstalledRuntimeProjection,
        row: &ProjectedBatchRow,
    ) -> Result<(), SdkExecutionDiagnostic> {
        self.state.try_add_row(installed, row, self.control)
    }

    /// Return the number of rows accepted for binding-owned retention.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.state.row_count
    }

    /// Report whether no row has been accepted.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.state.row_count == 0
    }

    /// Return the cumulative resource measure without allocation.
    #[must_use]
    pub const fn resource_measure(&self) -> ProjectedBatchResourceMeasure {
        self.state.measure
    }
}

/// Owned multi-call policy and cumulative budget for a native batch builder.
///
/// The control captures one construction-only absolute deadline and clones the
/// cancellation owner at builder open. A successful [`Self::try_add_row`]
/// authorizes the caller to retain that row after it has already reserved its
/// own storage; failure leaves the accepted ordinal and cumulative measure
/// unchanged. Finalized batches retain only [`Self::resource_ceiling`], never
/// this deadline or cancellation owner.
#[doc(hidden)]
#[derive(Debug)]
pub struct ProjectedBatchConstructionControl {
    state: ProjectedBatchBudgetState,
    control: ProjectedBatchInvocationControl,
}

impl ProjectedBatchConstructionControl {
    /// Capture owned construction policy before validating builder authority.
    pub fn try_new(
        installed: &InstalledRuntimeProjection,
        model: TypeId,
        operation: ProjectedBatchOperation,
        limits: QueryExecutionResourceLimits,
        cancellation: &AnswerCancellation,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let control = ProjectedBatchInvocationControl::capture(limits, cancellation.clone());
        Ok(Self {
            state: ProjectedBatchBudgetState::try_new(installed, model, operation)?,
            control,
        })
    }

    /// Recheck the construction cancellation owner and absolute deadline.
    pub fn checkpoint(&self) -> Result<(), SdkExecutionDiagnostic> {
        self.control.check()
    }

    /// Validate and atomically charge one row before caller-owned retention.
    pub fn try_add_row(
        &mut self,
        installed: &InstalledRuntimeProjection,
        row: &ProjectedBatchRow,
    ) -> Result<(), SdkExecutionDiagnostic> {
        self.state.try_add_row(installed, row, Some(&self.control))
    }

    /// Recoverably finalize all accepted caller-owned rows.
    ///
    /// Every fallible reservation and validation completes before `rows` is
    /// drained. Therefore any error leaves the caller's vector, this control,
    /// and the unpublished batch state available for retry or close. Success
    /// drains `rows` and returns an immutable batch that retains only the
    /// construction resource ceiling.
    pub fn try_finalize(
        &self,
        installed: &InstalledRuntimeProjection,
        rows: &mut Vec<ProjectedBatchRow>,
    ) -> Result<ProjectedBatch, SdkExecutionDiagnostic> {
        self.validate_finalization_input(installed, rows)?;
        ProjectedBatch::try_finalize_internal::<false>(
            installed,
            self.state.model.clone(),
            self.state.operation,
            rows,
            Some(&self.control),
            ProjectedBatchReservationProbe::default(),
        )
    }

    #[cfg(test)]
    fn try_finalize_with_reservation_probe(
        &self,
        installed: &InstalledRuntimeProjection,
        rows: &mut Vec<ProjectedBatchRow>,
        probe: ProjectedBatchReservationProbe,
    ) -> Result<ProjectedBatch, SdkExecutionDiagnostic> {
        self.validate_finalization_input(installed, rows)?;
        ProjectedBatch::try_finalize_internal::<false>(
            installed,
            self.state.model.clone(),
            self.state.operation,
            rows,
            Some(&self.control),
            probe,
        )
    }

    fn validate_finalization_input(
        &self,
        installed: &InstalledRuntimeProjection,
        rows: &[ProjectedBatchRow],
    ) -> Result<(), SdkExecutionDiagnostic> {
        self.state
            .brand
            .validate(installed, type_path(&self.state.model))?;
        if rows.len() != self.state.row_count {
            return Err(SdkExecutionDiagnostic::internal_failure());
        }
        Ok(())
    }

    /// Return the number of rows admitted for caller-owned retention.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.state.row_count
    }

    /// Report whether no row has been admitted.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.state.row_count == 0
    }

    /// Return the cumulative admitted resource measure without allocation.
    #[must_use]
    pub const fn resource_measure(&self) -> ProjectedBatchResourceMeasure {
        self.state.measure
    }

    /// Return the effective construction ceiling retained by a finished batch.
    #[must_use]
    pub const fn resource_ceiling(&self) -> QueryExecutionResourceLimits {
        self.control.limits
    }
}

impl ProjectedBatch {
    /// Construct the shared redacted diagnostic for binding-owned batch row
    /// storage that cannot be reserved.
    #[doc(hidden)]
    #[must_use]
    pub fn binding_allocation_failure() -> SdkExecutionDiagnostic {
        append_path(
            SdkExecutionDiagnostic::new(
                ErrorCode::PROJECTED_BATCH_ALLOCATION_EXHAUSTED,
                sdk_message("The projected batch binding could not reserve bounded row storage"),
            ),
            [SdkDiagnosticPathSegment::Argument(name("rows"))],
        )
    }

    /// Validate a binding-owned row count against the common hard item
    /// ceiling before the binding duplicates or projects caller inputs.
    #[doc(hidden)]
    pub fn validate_binding_row_count(row_count: usize) -> Result<(), SdkExecutionDiagnostic> {
        validate_row_count(row_count, DEFAULT_DIRECT_QUERY_ITEMS).map(|_| ())
    }

    /// Validate the number of input proofs a binding reads for one row
    /// against the canonical collection ceiling before it reserves storage
    /// for them.
    #[doc(hidden)]
    pub fn validate_binding_proof_count(proof_count: usize) -> Result<(), SdkExecutionDiagnostic> {
        if proof_count > MAX_CANONICAL_COLLECTION_LEN {
            return Err(Self::binding_allocation_failure());
        }
        Ok(())
    }

    /// Validate and normalize one homogeneous projected batch.
    pub fn try_new(
        installed: &InstalledRuntimeProjection,
        model: TypeId,
        operation: ProjectedBatchOperation,
        rows: Vec<ProjectedBatchRow>,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new_internal(
            installed,
            model,
            operation,
            rows,
            None,
            ProjectedBatchReservationProbe::default(),
        )
    }

    /// Validate and normalize a terminal batch against an already captured control.
    #[doc(hidden)]
    pub fn try_new_for_invocation(
        installed: &InstalledRuntimeProjection,
        model: TypeId,
        operation: ProjectedBatchOperation,
        rows: Vec<ProjectedBatchRow>,
        control: &ProjectedBatchInvocationControl,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new_internal(
            installed,
            model,
            operation,
            rows,
            Some(control),
            ProjectedBatchReservationProbe::default(),
        )
    }

    /// Validate with a deterministic reservation-failure probe.
    #[doc(hidden)]
    #[cfg(test)]
    pub(crate) fn try_new_with_reservation_probe(
        installed: &InstalledRuntimeProjection,
        model: TypeId,
        operation: ProjectedBatchOperation,
        rows: Vec<ProjectedBatchRow>,
        probe: ProjectedBatchReservationProbe,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new_internal(installed, model, operation, rows, None, probe)
    }

    #[cfg(test)]
    fn try_new_for_invocation_with_reservation_probe(
        installed: &InstalledRuntimeProjection,
        model: TypeId,
        operation: ProjectedBatchOperation,
        rows: Vec<ProjectedBatchRow>,
        control: &ProjectedBatchInvocationControl,
        probe: ProjectedBatchReservationProbe,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_new_internal(installed, model, operation, rows, Some(control), probe)
    }

    fn try_new_internal(
        installed: &InstalledRuntimeProjection,
        model: TypeId,
        operation: ProjectedBatchOperation,
        mut rows: Vec<ProjectedBatchRow>,
        control: Option<&ProjectedBatchInvocationControl>,
        probe: ProjectedBatchReservationProbe,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_finalize_internal::<false>(installed, model, operation, &mut rows, control, probe)
    }

    /// Validate an exact public single-delete invocation, preserving its plan form.
    #[doc(hidden)]
    pub fn try_single_delete(
        installed: &InstalledRuntimeProjection,
        model: TypeId,
        iid: String,
        control: &ProjectedBatchInvocationControl,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        Self::try_single_write(
            installed,
            model,
            ProjectedBatchOperation::Delete,
            ProjectedBatchRow::Delete { iid },
            control,
        )
    }

    pub(crate) fn try_single_write(
        installed: &InstalledRuntimeProjection,
        model: TypeId,
        operation: ProjectedBatchOperation,
        row: ProjectedBatchRow,
        control: &ProjectedBatchInvocationControl,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let mut rows = reserved(
            1,
            ProjectedBatchReservationSite::Rows,
            ProjectedBatchReservationProbe::default(),
        )?;
        rows.push(row);
        Self::try_finalize_internal::<true>(
            installed,
            model,
            operation,
            &mut rows,
            Some(control),
            ProjectedBatchReservationProbe::default(),
        )
    }

    fn try_finalize_internal<const SINGLE_WRITE: bool>(
        installed: &InstalledRuntimeProjection,
        model: TypeId,
        operation: ProjectedBatchOperation,
        rows: &mut Vec<ProjectedBatchRow>,
        control: Option<&ProjectedBatchInvocationControl>,
        probe: ProjectedBatchReservationProbe,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let projected_model = require_batch_model(installed, &model, operation)?;
        let row_count = rows.len();
        let resource_ceiling = control.map_or(QueryExecutionResourceLimits::default(), |control| {
            control.limits
        });
        if row_count == 0 {
            return Ok(Self {
                brand: ProjectionBrand::from_installed(installed),
                model,
                operation,
                rows: Vec::new(),
                measure: ProjectedBatchResourceMeasure::default(),
                resource_ceiling,
                single_write: SINGLE_WRITE,
            });
        }
        check_control(control)?;
        let item_ceiling =
            control.map_or(DEFAULT_DIRECT_QUERY_ITEMS, |control| control.limits.items);
        let item_count = validate_row_count(row_count, item_ceiling)?;
        check_control(control)?;
        let mut normalized = reserved(row_count, ProjectedBatchReservationSite::Rows, probe)?;
        let target_capacity = if matches!(
            operation,
            ProjectedBatchOperation::Update | ProjectedBatchOperation::Delete
        ) {
            row_count
        } else {
            0
        };
        check_control(control)?;
        let mut target_rows = reserved_nonempty(
            target_capacity,
            ProjectedBatchReservationSite::Targets,
            probe,
        )?;
        let has_effective_keys = !projected_model.reference_read().key_fields().is_empty();
        let key_capacity = if has_effective_keys
            && matches!(
                operation,
                ProjectedBatchOperation::Insert
                    | ProjectedBatchOperation::Put
                    | ProjectedBatchOperation::Update
            ) {
            row_count
        } else {
            0
        };
        check_control(control)?;
        let mut key_rows =
            reserved_nonempty(key_capacity, ProjectedBatchReservationSite::Keys, probe)?;
        let mut measure = ProjectedBatchResourceMeasure::default();

        for (ordinal, row) in rows.iter().enumerate() {
            check_control(control)?;
            validate_row(installed, &model, operation, ordinal, row)?;
            charge_row(projected_model, &mut measure, row, ordinal, control)?;
            if matches!(
                row,
                ProjectedBatchRow::Update { .. } | ProjectedBatchRow::Delete { .. }
            ) {
                target_rows.push(ordinal);
            }
            if has_effective_keys && row_create(row).is_some() {
                key_rows.push(ordinal);
            }
        }
        check_control(control)?;
        reject_duplicate_targets(rows, &mut target_rows)?;
        check_control(control)?;
        reject_duplicate_keys(projected_model, rows, &mut key_rows)?;
        measure.items = item_count;
        measure.statements = if SINGLE_WRITE {
            1
        } else {
            statement_forecast(row_count)
        };
        check_control(control)?;
        validate_limits(measure, resource_ceiling)?;

        // All operations above this point can report failure. The destination
        // has exact reserved capacity, so moving accepted rows cannot allocate.
        // Capture the owned brand before draining because its fingerprint
        // clones may allocate.
        let brand = ProjectionBrand::from_installed(installed);
        for (ordinal, row) in rows.drain(..).enumerate() {
            normalized.push(NormalizedProjectedBatchRow { ordinal, row });
        }

        Ok(Self {
            brand,
            model,
            operation,
            rows: normalized,
            measure,
            resource_ceiling,
            single_write: SINGLE_WRITE,
        })
    }

    pub(crate) const fn is_single_write(&self) -> bool {
        self.single_write
    }

    /// Return the exact projected model identity.
    #[must_use]
    pub const fn model(&self) -> &TypeId {
        &self.model
    }
    /// Return the closed operation kind.
    #[must_use]
    pub const fn operation(&self) -> ProjectedBatchOperation {
        self.operation
    }
    /// Return the number of ordered input rows.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.rows.len()
    }
    /// Report whether the batch has no rows.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    /// Return one normalized row and its retained input ordinal.
    #[doc(hidden)]
    #[must_use]
    pub fn row_at(&self, index: usize) -> Option<(usize, &ProjectedBatchRow)> {
        self.rows.get(index).map(|row| (row.ordinal, &row.row))
    }
    /// Return the cached resource measure without allocation.
    #[must_use]
    pub const fn resource_measure(&self) -> ProjectedBatchResourceMeasure {
        self.measure
    }
    /// Return the construction resource ceiling retained for every execution.
    ///
    /// Callers must intersect this ceiling before capturing each fresh
    /// execution deadline and cancellation owner.
    #[must_use]
    pub const fn resource_ceiling(&self) -> QueryExecutionResourceLimits {
        self.resource_ceiling
    }
    /// Return the semantic-schema brand.
    #[must_use]
    pub const fn semantic_fingerprint(
        &self,
    ) -> &type_bridge_contract::schema_fingerprint::SemanticSchemaFingerprint {
        self.brand.semantic()
    }
    /// Return the exact binding target brand.
    #[must_use]
    pub const fn binding_target(&self) -> type_bridge_contract::projection::BindingTarget {
        self.brand.target()
    }
    /// Return the binding-projection brand.
    #[must_use]
    pub const fn projection_fingerprint(
        &self,
    ) -> &type_bridge_contract::projection::BindingProjectionFingerprint {
        self.brand.projection()
    }

    /// Verify the retained package brand and model authority for reuse.
    pub fn validate_for(
        &self,
        installed: &InstalledRuntimeProjection,
    ) -> Result<(), SdkExecutionDiagnostic> {
        self.brand.validate(installed, type_path(&self.model))?;
        require_batch_model(installed, &self.model, self.operation).map(|_| ())
    }
}

/// One invocation policy captured before batch construction or allocation.
#[doc(hidden)]
#[derive(Debug)]
pub struct ProjectedBatchInvocationControl {
    limits: QueryExecutionResourceLimits,
    deadline: QueryExecutionDeadline,
    cancellation: AnswerCancellation,
    #[cfg(test)]
    reference_checks_until_cancel: AtomicUsize,
}

impl ProjectedBatchInvocationControl {
    /// Capture effective limits, one absolute deadline, and cancellation owner.
    #[must_use]
    pub fn capture(limits: QueryExecutionResourceLimits, cancellation: AnswerCancellation) -> Self {
        let limits = limits.effective();
        Self {
            limits,
            deadline: QueryExecutionDeadline::for_limits(limits),
            cancellation,
            #[cfg(test)]
            reference_checks_until_cancel: AtomicUsize::new(usize::MAX),
        }
    }

    pub(crate) fn from_parts(
        limits: QueryExecutionResourceLimits,
        deadline: QueryExecutionDeadline,
        cancellation: AnswerCancellation,
    ) -> Self {
        Self {
            limits,
            deadline,
            cancellation,
            #[cfg(test)]
            reference_checks_until_cancel: AtomicUsize::new(usize::MAX),
        }
    }

    /// Transfer an invocation to another shared executor without restarting its
    /// deadline or cloning its cancellation owner.
    #[doc(hidden)]
    #[must_use]
    pub fn into_parts(
        self,
    ) -> (
        QueryExecutionResourceLimits,
        QueryExecutionDeadline,
        AnswerCancellation,
    ) {
        (self.limits, self.deadline, self.cancellation)
    }

    /// Return the absolute deadline captured at terminal entry.
    #[must_use]
    pub const fn deadline(&self) -> QueryExecutionDeadline {
        self.deadline
    }

    /// Recheck this invocation's captured cancellation owner and deadline.
    ///
    /// Native bindings use this provider-free checkpoint before reserving a
    /// complete result handle, then pass this same control into the executor so
    /// allocation does not restart the absolute deadline.
    #[doc(hidden)]
    pub fn checkpoint(&self) -> Result<(), SdkExecutionDiagnostic> {
        self.check()
    }

    pub(crate) fn constrained_by(mut self, ceiling: Option<QueryExecutionResourceLimits>) -> Self {
        if let Some(ceiling) = ceiling {
            self.limits = self.limits.constrained_by(ceiling);
        }
        self
    }

    pub(crate) fn check(&self) -> Result<(), SdkExecutionDiagnostic> {
        if self.cancellation.is_cancelled() {
            return Err(SdkExecutionDiagnostic::data_operation_cancelled());
        }
        if self.deadline.is_expired() {
            return Err(SdkExecutionDiagnostic::data_operation_deadline_exceeded());
        }
        Ok(())
    }

    #[cfg(test)]
    fn cancel_after_reference_checks(&self, checks: usize) {
        self.reference_checks_until_cancel
            .store(checks, AtomicOrdering::Relaxed);
    }

    fn check_reference(&self) -> Result<(), SdkExecutionDiagnostic> {
        #[cfg(test)]
        {
            let remaining = self
                .reference_checks_until_cancel
                .load(AtomicOrdering::Relaxed);
            if remaining != usize::MAX {
                if remaining == 0 {
                    self.cancellation.cancel();
                } else {
                    self.reference_checks_until_cancel
                        .fetch_sub(1, AtomicOrdering::Relaxed);
                }
            }
        }
        self.check()
    }
}

/// A provider-free, control-checked invocation over one immutable batch.
#[doc(hidden)]
#[derive(Debug)]
pub struct PreparedProjectedBatchInvocation<'batch> {
    batch: &'batch ProjectedBatch,
    limits: QueryExecutionResourceLimits,
    deadline: QueryExecutionDeadline,
    cancellation: AnswerCancellation,
}

impl<'batch> PreparedProjectedBatchInvocation<'batch> {
    /// Validate cancellation, one absolute deadline, and all resource dimensions.
    pub fn try_new(
        installed: &InstalledRuntimeProjection,
        batch: &'batch ProjectedBatch,
        control: ProjectedBatchInvocationControl,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        batch.validate_for(installed)?;
        let ProjectedBatchInvocationControl {
            limits,
            deadline,
            cancellation,
            #[cfg(test)]
                reference_checks_until_cancel: _,
        } = control;
        let prepared = Self {
            batch,
            limits,
            deadline,
            cancellation,
        };
        if !batch.is_empty() {
            prepared.check_control()?;
            validate_limits(batch.measure, limits)?;
        }
        Ok(prepared)
    }

    // A canonical cut changes dispatch without restarting the captured control.
    pub(crate) fn into_control(self) -> ProjectedBatchInvocationControl {
        ProjectedBatchInvocationControl {
            limits: self.limits,
            deadline: self.deadline,
            cancellation: self.cancellation,
            #[cfg(test)]
            reference_checks_until_cancel: AtomicUsize::new(usize::MAX),
        }
    }

    /// Return the immutable batch.
    #[must_use]
    pub const fn batch(&self) -> &'batch ProjectedBatch {
        self.batch
    }
    /// Return the exact effective resource limits.
    #[must_use]
    pub const fn limits(&self) -> QueryExecutionResourceLimits {
        self.limits
    }
    /// Return the single captured absolute deadline.
    #[must_use]
    pub const fn deadline(&self) -> QueryExecutionDeadline {
        self.deadline
    }
    /// Return the shared cancellation owner.
    #[must_use]
    pub const fn cancellation(&self) -> &AnswerCancellation {
        &self.cancellation
    }

    /// Recheck the captured cancellation owner and absolute deadline.
    pub fn check_control(&self) -> Result<(), SdkExecutionDiagnostic> {
        if self.batch.is_empty() {
            return Ok(());
        }
        if self.cancellation.is_cancelled() {
            return Err(SdkExecutionDiagnostic::data_operation_cancelled());
        }
        if self.deadline.is_expired() {
            return Err(SdkExecutionDiagnostic::data_operation_deadline_exceeded());
        }
        Ok(())
    }
}

fn charge_create(
    model: &ModelProjection,
    measure: &mut ProjectedBatchResourceMeasure,
    create: &ProjectedCreate,
    ordinal: usize,
    control: Option<&ProjectedBatchInvocationControl>,
) -> Result<(), SdkExecutionDiagnostic> {
    measure.bytes = add(
        measure.bytes,
        usize_u64(create.resource_measure().bytes(), "bytes", ordinal)?,
        "bytes",
        ordinal,
    )?;
    for field in model.create().fields() {
        if let Some(control) = control {
            control.check()?;
        }
        let values = &create.fields()[field.token()];
        let count = usize_u64(values.len(), "attribute_values", ordinal)?;
        measure.attribute_values =
            add(measure.attribute_values, count, "attribute_values", ordinal)?;
        measure.collection_members = add(
            measure.collection_members,
            count,
            "collection_members",
            ordinal,
        )?;
    }
    for role_id in model.create().roles().keys() {
        if let Some(control) = control {
            control.check()?;
        }
        let references = &create.roles()[role_id];
        let count = usize_u64(references.len(), "role_players", ordinal)?;
        measure.graph_nodes = add(measure.graph_nodes, count, "graph_nodes", ordinal)?;
        measure.role_players = add(measure.role_players, count, "role_players", ordinal)?;
        measure.collection_members = add(
            measure.collection_members,
            count,
            "collection_members",
            ordinal,
        )?;
        for reference in references {
            if let Some(control) = control {
                control.check_reference()?;
            }
            let key_count = usize_u64(reference.keys().len(), "attribute_values", ordinal)?;
            measure.attribute_values = add(
                measure.attribute_values,
                key_count,
                "attribute_values",
                ordinal,
            )?;
            measure.collection_members = add(
                measure.collection_members,
                key_count,
                "collection_members",
                ordinal,
            )?;
        }
    }
    Ok(())
}

pub(crate) fn validate_filtered_replacement(
    installed: &InstalledRuntimeProjection,
    model: &TypeId,
    create: &ProjectedCreate,
    control: &ProjectedBatchInvocationControl,
) -> Result<(), SdkExecutionDiagnostic> {
    control.check()?;
    let projected = require_batch_model(installed, model, ProjectedBatchOperation::Update)?;
    validate_create_input(installed, model, ProjectedBatchOperation::Update, 0, create)?;
    let mut measure = ProjectedBatchResourceMeasure {
        items: 1,
        graph_nodes: 1,
        statements: 1,
        ..Default::default()
    };
    charge_create(projected, &mut measure, create, 0, Some(control))?;
    validate_limits(measure, control.limits)?;
    control.check()
}

fn require_batch_model<'a>(
    installed: &'a InstalledRuntimeProjection,
    type_id: &TypeId,
    operation: ProjectedBatchOperation,
) -> Result<&'a ModelProjection, SdkExecutionDiagnostic> {
    if !matches!(type_id.kind(), TypeKind::Entity | TypeKind::Relation) {
        return Err(diagnostic_at(
            ErrorCode::WRONG_MODEL_KIND,
            "Projected batches require an entity or relation model",
            type_path(type_id),
        ));
    }
    let model = installed
        .projection()
        .models()
        .get(type_id)
        .ok_or_else(|| {
            diagnostic_at(
                ErrorCode::MODEL_NOT_PROJECTED,
                "The batch model is absent from the installed runtime projection",
                type_path(type_id),
            )
        })?;
    if model.declaration().is_abstract() || !model.declaration().is_constructible() {
        return Err(diagnostic_at(
            ErrorCode::MODEL_NOT_CONSTRUCTIBLE,
            "Projected batches require a concrete constructible model",
            type_path(type_id),
        ));
    }
    if !matches!(operation, ProjectedBatchOperation::Delete) && !model.create().enabled() {
        return Err(diagnostic_at(
            ErrorCode::MODEL_NOT_CREATABLE,
            "The projected batch operation requires an enabled create facet",
            type_path(type_id),
        ));
    }
    Ok(model)
}

fn validate_row(
    installed: &InstalledRuntimeProjection,
    model: &TypeId,
    operation: ProjectedBatchOperation,
    ordinal: usize,
    row: &ProjectedBatchRow,
) -> Result<(), SdkExecutionDiagnostic> {
    let form_matches = matches!(
        (operation, row),
        (
            ProjectedBatchOperation::Insert | ProjectedBatchOperation::Put,
            ProjectedBatchRow::Create(_)
        ) | (
            ProjectedBatchOperation::Update,
            ProjectedBatchRow::Update { .. }
        ) | (
            ProjectedBatchOperation::Delete,
            ProjectedBatchRow::Delete { .. }
        )
    );
    if !form_matches {
        return Err(diagnostic_at(
            ErrorCode::BATCH_ROW_OPERATION_MISMATCH,
            "The batch row form does not match its operation",
            row_path(ordinal),
        ));
    }
    if let Some(create) = row_create(row) {
        validate_create_input(installed, model, operation, ordinal, create)?;
    }
    if let Some(iid) = row_iid(row)
        && !is_canonical_thing_iid(iid)
    {
        return Err(diagnostic_at(
            ErrorCode::NONCANONICAL_IID,
            "The batch target IID is not canonical TypeDB identity text",
            iid_path(ordinal),
        ));
    }
    Ok(())
}

fn validate_create_input(
    installed: &InstalledRuntimeProjection,
    model: &TypeId,
    operation: ProjectedBatchOperation,
    ordinal: usize,
    create: &ProjectedCreate,
) -> Result<(), SdkExecutionDiagnostic> {
    create
        .validate_for(installed)
        .map_err(|error| prefix_row(error, ordinal))?;
    if create.type_id() != model {
        return Err(diagnostic_at(
            ErrorCode::BATCH_ROW_MODEL_MISMATCH,
            "The batch row belongs to a different exact model",
            {
                let mut path = row_path(ordinal);
                path.push(SdkDiagnosticPathSegment::Type(create.type_id().clone()));
                path
            },
        ));
    }
    if model.kind() == TypeKind::Relation
        && !matches!(operation, ProjectedBatchOperation::Delete)
        && create.roles().values().all(Vec::is_empty)
    {
        let mut path = row_path(ordinal);
        path.push(SdkDiagnosticPathSegment::Type(model.clone()));
        return Err(diagnostic_at(
            ErrorCode::RELATION_REQUIRES_ROLE_PLAYER,
            "Projected relation writes require at least one final role player",
            path,
        ));
    }
    Ok(())
}

fn charge_row(
    model: &ModelProjection,
    measure: &mut ProjectedBatchResourceMeasure,
    row: &ProjectedBatchRow,
    ordinal: usize,
    control: Option<&ProjectedBatchInvocationControl>,
) -> Result<(), SdkExecutionDiagnostic> {
    measure.graph_nodes = add(measure.graph_nodes, 1, "graph_nodes", ordinal)?;
    if let Some(create) = row_create(row) {
        charge_create(model, measure, create, ordinal, control)?;
    }
    if let Some(iid) = row_iid(row) {
        measure.bytes = add(
            measure.bytes,
            usize_u64(iid.len(), "bytes", ordinal)?,
            "bytes",
            ordinal,
        )?;
    }
    Ok(())
}

fn check_control(
    control: Option<&ProjectedBatchInvocationControl>,
) -> Result<(), SdkExecutionDiagnostic> {
    control.map_or(Ok(()), ProjectedBatchInvocationControl::check)
}

fn reject_duplicate_targets(
    rows: &[ProjectedBatchRow],
    indices: &mut [usize],
) -> Result<(), SdkExecutionDiagnostic> {
    indices.sort_unstable_by(|&left, &right| {
        iid_cmp(
            row_iid(&rows[left]).expect("target index refers to IID row"),
            row_iid(&rows[right]).expect("target index refers to IID row"),
        )
        .then_with(|| left.cmp(&right))
    });
    let mut duplicate = None;
    for pair in indices.windows(2) {
        let [left, right] = pair else { continue };
        if row_iid(&rows[*left])
            .expect("target index refers to IID row")
            .eq_ignore_ascii_case(row_iid(&rows[*right]).expect("target index refers to IID row"))
        {
            retain_earliest_conflict(&mut duplicate, (*left, *right));
        }
    }
    duplicate.map_or(Ok(()), |(first, second)| {
        Err(conflict(
            ErrorCode::DUPLICATE_BATCH_TARGET,
            "The same exact IID appears more than once in the batch",
            iid_path(second),
            first,
        ))
    })
}

fn iid_cmp(left: &str, right: &str) -> Ordering {
    left.bytes()
        .map(|byte| byte.to_ascii_lowercase())
        .cmp(right.bytes().map(|byte| byte.to_ascii_lowercase()))
}

fn reject_duplicate_keys(
    model: &ModelProjection,
    rows: &[ProjectedBatchRow],
    indices: &mut [usize],
) -> Result<(), SdkExecutionDiagnostic> {
    let key_fields = model.reference_read().key_fields();
    if key_fields.is_empty() {
        return Ok(());
    }
    indices.sort_unstable_by(|&left, &right| {
        effective_key_cmp(
            key_fields,
            row_create(&rows[left]).expect("key index refers to create row"),
            row_create(&rows[right]).expect("key index refers to create row"),
        )
        .then_with(|| left.cmp(&right))
    });
    let mut duplicate = None;
    for pair in indices.windows(2) {
        let [left, right] = pair else { continue };
        let left_create = row_create(&rows[*left]).expect("key index refers to create row");
        let right_create = row_create(&rows[*right]).expect("key index refers to create row");
        if effective_keys_equal(key_fields, left_create, right_create) {
            retain_earliest_conflict(&mut duplicate, (*left, *right));
        }
    }
    duplicate.map_or(Ok(()), |(first, second)| {
        let mut path = row_path(second);
        path.push(SdkDiagnosticPathSegment::Field(key_fields[0].clone()));
        Err(conflict(
            ErrorCode::DUPLICATE_BATCH_KEY,
            "The same semantic effective key appears more than once in the batch",
            path,
            first,
        ))
    })
}

fn retain_earliest_conflict(candidate: &mut Option<(usize, usize)>, conflict: (usize, usize)) {
    let conflict = (conflict.0.min(conflict.1), conflict.0.max(conflict.1));
    if candidate.is_none_or(|current| (conflict.1, conflict.0) < (current.1, current.0)) {
        *candidate = Some(conflict);
    }
}

fn effective_key_cmp(
    key_fields: &[type_bridge_contract::schema::OwnsFactId],
    left: &ProjectedCreate,
    right: &ProjectedCreate,
) -> Ordering {
    for field in key_fields {
        let left = left.fields()[field][0].value();
        let right = right.fields()[field][0].value();
        let ordering = left
            .semantic_cmp_same_domain(right)
            .unwrap_or_else(|| left.cmp(right));
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    Ordering::Equal
}

fn effective_keys_equal(
    key_fields: &[type_bridge_contract::schema::OwnsFactId],
    left: &ProjectedCreate,
    right: &ProjectedCreate,
) -> bool {
    key_fields.iter().all(|field| {
        let left = left
            .fields()
            .get(field)
            .and_then(|values| values.first())
            .map(|value| value.value());
        let right = right
            .fields()
            .get(field)
            .and_then(|values| values.first())
            .map(|value| value.value());
        matches!((left, right), (Some(left), Some(right)) if semantic_equal(left, right))
    })
}

fn semantic_equal(left: &CanonicalValue, right: &CanonicalValue) -> bool {
    left == right || left.semantic_cmp_same_domain(right) == Some(Ordering::Equal)
}

fn validate_limits(
    measure: ProjectedBatchResourceMeasure,
    limits: QueryExecutionResourceLimits,
) -> Result<(), SdkExecutionDiagnostic> {
    let limits = limits.for_adapter_statements(measure.statements as usize);
    for (name, code, actual, ceiling) in [
        (
            "items",
            ErrorCode::BATCH_ITEM_LIMIT,
            measure.items,
            limits.items,
        ),
        (
            "bytes",
            type_bridge_contract::error_code::ErrorCode::REQUEST_BYTE_LIMIT,
            measure.bytes,
            limits.bytes,
        ),
        (
            "graph_nodes",
            ErrorCode::BATCH_GRAPH_NODE_LIMIT,
            measure.graph_nodes,
            limits.graph_nodes,
        ),
        (
            "attribute_values",
            ErrorCode::BATCH_ATTRIBUTE_VALUE_LIMIT,
            measure.attribute_values,
            limits.attribute_values,
        ),
        (
            "collection_members",
            ErrorCode::BATCH_COLLECTION_MEMBER_LIMIT,
            measure.collection_members,
            limits.collection_members,
        ),
        (
            "role_players",
            ErrorCode::BATCH_ROLE_PLAYER_LIMIT,
            measure.role_players,
            limits.role_players,
        ),
        (
            "statements",
            type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT,
            u64::from(measure.statements),
            u64::from(limits.statement_limit()),
        ),
    ] {
        if actual > ceiling {
            return Err(limit_failure(code, name, actual, ceiling));
        }
    }
    Ok(())
}

/// Forecast statements: one per canonical row chunk. A keyless put may
/// need more plans; the built program is charged before execution.
fn statement_forecast(rows: usize) -> u32 {
    u32::try_from(rows.div_ceil(type_bridge_contract::limits::MAX_INPUT_ROWS)).unwrap_or(u32::MAX)
}

fn reserved<T>(
    capacity: usize,
    site: ProjectedBatchReservationSite,
    probe: ProjectedBatchReservationProbe,
) -> Result<Vec<T>, SdkExecutionDiagnostic> {
    probe.check(site)?;
    let mut values = Vec::new();
    values
        .try_reserve_exact(capacity)
        .map_err(|_| allocation_failure(site))?;
    Ok(values)
}

fn reserved_nonempty<T>(
    capacity: usize,
    site: ProjectedBatchReservationSite,
    probe: ProjectedBatchReservationProbe,
) -> Result<Vec<T>, SdkExecutionDiagnostic> {
    if capacity == 0 {
        Ok(Vec::new())
    } else {
        reserved(capacity, site, probe)
    }
}

fn row_create(row: &ProjectedBatchRow) -> Option<&ProjectedCreate> {
    match row {
        ProjectedBatchRow::Create(create) => Some(create),
        ProjectedBatchRow::Update { replacement, .. } => Some(replacement),
        ProjectedBatchRow::Delete { .. } => None,
    }
}

fn row_iid(row: &ProjectedBatchRow) -> Option<&str> {
    match row {
        ProjectedBatchRow::Update { iid, .. } | ProjectedBatchRow::Delete { iid } => Some(iid),
        ProjectedBatchRow::Create(_) => None,
    }
}

fn add(
    current: u64,
    value: u64,
    dimension: &'static str,
    ordinal: usize,
) -> Result<u64, SdkExecutionDiagnostic> {
    current.checked_add(value).ok_or_else(|| {
        limit_failure_at_row(
            limit_code(dimension),
            dimension,
            u64::MAX,
            hard_ceiling(dimension),
            ordinal,
        )
    })
}

fn usize_u64(
    value: usize,
    dimension: &'static str,
    ordinal: usize,
) -> Result<u64, SdkExecutionDiagnostic> {
    u64::try_from(value).map_err(|_| {
        limit_failure_at_row(
            limit_code(dimension),
            dimension,
            u64::MAX,
            hard_ceiling(dimension),
            ordinal,
        )
    })
}

fn prefix_row(error: SdkExecutionDiagnostic, ordinal: usize) -> SdkExecutionDiagnostic {
    error
        .try_with_path_prefix(row_path(ordinal))
        .unwrap_or_else(|_| SdkExecutionDiagnostic::internal_failure())
}

fn row_path(index: usize) -> Vec<SdkDiagnosticPathSegment> {
    vec![
        SdkDiagnosticPathSegment::Argument(name("rows")),
        SdkDiagnosticPathSegment::Index(
            u64::try_from(index).expect("batch row count is bounded by DEFAULT_DIRECT_QUERY_ITEMS"),
        ),
    ]
}

fn iid_path(index: usize) -> Vec<SdkDiagnosticPathSegment> {
    let mut path = row_path(index);
    path.push(SdkDiagnosticPathSegment::Argument(name("iid")));
    path
}

fn type_path(type_id: &TypeId) -> Vec<SdkDiagnosticPathSegment> {
    vec![SdkDiagnosticPathSegment::Type(type_id.clone())]
}

fn diagnostic_at(
    code: ErrorCode,
    message: &'static str,
    path: Vec<SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    append_path(
        SdkExecutionDiagnostic::new(code, sdk_message(message)),
        path,
    )
}

fn conflict(
    code: ErrorCode,
    message: &'static str,
    path: Vec<SdkDiagnosticPathSegment>,
    first: usize,
) -> SdkExecutionDiagnostic {
    append_path(
        SdkExecutionDiagnostic::new(code, sdk_message(message)),
        path,
    )
    .try_with_detail(
        name("first_conflicting_index"),
        SdkDiagnosticDetailValue::Count(
            u64::try_from(first).expect("batch row count is bounded by DEFAULT_DIRECT_QUERY_ITEMS"),
        ),
    )
    .expect("batch conflict detail is bounded")
}

pub(crate) fn limit_failure(
    code: ErrorCode,
    dimension: &'static str,
    actual: u64,
    ceiling: u64,
) -> SdkExecutionDiagnostic {
    let path = vec![
        SdkDiagnosticPathSegment::Argument(name("limits")),
        SdkDiagnosticPathSegment::Argument(name(dimension)),
    ];
    let diagnostic = append_path(
        SdkExecutionDiagnostic::new(
            code,
            sdk_message("The projected batch exceeds a binding neutral execution limit"),
        ),
        path,
    );
    with_limit_details(diagnostic, dimension, actual, ceiling)
}

fn with_limit_details(
    diagnostic: SdkExecutionDiagnostic,
    dimension: &'static str,
    actual: u64,
    ceiling: u64,
) -> SdkExecutionDiagnostic {
    if type_bridge_contract::execution_limits::message(diagnostic.code().as_str()).is_some() {
        return type_bridge_contract::execution_limits::with_measurement(
            diagnostic,
            type_bridge_contract::execution_limits::scope::BATCH_INPUT,
            actual,
            ceiling,
        );
    }
    if dimension == "bytes" {
        diagnostic
            .try_with_detail(
                name("actual_bytes"),
                SdkDiagnosticDetailValue::ByteCount(actual),
            )
            .and_then(|diagnostic| {
                diagnostic.try_with_detail(
                    name("maximum_bytes"),
                    SdkDiagnosticDetailValue::ByteCount(ceiling),
                )
            })
            .expect("batch byte-limit details are bounded")
    } else {
        diagnostic
            .try_with_detail(name("actual"), SdkDiagnosticDetailValue::Count(actual))
            .and_then(|diagnostic| {
                diagnostic
                    .try_with_detail(name("maximum"), SdkDiagnosticDetailValue::Count(ceiling))
            })
            .expect("batch count-limit details are bounded")
    }
}

fn limit_failure_at_row(
    code: ErrorCode,
    dimension: &'static str,
    actual: u64,
    ceiling: u64,
    ordinal: usize,
) -> SdkExecutionDiagnostic {
    saturated_limit_failure(with_limit_details(
        append_path(
            SdkExecutionDiagnostic::new(
                code,
                sdk_message("The projected batch exceeds a binding neutral execution limit"),
            ),
            row_path(ordinal),
        ),
        dimension,
        actual,
        ceiling,
    ))
}

fn saturated_limit_failure(diagnostic: SdkExecutionDiagnostic) -> SdkExecutionDiagnostic {
    diagnostic
        .try_with_detail(
            name("actual_saturated"),
            SdkDiagnosticDetailValue::Boolean(true),
        )
        .expect("batch overflow detail is bounded")
}

fn limit_code(dimension: &'static str) -> ErrorCode {
    match dimension {
        "items" => ErrorCode::BATCH_ITEM_LIMIT,
        "bytes" => type_bridge_contract::error_code::ErrorCode::REQUEST_BYTE_LIMIT,
        "graph_nodes" => ErrorCode::BATCH_GRAPH_NODE_LIMIT,
        "attribute_values" => ErrorCode::BATCH_ATTRIBUTE_VALUE_LIMIT,
        "collection_members" => ErrorCode::BATCH_COLLECTION_MEMBER_LIMIT,
        "role_players" => ErrorCode::BATCH_ROLE_PLAYER_LIMIT,
        "statements" => type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT,
        _ => ErrorCode::BATCH_RESOURCE_LIMIT,
    }
}

fn validate_row_count(row_count: usize, item_ceiling: u64) -> Result<u64, SdkExecutionDiagnostic> {
    let item_count = match u64::try_from(row_count) {
        Ok(item_count) => item_count,
        Err(_) => {
            return Err(saturated_limit_failure(limit_failure(
                ErrorCode::BATCH_ITEM_LIMIT,
                "items",
                u64::MAX,
                item_ceiling,
            )));
        }
    };
    if item_count > item_ceiling {
        return Err(limit_failure(
            ErrorCode::BATCH_ITEM_LIMIT,
            "items",
            item_count,
            item_ceiling,
        ));
    }
    Ok(item_count)
}

fn hard_ceiling(dimension: &'static str) -> u64 {
    match dimension {
        "items" => DEFAULT_DIRECT_QUERY_ITEMS,
        "bytes" => DEFAULT_DIRECT_QUERY_BYTES,
        "graph_nodes" => DEFAULT_DIRECT_QUERY_GRAPH_NODES,
        "attribute_values" => DEFAULT_DIRECT_QUERY_ATTRIBUTE_VALUES,
        "collection_members" => DEFAULT_DIRECT_QUERY_COLLECTION_MEMBERS,
        "role_players" => DEFAULT_DIRECT_QUERY_ROLE_PLAYERS,
        "statements" => u64::from(DEFAULT_DIRECT_QUERY_STATEMENTS),
        _ => u64::MAX,
    }
}

fn allocation_failure(_site: ProjectedBatchReservationSite) -> SdkExecutionDiagnostic {
    append_path(
        SdkExecutionDiagnostic::new(
            ErrorCode::PROJECTED_BATCH_ALLOCATION_EXHAUSTED,
            sdk_message("The projected batch could not reserve bounded normalization storage"),
        ),
        [SdkDiagnosticPathSegment::Argument(name("rows"))],
    )
}

fn append_path(
    mut diagnostic: SdkExecutionDiagnostic,
    path: impl IntoIterator<Item = SdkDiagnosticPathSegment>,
) -> SdkExecutionDiagnostic {
    for segment in path {
        diagnostic = diagnostic
            .try_at(segment)
            .expect("batch diagnostic paths are bounded");
    }
    diagnostic
}

fn sdk_message(value: &'static str) -> SdkDiagnosticMessage {
    SdkDiagnosticMessage::new(value).expect("static batch message is valid")
}

fn name(value: &'static str) -> SdkDiagnosticName {
    SdkDiagnosticName::new(value).expect("static batch name is canonical")
}

#[cfg(test)]
mod tests {
    use super::*;
    use type_bridge_contract::error_code::ErrorCode;
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::id::{AttributeId, RoleId};
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig, ProjectionHandler};
    use type_bridge_contract::schema::{DocumentId, OwnsFactId};
    use type_bridge_contract::value::{CanonicalDouble, CanonicalString};
    use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

    use crate::projected_model::{ProjectedAttributeValue, ProjectedReference};

    fn installed() -> InstalledRuntimeProjection {
        let documents = SchemaDocumentSet::parse([(
            DocumentId::new("batch-reservation.yaml").unwrap(),
            r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
  note: { value: string }
entities:
  keyed:
    owns:
      identifier: { key: true }
  unkeyed:
    owns:
      note: { card: 1 }
relations:
  membership:
    owns:
      identifier: { key: true }
    relates:
      member: { card: { min: 0, max: 2 } }
plays:
  keyed:
    membership: [member]
"#,
        )])
        .unwrap();
        let resolved = resolve(
            &normalize_documents(&documents).unwrap(),
            &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
        )
        .unwrap();
        InstalledRuntimeProjection::try_new(
            project(
                &resolved,
                BindingTarget::Python,
                &ProjectionConfig::python(),
                &[ProjectionHandler::python_v1()],
                &[],
            )
            .unwrap(),
        )
        .unwrap()
    }

    fn create(
        installed: &InstalledRuntimeProjection,
        model_label: &str,
        attribute: &str,
    ) -> ProjectedCreate {
        let model = TypeId::new(TypeKind::Entity, model_label).unwrap();
        let attribute_id = TypeId::new(TypeKind::Attribute, attribute).unwrap();
        ProjectedCreate::try_new(
            installed,
            model.clone(),
            vec![(
                OwnsFactId::new(model, AttributeId::new(attribute).unwrap()).unwrap(),
                vec![
                    ProjectedAttributeValue::try_new(
                        installed,
                        attribute_id,
                        CanonicalValue::String(CanonicalString::new("value").unwrap()),
                    )
                    .unwrap(),
                ],
            )],
            vec![],
        )
        .unwrap()
    }

    fn relation_create(installed: &InstalledRuntimeProjection) -> ProjectedCreate {
        let keyed = TypeId::new(TypeKind::Entity, "keyed").unwrap();
        let membership = TypeId::new(TypeKind::Relation, "membership").unwrap();
        let key = OwnsFactId::new(keyed.clone(), AttributeId::new("identifier").unwrap()).unwrap();
        let references = ["0x10", "0x11"]
            .into_iter()
            .map(|iid| {
                ProjectedReference::try_new(
                    installed,
                    keyed.clone(),
                    Some(iid.into()),
                    vec![(key.clone(), {
                        ProjectedAttributeValue::try_new(
                            installed,
                            TypeId::new(TypeKind::Attribute, "identifier").unwrap(),
                            CanonicalValue::String(CanonicalString::new(iid).unwrap()),
                        )
                        .unwrap()
                    })],
                )
                .unwrap()
            })
            .collect();
        ProjectedCreate::try_new(
            installed,
            membership.clone(),
            vec![(
                OwnsFactId::new(membership, AttributeId::new("identifier").unwrap()).unwrap(),
                vec![
                    ProjectedAttributeValue::try_new(
                        installed,
                        TypeId::new(TypeKind::Attribute, "identifier").unwrap(),
                        CanonicalValue::String(CanonicalString::new("membership").unwrap()),
                    )
                    .unwrap(),
                ],
            )],
            vec![(RoleId::new("membership", "member").unwrap(), references)],
        )
        .unwrap()
    }

    #[test]
    fn semantic_key_comparison_equates_signed_double_zero() {
        let negative = CanonicalValue::Double(CanonicalDouble::new(-0.0).unwrap());
        let positive = CanonicalValue::Double(CanonicalDouble::new(0.0).unwrap());
        assert_ne!(negative, positive);
        assert!(semantic_equal(&negative, &positive));

        let values = [
            positive,
            CanonicalValue::Double(CanonicalDouble::new(1.0).unwrap()),
            negative,
        ];
        let mut indices = [0, 1, 2];
        indices.sort_unstable_by(|left, right| {
            values[*left]
                .semantic_cmp_same_domain(&values[*right])
                .unwrap()
                .then_with(|| left.cmp(right))
        });
        assert!(
            indices.windows(2).any(|pair| {
                semantic_equal(&values[pair[0]], &values[pair[1]]) && pair == [0, 2]
            })
        );
    }

    #[test]
    fn statement_forecast_counts_only_canonical_row_chunks() {
        let ceiling = type_bridge_contract::limits::MAX_INPUT_ROWS;
        for (rows, expected) in [(0, 0), (1, 1), (ceiling, 1), (ceiling + 1, 2)] {
            assert_eq!(statement_forecast(rows), expected);
        }
    }

    #[test]
    fn allocation_sites_are_private_and_publicly_indistinguishable() {
        let diagnostics = [
            ProjectedBatchReservationSite::Rows,
            ProjectedBatchReservationSite::Targets,
            ProjectedBatchReservationSite::Keys,
        ]
        .map(allocation_failure);
        assert!(diagnostics.windows(2).all(|pair| pair[0] == pair[1]));
        assert_eq!(
            diagnostics[0].path(),
            [SdkDiagnosticPathSegment::Argument(name("rows"))]
        );
        assert!(diagnostics[0].details().is_empty());
    }

    #[test]
    fn reservation_probe_fails_each_real_site_and_skips_zero_capacity() {
        let installed = installed();
        let keyed = TypeId::new(TypeKind::Entity, "keyed").unwrap();
        let unkeyed = TypeId::new(TypeKind::Entity, "unkeyed").unwrap();
        let cases = [
            (
                ProjectedBatchReservationSite::Rows,
                keyed.clone(),
                ProjectedBatchOperation::Insert,
                vec![ProjectedBatchRow::Create(create(
                    &installed,
                    "keyed",
                    "identifier",
                ))],
            ),
            (
                ProjectedBatchReservationSite::Keys,
                keyed.clone(),
                ProjectedBatchOperation::Insert,
                vec![ProjectedBatchRow::Create(create(
                    &installed,
                    "keyed",
                    "identifier",
                ))],
            ),
            (
                ProjectedBatchReservationSite::Targets,
                keyed.clone(),
                ProjectedBatchOperation::Delete,
                vec![ProjectedBatchRow::Delete { iid: "0x10".into() }],
            ),
        ];
        for (site, model, operation, rows) in cases {
            let error = ProjectedBatch::try_new_with_reservation_probe(
                &installed,
                model,
                operation,
                rows,
                ProjectedBatchReservationProbe::failing_at(site),
            )
            .unwrap_err();
            assert_eq!(
                error.code().as_str(),
                "projected_batch_allocation_exhausted"
            );
            assert_eq!(
                error.path(),
                [SdkDiagnosticPathSegment::Argument(name("rows"))]
            );
            assert!(error.details().is_empty());
        }

        ProjectedBatch::try_new_with_reservation_probe(
            &installed,
            keyed.clone(),
            ProjectedBatchOperation::Insert,
            vec![ProjectedBatchRow::Create(create(
                &installed,
                "keyed",
                "identifier",
            ))],
            ProjectedBatchReservationProbe::failing_at(ProjectedBatchReservationSite::Targets),
        )
        .unwrap();
        ProjectedBatch::try_new_with_reservation_probe(
            &installed,
            unkeyed,
            ProjectedBatchOperation::Insert,
            vec![ProjectedBatchRow::Create(create(
                &installed, "unkeyed", "note",
            ))],
            ProjectedBatchReservationProbe::failing_at(ProjectedBatchReservationSite::Keys),
        )
        .unwrap();
        for site in [
            ProjectedBatchReservationSite::Rows,
            ProjectedBatchReservationSite::Targets,
            ProjectedBatchReservationSite::Keys,
        ] {
            ProjectedBatch::try_new_with_reservation_probe(
                &installed,
                keyed.clone(),
                ProjectedBatchOperation::Delete,
                vec![],
                ProjectedBatchReservationProbe::failing_at(site),
            )
            .unwrap();
        }
    }

    #[test]
    fn controlled_construction_checks_policy_before_reservation() {
        let installed = installed();
        let keyed = TypeId::new(TypeKind::Entity, "keyed").unwrap();
        let row = || {
            vec![ProjectedBatchRow::Create(create(
                &installed,
                "keyed",
                "identifier",
            ))]
        };
        let cancelled = AnswerCancellation::default();
        cancelled.cancel();
        let cancelled_control = ProjectedBatchInvocationControl::capture(
            QueryExecutionResourceLimits::default(),
            cancelled,
        );
        let error = ProjectedBatch::try_new_for_invocation_with_reservation_probe(
            &installed,
            keyed.clone(),
            ProjectedBatchOperation::Insert,
            row(),
            &cancelled_control,
            ProjectedBatchReservationProbe::failing_at(ProjectedBatchReservationSite::Rows),
        )
        .unwrap_err();
        assert_eq!(error.code().as_str(), "provider_cancelled");

        let authority = ProjectedBatch::try_new_for_invocation_with_reservation_probe(
            &installed,
            TypeId::new(TypeKind::Attribute, "identifier").unwrap(),
            ProjectedBatchOperation::Delete,
            vec![ProjectedBatchRow::Delete { iid: "0x10".into() }],
            &cancelled_control,
            ProjectedBatchReservationProbe::failing_at(ProjectedBatchReservationSite::Rows),
        )
        .unwrap_err();
        assert_eq!(authority.code().as_str(), "wrong_model_kind");

        let mut expired = ProjectedBatchInvocationControl::capture(
            QueryExecutionResourceLimits::tightened(
                0,
                u64::MAX,
                u64::MAX,
                u64::MAX,
                u64::MAX,
                u64::MAX,
                u64::MAX,
                DEFAULT_DIRECT_QUERY_STATEMENTS,
            ),
            AnswerCancellation::default(),
        );
        expired.deadline = QueryExecutionDeadline::expired();
        let error = ProjectedBatch::try_new_for_invocation_with_reservation_probe(
            &installed,
            keyed.clone(),
            ProjectedBatchOperation::Insert,
            row(),
            &expired,
            ProjectedBatchReservationProbe::failing_at(ProjectedBatchReservationSite::Rows),
        )
        .unwrap_err();
        assert_eq!(error.code().as_str(), "transaction_deadline_exceeded");

        let zero_items = ProjectedBatchInvocationControl::capture(
            QueryExecutionResourceLimits::tightened(
                30_000,
                0,
                u64::MAX,
                u64::MAX,
                u64::MAX,
                u64::MAX,
                u64::MAX,
                DEFAULT_DIRECT_QUERY_STATEMENTS,
            ),
            AnswerCancellation::default(),
        );
        let error = ProjectedBatch::try_new_for_invocation_with_reservation_probe(
            &installed,
            keyed.clone(),
            ProjectedBatchOperation::Insert,
            row(),
            &zero_items,
            ProjectedBatchReservationProbe::failing_at(ProjectedBatchReservationSite::Rows),
        )
        .unwrap_err();
        assert_eq!(error.code().as_str(), "batch_item_limit");

        let cancelled = AnswerCancellation::default();
        cancelled.cancel();
        let empty_control = ProjectedBatchInvocationControl::capture(
            QueryExecutionResourceLimits::tightened(0, 0, 0, 0, 0, 0, 0, 0),
            cancelled,
        );
        ProjectedBatch::try_new_for_invocation_with_reservation_probe(
            &installed,
            keyed,
            ProjectedBatchOperation::Insert,
            vec![],
            &empty_control,
            ProjectedBatchReservationProbe::failing_at(ProjectedBatchReservationSite::Rows),
        )
        .unwrap();
    }

    #[test]
    fn controlled_construction_checks_each_reference_inside_one_row() {
        let installed = installed();
        let control = ProjectedBatchInvocationControl::capture(
            QueryExecutionResourceLimits::default(),
            AnswerCancellation::default(),
        );
        control.cancel_after_reference_checks(1);
        let error = ProjectedBatch::try_new_for_invocation(
            &installed,
            TypeId::new(TypeKind::Relation, "membership").unwrap(),
            ProjectedBatchOperation::Insert,
            vec![ProjectedBatchRow::Create(relation_create(&installed))],
            &control,
        )
        .unwrap_err();
        assert_eq!(error.code().as_str(), "provider_cancelled");
    }

    #[test]
    fn binding_budget_threads_control_through_each_reference_without_publishing_a_row() {
        let installed = installed();
        let control = ProjectedBatchInvocationControl::capture(
            QueryExecutionResourceLimits::default(),
            AnswerCancellation::default(),
        );
        control.cancel_after_reference_checks(1);
        let mut budget = ProjectedBatchBindingBudget::try_new_for_invocation(
            &installed,
            TypeId::new(TypeKind::Relation, "membership").unwrap(),
            ProjectedBatchOperation::Insert,
            &control,
        )
        .unwrap();
        let error = budget
            .try_add_row(
                &installed,
                &ProjectedBatchRow::Create(relation_create(&installed)),
            )
            .unwrap_err();
        assert_eq!(error.code().as_str(), "provider_cancelled");
        assert!(budget.is_empty());
        assert_eq!(
            budget.resource_measure(),
            ProjectedBatchResourceMeasure::default()
        );
    }

    #[test]
    fn owned_construction_control_captures_once_and_charges_atomically() {
        let installed = installed();
        let keyed = TypeId::new(TypeKind::Entity, "keyed").unwrap();
        let limits = QueryExecutionResourceLimits::tightened(
            30_000,
            1,
            u64::MAX,
            u64::MAX,
            u64::MAX,
            u64::MAX,
            u64::MAX,
            DEFAULT_DIRECT_QUERY_STATEMENTS,
        );
        let cancellation = AnswerCancellation::default();
        let mut control = ProjectedBatchConstructionControl::try_new(
            &installed,
            keyed,
            ProjectedBatchOperation::Insert,
            limits,
            &cancellation,
        )
        .unwrap();
        let captured_deadline = control.control.deadline().instant();
        assert_eq!(control.resource_ceiling(), limits.effective());
        control.checkpoint().unwrap();

        let first = ProjectedBatchRow::Create(create(&installed, "keyed", "identifier"));
        control.try_add_row(&installed, &first).unwrap();
        let accepted_measure = control.resource_measure();
        let error = control
            .try_add_row(
                &installed,
                &ProjectedBatchRow::Create(create(&installed, "keyed", "identifier")),
            )
            .unwrap_err();
        assert_eq!(error.code().as_str(), "batch_item_limit");
        assert_eq!(control.len(), 1);
        assert_eq!(control.resource_measure(), accepted_measure);
        assert_eq!(control.control.deadline().instant(), captured_deadline);

        cancellation.cancel();
        assert_eq!(
            control.checkpoint().unwrap_err().code().as_str(),
            "provider_cancelled"
        );
        assert_eq!(control.len(), 1);
        assert_eq!(control.resource_measure(), accepted_measure);
    }

    #[test]
    fn recoverable_finalization_never_drains_rows_on_failure() {
        let installed = installed();
        let keyed = TypeId::new(TypeKind::Entity, "keyed").unwrap();
        let cases = [
            (
                ProjectedBatchReservationSite::Rows,
                ProjectedBatchOperation::Insert,
                ProjectedBatchRow::Create(create(&installed, "keyed", "identifier")),
            ),
            (
                ProjectedBatchReservationSite::Keys,
                ProjectedBatchOperation::Insert,
                ProjectedBatchRow::Create(create(&installed, "keyed", "identifier")),
            ),
            (
                ProjectedBatchReservationSite::Targets,
                ProjectedBatchOperation::Delete,
                ProjectedBatchRow::Delete { iid: "0x10".into() },
            ),
        ];
        for (site, operation, row) in cases {
            let cancellation = AnswerCancellation::default();
            let mut control = ProjectedBatchConstructionControl::try_new(
                &installed,
                keyed.clone(),
                operation,
                QueryExecutionResourceLimits::default(),
                &cancellation,
            )
            .unwrap();
            control.try_add_row(&installed, &row).unwrap();
            let accepted_measure = control.resource_measure();
            let mut rows = vec![row];
            let expected = rows.clone();
            let retained_storage = rows.as_ptr();
            let retained_capacity = rows.capacity();
            let captured_deadline = control.control.deadline().instant();
            let retained_ceiling = control.resource_ceiling();
            let error = control
                .try_finalize_with_reservation_probe(
                    &installed,
                    &mut rows,
                    ProjectedBatchReservationProbe::failing_at(site),
                )
                .unwrap_err();
            assert_eq!(
                error.code().as_str(),
                "projected_batch_allocation_exhausted"
            );
            assert_eq!(rows, expected);
            assert_eq!(rows.as_ptr(), retained_storage);
            assert_eq!(rows.capacity(), retained_capacity);
            assert_eq!(control.len(), 1);
            assert_eq!(control.resource_measure(), accepted_measure);
            assert_eq!(control.control.deadline().instant(), captured_deadline);
            assert_eq!(control.resource_ceiling(), retained_ceiling);
        }

        let cancellation = AnswerCancellation::default();
        let mut duplicates = ProjectedBatchConstructionControl::try_new(
            &installed,
            keyed.clone(),
            ProjectedBatchOperation::Insert,
            QueryExecutionResourceLimits::default(),
            &cancellation,
        )
        .unwrap();
        let mut rows = vec![
            ProjectedBatchRow::Create(create(&installed, "keyed", "identifier")),
            ProjectedBatchRow::Create(create(&installed, "keyed", "identifier")),
        ];
        for row in &rows {
            duplicates.try_add_row(&installed, row).unwrap();
        }
        let expected = rows.clone();
        let retained_storage = rows.as_ptr();
        let retained_capacity = rows.capacity();
        let accepted_measure = duplicates.resource_measure();
        let captured_deadline = duplicates.control.deadline().instant();
        let retained_ceiling = duplicates.resource_ceiling();
        let error = duplicates.try_finalize(&installed, &mut rows).unwrap_err();
        assert_eq!(error.code().as_str(), "duplicate_batch_key");
        assert_eq!(rows, expected);
        assert_eq!(rows.as_ptr(), retained_storage);
        assert_eq!(rows.capacity(), retained_capacity);
        assert_eq!(duplicates.len(), 2);
        assert_eq!(duplicates.resource_measure(), accepted_measure);
        assert_eq!(duplicates.control.deadline().instant(), captured_deadline);
        assert_eq!(duplicates.resource_ceiling(), retained_ceiling);

        let cancellation = AnswerCancellation::default();
        let mut interrupted = ProjectedBatchConstructionControl::try_new(
            &installed,
            keyed,
            ProjectedBatchOperation::Delete,
            QueryExecutionResourceLimits::default(),
            &cancellation,
        )
        .unwrap();
        let mut rows = vec![ProjectedBatchRow::Delete { iid: "0x10".into() }];
        interrupted.try_add_row(&installed, &rows[0]).unwrap();
        let expected = rows.clone();
        let retained_storage = rows.as_ptr();
        let retained_capacity = rows.capacity();
        let accepted_measure = interrupted.resource_measure();
        let captured_deadline = interrupted.control.deadline().instant();
        cancellation.cancel();
        let error = interrupted.try_finalize(&installed, &mut rows).unwrap_err();
        assert_eq!(error.code().as_str(), "provider_cancelled");
        assert_eq!(rows, expected);
        assert_eq!(rows.as_ptr(), retained_storage);
        assert_eq!(rows.capacity(), retained_capacity);
        assert_eq!(interrupted.resource_measure(), accepted_measure);
        assert_eq!(interrupted.control.deadline().instant(), captured_deadline);

        let cancellation = AnswerCancellation::default();
        let mut expired = ProjectedBatchConstructionControl::try_new(
            &installed,
            TypeId::new(TypeKind::Entity, "keyed").unwrap(),
            ProjectedBatchOperation::Delete,
            QueryExecutionResourceLimits::default(),
            &cancellation,
        )
        .unwrap();
        let mut rows = vec![ProjectedBatchRow::Delete { iid: "0x10".into() }];
        expired.try_add_row(&installed, &rows[0]).unwrap();
        let expected = rows.clone();
        let retained_storage = rows.as_ptr();
        let retained_capacity = rows.capacity();
        let accepted_measure = expired.resource_measure();
        expired.control.deadline = QueryExecutionDeadline::expired();
        let captured_deadline = expired.control.deadline().instant();
        let error = expired.try_finalize(&installed, &mut rows).unwrap_err();
        assert_eq!(error.code().as_str(), "transaction_deadline_exceeded");
        assert_eq!(rows, expected);
        assert_eq!(rows.as_ptr(), retained_storage);
        assert_eq!(rows.capacity(), retained_capacity);
        assert_eq!(expired.resource_measure(), accepted_measure);
        assert_eq!(expired.control.deadline().instant(), captured_deadline);
    }

    #[test]
    fn successful_recoverable_finalization_drains_rows_and_retains_only_the_ceiling() {
        let installed = installed();
        let keyed = TypeId::new(TypeKind::Entity, "keyed").unwrap();
        let limits = QueryExecutionResourceLimits::tightened(
            30_000,
            1,
            u64::MAX,
            u64::MAX,
            u64::MAX,
            u64::MAX,
            u64::MAX,
            DEFAULT_DIRECT_QUERY_STATEMENTS,
        );
        let construction_cancellation = AnswerCancellation::default();
        let mut control = ProjectedBatchConstructionControl::try_new(
            &installed,
            keyed.clone(),
            ProjectedBatchOperation::Insert,
            limits,
            &construction_cancellation,
        )
        .unwrap();
        let row = ProjectedBatchRow::Create(create(&installed, "keyed", "identifier"));
        control.try_add_row(&installed, &row).unwrap();
        let expected_measure = control.resource_measure();
        let mut rows = vec![row.clone()];

        let batch = control.try_finalize(&installed, &mut rows).unwrap();
        assert!(rows.is_empty());
        assert_eq!(batch.model(), &keyed);
        assert_eq!(batch.operation(), ProjectedBatchOperation::Insert);
        assert_eq!(batch.resource_measure(), expected_measure);
        assert_eq!(batch.resource_ceiling(), limits.effective());
        assert_eq!(batch.row_at(0), Some((0, &row)));

        construction_cancellation.cancel();
        PreparedProjectedBatchInvocation::try_new(
            &installed,
            &batch,
            ProjectedBatchInvocationControl::capture(
                batch.resource_ceiling(),
                AnswerCancellation::default(),
            ),
        )
        .unwrap();
    }

    #[test]
    fn empty_recoverable_finalization_skips_construction_control() {
        let installed = installed();
        let cancellation = AnswerCancellation::default();
        cancellation.cancel();
        let limits = QueryExecutionResourceLimits::tightened(0, 0, 0, 0, 0, 0, 0, 0);
        let control = ProjectedBatchConstructionControl::try_new(
            &installed,
            TypeId::new(TypeKind::Entity, "keyed").unwrap(),
            ProjectedBatchOperation::Delete,
            limits,
            &cancellation,
        )
        .unwrap();
        assert!(control.is_empty());
        assert_eq!(
            control.checkpoint().unwrap_err().code().as_str(),
            "provider_cancelled"
        );
        let mut rows = Vec::new();
        let batch = control.try_finalize(&installed, &mut rows).unwrap();
        assert!(batch.is_empty());
        assert_eq!(batch.resource_ceiling(), limits.effective());
    }

    #[test]
    fn hard_item_cap_precedes_rows_reservation_probe() {
        let installed = installed();
        let rows = vec![
            ProjectedBatchRow::Delete { iid: "0x10".into() };
            usize::try_from(DEFAULT_DIRECT_QUERY_ITEMS).unwrap() + 1
        ];
        let error = ProjectedBatch::try_new_with_reservation_probe(
            &installed,
            TypeId::new(TypeKind::Entity, "keyed").unwrap(),
            ProjectedBatchOperation::Delete,
            rows,
            ProjectedBatchReservationProbe::failing_at(ProjectedBatchReservationSite::Rows),
        )
        .unwrap_err();
        assert_eq!(error.code().as_str(), "batch_item_limit");
    }

    #[test]
    fn checked_resource_overflow_is_row_attributed_and_truthful() {
        let error = add(u64::MAX, 1, "graph_nodes", 2).unwrap_err();
        assert_eq!(error.code().as_str(), "batch_graph_node_limit");
        assert_eq!(error.path(), row_path(2));
        assert_eq!(
            error.details().get(&name("actual")),
            Some(&SdkDiagnosticDetailValue::Count(u64::MAX))
        );
        assert_eq!(
            error.details().get(&name("maximum")),
            Some(&SdkDiagnosticDetailValue::Count(
                DEFAULT_DIRECT_QUERY_GRAPH_NODES
            ))
        );
        assert_eq!(
            error.details().get(&name("actual_saturated")),
            Some(&SdkDiagnosticDetailValue::Boolean(true))
        );
        assert_eq!(error.details().len(), 3);

        let items = saturated_limit_failure(limit_failure(
            ErrorCode::BATCH_ITEM_LIMIT,
            "items",
            u64::MAX,
            DEFAULT_DIRECT_QUERY_ITEMS,
        ));
        assert_eq!(
            items.path(),
            [
                SdkDiagnosticPathSegment::Argument(name("limits")),
                SdkDiagnosticPathSegment::Argument(name("items")),
            ]
        );
        assert_eq!(
            items.details().get(&name("actual")),
            Some(&SdkDiagnosticDetailValue::Count(u64::MAX))
        );
        assert_eq!(
            items.details().get(&name("maximum")),
            Some(&SdkDiagnosticDetailValue::Count(DEFAULT_DIRECT_QUERY_ITEMS))
        );
        assert_eq!(
            items.details().get(&name("actual_saturated")),
            Some(&SdkDiagnosticDetailValue::Boolean(true))
        );
        assert_eq!(items.details().len(), 3);
    }
}
