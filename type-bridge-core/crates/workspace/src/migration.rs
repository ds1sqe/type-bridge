//! Offline migration authoring and planning over the source workspace.
//!
//! These are the library equivalents of `type-bridge migration make` and
//! `type-bridge migration plan`: both run without any provider connection.
//! The desired schema is always the workspace's compiled schema sources, the
//! source is the committed migration head, and workspace policy is carried by
//! the validated config — never inferred.

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use type_bridge_contract::capability::CapabilitySet;
use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticDetailValue};
use type_bridge_contract::migration::MigrationId;
use type_bridge_contract::schema::{DeclaredSchema, DocumentId};
use type_bridge_schema::SafetyClass;
use type_bridge_schema_compat::{ADOPTED_GENESIS_FILE_NAME, parse_adopted_genesis};
use type_bridge_schema_migration::{
    BackfillMigrationGenerationRequest, GeneratedMerge, GeneratedMigration, GeneratedRebase,
    MigrationAuthoringLock, MigrationDirectory, MigrationGenerationOutcome,
    MigrationGenerationRequest, MigrationHistoryGraph, MigrationMergeBase, MigrationMergeError,
    MigrationMergeRequest, MigrationPreviewError, MigrationRebaseRequest, SchemaMergeReport,
    VerifiedMigrationHistoryBundle, VerifiedSchemaMigrationManifest,
    canonical_history_declared_legacy_bridge_count_in, decode_verified_migration_history_bundle,
    discover_verified_migration_chain_in, encode_verified_migration_history_bundle,
    generate_backfill_migration, generate_merge_migration, generate_next_migration,
    generate_rebase, render_join_preview, render_migration_preview,
    require_adoption_authority_pair, require_adoption_authority_pair_state, require_app_label,
    select_merge_heads, select_rebase_branch, try_acquire_migration_authoring_lock,
    validate_portable_direct_child, write_generated_migration_under_lock,
};

use crate::{
    MAX_BACKFILL_INTENT_BYTES, TypeBridgeWorkspace, TypeBridgeWorkspaceError, WorkspaceConfigError,
    WorkspaceConfigErrorCode, WorkspaceOutputDirectory, parse_backfill_intent,
};

fn migration_directory_escape() -> TypeBridgeWorkspaceError {
    TypeBridgeWorkspaceError::Config(
        WorkspaceConfigError::new(
            WorkspaceConfigErrorCode::PathNotConfined,
            "the migration directory must remain beneath the workspace without symbolic links",
        )
        .with_detail("migration_directory"),
    )
}

/// An open, workspace-bound migration-directory authority.
///
/// The directory descriptor remains live for the authority's lifetime. Its
/// operational path resolves through that descriptor rather than through the
/// mutable workspace pathname, so replacing a checked component cannot
/// redirect discovery or publication.
///
#[derive(Debug)]
pub struct MigrationDirectoryAuthority {
    directory: MigrationDirectory,
    configured_path: PathBuf,
    owner: Arc<()>,
}

impl MigrationDirectoryAuthority {
    /// Return the retained capability used for filesystem operations.
    #[must_use]
    pub const fn directory(&self) -> &MigrationDirectory {
        &self.directory
    }

    /// Return the configured path for diagnostics and operator output only.
    #[must_use]
    pub fn display_path(&self) -> &Path {
        &self.configured_path
    }

    /// Build the existing output writer from this exact retained capability.
    #[doc(hidden)]
    pub fn __internal_output_directory(&self) -> Result<WorkspaceOutputDirectory, String> {
        WorkspaceOutputDirectory::from_root(
            self.directory.__internal_retained_directory(),
            &self.configured_path,
        )
    }
}

/// One dependency-ordered entry of an offline apply plan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigrationPlanEntry {
    id: MigrationId,
    safety: SafetyClass,
    reversible: bool,
    join_parents: Vec<MigrationPlanEntry>,
}

impl MigrationPlanEntry {
    /// Return the compound migration identity.
    pub const fn id(&self) -> &MigrationId {
        &self.id
    }

    /// Return the verified safety classification the policy will meet.
    pub const fn safety(&self) -> SafetyClass {
        self.safety
    }

    /// Return whether the manifest carries a verified reverse program.
    pub const fn reversible(&self) -> bool {
        self.reversible
    }

    /// Return every parent of a join, in identity order, whether or not the
    /// plan's path runs through it: a database applies one of them, then the
    /// join. Empty for any other migration.
    pub fn join_parents(&self) -> &[MigrationPlanEntry] {
        &self.join_parents
    }
}

/// Result of [`TypeBridgeWorkspace::migration_rebase_in`].
#[derive(Clone, Debug)]
pub enum MigrationRebaseOutcome {
    /// The rebased migrations were published and the branch removed.
    Rebased(Box<GeneratedRebase>),
    /// `migration_merge_dropped_change`: the workspace schema drops a
    /// non-conflicting change; nothing was written or removed.
    Refused {
        /// The head the branch was to move onto, then the branch head.
        heads: [MigrationId; 2],
        /// The fork point.
        base: MigrationMergeBase,
        /// Every classified key, the dropped ones among them.
        report: Box<SchemaMergeReport>,
    },
}

/// Result of [`TypeBridgeWorkspace::migration_merge_in`].
#[derive(Clone, Debug)]
pub enum MigrationMergeOutcome {
    /// The arms and the join were published.
    Merged(Box<GeneratedMerge>),
    /// `migration_merge_dropped_change`: the workspace schema drops a
    /// non-conflicting change; nothing was written.
    Refused {
        /// The heads, "ours" then "theirs".
        heads: [MigrationId; 2],
        /// The three-way merge base.
        base: MigrationMergeBase,
        /// Every classified key, the dropped ones among them.
        report: Box<SchemaMergeReport>,
    },
}

