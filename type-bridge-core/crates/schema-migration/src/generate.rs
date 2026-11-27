//! Offline desired-state migration generation.
//!
//! Generation is the authoring half of the migration engine: the committed
//! head's verified target schema is the source, the desired schema compiled
//! from schema sources is the target, and the minimal fact delta between them
//! becomes the next canonical manifest. Everything derives from the inputs —
//! no timestamps, no environment — so a clean checkout regenerates identical
//! bytes.

use crate::function_dependencies::apply_delta;
use crate::function_dependencies::diff_managed;
use std::error::Error;
use std::fmt;
use std::io::{Read as _, Write};
use std::path::PathBuf;

use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticCode};
use type_bridge_contract::limits::StructuralLimits;
use type_bridge_contract::migration::{
    MigrationId, MigrationStep, MigrationStepId, SchemaDeltaStep,
};
use type_bridge_contract::migration_assertion::AssertionExpectation;
use type_bridge_contract::migration_backfill::AttributeBackfillPlan;
use type_bridge_contract::schema::{DeclaredSchema, SchemaDelta};
use type_bridge_query::{MigrationAssertionValidationContext, lower_condition_to_plan};
use type_bridge_schema::{
    ManagedDeltaContext, SafetyClass, SafetyConditionDomainIndex, SafetyDerivationProfile,
    derive_safety_conditions_with_domain_index, inverse_delta, managed_schema_state, resolve,
};

use crate::history::MigrationHistoryGraph;
use crate::lowering::{
    SchemaFactCatalog, SchemaLoweringBinding, SchemaLoweringDiagnostic,
    lower_schema_delta_with_verified_assertions,
};
use crate::manifest::{
    SchemaMigrationDraft, VerifiedSchemaMigrationManifest, build_verified_manifest,
    delta_diagnostic, encode_verified_manifest, verify_assertion_coverage,
};
use crate::profile::lowering_profile_binding;
use crate::{MigrationAuthoringLock, MigrationDirectory};
use type_bridge_contract::managed_scope::SemanticProfileBinding;

/// Manifest build rejections that only indict the claimed reverse program.
///
/// A structural inverse always exists, but it is recorded only when the
/// verifier accepts it as a real semantic rollback; these codes downgrade the
/// draft to an irreversible manifest instead of failing generation.
const REVERSE_REJECTION_CODES: [&str; 4] = [
    "migration_manifest_reverse_unresolved_safety",
    "migration_manifest_reverse_requires_assertions",
    "migration_manifest_inverse_replay_mismatch",
    "migration_manifest_inverse_plan_invalid",
];

/// Inputs authoring the next migration for one application lineage.
#[derive(Clone, Copy, Debug)]
pub struct MigrationGenerationRequest<'a> {
    /// Durable application label binding the migration lineage.
    pub app_label: &'a str,
    /// Author-supplied descriptive name; the ordinal prefix is allocated.
    pub base_name: &'a str,
    /// Exact declared source when history is empty.
    pub genesis_source: &'a DeclaredSchema,
    /// Desired schema compiled from the current schema sources.
    pub desired: &'a DeclaredSchema,
    /// Managed scope, semantic profile, and available capabilities.
    pub context: &'a ManagedDeltaContext,
}

/// Inputs authoring one closed binding-neutral backfill migration.
#[derive(Clone, Copy, Debug)]
pub struct BackfillMigrationGenerationRequest<'a> {
    /// Durable application label binding the migration lineage.
    pub app_label: &'a str,
    /// Author-supplied descriptive name; the ordinal prefix is allocated.
    pub base_name: &'a str,
    /// Exact declared source when history is empty.
    pub genesis_source: &'a DeclaredSchema,
    /// Desired schema compiled from the current schema sources.
    pub desired: &'a DeclaredSchema,
    /// Closed, already structurally validated backfill plan.
    pub plan: &'a AttributeBackfillPlan,
    /// Managed scope, semantic profile, and available capabilities.
    pub context: &'a ManagedDeltaContext,
}

