//! TypeDB implementation of the provider-neutral fenced execution stores.

mod import;

use crate::wire::{decode_data_event, encode_data_event};
use type_bridge_contract::reserved::DATA_STEP_EVENT_RECORD_KIND;
use type_bridge_schema_migration::{DataStepDirection, DataStepEventRecord};

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(test)]
use type_bridge_core_lib::__internal as tql;

use serde_json::Value;
use sha2::{Digest, Sha256};
use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticCode};
use type_bridge_contract::failure::Failure;
use type_bridge_contract::managed_scope::ManagedScopeId;
use type_bridge_contract::migration::MigrationId;
use type_bridge_contract::query_plan::QueryPlan;
use type_bridge_contract::reserved::TYPEBRIDGE_JOURNAL_DATABASE_SUFFIX;
use type_bridge_contract::schema::{DocumentId, ManagedSchemaState};
use type_bridge_orm::session::DatabaseCreateOutcome;
#[cfg(test)]
use type_bridge_orm::session::backend::QueryResult;
use type_bridge_orm::session::eager::EagerTransaction as Transaction;
use type_bridge_orm::session::staged::{
    CommitError, PendingError, PlanAnswer, TransactionKind, TransactionOptions,
};
use type_bridge_orm::{CommitFailureCertainty, Database, OrmError};
use type_bridge_schema::ManagedDeltaContext;
use type_bridge_schema_compat::typeql_to_declared;
use type_bridge_schema_migration::{
    AppliedRecord, BackfillEventRecord, BackfillExecutionDirection, ExecutionBindingToken,
    ExecutionFence, ExecutionFuture, ExecutionScope, GroupEventRecord, GroupJournalEventKind,
    JournalEntry, JournalSequence, LeaseHolderId, MigrationExecutionControl,
    MigrationExecutionJournal, MigrationLease, MigrationLeaseStore, MigrationProfileBridge,
    OpenPlanRecord, OpenRollbackPlanRecord, PlanRecord, RollbackPlanRecord,
    RollbackStepEventRecord, RolledBackRecord, VerifiedMigrationApplyPlan,
    VerifiedMigrationRollbackPlan, VerifiedMigrationTransactionGroup,
    VerifiedSchemaMigrationManifest, active_applied_entries, await_interruptible_operation,
    verified_manifest_digest,
};

use crate::control_schema::{
    APPLIED_RECORD_KIND, BACKFILL_EVENT_RECORD_KIND, CONTROL_ENTITY, CONTROL_SCOPE,
    EVENT_RECORD_KIND, JOURNAL_CONTROL_SCHEMA_TYPEQL, JOURNAL_ENTITY, JOURNAL_OWNER_ENTITY,
    JOURNAL_OWNER_KEY, JOURNAL_OWNER_MANAGED_DATABASE, JOURNAL_OWNER_MANAGED_SCOPE,
    JOURNAL_OWNER_SINGLETON_KEY, LEASE_FENCE, LEASE_FREE, LEASE_HELD, LEASE_HOLDER, LEASE_STATE,
    MANAGED_FENCE_SCHEMA_TYPEQL, NEXT_SEQUENCE, PLAN_RECORD_KIND, RECORD_KEY, RECORD_KIND,
    RECORD_PAYLOAD, RECORD_PAYLOAD_DIGEST, RECORD_SEQUENCE, ROLLBACK_EVENT_RECORD_KIND,
    ROLLBACK_PLAN_RECORD_KIND, ROLLED_BACK_RECORD_KIND,
};
use crate::data_plan::{self, DataQuery};
use crate::lease_plan::{LeasePlans, LeaseRow};
use crate::observation::{partition_typeql_export, partition_typeql_export_lossless};
use crate::provider::{TypeDbExecutionBinding, require_managed_state_execution_context};
use crate::wire::{
    InspectedLedgerRecord, decode_applied, decode_backfill_event, decode_backfill_event_evidence,
    decode_event, decode_plan, decode_rollback_event, decode_rollback_plan, decode_rolled_back,
    encode_applied, encode_backfill_event, encode_event, encode_plan, encode_rollback_event,
    encode_rollback_plan, encode_rolled_back, inspect_ledger_record, persisted_fence,
};

/// Derive the one-to-one companion journal database name.
///
/// The managed and journal databases are one recovery unit. Operators must
/// back up, restore, clone, and delete the derived pair together; restoring
/// either member alone is unsupported and fails closed through fence or
/// verified-record identity mismatch. The suffix is reserved within a TypeDB
/// deployment: no managed database may use a name that is another managed
/// database's derived journal name.
#[must_use]
pub fn derived_journal_database_name(managed_database_name: &str) -> String {
    format!("{managed_database_name}{TYPEBRIDGE_JOURNAL_DATABASE_SUFFIX}")
}

/// Read-only classification of one exact bound managed/journal pair.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManagedDatabasePairState {
    /// Neither database exists.
    Absent,
    /// Only a standalone managed database without TypeBridge control schema exists.
    StandaloneManaged,
    /// An exact old pair is usable; migration writes must first import its journal.
    ImportPending,
    /// Both databases exist and the journal owner binds this exact pair and scope.
    OwnedPair,
    /// Only the exact owner-verified journal remains.
    OwnedJournalOrphan,
}

/// Normalized outcome of creating the managed member of one verified pair.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManagedDatabasePairCreateOutcome {
    /// This operation created the managed database.
    Created,
    /// The managed database already existed or a concurrent creator won.
    AlreadyExists,
}

/// Terminal result of one explicitly admitted pair deletion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManagedDatabasePairDeleteOutcome {
    /// Neither member existed when execution began.
    AlreadyAbsent,
    /// A standalone bound managed database was deleted.
    DeletedStandaloneManaged,
    /// The owner-verified journal was deleted before its managed database.
    DeletedOwnedPair,
    /// An owner-verified orphan journal was removed.
    DeletedOwnedJournalOrphan,
}

/// Bound administration authority for exactly one managed database and derived journal.
#[derive(Clone)]
pub struct ManagedDatabasePairAdministrator {
    inner: Arc<ManagedDatabasePairAdministratorInner>,
}

struct ManagedDatabasePairAdministratorInner {
    managed_database: Arc<Database>,
    journal_database: Arc<Database>,
    managed_scope_id: ManagedScopeId,
}

impl ManagedDatabasePairAdministrator {
    /// Bind one managed database and its reserved journal through one backend.
    pub fn from_managed_database(
        managed_database: Arc<Database>,
        managed_scope_id: ManagedScopeId,
    ) -> Result<Self, Diagnostic> {
        let journal_database = Arc::new(managed_database.derived_journal_database());
        Self::new(managed_database, journal_database, managed_scope_id)
    }

    /// Bind exact provider authority, derived names, and managed scope without I/O.
    pub fn new(
        managed_database: Arc<Database>,
        journal_database: Arc<Database>,
        managed_scope_id: ManagedScopeId,
    ) -> Result<Self, Diagnostic> {
        require_migration_database_pair_identity(&managed_database, &journal_database)?;
        Ok(Self {
            inner: Arc::new(ManagedDatabasePairAdministratorInner {
                managed_database,
                journal_database,
                managed_scope_id,
            }),
        })
    }

    /// Inspect the complete pair and validate journal ownership without mutation.
    pub async fn inspect(&self) -> Result<ManagedDatabasePairState, Diagnostic> {
        let managed_exists = self
            .inner
            .managed_database
            .database_exists()
            .await
            .map_err(map_orm_error)?;
        let journal_exists = self
            .inner
            .journal_database
            .database_exists()
            .await
            .map_err(map_orm_error)?;
        let legacy_exists = import::legacy_journal_present(
            &self.inner.managed_database,
            &self.inner.managed_scope_id,
        )
        .await?;
        if !journal_exists {
            if !managed_exists {
                if legacy_exists {
                    return Ok(ManagedDatabasePairState::OwnedJournalOrphan);
                }
                return Ok(ManagedDatabasePairState::Absent);
            }
            let export = self
                .inner
                .managed_database
                .schema_text()
                .await
                .map_err(map_orm_error)?;
            if legacy_exists
                && matches!(
                    type_bridge_schema_compat::import_legacy_fence_schema_presence(&export),
                    Ok(type_bridge_schema_compat::LiveQueryControlPresence::ManagedFence)
                )
            {
                return Ok(ManagedDatabasePairState::ImportPending);
            }
            if export.contains(crate::TYPEBRIDGE_INTERNAL_PREFIX) {
                return Err(failure(
                    DiagnosticCategory::Integrity,
                    "migration_typedb_managed_pair_incomplete",
                    "managed database carries TypeBridge control state but its journal is absent; to finish an interrupted pair deletion, use bare Database.delete_database()",
                ));
            }
            return Ok(ManagedDatabasePairState::StandaloneManaged);
        }
        self.require_exact_journal_owner().await?;
        Ok(if managed_exists {
            ManagedDatabasePairState::OwnedPair
        } else {
            ManagedDatabasePairState::OwnedJournalOrphan
        })
    }

    /// Inspect the pair while honoring cancellation and an absolute deadline.
    pub async fn inspect_controlled(
        &self,
        control: &MigrationExecutionControl,
    ) -> Result<ManagedDatabasePairState, Diagnostic> {
        await_interruptible_operation(control, self.inspect()).await
    }

    /// Return whether the exact bound managed database exists.
    pub async fn database_exists(&self) -> Result<bool, Diagnostic> {
        self.inner
            .managed_database
            .database_exists()
            .await
            .map_err(map_orm_error)
    }

    /// Check existence while honoring cancellation and an absolute deadline.
    pub async fn database_exists_controlled(
        &self,
        control: &MigrationExecutionControl,
    ) -> Result<bool, Diagnostic> {
        await_interruptible_operation(control, self.database_exists()).await
    }

    /// Create the managed member only after validating the complete pair state.
    pub async fn create_database_outcome(
        &self,
    ) -> Result<ManagedDatabasePairCreateOutcome, Diagnostic> {
        match self.inspect().await? {
            ManagedDatabasePairState::StandaloneManaged
            | ManagedDatabasePairState::OwnedPair
            | ManagedDatabasePairState::ImportPending => {
                Ok(ManagedDatabasePairCreateOutcome::AlreadyExists)
            }
            ManagedDatabasePairState::Absent | ManagedDatabasePairState::OwnedJournalOrphan => self
                .inner
                .managed_database
                .create_database_outcome()
                .await
                .map(|outcome| match outcome {
                    DatabaseCreateOutcome::Created => ManagedDatabasePairCreateOutcome::Created,
                    DatabaseCreateOutcome::AlreadyExists => {
                        ManagedDatabasePairCreateOutcome::AlreadyExists
                    }
                })
                .map_err(map_orm_error),
        }
    }

    /// Create the managed member with interruptible inspection and safe dispatch.
    pub async fn create_database_outcome_controlled(
        &self,
        control: &MigrationExecutionControl,
    ) -> Result<ManagedDatabasePairCreateOutcome, Diagnostic> {
        match self.inspect_controlled(control).await? {
            ManagedDatabasePairState::StandaloneManaged
            | ManagedDatabasePairState::OwnedPair
            | ManagedDatabasePairState::ImportPending => {
                Ok(ManagedDatabasePairCreateOutcome::AlreadyExists)
            }
            ManagedDatabasePairState::Absent | ManagedDatabasePairState::OwnedJournalOrphan => {
                control.check()?;
                self.inner
                    .managed_database
                    .create_database_outcome()
                    .await
                    .map(|outcome| match outcome {
                        DatabaseCreateOutcome::Created => ManagedDatabasePairCreateOutcome::Created,
                        DatabaseCreateOutcome::AlreadyExists => {
                            ManagedDatabasePairCreateOutcome::AlreadyExists
                        }
                    })
                    .map_err(map_orm_error)
            }
        }
    }

    /// Create an explicit destructive plan after a complete owner-verified inspection.
    pub async fn plan_delete(&self) -> Result<ManagedDatabasePairDeletionPlan, Diagnostic> {
        let inspected = self.inspect().await?;
        Ok(ManagedDatabasePairDeletionPlan {
            administrator: self.clone(),
            inspected,
        })
    }

    /// Build a deletion plan while honoring cancellation and an absolute deadline.
    pub async fn plan_delete_controlled(
        &self,
        control: &MigrationExecutionControl,
    ) -> Result<ManagedDatabasePairDeletionPlan, Diagnostic> {
        let inspected = self.inspect_controlled(control).await?;
        Ok(ManagedDatabasePairDeletionPlan {
            administrator: self.clone(),
            inspected,
        })
    }

    async fn delete_legacy_journal(&self) -> Result<(), Diagnostic> {
        if import::legacy_journal_present(
            &self.inner.managed_database,
            &self.inner.managed_scope_id,
        )
        .await?
        {
            self.inner
                .managed_database
                .derived_legacy_journal_database()
                .delete_database_outcome()
                .await
                .map_err(map_orm_error)?;
        }
        Ok(())
    }

    async fn require_exact_journal_owner(&self) -> Result<(), Diagnostic> {
        let export = self
            .inner
            .journal_database
            .schema_text()
            .await
            .map_err(map_orm_error)?;
        if journal_schema_state(&export)? != JournalSchemaState::Exact {
            return Err(failure(
                DiagnosticCategory::Integrity,
                "migration_typedb_journal_control_schema_absent",
                "existing journal database has no exact owned migration control schema",
            ));
        }
        let mut transaction = Transaction::open(
            &self.inner.journal_database,
            TransactionKind::Read,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        let result = require_journal_owner(
            &mut transaction,
            self.inner.managed_database.database_name(),
            &self.inner.managed_scope_id,
        )
        .await;
        let close = transaction.close().await.map_err(map_orm_error);
        match (result, close) {
            (Err(error), _) => Err(error),
            (Ok(()), Err(error)) => Err(error),
            (Ok(()), Ok(())) => Ok(()),
        }
    }
}

/// Explicit single-use destructive admission bound to one inspected pair state.
pub struct ManagedDatabasePairDeletionPlan {
    administrator: ManagedDatabasePairAdministrator,
    inspected: ManagedDatabasePairState,
}

impl ManagedDatabasePairDeletionPlan {
    /// Return the exact state that was admitted before destructive dispatch.
    pub const fn inspected_state(&self) -> ManagedDatabasePairState {
        self.inspected
    }

    /// Revalidate and delete the current pair before its retained old journal.
    pub async fn execute(self) -> Result<ManagedDatabasePairDeleteOutcome, Diagnostic> {
        let current = self.administrator.inspect().await?;
        if current != self.inspected {
            return Err(failure(
                DiagnosticCategory::Integrity,
                "migration_typedb_pair_changed_after_delete_preview",
                "database pair changed after destructive admission; inspect and approve again",
            ));
        }
        self.delete_inspected(current).await
    }

    /// Revalidate interruptibly, then execute deletion without masking its outcome.
    pub async fn execute_controlled(
        self,
        control: &MigrationExecutionControl,
    ) -> Result<ManagedDatabasePairDeleteOutcome, Diagnostic> {
        let current = self.administrator.inspect_controlled(control).await?;
        if current != self.inspected {
            return Err(failure(
                DiagnosticCategory::Integrity,
                "migration_typedb_pair_changed_after_delete_preview",
                "database pair changed after destructive admission; inspect and approve again",
            ));
        }
        control.check()?;
        self.delete_inspected(current).await
    }

    async fn delete_inspected(
        &self,
        current: ManagedDatabasePairState,
    ) -> Result<ManagedDatabasePairDeleteOutcome, Diagnostic> {
        let outcome = match current {
            ManagedDatabasePairState::ImportPending => {
                self.administrator
                    .inner
                    .managed_database
                    .delete_database_outcome()
                    .await
                    .map_err(map_orm_error)?;
                ManagedDatabasePairDeleteOutcome::DeletedOwnedPair
            }
            ManagedDatabasePairState::Absent => ManagedDatabasePairDeleteOutcome::AlreadyAbsent,
            ManagedDatabasePairState::StandaloneManaged => {
                self.administrator
                    .inner
                    .managed_database
                    .delete_database_outcome()
                    .await
                    .map_err(map_orm_error)?;
                ManagedDatabasePairDeleteOutcome::DeletedStandaloneManaged
            }
            ManagedDatabasePairState::OwnedJournalOrphan => {
                self.administrator
                    .inner
                    .journal_database
                    .delete_database_outcome()
                    .await
                    .map_err(map_orm_error)?;
                ManagedDatabasePairDeleteOutcome::DeletedOwnedJournalOrphan
            }
            ManagedDatabasePairState::OwnedPair => {
                self.administrator.require_exact_journal_owner().await?;
                self.administrator
                    .inner
                    .journal_database
                    .delete_database_outcome()
                    .await
                    .map_err(map_orm_error)?;
                self.administrator
                    .inner
                    .managed_database
                    .delete_database_outcome()
                    .await
                    .map_err(map_orm_error)?;
                ManagedDatabasePairDeleteOutcome::DeletedOwnedPair
            }
        };
        self.administrator.delete_legacy_journal().await?;
        Ok(outcome)
    }
}

/// Require the immutable provider authority and names of one migration pair.
///
/// This consumes only in-memory handle identity and performs no provider I/O.
pub(crate) fn require_migration_database_pair_identity(
    managed_database: &Database,
    journal_database: &Database,
) -> Result<(), Diagnostic> {
    if !managed_database.shares_connection_authority_with(journal_database) {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            "migration_typedb_database_authority_mismatch",
            "managed and journal databases must share one provider connection authority",
        ));
    }
    if managed_database.database_name() == journal_database.database_name() {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            "migration_typedb_database_pair_alias",
            "managed and journal databases must be distinct",
        ));
    }
    let expected = derived_journal_database_name(managed_database.database_name());
    if journal_database.database_name() != expected {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            "migration_typedb_journal_database_name_mismatch",
            "journal database name is not the one-to-one derivative of the managed database",
        )
        .with_detail(
            "managed_database",
            managed_database.database_name().to_owned(),
        )
        .with_detail("expected_journal_database", expected)
        .with_detail(
            "actual_journal_database",
            journal_database.database_name().to_owned(),
        ));
    }
    Ok(())
}

/// Verified historical manifest catalog used to rederive applied records.
pub struct VerifiedMigrationCatalog<'a> {
    manifests: BTreeMap<MigrationId, &'a VerifiedSchemaMigrationManifest>,
}

impl<'a> VerifiedMigrationCatalog<'a> {
    /// Build a duplicate-free catalog of independently verified manifests.
    pub fn new(
        manifests: impl IntoIterator<Item = &'a VerifiedSchemaMigrationManifest>,
    ) -> Result<Self, Diagnostic> {
        let mut indexed = BTreeMap::new();
        for manifest in manifests {
            verified_manifest_digest(manifest)?;
            if indexed.insert(manifest.id().clone(), manifest).is_some() {
                return Err(failure(
                    DiagnosticCategory::InvalidContract,
                    "migration_typedb_duplicate_catalog_id",
                    "verified migration catalog contains a duplicate migration identity",
                ));
            }
        }
        Ok(Self { manifests: indexed })
    }

    fn get(&self, id: &MigrationId) -> Option<&'a VerifiedSchemaMigrationManifest> {
        self.manifests.get(id).copied()
    }

    fn values(&self) -> impl ExactSizeIterator<Item = &'a VerifiedSchemaMigrationManifest> + '_ {
        self.manifests.values().copied()
    }

    /// Require every catalog manifest to execute under `context`.
    ///
    /// A history may cross one profile-upgrade bridge. The bridge's ancestors
    /// stay on the profile it moves from and are checked under that profile;
    /// every other manifest, including the bridge itself, binds `context`.
    fn require_execution_context(&self, context: &ManagedDeltaContext) -> Result<(), Diagnostic> {
        let bridge = self.profile_bridge_with_ancestors()?;
        for manifest in self.values() {
            require_catalog_manifest_execution_context(manifest, bridge.as_ref(), context)?;
        }
        Ok(())
    }

    /// Return the catalog's single profile bridge and its ancestors.
    fn profile_bridge_with_ancestors(
        &self,
    ) -> Result<Option<ProfileBridgeLineage<'a>>, Diagnostic> {
        let mut bridges = self
            .values()
            .filter(|manifest| manifest.is_profile_bridge());
        let bridge = bridges.next();
        if bridges.next().is_some() {
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_typedb_catalog_multiple_profile_bridges",
                "verified migration catalog crosses more than one profile-upgrade bridge",
            ));
        }
        Ok(bridge.map(|bridge| (bridge, self.ancestors(bridge))))
    }

    fn ancestors(&self, manifest: &VerifiedSchemaMigrationManifest) -> BTreeSet<MigrationId> {
        let mut seen = BTreeSet::new();
        let mut stack = manifest.parents().iter().collect::<Vec<_>>();
        while let Some(id) = stack.pop() {
            if seen.insert(id.clone())
                && let Some(parent) = self.get(id)
            {
                stack.extend(parent.parents());
            }
        }
        seen
    }
}

/// A catalog's profile bridge and the identities of its ancestors.
type ProfileBridgeLineage<'a> = (&'a VerifiedSchemaMigrationManifest, BTreeSet<MigrationId>);

/// Check one catalog manifest and return the context it executes under.
///
/// A bridge ancestor stays on the profile the bridge moves from and executes
/// under that profile; every other manifest, including the bridge, executes
/// under `context`.
fn require_catalog_manifest_execution_context(
    manifest: &VerifiedSchemaMigrationManifest,
    bridge: Option<&ProfileBridgeLineage<'_>>,
    context: &ManagedDeltaContext,
) -> Result<Option<ManagedDeltaContext>, Diagnostic> {
    match bridge {
        Some((bridge, ancestors)) if ancestors.contains(manifest.id()) => {
            require_bridge_ancestor_execution_context(manifest, bridge, context)?;
            Ok(Some(profile_bridge_source_context(
                bridge
                    .profile_bridge()
                    .expect("the catalog lineage holds a profile bridge"),
                context,
            )))
        }
        _ => require_manifest_execution_context(manifest, context).map(|()| None),
    }
}

/// The context a profile bridge's source state, and every bridge ancestor,
/// was verified under: the execution scope and capabilities on the older
/// profile the bridge moves from.
fn profile_bridge_source_context(
    bridge: &MigrationProfileBridge,
    context: &ManagedDeltaContext,
) -> ManagedDeltaContext {
    ManagedDeltaContext::new(
        context.scope_id().clone(),
        bridge.from_semantic_profile().id().clone(),
        context.available_capabilities().clone(),
    )
}

