//! Immutable generated migration-catalog inspection for Node.

use type_bridge_contract::error_code::ErrorCode;
mod user_steps;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::Instrument as _;

use napi::bindgen_prelude::{Env, Error, Function, Object, Promise, Result, Unknown};
use napi_derive::napi;
use type_bridge_schema::{ManagedDeltaContext, SafetyClass, decode_schema_authority};
use type_bridge_schema_migration::{
    MigrationApplyApproval, MigrationApplyPlanError, MigrationApplyTarget, MigrationCatalog,
    MigrationSafetyPolicy, SafetyPolicyDecision, VerifiedMigrationApplyPlan,
    VerifiedMigrationRollbackPlan, migration_runtime_capability_vocabulary,
};

use crate::NodeDatabase;

/// Wakeable cancellation owner for migration execution.
#[napi]
pub struct NodeMigrationCancellation {
    inner: type_bridge_schema_migration::MigrationCancellation,
}

impl NodeMigrationCancellation {
    pub(crate) fn inner(&self) -> type_bridge_schema_migration::MigrationCancellation {
        self.inner.clone()
    }
}

#[napi]
impl NodeMigrationCancellation {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            inner: type_bridge_schema_migration::MigrationCancellation::default(),
        }
    }

    #[napi]
    pub fn cancel(&self) {
        self.inner.cancel();
    }

    #[napi(getter)]
    pub fn cancelled(&self) -> bool {
        self.inner.is_cancelled()
    }
}

impl Default for NodeMigrationCancellation {
    fn default() -> Self {
        Self::new()
    }
}

/// Tighten-only migration execution ceilings.
#[napi]
pub struct NodeMigrationExecutionResources {
    inner: type_bridge_schema_migration::MigrationExecutionResourceLimits,
}

#[napi]
impl NodeMigrationExecutionResources {
    #[napi(constructor)]
    pub fn new(transaction_groups: u32, backfill_observations: u32) -> Self {
        Self {
            inner: type_bridge_schema_migration::MigrationExecutionResourceLimits::tightened(
                transaction_groups as usize,
                backfill_observations as usize,
            ),
        }
    }

    #[napi(getter)]
    pub fn transaction_groups(&self) -> u32 {
        bounded_u32(self.inner.transaction_groups())
    }

    #[napi(getter)]
    pub fn backfill_observations(&self) -> u32 {
        bounded_u32(self.inner.backfill_observations())
    }
}

#[napi(object)]
pub struct NodeMigrationIdentity {
    pub app_label: String,
    pub name: String,
}

#[napi(object)]
pub struct NodeMigrationHistoryEntry {
    pub id: NodeMigrationIdentity,
    pub parents: Vec<NodeMigrationIdentity>,
    pub manifest_digest: String,
    pub step_count: u32,
    pub safety: String,
    pub reversible: bool,
}

#[napi(object)]
pub struct NodeMigrationVerificationFinding {
    pub kind: String,
    pub pending: Vec<NodeMigrationIdentity>,
    pub diagnostic_code: Option<String>,
}

#[napi(object)]
pub struct NodeMigrationVerificationReport {
    pub clean: bool,
    pub findings: Vec<NodeMigrationVerificationFinding>,
    pub applied_frontier: Vec<NodeMigrationIdentity>,
}

#[napi(object)]
pub struct NodeMigrationExecutionReport {
    pub direction: String,
    pub status: String,
    pub migration_id: Option<NodeMigrationIdentity>,
    pub position_kind: Option<String>,
    pub position_ordinal: Option<u32>,
    pub diagnostic_category: Option<String>,
    pub diagnostic_code: Option<String>,
    pub backfills: Vec<NodeMigrationBackfillObservation>,
}

#[napi(object)]
pub struct NodeMigrationBackfillObservation {
    pub migration_id: NodeMigrationIdentity,
    pub operation_ordinal: u32,
    pub manifest_step_index: u32,
    pub plan_fingerprint: String,
    pub direction: String,
    pub matched: i64,
    pub changed: i64,
    pub skipped: i64,
    pub transaction_groups: u32,
}