/// Result of one offline generation attempt.
#[derive(Clone, Debug)]
pub enum MigrationGenerationOutcome {
    /// The head target already equals the desired schema.
    UpToDate,
    /// A new verified manifest was authored.
    Generated(Box<GeneratedMigration>),
}

/// A freshly authored manifest with its exact canonical persistence bytes.
#[derive(Clone, Debug)]
pub struct GeneratedMigration {
    manifest: VerifiedSchemaMigrationManifest,
    canonical_bytes: Vec<u8>,
}

impl GeneratedMigration {
    /// Encode a verified manifest for publication, as generation does.
    pub fn new(manifest: VerifiedSchemaMigrationManifest) -> Result<Self, Diagnostic> {
        let canonical_bytes = encode_verified_manifest(&manifest)?;
        Ok(Self {
            manifest,
            canonical_bytes,
        })
    }

    /// Return the verified manifest.
    pub const fn manifest(&self) -> &VerifiedSchemaMigrationManifest {
        &self.manifest
    }

    /// Return the exact canonical manifest bytes to persist.
    pub fn canonical_bytes(&self) -> &[u8] {
        &self.canonical_bytes
    }

    /// Return the stem-bound canonical file name for this manifest.
    pub fn file_name(&self) -> String {
        format!("{}.tbmigration.json", self.manifest.id().name().as_str())
    }

    /// Return the review-only TypeQL preview file name for this manifest.
    pub fn preview_file_name(&self) -> String {
        format!("{}.typeql", self.manifest.id().name().as_str())
    }
}

/// Failure rendering a review-only TypeQL preview for a generated manifest.
#[derive(Clone, Debug)]
pub enum MigrationPreviewError {
    /// Verification or replay of the manifest steps failed.
    Diagnostic(Diagnostic),
    /// Provider lowering rejected a statement unit.
    Lowering(SchemaLoweringDiagnostic),
}

impl fmt::Display for MigrationPreviewError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Diagnostic(diagnostic) => diagnostic.fmt(formatter),
            Self::Lowering(diagnostic) => diagnostic.fmt(formatter),
        }
    }
}

impl Error for MigrationPreviewError {}

impl From<Diagnostic> for MigrationPreviewError {
    fn from(value: Diagnostic) -> Self {
        Self::Diagnostic(value)
    }
}

impl From<SchemaLoweringDiagnostic> for MigrationPreviewError {
    fn from(value: SchemaLoweringDiagnostic) -> Self {
        Self::Lowering(value)
    }
}

/// Author the next verified migration from the discovered history graph.
///
/// The source schema is the sole head's verified target (genesis when the
/// graph is empty); a multi-head history is refused until an explicit merge
/// migration joins it. Conditional operations receive verifier-derived
/// assertion steps; the structural inverse is recorded only when the
/// verifier accepts it as a real rollback program. A context on a retired
/// profile (see [`crate::MigrationProfile::is_retired`]) is accepted for
/// history replay and test construction only; workspaces cannot select one.
pub fn generate_next_migration(
    graph: &MigrationHistoryGraph,
    request: &MigrationGenerationRequest<'_>,
) -> Result<MigrationGenerationOutcome, Diagnostic> {
    require_app_label(graph, request.app_label)?;

    let (source, parents) = match graph.default_head()? {
        None => (request.genesis_source, Vec::new()),
        Some(head) => (
            graph
                .manifest(head)
                .expect("a graph head is always a graph member")
                .target_schema(),
            vec![head.clone()],
        ),
    };

    let source_state = managed_schema_state(source, request.context).map_err(delta_diagnostic)?;
    let desired_state =
        managed_schema_state(request.desired, request.context).map_err(delta_diagnostic)?;
    if source_state == desired_state {
        return Ok(MigrationGenerationOutcome::UpToDate);
    }
    let delta = diff_managed(source, request.desired, request.context).map_err(delta_diagnostic)?;

    let id = MigrationId::new(
        request.app_label,
        allocate_migration_name(graph, request.base_name),
    )?;
    if graph.manifest(&id).is_some() {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            "migration_generation_duplicate_name",
            "allocated migration identity already exists in verified history",
        ));
    }

    let ids = ("schema-delta", "");
    let steps = author_steps(&delta, source, request.desired, request.context, true, ids)?;
    let draft = SchemaMigrationDraft::new(id.clone(), parents.clone(), steps)?;
    let manifest = match build_verified_manifest(draft, (source, request.context)) {
        Ok(manifest) => manifest,
        Err(diagnostic) if REVERSE_REJECTION_CODES.contains(&diagnostic.code().as_str()) => {
            let steps = author_steps(&delta, source, request.desired, request.context, false, ids)?;
            let draft = SchemaMigrationDraft::new(id, parents, steps)?;
            build_verified_manifest(draft, (source, request.context))?
        }
        Err(diagnostic) => return Err(diagnostic),
    };
    let canonical_bytes = encode_verified_manifest(&manifest)?;
    Ok(MigrationGenerationOutcome::Generated(Box::new(
        GeneratedMigration {
            manifest,
            canonical_bytes,
        },
    )))
}

