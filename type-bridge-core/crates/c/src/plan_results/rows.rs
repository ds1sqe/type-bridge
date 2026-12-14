//! Generic typed tuple cells over the shared scalar answer or published model proof.
use super::*;
use crate::abi::TypeBridgeFloatView;
use crate::staged_answers::PendingSource;
use std::ffi::{c_char, c_void};
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::query_remote::{RemoteValue, StagedAnswer};
use type_bridge_contract::value::ValueTypeTag;
use type_bridge_orm::match_request::PlanFetchCell;
use type_bridge_orm::step_program::{StepOutcome, StepProgram};

/// Owned rows result. Model and scalar views borrow this owner.
pub struct TypeBridgeRowsResult {
    pub(crate) state: Arc<RowsResultState>,
}
pub(crate) struct RowsResultState {
    package: Arc<SchemaPackageState>,
    models: Option<Arc<ModelResultState>>,
    /// The optional and collected model columns, each proved on its own.
    members: Vec<MemberColumn>,
    /// Where each column's cells come from.
    layout: Vec<ColumnLayout>,
    cells: Vec<Vec<Cell>>,
    columns: usize,
    retained_index: OnceLock<Result<RetainedRangeIndex, TypeBridgeStatus>>,
}
/// A column's cells: the row's own proof, or one of `members`.
#[derive(Clone, Copy)]
enum ColumnLayout {
    Own(type_bridge_contract::migration_assertion::BindingId),
    Optional(usize),
    Collect(usize),
}
/// An optional or collected column: its models and, per row, theirs.
struct MemberColumn {
    models: ModelResultState,
    rows: Vec<Vec<usize>>,
}
impl MemberColumn {
    fn new(
        source: &ModelSource<'_>,
        proof: &Arc<type_bridge_orm::match_request::OwnedPlanFetchResult>,
        column: &type_bridge_orm::match_request::ColumnModels,
        declared: &TypeId,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        let source = ModelSource {
            package: source.package,
            registry: source.registry,
            view_layouts: source.view_layouts,
            origin: source.origin.clone(),
            budget: source.budget,
        };
        Ok(Self {
            models: ModelResultState::column(source, Arc::clone(proof), column, declared.clone())?,
            rows: (0..proof.row_count())
                .map(|row| column.members(row).to_vec())
                .collect(),
        })
    }
    /// The view of this column's `member`-th model of `row`.
    ///
    /// # Safety
    /// `token` is null or a readable token.
    unsafe fn view(
        &self,
        package: &Arc<SchemaPackageState>,
        token: *const TypeBridgeProjectedTokenV1,
        row: usize,
        member: usize,
    ) -> Result<*const c_void, SdkExecutionDiagnostic> {
        let proved = *self
            .rows
            .get(row)
            .and_then(|members| members.get(member))
            .ok_or_else(|| {
                invalid(
                    ErrorCode::PLAN_ROW_OUT_OF_RANGE,
                    "The requested member is outside this cell",
                )
            })?;
        // SAFETY: forwarded token contract.
        unsafe { model_view(&self.models, package, token, proved, 0) }
    }
}
/// The view in `slot` of proof row `row`, if `token` is its declared model.
///
/// # Safety
/// `token` is null or a readable token.
unsafe fn model_view(
    models: &ModelResultState,
    package: &Arc<SchemaPackageState>,
    token: *const TypeBridgeProjectedTokenV1,
    row: usize,
    slot: usize,
) -> Result<*const c_void, SdkExecutionDiagnostic> {
    // SAFETY: forwarded token contract.
    let declared = unsafe { crate::projected_token::resolve_model_token(package, token) }?;
    let views = models.views.as_ref().ok_or_else(|| {
        invalid(
            ErrorCode::PLAN_CONTEXT_MISSING,
            "Borrowed model views require the generated package_plan_open constructor",
        )
    })?;
    if views.slot_model(slot) != Some(&declared) {
        return Err(invalid(
            ErrorCode::PLAN_CELL_MODEL_MISMATCH,
            "The selected model column has another declared model type",
        ));
    }
    views
        .row_slot(row, slot)
        .map(|view| view.as_ptr().cast())
        .ok_or_else(SdkExecutionDiagnostic::internal_failure)
}
/// Model views (including collections) live in their own proofs.
enum Cell {
    Models,
    Scalar(ValueTypeTag, Scalar),
    Absent,
}
impl Cell {
    fn scalar(value: &CanonicalValue) -> Result<Self, SdkExecutionDiagnostic> {
        Ok(Self::Scalar(value.value_type(), Scalar::new(value)?))
    }
    fn from_remote(
        cell: &RemoteValue,
        domain: Option<ValueTypeTag>,
        optional: bool,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        match cell {
            RemoteValue::Value { value } | RemoteValue::Attribute { value, .. }
                if domain.is_none_or(|expected| expected == value.value_type()) =>
            {
                Self::scalar(value)
            }
            RemoteValue::Absent if optional => Ok(Self::Absent),
            _ => Err(invalid(
                ErrorCode::QUERY_REMOTE_ANSWER_KIND,
                "The scalar cell does not match its selected column",
            )),
        }
    }
}
fn cell_kind() -> SdkExecutionDiagnostic {
    invalid(
        ErrorCode::PLAN_CELL_KIND_MISMATCH,
        "The selected cell does not have the requested model or scalar domain",
    )
}
impl RowsResultState {
    fn build(pending: &AuthoredPending) -> Result<Self, SdkExecutionDiagnostic> {
        let mut layout = Vec::new();
        let (models, cells, columns) = match &pending.answers {
            AuthoredAnswers::Models(_) => {
                let models = pending.model_result()?;
                let proof = &models.proof;
                let cells = (0..proof.row_count())
                    .map(|row| {
                        proof
                            .columns()
                            .iter()
                            .map(|binding| match proof.cell(row, *binding) {
                                Some(PlanFetchCell::Scalar(value)) => Cell::scalar(value),
                                Some(PlanFetchCell::Model { .. }) => Ok(Cell::Models),
                                None => Err(SdkExecutionDiagnostic::internal_failure()),
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let columns = proof.columns().len();
                layout = proof
                    .columns()
                    .iter()
                    .copied()
                    .map(ColumnLayout::Own)
                    .collect();
                (Some(models), cells, columns)
            }
            AuthoredAnswers::Raw(_) => {
                let answer = pending
                    .answer()
                    .map_err(|error| crate::staged::pending_diagnostic(&error))?;
                let plan = pending.selection_plan();
                let type_bridge_contract::query_plan::QueryOutput::Rows { columns } = plan.output()
                else {
                    return Err(SdkExecutionDiagnostic::internal_failure());
                };
                let cells = answer
                    .scalar_rows(plan)
                    .map_err(|error| {
                        crate::staged::contract_error(
                            &error,
                            "The scalar rows do not match the selected columns",
                        )
                    })?
                    .iter()
                    .map(|row| row.iter().map(Cell::scalar).collect::<Result<Vec<_>, _>>())
                    .collect::<Result<Vec<_>, _>>()?;
                (None, cells, columns.len())
            }
        };
        Ok(Self {
            package: Arc::clone(&pending.source.package),
            models,
            members: Vec::new(),
            layout,
            cells,
            columns,
            retained_index: OnceLock::new(),
        })
    }
    /// The rows of a committed step outcome. A count or existence answer is
    /// one row of one integer or boolean cell. Only scalar rows need the
    /// statement's last plan to decode their values.
    pub(crate) fn from_step(
        source: ModelSource<'_>,
        program: &StepProgram,
        outcome: StepOutcome,
    ) -> Result<Self, SdkExecutionDiagnostic> {
        use type_bridge_contract::query_steps::{ResultColumn, StepResult};
        let package = Arc::clone(source.package);
        let (mut members, mut layout) = (Vec::new(), Vec::new());
        let one = |value: CanonicalValue| -> Result<_, SdkExecutionDiagnostic> {
            Ok((None, vec![vec![Cell::scalar(&value)?]], 1))
        };
        let (models, cells, columns) = match outcome {
            StepOutcome::Count(count) => one(CanonicalValue::Long(
                i64::try_from(count).unwrap_or(i64::MAX),
            ))?,
            StepOutcome::Exists(exists) => one(CanonicalValue::Boolean(exists))?,
            StepOutcome::Values(answer) => {
                let plan = program
                    .plans()
                    .last()
                    .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                let type_bridge_contract::query_plan::QueryOutput::Rows { columns } = plan.output()
                else {
                    return Err(SdkExecutionDiagnostic::internal_failure());
                };
                let StagedAnswer::Rows { rows } = answer.to_staged(plan).map_err(|error| {
                    crate::staged::contract_error(&error, "The scalar rows cannot be decoded")
                })?
                else {
                    return Err(SdkExecutionDiagnostic::internal_failure());
                };
                let cells = rows
                    .iter()
                    .map(|row| {
                        row.iter()
                            .zip(columns)
                            .map(|(cell, binding)| {
                                Cell::from_remote(
                                    cell,
                                    plan.scalar_value_type(*binding),
                                    plan.output_is_optional(*binding),
                                )
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                (None, cells, columns.len())
            }
            StepOutcome::Models(proof) => {
                let shapes = match program.result() {
                    StepResult::Rows(shapes)
                    | StepResult::Optional(shapes)
                    | StepResult::One(shapes) => shapes,
                    _ => return Err(SdkExecutionDiagnostic::internal_failure()),
                };
                // The proof's own columns, in order, then each optional and
                // collected column from its own proof, as `step_rows` reads them.
                let mut own = proof.columns().iter().copied();
                let mut collections = proof.collections().iter();
                let mut declared = BTreeMap::new();
                for shape in shapes {
                    let column = match shape {
                        ResultColumn::Collect { type_id } => {
                            let column = collections
                                .next()
                                .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                            members.push(MemberColumn::new(&source, &proof, column, type_id)?);
                            ColumnLayout::Collect(members.len() - 1)
                        }
                        ResultColumn::Model {
                            type_id,
                            optional: true,
                        } => {
                            let binding = own
                                .next()
                                .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                            let column = proof
                                .optionals()
                                .iter()
                                .find(|column| column.binding() == binding)
                                .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                            members.push(MemberColumn::new(&source, &proof, column, type_id)?);
                            ColumnLayout::Optional(members.len() - 1)
                        }
                        ResultColumn::Model { type_id, .. } => {
                            let binding = own
                                .next()
                                .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
                            declared.insert(binding, type_id.clone());
                            ColumnLayout::Own(binding)
                        }
                        ResultColumn::Value { .. } => ColumnLayout::Own(
                            own.next()
                                .ok_or_else(SdkExecutionDiagnostic::internal_failure)?,
                        ),
                    };
                    layout.push(column);
                }
                let cells = (0..proof.row_count())
                    .map(|row| {
                        layout
                            .iter()
                            .zip(shapes)
                            .map(|(column, shape)| match column {
                                ColumnLayout::Own(binding) => match proof.cell(row, *binding) {
                                    Some(PlanFetchCell::Scalar(value)) => Cell::scalar(value),
                                    Some(PlanFetchCell::Model { .. }) => Ok(Cell::Models),
                                    None if matches!(
                                        shape,
                                        ResultColumn::Value { optional: true }
                                    ) =>
                                    {
                                        Ok(Cell::Absent)
                                    }
                                    None => Err(SdkExecutionDiagnostic::internal_failure()),
                                },
                                ColumnLayout::Optional(member)
                                    if members
                                        .get(*member)
                                        .and_then(|column| column.rows.get(row))
                                        .ok_or_else(SdkExecutionDiagnostic::internal_failure)?
                                        .is_empty() =>
                                {
                                    Ok(Cell::Absent)
                                }
                                ColumnLayout::Optional(_) | ColumnLayout::Collect(_) => {
                                    Ok(Cell::Models)
                                }
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let columns = layout.len();
                // Tuple order can differ from the model slots in the hydration proof.
                let declared = proof
                    .model_bindings()
                    .iter()
                    .map(|binding| {
                        declared
                            .remove(binding)
                            .ok_or_else(SdkExecutionDiagnostic::internal_failure)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let models = ModelResultState::build(source, proof, &declared, None)?;
                (Some(Arc::new(models)), cells, columns)
            }
        };
        Ok(Self {
            package,
            models,
            members,
            layout,
            cells,
            columns,
            retained_index: OnceLock::new(),
        })
    }
    pub(crate) fn fence(&self, outputs: &DirectOutputPreflight) -> Result<(), TypeBridgeStatus> {
        outputs.check_package_borrowed_ranges(&self.package)?;
        if let Some(models) = &self.models {
            models.fence(outputs)?;
        }
        for member in &self.members {
            member.models.fence(outputs)?;
        }
        self.retained_index
            .get_or_init(|| {
                RetainedRangeIndex::collect(|collector| {
                    for cell in self.cells.iter().flatten() {
                        if let Cell::Scalar(_, value) = cell {
                            value.fence(collector)?;
                        }
                    }
                    Ok(())
                })
            })
            .as_ref()
            .map_err(|status| *status)?
            .check(outputs)
    }
    fn cell(&self, row: usize, column: usize) -> Result<&Cell, SdkExecutionDiagnostic> {
        let row = self.cells.get(row).ok_or_else(|| {
            invalid(
                ErrorCode::PLAN_ROW_OUT_OF_RANGE,
                "The requested row is outside this result",
            )
        })?;
        if column >= self.columns {
            return Err(invalid(
                ErrorCode::PLAN_COLUMN_OUT_OF_RANGE,
                "The requested column is outside this result",
            ));
        }
        row.get(column)
            .ok_or_else(SdkExecutionDiagnostic::internal_failure)
    }
    fn scalar(
        &self,
        row: usize,
        column: usize,
        domain: ValueTypeTag,
    ) -> Result<&Scalar, SdkExecutionDiagnostic> {
        match self.cell(row, column)? {
            Cell::Scalar(actual, value) if *actual == domain => Ok(value),
            Cell::Absent => Err(invalid(
                ErrorCode::PLAN_CELL_KIND_MISMATCH,
                "The selected cell is absent",
            )),
            _ => Err(cell_kind()),
        }
    }
}

/// Publish a typed rows owner after successful commit. Repeated snapshots share its cache.
/// # Safety
/// Pending is live. Both writable, possibly unaligned owner slots are disjoint from inputs.
#[cfg_attr(feature = "legacy-v2", unsafe(no_mangle))]
pub unsafe extern "C" fn type_bridge_rows_pending_result(
    pending: *const TypeBridgePending,
    output: *mut *mut TypeBridgeRowsResult,
    diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    let mut tag = None;
    let inputs = |outputs: &DirectOutputPreflight| {
        // SAFETY: a nonnull input borrows a live cursor.
        tag = unsafe {
            crate::staged_answers::check_cursor_ranges(
                outputs,
                pending.cast(),
                size_of::<TypeBridgePending>(),
            )
        }?;
        Ok(())
    };
    // SAFETY: every input and retained range is checked before clearing either owner slot.
    if let Err(status) = unsafe { prepare_handle_outputs(output, diagnostics, inputs) } {
        return status;
    }
    if tag != Some(crate::staged_answers::PENDING_TAG) {
        return TypeBridgeStatus::InvalidArgument;
    }
    guarded(|| {
        // SAFETY: the actual complete pending cursor was fenced above.
        let PendingSource::Authored(pending) = &unsafe { &*pending }.state.pending else {
            return TypeBridgeStatus::InvalidArgument;
        };
        if !pending.source.rows {
            return return_execution_error(
                invalid(
                    ErrorCode::PLAN_RESULT_NOT_ROWS,
                    "This terminal does not select tuple rows",
                ),
                diagnostics,
            );
        }
        if let Err(error) = pending.answer() {
            let status = crate::staged::answer_status(&error);
            let _ = return_execution_error(crate::staged::pending_diagnostic(&error), diagnostics);
            return status;
        }
        let state = match pending
            .rows_result
            .get_or_init(|| RowsResultState::build(pending).map(Arc::new))
            .clone()
        {
            Ok(state) => state,
            Err(error) => return return_execution_error(error, diagnostics),
        };
        let handle = match crate::allocation::try_box(
            crate::allocation::AllocationSite::PlanRowsResultHandle,
            TypeBridgeRowsResult { state },
        ) {
            Ok(handle) => handle,
            Err(_) => {
                return return_execution_error(
                    crate::allocation::allocation_exhausted(),
                    diagnostics,
                );
            }
        };
        // SAFETY: the writable owner slot was fenced and initialized above.
        unsafe { output.write_unaligned(Box::into_raw(handle)) };
        TypeBridgeStatus::Ok
    })
}
/// Free a rows owner, invalidating every borrowed string and model view from it.
/// # Safety
/// Slot is writable and owns null or a rows result returned by this library.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_rows_result_free(result: *mut *mut TypeBridgeRowsResult) {
    // SAFETY: forwarded owner-slot contract.
    unsafe { crate::staged::free_slot(result) }
}

unsafe fn read<T: Copy>(
    result: *const TypeBridgeRowsResult,
    token: *const TypeBridgeProjectedTokenV1,
    output: *mut T,
    empty: T,
    diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
    value: impl FnOnce(&RowsResultState) -> Result<T, SdkExecutionDiagnostic>,
) -> TypeBridgeStatus {
    guarded(|| {
        let outputs = match direct_output_preflight(&[
            (output.cast(), size_of::<T>()),
            (
                diagnostics.cast(),
                size_of::<*mut TypeBridgeExecutionDiagnostics>(),
            ),
        ]) {
            Ok(outputs) => outputs,
            Err(status) => return status,
        };
        if !result.is_null() {
            if let Err(status) =
                outputs.check_bytes(result.cast(), size_of::<TypeBridgeRowsResult>())
            {
                return status;
            }
            // SAFETY: the live result's complete outer object was fenced above.
            if let Err(status) = unsafe { &*result }.state.fence(&outputs) {
                return status;
            }
        }
        if !token.is_null()
            && let Err(status) =
                outputs.check_bytes(token.cast(), size_of::<TypeBridgeProjectedTokenV1>())
        {
            return status;
        }
        // SAFETY: every nonnull writable output is disjoint from inputs and other outputs.
        unsafe {
            if !output.is_null() {
                output.write_unaligned(empty);
            }
            if !diagnostics.is_null() {
                diagnostics.write_unaligned(ptr::null_mut());
            }
        }
        if result.is_null() || output.is_null() || diagnostics.is_null() {
            return TypeBridgeStatus::InvalidArgument;
        }
        // SAFETY: a complete live result is borrowed throughout the read.
        match value(&unsafe { &*result }.state) {
            Ok(value) => {
                unsafe { output.write_unaligned(value) };
                TypeBridgeStatus::Ok
            }
            Err(error) => return_execution_error(error, diagnostics),
        }
    })
}
macro_rules! count {
    ($function:ident, $value:expr) => {
        /// Read tuple dimensions without exposing unvalidated data.
        /// # Safety
        /// Result is live; output and diagnostics are writable and disjoint from inputs.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $function(
            result: *const TypeBridgeRowsResult,
            output: *mut usize,
            diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
        ) -> TypeBridgeStatus {
            // SAFETY: forwarded result/output contract.
            unsafe {
                read(result, ptr::null(), output, 0, diagnostics, |state| {
                    Ok(($value)(state))
                })
            }
        }
    };
}
count!(type_bridge_rows_result_count, |state: &RowsResultState| {
    state.cells.len()
});
count!(
    type_bridge_rows_result_column_count,
    |state: &RowsResultState| state.columns
);
/// Read whether a value or optional model is absent from this row.
/// # Safety
/// Result is live and the writable outputs are disjoint from each other and the result.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_rows_result_absent(
    result: *const TypeBridgeRowsResult,
    row: usize,
    column: usize,
    output: *mut bool,
    diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded result/output contract.
    unsafe {
        read(result, ptr::null(), output, false, diagnostics, |state| {
            Ok(matches!(state.cell(row, column)?, Cell::Absent))
        })
    }
}
macro_rules! numeric {
    ($function:ident, $ty:ty, $empty:expr, $domain:ident, $variant:ident) => {
        /// Read one scalar cell, refusing another kind/domain or an out-of-range position.
        /// # Safety
        /// Result is live; output and diagnostics are writable and disjoint from inputs.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $function(
            result: *const TypeBridgeRowsResult,
            row: usize,
            column: usize,
            output: *mut $ty,
            diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
        ) -> TypeBridgeStatus {
            // SAFETY: forwarded result/output contract.
            unsafe {
                read(result, ptr::null(), output, $empty, diagnostics, |state| {
                    let Scalar::$variant(value) =
                        state.scalar(row, column, ValueTypeTag::$domain)?
                    else {
                        return Err(SdkExecutionDiagnostic::internal_failure());
                    };
                    Ok(*value)
                })
            }
        }
    };
}
numeric!(type_bridge_rows_result_integer_64, i64, 0, Long, Long);
numeric!(type_bridge_rows_result_double_64, f64, 0.0, Double, Double);
numeric!(type_bridge_rows_result_bool, bool, false, Boolean, Boolean);
macro_rules! text {
    ($function:ident, $domain:ident) => {
        /// Borrow canonical NUL-terminated scalar text, refusing another kind/domain.
        /// # Safety
        /// Result is live; output and diagnostics are writable and disjoint from inputs.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $function(
            result: *const TypeBridgeRowsResult,
            row: usize,
            column: usize,
            output: *mut *const c_char,
            diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
        ) -> TypeBridgeStatus {
            // SAFETY: forwarded result/output contract.
            unsafe {
                read(
                    result,
                    ptr::null(),
                    output,
                    ptr::null(),
                    diagnostics,
                    |state| {
                        let Scalar::Text(value) =
                            state.scalar(row, column, ValueTypeTag::$domain)?
                        else {
                            return Err(SdkExecutionDiagnostic::internal_failure());
                        };
                        Ok(value.as_ptr())
                    },
                )
            }
        }
    };
}
text!(type_bridge_rows_result_string, String);
text!(type_bridge_rows_result_date, Date);
text!(type_bridge_rows_result_datetime, DateTime);
text!(type_bridge_rows_result_datetime_tz, DateTimeTz);
text!(type_bridge_rows_result_decimal, Decimal);
text!(type_bridge_rows_result_duration, Duration);

/// Borrow a vector cell's floats under this result owner, refusing another
/// kind or domain.
/// # Safety
/// Result is live; output and diagnostics are writable and disjoint from inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_rows_result_vector(
    result: *const TypeBridgeRowsResult,
    row: usize,
    column: usize,
    output: *mut TypeBridgeFloatView,
    diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded result/output contract.
    unsafe {
        read(
            result,
            ptr::null(),
            output,
            TypeBridgeFloatView::EMPTY,
            diagnostics,
            |state| match state.cell(row, column)? {
                Cell::Scalar(ValueTypeTag::Vector { .. }, Scalar::Vector(elements)) => {
                    Ok(TypeBridgeFloatView {
                        data: elements.as_ptr(),
                        length: elements.len(),
                    })
                }
                Cell::Absent => Err(invalid(
                    ErrorCode::PLAN_CELL_KIND_MISMATCH,
                    "The selected cell is absent",
                )),
                _ => Err(cell_kind()),
            },
        )
    }
}

/// Borrow a generated model view from a tuple cell under this result owner.
/// # Safety
/// Result/token are live; output and diagnostics are writable and disjoint from inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_rows_result_model_view(
    result: *const TypeBridgeRowsResult,
    row: usize,
    column: usize,
    token: *const TypeBridgeProjectedTokenV1,
    output: *mut *const c_void,
    diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded result/token/output contract.
    unsafe {
        read(result, token, output, ptr::null(), diagnostics, |state| {
            let cell = state.cell(row, column)?;
            if matches!(cell, Cell::Scalar(..)) {
                return Err(cell_kind());
            }
            match state.layout.get(column).copied() {
                // An optional model absent from this row is a null view.
                Some(ColumnLayout::Optional(_)) if matches!(cell, Cell::Absent) => Ok(ptr::null()),
                Some(ColumnLayout::Optional(member)) => state
                    .members
                    .get(member)
                    .ok_or_else(SdkExecutionDiagnostic::internal_failure)?
                    .view(&state.package, token, row, 0),
                Some(ColumnLayout::Own(binding)) => {
                    let models = state.models.as_ref().ok_or_else(cell_kind)?;
                    let Some(PlanFetchCell::Model { row, slot }) = models.proof.cell(row, binding)
                    else {
                        return Err(cell_kind());
                    };
                    model_view(models, &state.package, token, row, slot)
                }
                Some(ColumnLayout::Collect(_)) | None => Err(cell_kind()),
            }
        })
    }
}

impl RowsResultState {
    /// The collected column `column` of `row`.
    fn collected(
        &self,
        row: usize,
        column: usize,
    ) -> Result<(&MemberColumn, usize), SdkExecutionDiagnostic> {
        self.cell(row, column)?;
        let Some(ColumnLayout::Collect(member)) = self.layout.get(column).copied() else {
            return Err(cell_kind());
        };
        let member = self
            .members
            .get(member)
            .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
        let count = member
            .rows
            .get(row)
            .map(Vec::len)
            .ok_or_else(SdkExecutionDiagnostic::internal_failure)?;
        Ok((member, count))
    }
}

/// The number of models a collected cell holds (zero when none matches
/// the row).
/// # Safety
/// Result is live; output and diagnostics are writable and disjoint from inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_rows_result_collect_count(
    result: *const TypeBridgeRowsResult,
    row: usize,
    column: usize,
    output: *mut usize,
    diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded result/output contract.
    unsafe {
        read(result, ptr::null(), output, 0, diagnostics, |state| {
            state.collected(row, column).map(|(_, count)| count)
        })
    }
}

/// Borrow the generated view of a collected cell's `index`-th model, in IID
/// order, under this result owner.
/// # Safety
/// Result/token are live; output and diagnostics are writable and disjoint from inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_rows_result_collect_view(
    result: *const TypeBridgeRowsResult,
    row: usize,
    column: usize,
    index: usize,
    token: *const TypeBridgeProjectedTokenV1,
    output: *mut *const c_void,
    diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded result/token/output contract.
    unsafe {
        read(result, token, output, ptr::null(), diagnostics, |state| {
            let (member, _) = state.collected(row, column)?;
            member.view(&state.package, token, row, index)
        })
    }
}

/// The read model behind `view`, a model view of this result (given by
/// `model_view` or `collect_view`) for the model `token` names.
fn thing_at_view(
    state: &RowsResultState,
    token: *const TypeBridgeProjectedTokenV1,
    view: *const c_void,
) -> Result<&ProjectedThing, SdkExecutionDiagnostic> {
    // SAFETY: `read` fenced the token before this runs.
    let declared = unsafe { crate::projected_token::resolve_model_token(&state.package, token) }?;
    let (column, thing) = state
        .models
        .iter()
        .map(|models| &**models)
        .chain(state.members.iter().map(|member| &member.models))
        .find_map(|models| models.thing_at_view(view))
        .ok_or_else(|| {
            invalid(
                ErrorCode::PLAN_ROW_OUT_OF_RANGE,
                "The view is not a model view of this result",
            )
        })?;
    if column != &declared {
        return Err(invalid(
            ErrorCode::PLAN_CELL_MODEL_MISMATCH,
            "The selected model column has another declared model type",
        ));
    }
    Ok(thing)
}

/// Owned bytes for a caller, closed with `type_bridge_canonical_bytes_close`.
fn owned_bytes(
    bytes: Vec<u8>,
) -> Result<*mut crate::canonical_archive::TypeBridgeCanonicalBytes, SdkExecutionDiagnostic> {
    crate::allocation::try_box(
        crate::allocation::AllocationSite::CanonicalBytesHandle,
        crate::canonical_archive::TypeBridgeCanonicalBytes { bytes },
    )
    .map(Box::into_raw)
    .map_err(|_| crate::allocation::allocation_exhausted())
}

/// Print the read model behind `view` (given by `model_view` or
/// `collect_view` of this result for `token`) as TypeDB's `fetch { $x.* }`
/// prints it, through the core dumper, into owned UTF-8 bytes.
/// # Safety
/// Result/token are live; output and diagnostics are writable and disjoint from inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_rows_result_view_json(
    result: *const TypeBridgeRowsResult,
    token: *const TypeBridgeProjectedTokenV1,
    view: *const c_void,
    output: *mut *mut crate::canonical_archive::TypeBridgeCanonicalBytes,
    diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded result/token/output contract; `view` is only compared.
    unsafe {
        read(
            result,
            token,
            output,
            ptr::null_mut(),
            diagnostics,
            |state| {
                let thing = thing_at_view(state, token, view)?;
                owned_bytes(
                    thing
                        .to_json(&state.package.installed_projection)?
                        .into_bytes(),
                )
            },
        )
    }
}

/// Encode the read model behind `view` (as for `view_json`) as its canonical
/// snapshot record, the bytes `canonical_record_encode_snapshot_v1` gives
/// for the same thing without options.
/// # Safety
/// Result/token are live; output and diagnostics are writable and disjoint from inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn type_bridge_rows_result_view_snapshot(
    result: *const TypeBridgeRowsResult,
    token: *const TypeBridgeProjectedTokenV1,
    view: *const c_void,
    output: *mut *mut crate::canonical_archive::TypeBridgeCanonicalBytes,
    diagnostics: *mut *mut TypeBridgeExecutionDiagnostics,
) -> TypeBridgeStatus {
    // SAFETY: forwarded result/token/output contract; `view` is only compared.
    unsafe {
        read(
            result,
            token,
            output,
            ptr::null_mut(),
            diagnostics,
            |state| {
                let thing = thing_at_view(state, token, view)?;
                owned_bytes(crate::canonical_archive::encode_snapshot_record(
                    &state.package.installed_projection,
                    thing,
                )?)
            },
        )
    }
}

// Model row views exist only on the native C view ABI target; elsewhere
// type_bridge_plan_builder_new_with_layout refuses with c_plan_view_abi_unsupported.
#[cfg(all(
    test,
    target_os = "linux",
    target_arch = "x86_64",
    target_pointer_width = "64",
    target_endian = "little"
))]
#[path = "rows_tests.rs"]
mod tests;