/// Generated-package-owned, source-free migration catalog.
#[napi]
pub struct NodeMigrationCatalog {
    user_steps: std::sync::Mutex<user_steps::UserSteps>,
    inner: MigrationCatalog,
}

#[napi]
impl NodeMigrationCatalog {
    #[napi]
    pub fn register(
        &self,
        step_id: String,
        forward: Function<'_, crate::NodeRustTransactionContext, Promise<()>>,
        reverse: Option<Function<'_, crate::NodeRustTransactionContext, Promise<()>>>,
    ) -> Result<()> {
        self.user_steps
            .lock()
            .expect("migration callback registry")
            .register(&step_id, forward, reverse)
    }

    #[napi]
    pub fn fingerprint_json(&self) -> Result<String> {
        serde_json::to_string(self.inner.fingerprint())
            .map_err(|_| catalog_error(ErrorCode::MIGRATION_CATALOG_ENCODING_FAILED))
    }

    #[napi(getter)]
    pub fn length(&self) -> u32 {
        u32::try_from(self.inner.entries().len()).expect("bundle entry limit fits u32")
    }

    #[napi]
    pub fn is_empty(&self) -> bool {
        self.inner.entries().is_empty()
    }

    #[napi]
    pub fn heads(&self) -> Vec<NodeMigrationIdentity> {
        self.inner.heads().iter().map(migration_identity).collect()
    }

    #[napi]
    pub fn entry(&self, index: u32) -> Option<NodeMigrationHistoryEntry> {
        self.inner.entries().get(index as usize).map(|entry| {
            let manifest = entry.manifest();
            NodeMigrationHistoryEntry {
                id: migration_identity(manifest.id()),
                parents: manifest.parents().iter().map(migration_identity).collect(),
                manifest_digest: entry.manifest_digest().to_hex(),
                step_count: u32::try_from(manifest.steps().len())
                    .expect("manifest step limit fits u32"),
                safety: safety_name(manifest.safety()).to_owned(),
                reversible: manifest.reversible(),
            }
        })
    }

    #[napi]
    pub fn preview_apply(
        &self,
        applied: Vec<NodeMigrationIdentity>,
        targets: Option<Vec<NodeMigrationIdentity>>,
    ) -> Result<NodeMigrationPreview> {
        let target = match targets {
            None => MigrationApplyTarget::DefaultHead,
            Some(targets) => MigrationApplyTarget::Explicit(migration_set(targets)?),
        };
        self.inner
            .preview_apply(&migration_set(applied)?, &target)
            .map(|plan| NodeMigrationPreview {
                inner: Arc::new(NodeMigrationPreviewState {
                    catalog: self.inner.clone(),
                    user_steps: self
                        .user_steps
                        .lock()
                        .expect("migration callback registry")
                        .clone(),
                    plan: NodeMigrationPreviewInner::Apply(plan),
                }),
            })
            .map_err(plan_error)
    }

    #[napi]
    pub fn preview_rollback(
        &self,
        applied: Vec<NodeMigrationIdentity>,
        removals: Vec<NodeMigrationIdentity>,
    ) -> Result<NodeMigrationPreview> {
        self.inner
            .preview_rollback(&migration_set(applied)?, &migration_set(removals)?)
            .map(|plan| NodeMigrationPreview {
                inner: Arc::new(NodeMigrationPreviewState {
                    catalog: self.inner.clone(),
                    user_steps: self
                        .user_steps
                        .lock()
                        .expect("migration callback registry")
                        .clone(),
                    plan: NodeMigrationPreviewInner::Rollback(plan),
                }),
            })
            .map_err(plan_error)
    }

