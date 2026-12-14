//! PyO3 seam for the core staged `Transaction`.
//!
//! Plans stage as built plans (`type_bridge.plan`) or, over a proxy, as
//! canonical `query-plan/v3` bytes decoded against the package's declared
//! schema; nothing reaches the provider until commit.
//! A transaction opens directly on a `PyDatabase` (`staged_transaction`)
//! or over a proxy connection, where commit is one signed
//! `query-remote/v3` exchange.

use std::sync::{Arc, Mutex};

use pyo3::PyClassInitializer;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyAny;
use pythonize::pythonize;
use tracing::Instrument as _;
use type_bridge_contract::query_plan::{BuiltPlans, decode_query_plan};
use type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic;
use type_bridge_orm::ProviderRuntimeOwner;
use type_bridge_orm::plan_authority::QueryAuthority;
use type_bridge_orm::session::staged::{
    CommitError, Pending, PendingError, PlanAnswer, Transaction, TransactionKind,
    TransactionOptions, merge_plan_answers,
};

/// Shared transaction configuration; absent timeout inherits the connection.
pub(crate) fn staged_options(
    kind: Option<&str>,
    timeout: Option<Bound<'_, PyAny>>,
    collect: bool,
) -> PyResult<TransactionOptions> {
    let mut options = TransactionOptions::default().with_collect_phase_timestamps(collect);
    if let Some(kind) = kind {
        options = options.with_kind(parse_kind(kind)?);
    }
    if let Some(timeout) = timeout {
        let milliseconds = timeout
            .cast_exact::<pyo3::types::PyInt>()
            .map_err(|_| {
                pyo3::exceptions::PyTypeError::new_err("timeout_milliseconds must be an exact int")
            })?
            .extract::<i64>()?;
        options = options.with_timeout(type_bridge_orm::QueryTimeout::from_signed_milliseconds(
            milliseconds,
        ));
    }
    Ok(options)
}

use crate::match_runtime::{
    PyQueryInvocationBudget, py_sdk_diagnostic, validated_invocation_handle,
};
use crate::orm_runtime::provider_block_on;
use crate::plan_builder_runtime::{PyPlan, PyPlanProgram, PyStagedPlan};
use crate::plan_runtime::PythonBytes;
use crate::validated_result_runtime::{MatchInvocation, PyValidatedMatchResultHandle};
use type_bridge_orm::_registry::DescriptorRegistry;
use type_bridge_orm::{
    AnswerCancellation, InstalledRuntimeProjection, QueryExecutionDeadline,
    QueryExecutionResourceLimits, ValidatedMatchRequest, ValidatedMatchResult,
};

pub(crate) fn parse_kind(kind: &str) -> PyResult<TransactionKind> {
    match kind {
        "read" => Ok(TransactionKind::Read),
        "write" => Ok(TransactionKind::Write),
        "schema" => Ok(TransactionKind::Schema),
        other => Err(PyValueError::new_err(format!(
            "transaction kind must be 'read', 'write' or 'schema', not {other:?}"
        ))),
    }
}

pub(crate) fn commit_error(error: &CommitError) -> PyErr {
    py_sdk_diagnostic(error.diagnostic())
}

pub(crate) fn pending_error(error: &PendingError) -> PyErr {
    match (error, error.sdk_diagnostic()) {
        (PendingError::InvalidPlan(diagnostic) | PendingError::NotAllowedInKind(diagnostic), _) => {
            crate::errors::contract_error(diagnostic)
        }
        (_, Some(diagnostic)) => py_sdk_diagnostic(diagnostic),
        (_, None) => py_sdk_diagnostic(SdkExecutionDiagnostic::internal_failure()),
    }
}

fn busy() -> PyErr {
    crate::errors::table_error(type_bridge_contract::error_code::ErrorCode::TRANSACTION_BUSY)
}

/// Captured once per step block, shared with its proofs and atomic commit.
pub(crate) struct StepPolicy {
    pub(crate) limits: QueryExecutionResourceLimits,
    pub(crate) deadline: QueryExecutionDeadline,
    pub(crate) cancellation: Arc<AnswerCancellation>,
    statements: std::sync::atomic::AtomicUsize,
}