fn require_bridge_ancestor_execution_context(
    manifest: &VerifiedSchemaMigrationManifest,
    bridge: &VerifiedSchemaMigrationManifest,
    context: &ManagedDeltaContext,
) -> Result<(), Diagnostic> {
    let profile_bridge = bridge
        .profile_bridge()
        .expect("caller passes the catalog's profile bridge");
    if manifest.lowering_profile() != profile_bridge.from_lowering_profile() {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            "migration_typedb_manifest_lowering_profile_mismatch",
            "a profile bridge ancestor differs from the lowering profile the bridge moves from",
        )
        .with_detail("migration_id", migration_id_text(manifest.id())));
    }
    require_manifest_execution_context(
        manifest,
        &profile_bridge_source_context(profile_bridge, context),
    )
}

fn migration_id_text(id: &MigrationId) -> String {
    format!("{}/{}", id.app_label(), id.name())
}

fn require_manifest_execution_context(
    manifest: &VerifiedSchemaMigrationManifest,
    context: &ManagedDeltaContext,
) -> Result<(), Diagnostic> {
    if manifest.managed_scope().id() != context.scope_id() {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            "migration_typedb_manifest_scope_mismatch",
            "verified migration manifest differs from the store execution scope",
        )
        .with_detail("migration_id", migration_id_text(manifest.id()))
        .with_detail(
            "manifest_scope",
            manifest.managed_scope().id().as_str().to_owned(),
        )
        .with_detail("execution_scope", context.scope_id().as_str().to_owned()));
    }
    if manifest.semantic_profile().id() != context.semantic_profile() {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            "migration_typedb_manifest_semantic_profile_mismatch",
            "verified migration manifest differs from the store semantic profile",
        )
        .with_detail("migration_id", migration_id_text(manifest.id()))
        .with_detail(
            "manifest_semantic_profile",
            manifest.semantic_profile().id().as_str().to_owned(),
        )
        .with_detail(
            "execution_semantic_profile",
            context.semantic_profile().as_str().to_owned(),
        ));
    }
    manifest
        .required_capabilities()
        .ensure_supported_by(context.available_capabilities())
        .map_err(|error| error.with_detail("migration_id", migration_id_text(manifest.id())))?;
    // A profile bridge is the one manifest whose source state is on another
    // profile: the older one it moves from. It carries no steps.
    let bridge_source = manifest
        .profile_bridge()
        .map(|bridge| profile_bridge_source_context(bridge, context));
    require_managed_state_execution_context(
        manifest.source_state(),
        bridge_source.as_ref().unwrap_or(context),
        "manifest_source",
    )?;
    require_managed_state_execution_context(manifest.target_state(), context, "manifest_target")?;
    for step in manifest.steps() {
        step.required_capabilities()
            .ensure_supported_by(context.available_capabilities())
            .map_err(|error| error.with_detail("migration_id", migration_id_text(manifest.id())))?;
        if let Some(schema_step) = step.as_schema_delta() {
            require_managed_state_execution_context(
                schema_step.delta().source(),
                context,
                "manifest_step_source",
            )?;
            require_managed_state_execution_context(
                schema_step.delta().target(),
                context,
                "manifest_step_target",
            )?;
        }
    }
    Ok(())
}

fn require_state_if_present(
    state: Option<&ManagedSchemaState>,
    context: &ManagedDeltaContext,
    state_role: &'static str,
) -> Result<(), Diagnostic> {
    if let Some(state) = state {
        require_managed_state_execution_context(state, context, state_role)?;
    }
    Ok(())
}

fn require_lowering_execution_context(
    lowering: &type_bridge_schema_migration::SchemaLoweringPlan,
    manifest: &VerifiedSchemaMigrationManifest,
    context: &ManagedDeltaContext,
    source_role: &'static str,
    target_role: &'static str,
) -> Result<(), Diagnostic> {
    if lowering.profile_id() != manifest.lowering_profile().id()
        || lowering.profile_fingerprint() != manifest.lowering_profile().fingerprint()
    {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "migration_typedb_lowering_profile_mismatch",
            "verified migration lowering differs from its manifest profile binding",
        )
        .with_detail("migration_id", migration_id_text(manifest.id())));
    }
    require_managed_state_execution_context(lowering.delta().source(), context, source_role)?;
    require_managed_state_execution_context(lowering.delta().target(), context, target_role)?;
    for unit in lowering.units() {
        unit.required_capabilities()
            .ensure_supported_by(context.available_capabilities())
            .map_err(|error| error.with_detail("migration_id", migration_id_text(manifest.id())))?;
    }
    Ok(())
}

/// Require every plan manifest, step and endpoint state to execute under
/// `context`, or, for an ancestor of the catalog's profile bridge replayed
/// into a new database, under the older profile the bridge moves from.
fn require_apply_plan_execution_context(
    plan: &VerifiedMigrationApplyPlan,
    context: &ManagedDeltaContext,
    bridge: Option<&ProfileBridgeLineage<'_>>,
) -> Result<(), Diagnostic> {
    plan.required_capabilities()
        .ensure_supported_by(context.available_capabilities())?;
    let mut contexts = Vec::with_capacity(plan.migrations().len());
    for migration in plan.migrations() {
        contexts.push(require_catalog_manifest_execution_context(
            migration.manifest(),
            bridge,
            context,
        )?);
    }
    // The plan source is the first manifest's source on its own profile,
    // except a plan that starts at the bridge, which starts at its target.
    let source_context = contexts.first().and_then(Option::as_ref).unwrap_or(context);
    let target_context = contexts.last().and_then(Option::as_ref).unwrap_or(context);
    require_state_if_present(plan.source_state(), source_context, "apply_plan_source")?;
    require_state_if_present(plan.target_state(), target_context, "apply_plan_target")?;
    for (migration, own_context) in plan.migrations().iter().zip(&contexts) {
        let manifest = migration.manifest();
        let context = own_context.as_ref().unwrap_or(context);
        for step in migration.steps() {
            step.step()
                .required_capabilities()
                .ensure_supported_by(context.available_capabilities())
                .map_err(|error| {
                    error.with_detail("migration_id", migration_id_text(manifest.id()))
                })?;
            if let Some(validated) = step.validated_assertion() {
                require_managed_state_execution_context(
                    validated.source_state(),
                    context,
                    "apply_assertion_source",
                )?;
            }
            if let Some(lowering) = step.lowering() {
                require_lowering_execution_context(
                    lowering,
                    manifest,
                    context,
                    "apply_group_source",
                    "apply_group_target",
                )?;
            }
        }
        for group in migration.transaction_groups() {
            let Some(step) = migration.steps().get(group.schema_delta_step_index()) else {
                return Err(failure(
                    DiagnosticCategory::Integrity,
                    "migration_typedb_transaction_group_out_of_bounds",
                    "verified transaction group does not name a plan step",
                )
                .with_detail("migration_id", migration_id_text(manifest.id())));
            };
            let Some(lowering) = step.lowering() else {
                return Err(failure(
                    DiagnosticCategory::Integrity,
                    "migration_typedb_transaction_group_missing_delta",
                    "verified transaction group does not end in schema-delta evidence",
                )
                .with_detail("migration_id", migration_id_text(manifest.id())));
            };
            require_lowering_execution_context(
                lowering,
                manifest,
                context,
                "apply_transaction_group_source",
                "apply_transaction_group_target",
            )?;
        }
    }
    Ok(())
}

fn require_rollback_plan_execution_context(
    plan: &VerifiedMigrationRollbackPlan,
    context: &ManagedDeltaContext,
) -> Result<(), Diagnostic> {
    require_managed_state_execution_context(plan.source_state(), context, "rollback_plan_source")?;
    require_managed_state_execution_context(plan.target_state(), context, "rollback_plan_target")?;
    for rollback in plan.rollbacks() {
        let manifest = rollback.manifest();
        if manifest.is_profile_bridge() {
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_rollback_profile_bridge",
                "a profile-upgrade bridge cannot be rolled back; the older TypeDB line is gone",
            )
            .with_detail("migration_id", migration_id_text(manifest.id())));
        }
        require_manifest_execution_context(manifest, context)?;
        for step in rollback.steps() {
            require_lowering_execution_context(
                step.lowering(),
                manifest,
                context,
                "rollback_group_source",
                "rollback_group_target",
            )?;
        }
    }
    Ok(())
}

/// TypeDB-backed lease and journal store bound to verified history evidence.
///
/// The authoritative lease and write-ahead journal live in a deterministically
/// named companion database. The managed database contains only a fence mirror
/// read by prepared schema transactions. Acquisition advances authority first,
/// then waits to publish the mirror; release clears authority first, then the
/// mirror. The pair is a single backup and recovery unit. Every lease issued by
/// this store carries its process-local [`TypeDbExecutionBinding`] identity;
/// lease-bearing operations reject unbound and foreign leases before I/O.
pub struct TypeDbMigrationStore<'a> {
    managed_database: Arc<Database>,
    journal_database: Arc<Database>,
    managed_scope_id: ManagedScopeId,
    context: ManagedDeltaContext,
    execution_binding: ExecutionBindingToken,
    catalog: VerifiedMigrationCatalog<'a>,
    plan: Option<&'a VerifiedMigrationApplyPlan>,
    rollback_plan: Option<&'a VerifiedMigrationRollbackPlan>,
    managed_schema_verified: AtomicBool,
    journal_schema_verified: AtomicBool,
    journal_lease: LeasePlans,
    managed_lease: LeasePlans,
    import_binding: Option<crate::runner::LegacyBridgeBinding>,
    fresh_plan: AtomicBool,
}

impl<'a> TypeDbMigrationStore<'a> {
    /// Construct a history-bound store over one exact managed/journal pair.
    ///
    /// Reuse the supplied binding when constructing the cooperating
    /// [`crate::TypeDbMigrationProvider`]. Independently constructing another
    /// binding from identical inputs does not grant it this store's leases.
    pub fn new(
        binding: &TypeDbExecutionBinding,
        catalog: VerifiedMigrationCatalog<'a>,
    ) -> Result<Self, Diagnostic> {
        binding.require_supported()?;
        let context = binding.context();
        catalog.require_execution_context(context)?;
        Ok(Self {
            managed_database: Arc::clone(binding.managed_database()),
            journal_database: Arc::clone(binding.journal_database()),
            managed_scope_id: context.scope_id().clone(),
            context: context.clone(),
            execution_binding: binding.local_token().clone(),
            catalog,
            plan: None,
            rollback_plan: None,
            managed_schema_verified: AtomicBool::new(false),
            journal_schema_verified: AtomicBool::new(false),
            journal_lease: LeasePlans::journal(context.semantic_profile())?,
            managed_lease: LeasePlans::managed(context.semantic_profile())?,
            import_binding: None,
            fresh_plan: AtomicBool::new(false),
        })
    }

    /// Bind the store to the exact apply plan used for open-plan recovery.
    pub fn bind_plan(self, plan: &'a VerifiedMigrationApplyPlan) -> Result<Self, Diagnostic> {
        self.bind_plan_inner(plan, false)
    }

    /// Bind a descendant apply plan after the runner validated the permanent
    /// legacy cutover binding. Public callers cannot bypass that proof.
    pub(crate) fn bind_guarded_bridge_plan(
        self,
        plan: &'a VerifiedMigrationApplyPlan,
    ) -> Result<Self, Diagnostic> {
        self.bind_plan_inner(plan, true)
    }