/// Author one closed backfill against the exact committed history head.
///
/// Backfill authoring is deliberately separate from schema-delta generation:
/// current Split-YAML must already equal the committed head so expand,
/// backfill, and contract remain independently reviewable migrations.
pub fn generate_backfill_migration(
    graph: &MigrationHistoryGraph,
    request: &BackfillMigrationGenerationRequest<'_>,
) -> Result<GeneratedMigration, Diagnostic> {
    request.plan.require_new_authoring()?;
    let generic = MigrationGenerationRequest {
        app_label: request.app_label,
        base_name: request.base_name,
        genesis_source: request.genesis_source,
        desired: request.desired,
        context: request.context,
    };
    generate_data_steps(
        graph,
        &generic,
        vec![MigrationStep::backfill(
            MigrationStepId::new("backfill")?,
            request.plan.clone(),
        )?],
        "migration_backfill_generation_schema_drift",
    )
}

/// Author ordered atomic data steps against the exact committed schema head.
pub fn generate_data_migration(
    graph: &MigrationHistoryGraph,
    request: &MigrationGenerationRequest<'_>,
    steps: &[type_bridge_contract::migration_data::DataStep],
) -> Result<GeneratedMigration, Diagnostic> {
    if steps.is_empty() {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            "migration_data_steps_empty",
            "data migration requires at least one step",
        ));
    }
    generate_data_steps(
        graph,
        request,
        steps.iter().cloned().map(MigrationStep::Data).collect(),
        "migration_data_generation_schema_drift",
    )
}
fn generate_data_steps(
    graph: &MigrationHistoryGraph,
    request: &MigrationGenerationRequest<'_>,
    steps: Vec<MigrationStep>,
    drift_code: &'static str,
) -> Result<GeneratedMigration, Diagnostic> {
    require_app_label(graph, request.app_label)?;
    let (source, parents) = match graph.default_head()? {
        None => (request.genesis_source, Vec::new()),
        Some(head) => (
            graph
                .manifest(head)
                .expect("a graph head is always a graph member")
                .target_schema(),
            vec![head.clone()],
        ),
    };
    let source_state = managed_schema_state(source, request.context).map_err(delta_diagnostic)?;
    let desired_state =
        managed_schema_state(request.desired, request.context).map_err(delta_diagnostic)?;
    if source_state != desired_state {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            drift_code,
            "data authoring requires current Split-YAML to equal the committed head",
        ));
    }

    let id = MigrationId::new(
        request.app_label,
        allocate_migration_name(graph, request.base_name),
    )?;
    if graph.manifest(&id).is_some() {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            "migration_generation_duplicate_name",
            "allocated migration identity already exists in verified history",
        ));
    }
    let draft = SchemaMigrationDraft::new(id, parents, steps)?;
    let manifest = build_verified_manifest(draft, (source, request.context))?;
    let canonical_bytes = encode_verified_manifest(&manifest)?;
    Ok(GeneratedMigration {
        manifest,
        canonical_bytes,
    })
}

