//! N-API seam for the core staged `Transaction`, direct or over the proxy.
//!
//! A [`NodeStagedTransaction`] owns one core transaction. Staging validates
//! on the JavaScript thread; `commit` runs on the provider
//! runtime and settle a Promise. Failures carry the canonical SDK diagnostic
//! host JSON, so a proxy commit raises the same typed failure as a direct one.

use std::sync::Arc;
use type_bridge_contract::error_code::ErrorCode;

use napi::bindgen_prelude::{ClassInstance, Env, Object, Unknown};
use napi_derive::napi;
use tracing::Instrument as _;
use type_bridge_contract::query_plan::{BuiltPlans, decode_query_plan};
use type_bridge_contract::schema::decode_declared_schema;
use type_bridge_orm::ProviderRuntimeOwner;
use type_bridge_orm::session::staged::{
    Pending, PendingError, PlanAnswer, Transaction, TransactionKind, TransactionOptions,
    merge_plan_answers,
};

use crate::plan_builder_runtime::{NodePlan, NodePlanProgram, NodeStagedPlan};
use crate::plan_runtime::non_shared_buffer;
use crate::proxy_connection_runtime::settle;

/// Parse transaction kind and shared deadline/phase policy without provider I/O.
pub(crate) fn staged_options(
    kind: Option<&str>,
    timeout: Option<napi::bindgen_prelude::BigInt>,
    collect: Option<bool>,
) -> napi::Result<TransactionOptions> {
    let mut options =
        TransactionOptions::default().with_collect_phase_timestamps(collect.unwrap_or(false));
    if let Some(timeout) = timeout {
        let milliseconds = crate::match_runtime::bigint_u64(&timeout, "timeoutMilliseconds")?;
        options = options.with_timeout(type_bridge_orm::QueryTimeout::from_milliseconds(
            milliseconds,
        ));
    }
    let Some(kind) = kind else {
        return Ok(options);
    };
    let kind = match crate::match_runtime::parse_enum::<type_bridge_orm::TxType>(kind)? {
        type_bridge_orm::TxType::Read => TransactionKind::Read,
        type_bridge_orm::TxType::Write => TransactionKind::Write,
        type_bridge_orm::TxType::Schema => TransactionKind::Schema,
    };
    Ok(options.with_kind(kind))
}

fn lifecycle_error(code: ErrorCode, message: &'static str) -> napi::Error {
    use type_bridge_contract::sdk_diagnostic::{SdkDiagnosticMessage, SdkExecutionDiagnostic};
    crate::match_runtime::napi_sdk_diagnostic(SdkExecutionDiagnostic::new(
        code,
        SdkDiagnosticMessage::new(message).expect("static lifecycle message"),
    ))
}

pub(crate) fn pending_error(error: &PendingError) -> napi::Error {
    match (error, error.sdk_diagnostic()) {
        (PendingError::InvalidPlan(diagnostic) | PendingError::NotAllowedInKind(diagnostic), _) => {
            crate::plan_runtime::napi_error(diagnostic)
        }
        (_, Some(diagnostic)) => crate::match_runtime::napi_sdk_diagnostic(diagnostic),
        (_, None) => lifecycle_error(
            ErrorCode::TRANSACTION_INVALID_STATE,
            "The transaction lifecycle operation is invalid",
        ),
    }
}

fn answer_json(answer: &PlanAnswer) -> napi::Result<String> {
    let value = match answer {
        PlanAnswer::Rows(rows) => serde_json::json!({ "kind": "rows", "rows": rows }),
        PlanAnswer::Documents(documents) => {
            serde_json::json!({ "kind": "documents", "documents": documents })
        }
        PlanAnswer::Count(count) => serde_json::json!({ "kind": "count", "value": count }),
        PlanAnswer::Exists(exists) => serde_json::json!({ "kind": "exists", "value": exists }),
        PlanAnswer::Matched(matched) => serde_json::json!({ "kind": "matched", "value": matched }),
        _ => {
            return Err(crate::plan_runtime::coded_error(
                ErrorCode::INTERNAL_FAILURE,
                "this binding cannot represent the plan answer",
            ));
        }
    };
    serde_json::to_string(&value).map_err(|error| {
        crate::plan_runtime::coded_error(ErrorCode::INTERNAL_FAILURE, error.to_string())
    })
}