    fn bind_plan_inner(
        mut self,
        plan: &'a VerifiedMigrationApplyPlan,
        allow_legacy_bridge: bool,
    ) -> Result<Self, Diagnostic> {
        let bridge = self.catalog.profile_bridge_with_ancestors()?;
        require_apply_plan_execution_context(plan, &self.context, bridge.as_ref())?;
        if !allow_legacy_bridge
            && self
                .catalog
                .values()
                .any(|manifest| manifest.is_legacy_bridge())
        {
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_legacy_import_required",
                "a bridge-rooted catalog requires the runner's validated cutover binding",
            ));
        }
        for migration in plan.migrations() {
            if migration.manifest().is_legacy_bridge() && !allow_legacy_bridge {
                return Err(failure(
                    DiagnosticCategory::InvalidContract,
                    "migration_legacy_import_required",
                    "a legacy bridge can be bound only by the guarded legacy import runner",
                ));
            }
            let Some(catalog_manifest) = self.catalog.get(migration.manifest().id()) else {
                return Err(failure(
                    DiagnosticCategory::Integrity,
                    "migration_typedb_plan_manifest_missing",
                    "apply plan references a manifest absent from the verified catalog",
                ));
            };
            if verified_manifest_digest(catalog_manifest)? != migration.digest() {
                return Err(failure(
                    DiagnosticCategory::Integrity,
                    "migration_typedb_plan_manifest_mismatch",
                    "apply plan and verified catalog disagree on manifest identity",
                ));
            }
        }
        self.plan = Some(plan);
        Ok(self)
    }

    /// Bind the store to the exact rollback plan used for open-plan recovery.
    pub fn bind_rollback_plan(
        self,
        plan: &'a VerifiedMigrationRollbackPlan,
    ) -> Result<Self, Diagnostic> {
        self.bind_rollback_plan_inner(plan, false)
    }

    /// Bind a descendant rollback after the runner validated the permanent
    /// legacy cutover binding.
    pub(crate) fn bind_guarded_bridge_rollback_plan(
        self,
        plan: &'a VerifiedMigrationRollbackPlan,
    ) -> Result<Self, Diagnostic> {
        self.bind_rollback_plan_inner(plan, true)
    }

    fn bind_rollback_plan_inner(
        mut self,
        plan: &'a VerifiedMigrationRollbackPlan,
        allow_bridged_catalog: bool,
    ) -> Result<Self, Diagnostic> {
        require_rollback_plan_execution_context(plan, &self.context)?;
        if !allow_bridged_catalog
            && self
                .catalog
                .values()
                .any(|manifest| manifest.is_legacy_bridge())
        {
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_legacy_binding_required",
                "a bridge-rooted rollback requires the runner's validated cutover binding",
            ));
        }
        for rollback in plan.rollbacks() {
            let Some(catalog_manifest) = self.catalog.get(rollback.manifest().id()) else {
                return Err(failure(
                    DiagnosticCategory::Integrity,
                    "migration_typedb_plan_manifest_missing",
                    "rollback plan references a manifest absent from the verified catalog",
                ));
            };
            if verified_manifest_digest(catalog_manifest)? != *rollback.digest() {
                return Err(failure(
                    DiagnosticCategory::Integrity,
                    "migration_typedb_plan_manifest_mismatch",
                    "rollback plan and verified catalog disagree on manifest identity",
                ));
            }
        }
        self.rollback_plan = Some(plan);
        Ok(self)
    }

    pub(crate) fn with_import_binding(
        mut self,
        binding: Option<crate::runner::LegacyBridgeBinding>,
    ) -> Self {
        self.import_binding = binding;
        self
    }

    /// Install or verify the frozen control schema.
    pub fn ensure_control_schema(&self) -> ExecutionFuture<'_, ()> {
        Box::pin(async move { self.ensure_schema().await })
    }

    async fn ensure_schema(&self) -> Result<(), Diagnostic> {
        self.ensure_journal_schema().await?;
        self.ensure_schema_contract(
            &self.managed_database,
            &self.managed_schema_verified,
            MANAGED_FENCE_SCHEMA_TYPEQL,
            "managed-fence",
        )
        .await
    }

    async fn ensure_schema_for_scope(&self, scope: &ExecutionScope) -> Result<(), Diagnostic> {
        self.require_owned_scope(scope)?;
        self.ensure_schema().await
    }

    fn require_owned_scope(&self, scope: &ExecutionScope) -> Result<(), Diagnostic> {
        if scope.managed_scope_id() == &self.managed_scope_id {
            Ok(())
        } else {
            Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_typedb_journal_owner_scope_mismatch",
                "migration operation scope differs from the journal database owner identity",
            ))
        }
    }

    fn require_owned_lease(&self, lease: &MigrationLease) -> Result<(), Diagnostic> {
        if !lease.is_bound_to(&self.execution_binding) {
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_typedb_execution_binding_mismatch",
                "migration lease belongs to a different TypeDB execution binding",
            ));
        }
        self.require_owned_scope(lease.scope())
    }

    async fn ensure_journal_schema(&self) -> Result<(), Diagnostic> {
        if self.journal_schema_verified.load(Ordering::Acquire) {
            return Ok(());
        }

        self.journal_database
            .create_database_outcome()
            .await
            .map_err(map_orm_error)?;

        // A schema transaction is exclusive with both schema and write
        // transactions. Inspecting the committed export while this handle is
        // retained therefore serializes concurrent bootstrap attempts without
        // a racy preflight-to-install window.
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Schema,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        let export = match self.journal_database.schema_text().await {
            Ok(export) => export,
            Err(error) => {
                let primary = map_orm_error(error);
                return Err(rollback_schema_error(
                    &mut transaction,
                    primary,
                    "journal schema export",
                )
                .await);
            }
        };
        let state = match journal_schema_state(&export) {
            Ok(state) => state,
            Err(error) => {
                return Err(rollback_schema_error(
                    &mut transaction,
                    error,
                    "journal schema validation",
                )
                .await);
            }
        };

        match state {
            JournalSchemaState::Exact => {
                if let Err(error) = self.require_journal_owner(&mut transaction).await {
                    return Err(rollback_schema_error(
                        &mut transaction,
                        error,
                        "journal owner validation",
                    )
                    .await);
                }
                rollback_and_close(&mut transaction)
                    .await
                    .map_err(|error| {
                        schema_cleanup_failure(error, None, "exact journal schema inspection")
                    })?;
            }
            JournalSchemaState::Empty => {
                if let Err(error) = transaction.query(JOURNAL_CONTROL_SCHEMA_TYPEQL).await {
                    let primary = map_orm_error(error);
                    return Err(rollback_schema_error(
                        &mut transaction,
                        primary,
                        "journal schema installation",
                    )
                    .await);
                }
                let owner = insert_journal_owner_query(
                    self.managed_database.database_name(),
                    &self.managed_scope_id,
                )?;
                if let Err(primary) = execute_data_plan(&mut transaction, &owner).await {
                    return Err(rollback_schema_error(
                        &mut transaction,
                        primary,
                        "journal owner installation",
                    )
                    .await);
                }
                if let Err(error) = self.require_journal_owner(&mut transaction).await {
                    return Err(rollback_schema_error(
                        &mut transaction,
                        error,
                        "installed journal owner validation",
                    )
                    .await);
                }
                transaction.commit().await.map_err(map_orm_error)?;

                let installed = self
                    .journal_database
                    .schema_text()
                    .await
                    .map_err(map_orm_error)?;
                if journal_schema_state(&installed)? != JournalSchemaState::Exact {
                    return Err(failure(
                        DiagnosticCategory::Integrity,
                        "migration_typedb_control_schema_mismatch",
                        "installed TypeDB migration journal schema differs from the frozen contract",
                    )
                    .with_detail("control_contract", "journal-control"));
                }
            }
        }

        self.journal_schema_verified.store(true, Ordering::Release);
        Ok(())
    }

    async fn require_journal_owner(&self, transaction: &mut Transaction) -> Result<(), Diagnostic> {
        require_journal_owner(
            transaction,
            self.managed_database.database_name(),
            &self.managed_scope_id,
        )
        .await
    }

    async fn ensure_schema_contract(
        &self,
        database: &Database,
        verified: &AtomicBool,
        schema: &'static str,
        contract: &'static str,
    ) -> Result<(), Diagnostic> {
        if verified.load(Ordering::Acquire) {
            return Ok(());
        }
        let export = database.schema_text().await.map_err(map_orm_error)?;
        if control_schema_matches(&export, schema, contract)? {
            verified.store(true, Ordering::Release);
            return Ok(());
        }

        let mut transaction = Transaction::open(
            database,
            TransactionKind::Schema,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        if let Err(error) = transaction.query(schema).await {
            let primary = map_orm_error(error);
            rollback_and_close(&mut transaction)
                .await
                .map_err(|cleanup| {
                    schema_cleanup_failure(cleanup, Some(&primary), "raced control-schema install")
                })?;
            let raced_export = database.schema_text().await.map_err(map_orm_error)?;
            if !control_schema_matches(&raced_export, schema, contract)? {
                return Err(primary);
            }
        } else {
            transaction.commit().await.map_err(map_orm_error)?;
        }

        let installed = database.schema_text().await.map_err(map_orm_error)?;
        if !control_schema_matches(&installed, schema, contract)? {
            return Err(failure(
                DiagnosticCategory::Integrity,
                "migration_typedb_control_schema_mismatch",
                "installed TypeDB migration control schema differs from the frozen contract",
            )
            .with_detail("control_contract", contract));
        }
        verified.store(true, Ordering::Release);
        Ok(())
    }

    fn require_plan(&self) -> Result<&VerifiedMigrationApplyPlan, Diagnostic> {
        self.plan.ok_or_else(|| {
            failure(
                DiagnosticCategory::InvalidContract,
                "migration_typedb_plan_context_missing",
                "open-plan journal access requires an exact verified apply plan",
            )
        })
    }

    fn require_rollback_plan(&self) -> Result<&VerifiedMigrationRollbackPlan, Diagnostic> {
        self.rollback_plan.ok_or_else(|| {
            failure(
                DiagnosticCategory::InvalidContract,
                "migration_typedb_plan_context_missing",
                "open-plan journal access requires an exact verified rollback plan",
            )
        })
    }

    async fn acquire_inner(
        &self,
        scope: &ExecutionScope,
        holder: &LeaseHolderId,
    ) -> Result<MigrationLease, Diagnostic> {
        self.ensure_schema_for_scope(scope).await?;
        let (lease, evidence) = self.acquire_imported(scope, holder).await?;
        self.publish_managed_fence(&lease, evidence.as_ref())
            .await?;
        Ok(lease)
    }

    /// Advance the authoritative lease with one conditional write.
    ///
    /// The observation, in its own read snapshot, only supplies the
    /// compare-and-set operands; the write's match is the condition. A
    /// concurrent acquirer either commits first, so this takeover matches
    /// nothing, or both write the same fence ownership and the later commit
    /// is rejected with an isolation conflict.
    async fn acquire_authoritative(
        &self,
        scope: &ExecutionScope,
        holder: &LeaseHolderId,
        floor: u64,
    ) -> Result<MigrationLease, Diagnostic> {
        let observed = {
            let mut transaction = open_read(&self.journal_database).await?;
            let observed = load_control(&mut transaction, scope).await;
            finish_read(&mut transaction, observed).await?
        };
        let given = self.journal_database.supports_given_stage();
        let (fence, plan) = match observed {
            Some(current) => {
                let fence = ExecutionFence::new(current.fence.max(floor))?.checked_successor()?;
                let row = LeaseRow {
                    scope,
                    holder,
                    fence,
                };
                let plan = self.journal_lease.take_over(
                    row,
                    current.fence,
                    Some(current.next_sequence),
                    given,
                )?;
                (fence, plan)
            }
            None => {
                let fence = ExecutionFence::new(floor.checked_add(1).ok_or_else(stale_fence)?)?;
                let row = LeaseRow {
                    scope,
                    holder,
                    fence,
                };
                (fence, self.journal_lease.insert_held(row, given)?)
            }
        };
        let lease = MigrationLease::new_bound(
            scope.clone(),
            holder.clone(),
            fence,
            self.execution_binding.clone(),
        );
        let settled = lease_state_query(&lease, LEASE_HELD)?;
        match commit_lease_plan(&self.journal_database, &plan, &settled).await? {
            LeaseWrite::Applied => Ok(lease),
            LeaseWrite::Lost => Err(stale_fence()),
        }
    }

    async fn publish_managed_fence(
        &self,
        lease: &MigrationLease,
        evidence: Option<&import::LegacyEvidence>,
    ) -> Result<(), Diagnostic> {
        let current = {
            let mut transaction = open_read(&self.managed_database).await?;
            let current = load_managed_fence(&mut transaction, lease.scope()).await;
            finish_read(&mut transaction, current).await?
        };
        let given = self.managed_database.supports_given_stage();
        let row = LeaseRow::of(lease);
        let plan = match current {
            None => self.managed_lease.insert_held(row, given)?,
            Some(current) if current < lease.fence().get() => {
                self.managed_lease.take_over(row, current, None, given)?
            }
            Some(_) => {
                return Err(failure(
                    DiagnosticCategory::Integrity,
                    "migration_typedb_managed_fence_not_monotonic",
                    "managed fence mirror is not older than the acquired authoritative fence",
                ));
            }
        };
        if let Some(evidence) = evidence {
            return self.publish_imported_mirror(lease, &plan, evidence).await;
        }
        let settled = lease_state_query(lease, LEASE_HELD)?;
        match commit_lease_plan(&self.managed_database, &plan, &settled).await? {
            LeaseWrite::Applied => Ok(()),
            LeaseWrite::Lost => Err(stale_fence()),
        }
    }

    async fn release_inner(&self, lease: &MigrationLease) -> Result<(), Diagnostic> {
        self.ensure_schema_for_scope(lease.scope()).await?;
        self.release_authoritative(lease).await?;
        self.release_managed_fence(lease).await
    }

    async fn release_authoritative(&self, lease: &MigrationLease) -> Result<(), Diagnostic> {
        let plan = self.journal_lease.release(
            LeaseRow::of(lease),
            self.journal_database.supports_given_stage(),
        )?;
        let settled = lease_state_query(lease, LEASE_FREE)?;
        match commit_lease_plan(&self.journal_database, &plan, &settled).await? {
            LeaseWrite::Applied => Ok(()),
            LeaseWrite::Lost => Err(stale_fence()),
        }
    }

    async fn release_managed_fence(&self, lease: &MigrationLease) -> Result<(), Diagnostic> {
        let plan = self.managed_lease.release(
            LeaseRow::of(lease),
            self.managed_database.supports_given_stage(),
        )?;
        let settled = lease_state_query(lease, LEASE_FREE)?;
        match commit_lease_plan(&self.managed_database, &plan, &settled).await? {
            LeaseWrite::Applied => Ok(()),
            LeaseWrite::Lost => {
                // Report a foreign or duplicated mirror as the active-fence
                // check always has; otherwise the lease is stale.
                let mut transaction = open_read(&self.managed_database).await?;
                let observed = load_global_managed_control(&mut transaction, lease.scope()).await;
                finish_read(&mut transaction, observed).await?;
                Err(stale_fence())
            }
        }
    }

    async fn begin_plan_inner(
        &self,
        lease: &MigrationLease,
        record: PlanRecord,
    ) -> Result<JournalEntry<PlanRecord>, Diagnostic> {
        ensure_record_lease(lease, record.scope(), record.fence())?;
        let plan = self.require_plan()?;
        let expected = expected_plan_record(plan, lease, record.fence())?;
        if record != expected {
            return Err(record_identity_mismatch());
        }
        self.ensure_schema_for_scope(lease.scope()).await?;
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Write,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        let current = load_active_control(&mut transaction, lease).await?;
        if open_plan_exists(&mut transaction, lease.scope()).await? {
            let _ = rollback_and_close(&mut transaction).await;
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_typedb_open_plan_exists",
                "migration scope already has an open execution plan",
            ));
        }
        let payload = encode_plan(&record)?;
        let sequence =
            append_record(&mut transaction, lease, current, PLAN_RECORD_KIND, &payload).await?;
        transaction.commit().await.map_err(map_orm_error)?;
        self.fresh_plan.store(true, Ordering::Release);
        Ok(JournalEntry::from_store(sequence, record))
    }

    async fn record_event_inner(
        &self,
        lease: &MigrationLease,
        record: GroupEventRecord,
    ) -> Result<JournalEntry<GroupEventRecord>, Diagnostic> {
        ensure_record_lease(lease, record.scope(), record.fence())?;
        let plan = self.require_plan()?;
        self.ensure_schema_for_scope(lease.scope()).await?;
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Write,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        let current = load_active_control(&mut transaction, lease).await?;
        let open = self
            .load_open_plan_in_transaction(&mut transaction, lease, plan)
            .await?
            .ok_or_else(no_open_plan)?;
        ensure_plan_membership(open.plan().record(), &record)?;
        let payload = encode_event(&record)?;
        let sequence = append_record(
            &mut transaction,
            lease,
            current,
            EVENT_RECORD_KIND,
            &payload,
        )
        .await?;
        transaction.commit().await.map_err(map_orm_error)?;
        Ok(JournalEntry::from_store(sequence, record))
    }

    async fn record_backfill_event_inner(
        &self,
        lease: &MigrationLease,
        record: BackfillEventRecord,
    ) -> Result<JournalEntry<BackfillEventRecord>, Diagnostic> {
        ensure_record_lease(lease, record.scope(), record.fence())?;
        self.ensure_schema_for_scope(lease.scope()).await?;
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Write,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        let current = load_active_control(&mut transaction, lease).await?;
        let member = match record.direction() {
            BackfillExecutionDirection::Forward => {
                let plan = self.require_plan()?;
                self.load_open_plan_in_transaction(&mut transaction, lease, plan)
                    .await?
                    .is_some_and(|open| {
                        open.plan()
                            .record()
                            .manifest_digests()
                            .contains(&record.manifest_digest())
                    })
            }
            BackfillExecutionDirection::Reverse => {
                let plan = self.require_rollback_plan()?;
                self.load_open_rollback_plan_in_transaction(&mut transaction, lease, plan)
                    .await?
                    .is_some_and(|open| {
                        open.plan()
                            .record()
                            .manifest_digests()
                            .contains(&record.manifest_digest())
                    })
            }
        };
        if !member {
            let _ = rollback_and_close(&mut transaction).await;
            return Err(record_identity_mismatch());
        }
        let payload = encode_backfill_event(&record)?;
        let sequence = append_record(
            &mut transaction,
            lease,
            current,
            BACKFILL_EVENT_RECORD_KIND,
            &payload,
        )
        .await?;
        transaction.commit().await.map_err(map_orm_error)?;
        Ok(JournalEntry::from_store(sequence, record))
    }

    async fn record_data_event_inner(
        &self,
        lease: &MigrationLease,
        record: DataStepEventRecord,
    ) -> Result<JournalEntry<DataStepEventRecord>, Diagnostic> {
        ensure_record_lease(lease, record.scope(), record.fence())?;
        self.ensure_schema_for_scope(lease.scope()).await?;
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Write,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        let current = load_active_control(&mut transaction, lease).await?;
        let member = match record.direction() {
            DataStepDirection::Forward => {
                let plan = self.require_plan()?;
                self.load_open_plan_in_transaction(&mut transaction, lease, plan)
                    .await?
                    .is_some_and(|open| {
                        open.plan()
                            .record()
                            .manifest_digests()
                            .contains(&record.manifest_digest())
                    })
            }
            DataStepDirection::Reverse => {
                let plan = self.require_rollback_plan()?;
                self.load_open_rollback_plan_in_transaction(&mut transaction, lease, plan)
                    .await?
                    .is_some_and(|open| {
                        open.plan()
                            .record()
                            .manifest_digests()
                            .contains(&record.manifest_digest())
                    })
            }
        };
        if !member {
            let _ = rollback_and_close(&mut transaction).await;
            return Err(record_identity_mismatch());
        }
        let payload = encode_data_event(&record)?;
        let sequence = append_record(
            &mut transaction,
            lease,
            current,
            DATA_STEP_EVENT_RECORD_KIND,
            &payload,
        )
        .await?;
        transaction.commit().await.map_err(map_orm_error)?;
        Ok(JournalEntry::from_store(sequence, record))
    }

    async fn record_applied_inner(
        &self,
        lease: &MigrationLease,
        record: AppliedRecord,
    ) -> Result<JournalEntry<AppliedRecord>, Diagnostic> {
        ensure_record_lease(lease, record.scope(), record.fence())?;
        let expected_manifest = self.catalog.get(record.migration_id()).ok_or_else(|| {
            failure(
                DiagnosticCategory::Integrity,
                "migration_typedb_applied_manifest_unknown",
                "applied record references a manifest absent from verified history",
            )
        })?;
        let expected = AppliedRecord::from_verified_manifest_contract(lease, expected_manifest)?;
        if record != expected {
            return Err(record_identity_mismatch());
        }
        let plan = self.require_plan()?;
        self.ensure_schema_for_scope(lease.scope()).await?;
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Write,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        let current = load_active_control(&mut transaction, lease).await?;
        let existing = self
            .load_applied_in_transaction(&mut transaction, lease.scope(), lease.holder())
            .await?;
        if let Some(existing) = existing
            .iter()
            .find(|entry| entry.record().migration_id() == record.migration_id())
        {
            let exact = existing.record() == &record && existing.record().fence() == lease.fence();
            let result = if exact {
                Ok(JournalEntry::from_store(
                    existing.sequence(),
                    existing.record().clone(),
                ))
            } else {
                Err(failure(
                    DiagnosticCategory::Integrity,
                    "migration_typedb_applied_record_conflict",
                    "applied migration identity already exists with different evidence",
                ))
            };
            let _ = rollback_and_close(&mut transaction).await;
            return result;
        }

        let open = self
            .load_open_plan_in_transaction(&mut transaction, lease, plan)
            .await?
            .ok_or_else(no_open_plan)?;
        ensure_applied_membership(open.plan().record(), &record)?;
        let payload = encode_applied(&record)?;
        let sequence = append_record(
            &mut transaction,
            lease,
            current,
            APPLIED_RECORD_KIND,
            &payload,
        )
        .await?;

        let mut applied_ids: BTreeSet<MigrationId> = existing
            .iter()
            .map(|entry| entry.record().migration_id().clone())
            .collect();
        applied_ids.insert(record.migration_id().clone());
        // Completion deliberately removes the plan and its transient event
        // journal while retaining applied checkpoints and the monotonic
        // sequence counter. Recovery needs events only while a plan is open.
        if open
            .plan()
            .record()
            .migration_ids()
            .iter()
            .all(|id| applied_ids.contains(id))
        {
            delete_open_plan(&mut transaction, lease.scope()).await?;
        }
        transaction.commit().await.map_err(map_orm_error)?;
        Ok(JournalEntry::from_store(sequence, record))
    }

    /// Read the applied ledger without a lease, a write, or a schema install.
    ///
    /// This is the inspection path for read-only commands such as verify:
    /// the exact control schema and import evidence are checked without
    /// installation. If the old journal still exists, its sequence must not
    /// have advanced beyond the imported boundary. Applied records are read
    /// from one snapshot after those checks. Missing completion evidence
    /// reports import-pending rather than bootstrapping state. The result is
    /// reporting-grade data, never execution authority.
    pub async fn load_applied_read_only(
        &self,
        scope: &ExecutionScope,
    ) -> Result<Vec<JournalEntry<AppliedRecord>>, Diagnostic> {
        Ok(self.load_ledger_read_only(scope).await?.0)
    }

    /// Read the applied ledger as [`Self::load_applied_read_only`] does, with
    /// the migrations of the retired pairs it accepted.
    ///
    /// A ledger row that matches no manifest of history is accepted only in
    /// a retired pair: an `applied` row and a later `rolled-back` row for one
    /// migration identity that is absent from history, with one checksum,
    /// both well-formed records of this scope, the rolled-back endpoints the
    /// applied ones swapped; pairs match as rollback retires records, each
    /// rolled-back row the latest earlier unmatched applied row. Any other
    /// unmatched row refuses the ledger with
    /// `migration_typedb_record_identity_mismatch`, as before. Retired pairs
    /// never enter the applied set.
    pub async fn load_ledger_read_only(
        &self,
        scope: &ExecutionScope,
    ) -> Result<(Vec<JournalEntry<AppliedRecord>>, BTreeSet<MigrationId>), Diagnostic> {
        self.require_owned_scope(scope)?;
        self.require_import_complete_read_only(scope).await?;
        let export = self
            .journal_database
            .schema_text()
            .await
            .map_err(map_orm_error)?;
        if journal_schema_state(&export)? == JournalSchemaState::Empty {
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_typedb_journal_control_schema_absent",
                "journal database carries no migration control schema; no \
                 history was recorded through the migration path and a \
                 read-only load will not install one",
            )
            .with_detail(
                "journal_database",
                self.journal_database.database_name().to_owned(),
            ));
        }
        // The persisted wire contract binds scope and fence; the holder on
        // the reconstructed decode lease is inert plumbing, so an
        // inspection-local identity keeps this path honest about never
        // having acquired anything.
        let holder = LeaseHolderId::new("typebridge-read-only-inspection")?;
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Read,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        let result = async {
            self.require_journal_owner(&mut transaction).await?;
            let ledger = self
                .load_ledger_in_transaction(&mut transaction, scope, &holder)
                .await?;
            Ok((
                active_applied_entries(ledger.applied, &ledger.rolled_back)?,
                ledger.retired,
            ))
        }
        .await;
        let close = transaction.close().await.map_err(map_orm_error);
        match (result, close) {
            (Err(error), _) => Err(error),
            (Ok(_), Err(error)) => Err(error),
            (Ok(records), Ok(())) => Ok(records),
        }
    }

    pub(crate) async fn open_plan_diagnostic(
        &self,
        scope: &ExecutionScope,
    ) -> Result<Option<Diagnostic>, Diagnostic> {
        let plans = self
            .open_plans(scope)
            .await?
            .into_iter()
            .map(|(kind, ids)| {
                format!(
                    "{kind}: {}",
                    ids.iter()
                        .map(|id| format!("{}/{}", id.app_label().as_str(), id.name().as_str()))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .collect::<Vec<_>>();
        Ok((!plans.is_empty()).then(|| failure(
            DiagnosticCategory::Integrity,
            "migration_typedb_open_plan",
            "journal contains an open execution plan; restore its manifests and retry, or use migration abandon-plan",
        ).with_detail("plans", plans.join("; "))))
    }

    /// Return each open apply or rollback plan's kind and migrations, read
    /// without manifests in one read transaction.
    pub(crate) async fn open_plans(
        &self,
        scope: &ExecutionScope,
    ) -> Result<Vec<(&'static str, Vec<MigrationId>)>, Diagnostic> {
        self.require_owned_scope(scope)?;
        let mut transaction = open_read(&self.journal_database).await?;
        let result = async {
            self.require_journal_owner(&mut transaction).await?;
            let mut plans = Vec::new();
            for (kind, rollback) in [(PLAN_RECORD_KIND, false), (ROLLBACK_PLAN_RECORD_KIND, true)] {
                for row in load_rows(&mut transaction, scope, Some(kind)).await? {
                    let ids = crate::wire::inspect_plan_ids(
                        &row.payload,
                        rollback,
                        scope.managed_scope_id().as_str(),
                    )?;
                    plans.push((kind, ids));
                }
            }
            Ok(plans)
        }
        .await;
        finish_read(&mut transaction, result).await
    }

    pub(crate) async fn close_refused_plan(
        &self,
        lease: &MigrationLease,
        authority: &crate::observation::ManagedObservationAuthority,
    ) -> Result<(), Diagnostic> {
        if !self.fresh_plan.load(Ordering::Acquire) {
            return Ok(());
        }
        let source = self
            .plan
            .and_then(|plan| plan.source_state())
            .or_else(|| self.rollback_plan.map(|plan| plan.source_state()));
        if let Some(source) = source {
            self.abandon_plan(lease, source, authority, true).await?;
        }
        Ok(())
    }

    pub(crate) async fn abandon_plan(
        &self,
        lease: &MigrationLease,
        expected: &ManagedSchemaState,
        authority: &crate::observation::ManagedObservationAuthority,
        automatic: bool,
    ) -> Result<bool, Diagnostic> {
        self.require_owned_lease(lease)?;
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Write,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        let current = load_active_control(&mut transaction, lease).await?;
        let mut plans = Vec::new();
        for (kind, rollback) in [(PLAN_RECORD_KIND, false), (ROLLBACK_PLAN_RECORD_KIND, true)] {
            for row in load_rows(&mut transaction, lease.scope(), Some(kind)).await? {
                crate::wire::inspect_plan_ids(
                    &row.payload,
                    rollback,
                    lease.scope().managed_scope_id().as_str(),
                )?;
                plans.push((row, rollback));
            }
        }
        let (plan, rollback) = match plans.as_slice() {
            [] => {
                transaction.close().await.map_err(map_orm_error)?;
                return Ok(false);
            }
            [plan] => plan,
            _ => {
                return Err(failure(
                    DiagnosticCategory::Integrity,
                    "migration_typedb_multiple_open_plans",
                    "scope has multiple open execution plans",
                ));
            }
        };
        let mut safe = true;
        for kind in [BACKFILL_EVENT_RECORD_KIND, DATA_STEP_EVENT_RECORD_KIND] {
            safe &= load_rows(&mut transaction, lease.scope(), Some(kind))
                .await?
                .is_empty();
        }
        let Ledger {
            applied,
            rolled_back: retired,
            ..
        } = self
            .load_ledger_in_transaction(&mut transaction, lease.scope(), lease.holder())
            .await?;
        let checkpoints: BTreeMap<_, _> = if *rollback {
            retired
                .iter()
                .map(|entry| (entry.record().migration_id().clone(), entry.sequence()))
                .collect()
        } else {
            applied
                .iter()
                .map(|entry| (entry.record().migration_id().clone(), entry.sequence()))
                .collect()
        };
        if automatic
            && checkpoints
                .values()
                .any(|sequence| *sequence > plan.sequence)
        {
            safe = false;
        }
        let mut latest = BTreeMap::new();
        for (kind, reverse) in [
            (EVENT_RECORD_KIND, false),
            (ROLLBACK_EVENT_RECORD_KIND, true),
        ] {
            for row in load_rows(&mut transaction, lease.scope(), Some(kind)).await? {
                let (id, ordinal, event) = crate::wire::inspect_group_event(
                    &row.payload,
                    reverse,
                    lease.scope().managed_scope_id().as_str(),
                )?;
                safe &= reverse == *rollback && row.sequence > plan.sequence;
                latest.insert((id, ordinal), (event, row.sequence));
            }
        }
        for ((id, _), (event, sequence)) in latest {
            safe &= match event {
                GroupJournalEventKind::DefinitelyAborted => true,
                GroupJournalEventKind::Committed | GroupJournalEventKind::FormalOnlyAdvanced => {
                    !automatic
                        && checkpoints
                            .get(&id)
                            .is_some_and(|checkpoint| *checkpoint > sequence)
                }
                GroupJournalEventKind::BeforeCommit
                | GroupJournalEventKind::CommitOutcomeUnknown => false,
            };
        }
        if !safe {
            transaction.close().await.map_err(map_orm_error)?;
            return if automatic {
                Ok(false)
            } else {
                Err(failure(
                    DiagnosticCategory::Integrity,
                    "migration_typedb_abandon_plan_unsafe",
                    "open plan has unresolved commit, backfill, data, or uncheckpointed schema evidence; restore its manifests and resume",
                ))
            };
        }
        let export = self
            .managed_database
            .schema_text()
            .await
            .map_err(map_orm_error)?;
        let observed = crate::observation::observe_managed_state_from_export_with_authority(
            DocumentId::new("typebridge-abandon-plan-live.typeql")?,
            &export,
            self.context.available_capabilities(),
            expected,
            expected,
            authority,
        );
        if let Err(error) = observed {
            transaction.close().await.map_err(map_orm_error)?;
            return if automatic { Ok(false) } else { Err(error) };
        }
        let expected_control = [
            (
                CONTROL_SCOPE,
                lease.scope().managed_scope_id().as_str().to_owned(),
            ),
            (LEASE_HOLDER, lease.holder().as_str().to_owned()),
            (LEASE_FENCE, lease.fence().get().to_string()),
            (LEASE_STATE, LEASE_HELD.to_owned()),
            (NEXT_SEQUENCE, current.next_sequence.to_string()),
        ];
        let fields: Vec<_> = expected_control
            .iter()
            .map(|(key, value)| (*key, value.as_str()))
            .collect();
        let guard = data_plan::replace(CONTROL_ENTITY, &fields, &fields)?;
        let answers = transaction
            .execute_plan(&guard)
            .await
            .map_err(map_orm_error)?;
        if !matches!(answers.as_slice(), [PlanAnswer::Matched(1)]) {
            return Err(stale_fence());
        }
        if *rollback {
            delete_open_rollback_plan(&mut transaction, lease.scope()).await?;
        } else {
            delete_open_plan(&mut transaction, lease.scope()).await?;
        }
        transaction.commit().await.map_err(map_orm_error)?;
        Ok(true)
    }

    /// Recover the original execution basis from journal ordering. This is only
    /// a reconstruction hint: the bound plan is subsequently checked against
    /// every byte of the persisted plan record by the coordinator.
    pub(crate) async fn load_execution_source_basis(
        &self,
        lease: &MigrationLease,
        rollback: bool,
    ) -> Result<
        Option<std::collections::BTreeSet<type_bridge_contract::migration::MigrationId>>,
        Diagnostic,
    > {
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Read,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        let result = async {
            load_active_control(&mut transaction, lease).await?;
            let rows = load_rows(
                &mut transaction,
                lease.scope(),
                Some(if rollback {
                    ROLLBACK_PLAN_RECORD_KIND
                } else {
                    PLAN_RECORD_KIND
                }),
            )
            .await?;
            let row = match rows.as_slice() {
                [] => return Ok(None),
                [row] => row,
                _ => {
                    return Err(failure(
                        DiagnosticCategory::Integrity,
                        "migration_typedb_multiple_open_plans",
                        "scope has multiple open execution plans",
                    ));
                }
            };
            let Ledger {
                applied: mut entries,
                rolled_back: mut retired,
                ..
            } = self
                .load_ledger_in_transaction(&mut transaction, lease.scope(), lease.holder())
                .await?;
            entries.retain(|entry| entry.sequence() < row.sequence);
            retired.retain(|entry| entry.sequence() < row.sequence);
            let entries = active_applied_entries(entries, &retired)?;
            Ok(Some(
                entries
                    .into_iter()
                    .map(|entry| entry.record().migration_id().clone())
                    .collect(),
            ))
        }
        .await;
        let close = transaction.close().await.map_err(map_orm_error);
        let result = result?;
        close?;
        Ok(result)
    }

    async fn load_applied_inner(
        &self,
        lease: &MigrationLease,
    ) -> Result<Vec<JournalEntry<AppliedRecord>>, Diagnostic> {
        self.ensure_schema_for_scope(lease.scope()).await?;
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Read,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        load_active_control(&mut transaction, lease).await?;
        let result = self
            .load_applied_in_transaction(&mut transaction, lease.scope(), lease.holder())
            .await;
        let close = transaction.close().await.map_err(map_orm_error);
        match (result, close) {
            (Err(error), _) => Err(error),
            (Ok(_), Err(error)) => Err(error),
            (Ok(records), Ok(())) => Ok(records),
        }
    }

    async fn load_open_plan_inner(
        &self,
        lease: &MigrationLease,
    ) -> Result<Option<OpenPlanRecord>, Diagnostic> {
        let plan = self.require_plan()?;
        self.ensure_schema_for_scope(lease.scope()).await?;
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Read,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        load_active_control(&mut transaction, lease).await?;
        let result = self
            .load_open_plan_in_transaction(&mut transaction, lease, plan)
            .await;
        let close = transaction.close().await.map_err(map_orm_error);
        match (result, close) {
            (Err(error), _) => Err(error),
            (Ok(_), Err(error)) => Err(error),
            (Ok(record), Ok(())) => Ok(record),
        }
    }

    async fn load_applied_in_transaction(
        &self,
        transaction: &mut Transaction,
        scope: &ExecutionScope,
        holder: &LeaseHolderId,
    ) -> Result<Vec<JournalEntry<AppliedRecord>>, Diagnostic> {
        let ledger = self
            .load_ledger_in_transaction(transaction, scope, holder)
            .await?;
        active_applied_entries(ledger.applied, &ledger.rolled_back)
    }

    /// Decode every `applied` and `rolled-back` row against history, and
    /// accept the remaining rows only as retired pairs (see
    /// [`Self::load_ledger_read_only`]).
    async fn load_ledger_in_transaction(
        &self,
        transaction: &mut Transaction,
        scope: &ExecutionScope,
        holder: &LeaseHolderId,
    ) -> Result<Ledger, Diagnostic> {
        let mut unmatched = Vec::new();
        let mut applied = Vec::new();
        for row in load_rows(transaction, scope, Some(APPLIED_RECORD_KIND)).await? {
            let fence = persisted_fence(&row.payload, APPLIED_RECORD_KIND)?;
            let historical = MigrationLease::new(scope.clone(), holder.clone(), fence);
            let mut decoded = None;
            for manifest in self.catalog.values() {
                let expected =
                    AppliedRecord::from_verified_manifest_contract(&historical, manifest)?;
                if let Ok(record) = decode_applied(&row.payload, expected)
                    && decoded.replace(record).is_some()
                {
                    return Err(record_identity_mismatch());
                }
            }
            match decoded {
                Some(record) => applied.push(JournalEntry::from_store(row.sequence, record)),
                None => unmatched.push((
                    row.sequence,
                    false,
                    self.absent(&row.payload, false, scope)?,
                )),
            }
        }
        let mut rolled_back = Vec::new();
        for row in load_rows(transaction, scope, Some(ROLLED_BACK_RECORD_KIND)).await? {
            let fence = persisted_fence(&row.payload, ROLLED_BACK_RECORD_KIND)?;
            let historical = MigrationLease::new(scope.clone(), holder.clone(), fence);
            let mut decoded = None;
            for manifest in self.catalog.values() {
                let expected =
                    RolledBackRecord::from_verified_manifest_contract(&historical, manifest)?;
                if let Ok(record) = decode_rolled_back(&row.payload, expected)
                    && decoded.replace(record).is_some()
                {
                    return Err(record_identity_mismatch());
                }
            }
            match decoded {
                Some(record) => rolled_back.push(JournalEntry::from_store(row.sequence, record)),
                None => {
                    unmatched.push((row.sequence, true, self.absent(&row.payload, true, scope)?))
                }
            }
        }
        Ok(Ledger {
            applied,
            rolled_back,
            retired: retire_pairs(unmatched)?,
        })
    }

    /// Read a row no manifest decodes: a well-formed record of a migration
    /// absent from history, or `migration_typedb_record_identity_mismatch`.
    fn absent(
        &self,
        payload: &[u8],
        rolled_back: bool,
        scope: &ExecutionScope,
    ) -> Result<InspectedLedgerRecord, Diagnostic> {
        let record = inspect_ledger_record(payload, rolled_back, scope.managed_scope_id().as_str())
            .map_err(|_| record_identity_mismatch())?;
        if self.catalog.get(&record.migration_id).is_some() {
            return Err(record_identity_mismatch());
        }
        Ok(record)
    }

    async fn load_open_plan_in_transaction(
        &self,
        transaction: &mut Transaction,
        lease: &MigrationLease,
        plan: &VerifiedMigrationApplyPlan,
    ) -> Result<Option<OpenPlanRecord>, Diagnostic> {
        let plan_rows = load_rows(transaction, lease.scope(), Some(PLAN_RECORD_KIND)).await?;
        if plan_rows.is_empty() {
            return Ok(None);
        }
        if plan_rows.len() != 1 {
            return Err(failure(
                DiagnosticCategory::Integrity,
                "migration_typedb_multiple_open_plans",
                "migration scope contains more than one open plan record",
            ));
        }
        let row = &plan_rows[0];
        let fence = persisted_fence(&row.payload, PLAN_RECORD_KIND)?;
        let historical = MigrationLease::new(lease.scope().clone(), lease.holder().clone(), fence);
        let expected = expected_plan_record(plan, &historical, fence)?;
        let plan_record = decode_plan(&row.payload, expected)?;
        let plan_entry = JournalEntry::from_store(row.sequence, plan_record);

        let event_rows = load_rows(transaction, lease.scope(), Some(EVENT_RECORD_KIND)).await?;
        let mut events = Vec::with_capacity(event_rows.len());
        for event_row in event_rows {
            let record = decode_event_against_plan(&event_row.payload, lease, plan)?;
            events.push(JournalEntry::from_store(event_row.sequence, record));
        }
        let backfill_rows =
            load_rows(transaction, lease.scope(), Some(BACKFILL_EVENT_RECORD_KIND)).await?;
        let mut backfill_events = Vec::with_capacity(backfill_rows.len());
        for event_row in backfill_rows {
            let record = decode_apply_backfill_event_against_plan(&event_row.payload, lease, plan)?;
            backfill_events.push(JournalEntry::from_store(event_row.sequence, record));
        }
        let mut data_events = Vec::new();
        for row in load_rows(
            transaction,
            lease.scope(),
            Some(DATA_STEP_EVENT_RECORD_KIND),
        )
        .await?
        {
            let record = decode_data_event(
                &row.payload,
                lease,
                plan.migrations().iter().map(|entry| entry.manifest()),
                DataStepDirection::Forward,
            )?;
            data_events.push(JournalEntry::from_store(row.sequence, record));
        }
        OpenPlanRecord::from_store_with_data_events(
            plan_entry,
            events,
            backfill_events,
            data_events,
        )
        .map(Some)
    }

    async fn begin_rollback_plan_inner(
        &self,
        lease: &MigrationLease,
        record: RollbackPlanRecord,
    ) -> Result<JournalEntry<RollbackPlanRecord>, Diagnostic> {
        ensure_record_lease(lease, record.scope(), record.fence())?;
        let plan = self.require_rollback_plan()?;
        let expected = expected_rollback_plan_record(plan, lease, record.fence())?;
        if record != expected {
            return Err(record_identity_mismatch());
        }
        self.ensure_schema_for_scope(lease.scope()).await?;
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Write,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        let current = load_active_control(&mut transaction, lease).await?;
        if open_plan_exists(&mut transaction, lease.scope()).await? {
            let _ = rollback_and_close(&mut transaction).await;
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_typedb_open_plan_exists",
                "migration scope already has an open execution plan",
            ));
        }
        let payload = encode_rollback_plan(&record)?;
        let sequence = append_record(
            &mut transaction,
            lease,
            current,
            ROLLBACK_PLAN_RECORD_KIND,
            &payload,
        )
        .await?;
        transaction.commit().await.map_err(map_orm_error)?;
        self.fresh_plan.store(true, Ordering::Release);
        Ok(JournalEntry::from_store(sequence, record))
    }

    async fn record_rollback_event_inner(
        &self,
        lease: &MigrationLease,
        record: RollbackStepEventRecord,
    ) -> Result<JournalEntry<RollbackStepEventRecord>, Diagnostic> {
        ensure_record_lease(lease, record.scope(), record.fence())?;
        let plan = self.require_rollback_plan()?;
        self.ensure_schema_for_scope(lease.scope()).await?;
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Write,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        let current = load_active_control(&mut transaction, lease).await?;
        let open = self
            .load_open_rollback_plan_in_transaction(&mut transaction, lease, plan)
            .await?
            .ok_or_else(no_open_plan)?;
        let member = open
            .plan()
            .record()
            .rollback_ids()
            .iter()
            .zip(open.plan().record().manifest_digests())
            .any(|(id, digest)| id == record.migration_id() && *digest == record.manifest_digest());
        if !member {
            let _ = rollback_and_close(&mut transaction).await;
            return Err(record_identity_mismatch());
        }
        let payload = encode_rollback_event(&record)?;
        let sequence = append_record(
            &mut transaction,
            lease,
            current,
            ROLLBACK_EVENT_RECORD_KIND,
            &payload,
        )
        .await?;
        transaction.commit().await.map_err(map_orm_error)?;
        Ok(JournalEntry::from_store(sequence, record))
    }

    async fn record_rolled_back_inner(
        &self,
        lease: &MigrationLease,
        record: RolledBackRecord,
    ) -> Result<JournalEntry<RolledBackRecord>, Diagnostic> {
        ensure_record_lease(lease, record.scope(), record.fence())?;
        let expected_manifest = self.catalog.get(record.migration_id()).ok_or_else(|| {
            failure(
                DiagnosticCategory::Integrity,
                "migration_typedb_applied_manifest_unknown",
                "retirement record references a manifest absent from verified history",
            )
        })?;
        let expected = RolledBackRecord::from_verified_manifest_contract(lease, expected_manifest)?;
        if record != expected {
            return Err(record_identity_mismatch());
        }
        let plan = self.require_rollback_plan()?;
        self.ensure_schema_for_scope(lease.scope()).await?;
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Write,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        let current = load_active_control(&mut transaction, lease).await?;
        let Ledger {
            applied: raw,
            rolled_back,
            ..
        } = self
            .load_ledger_in_transaction(&mut transaction, lease.scope(), lease.holder())
            .await?;
        let active = active_applied_entries(raw, &rolled_back)?;
        let is_active = active.iter().any(|entry| {
            entry.record().migration_id() == record.migration_id()
                && entry.record().manifest_digest() == record.manifest_digest()
        });
        if !is_active {
            let result = if let Some(existing) = rolled_back
                .iter()
                .find(|entry| entry.record() == &record && entry.record().fence() == lease.fence())
            {
                Ok(existing.clone())
            } else {
                Err(failure(
                    DiagnosticCategory::Integrity,
                    "migration_typedb_retirement_conflict",
                    "retirement target is not active in the applied ledger",
                ))
            };
            let _ = rollback_and_close(&mut transaction).await;
            return result;
        }

        let open = self
            .load_open_rollback_plan_in_transaction(&mut transaction, lease, plan)
            .await?
            .ok_or_else(no_open_plan)?;
        let manifest_index = open
            .plan()
            .record()
            .rollback_ids()
            .iter()
            .position(|id| id == record.migration_id());
        if manifest_index.is_none_or(|index| {
            open.plan().record().manifest_digests().get(index) != Some(&record.manifest_digest())
        }) {
            let _ = rollback_and_close(&mut transaction).await;
            return Err(failure(
                DiagnosticCategory::Integrity,
                "migration_typedb_foreign_retirement",
                "retirement identity and digest are absent from the open rollback plan",
            ));
        }
        let payload = encode_rolled_back(&record)?;
        let sequence = append_record(
            &mut transaction,
            lease,
            current,
            ROLLED_BACK_RECORD_KIND,
            &payload,
        )
        .await?;

        // Completion removes the rollback plan and its transient event
        // journal while retaining both the applied history and the
        // retirement records themselves.
        let mut remaining_active: BTreeSet<MigrationId> = active
            .iter()
            .map(|entry| entry.record().migration_id().clone())
            .collect();
        remaining_active.remove(record.migration_id());
        if open
            .plan()
            .record()
            .rollback_ids()
            .iter()
            .all(|id| !remaining_active.contains(id))
        {
            delete_open_rollback_plan(&mut transaction, lease.scope()).await?;
        }
        transaction.commit().await.map_err(map_orm_error)?;
        Ok(JournalEntry::from_store(sequence, record))
    }

    async fn load_rolled_back_inner(
        &self,
        lease: &MigrationLease,
    ) -> Result<Vec<JournalEntry<RolledBackRecord>>, Diagnostic> {
        self.ensure_schema_for_scope(lease.scope()).await?;
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Read,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        load_active_control(&mut transaction, lease).await?;
        let result = self
            .load_ledger_in_transaction(&mut transaction, lease.scope(), lease.holder())
            .await
            .map(|ledger| ledger.rolled_back);
        let close = transaction.close().await.map_err(map_orm_error);
        match (result, close) {
            (Err(error), _) => Err(error),
            (Ok(_), Err(error)) => Err(error),
            (Ok(records), Ok(())) => Ok(records),
        }
    }

    async fn load_open_rollback_plan_inner(
        &self,
        lease: &MigrationLease,
    ) -> Result<Option<OpenRollbackPlanRecord>, Diagnostic> {
        let plan = self.require_rollback_plan()?;
        self.ensure_schema_for_scope(lease.scope()).await?;
        let mut transaction = Transaction::open(
            &self.journal_database,
            TransactionKind::Read,
            TransactionOptions::default(),
        )
        .await
        .map_err(map_orm_error)?;
        load_active_control(&mut transaction, lease).await?;
        let result = self
            .load_open_rollback_plan_in_transaction(&mut transaction, lease, plan)
            .await;
        let close = transaction.close().await.map_err(map_orm_error);
        match (result, close) {
            (Err(error), _) => Err(error),
            (Ok(_), Err(error)) => Err(error),
            (Ok(record), Ok(())) => Ok(record),
        }
    }

    async fn load_open_rollback_plan_in_transaction(
        &self,
        transaction: &mut Transaction,
        lease: &MigrationLease,
        plan: &VerifiedMigrationRollbackPlan,
    ) -> Result<Option<OpenRollbackPlanRecord>, Diagnostic> {
        let plan_rows =
            load_rows(transaction, lease.scope(), Some(ROLLBACK_PLAN_RECORD_KIND)).await?;
        if plan_rows.is_empty() {
            return Ok(None);
        }
        if plan_rows.len() != 1 {
            return Err(failure(
                DiagnosticCategory::Integrity,
                "migration_typedb_multiple_open_plans",
                "migration scope contains more than one open rollback plan record",
            ));
        }
        let row = &plan_rows[0];
        let fence = persisted_fence(&row.payload, ROLLBACK_PLAN_RECORD_KIND)?;
        let expected = expected_rollback_plan_record(plan, lease, fence)?;
        let plan_record = decode_rollback_plan(&row.payload, expected)?;
        let plan_entry = JournalEntry::from_store(row.sequence, plan_record);

        let event_rows =
            load_rows(transaction, lease.scope(), Some(ROLLBACK_EVENT_RECORD_KIND)).await?;
        let mut events = Vec::with_capacity(event_rows.len());
        for event_row in event_rows {
            let record = decode_rollback_event_against_plan(&event_row.payload, lease, plan)?;
            events.push(JournalEntry::from_store(event_row.sequence, record));
        }
        let backfill_rows =
            load_rows(transaction, lease.scope(), Some(BACKFILL_EVENT_RECORD_KIND)).await?;
        let mut backfill_events = Vec::with_capacity(backfill_rows.len());
        for event_row in backfill_rows {
            let record =
                decode_rollback_backfill_event_against_plan(&event_row.payload, lease, plan)?;
            backfill_events.push(JournalEntry::from_store(event_row.sequence, record));
        }
        let mut data_events = Vec::new();
        for row in load_rows(
            transaction,
            lease.scope(),
            Some(DATA_STEP_EVENT_RECORD_KIND),
        )
        .await?
        {
            let record = decode_data_event(
                &row.payload,
                lease,
                plan.rollbacks().iter().map(|entry| entry.manifest()),
                DataStepDirection::Reverse,
            )?;
            data_events.push(JournalEntry::from_store(row.sequence, record));
        }
        OpenRollbackPlanRecord::from_store_with_data_events(
            plan_entry,
            events,
            backfill_events,
            data_events,
        )
        .map(Some)
    }
}