    #[napi]
    pub fn verify(&self, database: &NodeDatabase) -> Result<NodeMigrationVerificationReport> {
        let (database, runtime) = database.handles();
        runtime
            .block_on(type_bridge_schema_migration_typedb::verify_catalog_state(
                database,
                &self.inner,
            ))
            .map(verification_report)
            .map_err(|error| {
                catalog_error(
                    ErrorCode::find(error.code().as_str()).unwrap_or(ErrorCode::INTERNAL_FAILURE),
                )
            })
    }

    #[napi]
    pub fn applied_migrations(
        &self,
        database: &NodeDatabase,
    ) -> Result<Vec<NodeMigrationIdentity>> {
        let (database, runtime) = database.handles();
        runtime
            .block_on(
                type_bridge_schema_migration_typedb::load_catalog_applied_migrations(
                    database,
                    &self.inner,
                ),
            )
            .map(|identities| identities.iter().map(migration_identity).collect())
            .map_err(|error| {
                catalog_error(
                    ErrorCode::find(error.code().as_str()).unwrap_or(ErrorCode::INTERNAL_FAILURE),
                )
            })
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
enum NodeMigrationPreviewInner {
    Apply(VerifiedMigrationApplyPlan),
    Rollback(VerifiedMigrationRollbackPlan),
}

struct NodeMigrationPreviewState {
    user_steps: user_steps::UserSteps,
    catalog: MigrationCatalog,
    plan: NodeMigrationPreviewInner,
}

/// Immutable provider-free forward or rollback preview.
#[napi]
pub struct NodeMigrationPreview {
    inner: Arc<NodeMigrationPreviewState>,
}

#[napi]
impl NodeMigrationPreview {
    #[napi(getter)]
    pub fn direction(&self) -> &'static str {
        match self.inner.plan {
            NodeMigrationPreviewInner::Apply(_) => "apply",
            NodeMigrationPreviewInner::Rollback(_) => "rollback",
        }
    }

    #[napi(getter)]
    pub fn execution_authorized(&self) -> bool {
        match &self.inner.plan {
            NodeMigrationPreviewInner::Apply(plan) => plan.execution_authorized(),
            NodeMigrationPreviewInner::Rollback(plan) => plan.execution_authorized(),
        }
    }

    #[napi]
    pub fn migration_count(&self) -> u32 {
        bounded_u32(match &self.inner.plan {
            NodeMigrationPreviewInner::Apply(plan) => plan.migrations().len(),
            NodeMigrationPreviewInner::Rollback(plan) => plan.rollbacks().len(),
        })
    }

    #[napi]
    pub fn migration(&self, index: u32) -> Option<NodeMigrationPreviewEntry> {
        match &self.inner.plan {
            NodeMigrationPreviewInner::Apply(plan) => {
                plan.migrations()
                    .get(index as usize)
                    .map(|entry| NodeMigrationPreviewEntry {
                        id: migration_identity(entry.manifest().id()),
                        safety: safety_name(entry.manifest().safety()).to_owned(),
                        step_count: bounded_u32(entry.steps().len()),
                        transaction_group_count: bounded_u32(entry.transaction_groups().len()),
                        backfill_count: bounded_u32(entry.backfill_step_indices().len()),
                        reversible: entry.manifest().reversible(),
                    })
            }
            NodeMigrationPreviewInner::Rollback(plan) => {
                plan.rollbacks()
                    .get(index as usize)
                    .map(|entry| NodeMigrationPreviewEntry {
                        id: migration_identity(entry.manifest().id()),
                        safety: safety_name(entry.rollback_safety()).to_owned(),
                        step_count: bounded_u32(entry.operations().len()),
                        transaction_group_count: bounded_u32(entry.steps().len()),
                        backfill_count: bounded_u32(entry.backfills().len()),
                        reversible: true,
                    })
            }
        }
    }

    #[napi]
    pub fn approval_builder(&self) -> NodeMigrationApprovalBuilder {
        NodeMigrationApprovalBuilder {
            preview: Arc::clone(&self.inner),
            selected: BTreeSet::new(),
        }
    }

    #[napi]
    pub fn authorize(&self, approvals: &NodeMigrationApprovalSet) -> Result<NodeMigrationPlan> {
        if !Arc::ptr_eq(&self.inner, &approvals.preview) {
            return Err(catalog_error(ErrorCode::MIGRATION_APPROVAL_PLAN_MISMATCH));
        }
        let plan = authorize_plan(&self.inner, &approvals.approvals)?;
        Ok(NodeMigrationPlan {
            user_steps: self.inner.user_steps.clone(),
            catalog: Arc::new(self.inner.catalog.clone()),
            plan: Arc::new(plan),
        })
    }
}

#[napi]
pub struct NodeMigrationApprovalBuilder {
    preview: Arc<NodeMigrationPreviewState>,
    selected: BTreeSet<usize>,
}

#[napi]
impl NodeMigrationApprovalBuilder {
    #[napi]
    pub fn approve(&mut self, index: u32) -> Result<()> {
        let index = index as usize;
        let safety = preview_safety(&self.preview.plan, index)
            .ok_or_else(|| catalog_error(ErrorCode::MIGRATION_APPROVAL_INDEX_INVALID))?;
        match MigrationSafetyPolicy::default_policy().decision(safety) {
            SafetyPolicyDecision::RequireApproval => {
                self.selected.insert(index);
                Ok(())
            }
            SafetyPolicyDecision::Allow => {
                Err(catalog_error(ErrorCode::MIGRATION_APPROVAL_NOT_REQUIRED))
            }
            SafetyPolicyDecision::Reject => {
                Err(catalog_error(ErrorCode::MIGRATION_APPROVAL_POLICY_REJECTED))
            }
        }
    }