impl StepPolicy {
    pub(crate) fn new(
        parent: QueryExecutionResourceLimits,
        patches: &[crate::match_runtime::PyQueryExecutionResourceLimits],
        tokens: &[crate::match_runtime::PyQueryCancellation],
    ) -> PyResult<Self> {
        let limits = patches.iter().fold(parent, |p, patch| patch.apply_to(p));
        let deadline = QueryExecutionDeadline::for_limits(limits);
        let cancellation = crate::match_runtime::PyQueryCancellation::combined(tokens);
        deadline.check(&cancellation).map_err(py_sdk_diagnostic)?;
        Ok(Self {
            limits,
            deadline,
            cancellation,
            statements: Default::default(),
        })
    }

    pub(crate) fn options(&self, kind: &str) -> PyResult<TransactionOptions> {
        use type_bridge_orm::session::backend::{AnswerLimits, BoundedAnswerLimits};
        let p = self.limits;
        Ok(TransactionOptions::default()
            .with_kind(parse_kind(kind)?)
            .with_timeout(p.timeout_milliseconds)
            .with_collect_phase_timestamps(p.collect_phase_timestamps)
            .with_answer_limits(AnswerLimits {
                answer: BoundedAnswerLimits {
                    max_items: p.items,
                    max_bytes: p.bytes,
                    deadline: None,
                    cancellation: self.cancellation.as_ref().clone(),
                },
                max_graph_nodes: p.graph_nodes,
                max_attribute_values: p.attribute_values,
                max_collection_members: p.collection_members,
                max_role_players: p.role_players,
            }))
    }
}

/// A logical transaction: stage plans, then commit them as one provider
/// transaction. Reusable after commit or rollback until closed.
#[pyclass(name = "Transaction", frozen)]
pub(crate) struct PyStagedTransaction {
    // `None` only while a commit is in flight on another thread.
    inner: Mutex<Option<Transaction>>,
    runtime: Arc<ProviderRuntimeOwner>,
    // Decodes staged plan bytes; a direct transaction stages built plans only.
    authority: Option<Arc<QueryAuthority>>,
    commit_on_exit: bool,
    step_policy: Option<StepPolicy>,
    origin: type_bridge_orm::ProjectedQueryOrigin,
}

impl PyStagedTransaction {
    pub(crate) fn new(
        transaction: Transaction,
        runtime: Arc<ProviderRuntimeOwner>,
        authority: Option<Arc<QueryAuthority>>,
        commit_on_exit: bool,
    ) -> Self {
        Self {
            inner: Mutex::new(Some(transaction)),
            runtime,
            authority,
            commit_on_exit,
            step_policy: None,
            origin: type_bridge_orm::ProjectedQueryOrigin::remote_unbound(),
        }
    }

    pub(crate) fn with_step_policy(mut self, policy: StepPolicy) -> Self {
        self.step_policy = Some(policy);
        self
    }

    pub(crate) fn step_limits(&self) -> QueryExecutionResourceLimits {
        self.step_policy
            .as_ref()
            .map(|policy| policy.limits)
            .unwrap_or_default()
    }

    pub(crate) fn stage_step(
        &self,
        program: &type_bridge_orm::step_program::StepProgram,
    ) -> PyResult<type_bridge_orm::step_program::StagedStep> {
        use std::sync::atomic::Ordering;
        self.with(|transaction| {
            let limits = self.step_limits();
            // Model groups enforce their own ceiling. Count the whole step block,
            // including raw count/reduction plans, under the same transaction lock.
            let mut count = None;
            if let Some(policy) = &self.step_policy {
                policy
                    .deadline
                    .check(&policy.cancellation)
                    .map_err(py_sdk_diagnostic)?;
                if let Some(cap) = limits.statements {
                    let total = program.plans().iter().fold(
                        policy.statements.load(Ordering::Relaxed),
                        |n, p| {
                            let (read, write) = p.statement_counts();
                            n.saturating_add(read + write)
                        },
                    );
                    if total > cap as usize {
                        return Err(crate::errors::contract_error(
                            &type_bridge_contract::execution_limits::diagnostic(
                                type_bridge_contract::error_code::ErrorCode::STATEMENT_COUNT_LIMIT,
                                type_bridge_contract::execution_limits::scope::STAGED_MODEL_STACK,
                                total as u64,
                                u64::from(cap),
                            ),
                        ));
                    }
                    count = Some((&policy.statements, total));
                }
            }
            let pending = program
                .stage(transaction, limits)
                .map_err(|e| pending_error(&e))?;
            if let Some((counter, total)) = count {
                counter.store(total, Ordering::Relaxed);
            }
            Ok(pending)
        })
    }