impl MigrationLeaseStore for TypeDbMigrationStore<'_> {
    fn acquire<'a>(
        &'a self,
        scope: &'a ExecutionScope,
        holder: &'a LeaseHolderId,
    ) -> ExecutionFuture<'a, MigrationLease> {
        Box::pin(async move { self.acquire_inner(scope, holder).await })
    }

    fn release<'a>(&'a self, lease: &'a MigrationLease) -> ExecutionFuture<'a, ()> {
        Box::pin(async move {
            self.require_owned_lease(lease)?;
            self.release_inner(lease).await
        })
    }
}

impl MigrationExecutionJournal for TypeDbMigrationStore<'_> {
    fn begin_plan<'a>(
        &'a self,
        lease: &'a MigrationLease,
        record: PlanRecord,
    ) -> ExecutionFuture<'a, JournalEntry<PlanRecord>> {
        Box::pin(async move {
            self.require_owned_lease(lease)?;
            self.begin_plan_inner(lease, record).await
        })
    }

    fn record_group_event<'a>(
        &'a self,
        lease: &'a MigrationLease,
        record: GroupEventRecord,
    ) -> ExecutionFuture<'a, JournalEntry<GroupEventRecord>> {
        Box::pin(async move {
            self.require_owned_lease(lease)?;
            self.record_event_inner(lease, record).await
        })
    }

    fn record_backfill_event<'a>(
        &'a self,
        lease: &'a MigrationLease,
        record: BackfillEventRecord,
    ) -> ExecutionFuture<'a, JournalEntry<BackfillEventRecord>> {
        Box::pin(async move {
            self.require_owned_lease(lease)?;
            self.record_backfill_event_inner(lease, record).await
        })
    }
    fn record_data_event<'a>(
        &'a self,
        lease: &'a MigrationLease,
        record: DataStepEventRecord,
    ) -> ExecutionFuture<'a, JournalEntry<DataStepEventRecord>> {
        Box::pin(async move {
            self.require_owned_lease(lease)?;
            self.record_data_event_inner(lease, record).await
        })
    }

    fn record_applied<'a>(
        &'a self,
        lease: &'a MigrationLease,
        record: AppliedRecord,
    ) -> ExecutionFuture<'a, JournalEntry<AppliedRecord>> {
        Box::pin(async move {
            self.require_owned_lease(lease)?;
            self.record_applied_inner(lease, record).await
        })
    }

    fn load_applied<'a>(
        &'a self,
        lease: &'a MigrationLease,
    ) -> ExecutionFuture<'a, Vec<JournalEntry<AppliedRecord>>> {
        Box::pin(async move {
            self.require_owned_lease(lease)?;
            self.load_applied_inner(lease).await
        })
    }

    fn load_open_plan<'a>(
        &'a self,
        lease: &'a MigrationLease,
    ) -> ExecutionFuture<'a, Option<OpenPlanRecord>> {
        Box::pin(async move {
            self.require_owned_lease(lease)?;
            self.load_open_plan_inner(lease).await
        })
    }

    fn begin_rollback_plan<'a>(
        &'a self,
        lease: &'a MigrationLease,
        record: RollbackPlanRecord,
    ) -> ExecutionFuture<'a, JournalEntry<RollbackPlanRecord>> {
        Box::pin(async move {
            self.require_owned_lease(lease)?;
            self.begin_rollback_plan_inner(lease, record).await
        })
    }

    fn record_rollback_step_event<'a>(
        &'a self,
        lease: &'a MigrationLease,
        record: RollbackStepEventRecord,
    ) -> ExecutionFuture<'a, JournalEntry<RollbackStepEventRecord>> {
        Box::pin(async move {
            self.require_owned_lease(lease)?;
            self.record_rollback_event_inner(lease, record).await
        })
    }

    fn record_rolled_back<'a>(
        &'a self,
        lease: &'a MigrationLease,
        record: RolledBackRecord,
    ) -> ExecutionFuture<'a, JournalEntry<RolledBackRecord>> {
        Box::pin(async move {
            self.require_owned_lease(lease)?;
            self.record_rolled_back_inner(lease, record).await
        })
    }

    fn load_rolled_back<'a>(
        &'a self,
        lease: &'a MigrationLease,
    ) -> ExecutionFuture<'a, Vec<JournalEntry<RolledBackRecord>>> {
        Box::pin(async move {
            self.require_owned_lease(lease)?;
            self.load_rolled_back_inner(lease).await
        })
    }

    fn load_open_rollback_plan<'a>(
        &'a self,
        lease: &'a MigrationLease,
    ) -> ExecutionFuture<'a, Option<OpenRollbackPlanRecord>> {
        Box::pin(async move {
            self.require_owned_lease(lease)?;
            self.load_open_rollback_plan_inner(lease).await
        })
    }
}

#[derive(Clone, Copy)]
struct ControlSnapshot {
    fence: u64,
    next_sequence: u64,
}

#[derive(Debug)]
struct ManagedControlSnapshot {
    fence: u64,
    state: String,
}

struct StoredRow {
    key: String,
    payload: Vec<u8>,
    sequence: JournalSequence,
}

/// The applied and rolled-back records of one scope.
struct Ledger {
    applied: Vec<JournalEntry<AppliedRecord>>,
    rolled_back: Vec<JournalEntry<RolledBackRecord>>,
    /// Migrations absent from history whose rows formed retired pairs.
    retired: BTreeSet<MigrationId>,
}