impl TypeBridgeWorkspace {
    /// Open the existing migration directory as retained authority.
    pub fn open_migration_directory(
        &self,
    ) -> Result<MigrationDirectoryAuthority, TypeBridgeWorkspaceError> {
        self.open_migration_directory_impl(false)
    }

    /// Create missing real directory components and retain the result as authority.
    ///
    /// Creation is component-relative to already opened parent descriptors;
    /// symbolic links and non-directories are rejected at every step.
    pub fn ensure_migration_directory(
        &self,
    ) -> Result<MigrationDirectoryAuthority, TypeBridgeWorkspaceError> {
        self.open_migration_directory_impl(true)
    }

    fn open_migration_directory_impl(
        &self,
        create: bool,
    ) -> Result<MigrationDirectoryAuthority, TypeBridgeWorkspaceError> {
        let root = self.config().workspace_root().as_path();
        let configured = self.config().migration_directory();
        if !configured.configured {
            match self.root_directory().symlink_metadata(configured.as_path().join("v2")) {
                Ok(_) => return Err(TypeBridgeWorkspaceError::Config(WorkspaceConfigError::new(
                    WorkspaceConfigErrorCode::LegacyMigrationDirectory,
                    "migration_directory_move_required: from the manifest directory run `find migrations/v2 -mindepth 1 -maxdepth 1 -exec mv -n -t migrations/ -- {} + && rmdir migrations/v2`, then regenerate the workspace lock",
                ).with_detail(configured.as_path().display().to_string()))),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
                Err(_) => return Err(migration_directory_escape()),
            }
        }
        let directory = MigrationDirectory::open_beneath_directory(
            self.root_directory(),
            self.config().migration_directory().as_path(),
            create,
        )
        .map_err(|_| migration_directory_escape())?;
        Ok(MigrationDirectoryAuthority {
            directory,
            configured_path: root.join(self.config().migration_directory().as_path()),
            owner: Arc::clone(self.authority_owner()),
        })
    }

    fn require_migration_directory(
        &self,
        directory: &MigrationDirectoryAuthority,
    ) -> Result<(), TypeBridgeWorkspaceError> {
        let expected = self
            .config()
            .workspace_root()
            .as_path()
            .join(self.config().migration_directory().as_path());
        if !Arc::ptr_eq(&directory.owner, self.authority_owner())
            || directory.configured_path != expected
        {
            return Err(migration_directory_escape());
        }
        Ok(())
    }

    /// Discover and replay-verify the workspace's canonical migration chain.
    pub fn discover_migrations(&self) -> Result<MigrationHistoryGraph, TypeBridgeWorkspaceError> {
        let directory = self.open_migration_directory()?;
        self.discover_migrations_in(&directory)
    }

    /// Discover from one retained directory authority.
    pub fn discover_migrations_in(
        &self,
        directory: &MigrationDirectoryAuthority,
    ) -> Result<MigrationHistoryGraph, TypeBridgeWorkspaceError> {
        self.discover_migrations_with_genesis_in(directory)
            .map(|(graph, _)| graph)
    }

    /// Capture one deterministic, source-free bundle of the committed history.
    pub fn migration_history_bundle(
        &self,
    ) -> Result<VerifiedMigrationHistoryBundle, TypeBridgeWorkspaceError> {
        let directory = self.open_migration_directory()?;
        self.migration_history_bundle_in(&directory)
    }

    /// Capture a history bundle through one retained confined directory authority.
    pub fn migration_history_bundle_in(
        &self,
        directory: &MigrationDirectoryAuthority,
    ) -> Result<VerifiedMigrationHistoryBundle, TypeBridgeWorkspaceError> {
        let graph = self.discover_migrations_in(directory)?;
        Ok(VerifiedMigrationHistoryBundle::from_graph(&graph)?)
    }

    /// Capture the exact canonical history-bundle bytes used by generated packages.
    pub fn migration_history_bundle_bytes(&self) -> Result<Vec<u8>, TypeBridgeWorkspaceError> {
        let bundle = self.migration_history_bundle()?;
        Ok(encode_verified_migration_history_bundle(&bundle)?)
    }

    fn discover_migrations_with_genesis_in(
        &self,
        directory: &MigrationDirectoryAuthority,
    ) -> Result<(MigrationHistoryGraph, DeclaredSchema), TypeBridgeWorkspaceError> {
        self.require_migration_directory(directory)?;
        let adopted_source = read_adopted_genesis_bounded(directory.directory())?;
        let adopted_genesis_present = adopted_source.is_some();
        let declared_bridge_count =
            canonical_history_declared_legacy_bridge_count_in(directory.directory())?;
        require_adoption_authority_pair_state(adopted_genesis_present, declared_bridge_count)?;
        let genesis = self.parse_migration_genesis(adopted_source)?;
        let graph = discover_verified_migration_chain_in(
            directory.directory(),
            &genesis,
            self.delta_context(),
        )?;
        require_adoption_authority_pair(&graph, adopted_genesis_present)?;
        Ok((graph, genesis))
    }