    #[napi]
    pub fn finish(&self) -> Result<NodeMigrationApprovalSet> {
        Ok(NodeMigrationApprovalSet {
            preview: Arc::clone(&self.preview),
            approvals: exact_approvals(&self.preview.plan, &self.selected)?,
        })
    }
}

#[napi]
pub struct NodeMigrationApprovalSet {
    preview: Arc<NodeMigrationPreviewState>,
    approvals: Vec<MigrationApplyApproval>,
}

#[napi]
impl NodeMigrationApprovalSet {
    #[napi(getter)]
    pub fn length(&self) -> u32 {
        bounded_u32(self.approvals.len())
    }
}

#[napi]
pub struct NodeMigrationPlan {
    user_steps: user_steps::UserSteps,
    catalog: Arc<MigrationCatalog>,
    plan: Arc<NodeMigrationPreviewInner>,
}

#[napi]
impl NodeMigrationPlan {
    #[napi(getter)]
    pub fn execution_authorized(&self) -> bool {
        match self.plan.as_ref() {
            NodeMigrationPreviewInner::Apply(plan) => plan.execution_authorized(),
            NodeMigrationPreviewInner::Rollback(plan) => plan.execution_authorized(),
        }
    }

    #[napi(ts_return_type = "Promise<NodeMigrationExecutionReport>")]
    pub fn execute(
        &self,
        env: Env,
        database: &NodeDatabase,
        holder: String,
    ) -> Result<Object<'static>> {
        self.execute_controlled(env, database, holder, None, None, None)
    }