/// Refuse a history holding a migration of another application lineage
/// (`migration_generation_foreign_app_label`).
pub fn require_app_label(graph: &MigrationHistoryGraph, app_label: &str) -> Result<(), Diagnostic> {
    if graph
        .manifests()
        .any(|(id, _)| id.app_label().as_str() != app_label)
    {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            "migration_generation_foreign_app_label",
            "history contains a migration from a different application lineage",
        ));
    }
    Ok(())
}

/// Render the review-only TypeQL preview of a verified manifest.
///
/// The preview replays the manifest steps and lowers every schema delta under
/// the context's capabilities. Destructive units render without an approval —
/// the preview is exactly what an operator inspects before granting one —
/// while classes no approval can execute (backfill, opaque) surface their
/// gate diagnostic instead of producing a misleading partial preview.
pub fn render_migration_preview(
    manifest: &VerifiedSchemaMigrationManifest,
    context: &ManagedDeltaContext,
) -> Result<String, MigrationPreviewError> {
    let binding = SchemaLoweringBinding::for_context(context)?;
    let safety_profile = SafetyDerivationProfile::new(
        manifest.semantic_profile().clone(),
        manifest.lowering_profile().clone(),
    )?;
    let mut current = manifest.source_schema().clone();
    let mut pending = Vec::new();
    let mut queries = Vec::new();
    for step in manifest.steps() {
        if let Some((_, plan)) = step.as_backfill() {
            // The review artifact binds the complete plan, not a mutable source
            // intent filename which is absent from canonical history.
            let bytes = type_bridge_contract::codec::to_canonical_json(plan)?;
            queries.push(format!(
                "-- binding-neutral backfill migration: {}/{}\n-- canonical backfill plan: {}",
                manifest.id().app_label().as_str(),
                manifest.id().name().as_str(),
                String::from_utf8_lossy(&bytes)
            ));
            continue;
        }
        if let Some(data) = step.as_data() {
            let reverse = if data.reverse().is_some() {
                "reverse declared"
            } else {
                "IRREVERSIBLE: no reverse declared"
            };
            queries.push(format!(
                "-- atomic data step {} ({reverse})",
                data.id().as_str()
            ));
            match data.forward() {
                type_bridge_contract::migration_data::DataProgram::Typeql { text } => {
                    queries.push(text.clone())
                }
                type_bridge_contract::migration_data::DataProgram::User { step_id } => queries
                    .push(format!(
                        "-- registered SDK callback: {} (code is not in the manifest)",
                        step_id.as_str()
                    )),
                type_bridge_contract::migration_data::DataProgram::Plan { .. } => queries
                    .push("-- canonical query-plan v3 bytes are embedded in the manifest".into()),
            }
            continue;
        }
        let Some(schema_step) = step.as_schema_delta() else {
            pending.push(step);
            continue;
        };
        let target =
            apply_delta(&current, schema_step.delta(), context).map_err(delta_diagnostic)?;
        let coverage = verify_assertion_coverage(
            &pending,
            schema_step.delta(),
            &current,
            &target,
            &safety_profile,
        )?;
        pending.clear();
        let source_catalog = SchemaFactCatalog::new(current.facts().cloned())?;
        let target_catalog = SchemaFactCatalog::new(target.facts().cloned())?;
        let lowering = lower_schema_delta_with_verified_assertions(
            schema_step.delta(),
            &source_catalog,
            &target_catalog,
            &binding,
            coverage.discharged_operation_indices(),
            true,
        )?;
        for unit in lowering.units() {
            for statement in unit.statements() {
                queries.push(statement.query().to_owned());
            }
        }
        current = target;
    }
    Ok(format!("{}\n", queries.join("\n\n")))
}