/// Pair the rows of migrations absent from history: in sequence order, each
/// rolled-back row retires the latest earlier unpaired applied row with its
/// identity and checksum, whose endpoints it must swap. An unpaired row of
/// either kind is `migration_typedb_record_identity_mismatch`.
fn retire_pairs(
    mut rows: Vec<(JournalSequence, bool, InspectedLedgerRecord)>,
) -> Result<BTreeSet<MigrationId>, Diagnostic> {
    rows.sort_by_key(|(sequence, _, _)| *sequence);
    let mut open = Vec::<InspectedLedgerRecord>::new();
    let mut retired = BTreeSet::new();
    for (_, rolled_back, record) in rows {
        if !rolled_back {
            open.push(record);
            continue;
        }
        let position = open
            .iter()
            .rposition(|applied| {
                applied.migration_id == record.migration_id
                    && applied.manifest_digest == record.manifest_digest
            })
            .ok_or_else(record_identity_mismatch)?;
        let applied = open.remove(position);
        if applied.source != record.target || applied.target != record.source {
            return Err(record_identity_mismatch());
        }
        retired.insert(record.migration_id);
    }
    if open.is_empty() {
        Ok(retired)
    } else {
        Err(record_identity_mismatch())
    }
}

/// Require an exact active fence mirror inside a managed-database transaction.
///
/// Future prepared migration providers must call this through the same schema
/// transaction that executes statements and commits. An out-of-transaction
/// check is advisory and does not satisfy the fencing contract.
pub async fn require_active_managed_fence(
    transaction: &mut type_bridge_orm::OwnedTransaction,
    lease: &MigrationLease,
) -> Result<(), Diagnostic> {
    require_active_managed_fence_impl(transaction, lease).await
}

async fn require_active_managed_fence_impl<T: MigrationQuery + ?Sized>(
    transaction: &mut T,
    lease: &MigrationLease,
) -> Result<(), Diagnostic> {
    let snapshot = load_global_managed_control(transaction, lease.scope())
        .await?
        .ok_or_else(stale_fence)?;
    if snapshot.fence != lease.fence().get() || snapshot.state != LEASE_HELD {
        return Err(stale_fence());
    }
    let query = journal_exists(
        "control",
        CONTROL_ENTITY,
        &[
            (CONTROL_SCOPE, lease.scope().managed_scope_id().as_str()),
            (LEASE_HOLDER, lease.holder().as_str()),
            (LEASE_FENCE, &lease.fence().get().to_string()),
            (LEASE_STATE, LEASE_HELD),
        ],
    )?;
    if query_documents(transaction, &query).await?.len() == 1 {
        Ok(())
    } else {
        Err(stale_fence())
    }
}

async fn load_managed_fence(
    transaction: &mut Transaction,
    scope: &ExecutionScope,
) -> Result<Option<u64>, Diagnostic> {
    Ok(load_global_managed_control(transaction, scope)
        .await?
        .map(|snapshot| snapshot.fence))
}

async fn load_global_managed_control<T: MigrationQuery + ?Sized>(
    transaction: &mut T,
    scope: &ExecutionScope,
) -> Result<Option<ManagedControlSnapshot>, Diagnostic> {
    let query = journal_read(
        "control",
        CONTROL_ENTITY,
        &[],
        &[
            (CONTROL_SCOPE, "scope"),
            (LEASE_FENCE, "fence"),
            (LEASE_STATE, "state"),
        ],
    )?;
    parse_managed_control_documents(
        query_documents(transaction, &query).await?,
        scope.managed_scope_id(),
    )
}

fn parse_managed_control_documents(
    documents: Vec<Value>,
    expected_scope: &ManagedScopeId,
) -> Result<Option<ManagedControlSnapshot>, Diagnostic> {
    if documents.is_empty() {
        return Ok(None);
    }
    if documents.len() != 1 {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "migration_typedb_duplicate_managed_fence",
            "managed database has more than one fence mirror row",
        ));
    }
    let document = &documents[0];
    if required_scalar(document, "scope")? != expected_scope.as_str() {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "migration_typedb_foreign_managed_scope",
            "managed database is already bound to a different migration scope",
        ));
    }
    let state = required_scalar(document, "state")?;
    if state != LEASE_HELD && state != LEASE_FREE {
        return Err(malformed_provider_row("state"));
    }
    Ok(Some(ManagedControlSnapshot {
        fence: canonical_u64(&required_scalar(document, "fence")?)?,
        state,
    }))
}

async fn load_control(
    transaction: &mut Transaction,
    scope: &ExecutionScope,
) -> Result<Option<ControlSnapshot>, Diagnostic> {
    let query = journal_read(
        "control",
        CONTROL_ENTITY,
        &[(CONTROL_SCOPE, scope.managed_scope_id().as_str())],
        &[(LEASE_FENCE, "fence"), (NEXT_SEQUENCE, "next")],
    )?;
    parse_control_documents(query_documents(transaction, &query).await?)
}

async fn load_active_control(
    transaction: &mut Transaction,
    lease: &MigrationLease,
) -> Result<ControlSnapshot, Diagnostic> {
    let query = journal_read(
        "control",
        CONTROL_ENTITY,
        &[
            (CONTROL_SCOPE, lease.scope().managed_scope_id().as_str()),
            (LEASE_HOLDER, lease.holder().as_str()),
            (LEASE_FENCE, &lease.fence().get().to_string()),
            (LEASE_STATE, LEASE_HELD),
        ],
        &[(NEXT_SEQUENCE, "next")],
    )?;
    let documents = query_documents(transaction, &query).await?;
    if documents.len() != 1 {
        return Err(stale_fence());
    }
    Ok(ControlSnapshot {
        fence: lease.fence().get(),
        next_sequence: canonical_u64(&required_scalar(&documents[0], "next")?)?,
    })
}

fn parse_control_documents(documents: Vec<Value>) -> Result<Option<ControlSnapshot>, Diagnostic> {
    if documents.is_empty() {
        return Ok(None);
    }
    if documents.len() != 1 {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "migration_typedb_duplicate_control_row",
            "migration scope has more than one control row",
        ));
    }
    Ok(Some(ControlSnapshot {
        fence: canonical_u64(&required_scalar(&documents[0], "fence")?)?,
        next_sequence: canonical_u64(&required_scalar(&documents[0], "next")?)?,
    }))
}

async fn append_record(
    transaction: &mut Transaction,
    lease: &MigrationLease,
    current: ControlSnapshot,
    kind: &str,
    payload: &[u8],
) -> Result<JournalSequence, Diagnostic> {
    let next = current.next_sequence.checked_add(1).ok_or_else(|| {
        failure(
            DiagnosticCategory::ResourceLimit,
            "migration_typedb_sequence_overflow",
            "migration journal sequence exhausted the u64 domain",
        )
    })?;
    let sequence = JournalSequence::new(next)?;
    let key = format!(
        "{}#{}",
        lease.scope().managed_scope_id().as_str(),
        sequence.get()
    );
    let payload = std::str::from_utf8(payload).map_err(|_| {
        failure(
            DiagnosticCategory::InvalidContract,
            "migration_typedb_record_not_utf8",
            "canonical migration record bytes are not UTF-8",
        )
    })?;
    let digest = payload_digest(payload.as_bytes());
    let plan = data_plan::replace_and_insert(
        CONTROL_ENTITY,
        &[
            (CONTROL_SCOPE, lease.scope().managed_scope_id().as_str()),
            (LEASE_HOLDER, lease.holder().as_str()),
            (LEASE_FENCE, &lease.fence().get().to_string()),
            (LEASE_STATE, LEASE_HELD),
            (NEXT_SEQUENCE, &current.next_sequence.to_string()),
        ],
        &[
            (CONTROL_SCOPE, lease.scope().managed_scope_id().as_str()),
            (LEASE_HOLDER, lease.holder().as_str()),
            (LEASE_FENCE, &lease.fence().get().to_string()),
            (LEASE_STATE, LEASE_HELD),
            (NEXT_SEQUENCE, &next.to_string()),
        ],
        JOURNAL_ENTITY,
        &[
            (RECORD_KEY, &key),
            (CONTROL_SCOPE, lease.scope().managed_scope_id().as_str()),
            (RECORD_SEQUENCE, &next.to_string()),
            (RECORD_KIND, kind),
            (RECORD_PAYLOAD, payload),
            (RECORD_PAYLOAD_DIGEST, &digest),
        ],
    )?;
    let mut answers = transaction
        .execute_plan(&plan)
        .await
        .map_err(map_orm_error)?;
    if !matches!(answers.pop(), Some(PlanAnswer::Matched(1))) || !answers.is_empty() {
        return Err(stale_fence());
    }
    Ok(sequence)
}

async fn load_rows(
    transaction: &mut Transaction,
    scope: &ExecutionScope,
    kind: Option<&str>,
) -> Result<Vec<StoredRow>, Diagnostic> {
    let mut fixed = vec![(CONTROL_SCOPE, scope.managed_scope_id().as_str())];
    if let Some(kind) = kind {
        fixed.push((RECORD_KIND, kind));
    }
    let query = journal_read(
        "record",
        JOURNAL_ENTITY,
        &fixed,
        &[
            (RECORD_KEY, "key"),
            (RECORD_SEQUENCE, "sequence"),
            (RECORD_KIND, "kind"),
            (RECORD_PAYLOAD, "payload"),
            (RECORD_PAYLOAD_DIGEST, "digest"),
        ],
    )?;
    let mut rows = query_documents(transaction, &query)
        .await?
        .into_iter()
        .map(parse_stored_row)
        .collect::<Result<Vec<_>, _>>()?;
    rows.sort_by_key(|row| row.sequence);
    for pair in rows.windows(2) {
        if pair[0].sequence == pair[1].sequence || pair[0].key == pair[1].key {
            return Err(failure(
                DiagnosticCategory::Integrity,
                "migration_typedb_duplicate_journal_identity",
                "migration journal contains duplicate sequence or record identities",
            ));
        }
    }
    Ok(rows)
}

fn parse_stored_row(document: Value) -> Result<StoredRow, Diagnostic> {
    let key = required_scalar(&document, "key")?;
    let kind = required_scalar(&document, "kind")?;
    if !matches!(
        kind.as_str(),
        PLAN_RECORD_KIND
            | EVENT_RECORD_KIND
            | BACKFILL_EVENT_RECORD_KIND
            | DATA_STEP_EVENT_RECORD_KIND
            | APPLIED_RECORD_KIND
            | ROLLBACK_PLAN_RECORD_KIND
            | ROLLBACK_EVENT_RECORD_KIND
            | ROLLED_BACK_RECORD_KIND
            | type_bridge_contract::reserved::LEGACY_IMPORT_RECORD_KIND
            | type_bridge_contract::reserved::IMPORT_COMPLETE_RECORD_KIND
    ) {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            "migration_typedb_record_kind_unknown",
            "migration journal row has an unknown record kind",
        ));
    }
    let payload = required_scalar(&document, "payload")?.into_bytes();
    let digest = required_scalar(&document, "digest")?;
    if payload_digest(&payload) != digest {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "migration_typedb_payload_digest_mismatch",
            "migration journal payload digest does not match its bytes",
        ));
    }
    Ok(StoredRow {
        key,
        payload,
        sequence: JournalSequence::new(canonical_u64(&required_scalar(&document, "sequence")?)?)?,
    })
}

async fn query_documents<T: MigrationQuery + ?Sized>(
    transaction: &mut T,
    query: &DataQuery,
) -> Result<Vec<Value>, Diagnostic> {
    let mut answers = transaction
        .execute_plan(&query.plan)
        .await
        .map_err(map_orm_error)?;
    if answers.len() != 1 {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "migration_typedb_query_returned_no_documents",
            "TypeDB control query returned no document result",
        ));
    }
    query.documents(answers.remove(0))
}
async fn execute_data_plan<T: MigrationQuery + ?Sized>(
    transaction: &mut T,
    plan: &QueryPlan,
) -> Result<(), Diagnostic> {
    transaction
        .execute_plan(plan)
        .await
        .map_err(map_orm_error)?;
    Ok(())
}

fn required_scalar(document: &Value, key: &str) -> Result<String, Diagnostic> {
    let value = document
        .get(key)
        .ok_or_else(|| malformed_provider_row(key))?;
    scalar(value).ok_or_else(|| malformed_provider_row(key))
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(value) => Some(value.clone()),
        Value::Bool(value) => Some(value.to_string()),
        Value::Number(value) => Some(value.to_string()),
        Value::Object(value) => value.get("value").and_then(scalar),
        Value::Null | Value::Array(_) => None,
    }
}

fn canonical_u64(value: &str) -> Result<u64, Diagnostic> {
    let parsed = value
        .parse::<u64>()
        .map_err(|_| malformed_provider_row("u64"))?;
    if parsed.to_string() != value {
        return Err(malformed_provider_row("u64"));
    }
    Ok(parsed)
}

/// Whether a lease write changed the control row.
enum LeaseWrite {
    /// The condition held and the write committed.
    Applied,
    /// The condition no longer held; nothing was written.
    Lost,
}

/// Commit one conditional lease plan in its own staged write transaction.
///
/// A rejected commit is definite and maps to the released provider error.
/// When the outcome is unknown, one fresh read of `settled` (the state the
/// write leaves behind) can prove it applied; otherwise the original error
/// stands, because an absent row in one snapshot proves nothing.
async fn commit_lease_plan(
    database: &Database,
    plan: &QueryPlan,
    settled: &DataQuery,
) -> Result<LeaseWrite, Diagnostic> {
    let mut transaction =
        database.transaction(TransactionOptions::default().with_kind(TransactionKind::Write));
    let answer = transaction.stage_plan(plan).map_err(pending_failure)?;
    if let Err(error) = transaction.commit().await {
        if outcome_unknown(&error) && matches!(settled_exists(database, settled).await, Ok(true)) {
            return Ok(LeaseWrite::Applied);
        }
        return Err(map_orm_error(error.error.into_orm_error()));
    }
    match *answer.get().map_err(pending_failure)? {
        PlanAnswer::Matched(1) => Ok(LeaseWrite::Applied),
        PlanAnswer::Matched(0) => Ok(LeaseWrite::Lost),
        _ => Err(failure(
            DiagnosticCategory::Integrity,
            "migration_typedb_duplicate_control_row",
            "migration scope has more than one control row",
        )),
    }
}

fn outcome_unknown(error: &CommitError) -> bool {
    match error.failure.as_deref() {
        Some(Failure::Rejected { .. }) => false,
        Some(Failure::Indeterminate { .. }) => true,
        // Unclassified: only the commit request itself can have applied.
        _ => {
            error.op_index.is_none()
                && error.error.commit_failure_certainty()
                    != Some(CommitFailureCertainty::DefinitelyAborted)
        }
    }
}

fn pending_failure(error: PendingError) -> Diagnostic {
    match error {
        PendingError::InvalidPlan(diagnostic) | PendingError::NotAllowedInKind(diagnostic) => {
            *diagnostic
        }
        other => map_orm_error(OrmError::Transaction(other.to_string())),
    }
}

async fn settled_exists(database: &Database, query: &DataQuery) -> Result<bool, Diagnostic> {
    let mut transaction = open_read(database).await?;
    let documents = query_documents(&mut transaction, query).await;
    Ok(finish_read(&mut transaction, documents).await?.len() == 1)
}

/// The control row a lease write leaves behind: held by this holder and
/// fence, or free at this fence.
fn lease_state_query(lease: &MigrationLease, state: &str) -> Result<DataQuery, Diagnostic> {
    let scope = lease.scope().managed_scope_id().as_str();
    let fence = lease.fence().get().to_string();
    let mut fields = vec![(CONTROL_SCOPE, scope), (LEASE_FENCE, fence.as_str())];
    if state == LEASE_HELD {
        fields.push((LEASE_HOLDER, lease.holder().as_str()));
    }
    fields.push((LEASE_STATE, state));
    journal_exists("control", CONTROL_ENTITY, &fields)
}

async fn open_read(database: &Database) -> Result<Transaction, Diagnostic> {
    Transaction::open(
        database,
        TransactionKind::Read,
        TransactionOptions::default(),
    )
    .await
    .map_err(map_orm_error)
}

/// Close a read transaction, preferring the read's own failure.
async fn finish_read<T>(
    transaction: &mut Transaction,
    read: Result<T, Diagnostic>,
) -> Result<T, Diagnostic> {
    let close = transaction.close().await;
    let value = read?;
    close.map_err(map_orm_error)?;
    Ok(value)
}

async fn delete_open_plan(
    transaction: &mut Transaction,
    scope: &ExecutionScope,
) -> Result<(), Diagnostic> {
    let plan = data_plan::delete_kinds(
        JOURNAL_ENTITY,
        CONTROL_SCOPE,
        scope.managed_scope_id().as_str(),
        RECORD_KIND,
        &[
            PLAN_RECORD_KIND,
            EVENT_RECORD_KIND,
            BACKFILL_EVENT_RECORD_KIND,
            DATA_STEP_EVENT_RECORD_KIND,
        ],
    )?;
    execute_data_plan(transaction, &plan).await
}

async fn delete_open_rollback_plan(
    transaction: &mut Transaction,
    scope: &ExecutionScope,
) -> Result<(), Diagnostic> {
    let plan = data_plan::delete_kinds(
        JOURNAL_ENTITY,
        CONTROL_SCOPE,
        scope.managed_scope_id().as_str(),
        RECORD_KIND,
        &[
            ROLLBACK_PLAN_RECORD_KIND,
            ROLLBACK_EVENT_RECORD_KIND,
            BACKFILL_EVENT_RECORD_KIND,
            DATA_STEP_EVENT_RECORD_KIND,
        ],
    )?;
    execute_data_plan(transaction, &plan).await
}

async fn open_plan_exists(
    transaction: &mut Transaction,
    scope: &ExecutionScope,
) -> Result<bool, Diagnostic> {
    for kind in [PLAN_RECORD_KIND, ROLLBACK_PLAN_RECORD_KIND] {
        if !load_rows(transaction, scope, Some(kind)).await?.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn expected_plan_record(
    plan: &VerifiedMigrationApplyPlan,
    lease: &MigrationLease,
    fence: ExecutionFence,
) -> Result<PlanRecord, Diagnostic> {
    let source = plan.source_state().ok_or_else(|| {
        failure(
            DiagnosticCategory::InvalidContract,
            "migration_typedb_empty_plan_unsupported",
            "persistent execution store requires a non-empty apply plan",
        )
    })?;
    let historical = MigrationLease::new(lease.scope().clone(), lease.holder().clone(), fence);
    PlanRecord::from_verified_plan(&historical, plan, plan.applied_migrations(), source)
}

fn expected_rollback_plan_record(
    plan: &VerifiedMigrationRollbackPlan,
    lease: &MigrationLease,
    fence: ExecutionFence,
) -> Result<RollbackPlanRecord, Diagnostic> {
    let historical = MigrationLease::new(lease.scope().clone(), lease.holder().clone(), fence);
    let basis: Vec<MigrationId> = plan.applied_basis().into_iter().collect();
    RollbackPlanRecord::from_verified_rollback_plan(&historical, plan, &basis, plan.source_state())
}

fn decode_rollback_event_against_plan(
    bytes: &[u8],
    lease: &MigrationLease,
    plan: &VerifiedMigrationRollbackPlan,
) -> Result<RollbackStepEventRecord, Diagnostic> {
    let fence = persisted_fence(bytes, ROLLBACK_EVENT_RECORD_KIND)?;
    let historical = MigrationLease::new(lease.scope().clone(), lease.holder().clone(), fence);
    let mut matched = None;
    for rollback in plan.rollbacks() {
        for (step_index, step) in rollback.steps().iter().enumerate() {
            let Ok(reverse) = rollback.reverse_delta(step) else {
                continue;
            };
            for kind in [
                GroupJournalEventKind::BeforeCommit,
                GroupJournalEventKind::Committed,
                GroupJournalEventKind::CommitOutcomeUnknown,
                GroupJournalEventKind::DefinitelyAborted,
                GroupJournalEventKind::FormalOnlyAdvanced,
            ] {
                let observed = (kind == GroupJournalEventKind::Committed)
                    .then(|| reverse.target().managed_semantic_schema().clone());
                let Ok(candidate) =
                    RollbackStepEventRecord::new(&historical, rollback, step_index, kind, observed)
                else {
                    continue;
                };
                if let Ok(record) = decode_rollback_event(bytes, candidate)
                    && matched.replace(record).is_some()
                {
                    return Err(record_identity_mismatch());
                }
            }
        }
    }
    matched.ok_or_else(record_identity_mismatch)
}

fn decode_event_against_plan(
    bytes: &[u8],
    lease: &MigrationLease,
    plan: &VerifiedMigrationApplyPlan,
) -> Result<GroupEventRecord, Diagnostic> {
    let fence = persisted_fence(bytes, EVENT_RECORD_KIND)?;
    let historical = MigrationLease::new(lease.scope().clone(), lease.holder().clone(), fence);
    let mut matched = None;
    for migration in plan.migrations() {
        for group in migration.transaction_groups() {
            for kind in [
                GroupJournalEventKind::BeforeCommit,
                GroupJournalEventKind::Committed,
                GroupJournalEventKind::CommitOutcomeUnknown,
                GroupJournalEventKind::DefinitelyAborted,
                GroupJournalEventKind::FormalOnlyAdvanced,
            ] {
                let observed = if kind == GroupJournalEventKind::Committed {
                    Some(group_target(migration, group).clone())
                } else {
                    None
                };
                let Ok(candidate) =
                    GroupEventRecord::new(&historical, migration, group, kind, observed)
                else {
                    continue;
                };
                if let Ok(record) = decode_event(bytes, candidate)
                    && matched.replace(record).is_some()
                {
                    return Err(record_identity_mismatch());
                }
            }
        }
    }
    matched.ok_or_else(record_identity_mismatch)
}

fn decode_apply_backfill_event_against_plan(
    bytes: &[u8],
    lease: &MigrationLease,
    plan: &VerifiedMigrationApplyPlan,
) -> Result<BackfillEventRecord, Diagnostic> {
    let fence = persisted_fence(bytes, BACKFILL_EVENT_RECORD_KIND)?;
    let historical = MigrationLease::new(lease.scope().clone(), lease.holder().clone(), fence);
    let mut matched = None;
    for migration in plan.migrations() {
        for &step_index in migration.backfill_step_indices() {
            let Some((contract, _)) = migration
                .steps()
                .get(step_index)
                .and_then(|step| step.step().as_backfill())
            else {
                continue;
            };
            let Ok((kind, completion)) = decode_backfill_event_evidence(
                bytes,
                contract.plan_fingerprint(),
                BackfillExecutionDirection::Forward,
            ) else {
                continue;
            };
            let Ok(candidate) = BackfillEventRecord::new_apply(
                &historical,
                migration,
                step_index,
                kind,
                completion,
            ) else {
                continue;
            };
            if let Ok(record) = decode_backfill_event(bytes, candidate)
                && matched.replace(record).is_some()
            {
                return Err(record_identity_mismatch());
            }
        }
    }
    matched.ok_or_else(record_identity_mismatch)
}

fn decode_rollback_backfill_event_against_plan(
    bytes: &[u8],
    lease: &MigrationLease,
    plan: &VerifiedMigrationRollbackPlan,
) -> Result<BackfillEventRecord, Diagnostic> {
    let fence = persisted_fence(bytes, BACKFILL_EVENT_RECORD_KIND)?;
    let historical = MigrationLease::new(lease.scope().clone(), lease.holder().clone(), fence);
    let mut matched = None;
    for rollback in plan.rollbacks() {
        for (operation_index, operation) in rollback.operations().iter().enumerate() {
            let type_bridge_schema_migration::VerifiedMigrationRollbackOperation::Backfill(
                backfill_index,
            ) = operation
            else {
                continue;
            };
            let Some((contract, _)) = rollback
                .backfills()
                .get(*backfill_index)
                .and_then(|backfill| backfill.forward_step().as_backfill())
            else {
                continue;
            };
            let Ok((kind, completion)) = decode_backfill_event_evidence(
                bytes,
                contract.plan_fingerprint(),
                BackfillExecutionDirection::Reverse,
            ) else {
                continue;
            };
            let Ok(candidate) = BackfillEventRecord::new_rollback(
                &historical,
                rollback,
                operation_index,
                kind,
                completion,
            ) else {
                continue;
            };
            if let Ok(record) = decode_backfill_event(bytes, candidate)
                && matched.replace(record).is_some()
            {
                return Err(record_identity_mismatch());
            }
        }
    }
    matched.ok_or_else(record_identity_mismatch)
}

fn group_target<'a>(
    migration: &'a type_bridge_schema_migration::VerifiedMigrationApplyManifest,
    group: &VerifiedMigrationTransactionGroup,
) -> &'a type_bridge_contract::schema_fingerprint::ManagedSemanticSchemaFingerprint {
    migration
        .steps()
        .get(group.schema_delta_step_index())
        .and_then(|step| step.step().as_schema_delta())
        .expect("verified group terminates in one schema-delta step")
        .delta()
        .target()
        .managed_semantic_schema()
}