/// Decode the native answer envelope without a JavaScript numeric round trip.
pub(crate) fn parse_plan_answer_json(json: &str) -> napi::Result<PlanAnswer> {
    #[derive(serde::Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
    enum Answer {
        Rows { rows: Vec<serde_json::Value> },
        Documents { documents: Vec<serde_json::Value> },
        Count { value: u64 },
        Exists { value: bool },
        Matched { value: u64 },
    }
    if json.len() > type_bridge_contract::limits::MAX_CANONICAL_BYTES {
        return Err(crate::plan_runtime::coded_error(
            ErrorCode::CANONICAL_JSON_TOO_LARGE,
            "the plan answer exceeds the canonical byte ceiling",
        ));
    }
    let answer: Answer = serde_json::from_str(json).map_err(|error| {
        crate::plan_runtime::coded_error(ErrorCode::INTERNAL_FAILURE, error.to_string())
    })?;
    Ok(match answer {
        Answer::Rows { rows } => PlanAnswer::Rows(rows),
        Answer::Documents { documents } => PlanAnswer::Documents(documents),
        Answer::Count { value } => PlanAnswer::Count(value),
        Answer::Exists { value } => PlanAnswer::Exists(value),
        Answer::Matched { value } => PlanAnswer::Matched(value),
    })
}

/// Decode staged data integers as bigint while preserving count envelope semantics.
#[napi(js_name = "planAnswerValue", ts_return_type = "unknown")]
pub fn plan_answer_value(json: String) -> napi::Result<crate::raw_runtime::StagedJson> {
    // The retained answer has already passed the core's answer limits.
    serde_json::from_str(&json)
        .map(crate::raw_runtime::StagedJson)
        .map_err(|error| {
            crate::plan_runtime::coded_error(ErrorCode::INTERNAL_FAILURE, error.to_string())
        })
}

/// One staged plan's answer, visible only after its commit succeeds.
#[napi]
pub struct NodePendingPlanAnswer {
    source: PendingSource,
    origin: type_bridge_orm::ProjectedQueryOrigin,
}

enum PendingSource {
    Plans {
        inner: Vec<Pending<PlanAnswer>>,
        plans: Arc<NodePlanProgram>,
        models: Option<Pending<type_bridge_orm::match_request::OwnedPlanFetchResult>>,
        projected: std::sync::OnceLock<
            Result<
                type_bridge_orm::ProjectedQueryValue,
                type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic,
            >,
        >,
    },
    Query {
        pending: Pending<type_bridge_orm::ValidatedMatchResult>,
        request: Arc<type_bridge_orm::ValidatedMatchRequest>,
        registry: Arc<type_bridge_orm::_registry::DescriptorRegistry>,
        context: crate::match_runtime::NodeMatchResultContext,
        projected: crate::match_runtime::NodeQueryProjectionCache,
    },
}

#[napi]
impl NodePendingPlanAnswer {
    /// Materialize only the core's published model proof, preserving opaque origins.
    #[napi(js_name = "getProjection")]
    pub fn get_projection(
        &self,
    ) -> napi::Result<Option<crate::runtime_projection::NodeAuthoredPlanResult>> {
        let PendingSource::Plans {
            models,
            plans,
            projected,
            ..
        } = &self.source
        else {
            return Ok(None);
        };
        let Some(pending) = models else {
            return Ok(None);
        };
        let proof = pending.get().map_err(|error| pending_error(&error))?;
        let NodePlanProgram::Models(model) = plans.as_ref() else {
            unreachable!("model pending retains its program")
        };
        if model.tuple.is_some() {
            Ok(Some(crate::runtime_projection::NodeAuthoredPlanResult {
                models: None,
                rows: Some(model.materialize_rows(&proof, self.origin.clone(), projected)?),
            }))
        } else {
            Ok(Some(crate::runtime_projection::NodeAuthoredPlanResult {
                models: Some(model.materialize(&proof, self.origin.clone(), projected)?),
                rows: None,
            }))
        }
    }