/// Acquire the shared canonical-history authoring lock without waiting.
///
/// Callers that derive a candidate from the directory must acquire this lock
/// before re-discovery and retain it through
/// [`write_generated_migration_under_lock`]. This prevents two different
/// candidates derived from one stale head from becoming sibling authorities.
pub fn try_acquire_migration_authoring_lock(
    directory: &MigrationDirectory,
) -> Result<MigrationAuthoringLock<'_>, Diagnostic> {
    directory.try_acquire_authoring_lock().map_err(|error| {
        if error.kind() == std::io::ErrorKind::WouldBlock {
            write_conflict()
        } else {
            write_failed("authoring lock acquisition", &error)
        }
    })
}

/// Publish a generated manifest while its directory's authoring lock is held.
///
/// The lock carries the exact retained directory capability, so a caller
/// cannot accidentally validate one history and publish into another. An
/// existing manifest is a conflict, never an overwrite. Both files are
/// written completely to confined, flushed temporaries and published with
/// no-replace links, preview first and authority manifest last. When a
/// directory sync after the links fails, both published files are withdrawn;
/// one that cannot be removed is named in the error's `leftover` detail.
pub fn write_generated_migration_under_lock(
    lock: &MigrationAuthoringLock<'_>,
    generated: &GeneratedMigration,
    preview: &str,
) -> Result<PathBuf, Diagnostic> {
    let directory = lock.directory;
    let manifest_name = generated.file_name();
    let preview_name = generated.preview_file_name();
    if directory
        .entry_exists(manifest_name.as_ref())
        .map_err(|error| write_failed("manifest presence probe", &error))?
    {
        return Err(write_conflict());
    }
    // The advisory directory lock proves no live writer owns this preview;
    // without a final manifest it is an interrupted, non-authoritative
    // publication and can be recovered safely.
    if directory
        .entry_exists(preview_name.as_ref())
        .map_err(|error| write_failed("preview presence probe", &error))?
    {
        directory
            .remove_file(preview_name.as_ref())
            .map_err(|error| write_failed("interrupted preview recovery", &error))?;
    }
    let manifest_temp = write_unique_temporary(
        directory,
        &generated.file_name(),
        generated.canonical_bytes(),
    )?;
    let preview_temp = match write_unique_temporary(
        directory,
        &generated.preview_file_name(),
        preview.as_bytes(),
    ) {
        Ok(path) => path,
        Err(error) => {
            let _ = directory.remove_file(manifest_temp.as_ref());
            return Err(error);
        }
    };
    let cleanup = |published_preview: bool| {
        let _ = directory.remove_file(manifest_temp.as_ref());
        let _ = directory.remove_file(preview_temp.as_ref());
        if published_preview {
            let _ = directory.remove_file(preview_name.as_ref());
        }
    };

    let published_preview = match publish_no_replace(directory, &preview_temp, &preview_name) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            // A prior interrupted writer or concurrent identical writer may
            // already have published the non-authoritative preview. Reuse it
            // only when its bounded bytes are exact; never unlink another
            // writer's candidate.
            match read_existing_preview(directory, &preview_name) {
                Ok(existing) if existing == preview.as_bytes() => false,
                _ => {
                    cleanup(false);
                    return Err(write_conflict());
                }
            }
        }
        Err(error) => {
            cleanup(false);
            return Err(write_failed("preview publication link", &error));
        }
    };
    if let Err(error) = publish_no_replace(directory, &manifest_temp, &manifest_name) {
        cleanup(published_preview);
        return Err(if error.kind() == std::io::ErrorKind::AlreadyExists {
            write_conflict()
        } else {
            write_failed("manifest publication link", &error)
        });
    }
    // A failed sync after the links withdraws what this call published, so
    // an error never leaves a manifest behind unnamed.
    let withdraw = |error: Diagnostic| {
        let leftover = std::iter::once(&manifest_name)
            .chain(published_preview.then_some(&preview_name))
            .filter(|name| {
                directory
                    .remove_file(name.as_ref())
                    .is_err_and(|removal| removal.kind() != std::io::ErrorKind::NotFound)
            })
            .cloned()
            .collect::<Vec<_>>();
        // Best effort: the error already reports the failed sync.
        let _ = sync_authoring_directory(directory);
        if leftover.is_empty() {
            error
        } else {
            error.with_detail("leftover", leftover)
        }
    };
    let synced = sync_authoring_directory(directory);
    let _ = directory.remove_file(manifest_temp.as_ref());
    let _ = directory.remove_file(preview_temp.as_ref());
    synced
        .and_then(|()| sync_authoring_directory(directory))
        .map_err(withdraw)?;
    Ok(PathBuf::from(manifest_name))
}