    #[napi(ts_return_type = "Promise<NodeMigrationExecutionReport>")]
    pub fn execute_controlled(
        &self,
        env: Env,
        database: &NodeDatabase,
        holder: String,
        timeout_milliseconds: Option<napi::bindgen_prelude::BigInt>,
        resources: Option<&NodeMigrationExecutionResources>,
        cancellation: Option<&NodeMigrationCancellation>,
    ) -> Result<Object<'static>> {
        let entry = crate::perf_stages::entry();
        let _entered = entry.enter();
        let timeout_milliseconds = timeout_milliseconds
            .as_ref()
            .map(|value| crate::match_runtime::bigint_u64(value, "timeoutMilliseconds"))
            .transpose()?;
        let deadline = timeout_milliseconds
            .filter(|value| *value != 0)
            .map(|milliseconds| {
                Instant::now()
                    .checked_add(Duration::from_millis(milliseconds))
                    .ok_or_else(|| catalog_error(ErrorCode::MIGRATION_EXECUTION_INVALID_TIMEOUT))
            })
            .transpose()?;
        let control = type_bridge_schema_migration::MigrationExecutionControl::new(
            cancellation
                .map(|value| value.inner.clone())
                .unwrap_or_default(),
            deadline,
            resources.map(|value| value.inner).unwrap_or_default(),
        );
        let holder = type_bridge_schema_migration::LeaseHolderId::new(holder).map_err(|error| {
            catalog_error(
                ErrorCode::find(error.code().as_str()).unwrap_or(ErrorCode::INTERNAL_FAILURE),
            )
        })?;
        let (database, runtime) = database.handles();
        let user_steps = self.user_steps.bind(&runtime)?;
        let catalog = Arc::clone(&self.catalog);
        let plan = Arc::clone(&self.plan);
        crate::proxy_connection_runtime::settle(&env, &runtime, async move {
            match plan.as_ref() {
                NodeMigrationPreviewInner::Apply(plan) => {
                    type_bridge_schema_migration_typedb::execute_catalog_apply_plan_controlled_with_user_steps(
                        database, &catalog, &holder, plan, &control, &user_steps).await
                        .map(type_bridge_schema_migration::MigrationExecutionReport::from_apply)
                }
                NodeMigrationPreviewInner::Rollback(plan) => {
                    type_bridge_schema_migration_typedb::execute_catalog_rollback_plan_controlled_with_user_steps(
                        database, &catalog, &holder, plan, &control, &user_steps).await
                        .map(type_bridge_schema_migration::MigrationExecutionReport::from_rollback)
                }
            }.map(node_execution_report).map_err(|error| {
                if error.code().as_str() == "migration_user_step_failed" {
                    catalog_error_with_message(ErrorCode::find(error.code().as_str()).unwrap_or(ErrorCode::INTERNAL_FAILURE), format!("migration catalog rejected [{}]: {error}", error.code()))
                } else { catalog_error(ErrorCode::find(error.code().as_str()).unwrap_or(ErrorCode::INTERNAL_FAILURE)) }
            })
        }.instrument(entry.clone()))
    }
}

#[napi(object)]
pub struct NodeMigrationPreviewEntry {
    pub id: NodeMigrationIdentity,
    pub safety: String,
    pub step_count: u32,
    pub transaction_group_count: u32,
    pub backfill_count: u32,
    pub reversible: bool,
}

/// Open canonical generated history bytes under their generated schema authority.
#[napi]
pub fn open_migration_catalog(
    env: Env,
    schema_authority: Unknown,
    history_bundle: Unknown,
) -> Result<NodeMigrationCatalog> {
    let schema_authority = crate::plan_runtime::non_shared_buffer(&env, schema_authority)?;
    let history_bundle = crate::plan_runtime::non_shared_buffer(&env, history_bundle)?;
    let capabilities = migration_runtime_capability_vocabulary().map_err(|error| {
        catalog_error(ErrorCode::find(error.code().as_str()).unwrap_or(ErrorCode::INTERNAL_FAILURE))
    })?;
    let authority = decode_schema_authority(schema_authority.as_ref(), &capabilities)
        .map_err(|_| catalog_error(ErrorCode::GENERATED_SCHEMA_AUTHORITY_INVALID))?;
    let context = ManagedDeltaContext::new(
        authority.managed_scope().id().clone(),
        authority.semantic_profile().id().clone(),
        capabilities,
    );
    MigrationCatalog::open(history_bundle.as_ref(), &context)
        .map(|inner| NodeMigrationCatalog {
            inner,
            user_steps: Default::default(),
        })
        .map_err(|error| {
            catalog_error(
                ErrorCode::find(error.code().as_str()).unwrap_or(ErrorCode::INTERNAL_FAILURE),
            )
        })
}