    /// The answer as JSON (`{kind, value}` or `{kind: "rows", rows}`), or
    /// the lifecycle or execution failure every answer of the stack shares.
    #[napi(js_name = "getJson")]
    pub fn get_json(&self) -> napi::Result<String> {
        let _entry = crate::perf_stages::entry().entered();
        let PendingSource::Plans {
            inner,
            models,
            plans,
            ..
        } = &self.source
        else {
            return Err(crate::plan_runtime::coded_error(
                ErrorCode::INTERNAL_FAILURE,
                "a typed query requires getQueryResult",
            ));
        };
        let answers = inner
            .iter()
            .map(|pending| pending.get())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| pending_error(&error))?;
        let correlations = inner
            .iter()
            .map(|pending| pending.correlation())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| pending_error(&error))?;
        if let Some(models) = models {
            return answer_json(
                models
                    .get()
                    .map_err(|error| pending_error(&error))?
                    .selection(),
            );
        }
        let NodePlanProgram::Raw(plans) = plans.as_ref() else {
            unreachable!("raw pending retains raw plans")
        };
        let answer = merge_plan_answers(plans, &answers, &correlations)
            .map_err(|error| crate::plan_runtime::napi_error(&error))?;
        answer_json(&answer)
    }

    /// Return the exact-invocation typed query proof after commit.
    #[napi(js_name = "getQueryResult")]
    pub fn get_query_result(
        &self,
    ) -> napi::Result<crate::match_runtime::NodeValidatedMatchResultHandle> {
        let PendingSource::Query {
            pending,
            request,
            registry,
            context,
            projected,
        } = &self.source
        else {
            return Err(crate::plan_runtime::coded_error(
                ErrorCode::INTERNAL_FAILURE,
                "this pending contains a plan answer",
            ));
        };
        let result = pending.get().map_err(|error| pending_error(&error))?;
        context.attach_shared(
            self.origin.clone(),
            Arc::clone(request),
            result,
            Arc::clone(registry),
            projected,
        )
    }
}

/// The answer policy of `limits` for the plans a transaction stages itself
/// (a step program's counts, reductions and group rows); its model fetches
/// take `limits` directly. The deadline stays the transaction's timeout.
pub(crate) fn staged_answer_limits(
    limits: type_bridge_orm::QueryExecutionResourceLimits,
    cancellation: type_bridge_orm::session::backend::AnswerCancellation,
) -> type_bridge_orm::session::backend::AnswerLimits {
    use type_bridge_orm::session::backend::{AnswerLimits, BoundedAnswerLimits};
    let limits = limits.effective();
    AnswerLimits {
        answer: BoundedAnswerLimits {
            max_items: limits.items,
            max_bytes: limits.bytes,
            deadline: None,
            cancellation,
        },
        max_graph_nodes: limits.graph_nodes,
        max_attribute_values: limits.attribute_values,
        max_collection_members: limits.collection_members,
        max_role_players: limits.role_players,
    }
}

/// A logical transaction: nothing opens until commit, and each commit is one
/// atomic provider transaction (one signed `query-remote/v3` exchange over
/// the proxy).
#[napi]
pub struct NodeStagedTransaction {
    inner: Arc<tokio::sync::Mutex<Transaction>>,
    runtime: Arc<ProviderRuntimeOwner>,
    origin: type_bridge_orm::ProjectedQueryOrigin,
    limits: type_bridge_orm::QueryExecutionResourceLimits,
    /// The opening handle's cancellation; its commit answers to it.
    cancellation: Option<type_bridge_orm::session::backend::AnswerCancellation>,
}