fn read_existing_preview(directory: &MigrationDirectory, name: &str) -> std::io::Result<Vec<u8>> {
    let limit = type_bridge_contract::limits::MAX_CANONICAL_BYTES;
    let file = directory.open_regular_readonly(name.as_ref())?;
    let mut bytes = Vec::new();
    file.take(u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(std::io::Error::other(
            "migration preview exceeds byte ceiling",
        ));
    }
    Ok(bytes)
}

fn write_unique_temporary(
    directory: &MigrationDirectory,
    final_name: &str,
    bytes: &[u8],
) -> Result<String, Diagnostic> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_TEMPORARY: AtomicU64 = AtomicU64::new(1);

    for attempt in 0..128_u64 {
        let nonce = NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed);
        let name = format!(
            ".{final_name}.{}.{}.{}.tmp",
            std::process::id(),
            nonce,
            attempt
        );
        match directory.create_new(name.as_ref()) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                    let _ = directory.remove_file(name.as_ref());
                    return Err(write_failed("temporary write", &error));
                }
                return Ok(name);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(write_failed("temporary creation", &error)),
        }
    }
    Err(write_failed(
        "temporary name allocation",
        &std::io::Error::other("temporary name allocation exhausted"),
    ))
}

/// Publish a completed temporary under its final name without replacing.
///
/// A hard link fails when the destination exists, which keeps publication
/// atomic and conflict-detecting at once; the temporary is removed by the
/// caller after both publications succeed.
fn publish_no_replace(
    directory: &MigrationDirectory,
    temporary: &str,
    target: &str,
) -> std::io::Result<()> {
    directory.hard_link(temporary.as_ref(), target.as_ref())
}

fn sync_authoring_directory(directory: &MigrationDirectory) -> Result<(), Diagnostic> {
    #[cfg(test)]
    if tests::FAILING_SYNC.with(|countdown| {
        let left = countdown.get();
        countdown.set(left.saturating_sub(1));
        left == 1
    }) {
        return Err(write_failed(
            "directory sync",
            &std::io::Error::other("injected"),
        ));
    }
    directory
        .sync_all()
        .map_err(|error| write_failed("directory sync", &error))
}

fn write_conflict() -> Diagnostic {
    failure(
        DiagnosticCategory::InvalidContract,
        "migration_generation_write_conflict",
        "generated migration file already exists in the target directory",
    )
}

/// The integrity diagnostic names the failing operation and its
/// underlying I/O failure so a production operator can distinguish
/// permissions, exhaustion, and platform quirks without tracing the
/// filesystem calls.
fn write_failed(operation: &'static str, error: &std::io::Error) -> Diagnostic {
    failure(
        DiagnosticCategory::Integrity,
        "migration_generation_write_failed",
        format!("generated migration file could not be created: {operation}: {error}"),
    )
}

/// Allocate the next ordinal-prefixed name in the lineage's local convention.
///
/// Ordinal prefixes are display/allocation conventions, never execution
/// order; names without a numeric prefix simply do not participate.
#[must_use]
pub fn allocate_migration_name(graph: &MigrationHistoryGraph, base_name: &str) -> String {
    format!("{:04}_{base_name}", next_ordinal(graph))
}

/// Return one more than the largest leading ordinal in the history.
pub(crate) fn next_ordinal(graph: &MigrationHistoryGraph) -> u64 {
    graph
        .manifests()
        .filter_map(|(id, _)| leading_ordinal(id.name().as_str()))
        .max()
        .unwrap_or(0)
        .saturating_add(1)
}