    pub(crate) fn with_origin(mut self, origin: type_bridge_orm::ProjectedQueryOrigin) -> Self {
        self.origin = origin;
        self
    }

    pub(crate) fn origin(&self) -> type_bridge_orm::ProjectedQueryOrigin {
        self.origin.clone()
    }

    pub(crate) fn with<T>(
        &self,
        operation: impl FnOnce(&mut Transaction) -> PyResult<T>,
    ) -> PyResult<T> {
        let mut guard = self.inner.lock().expect("transaction lock poisoned");
        let transaction = guard.as_mut().ok_or_else(busy)?;
        operation(transaction)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn stage_typed_query(
        &self,
        py: Python<'_>,
        installed: Option<Arc<InstalledRuntimeProjection>>,
        validated: ValidatedMatchRequest,
        registry: Arc<DescriptorRegistry>,
        resources: QueryExecutionResourceLimits,
        cancellation: AnswerCancellation,
        decoder: Py<PyAny>,
    ) -> PyResult<PyPending> {
        if !decoder.bind(py).is_callable() {
            return Err(pyo3::exceptions::PyTypeError::new_err(
                "typed query decoder must be callable",
            ));
        }
        let request = Arc::new(validated);
        let pending = self.with(|transaction| {
            transaction
                .stage_shared_match_with_limits(
                    &registry,
                    Arc::clone(&request),
                    type_bridge_orm::MatchExecutionLimits::from_policy(
                        resources,
                        cancellation.clone(),
                    ),
                )
                .map_err(|error| pending_error(&error))
        })?;
        Ok(PyPending {
            source: PendingSource::Query {
                pending,
                request,
                installed,
                registry,
                resources,
                cancellation,
                resolved: std::sync::OnceLock::new(),
            },
            origin: self.origin.clone(),
            decoder: Some(decoder),
        })
    }

    fn drive(&self, py: Python<'_>) -> PyResult<()> {
        let entry = crate::perf_stages::entry();
        let _entered = entry.enter();
        let mut transaction = self
            .inner
            .lock()
            .expect("transaction lock poisoned")
            .take()
            .ok_or_else(busy)?;
        let result = provider_block_on(
            py,
            self.runtime.as_ref(),
            async {
                let result = if let Some(policy) = &self.step_policy {
                    let limits = policy.limits.direct_with_deadline(
                        policy.cancellation.as_ref().clone(),
                        policy.deadline,
                    );
                    transaction
                        .commit_with_policy(policy.deadline, &limits)
                        .await
                } else {
                    transaction.commit().await
                };
                (transaction, result)
            }
            // The provider may poll on another thread; the span follows it.
            .instrument(entry.clone()),
        );
        let (transaction, result) = result;
        *self.inner.lock().expect("transaction lock poisoned") = Some(transaction);
        result.map_err(|error| commit_error(&error))
    }
}

#[pymethods]
impl PyStagedTransaction {
    /// Stage one plan, a built `Plan` or, over a proxy, canonical
    /// `query-plan/v3` bytes; its answer resolves at commit. A plan the
    /// transaction cannot carry fails here.
    fn stage(&self, plan: &Bound<'_, PyAny>) -> PyResult<PyPending> {
        let _entry = crate::perf_stages::entry().entered();
        let mut decoder = None;
        let plans = if let Ok(built) = plan.cast::<PyPlan>() {
            let built = built.borrow();
            decoder = built
                .decoder
                .as_ref()
                .map(|decoder| decoder.clone_ref(plan.py()));
            Arc::clone(built.built()?)
        } else {
            let authority = self.authority.as_ref().ok_or_else(|| {
                pyo3::exceptions::PyTypeError::new_err(
                    "a direct transaction stages built plans; build the plan with \
                     PlanBuilder.build(authority)",
                )
            })?;
            let bytes = PythonBytes::extract(plan, "plan")?.bounded_snapshot(
                type_bridge_contract::limits::MAX_REMOTE_ENVELOPE_BYTES.saturating_add(1),
            );
            let decoded = decode_query_plan(&bytes, authority.declared())
                .map_err(|error| crate::errors::contract_error(&error))?;
            Arc::new(PyPlanProgram::Raw(Box::new(BuiltPlans::single(decoded))))
        };
        let (pending, models) = match plans.as_ref() {
            PyPlanProgram::Models(model) => {
                let answer = self.with(|transaction| {
                    transaction
                        .stage_plan_fetch(
                            Arc::clone(&plans),
                            Arc::clone(&model.registry),
                            Default::default(),
                        )
                        .map_err(|error| pending_error(&error))
                })?;
                (vec![], Some(answer))
            }
            PyPlanProgram::Raw(_) => {
                let answers = self.with(|transaction| {
                    transaction
                        .stage_plans(Arc::clone(&plans), plans.returns_documents())
                        .map_err(|error| pending_error(&error))
                })?;
                (answers, None)
            }
        };
        Ok(PyPending {
            source: PendingSource::Plans {
                pending,
                models,
                plans,
                projected: std::sync::OnceLock::new(),
            },
            decoder,
            origin: self.origin.clone(),
        })
    }