    /// Author the next canonical migration toward the compiled schema sources.
    ///
    /// Offline by default: the source is the committed head's verified target
    /// (or the genesis for an empty history) and the target is the workspace's
    /// desired declared schema. Nothing is written; pair the outcome with
    /// [`Self::write_generated_migration`].
    pub fn migration_make(
        &self,
        base_name: &str,
    ) -> Result<MigrationGenerationOutcome, TypeBridgeWorkspaceError> {
        let directory = self.open_migration_directory()?;
        self.migration_make_in(&directory, base_name)
    }

    /// Author against one retained directory authority.
    pub fn migration_make_in(
        &self,
        directory: &MigrationDirectoryAuthority,
        base_name: &str,
    ) -> Result<MigrationGenerationOutcome, TypeBridgeWorkspaceError> {
        let (graph, genesis) = self.discover_migrations_with_genesis_in(directory)?;
        let request = MigrationGenerationRequest {
            app_label: self.config().app_label().as_str(),
            base_name,
            genesis_source: &genesis,
            desired: self.declared_schema(),
            context: self.delta_context(),
        };
        Ok(generate_next_migration(&graph, &request)?)
    }

    /// Author and atomically publish one closed backfill intent.
    ///
    /// The intent must name a regular direct child of the retained migration
    /// directory. History discovery, intent parsing, generation, and
    /// publication are serialized by the directory authoring lock so a plan
    /// can never be published against a stale head.
    pub fn author_backfill_migration_in(
        &self,
        directory: &MigrationDirectoryAuthority,
        base_name: &str,
        intent_name: &Path,
    ) -> Result<GeneratedMigration, TypeBridgeWorkspaceError> {
        self.require_migration_directory(directory)?;
        validate_portable_direct_child(intent_name.as_os_str()).map_err(|_| {
            backfill_intent_read_error(
                type_bridge_contract::diagnostic::DiagnosticCategory::InvalidContract,
                "workspace_backfill_intent_path_not_confined",
                "backfill intent must be a portable direct-child filename",
            )
        })?;
        let authoring_lock = try_acquire_migration_authoring_lock(directory.directory())?;
        let (graph, genesis) = self.discover_migrations_with_genesis_in(directory)?;
        let historical_schema = match graph.default_head()? {
            Some(head) => graph
                .manifest(head)
                .expect("the verified default head is present")
                .target_schema(),
            None => &genesis,
        };
        let bytes = read_backfill_intent_bounded(directory.directory(), intent_name)?;
        let document = DocumentId::new(intent_name.to_str().ok_or_else(|| {
            backfill_intent_read_error(
                type_bridge_contract::diagnostic::DiagnosticCategory::InvalidContract,
                "workspace_backfill_intent_non_utf8_name",
                "backfill intent filename must be UTF-8",
            )
        })?)?;
        let plan =
            parse_backfill_intent(document, &bytes, historical_schema, self.delta_context())?;
        let generated = generate_backfill_migration(
            &graph,
            &BackfillMigrationGenerationRequest {
                app_label: self.config().app_label().as_str(),
                base_name,
                genesis_source: &genesis,
                desired: self.declared_schema(),
                plan: &plan,
                context: self.delta_context(),
            },
        )?;
        let preview = render_migration_preview(generated.manifest(), self.delta_context())
            .map_err(preview_diagnostic)?;
        write_generated_migration_under_lock(&authoring_lock, &generated, &preview)?;
        Ok(generated)
    }

    /// Author and atomically publish ordered data intents under one history lock.
    /// Intent and plan files must be regular direct children of this directory.
    pub fn author_data_migration_in(
        &self,
        directory: &MigrationDirectoryAuthority,
        base_name: &str,
        intents: &[PathBuf],
    ) -> Result<GeneratedMigration, TypeBridgeWorkspaceError> {
        self.require_migration_directory(directory)?;
        let authoring_lock = try_acquire_migration_authoring_lock(directory.directory())?;
        let (graph, genesis) = self.discover_migrations_with_genesis_in(directory)?;
        let historical = match graph.default_head()? {
            Some(head) => graph.manifest(head).expect("verified head").target_schema(),
            None => &genesis,
        };
        let mut steps = Vec::new();
        for name in intents {
            let bytes = crate::data_intent::read_file(directory.directory(), name)?;
            let document = DocumentId::new(name.to_str().ok_or_else(|| {
                backfill_intent_read_error(
                    type_bridge_contract::diagnostic::DiagnosticCategory::InvalidContract,
                    "workspace_data_intent_non_utf8",
                    "data intent filename must be UTF-8",
                )
            })?)?;
            steps.push(crate::data_intent::parse(
                document,
                &bytes,
                directory.directory(),
                historical,
            )?);
        }
        let generated = type_bridge_schema_migration::generate_data_migration(
            &graph,
            &MigrationGenerationRequest {
                app_label: self.config().app_label().as_str(),
                base_name,
                genesis_source: &genesis,
                desired: self.declared_schema(),
                context: self.delta_context(),
            },
            &steps,
        )?;
        let preview = render_migration_preview(generated.manifest(), self.delta_context())
            .map_err(preview_diagnostic)?;
        write_generated_migration_under_lock(&authoring_lock, &generated, &preview)?;
        Ok(generated)
    }