/// Return a migration name without its `digits_` ordinal prefix.
pub(crate) fn unnumbered_name(name: &str) -> &str {
    match name.split_once('_') {
        Some((_, rest)) if leading_ordinal(name).is_some() && !rest.is_empty() => rest,
        _ => name,
    }
}

fn leading_ordinal(name: &str) -> Option<u64> {
    let (digits, _) = name.split_once('_')?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Author `source` -> `target` as the steps `make` would: verifier-derived
/// assertions, then one delta with its reverse when the verifier accepts it as
/// a rollback. `None` when both reach one managed state. The delta is named
/// `delta_id` and its assertions `<delta_id>-assert-<operation>-<n>`. Returns
/// the steps with the schema they reach.
pub(crate) fn author_delta_segment(
    source: &DeclaredSchema,
    target: &DeclaredSchema,
    context: &ManagedDeltaContext,
    delta_id: &str,
) -> Result<Option<(Vec<MigrationStep>, DeclaredSchema)>, Diagnostic> {
    if managed_schema_state(source, context).map_err(delta_diagnostic)?
        == managed_schema_state(target, context).map_err(delta_diagnostic)?
    {
        return Ok(None);
    }
    let delta = diff_managed(source, target, context).map_err(delta_diagnostic)?;
    let prefix = format!("{delta_id}-");
    let ids = (delta_id, prefix.as_str());
    let steps = author_steps(&delta, source, target, context, true, ids)?;
    let (steps, verified) = match verify_steps(steps.clone(), source, context) {
        Ok(verified) => (steps, verified),
        Err(diagnostic) if REVERSE_REJECTION_CODES.contains(&diagnostic.code().as_str()) => {
            let steps = author_steps(&delta, source, target, context, false, ids)?;
            let verified = verify_steps(steps.clone(), source, context)?;
            (steps, verified)
        }
        Err(diagnostic) => return Err(diagnostic),
    };
    Ok(Some((steps, verified.target_schema().clone())))
}

/// Replay `steps` from `source` as one parentless manifest would.
pub(crate) fn verify_steps(
    steps: Vec<MigrationStep>,
    source: &DeclaredSchema,
    context: &ManagedDeltaContext,
) -> Result<VerifiedSchemaMigrationManifest, Diagnostic> {
    let probe = MigrationId::new("probe", "probe")?;
    build_verified_manifest(
        SchemaMigrationDraft::new(probe, Vec::new(), steps)?,
        (source, context),
    )
}

/// Author verifier-derived assertion steps followed by the single delta step,
/// named by `(delta id, assertion id prefix)`.
fn author_steps(
    delta: &SchemaDelta,
    source: &DeclaredSchema,
    target: &DeclaredSchema,
    context: &ManagedDeltaContext,
    with_reverse: bool,
    (delta_id, assertion_prefix): (&str, &str),
) -> Result<Vec<MigrationStep>, Diagnostic> {
    let safety_profile = SafetyDerivationProfile::new(
        SemanticProfileBinding::resolve(context.semantic_profile().clone())?,
        lowering_profile_binding(context.semantic_profile())?,
    )?;
    let resolved = resolve(source, context.semantic_profile()).map_err(|diagnostics| {
        diagnostics
            .iter()
            .next()
            .map(|diagnostic| diagnostic.diagnostic().clone())
            .unwrap_or_else(|| {
                failure(
                    DiagnosticCategory::Integrity,
                    "migration_generation_resolution_failed",
                    "assertion source resolution failed without a diagnostic",
                )
            })
    })?;
    let source_state = managed_schema_state(source, context).map_err(delta_diagnostic)?;
    let validation_context = MigrationAssertionValidationContext::new(&resolved, &source_state);

    let mut steps = Vec::new();
    let domain = SafetyConditionDomainIndex::new(source, target);
    for (ordinal, operation) in delta.operations().iter().enumerate() {
        let derived = derive_safety_conditions_with_domain_index(
            ordinal,
            operation,
            source,
            target,
            &safety_profile,
            &domain,
        )?;
        // Only conditional requirements become assertions. Destructive guard
        // conditions are deliberately omitted: an approved destructive
        // migration means the data loss is intended, and a NoRows guard would
        // convert it into refuse-if-populated.
        let required = derived
            .conditions()
            .iter()
            .filter(|condition| condition.policy() == SafetyClass::Conditional);
        for (index, condition) in required.enumerate() {
            let validated = lower_condition_to_plan(
                condition,
                &validation_context,
                StructuralLimits::CANONICAL,
            )?;
            steps.push(MigrationStep::assertion(
                MigrationStepId::new(format!("{assertion_prefix}assert-{ordinal}-{index}"))?,
                validated.plan().clone(),
                AssertionExpectation::NoRows,
            )?);
        }
    }
    let reverse = if with_reverse {
        Some(inverse_delta(delta).map_err(delta_diagnostic)?)
    } else {
        None
    };
    steps.push(MigrationStep::from(SchemaDeltaStep::new(
        MigrationStepId::new(delta_id)?,
        delta.clone(),
        reverse,
    )?));
    Ok(steps)
}

pub(crate) fn failure(
    category: DiagnosticCategory,
    code: &'static str,
    message: impl Into<String>,
) -> Diagnostic {
    Diagnostic::new(
        category,
        DiagnosticCode::new(code).expect("static generation diagnostic code is canonical"),
        message,
    )
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use type_bridge_contract::capability::CapabilitySet;
    use type_bridge_contract::codec::FormatVersion;
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::managed_scope::ManagedScopeId;
    use type_bridge_contract::schema::{DocumentId, SourcedSchemaFact};

    use super::*;

    thread_local! {
        /// Fail the n-th directory sync of this thread (1-based); 0 never.
        pub(super) static FAILING_SYNC: Cell<usize> = const { Cell::new(0) };
    }

    #[test]
    fn a_failed_sync_after_the_links_withdraws_both_files() {
        let context = ManagedDeltaContext::new(
            ManagedScopeId::new("example").unwrap(),
            SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
            crate::migration_runtime_capability_vocabulary().unwrap(),
        );
        let genesis = DeclaredSchema::from_facts(
            FormatVersion::V1,
            CapabilitySet::new(),
            Vec::<SourcedSchemaFact>::new(),
        )
        .unwrap();
        let desired = type_bridge_schema_compat::typeql_to_declared(
            DocumentId::new("sync.tql").unwrap(),
            "define entity person;",
        )
        .unwrap();
        let graph = MigrationHistoryGraph::from_verified(Vec::new()).unwrap();
        let MigrationGenerationOutcome::Generated(generated) = generate_next_migration(
            &graph,
            &MigrationGenerationRequest {
                app_label: "example",
                base_name: "person",
                genesis_source: &genesis,
                desired: &desired,
                context: &context,
            },
        )
        .unwrap() else {
            panic!("the schema changes");
        };
        // The first sync follows the links; the second, the temporaries' removal.
        for failing in [1, 2] {
            let root = tempfile::tempdir().unwrap();
            let directory = MigrationDirectory::open_ambient(root.path()).unwrap();
            let lock = try_acquire_migration_authoring_lock(&directory).unwrap();
            FAILING_SYNC.with(|countdown| countdown.set(failing));
            let error = write_generated_migration_under_lock(&lock, &generated, "-- preview\n")
                .expect_err("the injected sync fails");
            assert_eq!(error.code().as_str(), "migration_generation_write_failed");
            assert!(!error.details().contains_key("leftover"), "{error}");
            for name in [generated.file_name(), generated.preview_file_name()] {
                assert!(!root.path().join(&name).exists(), "{failing}: {name}");
            }
            let temporaries = std::fs::read_dir(root.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| name.ends_with(".tmp"))
                .collect::<Vec<_>>();
            assert!(temporaries.is_empty(), "{temporaries:?}");
        }
    }
}