    /// Queue a complete authored invocation stack with block-local IID references.
    fn stage_stack(&self, plans: Vec<PyRef<'_, PyStagedPlan>>) -> PyResult<Vec<PyPending>> {
        let Some(first) = plans.first() else {
            return Ok(vec![]);
        };
        let pending = self.with(|transaction| {
            transaction
                .stage_plan_stack(
                    plans.iter().map(|plan| plan.entry.clone()).collect(),
                    first.authority.shared_declared(),
                )
                .map_err(|error| pending_error(&error))
        })?;
        Ok(plans
            .iter()
            .zip(pending)
            .map(|(plan, pending)| PyPending {
                source: PendingSource::Plans {
                    pending: vec![pending],
                    models: None,
                    plans: Arc::new(PyPlanProgram::Raw(Box::new(BuiltPlans::single(
                        plan.entry.plan().clone(),
                    )))),
                    projected: std::sync::OnceLock::new(),
                },
                decoder: None,
                origin: self.origin.clone(),
            })
            .collect())
    }

    /// Fire the staged plans as one transaction and resolve their answers.
    fn commit(&self, py: Python<'_>) -> PyResult<()> {
        self.drive(py)
    }

    /// Discard staged work; the transaction stays usable.
    fn rollback(&self) -> PyResult<()> {
        self.with(|transaction| {
            transaction
                .rollback()
                .map_err(|error| pending_error(&error))
        })
    }

    /// Discard staged work and end the transaction.
    fn close(&self) -> PyResult<()> {
        self.with(|transaction| transaction.close().map_err(|error| pending_error(&error)))
    }