impl NodeStagedTransaction {
    pub(crate) fn new(transaction: Transaction, runtime: Arc<ProviderRuntimeOwner>) -> Self {
        Self {
            inner: Arc::new(tokio::sync::Mutex::new(transaction)),
            runtime,
            origin: type_bridge_orm::ProjectedQueryOrigin::remote_unbound(),
            limits: type_bridge_orm::QueryExecutionResourceLimits::default(),
            cancellation: None,
        }
    }

    /// Commit under the opening handle's cancellation.
    pub(crate) fn with_cancellation(
        mut self,
        cancellation: Option<type_bridge_orm::session::backend::AnswerCancellation>,
    ) -> Self {
        self.cancellation = cancellation;
        self
    }

    /// Bound each staged step's answer by the opening handle's limits.
    pub(crate) fn with_limits(
        mut self,
        limits: type_bridge_orm::QueryExecutionResourceLimits,
    ) -> Self {
        self.limits = limits;
        self
    }

    /// The limits each staged step's answer runs under.
    pub(crate) fn limits(&self) -> type_bridge_orm::QueryExecutionResourceLimits {
        self.limits
    }

    pub(crate) fn with_origin(mut self, origin: type_bridge_orm::ProjectedQueryOrigin) -> Self {
        self.origin = origin;
        self
    }

    /// The connection target its models come from.
    pub(crate) fn origin(&self) -> type_bridge_orm::ProjectedQueryOrigin {
        self.origin.clone()
    }

    pub(crate) fn stage_query(
        &self,
        validated: type_bridge_orm::ValidatedMatchRequest,
        registry: Arc<type_bridge_orm::_registry::DescriptorRegistry>,
        context: crate::match_runtime::NodeMatchResultContext,
    ) -> napi::Result<NodePendingPlanAnswer> {
        let request = Arc::new(validated);
        let pending = self
            .lock()?
            .stage_shared_match_with_limits(
                &registry,
                Arc::clone(&request),
                context.execution_limits(),
            )
            .map_err(|error| pending_error(&error))?;
        Ok(NodePendingPlanAnswer {
            source: PendingSource::Query {
                pending,
                request,
                registry,
                context,
                projected: std::sync::OnceLock::new(),
            },
            origin: self.origin.clone(),
        })
    }

    pub(crate) fn lock(&self) -> napi::Result<tokio::sync::MutexGuard<'_, Transaction>> {
        self.inner.try_lock().map_err(|_| {
            lifecycle_error(
                ErrorCode::TRANSACTION_BUSY,
                "A commit on this transaction is still running",
            )
        })
    }

    /// The commit `commit()` settles on the provider runtime.
    pub(crate) fn commit_work(
        &self,
    ) -> impl std::future::Future<Output = napi::Result<()>> + Send + 'static {
        let inner = Arc::clone(&self.inner);
        // A commit runs under the handle's answer policy, as its reads do; a
        // proxy request carries all of its limits.
        let policy = type_bridge_orm::MatchExecutionLimits::from_policy(
            self.limits,
            self.cancellation.clone().unwrap_or_default(),
        );
        async move {
            let mut transaction = inner.lock().await;
            let deadline = type_bridge_orm::QueryExecutionDeadline::from_timeout(
                type_bridge_orm::QueryTimeout::NONE,
            );
            let result = transaction.commit_with_policy(deadline, &policy).await;
            result.map_err(|error| crate::match_runtime::napi_sdk_diagnostic(error.diagnostic()))
        }
    }

    fn settle_commit(&self, env: &Env) -> napi::Result<Object<'static>> {
        let entry = crate::perf_stages::entry();
        let _entered = entry.enter();
        // The span closes when the provider runtime finishes the commit.
        settle(
            env,
            &self.runtime,
            self.commit_work().instrument(entry.clone()),
        )
    }
}