fn ensure_record_lease(
    lease: &MigrationLease,
    scope: &ExecutionScope,
    fence: ExecutionFence,
) -> Result<(), Diagnostic> {
    if lease.scope() == scope && lease.fence() == fence {
        Ok(())
    } else {
        Err(stale_fence())
    }
}

fn ensure_plan_membership(plan: &PlanRecord, event: &GroupEventRecord) -> Result<(), Diagnostic> {
    let found = plan
        .migration_ids()
        .iter()
        .zip(plan.manifest_digests())
        .any(|(id, digest)| id == event.migration_id() && *digest == event.manifest_digest());
    if found {
        Ok(())
    } else {
        Err(record_identity_mismatch())
    }
}

fn ensure_applied_membership(plan: &PlanRecord, applied: &AppliedRecord) -> Result<(), Diagnostic> {
    let found = plan
        .migration_ids()
        .iter()
        .zip(plan.manifest_digests())
        .any(|(id, digest)| id == applied.migration_id() && *digest == applied.manifest_digest());
    if found {
        Ok(())
    } else {
        Err(record_identity_mismatch())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum JournalSchemaState {
    Empty,
    Exact,
}

fn journal_schema_state(export: &str) -> Result<JournalSchemaState, Diagnostic> {
    if export.trim().is_empty() {
        return Ok(JournalSchemaState::Empty);
    }
    let document = DocumentId::new("typebridge-journal-control-provider-export.typeql")?;
    let original = type_bridge_schema_compat::released_typeql_to_declared_lossless_projection(
        document.clone(),
        export,
    )
    .map_err(|_| {
        failure(
            DiagnosticCategory::Integrity,
            "migration_typedb_export_invalid",
            "journal schema cannot be decoded losslessly",
        )
    })?;
    let partitioned = partition_typeql_export_lossless(document, export)?;
    if original.facts().next().is_none() {
        return Ok(JournalSchemaState::Empty);
    }
    if partitioned.user().facts().next().is_some()
        || partitioned.legacy_control().facts().next().is_some()
    {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "migration_typedb_journal_database_not_exclusive",
            "journal database contains non-journal schema and will not be claimed or modified",
        ));
    }
    let expected_document = DocumentId::new("typebridge-journal-control-schema.typeql")?;
    let expected =
        typeql_to_declared(expected_document, JOURNAL_CONTROL_SCHEMA_TYPEQL).map_err(|_| {
            failure(
                DiagnosticCategory::InvalidContract,
                "migration_typedb_frozen_schema_invalid",
                "frozen TypeDB control schema cannot be normalized",
            )
        })?;
    if original.declared_identity_fingerprint() != expected.declared_identity_fingerprint() {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "migration_typedb_control_schema_mismatch",
            "reserved TypeDB migration control schema differs from the frozen contract",
        )
        .with_detail("control_contract", "journal-control"));
    }
    Ok(JournalSchemaState::Exact)
}

fn insert_journal_owner_query(
    managed_database_name: &str,
    managed_scope_id: &ManagedScopeId,
) -> Result<QueryPlan, Diagnostic> {
    journal_insert(
        "owner",
        JOURNAL_OWNER_ENTITY,
        &[
            (JOURNAL_OWNER_KEY, JOURNAL_OWNER_SINGLETON_KEY),
            (JOURNAL_OWNER_MANAGED_DATABASE, managed_database_name),
            (JOURNAL_OWNER_MANAGED_SCOPE, managed_scope_id.as_str()),
        ],
    )
}

async fn require_journal_owner(
    transaction: &mut Transaction,
    managed_database_name: &str,
    managed_scope_id: &ManagedScopeId,
) -> Result<(), Diagnostic> {
    let query = journal_read(
        "owner",
        JOURNAL_OWNER_ENTITY,
        &[],
        &[
            (JOURNAL_OWNER_KEY, "key"),
            (JOURNAL_OWNER_MANAGED_DATABASE, "database"),
            (JOURNAL_OWNER_MANAGED_SCOPE, "scope"),
        ],
    )?;
    let documents = query_documents(transaction, &query).await?;
    let exact = documents.len() == 1
        && required_scalar(&documents[0], "key")? == JOURNAL_OWNER_SINGLETON_KEY
        && required_scalar(&documents[0], "database")? == managed_database_name
        && required_scalar(&documents[0], "scope")? == managed_scope_id.as_str();
    if exact {
        Ok(())
    } else {
        Err(failure(
            DiagnosticCategory::Integrity,
            "migration_typedb_journal_owner_mismatch",
            "journal database owner identity is missing, duplicated, or bound to another managed database or scope",
        ))
    }
}

fn control_schema_matches(
    export: &str,
    expected_schema: &str,
    contract: &'static str,
) -> Result<bool, Diagnostic> {
    if !export.contains(crate::TYPEBRIDGE_INTERNAL_PREFIX) {
        return Ok(false);
    }
    let document = DocumentId::new(format!("typebridge-{contract}-provider-export.typeql"))?;
    let partitioned = partition_typeql_export(document, export)?;
    if partitioned.internal().facts().next().is_none() {
        return Ok(false);
    }
    let expected_document = DocumentId::new(format!("typebridge-{contract}-schema.typeql"))?;
    let expected = typeql_to_declared(expected_document, expected_schema).map_err(|_| {
        failure(
            DiagnosticCategory::InvalidContract,
            "migration_typedb_frozen_schema_invalid",
            "frozen TypeDB control schema cannot be normalized",
        )
    })?;
    if partitioned.internal().declared_identity_fingerprint()
        != expected.declared_identity_fingerprint()
    {
        return Err(failure(
            DiagnosticCategory::Integrity,
            "migration_typedb_control_schema_mismatch",
            "reserved TypeDB migration control schema differs from the frozen contract",
        )
        .with_detail("control_contract", contract));
    }
    Ok(true)
}

fn journal_read(
    _variable: &str,
    kind: &str,
    fixed: &[(&str, &str)],
    bound: &[(&str, &str)],
) -> Result<DataQuery, Diagnostic> {
    data_plan::read(kind, fixed, bound)
}
fn journal_exists(
    _variable: &str,
    kind: &str,
    fixed: &[(&str, &str)],
) -> Result<DataQuery, Diagnostic> {
    data_plan::read(kind, fixed, &[])
}
fn journal_insert(
    _variable: &str,
    kind: &str,
    fields: &[(&str, &str)],
) -> Result<QueryPlan, Diagnostic> {
    data_plan::insert(kind, fields)
}

fn payload_digest(payload: &[u8]) -> String {
    let digest = Sha256::digest(payload);
    let mut encoded = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        write!(&mut encoded, "{byte:02x}").expect("writing to String cannot fail");
    }
    encoded
}

fn map_orm_error(error: OrmError) -> Diagnostic {
    failure(
        DiagnosticCategory::InvalidContract,
        "migration_typedb_provider_error",
        "TypeDB migration execution store operation failed",
    )
    .with_detail("provider", error.to_string())
}

async fn rollback_schema_error(
    transaction: &mut Transaction,
    primary: Diagnostic,
    operation: &'static str,
) -> Diagnostic {
    match rollback_and_close(transaction).await {
        Ok(()) => primary,
        Err(cleanup) => schema_cleanup_failure(cleanup, Some(&primary), operation),
    }
}

fn schema_cleanup_failure(
    cleanup: OrmError,
    primary: Option<&Diagnostic>,
    operation: &'static str,
) -> Diagnostic {
    let mut diagnostic = failure(
        DiagnosticCategory::Integrity,
        "migration_typedb_schema_guard_cleanup_uncertain",
        "TypeDB schema transaction termination was not acknowledged",
    )
    .with_detail("operation", operation)
    .with_detail("cleanup", cleanup.to_string());
    if let Some(primary) = primary {
        diagnostic = diagnostic
            .with_detail("primary_code", primary.code().as_str().to_owned())
            .with_detail("primary", primary.to_string());
    }
    diagnostic
}

fn stale_fence() -> Diagnostic {
    failure(
        DiagnosticCategory::Integrity,
        "migration_execution_stale_fence",
        "migration execution lease is not the current active holder and fence",
    )
}

fn no_open_plan() -> Diagnostic {
    failure(
        DiagnosticCategory::InvalidContract,
        "migration_typedb_open_plan_missing",
        "migration journal write requires one open execution plan",
    )
}

fn record_identity_mismatch() -> Diagnostic {
    failure(
        DiagnosticCategory::Integrity,
        "migration_typedb_record_identity_mismatch",
        "persisted migration record does not match independently verified execution evidence",
    )
}

fn malformed_provider_row(field: &str) -> Diagnostic {
    failure(
        DiagnosticCategory::InvalidContract,
        "migration_typedb_row_malformed",
        "TypeDB migration control row is missing a canonical scalar field",
    )
    .with_detail("field", field.to_owned())
}

fn failure(category: DiagnosticCategory, code: &'static str, message: &'static str) -> Diagnostic {
    Diagnostic::new(
        category,
        DiagnosticCode::new(code).expect("static diagnostic code is valid"),
        message,
    )
}

async fn rollback_and_close(transaction: &mut Transaction) -> Result<(), OrmError> {
    let rollback = transaction.rollback().await;
    let close = transaction.close().await;
    rollback.and(close)
}