    fn __enter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    /// Commit on a clean exit (unless opened with `commit_on_exit=False`),
    /// discard on an exception, and close. A failed commit raises after the
    /// close; an unknown outcome means the caller reads the database.
    fn __exit__(
        &self,
        py: Python<'_>,
        exc_type: Option<&Bound<'_, PyAny>>,
        _exc_value: Option<&Bound<'_, PyAny>>,
        _traceback: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        let committed = if exc_type.is_none() && self.commit_on_exit {
            self.drive(py)
        } else {
            Ok(())
        };
        if exc_type.is_some() {
            // The exception rolled the block back: its staged answers say so.
            drop(self.rollback());
        }
        let closed = self.close();
        committed?;
        // Closing an already-closed transaction is not an error on exit.
        drop(closed);
        Ok(false)
    }
}

/// An answer that resolves only after its transaction commits.
#[pyclass(name = "Pending", frozen)]
pub(crate) struct PyPending {
    source: PendingSource,
    origin: type_bridge_orm::ProjectedQueryOrigin,
    decoder: Option<Py<PyAny>>,
}
enum PendingSource {
    Plans {
        pending: Vec<Pending<PlanAnswer>>,
        plans: Arc<PyPlanProgram>,
        models: Option<Pending<type_bridge_orm::match_request::OwnedPlanFetchResult>>,
        projected: std::sync::OnceLock<
            Result<type_bridge_orm::ProjectedQueryValue, SdkExecutionDiagnostic>,
        >,
    },
    Query {
        pending: Pending<ValidatedMatchResult>,
        request: Arc<ValidatedMatchRequest>,
        installed: Option<Arc<InstalledRuntimeProjection>>,
        registry: Arc<DescriptorRegistry>,
        resources: QueryExecutionResourceLimits,
        cancellation: AnswerCancellation,
        resolved: std::sync::OnceLock<PyValidatedMatchResultHandle>,
    },
}

#[pymethods]
impl PyPending {
    #[classmethod]
    fn __class_getitem__(
        cls: &Bound<'_, pyo3::types::PyType>,
        _item: &Bound<'_, PyAny>,
    ) -> Py<pyo3::types::PyType> {
        cls.clone().unbind()
    }

    /// Return the raw documents of this execution after commit, without another
    /// query or hydration. Mutating the returned JSON does not change the
    /// retained native answer. Rejects answers that are not documents.
    fn documents(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let answer = self.plan_answer()?;
        documents_object(py, &answer)
    }

    /// Return the plan answer or decoded typed-query value after commit. Raises
    /// the commit's typed failure, or a lifecycle error before commit.
    fn result(&self, py: Python<'_>) -> PyResult<Py<PyAny>> {
        let _entry = crate::perf_stages::entry().entered();
        let answer = match &self.source {
            PendingSource::Plans {
                plans,
                models,
                projected,
                ..
            } => {
                if let Some(pending) = models {
                    let proof = pending.get().map_err(|error| pending_error(&error))?;
                    let PyPlanProgram::Models(model) = plans.as_ref() else {
                        unreachable!("model pending retains its program")
                    };
                    return model.materialize(py, &proof, self.origin.clone(), projected);
                }
                answer_object(py, self.plan_answer()?.as_ref())?
            }
            PendingSource::Query {
                pending,
                request,
                installed,
                registry,
                resources,
                cancellation,
                resolved,
            } => {
                let deadline = QueryExecutionDeadline::for_limits(*resources);
                let result = if let Some(result) = resolved.get() {
                    result.with_shared_budget(deadline, cancellation.clone())
                } else {
                    let result = pending.get().map_err(|error| pending_error(&error))?;
                    let budget = PyQueryInvocationBudget::from_parts(
                        *resources,
                        deadline,
                        cancellation.clone(),
                    );
                    let handle = validated_invocation_handle(
                        installed.as_ref(),
                        Some(self.origin.clone()),
                        MatchInvocation::Shared {
                            request: Arc::clone(request),
                            result,
                        },
                        Arc::clone(registry),
                        budget,
                    )?;
                    let _ = resolved.set(handle.clone());
                    handle
                };
                Py::new(py, result)?.into_any()
            }
        };

        match &self.decoder {
            Some(decoder) => decoder.call1(py, (answer,)),
            None => Ok(answer),
        }
    }
}

impl PyPending {
    fn plan_answer(&self) -> PyResult<Arc<PlanAnswer>> {
        let PendingSource::Plans {
            pending,
            plans,
            models,
            ..
        } = &self.source
        else {
            return Err(PyValueError::new_err(
                "plan_result_shape: a typed query has no document plan answer",
            ));
        };
        if let Some(pending) = models {
            return pending
                .get()
                .map(|proof| proof.shared_selection())
                .map_err(|error| pending_error(&error));
        }
        let answers = pending
            .iter()
            .map(|pending| pending.get())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| pending_error(&error))?;
        let correlations = pending
            .iter()
            .map(|pending| pending.correlation())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| pending_error(&error))?;
        let PyPlanProgram::Raw(plans) = plans.as_ref() else {
            unreachable!("raw answer retains raw plans")
        };
        merge_plan_answers(plans, &answers, &correlations)
            .map_err(|error| crate::errors::contract_error(&error))
    }
}