    /// Join two divergent history heads toward the compiled schema sources
    /// and publish the result, under one history lock.
    ///
    /// `heads` defaults to the history's two heads. The workspace's declared
    /// schema is the merged result, `accepted_drops` the report keys of the
    /// changes it drops on purpose; see
    /// [`type_bridge_schema_migration::generate_merge_migration`]. Each arm is
    /// published with its preview, then the join with its comment preview, so
    /// an interruption leaves at most heads that a rerun joins.
    pub fn migration_merge_in(
        &self,
        directory: &MigrationDirectoryAuthority,
        base_name: &str,
        heads: Option<&[MigrationId; 2]>,
        accepted_drops: &BTreeSet<String>,
    ) -> Result<MigrationMergeOutcome, TypeBridgeWorkspaceError> {
        self.require_migration_directory(directory)?;
        let authoring_lock = try_acquire_migration_authoring_lock(directory.directory())?;
        let (graph, genesis) = self.discover_migrations_with_genesis_in(directory)?;
        let heads = select_merge_heads(&graph, heads)?;
        let request = MigrationMergeRequest {
            app_label: self.config().app_label().as_str(),
            base_name,
            heads: &heads,
            genesis_source: &genesis,
            desired: self.declared_schema(),
            accepted_drops,
            context: self.delta_context(),
        };
        let merge = match generate_merge_migration(&graph, &request) {
            Ok(merge) => merge,
            Err(MigrationMergeError::Refused(report)) => {
                let base = graph.merge_base(&heads[0], &heads[1])?;
                return Ok(MigrationMergeOutcome::Refused {
                    heads,
                    base,
                    report,
                });
            }
            Err(MigrationMergeError::Contract(diagnostic)) => return Err(diagnostic.into()),
        };
        let mut previews = Vec::new();
        for arm in merge.arms() {
            previews.push(
                render_migration_preview(arm.manifest(), self.delta_context())
                    .map_err(preview_diagnostic)?,
            );
        }
        publish_all(
            &authoring_lock,
            directory,
            merge
                .arms()
                .iter()
                .zip(previews.iter().map(String::as_str))
                .chain([(merge.join(), merge.join_preview())]),
        )?;
        Ok(MigrationMergeOutcome::Merged(Box::new(merge)))
    }

    /// Move an unpublished branch onto another head and publish the result,
    /// under one history lock.
    ///
    /// `branch` defaults to the history's only other head. `environments`
    /// holds the applied set read from each named environment (as `verify`
    /// reads it) before this call, `accepted_drops` the report keys of the
    /// changes the workspace drops on purpose; see
    /// [`type_bridge_schema_migration::generate_rebase`]. The rebased
    /// migrations are published with their previews first, then the branch
    /// manifests and previews are deleted from its tip down, so the directory
    /// is a valid history at every point; a failed publication withdraws the
    /// files it wrote.
    pub fn migration_rebase_in(
        &self,
        directory: &MigrationDirectoryAuthority,
        onto: &MigrationId,
        branch: Option<&MigrationId>,
        environments: &[(&str, &BTreeSet<MigrationId>)],
        accepted_drops: &BTreeSet<String>,
    ) -> Result<MigrationRebaseOutcome, TypeBridgeWorkspaceError> {
        self.require_migration_directory(directory)?;
        let authoring_lock = try_acquire_migration_authoring_lock(directory.directory())?;
        let (graph, genesis) = self.discover_migrations_with_genesis_in(directory)?;
        let branch = select_rebase_branch(&graph, onto, branch)?;
        let request = MigrationRebaseRequest {
            app_label: self.config().app_label().as_str(),
            onto,
            branch: &branch,
            environments,
            genesis_source: &genesis,
            desired: self.declared_schema(),
            accepted_drops,
            context: self.delta_context(),
        };
        let rebase = match generate_rebase(&graph, &request) {
            Ok(rebase) => rebase,
            Err(MigrationMergeError::Refused(report)) => {
                let base = graph.merge_base(onto, &branch)?;
                return Ok(MigrationRebaseOutcome::Refused {
                    heads: [onto.clone(), branch],
                    base,
                    report,
                });
            }
            Err(MigrationMergeError::Contract(diagnostic)) => return Err(diagnostic.into()),
        };
        let mut previews = Vec::new();
        for rebased in rebase.migrations() {
            previews.push(
                render_migration_preview(rebased.migration().manifest(), self.delta_context())
                    .map_err(preview_diagnostic)?,
            );
        }
        publish_all(
            &authoring_lock,
            directory,
            rebase
                .migrations()
                .iter()
                .map(|rebased| rebased.migration())
                .zip(previews.iter().map(String::as_str)),
        )?;
        delete_branch_files(directory, rebase.removed())?;
        Ok(MigrationRebaseOutcome::Rebased(Box::new(rebase)))
    }