fn migration_identity(id: &type_bridge_contract::migration::MigrationId) -> NodeMigrationIdentity {
    NodeMigrationIdentity {
        app_label: id.app_label().as_str().to_owned(),
        name: id.name().as_str().to_owned(),
    }
}

fn migration_set(
    identities: Vec<NodeMigrationIdentity>,
) -> Result<BTreeSet<type_bridge_contract::migration::MigrationId>> {
    identities
        .into_iter()
        .map(|id| {
            type_bridge_contract::migration::MigrationId::new(id.app_label, id.name).map_err(
                |error| {
                    catalog_error(
                        ErrorCode::find(error.code().as_str())
                            .unwrap_or(ErrorCode::INTERNAL_FAILURE),
                    )
                },
            )
        })
        .collect()
}

fn plan_error(error: MigrationApplyPlanError) -> Error {
    match error {
        MigrationApplyPlanError::Contract(error) => catalog_error(
            ErrorCode::find(error.code().as_str()).unwrap_or(ErrorCode::INTERNAL_FAILURE),
        ),
        MigrationApplyPlanError::Schema(_) => {
            catalog_error(ErrorCode::MIGRATION_PREVIEW_SCHEMA_REPLAY_FAILED)
        }
        MigrationApplyPlanError::Lowering(error) => catalog_error(error.code()),
    }
}

fn preview_safety(plan: &NodeMigrationPreviewInner, index: usize) -> Option<SafetyClass> {
    match plan {
        NodeMigrationPreviewInner::Apply(plan) => plan
            .migrations()
            .get(index)
            .map(|entry| entry.manifest().safety()),
        NodeMigrationPreviewInner::Rollback(plan) => plan
            .rollbacks()
            .get(index)
            .map(|entry| entry.rollback_safety()),
    }
}

fn exact_approvals(
    plan: &NodeMigrationPreviewInner,
    selected: &BTreeSet<usize>,
) -> Result<Vec<MigrationApplyApproval>> {
    selected
        .iter()
        .map(|index| match plan {
            NodeMigrationPreviewInner::Apply(plan) => {
                MigrationApplyApproval::for_manifest(plan.migrations()[*index].manifest())
            }
            NodeMigrationPreviewInner::Rollback(plan) => MigrationApplyApproval::for_rollback(
                plan.rollbacks()[*index].manifest(),
                plan.rollbacks()[*index].rollback_safety(),
            ),
        })
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| {
            catalog_error(
                ErrorCode::find(error.code().as_str()).unwrap_or(ErrorCode::INTERNAL_FAILURE),
            )
        })
}

fn authorize_plan(
    state: &NodeMigrationPreviewState,
    approvals: &[MigrationApplyApproval],
) -> Result<NodeMigrationPreviewInner> {
    let policy = MigrationSafetyPolicy::default_policy();
    match &state.plan {
        NodeMigrationPreviewInner::Apply(plan) => state
            .catalog
            .authorize_apply(
                &plan.applied_migrations().iter().cloned().collect(),
                &MigrationApplyTarget::Explicit(plan.target_frontier().iter().cloned().collect()),
                &policy,
                approvals,
            )
            .map(NodeMigrationPreviewInner::Apply),
        NodeMigrationPreviewInner::Rollback(plan) => state
            .catalog
            .authorize_rollback(
                &plan.applied_basis(),
                &plan
                    .rollbacks()
                    .iter()
                    .map(|entry| entry.manifest().id().clone())
                    .collect(),
                &policy,
                approvals,
            )
            .map(NodeMigrationPreviewInner::Rollback),
    }
    .map_err(plan_error)
}

fn bounded_u32(value: usize) -> u32 {
    u32::try_from(value).expect("canonical migration limit fits u32")
}

fn safety_name(safety: SafetyClass) -> &'static str {
    match safety {
        SafetyClass::FormalOnly => "formal_only",
        SafetyClass::SchemaMetadata => "schema_metadata",
        SafetyClass::Additive => "additive",
        SafetyClass::Conditional => "conditional",
        SafetyClass::BackfillRequired => "backfill_required",
        SafetyClass::Destructive => "destructive",
        SafetyClass::Opaque => "opaque",
        SafetyClass::Unsupported => "unsupported",
    }
}