fn documents_object(py: Python<'_>, answer: &PlanAnswer) -> PyResult<Py<PyAny>> {
    let PlanAnswer::Documents(documents) = answer else {
        return Err(PyValueError::new_err(
            "plan_result_shape: the committed answer is not documents",
        ));
    };
    pythonize(py, documents)
        .map(|value| value.unbind())
        .map_err(|error| PyValueError::new_err(error.to_string()))
}

fn answer_object(py: Python<'_>, answer: &PlanAnswer) -> PyResult<Py<PyAny>> {
    let base = PyClassInitializer::from(PyPlanAnswer);
    let object = match answer {
        PlanAnswer::Rows(rows) => {
            let rows = pythonize(py, rows)
                .map_err(|error| PyValueError::new_err(error.to_string()))?
                .unbind();
            Py::new(py, base.add_subclass(PyRows { rows }))?.into_any()
        }
        PlanAnswer::Documents(documents) => {
            let documents = pythonize(py, documents)
                .map_err(|error| PyValueError::new_err(error.to_string()))?
                .unbind();
            Py::new(py, base.add_subclass(PyDocuments { documents }))?.into_any()
        }
        PlanAnswer::Count(count) => {
            Py::new(py, base.add_subclass(PyCount { count: *count }))?.into_any()
        }
        PlanAnswer::Exists(exists) => {
            Py::new(py, base.add_subclass(PyExists { exists: *exists }))?.into_any()
        }
        PlanAnswer::Matched(count) => {
            Py::new(py, base.add_subclass(PyMatched { count: *count }))?.into_any()
        }
        _ => {
            return Err(PyRuntimeError::new_err(
                "plan answer kind is not supported by this binding",
            ));
        }
    };
    Ok(object)
}

/// The answer of one staged plan: `Rows`, `Documents`, `Count`, `Exists` or `Matched`.
#[pyclass(name = "PlanAnswer", subclass, frozen)]
pub(crate) struct PyPlanAnswer;

/// A read plan's projected rows, one dict per row.
#[pyclass(name = "Rows", extends = PyPlanAnswer, frozen)]
pub(crate) struct PyRows {
    #[pyo3(get)]
    pub(crate) rows: Py<PyAny>,
}

#[pymethods]
impl PyRows {
    #[new]
    fn new(rows: Py<PyAny>) -> (Self, PyPlanAnswer) {
        (Self { rows }, PyPlanAnswer)
    }

    #[classattr]
    fn __match_args__() -> (&'static str,) {
        ("rows",)
    }

    fn __eq__(&self, other: &Bound<'_, PyAny>) -> PyResult<bool> {
        match other.cast::<Self>() {
            Ok(other) => self
                .rows
                .bind(other.py())
                .eq(other.get().rows.bind(other.py())),
            Err(_) => Ok(false),
        }
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("Rows({})", self.rows.bind(py).repr()?))
    }
}

/// Schema-validated fetch documents; model hydration belongs to the typed facade.
#[pyclass(name = "Documents", extends = PyPlanAnswer, frozen)]
pub(crate) struct PyDocuments {
    #[pyo3(get)]
    documents: Py<PyAny>,
}

#[pymethods]
impl PyDocuments {
    #[new]
    fn new(documents: Py<PyAny>) -> (Self, PyPlanAnswer) {
        (Self { documents }, PyPlanAnswer)
    }

    #[classattr]
    fn __match_args__() -> (&'static str,) {
        ("documents",)
    }

    fn __eq__(&self, other: &Bound<'_, PyAny>) -> PyResult<bool> {
        match other.cast::<Self>() {
            Ok(other) => self
                .documents
                .bind(other.py())
                .eq(other.get().documents.bind(other.py())),
            Err(_) => Ok(false),
        }
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        Ok(format!("Documents({})", self.documents.bind(py).repr()?))
    }
}