#[napi]
impl NodeStagedTransaction {
    /// Stage one canonical `query-plan/v3` program validated under the
    /// declared schema bytes. Nothing is sent until commit. Both inputs are
    /// `Uint8Array` views; shared backing storage is refused before Rust
    /// borrows it, like every other raw native byte input.
    #[napi(js_name = "stagePlan")]
    pub fn stage_plan(
        &self,
        env: Env,
        plan_bytes: Unknown,
        schema_bytes: Unknown,
    ) -> napi::Result<NodePendingPlanAnswer> {
        let _entry = crate::perf_stages::entry().entered();
        let plan_bytes = non_shared_buffer(&env, plan_bytes)?;
        let schema_bytes = non_shared_buffer(&env, schema_bytes)?;
        let schema = decode_declared_schema(&schema_bytes)
            .map_err(|error| crate::plan_runtime::napi_error(&error))?;
        let plan = decode_query_plan(&plan_bytes, &schema)
            .map_err(|error| crate::plan_runtime::napi_error(&error))?;
        let plans = Arc::new(NodePlanProgram::Raw(Box::new(BuiltPlans::single(plan))));
        let inner = self
            .lock()?
            .stage_plans(Arc::clone(&plans), plans.returns_documents())
            .map_err(|error| pending_error(&error))?;
        Ok(NodePendingPlanAnswer {
            source: PendingSource::Plans {
                inner,
                plans,
                models: None,
                projected: std::sync::OnceLock::new(),
            },
            origin: self.origin.clone(),
        })
    }

    /// Stage one plan built by the plan builder. Nothing is sent until
    /// commit.
    #[napi]
    pub fn stage(&self, plan: &NodePlan) -> napi::Result<NodePendingPlanAnswer> {
        let _entry = crate::perf_stages::entry().entered();
        let (inner, models) = match plan.plans.as_ref() {
            NodePlanProgram::Models(model) => {
                let answer = self
                    .lock()?
                    .stage_plan_fetch(
                        Arc::clone(&plan.plans),
                        Arc::clone(&model.registry),
                        Default::default(),
                    )
                    .map_err(|error| pending_error(&error))?;
                (vec![], Some(answer))
            }
            NodePlanProgram::Raw(_) => {
                let answers = self
                    .lock()?
                    .stage_plans(Arc::clone(&plan.plans), plan.plans.returns_documents())
                    .map_err(|error| pending_error(&error))?;
                (answers, None)
            }
        };
        Ok(NodePendingPlanAnswer {
            source: PendingSource::Plans {
                inner,
                models,
                plans: Arc::clone(&plan.plans),
                projected: std::sync::OnceLock::new(),
            },
            origin: self.origin.clone(),
        })
    }

    /// Queue a complete authored invocation stack with block-local IID references.
    #[napi]
    pub fn stage_stack(
        &self,
        plans: Vec<ClassInstance<'_, NodeStagedPlan>>,
    ) -> napi::Result<Vec<NodePendingPlanAnswer>> {
        let Some(first) = plans.first() else {
            return Ok(vec![]);
        };
        let pending = self
            .lock()?
            .stage_plan_stack(
                plans.iter().map(|plan| plan.entry.clone()).collect(),
                first.authority.shared_declared(),
            )
            .map_err(|error| pending_error(&error))?;
        Ok(plans
            .iter()
            .zip(pending)
            .map(|(plan, pending)| NodePendingPlanAnswer {
                source: PendingSource::Plans {
                    inner: vec![pending],
                    models: None,
                    plans: Arc::new(NodePlanProgram::Raw(Box::new(BuiltPlans::single(
                        plan.entry.plan().clone(),
                    )))),
                    projected: std::sync::OnceLock::new(),
                },
                origin: self.origin.clone(),
            })
            .collect())
    }