// Both concrete owners share the released fence validation without changing its API.
trait MigrationQuery: Send {
    fn execute_plan<'a>(
        &'a mut self,
        plan: &'a QueryPlan,
    ) -> type_bridge_orm::session::backend::BoxFuture<'a, Result<Vec<PlanAnswer>, OrmError>>;
}
impl MigrationQuery for Transaction {
    fn execute_plan<'a>(
        &'a mut self,
        plan: &'a QueryPlan,
    ) -> type_bridge_orm::session::backend::BoxFuture<'a, Result<Vec<PlanAnswer>, OrmError>> {
        Box::pin(async move {
            let limits = type_bridge_orm::QueryExecutionResourceLimits::default();
            self.execute_plans(
                std::slice::from_ref(plan),
                &limits,
                &type_bridge_orm::AnswerCancellation::default(),
                type_bridge_orm::QueryExecutionDeadline::for_limits(limits),
            )
            .await
        })
    }
}
impl MigrationQuery for type_bridge_orm::OwnedTransaction {
    fn execute_plan<'a>(
        &'a mut self,
        plan: &'a QueryPlan,
    ) -> type_bridge_orm::session::backend::BoxFuture<'a, Result<Vec<PlanAnswer>, OrmError>> {
        Box::pin(async move {
            let limits = type_bridge_orm::QueryExecutionResourceLimits::default();
            self.execute_plans(
                std::slice::from_ref(plan),
                &limits,
                &type_bridge_orm::AnswerCancellation::default(),
                type_bridge_orm::QueryExecutionDeadline::for_limits(limits),
            )
            .await
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {

    #[tokio::test]
    async fn journal_owner_plan_preserves_released_values_and_escaping() {
        fn literal(value: &str) -> String {
            serde_json::to_string(value).unwrap()
        }
        fn baseline_insert_journal_owner_query(
            managed_database_name: &str,
            managed_scope_id: &ManagedScopeId,
        ) -> String {
            format!(
                "insert $inserted0 isa {JOURNAL_OWNER_ENTITY}, has {JOURNAL_OWNER_KEY} {}, has {JOURNAL_OWNER_MANAGED_DATABASE} {}, has {JOURNAL_OWNER_MANAGED_SCOPE} {};",
                literal(JOURNAL_OWNER_SINGLETON_KEY),
                literal(managed_database_name),
                literal(managed_scope_id.as_str()),
            )
        }
        let scope_id = ManagedScopeId::new("parity-scope").unwrap();
        let cases = [(
            insert_journal_owner_query("managed\"database", &scope_id).unwrap(),
            baseline_insert_journal_owner_query("managed\"database", &scope_id),
        )];
        for (new, old) in cases {
            let (new, _) = super::lease_tests::lowered(false, &new).await;
            assert!(tql::equivalent(&new, &old).unwrap(), "{new} != {old}");
        }
    }
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use type_bridge_contract::capability::CapabilitySet;
    use type_bridge_contract::codec::FormatVersion;
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::id::{TypeId, TypeKind};
    use type_bridge_contract::migration::{
        MigrationAppLabel, MigrationName, MigrationStepId, SchemaDeltaStep,
    };
    use type_bridge_contract::schema::{
        DeclaredSchema, SchemaFact, SourceSpan, SourcedSchemaFact, TypeFact,
    };
    use type_bridge_core_lib::version::Version;
    use type_bridge_orm::session::backend::{BoxFuture, DriverBackend, TransactionOps, TxType};
    use type_bridge_orm::{DatabaseConnectionAuthority, OrmError};
    use type_bridge_schema::{diff_managed, inverse_delta, managed_schema_state};
    use type_bridge_schema_migration::{
        MigrationExecutionProvider, MigrationProfile, SchemaMigrationDraft, build_verified_manifest,
    };

    use super::*;
    use crate::provider::TypeDbMigrationProvider;

    struct NoIoBackend {
        calls: Arc<AtomicUsize>,
    }

    struct AdministrationBackend {
        database: String,
        exists: Arc<AtomicBool>,
        schema: String,
        deletes: Arc<AtomicUsize>,
    }

    impl DriverBackend for AdministrationBackend {
        fn open_transaction(
            &self,
            _database: &str,
            _tx_type: TxType,
        ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
            Box::pin(async { Err(OrmError::Connection("unexpected transaction".to_owned())) })
        }

        fn is_open(&self) -> bool {
            true
        }

        fn server_version(&self) -> Option<Version> {
            Some(Version::new(3, 13, 6))
        }

        fn close_connection(&self) -> Result<(), OrmError> {
            Ok(())
        }

        fn database_exists(&self, database: &str) -> BoxFuture<'_, Result<bool, OrmError>> {
            let exists = database == self.database && self.exists.load(Ordering::SeqCst);
            Box::pin(async move { Ok(exists) })
        }

        fn create_database(&self, _database: &str) -> BoxFuture<'_, Result<(), OrmError>> {
            self.exists.store(true, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }

        fn delete_database(&self, _database: &str) -> BoxFuture<'_, Result<(), OrmError>> {
            self.deletes.fetch_add(1, Ordering::SeqCst);
            self.exists.store(false, Ordering::SeqCst);
            Box::pin(async { Ok(()) })
        }

        fn schema_text(&self, _database: &str) -> BoxFuture<'_, Result<String, OrmError>> {
            let schema = self.schema.clone();
            Box::pin(async move { Ok(schema) })
        }
    }

    fn administration_database(
        name: impl Into<String>,
        authority: DatabaseConnectionAuthority,
        exists: Arc<AtomicBool>,
        schema: impl Into<String>,
        deletes: Arc<AtomicUsize>,
    ) -> Arc<Database> {
        let name = name.into();
        Arc::new(Database::with_backend_authority(
            Box::new(AdministrationBackend {
                database: name.clone(),
                exists,
                schema: schema.into(),
                deletes,
            }),
            name,
            authority,
        ))
    }

    impl DriverBackend for NoIoBackend {
        fn open_transaction(
            &self,
            _database: &str,
            _tx_type: TxType,
        ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(OrmError::Connection("unexpected backend I/O".to_owned())) })
        }

        fn is_open(&self) -> bool {
            self.calls.fetch_add(1, Ordering::SeqCst);
            true
        }

        fn server_version(&self) -> Option<Version> {
            Some(Version::new(3, 13, 6))
        }

        fn close_connection(&self) -> Result<(), OrmError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Err(OrmError::Connection("unexpected backend I/O".to_owned()))
        }

        fn database_exists(&self, _database: &str) -> BoxFuture<'_, Result<bool, OrmError>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(OrmError::Connection("unexpected backend I/O".to_owned())) })
        }

        fn create_database(&self, _database: &str) -> BoxFuture<'_, Result<(), OrmError>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(OrmError::Connection("unexpected backend I/O".to_owned())) })
        }

        fn delete_database(&self, _database: &str) -> BoxFuture<'_, Result<(), OrmError>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(OrmError::Connection("unexpected backend I/O".to_owned())) })
        }

        fn schema_text(&self, _database: &str) -> BoxFuture<'_, Result<String, OrmError>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(OrmError::Connection("unexpected backend I/O".to_owned())) })
        }
    }

    fn no_io_database(
        name: String,
        calls: Arc<AtomicUsize>,
        authority: Option<DatabaseConnectionAuthority>,
    ) -> Arc<Database> {
        let backend = Box::new(NoIoBackend { calls });
        Arc::new(match authority {
            Some(authority) => Database::with_backend_authority(backend, name, authority),
            None => Database::with_backend(backend, name),
        })
    }

    fn supported_context(scope: ManagedScopeId) -> ManagedDeltaContext {
        ManagedDeltaContext::new(
            scope,
            SemanticProfileId::new("typedb-3.13.6/v1").expect("supported profile"),
            CapabilitySet::new(),
        )
    }

    fn declared(labels: &[&str]) -> DeclaredSchema {
        let facts = labels.iter().enumerate().map(|(index, label)| {
            let offset = u64::try_from(index).expect("fixture offset");
            let line = u32::try_from(index + 1).expect("fixture line");
            SourcedSchemaFact::new(
                SchemaFact::Type(
                    TypeFact::new(TypeId::new(TypeKind::Entity, *label).expect("fixture type ID"))
                        .expect("fixture type"),
                ),
                SourceSpan::new(
                    DocumentId::new("store-context-fixture").expect("document ID"),
                    offset,
                    offset + 1,
                    line,
                    1,
                    line,
                    2,
                )
                .expect("source span"),
            )
        });
        DeclaredSchema::from_facts(FormatVersion::V1, CapabilitySet::new(), facts)
            .expect("declared fixture")
    }

    /// The ledger record the migration reference shows: `applied` for its
    /// v1 manifest example at fence 1.
    fn reference_applied_record() -> Vec<u8> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let manifest = type_bridge_schema_migration::decode_verified_manifest(
            &std::fs::read(root.join("tests/contracts/migration/manifest-v1.json")).unwrap(),
            (
                &declared(&[]),
                &ManagedDeltaContext::new(
                    ManagedScopeId::new("example-schema").unwrap(),
                    SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
                    type_bridge_schema_migration::migration_runtime_capability_vocabulary()
                        .unwrap(),
                ),
            ),
        )
        .unwrap();
        let lease = MigrationLease::new(
            ExecutionScope::new(ManagedScopeId::new("example-schema").unwrap()),
            LeaseHolderId::new("type-bridge-cli").unwrap(),
            ExecutionFence::new(1).unwrap(),
        );
        encode_applied(&AppliedRecord::from_verified_manifest_contract(&lease, &manifest).unwrap())
            .unwrap()
    }

    #[test]
    fn the_referenced_ledger_record_is_re_derived() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let fixture =
            std::fs::read(root.join("tests/contracts/migration/applied-record.json")).unwrap();
        assert_eq!(fixture, reference_applied_record());
        let inspected = inspect_ledger_record(&fixture, false, "example-schema").unwrap();
        assert_eq!(inspected.migration_id.name().as_str(), "0001_person");
    }

    #[test]
    #[ignore = "rewrites a committed fixture; run explicitly and review the diff"]
    fn regenerate_the_referenced_ledger_record() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        std::fs::write(
            root.join("tests/contracts/migration/applied-record.json"),
            reference_applied_record(),
        )
        .unwrap();
    }

    #[test]
    fn only_retired_pairs_of_absent_migrations_are_accepted_unmatched() {
        let context = supported_context(ManagedScopeId::new("retired-scope").unwrap());
        let manifest = verified_manifest_for_context(&context);
        let scope = ExecutionScope::new(context.scope_id().clone());
        let holder = LeaseHolderId::new("retired-test").unwrap();
        let lease = |fence| {
            MigrationLease::new(
                scope.clone(),
                holder.clone(),
                ExecutionFence::new(fence).unwrap(),
            )
        };
        let applied = encode_applied(
            &AppliedRecord::from_verified_manifest_contract(&lease(1), &manifest).unwrap(),
        )
        .unwrap();
        let rolled_back = encode_rolled_back(
            &RolledBackRecord::from_verified_manifest_contract(&lease(2), &manifest).unwrap(),
        )
        .unwrap();
        let inspect = |bytes: &[u8], rolled_back| {
            inspect_ledger_record(bytes, rolled_back, "retired-scope").unwrap()
        };
        let row = |sequence, rolled_back, bytes: &[u8]| {
            (
                JournalSequence::new(sequence).unwrap(),
                rolled_back,
                inspect(bytes, rolled_back),
            )
        };
        assert_eq!(
            retire_pairs(vec![row(4, true, &rolled_back), row(3, false, &applied)]).unwrap(),
            BTreeSet::from([manifest.id().clone()])
        );
        // Still applied, retired before it was applied, retired twice, or
        // retired by a record that does not swap the endpoints: refused.
        let mut unswapped = inspect(&rolled_back, true);
        std::mem::swap(&mut unswapped.source, &mut unswapped.target);
        for rows in [
            vec![row(1, false, &applied)],
            vec![row(1, true, &rolled_back), row(2, false, &applied)],
            vec![
                row(1, false, &applied),
                row(2, true, &rolled_back),
                row(3, true, &rolled_back),
            ],
            vec![
                row(1, false, &applied),
                (JournalSequence::new(2).unwrap(), true, unswapped),
            ],
        ] {
            assert_eq!(
                retire_pairs(rows).unwrap_err().code().as_str(),
                "migration_typedb_record_identity_mismatch"
            );
        }
        // Only a well-formed record of this scope and kind is read.
        let mut spaced = applied.clone();
        spaced.push(b' ');
        for (bytes, rolled_back, scope) in [
            (&applied, false, "other-scope"),
            (&applied, true, "retired-scope"),
            (&spaced, false, "retired-scope"),
        ] {
            assert!(inspect_ledger_record(bytes, rolled_back, scope).is_err());
        }
    }

    fn verified_manifest_for_context(
        context: &ManagedDeltaContext,
    ) -> VerifiedSchemaMigrationManifest {
        let source = declared(&[]);
        let target = declared(&["person"]);
        let delta = diff_managed(&source, &target, context).expect("fixture delta");
        let reverse = inverse_delta(&delta).expect("fixture inverse");
        let step = SchemaDeltaStep::new(
            MigrationStepId::new("define-person").expect("step ID"),
            delta,
            Some(reverse),
        )
        .expect("schema step");
        let id = MigrationId::from_components(
            MigrationAppLabel::new("store-context").expect("app label"),
            MigrationName::new("0001_person").expect("migration name"),
        );
        let draft = SchemaMigrationDraft::new(id, Vec::new(), vec![step]).expect("draft");
        build_verified_manifest(draft, (&source, context)).expect("verified manifest")
    }

    #[test]
    fn database_authority_mismatch_rejects_before_backend_io_without_identity_leakage() {
        const SENTINEL: &str = "TB_PROVIDER_SECRET_89ab";
        let calls = Arc::new(AtomicUsize::new(0));
        let managed_name = format!("managed-{SENTINEL}");
        let journal_name = derived_journal_database_name(&managed_name);
        let managed = no_io_database(managed_name, Arc::clone(&calls), None);
        let journal = no_io_database(journal_name, Arc::clone(&calls), None);
        let scope = ManagedScopeId::new("authority-test-scope").unwrap();
        let context = supported_context(scope.clone());

        let result = TypeDbExecutionBinding::new(managed, journal, context);
        let Err(error) = result else {
            panic!("independent custom backend authorities must reject");
        };
        assert_eq!(
            error.code().as_str(),
            "migration_typedb_database_authority_mismatch"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        let rendered = format!("{error}\n{error:?}");
        assert!(!rendered.contains(SENTINEL), "{rendered}");
        assert!(std::error::Error::source(&error).is_none());
    }

    #[test]
    fn explicitly_shared_custom_backend_authority_constructs_one_pair() {
        let calls = Arc::new(AtomicUsize::new(0));
        let authority = DatabaseConnectionAuthority::isolated();
        let managed = no_io_database(
            "managed".to_owned(),
            Arc::clone(&calls),
            Some(authority.clone()),
        );
        let journal = no_io_database(
            derived_journal_database_name("managed"),
            Arc::clone(&calls),
            Some(authority),
        );
        let scope = ManagedScopeId::new("authority-test-scope").unwrap();
        let context = supported_context(scope.clone());
        let catalog =
            VerifiedMigrationCatalog::new(std::iter::empty::<&VerifiedSchemaMigrationManifest>())
                .unwrap();

        let binding = TypeDbExecutionBinding::new(managed, journal, context)
            .expect("shared authority must create one exact execution binding");
        assert!(
            ManagedDatabasePairAdministrator::new(
                Arc::clone(binding.managed_database()),
                Arc::clone(binding.journal_database()),
                scope,
            )
            .is_ok(),
            "pair administration binds the same immutable provider and name authority",
        );
        assert!(TypeDbMigrationStore::new(&binding, catalog).is_ok());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn managed_database_binding_derives_one_journal_without_io() {
        let calls = Arc::new(AtomicUsize::new(0));
        let managed = no_io_database("managed".to_owned(), Arc::clone(&calls), None);
        let administrator = ManagedDatabasePairAdministrator::from_managed_database(
            managed,
            ManagedScopeId::new("administration-scope").unwrap(),
        )
        .unwrap();

        assert_eq!(
            administrator.inner.managed_database.database_name(),
            "managed"
        );
        assert_eq!(
            administrator.inner.journal_database.database_name(),
            "managed__tb_journal"
        );
        assert!(
            administrator
                .inner
                .managed_database
                .shares_connection_authority_with(&administrator.inner.journal_database)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn pair_administration_creates_only_the_verified_bound_database() {
        let authority = DatabaseConnectionAuthority::isolated();
        let managed_exists = Arc::new(AtomicBool::new(false));
        let journal_exists = Arc::new(AtomicBool::new(false));
        let deletes = Arc::new(AtomicUsize::new(0));
        let administrator = ManagedDatabasePairAdministrator::new(
            administration_database(
                "managed",
                authority.clone(),
                Arc::clone(&managed_exists),
                "",
                Arc::clone(&deletes),
            ),
            administration_database(
                derived_journal_database_name("managed"),
                authority,
                Arc::clone(&journal_exists),
                "",
                Arc::clone(&deletes),
            ),
            ManagedScopeId::new("administration-scope").unwrap(),
        )
        .unwrap();

        assert!(!administrator.database_exists().await.unwrap());
        assert_eq!(
            administrator.create_database_outcome().await.unwrap(),
            ManagedDatabasePairCreateOutcome::Created
        );
        assert!(administrator.database_exists().await.unwrap());
        assert_eq!(
            administrator.create_database_outcome().await.unwrap(),
            ManagedDatabasePairCreateOutcome::AlreadyExists
        );
        assert!(!journal_exists.load(Ordering::SeqCst));
        assert_eq!(deletes.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn pair_delete_preserves_old_journal_until_other_deletes_succeed() {
        #[derive(Clone)]
        struct DeleteBackend(Arc<std::sync::Mutex<DeleteState>>);
        struct DeleteState {
            names: BTreeSet<String>,
            fail: Option<String>,
            deleted: Vec<String>,
        }
        impl DriverBackend for DeleteBackend {
            fn is_open(&self) -> bool {
                true
            }
            fn server_version(&self) -> Option<Version> {
                Some(Version::new(3, 13, 6))
            }
            fn database_exists(&self, name: &str) -> BoxFuture<'_, Result<bool, OrmError>> {
                let exists = self.0.lock().unwrap().names.contains(name);
                Box::pin(async move { Ok(exists) })
            }
            fn schema_text(&self, name: &str) -> BoxFuture<'_, Result<String, OrmError>> {
                let schema = if name.ends_with("__tbv2_journal") {
                    type_bridge_contract::reserved::IMPORT_LEGACY_JOURNAL_CONTROL_SCHEMA_TYPEQL
                } else if name.ends_with("__tb_journal") {
                    JOURNAL_CONTROL_SCHEMA_TYPEQL
                } else {
                    type_bridge_contract::reserved::IMPORT_LEGACY_MANAGED_FENCE_SCHEMA_TYPEQL
                }
                .to_owned();
                Box::pin(async move { Ok(schema) })
            }
            fn delete_database(&self, name: &str) -> BoxFuture<'_, Result<(), OrmError>> {
                let mut state = self.0.lock().unwrap();
                let result = if state.fail.as_deref() == Some(name) {
                    Err(OrmError::Connection("injected delete failure".into()))
                } else {
                    state.deleted.push(name.to_owned());
                    state.names.remove(name);
                    Ok(())
                };
                Box::pin(async move { result })
            }
            fn open_transaction(
                &self,
                _: &str,
                _: TxType,
            ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
                let tx: Box<dyn TransactionOps> = Box::new(self.clone());
                Box::pin(async move { Ok(tx) })
            }
        }
        impl TransactionOps for DeleteBackend {
            fn query(
                &mut self,
                query: &str,
            ) -> BoxFuture<'_, Result<type_bridge_orm::session::backend::QueryResult, OrmError>>
            {
                let fields = if query.contains("journal-owner") {
                    vec![
                        ("key", "typebridge-journal-owner/v1"),
                        ("database", "managed"),
                        ("scope", "delete-scope"),
                    ]
                } else {
                    vec![("scope", "delete-scope"), ("fence", "1"), ("next", "0")]
                };
                let row = fields.into_iter().enumerate().map(|(index,(key,value))| (format!("{key}{}",index+1), serde_json::json!({"kind":"value", "value":{"kind":"string", "value":value}}))).collect::<serde_json::Map<_,_>>();
                Box::pin(async move {
                    Ok(type_bridge_orm::session::backend::QueryResult::Rows(vec![
                        serde_json::Value::Object(row),
                    ]))
                })
            }
            fn commit(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
                panic!("read only")
            }
            fn rollback(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
                panic!("read only")
            }
            fn close(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
                Box::pin(async { Ok(()) })
            }
        }
        for controlled in [false, true] {
            for failure in ["managed__tb_journal", "managed"] {
                let state = Arc::new(std::sync::Mutex::new(DeleteState {
                    names: ["managed", "managed__tb_journal", "managed__tbv2_journal"]
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    fail: Some(failure.to_owned()),
                    deleted: vec![],
                }));
                let managed = Arc::new(Database::with_backend(
                    Box::new(DeleteBackend(Arc::clone(&state))),
                    "managed",
                ));
                let journal = Arc::new(managed.derived_journal_database());
                let admin = ManagedDatabasePairAdministrator::new(
                    managed,
                    journal,
                    ManagedScopeId::new("delete-scope").unwrap(),
                )
                .unwrap();
                let plan = admin.plan_delete().await.unwrap();
                let result = if controlled {
                    plan.execute_controlled(&MigrationExecutionControl::default())
                        .await
                } else {
                    plan.execute().await
                };
                assert!(result.is_err());
                assert!(
                    state
                        .lock()
                        .unwrap()
                        .names
                        .contains("managed__tbv2_journal")
                );
                state.lock().unwrap().fail = None;
                let plan = admin
                    .plan_delete()
                    .await
                    .expect("failed deletion must remain retryable");
                if controlled {
                    plan.execute_controlled(&MigrationExecutionControl::default())
                        .await
                        .unwrap();
                } else {
                    plan.execute().await.unwrap();
                }
                let state = state.lock().unwrap();
                assert!(state.names.is_empty());
                assert_eq!(state.deleted.last().unwrap(), "managed__tbv2_journal");
            }
        }

        for controlled in [false, true] {
            let state = Arc::new(std::sync::Mutex::new(DeleteState {
                names: ["managed", "managed__tb_journal"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                fail: Some("managed".to_owned()),
                deleted: vec![],
            }));
            let managed = Arc::new(Database::with_backend(
                Box::new(DeleteBackend(Arc::clone(&state))),
                "managed",
            ));
            let admin = ManagedDatabasePairAdministrator::new(
                Arc::clone(&managed),
                Arc::new(managed.derived_journal_database()),
                ManagedScopeId::new("delete-scope").unwrap(),
            )
            .unwrap();
            let plan = admin.plan_delete().await.unwrap();
            let result = if controlled {
                plan.execute_controlled(&MigrationExecutionControl::default())
                    .await
            } else {
                plan.execute().await
            };
            assert!(result.is_err());
            let error = admin.inspect().await.unwrap_err();
            assert_eq!(
                error.code().as_str(),
                "migration_typedb_managed_pair_incomplete"
            );
            assert!(error.message().contains("bare Database.delete_database()"));
            state.lock().unwrap().fail = None;
            managed.delete_database().await.unwrap();
            assert_eq!(
                admin.inspect().await.unwrap(),
                ManagedDatabasePairState::Absent
            );
        }
    }

    #[tokio::test]
    async fn pair_administration_deletes_only_absent_or_standalone_bound_state() {
        let authority = DatabaseConnectionAuthority::isolated();
        let managed_exists = Arc::new(AtomicBool::new(true));
        let journal_exists = Arc::new(AtomicBool::new(false));
        let managed_deletes = Arc::new(AtomicUsize::new(0));
        let journal_deletes = Arc::new(AtomicUsize::new(0));
        let managed = administration_database(
            "managed",
            authority.clone(),
            Arc::clone(&managed_exists),
            "",
            Arc::clone(&managed_deletes),
        );
        let journal = administration_database(
            derived_journal_database_name("managed"),
            authority,
            Arc::clone(&journal_exists),
            "",
            Arc::clone(&journal_deletes),
        );
        let administrator = ManagedDatabasePairAdministrator::new(
            managed,
            journal,
            ManagedScopeId::new("administration-scope").unwrap(),
        )
        .unwrap();
        let absent_administrator = administrator.clone();
        let plan = administrator.plan_delete().await.unwrap();
        drop(administrator);
        assert_eq!(
            plan.inspected_state(),
            ManagedDatabasePairState::StandaloneManaged
        );
        assert_eq!(
            plan.execute().await.unwrap(),
            ManagedDatabasePairDeleteOutcome::DeletedStandaloneManaged
        );
        assert!(!managed_exists.load(Ordering::SeqCst));
        assert_eq!(managed_deletes.load(Ordering::SeqCst), 1);
        assert_eq!(journal_deletes.load(Ordering::SeqCst), 0);

        let absent = absent_administrator.plan_delete().await.unwrap();
        assert_eq!(absent.inspected_state(), ManagedDatabasePairState::Absent);
        assert_eq!(
            absent.execute().await.unwrap(),
            ManagedDatabasePairDeleteOutcome::AlreadyAbsent
        );
    }

    #[tokio::test]
    async fn pair_administration_rejects_partial_control_state_and_stale_admission() {
        let authority = DatabaseConnectionAuthority::isolated();
        let managed_exists = Arc::new(AtomicBool::new(true));
        let journal_exists = Arc::new(AtomicBool::new(false));
        let deletes = Arc::new(AtomicUsize::new(0));
        let managed = administration_database(
            "managed",
            authority.clone(),
            Arc::clone(&managed_exists),
            format!("entity {};", crate::TYPEBRIDGE_INTERNAL_PREFIX),
            Arc::clone(&deletes),
        );
        let journal = administration_database(
            derived_journal_database_name("managed"),
            authority.clone(),
            Arc::clone(&journal_exists),
            "",
            Arc::clone(&deletes),
        );
        let administrator = ManagedDatabasePairAdministrator::new(
            managed,
            journal,
            ManagedScopeId::new("administration-scope").unwrap(),
        )
        .unwrap();
        let error = match administrator.plan_delete().await {
            Ok(_) => panic!("partial control state must not produce a deletion plan"),
            Err(error) => error,
        };
        assert_eq!(
            error.code().as_str(),
            "migration_typedb_managed_pair_incomplete"
        );
        assert_eq!(deletes.load(Ordering::SeqCst), 0);

        let clean_managed = administration_database(
            "clean",
            authority.clone(),
            Arc::clone(&managed_exists),
            "",
            Arc::clone(&deletes),
        );
        let clean_journal = administration_database(
            derived_journal_database_name("clean"),
            authority,
            Arc::new(AtomicBool::new(false)),
            "",
            Arc::clone(&deletes),
        );
        let clean = ManagedDatabasePairAdministrator::new(
            clean_managed,
            clean_journal,
            ManagedScopeId::new("administration-scope").unwrap(),
        )
        .unwrap();
        let stale = clean.plan_delete().await.unwrap();
        managed_exists.store(false, Ordering::SeqCst);
        assert_eq!(
            stale.execute().await.unwrap_err().code().as_str(),
            "migration_typedb_pair_changed_after_delete_preview"
        );
        assert_eq!(deletes.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn foreign_and_unbound_leases_reject_before_either_pair_performs_io() {
        let calls = Arc::new(AtomicUsize::new(0));
        let scope_id = ManagedScopeId::new("pair-mixing-scope").expect("scope");
        let context = supported_context(scope_id.clone());

        let authority_a = DatabaseConnectionAuthority::isolated();
        let managed_a = no_io_database(
            "managed-a".to_owned(),
            Arc::clone(&calls),
            Some(authority_a.clone()),
        );
        let journal_a = no_io_database(
            derived_journal_database_name("managed-a"),
            Arc::clone(&calls),
            Some(authority_a),
        );
        let binding_a = TypeDbExecutionBinding::new(managed_a, journal_a, context.clone())
            .expect("first exact 3.13.6 pair");

        let authority_b = DatabaseConnectionAuthority::isolated();
        let managed_b = no_io_database(
            "managed-b".to_owned(),
            Arc::clone(&calls),
            Some(authority_b.clone()),
        );
        let journal_b = no_io_database(
            derived_journal_database_name("managed-b"),
            Arc::clone(&calls),
            Some(authority_b),
        );
        let binding_b = TypeDbExecutionBinding::new(managed_b, journal_b, context.clone())
            .expect("second exact 3.13.6 pair");

        let catalog_a =
            VerifiedMigrationCatalog::new(std::iter::empty::<&VerifiedSchemaMigrationManifest>())
                .expect("empty catalog");
        let catalog_b =
            VerifiedMigrationCatalog::new(std::iter::empty::<&VerifiedSchemaMigrationManifest>())
                .expect("empty catalog");
        let store_a = TypeDbMigrationStore::new(&binding_a, catalog_a).expect("first store");
        let store_b = TypeDbMigrationStore::new(&binding_b, catalog_b).expect("second store");
        let provider_a = TypeDbMigrationProvider::new(&binding_a, &[]).expect("first provider");

        let scope = ExecutionScope::new(scope_id);
        let holder = LeaseHolderId::new("same-holder").expect("holder");
        let fence = ExecutionFence::new(1).expect("fence");
        let local = MigrationLease::new_bound(
            scope.clone(),
            holder.clone(),
            fence,
            store_a.execution_binding.clone(),
        );
        let foreign = MigrationLease::new_bound(
            scope.clone(),
            holder.clone(),
            fence,
            store_b.execution_binding.clone(),
        );
        let unbound = MigrationLease::new(scope, holder, fence);
        assert_ne!(local, foreign, "the local binding participates in equality");

        let empty = declared(&[]);
        let state = managed_schema_state(&empty, &context).expect("managed state");
        for lease in [&foreign, &unbound] {
            let provider_error = provider_a
                .observe_managed_state(lease, &state, &state)
                .await
                .expect_err("provider A must require its own bound lease");
            assert_eq!(
                provider_error.code().as_str(),
                "migration_typedb_execution_binding_mismatch"
            );
            let release_error = store_a
                .release(lease)
                .await
                .expect_err("store A must not release a lease it did not issue");
            assert_eq!(
                release_error.code().as_str(),
                "migration_typedb_execution_binding_mismatch"
            );
            let store_error = store_a
                .load_applied(lease)
                .await
                .expect_err("store A must reject every lease it did not issue");
            assert_eq!(
                store_error.code().as_str(),
                "migration_typedb_execution_binding_mismatch"
            );
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn catalog_from_3_12_cannot_be_relabelled_with_a_3_13_execution_context() {
        let calls = Arc::new(AtomicUsize::new(0));
        let authority = DatabaseConnectionAuthority::isolated();
        let managed = no_io_database(
            "managed".to_owned(),
            Arc::clone(&calls),
            Some(authority.clone()),
        );
        let journal = no_io_database(
            derived_journal_database_name("managed"),
            Arc::clone(&calls),
            Some(authority),
        );
        let scope = ManagedScopeId::new("profile-relabel-scope").expect("scope");
        let legacy_context = ManagedDeltaContext::new(
            scope.clone(),
            SemanticProfileId::new("typedb-3.12.1/v1").expect("retired profile"),
            CapabilitySet::new(),
        );
        let manifest = verified_manifest_for_context(&legacy_context);
        let catalog = VerifiedMigrationCatalog::new([&manifest]).expect("verified catalog");
        let supported_context = supported_context(scope);

        let binding = TypeDbExecutionBinding::new(managed, journal, supported_context)
            .expect("the exact supported pair must bind without backend I/O");
        let error = TypeDbMigrationStore::new(&binding, catalog)
            .err()
            .expect("a 3.12 catalog cannot be relabelled as a 3.13 execution catalog");
        assert_eq!(
            error.code().as_str(),
            "migration_typedb_manifest_semantic_profile_mismatch"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    fn profile_context(scope: &ManagedScopeId, profile: MigrationProfile) -> ManagedDeltaContext {
        ManagedDeltaContext::new(
            scope.clone(),
            profile.semantic_profile_id(),
            CapabilitySet::new(),
        )
    }

    fn store_migration_id(name: &str) -> MigrationId {
        MigrationId::from_components(
            MigrationAppLabel::new("store-context").expect("app label"),
            MigrationName::new(name).expect("migration name"),
        )
    }

    fn chained_manifest(
        name: &str,
        parent: Option<&VerifiedSchemaMigrationManifest>,
        target_labels: &[&str],
        context: &ManagedDeltaContext,
    ) -> VerifiedSchemaMigrationManifest {
        let empty = declared(&[]);
        let source = parent.map_or(&empty, |parent| parent.target_schema());
        let target = declared(target_labels);
        let delta = diff_managed(source, &target, context).expect("fixture delta");
        let reverse = inverse_delta(&delta).expect("fixture inverse");
        let step = SchemaDeltaStep::new(
            MigrationStepId::new(format!("step-{name}")).expect("step ID"),
            delta,
            Some(reverse),
        )
        .expect("schema step");
        let parents = parent
            .map(|parent| parent.id().clone())
            .into_iter()
            .collect();
        let draft = SchemaMigrationDraft::new(store_migration_id(name), parents, vec![step])
            .expect("draft");
        build_verified_manifest(draft, (source, context)).expect("verified manifest")
    }

    /// `0001_root` and `0002_more` on 3.12.1, the bridge to 3.13.6, and
    /// `0004_after` on 3.13.6.
    pub(crate) fn bridged_catalog_fixture(
        scope: &ManagedScopeId,
    ) -> [VerifiedSchemaMigrationManifest; 4] {
        let old = profile_context(scope, MigrationProfile::Typedb3_12_1);
        let new = profile_context(scope, MigrationProfile::Typedb3_13_6);
        let root = chained_manifest("0001_root", None, &["person"], &old);
        let more = chained_manifest("0002_more", Some(&root), &["person", "more"], &old);
        let draft = SchemaMigrationDraft::profile_bridge(
            store_migration_id("0003_profile_upgrade"),
            more.id().clone(),
            MigrationProfile::Typedb3_12_1,
        )
        .expect("bridge draft");
        let bridge =
            build_verified_manifest(draft, (more.target_schema(), &new)).expect("bridge manifest");
        let after = chained_manifest(
            "0004_after",
            Some(&bridge),
            &["person", "more", "after"],
            &new,
        );
        [root, more, bridge, after]
    }

    #[test]
    fn catalog_admits_older_profile_manifests_only_as_bridge_ancestors() {
        let scope = ManagedScopeId::new("profile-bridge-scope").expect("scope");
        let new = profile_context(&scope, MigrationProfile::Typedb3_13_6);
        let old = profile_context(&scope, MigrationProfile::Typedb3_12_1);
        let [root, more, bridge, after] = bridged_catalog_fixture(&scope);

        VerifiedMigrationCatalog::new([&root, &more, &bridge, &after])
            .expect("catalog")
            .require_execution_context(&new)
            .expect("a bridged history executes on the newer profile");

        // Without the bridge, older-profile manifests are foreign to the line.
        let error = VerifiedMigrationCatalog::new([&root, &more])
            .expect("catalog")
            .require_execution_context(&new)
            .expect_err("an unbridged older history is refused");
        assert_eq!(
            error.code().as_str(),
            "migration_typedb_manifest_semantic_profile_mismatch"
        );

        // An older-profile manifest outside the bridge's ancestry is refused.
        let stray = chained_manifest("0002_stray", Some(&root), &["person", "stray"], &old);
        let error = VerifiedMigrationCatalog::new([&root, &more, &stray, &bridge])
            .expect("catalog")
            .require_execution_context(&new)
            .expect_err("a stray older manifest is refused");
        assert_eq!(
            error.code().as_str(),
            "migration_typedb_manifest_semantic_profile_mismatch"
        );

        // The bridged catalog never runs back on the older line.
        let error = VerifiedMigrationCatalog::new([&root, &more, &bridge])
            .expect("catalog")
            .require_execution_context(&old)
            .expect_err("the bridge target is foreign to the older line");
        assert_eq!(
            error.code().as_str(),
            "migration_typedb_manifest_semantic_profile_mismatch"
        );
    }

    #[test]
    fn bridge_plan_binds_the_newer_execution_context() {
        let scope = ManagedScopeId::new("profile-bridge-scope").expect("scope");
        let new = profile_context(&scope, MigrationProfile::Typedb3_13_6);
        let [root, more, bridge, _] = bridged_catalog_fixture(&scope);
        let graph = type_bridge_schema_migration::MigrationHistoryGraph::from_verified([
            root.clone(),
            more.clone(),
            bridge.clone(),
        ])
        .expect("bridged graph");
        let lowering = type_bridge_schema_migration::SchemaLoweringBinding::for_semantic_profile(
            new.semantic_profile(),
            CapabilitySet::new(),
        )
        .expect("lowering binding");
        let plan = type_bridge_schema_migration::build_verified_migration_apply_plan(
            &graph,
            &BTreeSet::from([root.id().clone(), more.id().clone()]),
            &type_bridge_schema_migration::MigrationApplyTarget::Explicit(BTreeSet::from([bridge
                .id()
                .clone()])),
            &new,
            &lowering,
            &type_bridge_schema_migration::MigrationSafetyPolicy::default_policy(),
            &[],
        )
        .expect("bridge plan");
        let catalog = VerifiedMigrationCatalog::new([&root, &more, &bridge]).expect("catalog");
        let lineage = catalog.profile_bridge_with_ancestors().expect("one bridge");
        require_apply_plan_execution_context(&plan, &new, lineage.as_ref())
            .expect("the bridge plan executes on the newer profile");
    }

    #[test]
    fn replay_plan_binds_bridge_ancestors_under_their_own_profile() {
        let scope = ManagedScopeId::new("profile-bridge-scope").expect("scope");
        // Lowering needs the runtime transition capabilities.
        let new = ManagedDeltaContext::new(
            scope.clone(),
            MigrationProfile::Typedb3_13_6.semantic_profile_id(),
            type_bridge_schema_migration::migration_runtime_capability_vocabulary()
                .expect("runtime capabilities"),
        );
        let [root, more, bridge, after] = bridged_catalog_fixture(&scope);
        let graph = type_bridge_schema_migration::MigrationHistoryGraph::from_verified([
            root.clone(),
            more.clone(),
            bridge.clone(),
            after.clone(),
        ])
        .expect("bridged graph");
        let lowering = type_bridge_schema_migration::SchemaLoweringBinding::for_semantic_profile(
            new.semantic_profile(),
            new.available_capabilities().clone(),
        )
        .expect("lowering binding");
        let plan = type_bridge_schema_migration::build_verified_migration_apply_plan(
            &graph,
            &BTreeSet::new(),
            &type_bridge_schema_migration::MigrationApplyTarget::DefaultHead,
            &new,
            &lowering,
            &type_bridge_schema_migration::MigrationSafetyPolicy::default_policy(),
            &[],
        )
        .expect("replay plan from empty");
        let catalog =
            VerifiedMigrationCatalog::new([&root, &more, &bridge, &after]).expect("catalog");
        let lineage = catalog.profile_bridge_with_ancestors().expect("one bridge");
        require_apply_plan_execution_context(&plan, &new, lineage.as_ref())
            .expect("the replayed ledger binds on the newer line");

        // Without the catalog's bridge, the older manifests are foreign.
        let error = require_apply_plan_execution_context(&plan, &new, None)
            .expect_err("an unbridged replay is refused");
        assert_eq!(
            error.code().as_str(),
            "migration_typedb_manifest_semantic_profile_mismatch"
        );
    }

    #[test]
    fn journal_schema_contract_accepts_only_empty_or_exact_exclusive_schema() {
        assert_eq!(journal_schema_state("").unwrap(), JournalSchemaState::Empty);
        assert_eq!(
            journal_schema_state(JOURNAL_CONTROL_SCHEMA_TYPEQL).unwrap(),
            JournalSchemaState::Exact
        );

        let foreign = journal_schema_state("define entity customer;")
            .expect_err("a user database must not be claimed as a journal");
        assert_eq!(
            foreign.code().as_str(),
            "migration_typedb_journal_database_not_exclusive"
        );

        let mixed = format!("{JOURNAL_CONTROL_SCHEMA_TYPEQL}\nentity customer;");
        let mixed = journal_schema_state(&mixed)
            .expect_err("exact control schema plus user schema is not an exclusive journal");
        assert_eq!(
            mixed.code().as_str(),
            "migration_typedb_journal_database_not_exclusive"
        );

        let partial = journal_schema_state(
            "define attribute typebridge-internal-control-scope, value string;",
        )
        .expect_err("partial reserved schema must fail closed");
        assert_eq!(
            partial.code().as_str(),
            "migration_typedb_control_schema_mismatch"
        );
    }

    #[test]
    fn journal_schema_contract_rejects_every_lossy_compatibility_construct() {
        let payload_ownership = "owns typebridge-internal-record-payload @card(1..1),";
        for (case, replacement, expected_code) in [
            (
                "ordered distinct ownership",
                "owns typebridge-internal-record-payload[] @card(1..1) @distinct,",
                "migration_typedb_control_schema_mismatch",
            ),
            (
                "cascade ownership",
                "owns typebridge-internal-record-payload @card(1..1) @cascade,",
                "migration_typedb_export_invalid",
            ),
            (
                "subkey ownership",
                "owns typebridge-internal-record-payload @card(1..1) @subkey(journal),",
                "migration_typedb_export_invalid",
            ),
        ] {
            let schema = JOURNAL_CONTROL_SCHEMA_TYPEQL.replacen(payload_ownership, replacement, 1);
            let error = journal_schema_state(&schema).expect_err(case);
            assert_eq!(error.code().as_str(), expected_code, "{case}: {error}");
        }

        for (case, definition) in [
            (
                "opaque function",
                "fun typebridge-hidden() -> integer: return { 1 };",
            ),
            (
                "released struct",
                "struct typebridge-hidden, value payload string;",
            ),
        ] {
            let schema = format!("{JOURNAL_CONTROL_SCHEMA_TYPEQL}\n{definition}\n");
            journal_schema_state(&schema).expect_err(case);
        }
    }

    #[tokio::test]
    async fn journal_owner_insert_is_literal_escaped_and_binds_both_identities() {
        let scope = ManagedScopeId::new("scope\"with-quote").unwrap();
        let plan = insert_journal_owner_query("managed\"database", &scope).unwrap();
        let (query, _) = super::lease_tests::lowered(false, &plan).await;
        assert!(query.contains(JOURNAL_OWNER_SINGLETON_KEY));
        assert!(query.contains("managed\\\"database"));
        assert!(query.contains("scope\\\"with-quote"));
        assert!(query.contains(JOURNAL_OWNER_MANAGED_DATABASE));
        assert!(query.contains(JOURNAL_OWNER_MANAGED_SCOPE));
    }

    #[test]
    fn managed_control_singleton_rejects_foreign_and_multiple_scopes() {
        let expected = ManagedScopeId::new("expected-scope").expect("scope");
        let exact = serde_json::json!({
            "scope": "expected-scope",
            "fence": "7",
            "state": LEASE_FREE,
        });
        let parsed = parse_managed_control_documents(vec![exact.clone()], &expected)
            .expect("exact managed owner")
            .expect("managed row");
        assert_eq!(parsed.fence, 7);
        assert_eq!(parsed.state, LEASE_FREE);

        let foreign = serde_json::json!({
            "scope": "restored-under-another-scope",
            "fence": "7",
            "state": LEASE_FREE,
        });
        assert_eq!(
            parse_managed_control_documents(vec![foreign], &expected)
                .expect_err("one-sided journal replacement cannot rebind the managed database")
                .code()
                .as_str(),
            "migration_typedb_foreign_managed_scope"
        );
        assert_eq!(
            parse_managed_control_documents(vec![exact.clone(), exact], &expected)
                .expect_err("managed control is a global singleton")
                .code()
                .as_str(),
            "migration_typedb_duplicate_managed_fence"
        );
    }

    #[test]
    fn managed_fence_matching_still_ignores_application_schema() {
        let export = format!("{MANAGED_FENCE_SCHEMA_TYPEQL}\nentity customer;");
        assert!(
            control_schema_matches(&export, MANAGED_FENCE_SCHEMA_TYPEQL, "managed-fence").unwrap()
        );
    }

    #[test]
    fn managed_fence_matching_preserves_released_application_extensions() {
        let export = format!(
            "{MANAGED_FENCE_SCHEMA_TYPEQL}\n\
             attribute tag, value string;\n\
             attribute name, value string;\n\
             entity customer, owns tag[] @card(0..5) @distinct, \
             owns name @cascade @subkey(primary);"
        );
        assert!(
            control_schema_matches(&export, MANAGED_FENCE_SCHEMA_TYPEQL, "managed-fence").unwrap()
        );
    }

    #[test]
    fn stored_row_parser_accepts_the_closed_backfill_event_kind() {
        let payload = b"backfill-event";
        let row = serde_json::json!({
            "key": "record-key",
            "kind": BACKFILL_EVENT_RECORD_KIND,
            "payload": String::from_utf8_lossy(payload),
            "digest": payload_digest(payload),
            "sequence": "1",
        });
        let parsed = parse_stored_row(row.clone()).expect("backfill journal row parses");
        assert_eq!(parsed.payload, payload);
        let mut unknown_kind = row;
        unknown_kind["kind"] = serde_json::json!("unknown-record-kind");
        let Err(error) = parse_stored_row(unknown_kind) else {
            panic!("unknown journal kind must be refused")
        };
        assert_eq!(
            error.code().as_str(),
            "migration_typedb_record_kind_unknown"
        );
    }
}

#[cfg(test)]
mod lease_tests {
    use std::sync::Mutex;

    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_core_lib::version::Version;
    use type_bridge_orm::ClassifiedCommitError;
    use type_bridge_orm::session::backend::{
        BoxFuture, DriverBackend, GivenRowsSpec, GivenValue, TransactionOps, TxType,
    };

    use super::*;

    #[derive(Clone, Copy, PartialEq)]
    enum Commit {
        Ok,
        Conflict,
        Unknown,
    }

    /// A provider that records each statement and answers from a script.
    struct Script {
        given: bool,
        matched: usize,
        commit: Commit,
        settled: usize,
        statements: Vec<(String, Option<GivenRowsSpec>)>,
    }

    #[derive(Clone)]
    struct Scripted(Arc<Mutex<Script>>);

    impl Scripted {
        fn new(given: bool, matched: usize, commit: Commit, settled: usize) -> Self {
            Self(Arc::new(Mutex::new(Script {
                given,
                matched,
                commit,
                settled,
                statements: Vec::new(),
            })))
        }

        fn database(&self) -> Database {
            Database::with_backend(Box::new(self.clone()), "lease-journal")
        }

        fn statements(&self) -> Vec<(String, Option<GivenRowsSpec>)> {
            self.0.lock().unwrap().statements.clone()
        }

        fn answer(&self, typeql: &str, rows: Option<GivenRowsSpec>) -> QueryResult {
            let mut script = self.0.lock().unwrap();
            script.statements.push((typeql.to_owned(), rows));
            if typeql.ends_with("select $root0;") {
                QueryResult::Rows(vec![
                    serde_json::json!({"root0":{"kind":"thing", "iid":"0x01", "type_id":{"kind":"entity", "label":CONTROL_ENTITY}}});
                    script.settled
                ])
            } else {
                QueryResult::Rows(vec![serde_json::json!({}); script.matched])
            }
        }
    }

    impl DriverBackend for Scripted {
        fn open_transaction(
            &self,
            _database: &str,
            _tx_type: TxType,
        ) -> BoxFuture<'_, Result<Box<dyn TransactionOps>, OrmError>> {
            let transaction = self.clone();
            Box::pin(async move { Ok(Box::new(transaction) as Box<dyn TransactionOps>) })
        }

        fn is_open(&self) -> bool {
            true
        }

        fn server_version(&self) -> Option<Version> {
            Some(Version::new(3, 13, 6))
        }

        fn supports_given_rows(&self) -> bool {
            self.0.lock().unwrap().given
        }
    }

    impl TransactionOps for Scripted {
        fn supports_given_rows(&self) -> bool {
            self.0.lock().unwrap().given
        }

        fn query(&mut self, typeql: &str) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
            let answer = self.answer(typeql, None);
            Box::pin(async move { Ok(answer) })
        }

        fn query_with_rows(
            &mut self,
            typeql: &str,
            rows: GivenRowsSpec,
        ) -> BoxFuture<'_, Result<QueryResult, OrmError>> {
            let answer = self.answer(typeql, Some(rows));
            Box::pin(async move { Ok(answer) })
        }

        fn commit(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            Box::pin(async { Ok(()) })
        }

        fn commit_classified(&mut self) -> BoxFuture<'_, Result<(), ClassifiedCommitError>> {
            let commit = self.0.lock().unwrap().commit;
            Box::pin(async move {
                match commit {
                    Commit::Ok => Ok(()),
                    Commit::Conflict => Err(ClassifiedCommitError::Driver {
                        certainty: CommitFailureCertainty::DefinitelyAborted,
                        message: "[STC2] isolation conflict".to_owned(),
                    }),
                    Commit::Unknown => Err(ClassifiedCommitError::Driver {
                        certainty: CommitFailureCertainty::Unknown,
                        message: "transport closed".to_owned(),
                    }),
                }
            })
        }

        fn rollback(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            Box::pin(async { Ok(()) })
        }

        fn close(&mut self) -> BoxFuture<'_, Result<(), OrmError>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn profile() -> SemanticProfileId {
        SemanticProfileId::new("typedb-3.13.6/v1").unwrap()
    }

    fn same(actual: &str, expected: &str) {
        assert!(
            tql::equivalent(actual, expected).unwrap(),
            "lowered:\n{actual}\nexpected:\n{expected}"
        );
    }

    /// `$control has <attribute> $<var>; $<var> == <value>;`
    fn condition(attribute: &str, var: &str, value: &str) -> String {
        format!("$control has {attribute} ${var}; ${var} == {value};")
    }

    struct Fixture {
        scope: ExecutionScope,
        holder: LeaseHolderId,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                scope: ExecutionScope::new(ManagedScopeId::new("lease-scope").unwrap()),
                holder: LeaseHolderId::new("holder-a").unwrap(),
            }
        }

        fn row(&self) -> LeaseRow<'_> {
            LeaseRow {
                scope: &self.scope,
                holder: &self.holder,
                fence: ExecutionFence::new(8).unwrap(),
            }
        }
    }

    pub(super) async fn lowered(given: bool, plan: &QueryPlan) -> (String, Option<GivenRowsSpec>) {
        let script = Scripted::new(given, 1, Commit::Ok, 0);
        let settled = data_plan::read(CONTROL_ENTITY, &[], &[]).unwrap();
        commit_lease_plan(&script.database(), plan, &settled)
            .await
            .unwrap();
        let mut statements = script.statements();
        assert_eq!(statements.len(), 1);
        statements.remove(0)
    }

    fn values(rows: Option<GivenRowsSpec>) -> (Vec<String>, Vec<String>) {
        let rows = rows.expect("caller values travel as given rows");
        assert_eq!(rows.rows.len(), 1);
        let row = rows.rows[0]
            .iter()
            .map(|value| match value {
                GivenValue::String(value) => value.clone(),
                other => panic!("lease values are strings, got {other:?}"),
            })
            .collect();
        (rows.variables, row)
    }

    #[tokio::test]
    async fn journal_lease_plans_are_conditional_writes_over_given_values() {
        let fixture = Fixture::new();
        let plans = LeasePlans::journal(&profile()).unwrap();
        let control = format!("$control isa! {CONTROL_ENTITY};");

        let (takeover, rows) = lowered(
            true,
            &plans.take_over(fixture.row(), 7, Some(9), true).unwrap(),
        )
        .await;
        same(
            &takeover,
            &format!(
                "given $expected_scope: string, $expected_fence: string, $expected_sequence: string, $next_fence: string, $holder_id: string; \
                 match {control} {} {} {} \
                 update $control has {LEASE_FENCE} == $next_fence; $control has {LEASE_HOLDER} == $holder_id; $control has {LEASE_STATE} \"held\";",
                condition(CONTROL_SCOPE, "scope", "$expected_scope"),
                condition(LEASE_FENCE, "fence", "$expected_fence"),
                condition(NEXT_SEQUENCE, "sequence", "$expected_sequence"),
            ),
        );
        assert_eq!(
            values(rows),
            (
                [
                    "expected_scope",
                    "expected_fence",
                    "expected_sequence",
                    "next_fence",
                    "holder_id"
                ]
                .map(String::from)
                .to_vec(),
                ["lease-scope", "7", "9", "8", "holder-a"]
                    .map(String::from)
                    .to_vec(),
            )
        );

        let (release, rows) = lowered(true, &plans.release(fixture.row(), true).unwrap()).await;
        same(
            &release,
            &format!(
                "given $expected_scope: string, $expected_holder: string, $expected_fence: string; \
                 match {control} {} {} {} {} \
                 update $control has {LEASE_STATE} \"free\"; \
                 match try {{ $control has {LEASE_HOLDER} $PlanHas2x0; $PlanHas2x0 isa! {LEASE_HOLDER}; }}; \
                 delete try {{ has $PlanHas2x0 of $control; }};",
                condition(CONTROL_SCOPE, "scope", "$expected_scope"),
                condition(LEASE_HOLDER, "holder", "$expected_holder"),
                condition(LEASE_FENCE, "fence", "$expected_fence"),
                condition(LEASE_STATE, "state", "\"held\""),
            ),
        );
        assert_eq!(
            values(rows).1,
            ["lease-scope", "holder-a", "8"].map(String::from)
        );

        let (insert, rows) = lowered(true, &plans.insert_held(fixture.row(), true).unwrap()).await;
        same(
            &insert,
            &format!(
                "given $scope_id: string, $holder_id: string, $fence: string; \
                 insert $control isa {CONTROL_ENTITY}, has {CONTROL_SCOPE} == $scope_id, has {LEASE_HOLDER} == $holder_id, \
                 has {LEASE_FENCE} == $fence, has {LEASE_STATE} \"held\", has {NEXT_SEQUENCE} \"0\";"
            ),
        );
        assert_eq!(
            values(rows).1,
            ["lease-scope", "holder-a", "8"].map(String::from)
        );
        for text in [takeover, release, insert] {
            assert!(
                !text.contains("lease-scope") && !text.contains("holder-a"),
                "{text}"
            );
        }
    }

    #[tokio::test]
    async fn mirror_lease_plans_keep_literals_without_the_given_transport() {
        let fixture = Fixture::new();
        let plans = LeasePlans::managed(&profile()).unwrap();
        let (takeover, rows) = lowered(
            false,
            &plans.take_over(fixture.row(), 7, None, false).unwrap(),
        )
        .await;
        assert!(rows.is_none());
        same(
            &takeover,
            &format!(
                "match $control isa! {CONTROL_ENTITY}; {} {} \
                 update $control has {LEASE_FENCE} \"8\"; $control has {LEASE_HOLDER} \"holder-a\"; $control has {LEASE_STATE} \"held\";",
                condition(CONTROL_SCOPE, "scope", "\"lease-scope\""),
                condition(LEASE_FENCE, "fence", "\"7\""),
            ),
        );
        // The mirror has no journal sequence.
        assert!(plans.insert_held(fixture.row(), false).is_ok());
        assert!(
            !format!("{:?}", plans.insert_held(fixture.row(), false).unwrap())
                .contains(NEXT_SEQUENCE)
        );
    }

    #[tokio::test]
    async fn lease_writes_resolve_matched_conflicts_and_unknown_outcomes() {
        let fixture = Fixture::new();
        let plans = LeasePlans::journal(&profile()).unwrap();
        let plan = plans.take_over(fixture.row(), 7, Some(9), true).unwrap();
        let settled = data_plan::read(CONTROL_ENTITY, &[], &[]).unwrap();

        let lost = Scripted::new(true, 0, Commit::Ok, 0);
        assert!(matches!(
            commit_lease_plan(&lost.database(), &plan, &settled)
                .await
                .unwrap(),
            LeaseWrite::Lost
        ));

        // A rejected commit is definite: no reconciling read.
        let conflict = Scripted::new(true, 1, Commit::Conflict, 1);
        let error = commit_lease_plan(&conflict.database(), &plan, &settled)
            .await
            .err()
            .expect("conflict fails");
        assert_eq!(error.code().as_str(), "migration_typedb_provider_error");
        assert_eq!(conflict.statements().len(), 1);

        // An unknown outcome is applied only when a fresh read proves it.
        let applied = Scripted::new(true, 1, Commit::Unknown, 1);
        assert!(matches!(
            commit_lease_plan(&applied.database(), &plan, &settled)
                .await
                .unwrap(),
            LeaseWrite::Applied
        ));
        assert!(applied.statements()[1].0.contains(CONTROL_ENTITY));
        assert!(applied.statements()[1].0.ends_with("select $root0;"));
        let unknown = Scripted::new(true, 1, Commit::Unknown, 0);
        let error = commit_lease_plan(&unknown.database(), &plan, &settled)
            .await
            .err()
            .expect("unproven outcome stays uncertain");
        assert_eq!(error.code().as_str(), "migration_typedb_provider_error");
        assert_eq!(unknown.statements().len(), 2);
    }
}