fn catalog_error(code: ErrorCode) -> Error {
    catalog_error_with_message(code, format!("migration catalog rejected [{code}]"))
}

fn catalog_error_with_message(code: ErrorCode, message: String) -> Error {
    use type_bridge_contract::diagnostic::Diagnostic;

    crate::plan_runtime::napi_error(&Diagnostic::new(code, message))
}

fn node_execution_report(
    report: type_bridge_schema_migration::MigrationExecutionReport,
) -> NodeMigrationExecutionReport {
    use type_bridge_schema_migration::{
        MigrationExecutionDirection, MigrationExecutionReportPosition, MigrationExecutionStatus,
    };
    let direction = match report.direction() {
        MigrationExecutionDirection::Apply => "apply",
        MigrationExecutionDirection::Rollback => "rollback",
    };
    let status = match report.status() {
        MigrationExecutionStatus::Applied => "applied",
        MigrationExecutionStatus::RolledBack => "rolled_back",
        MigrationExecutionStatus::RetrySafe => "retry_safe",
        MigrationExecutionStatus::RequiresExplicitRecovery => "requires_explicit_recovery",
    };
    let (position_kind, position_ordinal) = match report.position() {
        None => (None, None),
        Some(MigrationExecutionReportPosition::TransactionGroup(value)) => (
            Some("transaction_group".to_owned()),
            Some(bounded_u32(value)),
        ),
        Some(MigrationExecutionReportPosition::BackfillStep(value)) => {
            (Some("backfill_step".to_owned()), Some(bounded_u32(value)))
        }
        Some(MigrationExecutionReportPosition::ManifestCheckpoint) => {
            (Some("manifest_checkpoint".to_owned()), None)
        }
        Some(MigrationExecutionReportPosition::RollbackStep(value)) => {
            (Some("rollback_step".to_owned()), Some(bounded_u32(value)))
        }
    };
    NodeMigrationExecutionReport {
        direction: direction.to_owned(),
        status: status.to_owned(),
        migration_id: report.migration_id().map(migration_identity),
        position_kind,
        position_ordinal,
        diagnostic_category: report
            .diagnostic()
            .map(|value| value.category().as_str().to_owned()),
        diagnostic_code: report
            .diagnostic()
            .map(|value| value.code().as_str().to_owned()),
        backfills: report
            .backfills()
            .iter()
            .map(node_backfill_observation)
            .collect(),
    }
}

fn node_backfill_observation(
    observation: &type_bridge_schema_migration::MigrationBackfillObservation,
) -> NodeMigrationBackfillObservation {
    let evidence = observation.evidence();
    let counts = evidence.counts();
    NodeMigrationBackfillObservation {
        migration_id: migration_identity(observation.migration_id()),
        operation_ordinal: bounded_u32(observation.operation_ordinal()),
        manifest_step_index: bounded_u32(observation.manifest_step_index()),
        plan_fingerprint: evidence.plan_fingerprint().digest().to_hex(),
        direction: match evidence.direction() {
            type_bridge_schema_migration::BackfillExecutionDirection::Forward => "forward",
            type_bridge_schema_migration::BackfillExecutionDirection::Reverse => "reverse",
        }
        .to_owned(),
        matched: bounded_i64(counts.matched()),
        changed: bounded_i64(counts.changed()),
        skipped: bounded_i64(counts.skipped()),
        transaction_groups: counts.transaction_groups(),
    }
}