    /// Recover the migration history from a generated package's history
    /// bundle (`typebridge/migration-history.json`) into an empty migration
    /// directory, and return the identities written.
    ///
    /// The bundle is decoded and replay-verified under this workspace's
    /// context; each manifest is published with its preview in history
    /// order, and the directory is then discovered as ordinary history. A
    /// directory holding any entry but the authoring lock is refused
    /// (`workspace_migration_unbundle_directory_not_empty`), and so is a
    /// history that starts at a legacy-frontier bridge, whose adopted genesis
    /// a bundle cannot carry (`workspace_migration_unbundle_adopted_history`).
    pub fn migration_unbundle_in(
        &self,
        directory: &MigrationDirectoryAuthority,
        bundle: &[u8],
    ) -> Result<Vec<MigrationId>, TypeBridgeWorkspaceError> {
        self.require_migration_directory(directory)?;
        let authoring_lock = try_acquire_migration_authoring_lock(directory.directory())?;
        let occupied = directory
            .directory()
            .entries(type_bridge_contract::limits::MAX_CANONICAL_COLLECTION_LEN)
            .map_err(|error| {
                history_file_error(
                    "workspace_migration_unbundle_directory_unreadable",
                    format!("migration directory cannot be listed: {error}"),
                )
            })?
            .iter()
            .any(|entry| entry.file_name() != ".typebridge-authoring.lock");
        if occupied {
            return Err(history_file_error(
                "workspace_migration_unbundle_directory_not_empty",
                "migration unbundle writes only into an empty migration directory".to_owned(),
            ));
        }
        let bundle = decode_verified_migration_history_bundle(bundle, self.delta_context())?;
        let graph = bundle.history_graph()?;
        require_app_label(&graph, self.config().app_label().as_str())?;
        if graph
            .manifests()
            .any(|(_, manifest)| manifest.is_legacy_bridge())
        {
            return Err(history_file_error(
                "workspace_migration_unbundle_adopted_history",
                "the bundled history starts at a legacy-frontier bridge; its adopted genesis \
                 cannot be recovered from a bundle"
                    .to_owned(),
            ));
        }
        let genesis = self.parse_migration_genesis(None)?;
        let mut files = Vec::new();
        for id in graph.topological_order() {
            let manifest = graph
                .manifest(id)
                .expect("ordered identities are in history");
            files.push((
                GeneratedMigration::new(manifest.clone())?,
                self.migration_preview(&graph, &genesis, manifest)?,
            ));
        }
        publish_all(
            &authoring_lock,
            directory,
            files
                .iter()
                .map(|(generated, preview)| (generated, preview.as_str())),
        )?;
        let discovered = self.discover_migrations_in(directory)?;
        Ok(discovered.topological_order().to_vec())
    }

    /// Persist one generated manifest and its review-only TypeQL preview.
    pub fn write_generated_migration(
        &self,
        generated: &GeneratedMigration,
    ) -> Result<PathBuf, TypeBridgeWorkspaceError> {
        let directory = self.open_migration_directory()?;
        self.write_generated_migration_in(&directory, generated)?;
        Ok(directory.display_path().join(generated.file_name()))
    }

    /// Persist through one retained directory authority.
    pub fn write_generated_migration_in(
        &self,
        directory: &MigrationDirectoryAuthority,
        generated: &GeneratedMigration,
    ) -> Result<PathBuf, TypeBridgeWorkspaceError> {
        self.require_migration_directory(directory)?;
        // Discovery, deterministic regeneration, and publication are one
        // serialized authority operation. Locking only the final filenames
        // permits two differently named candidates derived from one stale
        // head to publish as ambiguous siblings.
        let authoring_lock = try_acquire_migration_authoring_lock(directory.directory())?;
        let base_name = generated
            .manifest()
            .id()
            .name()
            .as_str()
            .split_once('_')
            .map(|(_, base_name)| base_name)
            .filter(|base_name| !base_name.is_empty())
            .ok_or_else(generated_migration_stale)?;
        let regenerated = self.migration_make_in(directory, base_name)?;
        let MigrationGenerationOutcome::Generated(regenerated) = regenerated else {
            return Err(generated_migration_stale());
        };
        if regenerated.canonical_bytes() != generated.canonical_bytes() {
            return Err(generated_migration_stale());
        }
        let preview = render_migration_preview(generated.manifest(), self.delta_context())
            .map_err(preview_diagnostic)?;
        Ok(write_generated_migration_under_lock(
            &authoring_lock,
            generated,
            &preview,
        )?)
    }

    /// Regenerate derived previews from the verified committed history.
    ///
    /// Check mode lists differences without writing or creating an authoring lock.
    /// Write mode holds the authoring lock and publishes one prepared atomic batch.
    /// Profile bridges are repaired only by `migration upgrade-profile`.
    pub fn migration_regenerate_previews_in(
        &self,
        directory: &MigrationDirectoryAuthority,
        check: bool,
    ) -> Result<Vec<String>, TypeBridgeWorkspaceError> {
        self.require_migration_directory(directory)?;
        let _lock = if check {
            None
        } else {
            Some(try_acquire_migration_authoring_lock(directory.directory())?)
        };
        let (graph, genesis) = self.discover_migrations_with_genesis_in(directory)?;
        let mut outputs = Vec::new();
        for (_, manifest) in graph.manifests() {
            let expected = self.migration_preview(&graph, &genesis, manifest)?;
            let name = format!("{}.typeql", manifest.id().name().as_str());
            if preview_matches(directory, &name, expected.as_bytes()) {
                continue;
            }
            if manifest.is_profile_bridge() {
                return Err(preview_mismatch(manifest, &name));
            }
            outputs.push((name, expected.into_bytes()));
        }
        let changed = outputs.iter().map(|(name, _)| name.clone()).collect();
        if !check && !outputs.is_empty() {
            let writer = directory
                .__internal_output_directory()
                .map_err(preview_publish_error)?;
            writer
                .write_atomic_batch(outputs.iter().map(|(name, bytes)| (name, bytes)))
                .map_err(preview_publish_error)?;
        }
        Ok(changed)
    }

    fn migration_preview(
        &self,
        graph: &MigrationHistoryGraph,
        genesis: &DeclaredSchema,
        manifest: &VerifiedSchemaMigrationManifest,
    ) -> Result<String, TypeBridgeWorkspaceError> {
        let context = type_bridge_schema::ManagedDeltaContext::new(
            self.delta_context().scope_id().clone(),
            manifest.semantic_profile().id().clone(),
            self.delta_context().available_capabilities().clone(),
        );
        if manifest.is_join() {
            return Ok(render_join_preview(
                graph,
                manifest.id(),
                genesis,
                &context,
            )?);
        }
        render_migration_preview(manifest, &context).map_err(preview_diagnostic)
    }