macro_rules! scalar_answer {
    ($rust:ident, $name:literal, $field:ident: $ty:ty) => {
        #[doc = concat!("A plan answer: `", $name, "(", stringify!($field), ")`.")]
        #[pyclass(name = $name, extends = PyPlanAnswer, frozen, eq)]
        #[derive(PartialEq)]
        pub(crate) struct $rust {
            #[pyo3(get)]
            $field: $ty,
        }

        #[pymethods]
        impl $rust {
            #[new]
            fn new($field: $ty) -> (Self, PyPlanAnswer) {
                (Self { $field }, PyPlanAnswer)
            }

            #[classattr]
            fn __match_args__() -> (&'static str,) {
                (stringify!($field),)
            }

            fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
                let value = self.$field.into_pyobject(py)?;
                Ok(format!("{}({})", $name, value.as_any().repr()?))
            }
        }
    };
}

scalar_answer!(PyCount, "Count", count: u64);
scalar_answer!(PyExists, "Exists", exists: bool);
scalar_answer!(PyMatched, "Matched", count: u64);

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<PyStagedTransaction>()?;
    module.add_class::<PyPending>()?;
    module.add_class::<PyPlanAnswer>()?;
    module.add_class::<PyRows>()?;
    module.add_class::<PyDocuments>()?;
    module.add_class::<PyCount>()?;
    module.add_class::<PyExists>()?;
    module.add_class::<PyMatched>()?;
    Ok(())
}

#[cfg(test)]
mod document_answer_tests {
    use super::*;

    #[test]
    fn pending_conversion_returns_a_documents_instance() {
        crate::test_python::initialize();
        Python::attach(|py| {
            let documents = vec![
                serde_json::json!({"_iid":"0x01", "_type":"person", "attributes":{"name":"Ada"}}),
            ];
            let answer = answer_object(py, &PlanAnswer::Documents(documents.clone())).unwrap();
            let instance = answer.bind(py).cast::<PyDocuments>().unwrap();
            let expected = pythonize(py, &documents).unwrap();
            assert!(instance.get().documents.bind(py).eq(expected).unwrap());
            let retained = PlanAnswer::Documents(documents);
            let exposed = documents_object(py, &retained).unwrap();
            exposed.bind(py).call_method0("clear").unwrap();
            let again = documents_object(py, &retained).unwrap();
            assert_eq!(again.bind(py).len().unwrap(), 1);
            assert!(documents_object(py, &PlanAnswer::Count(1)).is_err());
        });
    }
}

#[cfg(test)]
mod pending_diagnostic_redaction_tests {
    use super::*;
    #[test]
    fn pending_failure_uses_the_canonical_diagnostic_without_server_text() {
        let error = PendingError::Failed {
            diagnostic: Box::new(
                type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic::commit_failure(
                    type_bridge_contract::sdk_diagnostic::SdkCommitFailureOutcome::Unknown,
                ),
            ),
            op_index: None,
            message: "signed-server-secret".into(),
            failure: Some(Box::new(
                type_bridge_contract::failure::Failure::Indeterminate { code: None },
            )),
            context: Default::default(),
        };
        assert!(!error.to_string().contains("signed-server-secret"));
        crate::test_python::initialize();
        Python::attach(|py| {
            let surfaced = pending_error(&error);
            assert!(!surfaced.to_string().contains("signed-server-secret"));
            assert!(
                !surfaced
                    .value(py)
                    .str()
                    .unwrap()
                    .to_string()
                    .contains("signed-server-secret")
            );
        });
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;

    #[test]
    fn staged_policy_defaults_and_signed_timeouts() {
        crate::test_python::initialize();
        Python::attach(|py| {
            let defaults = staged_options(None, None, false).unwrap();
            assert_eq!(
                defaults.timeout.unwrap_or_default().milliseconds(),
                Some(60_000)
            );
            assert!(!defaults.collect_phase_timestamps);
            for (input, expected) in [(0_i64, None), (-1, None), (86_400_001, Some(86_400_001))] {
                let value = input.into_pyobject(py).unwrap().into_any();
                let options = staged_options(Some("write"), Some(value), true).unwrap();
                assert_eq!(options.timeout.unwrap().milliseconds(), expected);
                assert!(options.collect_phase_timestamps);
            }
            assert!(
                staged_options(
                    None,
                    Some(true.into_pyobject(py).unwrap().to_owned().into_any()),
                    false
                )
                .is_err()
            );
        });
    }
}