fn bounded_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn verification_report(
    report: type_bridge_schema_migration::MigrationVerifyReport,
) -> NodeMigrationVerificationReport {
    let findings = report
        .findings()
        .iter()
        .map(|finding| {
            use type_bridge_schema_migration::MigrationDriftFinding;
            let (kind, pending, diagnostic_code) = match finding {
                MigrationDriftFinding::AppliedLedger { diagnostic } => (
                    "applied_ledger",
                    Vec::new(),
                    Some(diagnostic.code().as_str().to_owned()),
                ),
                MigrationDriftFinding::LiveSemantics { .. } => ("live_semantics", Vec::new(), None),
                MigrationDriftFinding::DesiredDivergence { .. } => {
                    ("desired_divergence", Vec::new(), None)
                }
                MigrationDriftFinding::PendingMigrations { pending } => (
                    "pending_migrations",
                    pending.iter().map(migration_identity).collect(),
                    None,
                ),
                MigrationDriftFinding::Capabilities { diagnostic } => (
                    "capabilities",
                    Vec::new(),
                    Some(diagnostic.code().as_str().to_owned()),
                ),
            };
            NodeMigrationVerificationFinding {
                kind: kind.to_owned(),
                pending,
                diagnostic_code,
            }
        })
        .collect();
    NodeMigrationVerificationReport {
        clean: report.is_clean(),
        findings,
        applied_frontier: report
            .applied_frontier()
            .iter()
            .map(migration_identity)
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::managed_scope::ManagedScopeId;
    use type_bridge_schema::ManagedDeltaContext;
    use type_bridge_schema_migration::{
        MigrationHistoryGraph, VerifiedMigrationHistoryBundle,
        encode_verified_migration_history_bundle, migration_runtime_capability_vocabulary,
    };

    use super::{NodeMigrationCancellation, NodeMigrationCatalog, NodeMigrationExecutionResources};

    #[test]
    fn node_migration_controls_share_tighten_only_semantics() {
        let cancellation = NodeMigrationCancellation::new();
        assert!(!cancellation.cancelled());
        cancellation.cancel();
        assert!(cancellation.cancelled());

        let resources = NodeMigrationExecutionResources::new(3, u32::MAX);
        assert_eq!(resources.transaction_groups(), 3);
        assert_eq!(
            resources.backfill_observations(),
            u32::try_from(type_bridge_schema_migration::MAX_MIGRATION_BACKFILL_OBSERVATIONS)
                .unwrap()
        );
    }

    #[test]
    fn empty_catalog_has_bounded_immutable_node_shape() {
        let graph = MigrationHistoryGraph::from_verified(std::iter::empty()).unwrap();
        let bundle = VerifiedMigrationHistoryBundle::from_graph(&graph).unwrap();
        let catalog = NodeMigrationCatalog {
            user_steps: Default::default(),
            inner: type_bridge_schema_migration::MigrationCatalog::from_verified_bundle(bundle)
                .unwrap(),
        };

        assert_eq!(catalog.length(), 0);
        assert!(catalog.is_empty());
        assert!(catalog.heads().is_empty());
        assert!(catalog.entry(0).is_none());
        assert!(catalog.fingerprint_json().unwrap().contains("sha256"));
    }

    #[test]
    fn node_preview_owns_exact_approval_and_authorization_chain() {
        let graph = MigrationHistoryGraph::from_verified(std::iter::empty()).unwrap();
        let bundle = VerifiedMigrationHistoryBundle::from_graph(&graph).unwrap();
        let bytes = encode_verified_migration_history_bundle(&bundle).unwrap();
        let context = ManagedDeltaContext::new(
            ManagedScopeId::new("node-migration-approval").unwrap(),
            SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
            migration_runtime_capability_vocabulary().unwrap(),
        );
        let catalog = NodeMigrationCatalog {
            user_steps: Default::default(),
            inner: type_bridge_schema_migration::MigrationCatalog::open(&bytes, &context).unwrap(),
        };
        let preview = catalog.preview_apply(Vec::new(), None).unwrap();
        let approvals = preview.approval_builder().finish().unwrap();
        assert_eq!(approvals.length(), 0);
        assert!(
            preview
                .authorize(&approvals)
                .unwrap()
                .execution_authorized()
        );
        let foreign = catalog.preview_apply(Vec::new(), None).unwrap();
        assert!(foreign.authorize(&approvals).is_err());
    }
}