    /// Plan the dependency-ordered chain from an explicit applied basis.
    ///
    /// The plan is offline: it names what would apply and each manifest's
    /// verified safety classification, so an operator can see which entries
    /// the workspace policy will gate before connecting to any database.
    pub fn migration_plan(
        &self,
        applied: &BTreeSet<MigrationId>,
    ) -> Result<Vec<MigrationPlanEntry>, TypeBridgeWorkspaceError> {
        let directory = self.open_migration_directory()?;
        self.migration_plan_in(&directory, applied)
    }

    /// Plan from one retained directory authority.
    pub fn migration_plan_in(
        &self,
        directory: &MigrationDirectoryAuthority,
        applied: &BTreeSet<MigrationId>,
    ) -> Result<Vec<MigrationPlanEntry>, TypeBridgeWorkspaceError> {
        let (graph, genesis) = self.discover_migrations_with_genesis_in(directory)?;
        for (_, manifest) in graph.manifests() {
            let expected = self.migration_preview(&graph, &genesis, manifest)?;
            let name = format!("{}.typeql", manifest.id().name().as_str());
            if !preview_matches(directory, &name, expected.as_bytes()) {
                return Err(preview_mismatch(manifest, &name));
            }
        }
        let entry = |id: &MigrationId| {
            let manifest = graph.manifest(id).ok_or_else(|| {
                TypeBridgeWorkspaceError::Contract(Diagnostic::new(
                    type_bridge_contract::diagnostic::DiagnosticCategory::Integrity,
                    type_bridge_contract::diagnostic::DiagnosticCode::new(
                        "workspace_migration_plan_missing_manifest",
                    )
                    .expect("static workspace diagnostic code"),
                    "planned identity has no verified manifest",
                ))
            })?;
            Ok::<_, TypeBridgeWorkspaceError>(MigrationPlanEntry {
                id: id.clone(),
                safety: manifest.safety(),
                reversible: manifest.reversible(),
                join_parents: Vec::new(),
            })
        };
        let order = graph.plan_apply_to_default_head(applied)?;
        order
            .iter()
            .map(|id| {
                let mut planned = entry(id)?;
                let manifest = graph.manifest(id).expect("a planned entry is in history");
                if manifest.is_join() {
                    planned.join_parents = manifest
                        .parents()
                        .iter()
                        .map(entry)
                        .collect::<Result<_, _>>()?;
                }
                Ok(planned)
            })
            .collect()
    }

    /// Return the genesis source every parentless manifest verifies against.
    ///
    /// A workspace that never adopted a legacy (v1) database starts managed
    /// history from the empty schema. An adopted workspace carries the
    /// `adopted-genesis.typeql` artifact beside its canonical manifests; the
    /// reconstructed legacy head parsed from those bytes is the genesis on
    /// every offline and connected operation, so the legacy-frontier bridge
    /// and everything chained onto it replay-verify against the exact head
    /// the adoption recorded.
    pub fn migration_genesis(&self) -> Result<DeclaredSchema, TypeBridgeWorkspaceError> {
        let directory = self.open_migration_directory()?;
        self.migration_genesis_in(&directory)
    }

    /// Read the genesis from one retained directory authority.
    pub fn migration_genesis_in(
        &self,
        directory: &MigrationDirectoryAuthority,
    ) -> Result<DeclaredSchema, TypeBridgeWorkspaceError> {
        self.require_migration_directory(directory)?;
        self.parse_migration_genesis(read_adopted_genesis_bounded(directory.directory())?)
    }

    fn parse_migration_genesis(
        &self,
        source: Option<String>,
    ) -> Result<DeclaredSchema, TypeBridgeWorkspaceError> {
        let Some(source) = source else {
            return Ok(DeclaredSchema::from_facts(
                self.declared_schema().format(),
                CapabilitySet::new(),
                std::iter::empty(),
            )?);
        };
        let document = DocumentId::new(ADOPTED_GENESIS_FILE_NAME)?;
        parse_adopted_genesis(document, &source).map_err(TypeBridgeWorkspaceError::Contract)
    }
}

/// Publish manifests with their previews in order; when one fails, withdraw
/// the ones this call published, so no partial merge, rebase or recovery is
/// left behind (a rerun would replay their steps again), and name any file
/// that stays.
fn publish_all<'a>(
    lock: &MigrationAuthoringLock<'_>,
    directory: &MigrationDirectoryAuthority,
    files: impl IntoIterator<Item = (&'a GeneratedMigration, &'a str)>,
) -> Result<(), TypeBridgeWorkspaceError> {
    let mut published: Vec<&GeneratedMigration> = Vec::new();
    for (generated, preview) in files {
        let Err(error) = write_generated_migration_under_lock(lock, generated, preview) else {
            published.push(generated);
            continue;
        };
        // The failing write withdrew its own files and names any it could
        // not remove.
        let mut leftover = match error.details().get("leftover") {
            Some(DiagnosticDetailValue::TextList(names)) => names
                .iter()
                .map(|name| directory.display_path().join(name).display().to_string())
                .collect(),
            _ => Vec::new(),
        };
        for generated in published {
            for name in [generated.file_name(), generated.preview_file_name()] {
                if let Err(removal) = directory
                    .directory()
                    .remove_file(std::ffi::OsStr::new(&name))
                    && removal.kind() != std::io::ErrorKind::NotFound
                {
                    leftover.push(directory.display_path().join(name).display().to_string());
                }
            }
        }
        if leftover.is_empty() {
            return Err(error.into());
        }
        return Err(error
            .with_detail("leftover", leftover)
            .with_detail(
                "hint",
                "delete the leftover files before rerunning; a rerun would replay their steps \
                 again",
            )
            .into());
    }
    Ok(())
}