    /// Close without committing once any running commit settles; a closed
    /// transaction stays closed.
    #[napi(ts_return_type = "Promise<void>")]
    pub fn dispose(&self, env: Env) -> napi::Result<Object<'static>> {
        let inner = Arc::clone(&self.inner);
        settle(&env, &self.runtime, async move {
            match inner.lock().await.close() {
                Ok(()) | Err(PendingError::Closed) => Ok(()),
                Err(error) => Err(pending_error(&error)),
            }
        })
    }

    /// Fire the staged stack; answers become visible only on success.
    #[napi(ts_return_type = "Promise<void>")]
    pub fn commit(&self, env: Env) -> napi::Result<Object<'static>> {
        self.settle_commit(&env)
    }

    /// Discard staged work and keep the transaction for reuse.
    #[napi]
    pub fn rollback(&self) -> napi::Result<()> {
        self.lock()?
            .rollback()
            .map_err(|error| pending_error(&error))
    }

    /// Discard staged work and make the transaction terminal.
    #[napi]
    pub fn close(&self) -> napi::Result<()> {
        self.lock()?.close().map_err(|error| pending_error(&error))
    }
}

#[cfg(test)]
mod document_answer_tests {
    use super::*;

    #[test]
    fn document_answer_json_preserves_nested_values() {
        let documents = vec![
            serde_json::json!({"_iid":"0x01", "_type":"person", "attributes":{"name":"Ada", "integer":9_007_199_254_740_995_i64}}),
        ];
        let encoded = answer_json(&PlanAnswer::Documents(documents.clone())).unwrap();
        assert_eq!(
            plan_answer_value(encoded).unwrap().0,
            serde_json::json!({"kind":"documents", "documents":documents})
        );
    }
}

#[cfg(test)]
mod pending_diagnostic_redaction_tests {
    use super::*;
    #[test]
    fn pending_lifecycle_errors_have_stable_transaction_codes() {
        for (error, code) in [
            (PendingError::NotCommitted, "transaction_not_committed"),
            (PendingError::Closed, "transaction_closed"),
            (PendingError::RolledBack, "transaction_rolled_back"),
            (PendingError::ReadOnly, "transaction_read_only"),
        ] {
            let diagnostic: serde_json::Value =
                serde_json::from_str(&pending_error(&error).reason).unwrap();
            assert_eq!(diagnostic["code"], code);
            assert_eq!(diagnostic["category"], "transaction");
        }
    }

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
        let surfaced = pending_error(&error);
        assert!(!surfaced.reason.contains("signed-server-secret"));
        assert!(surfaced.reason.contains("commit_outcome_unknown"));
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    use napi::bindgen_prelude::BigInt;

    #[test]
    fn unknown_staged_kind_uses_the_canonical_enum_diagnostic() {
        let error = staged_options(Some("wirte"), None, None).unwrap_err();
        let diagnostic: serde_json::Value = serde_json::from_str(&error.reason).unwrap();
        assert_eq!(diagnostic["code"], "unknown_enum_value");
    }

    #[test]
    fn staged_policy_defaults_and_signed_timeouts() {
        let defaults = staged_options(None, None, None).unwrap();
        assert_eq!(
            defaults.timeout.unwrap_or_default().milliseconds(),
            Some(60_000)
        );
        assert!(!defaults.collect_phase_timestamps);
        for (input, expected) in [(0_i64, None), (86_400_001, Some(86_400_001))] {
            let options =
                staged_options(Some("write"), Some(BigInt::from(input)), Some(true)).unwrap();
            assert_eq!(options.timeout.unwrap().milliseconds(), expected);
            assert!(options.collect_phase_timestamps);
        }
        assert!(staged_options(None, Some(BigInt::from(-1_i64)), None).is_err());
        let maximum = staged_options(None, Some(BigInt::from(u64::MAX)), None).unwrap();
        assert_eq!(maximum.timeout.unwrap().milliseconds(), Some(u64::MAX));
    }
}