/// Delete the manifest and preview of each replaced branch migration, from
/// the branch tip down. A failure names, as `leftover`, the failing file and
/// every branch file after it that still exists.
fn delete_branch_files(
    directory: &MigrationDirectoryAuthority,
    removed: &[MigrationId],
) -> Result<(), TypeBridgeWorkspaceError> {
    let names = removed
        .iter()
        .rev()
        .flat_map(|id| {
            [
                format!("{}.tbmigration.json", id.name().as_str()),
                format!("{}.typeql", id.name().as_str()),
            ]
        })
        .collect::<Vec<_>>();
    for (index, name) in names.iter().enumerate() {
        match directory
            .directory()
            .remove_file(std::ffi::OsStr::new(name))
        {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                let leftover = names[index..]
                    .iter()
                    .filter(|name| {
                        !matches!(
                            directory
                                .directory()
                                .entry_exists(std::ffi::OsStr::new(name)),
                            Ok(false)
                        )
                    })
                    .map(|name| directory.display_path().join(name).display().to_string())
                    .collect::<Vec<_>>();
                return Err(TypeBridgeWorkspaceError::Contract(
                    Diagnostic::new(
                        type_bridge_contract::diagnostic::DiagnosticCategory::InvalidContract,
                        type_bridge_contract::diagnostic::DiagnosticCode::new(
                            "workspace_migration_rebase_remove_failed",
                        )
                        .expect("static workspace diagnostic code"),
                        format!("rebased branch file {name} could not be removed: {error}"),
                    )
                    .with_detail("leftover", leftover)
                    .with_detail(
                        "hint",
                        "delete them; do not rerun the rebase: the rebased migrations are \
                         published, and a rerun would transplant their steps again",
                    ),
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

fn history_file_error(code: &'static str, message: String) -> TypeBridgeWorkspaceError {
    TypeBridgeWorkspaceError::Contract(Diagnostic::new(
        type_bridge_contract::diagnostic::DiagnosticCategory::InvalidContract,
        type_bridge_contract::diagnostic::DiagnosticCode::new(code)
            .expect("static workspace diagnostic code"),
        message,
    ))
}

fn read_adopted_genesis_bounded(
    directory: &MigrationDirectory,
) -> Result<Option<String>, TypeBridgeWorkspaceError> {
    let limit = type_bridge_schema_compat::MAX_TYPEQL_SCHEMA_BYTES;
    let file = match directory.open_regular_readonly(ADOPTED_GENESIS_FILE_NAME.as_ref()) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => {
            return Err(adopted_genesis_read_error(
                type_bridge_contract::diagnostic::DiagnosticCategory::Integrity,
                "workspace_adopted_genesis_unreadable",
                "adopted-genesis artifact exists but cannot be read as a regular file",
            ));
        }
    };
    if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return Err(adopted_genesis_read_error(
            type_bridge_contract::diagnostic::DiagnosticCategory::Integrity,
            "workspace_adopted_genesis_not_regular",
            "adopted-genesis artifact must be a regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.take(u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| {
            adopted_genesis_read_error(
                type_bridge_contract::diagnostic::DiagnosticCategory::Integrity,
                "workspace_adopted_genesis_unreadable",
                "adopted-genesis artifact exists but cannot be read",
            )
        })?;
    if bytes.len() > limit {
        return Err(adopted_genesis_read_error(
            type_bridge_contract::diagnostic::DiagnosticCategory::ResourceLimit,
            "workspace_adopted_genesis_oversized",
            "adopted-genesis artifact exceeds the schema byte ceiling",
        ));
    }
    String::from_utf8(bytes).map(Some).map_err(|_| {
        adopted_genesis_read_error(
            type_bridge_contract::diagnostic::DiagnosticCategory::InvalidContract,
            "workspace_adopted_genesis_not_utf8",
            "adopted-genesis artifact is not valid UTF-8",
        )
    })
}

fn read_backfill_intent_bounded(
    directory: &MigrationDirectory,
    name: &Path,
) -> Result<Vec<u8>, TypeBridgeWorkspaceError> {
    let file = directory
        .open_regular_readonly(name.as_os_str())
        .map_err(|_| {
            backfill_intent_read_error(
                type_bridge_contract::diagnostic::DiagnosticCategory::Integrity,
                "workspace_backfill_intent_unreadable",
                "backfill intent cannot be read as a regular direct-child file",
            )
        })?;
    let mut bytes = Vec::new();
    file.take(
        u64::try_from(MAX_BACKFILL_INTENT_BYTES)
            .unwrap_or(u64::MAX)
            .saturating_add(1),
    )
    .read_to_end(&mut bytes)
    .map_err(|_| {
        backfill_intent_read_error(
            type_bridge_contract::diagnostic::DiagnosticCategory::Integrity,
            "workspace_backfill_intent_unreadable",
            "backfill intent cannot be read",
        )
    })?;
    if bytes.len() > MAX_BACKFILL_INTENT_BYTES {
        return Err(backfill_intent_read_error(
            type_bridge_contract::diagnostic::DiagnosticCategory::ResourceLimit,
            "workspace_backfill_intent_byte_limit",
            "backfill intent exceeds the common source-byte ceiling",
        ));
    }
    Ok(bytes)
}

fn backfill_intent_read_error(
    category: type_bridge_contract::diagnostic::DiagnosticCategory,
    code: &'static str,
    message: &'static str,
) -> TypeBridgeWorkspaceError {
    TypeBridgeWorkspaceError::Contract(Diagnostic::new(
        category,
        type_bridge_contract::diagnostic::DiagnosticCode::new(code)
            .expect("static backfill-intent diagnostic code"),
        message,
    ))
}

fn generated_migration_stale() -> TypeBridgeWorkspaceError {
    TypeBridgeWorkspaceError::Contract(Diagnostic::new(
        type_bridge_contract::diagnostic::DiagnosticCategory::Integrity,
        type_bridge_contract::diagnostic::DiagnosticCode::new(
            "workspace_generated_migration_stale",
        )
        .expect("static workspace diagnostic code"),
        "generated migration no longer matches this workspace directory authority",
    ))
}

fn adopted_genesis_read_error(
    category: type_bridge_contract::diagnostic::DiagnosticCategory,
    code: &'static str,
    message: &'static str,
) -> TypeBridgeWorkspaceError {
    TypeBridgeWorkspaceError::Contract(Diagnostic::new(
        category,
        type_bridge_contract::diagnostic::DiagnosticCode::new(code)
            .expect("static workspace diagnostic code"),
        message,
    ))
}

fn preview_diagnostic(error: MigrationPreviewError) -> TypeBridgeWorkspaceError {
    match error {
        MigrationPreviewError::Diagnostic(diagnostic) => {
            TypeBridgeWorkspaceError::Contract(diagnostic)
        }
        MigrationPreviewError::Lowering(lowering) => {
            TypeBridgeWorkspaceError::Contract(Diagnostic::new(
                type_bridge_contract::diagnostic::DiagnosticCategory::InvalidContract,
                type_bridge_contract::diagnostic::DiagnosticCode::new(lowering.code())
                    .expect("lowering diagnostic codes are canonical"),
                "migration preview lowering failed",
            ))
        }
    }
}

fn preview_matches(directory: &MigrationDirectoryAuthority, name: &str, expected: &[u8]) -> bool {
    let Ok(file) = directory.directory().open_regular_readonly(name.as_ref()) else {
        return false;
    };
    let mut actual = Vec::new();
    let limit = type_bridge_contract::limits::MAX_CANONICAL_BYTES;
    file.take(u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1))
        .read_to_end(&mut actual)
        .is_ok()
        && actual.len() <= limit
        && actual == expected
}

fn preview_mismatch(
    manifest: &VerifiedSchemaMigrationManifest,
    name: &str,
) -> TypeBridgeWorkspaceError {
    let recovery = if manifest.is_profile_bridge() {
        "rerun type-bridge migration upgrade-profile for the bridge's environment and target profile"
    } else {
        "run type-bridge migration regenerate-previews (--check lists differences without writing)"
    };
    TypeBridgeWorkspaceError::Contract(Diagnostic::new(
        type_bridge_contract::diagnostic::DiagnosticCategory::Integrity,
        type_bridge_contract::diagnostic::DiagnosticCode::new(
            "workspace_migration_preview_mismatch",
        )
        .expect("static code"),
        format!(
            "derived migration preview {name} is missing, unreadable, or differs from verified history (renderer changed or file edited); {recovery}"
        ),
    ))
}

fn preview_publish_error(message: String) -> TypeBridgeWorkspaceError {
    TypeBridgeWorkspaceError::Contract(Diagnostic::new(
        type_bridge_contract::diagnostic::DiagnosticCategory::Integrity,
        type_bridge_contract::diagnostic::DiagnosticCode::new(
            "workspace_migration_preview_publish_failed",
        )
        .expect("static code"),
        message,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_branch_deletion_names_every_remaining_branch_file() {
        let root = std::env::temp_dir().join(format!(
            "type-bridge-workspace-branch-deletion-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for file in [
            "0002_team.tbmigration.json",
            "0002_team.typeql",
            "0003_unit.tbmigration.json",
        ] {
            std::fs::write(root.join(file), "{}").unwrap();
        }
        // The tip's preview cannot be removed as a file.
        std::fs::create_dir(root.join("0003_unit.typeql")).unwrap();
        let directory = MigrationDirectoryAuthority {
            directory: MigrationDirectory::open_ambient(&root).unwrap(),
            configured_path: root.clone(),
            owner: Arc::new(()),
        };
        let removed = ["0002_team", "0003_unit"].map(|name| MigrationId::new("app", name).unwrap());
        let Err(TypeBridgeWorkspaceError::Contract(error)) =
            delete_branch_files(&directory, &removed)
        else {
            panic!("the tip's preview stays");
        };
        assert_eq!(
            error.code().as_str(),
            "workspace_migration_rebase_remove_failed"
        );
        let Some(DiagnosticDetailValue::TextList(leftover)) = error.details().get("leftover")
        else {
            panic!("the remaining files are named: {error}");
        };
        let leftover = leftover
            .iter()
            .map(|path| Path::new(path).file_name().unwrap().to_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            leftover,
            [
                "0003_unit.typeql",
                "0002_team.tbmigration.json",
                "0002_team.typeql"
            ]
        );
        assert!(!root.join("0003_unit.tbmigration.json").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
