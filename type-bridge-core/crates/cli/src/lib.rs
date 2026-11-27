//! `type-bridge` — the workspace command-line interface.
//!
//! `schema check`, `schema generate`, `migration make`, and `migration
//! plan`, and rollback preview run without any network I/O. `migration apply`,
//! `migration rollback --execute`, `migration verify`, and
//! `migration upgrade-profile` connect through one named workspace
//! environment: credentials stay symbolic environment references resolved
//! only at command time, and application requires the environment's
//! explicit `migrate: true` opt-in.
//!
//! The crate is a library plus a thin binary so the exact same command
//! surface ships both as the standalone `type-bridge` executable and
//! in-process inside the Python wheel via [`run_cli`].

#![deny(missing_docs)]

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};

use clap::{Parser, Subcommand, ValueEnum};
use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticDetailValue};
#[cfg(test)]
use type_bridge_schema::SystemSchemaSourceService;
use type_bridge_schema_migration::MigrationGenerationOutcome;
use type_bridge_schema_migration_typedb::execution_capability_vocabulary;
use type_bridge_workspace::{
    ConfigOrigin, ExtensionRegistryService, ExtensionRequirement, SecretReference,
    SecretReferenceService, TypeBridgeConfigSpec, TypeBridgeWorkspace, TypeBridgeWorkspaceError,
    TypeBridgeWorkspaceServices, WorkspaceDirectoryAuthority, WorkspaceEnvironment, WorkspaceRoot,
    WorkspaceServiceError, WorkspaceTransportPolicy,
};

mod build_identity {
    include!(concat!(env!("OUT_DIR"), "/cli_build_identity.rs"));
}

#[derive(Parser)]
#[command(
    name = "type-bridge",
    version = build_identity::CLI_VERSION,
    about = "TypeBridge workspace commands"
)]
struct Cli {
    /// Path to the workspace manifest.
    #[arg(long, global = true, default_value = "typebridge.yaml")]
    manifest: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Schema-source commands.
    Schema {
        #[command(subcommand)]
        command: SchemaCommand,
    },
    /// Canonical migration commands.
    Migration {
        #[command(subcommand)]
        command: MigrationCommand,
    },
}

#[derive(Subcommand)]
enum SchemaCommand {
    /// Parse and resolve the schema sources without network I/O.
    Check,
    /// Generate the configured binding projections from the canonical schema.
    Generate,
    /// Export canonical declared-schema bytes for low-level tooling.
    ExportDeclared {
        /// Workspace-relative destination for the canonical JSON artifact.
        #[arg(long, default_value = "declared-schema.json")]
        output: PathBuf,
    },
}

#[derive(Subcommand)]
enum MigrationCommand {
    /// Author the next canonical migration toward the schema sources.
    Make {
        /// Descriptive migration name; the ordinal prefix is allocated.
        #[arg(long)]
        name: String,
        /// Closed backfill-intent YAML inside the configured migration directory.
        #[arg(long)]
        backfill_intent: Option<PathBuf>,
        /// Ordered data-step intent files inside the migration directory; repeatable.
        #[arg(long = "data-step", conflicts_with = "backfill_intent")]
        data_step: Vec<PathBuf>,
    },
    /// Join two divergent history heads: one arm per head, then a join.
    Merge {
        /// Descriptive merge name; the ordinal prefix is allocated.
        #[arg(long)]
        name: String,
        /// A head to join (app/name); give two, or none to join the only two heads.
        #[arg(long = "head")]
        heads: Vec<String>,
        /// A dropped, undecided or unresolved change to give up on purpose,
        /// by its key as the report prints it (`value name`, `owns entity
        /// person.nickname`); repeat for each.
        #[arg(long = "accept-drop")]
        accepted_drops: Vec<String>,
        /// Select stable human or machine-readable output.
        #[arg(long, value_enum, default_value_t = ReportOutput::Text)]
        output: ReportOutput,
    },
    /// Move an unpublished branch onto another head, with new identities.
    Rebase {
        /// The head the branch moves onto (app/name).
        #[arg(long)]
        onto: String,
        /// The branch head (app/name); defaults to the only other head.
        #[arg(long)]
        branch: Option<String>,
        /// An environment that must not hold the branch; repeat for each.
        #[arg(long = "environment", required = true)]
        environments: Vec<String>,
        /// A dropped, undecided or unresolved change to give up on purpose,
        /// by its key as the report prints it (`value name`, `owns entity
        /// person.nickname`); repeat for each.
        #[arg(long = "accept-drop")]
        accepted_drops: Vec<String>,
        /// Select stable human or machine-readable output.
        #[arg(long, value_enum, default_value_t = ReportOutput::Text)]
        output: ReportOutput,
    },
    /// Recover the migration history from a generated package's history bundle.
    Unbundle {
        /// The bundle file, `typebridge/migration-history.json` in a package.
        #[arg(long)]
        bundle: PathBuf,
    },
    /// Order the committed chain and report each manifest's safety class.
    Plan,
    /// Regenerate derived TypeQL previews from verified canonical manifests.
    RegeneratePreviews {
        /// List differing previews without writing; differences exit nonzero.
        #[arg(long)]
        check: bool,
    },
    /// Apply the committed chain to one named environment.
    Apply {
        /// The manifest environment to apply against.
        #[arg(long)]
        environment: String,
        /// Approve one destructive migration by compound id (app/name).
        #[arg(long = "approve")]
        approvals: Vec<String>,
    },
    /// Verify the migration state triad against one named environment.
    Verify {
        /// The manifest environment to verify against.
        #[arg(long)]
        environment: String,
    },
    /// Clear an open plan only at a safe, completed manifest boundary.
    AbandonPlan {
        /// The manifest environment whose exact database pair is targeted.
        #[arg(long)]
        environment: String,
    },
    /// Preview or explicitly execute rollback of named applied migrations.
    Rollback {
        /// The manifest environment whose exact database pair is targeted.
        #[arg(long)]
        environment: String,
        /// Remove one exact compound migration identity (app/name); repeat as needed.
        #[arg(long = "remove", required = true)]
        removals: Vec<String>,
        /// Approve one destructive rollback by compound id (app/name).
        #[arg(long = "approve")]
        approvals: Vec<String>,
        /// Execute the previewed rollback; omission is provider-free preview only.
        #[arg(long)]
        execute: bool,
        /// Select stable human or machine-readable output.
        #[arg(long, value_enum, default_value_t = ReportOutput::Text)]
        output: ReportOutput,
    },
    /// Move the history to the workspace's newer TypeDB line at a profile bridge.
    UpgradeProfile {
        /// The manifest environment whose moved database pair records the bridge.
        #[arg(long)]
        environment: String,
        /// The semantic profile to move to; must equal the workspace profile.
        #[arg(long)]
        to: String,
        /// Descriptive bridge name; the ordinal prefix is allocated
        /// [default: profile_upgrade_typedb_<version>].
        #[arg(long)]
        name: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum ReportOutput {
    Text,
    Json,
}

/// Symbolic secret references stay unresolved during offline commands.
struct DeferSecrets;

impl SecretReferenceService for DeferSecrets {
    fn validate_reference(
        &self,
        _reference: &SecretReference,
    ) -> Result<(), WorkspaceServiceError> {
        Ok(())
    }
}

/// No extension handlers ship with the CLI yet; requirements fail closed.
struct NoExtensions;

impl ExtensionRegistryService for NoExtensions {
    fn validate_requirement(
        &self,
        _requirement: &ExtensionRequirement,
    ) -> Result<(), WorkspaceServiceError> {
        Err(WorkspaceServiceError::new(
            "extension_handlers_unavailable_in_cli",
        ))
    }
}

/// Run the CLI over process-style arguments (`argv[0]` included).
///
/// Returns the process exit code. All output goes to the process stdout
/// and stderr exactly as the standalone binary would print it: `--help`
/// and `--version` exit 0, argument errors exit 2, command failures
/// print `error: ...` and exit 1.
pub fn run_cli<I, T>(arguments: I) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    run_cli_with_member_reports(arguments, |line| {
        use std::io::Write;
        let _ = writeln!(std::io::stderr().lock(), "{line}");
    })
}

/// Run the CLI and deliver successful projection notices to the caller.
pub fn run_cli_with_member_reports<I, T>(arguments: I, mut report: impl FnMut(String)) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let cli = match Cli::try_parse_from(arguments) {
        Ok(cli) => cli,
        Err(error) => {
            let _ = error.print();
            return if error.use_stderr() { 2 } else { 0 };
        }
    };
    let mut escapes = Vec::new();
    match run_with_escapes(&cli, &mut escapes) {
        Ok(()) => {
            for item in escapes {
                use type_bridge_contract::projection::BindingTarget;
                let language = match item.target {
                    BindingTarget::Python => "Python",
                    BindingTarget::TypeScript => "TypeScript",
                    BindingTarget::Rust => "Rust",
                    BindingTarget::C => {
                        report(format!(
                            "C identifier collision in {}: {} projects to {}",
                            item.owner, item.label, item.projected
                        ));
                        continue;
                    }
                    _ => "Generated",
                };
                if item.owner == type_bridge_schema::FUNCTION_ESCAPE_OWNER {
                    report(format!(
                        "{language} schema function {} projects to {}",
                        item.label, item.projected
                    ));
                    continue;
                }
                report(format!(
                    "{language} model {}: schema member {} projects to {}",
                    item.owner, item.label, item.projected
                ));
            }
            0
        }
        Err(message) => {
            eprintln!("error: {message}");
            1
        }
    }
}

#[cfg(test)]
fn run(cli: &Cli) -> Result<(), String> {
    run_with_escapes(cli, &mut Vec::new())
}

fn run_with_escapes(
    cli: &Cli,
    escapes: &mut Vec<type_bridge_schema::MemberEscape>,
) -> Result<(), String> {
    let workspace = load_workspace(&cli.manifest)?;
    match &cli.command {
        Command::Schema {
            command: SchemaCommand::Check,
        } => {
            if !workspace.config().outputs().is_empty() {
                let authority = type_bridge_schema::build_schema_authority(
                    workspace.declared_schema(),
                    workspace.required_capabilities(),
                    workspace.delta_context(),
                )
                .map_err(display)?;
                for target in workspace.config().outputs().keys() {
                    generate_binding_package(
                        *target,
                        workspace.resolved_schema(),
                        &authority,
                        &workspace.config().c_symbol_prefix(),
                        workspace.config().type_name_overrides(*target),
                        escapes,
                    )?;
                }
            }
            println!(
                "schema sources are valid\n  declared identity: {}\n  managed semantics: {}",
                workspace
                    .declared_schema()
                    .declared_identity_fingerprint()
                    .as_fingerprint()
                    .digest()
                    .to_hex(),
                workspace
                    .managed_state()
                    .managed_semantic_schema()
                    .as_fingerprint()
                    .digest()
                    .to_hex(),
            );
            Ok(())
        }
        Command::Schema {
            command: SchemaCommand::Generate,
        } => run_schema_generate_with_escapes(&workspace, escapes),
        Command::Schema {
            command: SchemaCommand::ExportDeclared { output },
        } => run_schema_export_declared(&workspace, output),
        Command::Migration { command } => {
            match command {
                MigrationCommand::Make {
                    name,
                    backfill_intent,
                    data_step,
                } => {
                    let directory = workspace.ensure_migration_directory().map_err(display)?;
                    if !data_step.is_empty() {
                        let generated = workspace
                            .author_data_migration_in(&directory, name, data_step)
                            .map_err(display_workspace)?;
                        println!(
                            "wrote {}\n  safety: {:?}\n  reversible: {}",
                            directory
                                .display_path()
                                .join(generated.file_name())
                                .display(),
                            generated.manifest().safety(),
                            generated.manifest().reversible()
                        );
                        return Ok(());
                    }
                    if let Some(intent) = backfill_intent {
                        let generated = workspace
                            .author_backfill_migration_in(&directory, name, intent)
                            .map_err(display_workspace)?;
                        let path = directory.display_path().join(generated.file_name());
                        println!(
                            "wrote {}\n  safety: {:?}\n  preview: {}",
                            path.display(),
                            generated.manifest().safety(),
                            path.with_file_name(generated.preview_file_name()).display(),
                        );
                        return Ok(());
                    }
                    match workspace
                        .migration_make_in(&directory, name)
                        .map_err(display_workspace)?
                    {
                        MigrationGenerationOutcome::UpToDate => {
                            println!("history already reaches the desired schema");
                        }
                        MigrationGenerationOutcome::Generated(generated) => {
                            workspace
                                .write_generated_migration_in(&directory, &generated)
                                .map_err(display_workspace)?;
                            let path = directory.display_path().join(generated.file_name());
                            println!(
                                "wrote {}\n  safety: {:?}\n  preview: {}",
                                path.display(),
                                generated.manifest().safety(),
                                path.with_file_name(generated.preview_file_name()).display(),
                            );
                        }
                    }
                    Ok(())
                }
                MigrationCommand::Merge {
                    name,
                    heads,
                    accepted_drops,
                    output,
                } => run_migration_merge(&workspace, name, heads, accepted_drops, *output),
                MigrationCommand::Rebase {
                    onto,
                    branch,
                    environments,
                    accepted_drops,
                    output,
                } => run_migration_rebase(
                    &workspace,
                    onto,
                    branch.as_deref(),
                    environments,
                    accepted_drops,
                    *output,
                ),
                MigrationCommand::Unbundle { bundle } => run_migration_unbundle(&workspace, bundle),
                MigrationCommand::Apply {
                    environment,
                    approvals,
                } => run_connected(
                    &workspace,
                    environment,
                    ConnectedAction::Apply {
                        approvals: approvals.clone(),
                    },
                ),
                MigrationCommand::Verify { environment } => {
                    run_connected(&workspace, environment, ConnectedAction::Verify)
                }
                MigrationCommand::AbandonPlan { environment } => {
                    run_connected(&workspace, environment, ConnectedAction::AbandonPlan)
                }
                MigrationCommand::Rollback {
                    environment,
                    removals,
                    approvals,
                    execute,
                    output,
                } => run_migration_rollback(
                    &workspace,
                    environment,
                    removals,
                    approvals,
                    *execute,
                    *output,
                ),
                MigrationCommand::UpgradeProfile {
                    environment,
                    to,
                    name,
                } => run_connected(
                    &workspace,
                    environment,
                    ConnectedAction::UpgradeProfile {
                        to: to.clone(),
                        name: name.clone(),
                    },
                ),
                MigrationCommand::RegeneratePreviews { check } => {
                    let directory = workspace.open_migration_directory().map_err(display)?;
                    let changed = workspace
                        .migration_regenerate_previews_in(&directory, *check)
                        .map_err(display_workspace)?;
                    for name in &changed {
                        println!(
                            "{} {name}",
                            if *check { "would rewrite" } else { "rewrote" }
                        );
                    }
                    if *check && !changed.is_empty() {
                        return Err("derived previews differ; run type-bridge migration regenerate-previews".to_owned());
                    }
                    if changed.is_empty() {
                        println!("migration previews are current");
                    }
                    Ok(())
                }
                MigrationCommand::Plan => {
                    let directory = workspace.open_migration_directory().map_err(display)?;
                    let plan = workspace
                        .migration_plan_in(&directory, &BTreeSet::new())
                        .map_err(display_workspace)?;
                    if plan.is_empty() {
                        println!("no committed migrations");
                        return Ok(());
                    }
                    for entry in plan {
                        println!(
                            "{}  safety={:?}  reversible={}",
                            migration_id_text(entry.id()),
                            entry.safety(),
                            entry.reversible(),
                        );
                        // A database applies one join parent, then the join.
                        for parent in entry.join_parents() {
                            println!(
                                "  join parent {}  safety={:?}  reversible={}",
                                migration_id_text(parent.id()),
                                parent.safety(),
                                parent.reversible(),
                            );
                        }
                    }
                    Ok(())
                }
            }
        }
    }
}

fn run_migration_merge(
    workspace: &TypeBridgeWorkspace,
    name: &str,
    heads: &[String],
    accepted_drops: &[String],
    output: ReportOutput,
) -> Result<(), String> {
    let heads = match heads {
        [] => None,
        [first, second] => Some([
            parse_migration_id(first, "merge head")?,
            parse_migration_id(second, "merge head")?,
        ]),
        _ => return Err("give `--head` twice, once per head to join, or not at all".to_owned()),
    };
    let directory = workspace.open_migration_directory().map_err(display)?;
    let outcome = workspace
        .migration_merge_in(
            &directory,
            name,
            heads.as_ref(),
            &accepted_drops.iter().cloned().collect(),
        )
        .map_err(display_workspace)?;
    let (heads, base, report, merge) = match &outcome {
        type_bridge_workspace::MigrationMergeOutcome::Merged(merge) => {
            (merge.heads(), merge.base(), merge.report(), Some(merge))
        }
        type_bridge_workspace::MigrationMergeOutcome::Refused {
            heads,
            base,
            report,
        } => (heads, base, report.as_ref(), None),
    };
    let base = match base {
        type_bridge_schema_migration::MigrationMergeBase::Genesis => None,
        type_bridge_schema_migration::MigrationMergeBase::Migration(id) => Some(id),
    };
    match output {
        ReportOutput::Text => {
            println!(
                "{} {} (ours) and {} (theirs); base {}",
                if merge.is_some() {
                    "merged"
                } else {
                    "refused to merge"
                },
                migration_id_text(&heads[0]),
                migration_id_text(&heads[1]),
                base.map_or_else(|| "genesis".to_owned(), migration_id_text),
            );
            if let Some(merge) = merge {
                for arm in merge.arms() {
                    let path = directory.display_path().join(arm.file_name());
                    println!(
                        "wrote {}
  parent: {}
  safety: {:?}
  reversible: {}
  preview: {}",
                        path.display(),
                        migration_id_text(&arm.manifest().parents()[0]),
                        arm.manifest().safety(),
                        arm.manifest().reversible(),
                        path.with_file_name(arm.preview_file_name()).display(),
                    );
                }
                let join = merge.join();
                let path = directory.display_path().join(join.file_name());
                println!(
                    "wrote {}
  join of: {}
  preview: {}",
                    path.display(),
                    join.manifest()
                        .parents()
                        .iter()
                        .map(migration_id_text)
                        .collect::<Vec<_>>()
                        .join(", "),
                    path.with_file_name(join.preview_file_name()).display(),
                );
                print_opaque_transplants(merge.opaque_transplants());
            }
            print_merge_report(report);
        }
        ReportOutput::Json => println!(
            "{}",
            merge_report_json(heads, base, report, merge.map(|merge| merge.as_ref()))?
        ),
    }
    match outcome {
        type_bridge_workspace::MigrationMergeOutcome::Merged(_) => Ok(()),
        type_bridge_workspace::MigrationMergeOutcome::Refused { report, .. } => Err(format!(
            "{}\n  hint: keep each dropped, undecided or unresolved change in the Split-YAML (or resolve it with another value), or drop it on purpose with `--accept-drop <key>`, and rerun",
            type_bridge_schema_migration::MigrationMergeError::Refused(report)
        )),
    }
}

fn print_merge_report(report: &type_bridge_schema_migration::SchemaMergeReport) {
    if report.entries().is_empty() {
        println!("report: no key changed");
    } else {
        println!("report:");
        for line in report.to_string().lines() {
            println!("  {line}");
        }
    }
}

fn print_opaque_transplants(
    steps: &[(
        type_bridge_contract::migration::MigrationId,
        type_bridge_contract::migration::MigrationStepId,
    )],
) {
    for (migration, step) in steps {
        println!(
            "opaque transplant: {} step {} runs a TypeQL or user program copied verbatim",
            migration_id_text(migration),
            step.as_str()
        );
    }
}

fn opaque_transplants_json(
    steps: &[(
        type_bridge_contract::migration::MigrationId,
        type_bridge_contract::migration::MigrationStepId,
    )],
) -> serde_json::Value {
    steps
        .iter()
        .map(|(migration, step)| {
            serde_json::json!({"arm": migration_id_text(migration), "step": step.as_str()})
        })
        .collect()
}

/// Encode a report value as canonical JSON text.
fn canonical_report(value: &serde_json::Value) -> Result<String, String> {
    type_bridge_contract::codec::to_canonical_json(value)
        .map(|bytes| String::from_utf8(bytes).expect("canonical JSON is UTF-8"))
        .map_err(display)
}

fn report_entries(
    report: &type_bridge_schema_migration::SchemaMergeReport,
) -> Result<serde_json::Value, String> {
    serde_json::from_slice(&report.canonical_json().map_err(display)?).map_err(display)
}

/// The `typebridge.migration-merge-report/v1` document of `migration merge`.
fn merge_report_json(
    heads: &[type_bridge_contract::migration::MigrationId; 2],
    base: Option<&type_bridge_contract::migration::MigrationId>,
    report: &type_bridge_schema_migration::SchemaMergeReport,
    merge: Option<&type_bridge_schema_migration::GeneratedMerge>,
) -> Result<String, String> {
    let arms = merge.map_or_else(Vec::new, |merge| {
        merge
            .arms()
            .iter()
            .map(|arm| {
                let manifest = arm.manifest();
                serde_json::json!({
                    "id": migration_id_text(manifest.id()),
                    "parent": migration_id_text(&manifest.parents()[0]),
                    "reversible": manifest.reversible(),
                    "safety": rollback_safety_wire(manifest.safety()),
                })
            })
            .collect()
    });
    canonical_report(&serde_json::json!({
        "arms": arms,
        "base": base.map(migration_id_text),
        "entries": report_entries(report)?,
        "format": "typebridge.migration-merge-report/v1",
        "heads": [migration_id_text(&heads[0]), migration_id_text(&heads[1])],
        "join": merge.map(|merge| migration_id_text(merge.join().manifest().id())),
        "opaque_transplants": merge.map_or_else(
            || serde_json::json!([]),
            |merge| opaque_transplants_json(merge.opaque_transplants())
        ),
        "status": if merge.is_some() { "merged" } else { "refused" },
    }))
}

/// The `typebridge.migration-rebase-report/v1` document of `migration rebase`.
fn rebase_report_json(
    heads: [&type_bridge_contract::migration::MigrationId; 2],
    base: Option<&type_bridge_contract::migration::MigrationId>,
    report: &type_bridge_schema_migration::SchemaMergeReport,
    rebase: Option<&type_bridge_schema_migration::GeneratedRebase>,
    environments: &[&str],
) -> Result<String, String> {
    let ids = |ids: &[type_bridge_contract::migration::MigrationId]| {
        ids.iter().map(migration_id_text).collect::<Vec<_>>()
    };
    let migrations = rebase.map_or_else(Vec::new, |rebase| {
        rebase
            .migrations()
            .iter()
            .map(|rebased| {
                let manifest = rebased.migration().manifest();
                serde_json::json!({
                    "id": migration_id_text(manifest.id()),
                    "parent": migration_id_text(&manifest.parents()[0]),
                    "replaces": migration_id_text(rebased.replaces()),
                    "reversible": manifest.reversible(),
                    "safety": rollback_safety_wire(manifest.safety()),
                })
            })
            .collect()
    });
    canonical_report(&serde_json::json!({
        "base": base.map(migration_id_text),
        "branch": migration_id_text(heads[1]),
        "entries": report_entries(report)?,
        "environments": environments,
        "format": "typebridge.migration-rebase-report/v1",
        "migrations": migrations,
        "onto": migration_id_text(heads[0]),
        "opaque_transplants": rebase.map_or_else(
            || serde_json::json!([]),
            |rebase| opaque_transplants_json(rebase.opaque_transplants())
        ),
        "reaches_workspace": rebase.map(|rebase| rebase.reaches_workspace()),
        "removed": rebase.map_or_else(Vec::new, |rebase| ids(rebase.removed())),
        "skipped": rebase.map_or_else(Vec::new, |rebase| ids(rebase.skipped())),
        "status": if rebase.is_some() { "rebased" } else { "refused" },
    }))
}

fn run_migration_rebase(
    workspace: &TypeBridgeWorkspace,
    onto: &str,
    branch: Option<&str>,
    environments: &[String],
    accepted_drops: &[String],
    output: ReportOutput,
) -> Result<(), String> {
    use type_bridge_workspace::MigrationRebaseOutcome;

    let onto = parse_migration_id(onto, "rebase onto")?;
    let branch = branch
        .map(|branch| parse_migration_id(branch, "rebase branch"))
        .transpose()?;
    let environments = environments.iter().collect::<BTreeSet<_>>();
    for name in &environments {
        if workspace.config().environment(name).is_none() {
            return Err(format!(
                "unknown environment {name:?}; rebase checks exact workspace environments"
            ));
        }
    }
    let directory = workspace.open_migration_directory().map_err(display)?;
    // Refuse a wrong head offline, before any connection.
    let graph = workspace
        .discover_migrations_in(&directory)
        .map_err(display_workspace)?;
    type_bridge_schema_migration::select_rebase_branch(&graph, &onto, branch.as_ref())
        .map_err(display_diagnostic)?;
    // Each environment's ledger is read, as verify reads it, before any file
    // is written; the rebase refuses if one holds a branch migration.
    let runtime = tokio::runtime::Runtime::new()
        .map_err(|error| format!("cannot start the async runtime: {error}"))?;
    let mut applied = Vec::new();
    for name in &environments {
        let set = runtime.block_on(read_environment_applied(workspace, &directory, name))?;
        applied.push((name.as_str(), set));
    }
    let applied = applied
        .iter()
        .map(|(name, set)| (*name, set))
        .collect::<Vec<_>>();
    let outcome = workspace
        .migration_rebase_in(
            &directory,
            &onto,
            branch.as_ref(),
            &applied,
            &accepted_drops.iter().cloned().collect(),
        )
        .map_err(display_workspace)?;
    let names = environments
        .iter()
        .map(|name| name.as_str())
        .collect::<Vec<_>>();
    let (heads, base, report, rebase) = match &outcome {
        MigrationRebaseOutcome::Rebased(rebase) => (
            [rebase.onto(), rebase.branch()],
            rebase.base(),
            rebase.report(),
            Some(rebase),
        ),
        MigrationRebaseOutcome::Refused {
            heads,
            base,
            report,
        } => ([&heads[0], &heads[1]], base, report.as_ref(), None),
    };
    let base = match base {
        type_bridge_schema_migration::MigrationMergeBase::Genesis => None,
        type_bridge_schema_migration::MigrationMergeBase::Migration(id) => Some(id),
    };
    match output {
        ReportOutput::Text => {
            println!(
                "{} {} onto {}; base {}\nchecked environments: {}",
                if rebase.is_some() {
                    "rebased"
                } else {
                    "refused to rebase"
                },
                migration_id_text(heads[1]),
                migration_id_text(heads[0]),
                base.map_or_else(|| "genesis".to_owned(), migration_id_text),
                names.join(", "),
            );
            if let Some(rebase) = rebase {
                for rebased in rebase.migrations() {
                    let manifest = rebased.migration().manifest();
                    let path = directory
                        .display_path()
                        .join(rebased.migration().file_name());
                    println!(
                        "wrote {}\n  replaces: {}\n  parent: {}\n  safety: {:?}\n  reversible: {}\n  preview: {}",
                        path.display(),
                        migration_id_text(rebased.replaces()),
                        migration_id_text(&manifest.parents()[0]),
                        manifest.safety(),
                        manifest.reversible(),
                        path.with_file_name(rebased.migration().preview_file_name())
                            .display(),
                    );
                }
                for skipped in rebase.skipped() {
                    println!(
                        "skipped {}: no step is left to replay",
                        migration_id_text(skipped)
                    );
                }
                println!(
                    "removed {}",
                    rebase
                        .removed()
                        .iter()
                        .map(migration_id_text)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                print_opaque_transplants(rebase.opaque_transplants());
            }
            print_merge_report(report);
            if rebase.is_some_and(|rebase| !rebase.reaches_workspace()) {
                println!(
                    "note: the rebased head differs from the workspace schema; author the rest \
                     with `type-bridge migration make`"
                );
            }
        }
        ReportOutput::Json => println!(
            "{}",
            rebase_report_json(
                heads,
                base,
                report,
                rebase.map(|rebase| rebase.as_ref()),
                &names
            )?
        ),
    }
    match outcome {
        MigrationRebaseOutcome::Rebased(_) => Ok(()),
        MigrationRebaseOutcome::Refused { report, .. } => Err(format!(
            "{}\n  hint: keep each dropped, undecided or unresolved change in the Split-YAML (or resolve it with another value), or drop it on purpose with `--accept-drop <key>`, and rerun",
            type_bridge_schema_migration::MigrationMergeError::Refused(report)
        )),
    }
}

/// Read the migrations one environment holds (applied, or named by an open
/// plan) as `verify` reads its ledger: read-only, with no lease and no
/// database created. A missing journal has recorded nothing.
async fn read_environment_applied(
    workspace: &TypeBridgeWorkspace,
    directory: &type_bridge_workspace::MigrationDirectoryAuthority,
    name: &str,
) -> Result<BTreeSet<type_bridge_contract::migration::MigrationId>, String> {
    let config = workspace.config();
    let environment = config
        .environment(name)
        .ok_or_else(|| format!("unknown environment {name:?}"))?;
    type_bridge_schema_migration_typedb::require_supported_migration_profile(
        config.semantic_profile(),
    )
    .map_err(display)?;
    environment
        .requirements()
        .ensure_supported_by(&execution_capability_vocabulary().map_err(display)?)
        .map_err(display)?;
    let (managed, journal, journal_name) =
        connect_environment_pair(workspace, name, environment).await?;
    let exists = journal.database_exists().await.map_err(|error| {
        sanitize_connected_orm_error(
            format!("cannot check database {journal_name:?}"),
            "typedb_database_exists_failed",
            error,
        )
    })?;
    if !exists {
        return Ok(BTreeSet::new());
    }
    environment_runner(workspace, directory, managed, journal)?
        .held_read_only_in(directory.directory())
        .await
        .map_err(|error| format!("environment {name:?}: {error}"))
}

fn run_migration_unbundle(workspace: &TypeBridgeWorkspace, bundle: &Path) -> Result<(), String> {
    use std::io::Read as _;

    let limit = type_bridge_schema_migration::MAX_MIGRATION_HISTORY_BUNDLE_BYTES;
    let mut bytes = Vec::new();
    fs::File::open(bundle)
        .and_then(|file| {
            file.take(u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1))
                .read_to_end(&mut bytes)
        })
        .map_err(|error| format!("cannot read {}: {error}", bundle.display()))?;
    if bytes.len() > limit {
        return Err(format!(
            "{} exceeds the history bundle ceiling",
            bundle.display()
        ));
    }
    let directory = workspace.ensure_migration_directory().map_err(display)?;
    let written = workspace
        .migration_unbundle_in(&directory, &bytes)
        .map_err(display_workspace)?;
    println!(
        "wrote {} migration(s) into {}",
        written.len(),
        directory.display_path().display()
    );
    for id in &written {
        println!("  {}", migration_id_text(id));
    }
    Ok(())
}

fn run_migration_rollback(
    workspace: &TypeBridgeWorkspace,
    environment: &str,
    removals: &[String],
    approvals: &[String],
    execute: bool,
    output: ReportOutput,
) -> Result<(), String> {
    if workspace.config().environment(environment).is_none() {
        return Err(format!(
            "unknown environment {environment:?}; rollback requires an exact workspace environment binding"
        ));
    }
    let directory = workspace.open_migration_directory().map_err(display)?;
    let graph = workspace
        .discover_migrations_in(&directory)
        .map_err(display_workspace)?;
    let removals = parse_migration_ids(&graph, removals, "rollback removal")?;
    let _ = bind_rollback_approvals(&graph, approvals)?;
    let applied = graph.rollback_preview_basis(&removals).map_err(display)?;
    let lowering =
        type_bridge_schema_migration::SchemaLoweringBinding::for_context(workspace.delta_context())
            .map_err(display)?;
    let plan = type_bridge_schema_migration::build_verified_migration_rollback_preview(
        &graph,
        &applied,
        &removals,
        workspace.delta_context(),
        &lowering,
    )
    .map_err(display)?;
    render_rollback_preview(environment, &plan, execute, output)?;
    if !execute {
        return Ok(());
    }
    run_connected(
        workspace,
        environment,
        ConnectedAction::Rollback {
            removals,
            approvals: approvals.to_vec(),
        },
    )
}

fn render_rollback_preview(
    environment: &str,
    plan: &type_bridge_schema_migration::VerifiedMigrationRollbackPlan,
    execute: bool,
    output: ReportOutput,
) -> Result<(), String> {
    let order = plan
        .rollbacks()
        .iter()
        .map(|rollback| {
            format!(
                "{}/{}",
                rollback.manifest().id().app_label().as_str(),
                rollback.manifest().id().name().as_str()
            )
        })
        .collect::<Vec<_>>();
    let target = plan
        .remaining_applied()
        .iter()
        .map(|id| format!("{}/{}", id.app_label().as_str(), id.name().as_str()))
        .collect::<Vec<_>>();
    let safety = plan
        .rollbacks()
        .iter()
        .map(|rollback| rollback_safety_wire(rollback.rollback_safety()).to_owned())
        .collect::<Vec<_>>();
    let plan_identity = plan
        .rollbacks()
        .iter()
        .map(|rollback| rollback.digest().to_hex())
        .collect::<Vec<_>>()
        .join(":");
    let reverse_backfills = plan
        .rollbacks()
        .iter()
        .map(|rollback| rollback.backfills().len())
        .sum::<usize>();
    match output {
        ReportOutput::Text => println!(
            "rollback preview\n  environment: {environment}\n  basis: committed-history\n  plan identity: {plan_identity}\n  order: {}\n  target applied: {}\n  safety: {}\n  reverse backfills: {reverse_backfills}\n  execution requested: {execute}",
            order.join(", "),
            target.join(", "),
            safety.join(", "),
        ),
        ReportOutput::Json => {
            let strings = |values: &[String]| {
                values
                    .iter()
                    .map(|value| format!("\"{value}\""))
                    .collect::<Vec<_>>()
                    .join(",")
            };
            println!(
                "{{\"basis\":\"committed-history\",\"environment\":\"{environment}\",\"execute\":{execute},\"format\":\"typebridge.migration-rollback-preview/v1\",\"order\":[{}],\"plan_identity\":\"{plan_identity}\",\"reverse_backfills\":{reverse_backfills},\"safety\":[{}],\"target_applied\":[{}]}}",
                strings(&order),
                strings(&safety),
                strings(&target),
            );
        }
    }
    Ok(())
}

fn rollback_safety_wire(safety: type_bridge_schema::SafetyClass) -> &'static str {
    match safety {
        type_bridge_schema::SafetyClass::FormalOnly => "formal_only",
        type_bridge_schema::SafetyClass::SchemaMetadata => "schema_metadata",
        type_bridge_schema::SafetyClass::Additive => "additive",
        type_bridge_schema::SafetyClass::Conditional => "conditional",
        type_bridge_schema::SafetyClass::BackfillRequired => "backfill_required",
        type_bridge_schema::SafetyClass::Destructive => "destructive",
        type_bridge_schema::SafetyClass::Opaque => "opaque",
        type_bridge_schema::SafetyClass::Unsupported => "unsupported",
    }
}

fn load_workspace(manifest: &PathBuf) -> Result<TypeBridgeWorkspace, String> {
    let manifest = fs::canonicalize(manifest)
        .map_err(|error| format!("cannot resolve {}: {error}", manifest.display()))?;
    let root = manifest
        .parent()
        .ok_or_else(|| "workspace manifest has no parent directory".to_owned())?;
    let file_name = manifest
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "workspace manifest has no UTF-8 file name".to_owned())?;
    let root = WorkspaceRoot::new(root).map_err(display)?;
    let source = WorkspaceDirectoryAuthority::open(root.clone()).map_err(display)?;
    let origin = ConfigOrigin::new(root, file_name, "type-bridge cli").map_err(display)?;
    // Read at most the canonical document ceiling plus one byte: an
    // oversized manifest fails with a stable message before its full
    // content is ever allocated.
    let limit = type_bridge_contract::limits::MAX_CANONICAL_BYTES;
    let captured = source
        .capture_relative_file(Path::new(file_name), limit)
        .map_err(|error| format!("cannot read {}: {error}", manifest.display()))?;
    let bytes = captured.bytes();
    if bytes.len() > limit {
        return Err(format!(
            "{} exceeds the 16 MiB manifest ceiling",
            manifest.display()
        ));
    }
    let located = TypeBridgeConfigSpec::from_yaml_bytes(bytes, origin).map_err(display)?;

    let available = execution_capability_vocabulary().map_err(display)?;
    let secrets = DeferSecrets;
    let extensions = NoExtensions;
    let services = TypeBridgeWorkspaceServices::new(&source, &secrets, &extensions, &available);
    // Services borrow locally, so the workspace is constructed in this scope.
    TypeBridgeWorkspace::from_located_config(located, &services).map_err(display_workspace)
}

fn display_schema_diagnostics(
    diagnostics: type_bridge_contract::schema::SchemaDiagnostics,
) -> String {
    diagnostics
        .iter()
        .map(|entry| {
            let message = entry.diagnostic().to_string();
            let mut rendered = match entry.primary() {
                Some(span) => format!(
                    "{}:{}:{}: {message}",
                    span.document().as_str(),
                    span.line(),
                    span.column()
                ),
                None => message,
            };
            for related in entry.related() {
                let span = related.span();
                rendered.push_str(&format!(
                    "\n  {}:{}:{}: {}",
                    span.document().as_str(),
                    span.line(),
                    span.column(),
                    related.message()
                ));
            }
            rendered
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn display(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// Render an offline workspace failure with its diagnostic's `hint`.
///
/// History refusals such as `migration_history_profile_upgrade_required`
/// carry the command that resolves them as a `hint` detail, which the plain
/// `Display` projection omits.
fn display_workspace(error: TypeBridgeWorkspaceError) -> String {
    if let TypeBridgeWorkspaceError::Schema(diagnostics) = error {
        return display_schema_diagnostics(diagnostics);
    }
    match error.contract() {
        Some(diagnostic) => with_hint(error.to_string(), diagnostic),
        None => error.to_string(),
    }
}

/// Render an offline contract diagnostic with its `leftover` and `hint`
/// details.
fn display_diagnostic(diagnostic: Diagnostic) -> String {
    with_hint(diagnostic.to_string(), &diagnostic)
}

fn with_hint(mut rendered: String, diagnostic: &Diagnostic) -> String {
    if let Some(DiagnosticDetailValue::TextList(files)) = diagnostic.details().get("leftover") {
        for file in files {
            rendered.push_str(&format!("\n  leftover: {file}"));
        }
    }
    if let Some(DiagnosticDetailValue::Text(hint)) = diagnostic.details().get("hint") {
        rendered.push_str(&format!("\n  hint: {hint}"));
    }
    rendered
}

/// Render one secure lifecycle failure after credentials have been resolved.
///
/// Provider errors are allowed to echo request metadata, including
/// credentials. Retain only the runtime's structurally credential-safe
/// TLS/version projection; every other error collapses to an operation code
/// and drops its source.
fn sanitize_connected_error(
    context: String,
    code: &'static str,
    error: type_bridge_orm::SecureConnectError,
) -> String {
    match error.credential_safe_diagnostic() {
        Some(diagnostic) => format!("{context}: {diagnostic}"),
        None => format!("{context} [{code}]; inspect provider logs"),
    }
}

/// Render a database operation failure after credentials have been resolved.
///
/// Unlike secure connection errors, ordinary ORM errors have no closed safe
/// projection and may contain provider-controlled request metadata.
fn sanitize_connected_orm_error(
    context: String,
    code: &'static str,
    _error: type_bridge_orm::OrmError,
) -> String {
    format!("{context} [{code}]; inspect provider logs")
}

/// Schema export happens after credentials have been resolved, so no raw ORM
/// error or source chain may cross the CLI boundary.
fn sanitize_migration_execution_outcome(
    context: &str,
    outcome: type_bridge_schema_migration::MigrationExecutionOutcome,
) -> String {
    use type_bridge_schema_migration::{
        MigrationExecutionOutcome as Outcome, MigrationExecutionPosition as Position,
    };

    let render_position = |position| match position {
        Position::TransactionGroup(ordinal) => format!("transaction group {ordinal}"),
        Position::BackfillStep(ordinal) => format!("backfill step {ordinal}"),
        Position::ManifestCheckpoint => "manifest checkpoint".to_owned(),
    };
    match outcome {
        Outcome::Applied { .. } => format!("{context}: applied"),
        Outcome::RetrySafe {
            migration_id,
            position,
            diagnostic,
        } => format!(
            "{context}: retry-safe at {}/{} ({position}): {diagnostic}",
            migration_id.app_label().as_str(),
            migration_id.name().as_str(),
            position = render_position(position),
        ),
        Outcome::RequiresExplicitRecovery {
            migration_id,
            position,
            diagnostic,
        } => format!(
            "{context}: explicit recovery required at {}/{} ({position}): {diagnostic}",
            migration_id.app_label().as_str(),
            migration_id.name().as_str(),
            position = render_position(position),
        ),
    }
}

fn sanitize_migration_rollback_outcome(
    outcome: type_bridge_schema_migration::MigrationRollbackOutcome,
) -> String {
    use type_bridge_schema_migration::MigrationRollbackOutcome as Outcome;
    match outcome {
        Outcome::RolledBack { .. } => "rollback completed".to_owned(),
        Outcome::RetrySafe {
            migration_id,
            step_ordinal,
            diagnostic,
        } => format!(
            "rollback may be retried at {}/{} step {} [{}]",
            migration_id.app_label().as_str(),
            migration_id.name().as_str(),
            step_ordinal,
            diagnostic.code().as_str(),
        ),
        Outcome::RequiresExplicitRecovery {
            migration_id,
            step_ordinal,
            diagnostic,
        } => format!(
            "rollback requires explicit recovery at {}/{} step {} [{}]",
            migration_id.app_label().as_str(),
            migration_id.name().as_str(),
            step_ordinal,
            diagnostic.code().as_str(),
        ),
    }
}

/// Generate every configured binding projection from the canonical schema.
///
/// The resolved workspace schema is projected per configured target with
/// each shipped emitter's handler and code-resource evidence — the same
/// path the codegen acceptance fixtures pin — and emitted
/// deterministically. The complete generation is prepared beneath the
/// retained workspace authority and committed as one rollback-verified batch,
/// with schema authority last; files not produced by an emitter are never
/// touched or deleted.
#[cfg(test)]
fn run_schema_generate(workspace: &TypeBridgeWorkspace) -> Result<(), String> {
    run_schema_generate_with_escapes(workspace, &mut Vec::new())
}

fn run_schema_generate_with_escapes(
    workspace: &TypeBridgeWorkspace,
    escapes: &mut Vec<type_bridge_schema::MemberEscape>,
) -> Result<(), String> {
    run_schema_generate_with(workspace, |target, resolved, authority| {
        generate_binding_package(
            target,
            resolved,
            authority,
            &workspace.config().c_symbol_prefix(),
            workspace.config().type_name_overrides(target),
            escapes,
        )
    })
}

fn generate_binding_package(
    target: type_bridge_contract::projection::BindingTarget,
    resolved: &type_bridge_schema::ResolvedSchema,
    authority: &type_bridge_schema::VerifiedSchemaAuthority,
    c_symbol_prefix: &type_bridge_contract::projection::CSymbolPrefix,
    type_names: &[type_bridge_contract::projection::TypeNameOverride],
    escapes: &mut Vec<type_bridge_schema::MemberEscape>,
) -> Result<type_bridge_schema_codegen::GeneratedPackage, String> {
    use type_bridge_contract::projection::{BindingTarget, ProjectionConfig};
    use type_bridge_schema_codegen::{CEmitter, PythonEmitter, RustEmitter, TypeScriptEmitter};

    let configure = |mut config: ProjectionConfig| -> Result<ProjectionConfig, String> {
        for item in type_names {
            config = config
                .with_type_name_override(item.type_id().clone(), item.name().as_str())
                .map_err(display)?;
        }
        Ok(config)
    };

    match target {
        BindingTarget::Python => {
            let emitter = PythonEmitter::new();
            let handlers = emitter.generator_handlers_for(resolved);
            let resources = emitter.code_resources_for(resolved).map_err(display)?;
            let (projection, notices) = type_bridge_schema::project_with_member_escapes(
                resolved,
                BindingTarget::Python,
                &configure(ProjectionConfig::python())?,
                &handlers,
                &resources,
            )
            .map_err(display_schema_diagnostics)?;
            escapes.extend(notices);
            emitter.emit(&projection, authority)
        }
        BindingTarget::TypeScript => {
            let emitter = TypeScriptEmitter::new();
            let handlers = emitter.generator_handlers_for(resolved);
            let resources = emitter.code_resources_for(resolved).map_err(display)?;
            let (projection, notices) = type_bridge_schema::project_with_member_escapes(
                resolved,
                BindingTarget::TypeScript,
                &configure(ProjectionConfig::typescript())?,
                &handlers,
                &resources,
            )
            .map_err(display_schema_diagnostics)?;
            escapes.extend(notices);
            emitter.emit(&projection, authority)
        }
        BindingTarget::Rust => {
            let emitter = RustEmitter::new();
            let handlers = emitter.generator_handlers_for(resolved);
            let resources = emitter.code_resources_for(resolved).map_err(display)?;
            let (projection, notices) = type_bridge_schema::project_with_member_escapes(
                resolved,
                BindingTarget::Rust,
                &configure(ProjectionConfig::rust())?,
                &handlers,
                &resources,
            )
            .map_err(display_schema_diagnostics)?;
            escapes.extend(notices);
            emitter.emit(&projection, authority)
        }
        BindingTarget::C => {
            let emitter = CEmitter::new();
            let handlers = emitter.generator_handlers_for(resolved);
            let resources = emitter.code_resources_for(resolved).map_err(display)?;
            let config = configure(ProjectionConfig::c(c_symbol_prefix.clone()))?;
            let (projection, notices) = type_bridge_schema::project_with_member_escapes(
                resolved,
                BindingTarget::C,
                &config,
                &handlers,
                &resources,
            )
            .map_err(display_schema_diagnostics)?;
            escapes.extend(notices);
            emitter
                .emit_with_token_escapes(&projection, authority)
                .map(|(package, notices)| {
                    escapes.extend(notices);
                    package
                })
        }
        _ => {
            return Err(format!(
                "schema generation does not support binding target {}",
                target.as_str()
            ));
        }
    }
    .map_err(display)
}

fn run_schema_generate_with(
    workspace: &TypeBridgeWorkspace,
    mut generate: impl FnMut(
        type_bridge_contract::projection::BindingTarget,
        &type_bridge_schema::ResolvedSchema,
        &type_bridge_schema::VerifiedSchemaAuthority,
    ) -> Result<type_bridge_schema_codegen::GeneratedPackage, String>,
) -> Result<(), String> {
    use type_bridge_schema::{build_schema_authority, encode_schema_authority};

    let outputs = workspace.config().outputs();
    let authority_output = workspace.config().schema_authority_output();
    if outputs.is_empty() && authority_output.is_none() {
        return Err(
            "no generated outputs configured; add bindings.<target>.output or \
             artifacts.schema-authority.output to the manifest"
                .into(),
        );
    }

    let resolved = workspace.resolved_schema();
    let migration_directory = workspace.ensure_migration_directory().map_err(display)?;
    let migration_history = workspace
        .migration_history_bundle_in(&migration_directory)
        .map_err(display)?;
    let authority = build_schema_authority(
        workspace.declared_schema(),
        workspace.required_capabilities(),
        workspace.delta_context(),
    )
    .map_err(display)?;
    let authority_bytes = encode_schema_authority(&authority);

    // Finish every pure projection before mutating any output. A target-level
    // generation failure therefore cannot publish an earlier language from a
    // different semantic attempt.
    let mut packages = Vec::with_capacity(outputs.len());
    for (&target, directory) in outputs {
        let package = generate(target, resolved, &authority)?
            .with_migration_history_bundle(&migration_history)
            .map_err(display)?;
        packages.push((target, directory, package));
    }

    // Build one workspace-relative batch without touching the filesystem. The
    // workspace authority prevalidates every destination and prepares every
    // flushed same-directory temporary before it publishes in this order. The
    // final server authority is deliberately appended last.
    let workspace_root = workspace.output_root()?;
    let mut generated_files = Vec::new();
    let mut generated_packages = Vec::with_capacity(packages.len());
    for (target, directory, package) in &packages {
        let display_root = workspace_root.display_path().join(directory.as_path());
        let file_count = package.files().len();
        for (path, bytes) in package.files() {
            let relative = std::path::Path::new(path);
            validate_generated_relative_path(relative)?;
            generated_files.push((directory.as_path().join(relative), bytes.as_slice()));
        }
        generated_packages.push((*target, display_root, file_count));
    }
    let prepared_authority = authority_output
        .map(|output| {
            let path = output.as_path();
            let _file_name = path
                .file_name()
                .ok_or_else(|| "schema-authority output has no file name".to_owned())?;
            Ok::<_, String>(path.to_path_buf())
        })
        .transpose()?;

    if let Some(relative) = &prepared_authority {
        generated_files.push((relative.clone(), authority_bytes.as_slice()));
    }
    workspace_root.write_atomic_batch(
        generated_files
            .iter()
            .map(|(path, bytes)| (path.as_path(), *bytes)),
    )?;

    for (target, display_root, file_count) in generated_packages {
        println!(
            "generated {} file(s) for {} into {}",
            file_count,
            target.as_str(),
            display_root.display(),
        );
    }
    if let Some(relative) = prepared_authority {
        println!(
            "generated schema authority at {}\n  authority identity: {}",
            workspace_root.display_path().join(relative).display(),
            authority.authority_fingerprint().digest().to_hex(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod schema_generation_atomicity_tests {
    use std::collections::BTreeMap;
    use std::env;
    use std::fs::OpenOptions;
    use std::io::Write as _;

    use super::*;
    use serde_json::json;
    use sha2::{Digest as _, Sha256};
    use type_bridge_contract::codec::to_canonical_json;
    use type_bridge_contract::projection::BindingTarget;

    const ARTIFACT_OUTPUT_ENV: &str = "TYPE_BRIDGE_SDK_MODELS_ATOMIC_GENERATION_OUTPUT";
    const ARTIFACT_SOURCE_PATH: &str = "type-bridge-core/crates/cli/src/lib.rs";
    const ARTIFACT_FORMAT: &str = "typebridge.sdk-models-artifact-observation/v1";
    const MAX_ARTIFACT_BYTES: usize = 64 * 1024;

    fn publish_atomic_generation_observation(observation: serde_json::Value) {
        let Some(output) = env::var_os(ARTIFACT_OUTPUT_ENV) else {
            return;
        };
        let output = PathBuf::from(output);
        assert!(
            output.is_absolute(),
            "{ARTIFACT_OUTPUT_ENV} must be absolute"
        );
        let parent = output
            .parent()
            .expect("atomic-generation artifact path has a parent");
        let parent_metadata =
            fs::symlink_metadata(parent).expect("atomic-generation artifact parent is inspectable");
        assert!(
            parent_metadata.is_dir() && !parent_metadata.file_type().is_symlink(),
            "atomic-generation artifact parent must be a real directory"
        );
        let source = include_bytes!("lib.rs");
        let artifact = json!({
            "format": ARTIFACT_FORMAT,
            "semantic_profile": "typedb-3.13.6/v1",
            "producer": {
                "id": "type-bridge-cli.sdk-models-atomic-multibinding-artifact",
                "source": {
                    "path": ARTIFACT_SOURCE_PATH,
                    "sha256": format!("{:x}", Sha256::digest(source)),
                },
                "test_id": "schema_generation_atomicity_tests::injected_c_emitter_failure_preserves_all_four_ordered_packages",
            },
            "result": {
                "observation_ref": "atomic_multibinding_generation",
                "outcome": "passed",
                "proof_kind": "artifact",
                "observation": observation,
            },
        });
        let mut bytes =
            to_canonical_json(&artifact).expect("atomic-generation artifact encodes canonically");
        bytes.push(b'\n');
        assert!(
            bytes.len() <= MAX_ARTIFACT_BYTES,
            "atomic-generation artifact exceeds {MAX_ARTIFACT_BYTES} bytes"
        );
        let mut destination = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&output)
            .expect("atomic-generation artifact destination must be new");
        if let Err(error) = destination
            .write_all(&bytes)
            .and_then(|()| destination.sync_all())
        {
            drop(destination);
            let _ = fs::remove_file(&output);
            panic!("atomic-generation artifact publication failed: {error}");
        }
    }

    fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        let mut directories = vec![root.to_path_buf()];
        while let Some(directory) = directories.pop() {
            for entry in fs::read_dir(&directory).expect("generated directory reads") {
                let path = entry.expect("generated entry reads").path();
                if path.is_dir() {
                    directories.push(path);
                } else {
                    files.insert(
                        path.strip_prefix(root)
                            .expect("generated path is beneath its root")
                            .to_path_buf(),
                        fs::read(path).expect("generated file reads"),
                    );
                }
            }
        }
        files
    }

    fn write_workspace(root: &Path, source: &str) -> PathBuf {
        fs::create_dir_all(root.join("schema/fragments")).expect("schema directory creates");
        fs::create_dir_all(root.join("migrations/v2")).expect("migration directory creates");
        fs::write(
            root.join("typebridge.yaml"),
            "format: typebridge.workspace/v1\n\
             schema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: ordered-atomic\n\
             compatibility:\n  semantic-profile: typedb-3.13.6/v1\n\
             migrations:\n  directory: migrations/v2\n  app-label: ordered_atomic\n\
             bindings:\n  python:\n    output: generated/python\n  typescript:\n    output: generated/typescript\n  rust:\n    output: generated/rust\n  c:\n    output: generated/c\n\
             artifacts:\n  schema-authority:\n    output: generated/schema-authority.json\n",
        )
        .expect("manifest writes");
        fs::write(
            root.join("schema/schema.yaml"),
            "format: typebridge.schema-set/v1\nsources: [fragments/*.yaml]\n",
        )
        .expect("schema set writes");
        fs::write(root.join("schema/fragments/model.yaml"), source).expect("schema writes");
        root.join("typebridge.yaml")
    }

    #[test]
    fn workspace_type_names_resolve_collisions_in_generated_packages() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let manifest = write_workspace(
            root,
            "format: typebridge.schema/v2\nattributes:\n  powertrain_ref: { value: string }\nentities:\n  Powertrain:\n    owns:\n      powertrain_ref: { card: 1 }\n",
        );
        let workspace = load_workspace(&manifest).unwrap();
        assert!(run_schema_generate(&workspace).is_err());
        let original = fs::read_to_string(&manifest).unwrap();
        let mut configured = original;
        for target in ["python", "typescript", "rust", "c"] {
            let output = format!("output: generated/{target}");
            configured = configured.replace(&output, &format!("{output}\n    type-names:\n      attribute:\n        powertrain_ref: PowertrainReferenceValue"));
        }
        fs::write(&manifest, configured).unwrap();
        let workspace = load_workspace(&manifest).unwrap();
        run_schema_generate(&workspace).unwrap();
        let models = fs::read_to_string(root.join("generated/typescript/src/models.ts")).unwrap();
        assert!(models.contains("PowertrainReferenceValue"));
        assert!(models.contains("powertrain_ref"));
        let first = snapshot(&root.join("generated"));
        run_schema_generate(&workspace).unwrap();
        assert_eq!(first, snapshot(&root.join("generated")));
    }

    #[test]
    fn injected_c_emitter_failure_preserves_all_four_ordered_packages() {
        let directory = tempfile::tempdir().expect("workspace directory");
        let root = directory.path();
        let manifest = write_workspace(
            root,
            "format: typebridge.schema/v2\n\
             attributes:\n  identifier: { value: string }\n  tag: { value: string }\n\
             entities:\n  person:\n    owns:\n      identifier: { key: true }\n      tag: { card: { min: 0, max: 3 }, ordered: true, distinct: true }\n\
             relations:\n  group:\n    relates:\n      member: { card: { min: 0, max: 3 }, ordered: true, distinct: true }\n\
             plays:\n  person:\n    group:\n      member: { card: { min: 0, max: 1 } }\n",
        );
        let accepted = load_workspace(&manifest).expect("ordered workspace loads");
        run_schema_generate(&accepted).expect("ordered packages generate");

        let accepted_trees = ["python", "typescript", "rust", "c"]
            .map(|target| (target, snapshot(&root.join("generated").join(target))));
        let expected_history = accepted
            .migration_history_bundle_bytes()
            .expect("canonical migration history bundle");
        for (target, tree) in &accepted_trees {
            assert_eq!(
                tree.get(std::path::Path::new(
                    type_bridge_schema_codegen::MIGRATION_HISTORY_BUNDLE_RESOURCE,
                )),
                Some(&expected_history),
                "{target} package must embed the byte-identical canonical history bundle",
            );
        }
        let accepted_authority =
            fs::read(root.join("generated/schema-authority.json")).expect("authority reads");

        run_schema_generate(&accepted).expect("identical ordered packages regenerate");
        for (target, accepted_tree) in &accepted_trees {
            assert_eq!(
                &snapshot(&root.join("generated").join(target)),
                accepted_tree,
                "{target} destination changed after deterministic regeneration",
            );
        }
        assert_eq!(
            fs::read(root.join("generated/schema-authority.json")).expect("authority rereads"),
            accepted_authority,
            "schema authority changed after deterministic regeneration",
        );

        fs::write(
            root.join("schema/fragments/model.yaml"),
            "format: typebridge.schema/v2\n\
             attributes:\n  identifier: { value: string }\n  tag: { value: string }\n  title: { value: string }\n\
             entities:\n  person:\n    owns:\n      identifier: { key: true }\n      tag: { card: { min: 0, max: 4 }, ordered: true, distinct: true }\n      title: { card: 1 }\n\
             relations:\n  group:\n    relates:\n      member: { card: { min: 0, max: 4 }, ordered: true, distinct: true }\n\
             plays:\n  person:\n    group:\n      member: { card: { min: 0, max: 1 } }\n",
        )
        .expect("changed schema writes");
        let changed = load_workspace(&manifest).expect("changed ordered workspace loads");
        let mut attempted = Vec::new();
        let error = run_schema_generate_with(&changed, |target, resolved, authority| {
            attempted.push(target);
            if target == BindingTarget::C {
                return Err("injected C emitter failure".to_owned());
            }
            generate_binding_package(
                target,
                resolved,
                authority,
                &changed.config().c_symbol_prefix(),
                changed.config().type_name_overrides(target),
                &mut Vec::new(),
            )
        })
        .expect_err("injected C emitter failure rejects the transaction");
        assert_eq!(error, "injected C emitter failure");
        assert_eq!(
            attempted,
            vec![
                BindingTarget::Python,
                BindingTarget::TypeScript,
                BindingTarget::Rust,
                BindingTarget::C,
            ],
            "the injected failure did not occur after the three earlier packages prepared",
        );

        for (target, accepted_tree) in &accepted_trees {
            assert_eq!(
                snapshot(&root.join("generated").join(target)),
                *accepted_tree,
                "{target} destination changed after the injected C emitter failure",
            );
        }
        assert_eq!(
            fs::read(root.join("generated/schema-authority.json")).expect("authority rereads"),
            accepted_authority,
            "schema authority changed after the injected C emitter failure",
        );

        publish_atomic_generation_observation(json!({
            "targets": ["python", "typescript", "rust", "c"],
            "common_authority_identity": {
                "schema_source_equal": true,
                "semantic_profile": "typedb-3.13.6/v1",
                "semantic_fingerprint_equal": true,
                "resource_ledger_equal": true,
            },
            "package_identities_distinct": true,
            "generated_sidecars": [],
            "no_sidecar_runtime_dependency": true,
            "deterministic_rerun": {
                "byte_identical": true,
                "published_targets": accepted_trees.len(),
            },
            "injected_failure": {
                "failed_target": "c",
                "published_targets": 0,
                "previous_outputs_unchanged": true,
                "staging_artifacts_remaining": 0,
            },
        }));
    }
}

/// Export canonical declared bytes for explicitly low-level tooling.
fn run_schema_export_declared(
    workspace: &TypeBridgeWorkspace,
    output: &Path,
) -> Result<(), String> {
    use type_bridge_contract::schema::encode_declared_schema;

    validate_declared_output_path(output)?;
    let root = workspace.output_root()?;
    let parent = root.open_beneath(output.parent().unwrap_or_else(|| std::path::Path::new("")))?;
    let file_name = output
        .file_name()
        .ok_or_else(|| "declared-schema output has no file name".to_owned())?;
    let destination = parent.display_path().join(file_name);
    let bytes = encode_declared_schema(workspace.declared_schema()).map_err(display)?;
    parent.write_atomic(file_name, &bytes)?;
    println!(
        "wrote canonical declared schema to {}\n  declared identity: {}",
        destination.display(),
        workspace
            .declared_schema()
            .declared_identity_fingerprint()
            .as_fingerprint()
            .digest()
            .to_hex(),
    );
    Ok(())
}

fn validate_declared_output_path(output: &Path) -> Result<(), String> {
    let Some(portable) = output.to_str() else {
        return Err("declared-schema output must be valid UTF-8".into());
    };
    let invalid_spelling = portable.is_empty()
        || portable.contains(['\\', ':', '\0'])
        || portable.bytes().any(|byte| byte.is_ascii_control())
        || portable
            .split('/')
            .any(|segment| segment.is_empty() || matches!(segment, "." | ".."));
    let invalid_components = output.is_absolute()
        || output
            .components()
            .any(|component| !matches!(component, Component::Normal(_)));
    if invalid_spelling || invalid_components {
        return Err("declared-schema output must be a confined portable workspace path".into());
    }
    if output.extension().and_then(|extension| extension.to_str()) != Some("json") {
        return Err("declared-schema output must end in lowercase .json".into());
    }
    Ok(())
}

fn validate_generated_relative_path(path: &std::path::Path) -> Result<(), String> {
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(format!(
            "generated output path {:?} is not a confined relative file",
            path
        ));
    }
    Ok(())
}

enum ConnectedAction {
    Apply {
        approvals: Vec<String>,
    },
    Verify,
    AbandonPlan,
    Rollback {
        removals: BTreeSet<type_bridge_contract::migration::MigrationId>,
        approvals: Vec<String>,
    },
    UpgradeProfile {
        to: String,
        name: Option<String>,
    },
}

fn secure_connect_options(
    environment: &WorkspaceEnvironment,
) -> type_bridge_orm::SecureConnectOptions {
    let tls_mode = match environment.transport_policy() {
        WorkspaceTransportPolicy::Disabled => type_bridge_orm::TlsMode::Disabled,
        WorkspaceTransportPolicy::NativeRoots => type_bridge_orm::TlsMode::NativeRoots,
        WorkspaceTransportPolicy::CustomRootCa(root_ca) => {
            type_bridge_orm::TlsMode::CustomRootCa(root_ca.as_path().to_path_buf())
        }
    };
    let mut options = {
        let mut options = type_bridge_orm::SecureConnectOptions::default();
        options.tls_mode = tls_mode;
        options
    };
    if let Some(port) = environment.http_port() {
        options.http_port = port;
    }
    options
}

fn preflight_secure_connect_options(
    workspace: &TypeBridgeWorkspace,
    environment_name: &str,
) -> Result<type_bridge_orm::PreparedSecureConnectOptions, String> {
    let environment = workspace
        .config()
        .environment(environment_name)
        .ok_or_else(|| {
            format!("environment {environment_name:?} is not owned by this workspace")
        })?;
    let options = secure_connect_options(environment);
    match workspace
        .capture_environment_custom_root_ca(environment_name)
        .map_err(display)?
    {
        Some(bytes) => options
            .prepare_transport_from_captured_custom_root(bytes)
            .map_err(display),
        None => options.prepare_transport().map_err(display),
    }
}

fn run_connected(
    workspace: &TypeBridgeWorkspace,
    environment: &str,
    action: ConnectedAction,
) -> Result<(), String> {
    let runtime = tokio::runtime::Runtime::new()
        .map_err(|error| format!("cannot start the async runtime: {error}"))?;
    runtime.block_on(run_connected_async(workspace, environment, action))
}

async fn run_connected_async(
    workspace: &TypeBridgeWorkspace,
    environment_name: &str,
    action: ConnectedAction,
) -> Result<(), String> {
    let config = workspace.config();
    let Some(environment) = config.environment(environment_name) else {
        let known = config
            .environments()
            .keys()
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "unknown environment {environment_name:?}; the manifest declares: [{known}]"
        ));
    };
    if matches!(
        &action,
        ConnectedAction::Apply { .. }
            | ConnectedAction::Rollback { .. }
            | ConnectedAction::UpgradeProfile { .. }
            | ConnectedAction::AbandonPlan
    ) && !environment.migrate()
    {
        return Err(format!(
            "environment {environment_name:?} is not opted into migration \
            application; set `migrate: true` in the manifest to allow it"
        ));
    }
    // Only the profiles paired with an exact server run connected migrations;
    // the provider rechecks the negotiated server against this pair.
    type_bridge_schema_migration_typedb::require_supported_migration_profile(
        config.semantic_profile(),
    )
    .map_err(display)?;
    environment
        .requirements()
        .ensure_supported_by(&execution_capability_vocabulary().map_err(display)?)
        .map_err(display)?;
    if let ConnectedAction::UpgradeProfile { to, .. } = &action {
        require_profile_upgrade_target(config.semantic_profile(), to)?;
    }

    let migration_directory = workspace.open_migration_directory().map_err(display)?;
    // Ordinary connected operations reject an incomplete adoption pair before
    // credentials, network I/O, or database creation. Adoption itself is the
    // sole recovery path permitted to observe and complete an exact orphan.
    // A profile upgrade discovers the older-profile history ordinary
    // discovery refuses, and publishes its bridge offline before connecting.
    let ordinary_graph = match &action {
        ConnectedAction::Apply { .. }
        | ConnectedAction::Rollback { .. }
        | ConnectedAction::AbandonPlan
        | ConnectedAction::Verify => Some(
            workspace
                .discover_migrations_in(&migration_directory)
                .map_err(display_workspace)?,
        ),
        ConnectedAction::UpgradeProfile { .. } => None,
    };
    // Apply and verify target the sole head: refuse two heads offline, with
    // the hint naming merge and rebase, before any database is created.
    if let (ConnectedAction::Apply { .. } | ConnectedAction::Verify, Some(graph)) =
        (&action, &ordinary_graph)
    {
        graph.default_head().map_err(display_diagnostic)?;
    }
    let profile_bridge = match &action {
        ConnectedAction::UpgradeProfile { name, .. } => Some(publish_profile_upgrade_bridge(
            workspace,
            &migration_directory,
            name.as_deref(),
        )?),
        ConnectedAction::Apply { .. }
        | ConnectedAction::Rollback { .. }
        | ConnectedAction::AbandonPlan
        | ConnectedAction::Verify => None,
    };
    // Approval syntax, membership, safety, and digest binding are local
    // authority checks. Resolve them before credentials, network I/O, or
    // database creation; the runner re-discovers and rechecks the bound
    // manifest at execution time.
    let prepared_approvals = match &action {
        ConnectedAction::Apply { approvals } => Some(bind_approvals(
            ordinary_graph
                .as_ref()
                .ok_or_else(|| "internal apply history was not retained".to_owned())?,
            approvals,
        )?),
        ConnectedAction::Rollback { approvals, .. } => Some(bind_rollback_approvals(
            ordinary_graph
                .as_ref()
                .ok_or_else(|| "internal rollback history was not retained".to_owned())?,
            approvals,
        )?),
        ConnectedAction::AbandonPlan
        | ConnectedAction::Verify
        | ConnectedAction::UpgradeProfile { .. } => None,
    };

    // `verify` is observational: it must never create the managed or
    // journal database (a typoed environment name would otherwise
    // materialize two databases). `adopt` requires the migrated v1 managed
    // database to already exist — bootstrapping an empty one would
    // guarantee a broken adoption — while its journal companion is new by
    // definition. Only migration-gated actions may bootstrap anything.
    let managed_requires_existing = match &action {
        ConnectedAction::AbandonPlan => {
            Some("`migration abandon-plan` requires an existing managed database")
        }
        ConnectedAction::Verify => Some(
            "`migration verify` is read-only and never creates databases \
             — apply migrations to this environment first",
        ),
        ConnectedAction::UpgradeProfile { .. } => Some(
            "`migration upgrade-profile` requires the database moved to the new TypeDB server \
             to already exist",
        ),
        ConnectedAction::Apply { .. } | ConnectedAction::Rollback { .. } => None,
    };
    // The upgrade records into the ledger moved with the managed database; an
    // empty journal could never stand at the bridge parent.
    let journal_requires_existing = match &action {
        ConnectedAction::AbandonPlan => {
            Some("`migration abandon-plan` requires an existing journal database")
        }
        ConnectedAction::Verify => {
            Some("`migration verify` is read-only and never creates databases")
        }
        ConnectedAction::UpgradeProfile { .. } => Some(
            "`migration upgrade-profile` requires the migration journal moved with the \
             managed database",
        ),
        ConnectedAction::Apply { .. } | ConnectedAction::Rollback { .. } => None,
    };
    let (managed, journal, journal_name) =
        connect_environment_pair(workspace, environment_name, environment).await?;

    if let Some(reason) = managed_requires_existing {
        let exists = managed.database_exists().await.map_err(|error| {
            sanitize_connected_orm_error(
                format!("cannot check database {:?}", environment.database()),
                "typedb_database_exists_failed",
                error,
            )
        })?;
        if !exists {
            return Err(format!(
                "database {:?} does not exist; {reason}",
                environment.database()
            ));
        }
    } else {
        managed.create_database().await.map_err(|error| {
            sanitize_connected_orm_error(
                format!("cannot ensure database {:?}", environment.database()),
                "typedb_database_ensure_failed",
                error,
            )
        })?;
    }

    if let Some(reason) = journal_requires_existing {
        let exists = journal.database_exists().await.map_err(|error| {
            sanitize_connected_orm_error(
                format!("cannot check database {journal_name:?}"),
                "typedb_database_exists_failed",
                error,
            )
        })?;
        if !exists {
            return Err(format!(
                "database {journal_name:?} does not exist; {reason}"
            ));
        }
    } else {
        journal.create_database().await.map_err(|error| {
            sanitize_connected_orm_error(
                format!("cannot ensure database {journal_name:?}"),
                "typedb_database_ensure_failed",
                error,
            )
        })?;
    }

    let runner = environment_runner(workspace, &migration_directory, managed, journal)?;
    let holder =
        type_bridge_schema_migration::LeaseHolderId::new("type-bridge-cli").map_err(display)?;
    let directory = migration_directory.directory();

    match action {
        ConnectedAction::Apply { .. } => {
            let approvals = prepared_approvals
                .as_deref()
                .ok_or_else(|| "internal apply approvals were not retained".to_owned())?;
            let outcome = runner
                .apply_in(
                    directory,
                    &type_bridge_schema_migration::MigrationApplyTarget::DefaultHead,
                    &holder,
                    approvals,
                )
                .await
                .map_err(display)?;
            match outcome {
                type_bridge_schema_migration_typedb::MigrationDirectoryApplyOutcome::UpToDate => {
                    println!("applied ledger already reaches the committed head");
                    Ok(())
                }
                type_bridge_schema_migration_typedb::MigrationDirectoryApplyOutcome::Executed(
                    type_bridge_schema_migration::MigrationExecutionOutcome::Applied { .. },
                ) => {
                    println!("applied the committed chain");
                    Ok(())
                }
                type_bridge_schema_migration_typedb::MigrationDirectoryApplyOutcome::Executed(
                    outcome,
                ) => Err(sanitize_migration_execution_outcome(
                    "apply did not complete",
                    outcome,
                )),
            }
        }
        ConnectedAction::Rollback { removals, .. } => {
            let approvals = prepared_approvals
                .as_deref()
                .ok_or_else(|| "internal rollback approvals were not retained".to_owned())?;
            match runner
                .rollback_in(directory, &removals, &holder, approvals)
                .await
                .map_err(display)?
            {
                type_bridge_schema_migration_typedb::MigrationDirectoryRollbackOutcome::UpToDate => {
                    println!("requested migrations are already absent from the applied ledger");
                    Ok(())
                }
                type_bridge_schema_migration_typedb::MigrationDirectoryRollbackOutcome::Executed(
                    type_bridge_schema_migration::MigrationRollbackOutcome::RolledBack { .. },
                ) => {
                    println!("rolled back the requested migrations");
                    Ok(())
                }
                type_bridge_schema_migration_typedb::MigrationDirectoryRollbackOutcome::Executed(
                    outcome,
                ) => Err(sanitize_migration_rollback_outcome(outcome)),
            }
        }
        ConnectedAction::AbandonPlan => {
            let abandoned = runner
                .abandon_plan_in(directory, &holder)
                .await
                .map_err(display)?;
            println!(
                "{}",
                if abandoned {
                    "abandoned the open plan; applied ledger retained"
                } else {
                    "no open execution plan"
                }
            );
            Ok(())
        }
        ConnectedAction::Verify => {
            let report = runner
                .verify_in(directory, Some(workspace.declared_schema()))
                .await
                .map_err(display)?;
            // Rolled-back records of migrations no longer in history.
            let retired = report
                .retired()
                .iter()
                .map(migration_id_text)
                .collect::<Vec<_>>();
            if report.is_clean() {
                println!(
                    "migration state is coherent\n  applied frontier: {}",
                    report
                        .applied_frontier()
                        .iter()
                        .map(|id| format!("{}/{}", id.app_label().as_str(), id.name().as_str()))
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                if !retired.is_empty() {
                    println!("  retired: {}", retired.join(", "));
                }
                Ok(())
            } else {
                if !retired.is_empty() {
                    eprintln!("retired: {}", retired.join(", "));
                }
                for finding in report.findings() {
                    eprintln!("drift: {finding:?}");
                }
                Err(format!("{} drift finding(s)", report.findings().len()))
            }
        }
        ConnectedAction::UpgradeProfile { .. } => {
            let bridge = profile_bridge
                .ok_or_else(|| "internal profile bridge was not retained".to_owned())?;
            match runner
                .upgrade_profile_in(directory, &holder)
                .await
                .map_err(display)?
            {
                type_bridge_schema_migration_typedb::MigrationDirectoryApplyOutcome::UpToDate => {
                    println!(
                        "profile bridge {} is already recorded",
                        migration_id_text(&bridge.id)
                    );
                    Ok(())
                }
                type_bridge_schema_migration_typedb::MigrationDirectoryApplyOutcome::Executed(
                    type_bridge_schema_migration::MigrationExecutionOutcome::Applied { .. },
                ) => {
                    println!(
                        "recorded profile bridge {}\n  semantic profile: {}",
                        migration_id_text(&bridge.id),
                        config.semantic_profile().as_str(),
                    );
                    Ok(())
                }
                type_bridge_schema_migration_typedb::MigrationDirectoryApplyOutcome::Executed(
                    outcome,
                ) => Err(sanitize_migration_execution_outcome(
                    "profile upgrade did not complete",
                    outcome,
                )),
            }
        }
    }
}

/// Connect an environment's managed and journal databases, gated as a
/// migration pair, without checking or creating either database.
async fn connect_environment_pair(
    workspace: &TypeBridgeWorkspace,
    environment_name: &str,
    environment: &WorkspaceEnvironment,
) -> Result<
    (
        std::sync::Arc<type_bridge_orm::Database>,
        std::sync::Arc<type_bridge_orm::Database>,
        String,
    ),
    String,
> {
    // Resolve and snapshot the complete transport policy before reading either
    // credential. Every later connect call clones this prepared handle, so no
    // custom-root path is reopened after secret resolution.
    let options = preflight_secure_connect_options(workspace, environment_name)?;
    let username = resolve_credential(environment.username())?;
    let password = resolve_credential(environment.password())?;
    let journal_name =
        type_bridge_schema_migration_typedb::derived_journal_database_name(environment.database());
    // A TypeDB connection is server-scoped: binding a database name does not
    // require that database to exist. Negotiate and gate both pair members
    // before checking or creating either database, then retain both handles
    // through migration.
    let managed = std::sync::Arc::new(
        type_bridge_orm::Database::connect_prepared_secure_with_options(
            environment.uri(),
            environment.database(),
            &username,
            &password,
            options.clone(),
        )
        .await
        .map_err(|error| {
            sanitize_connected_error(
                "cannot connect the managed database".to_owned(),
                "typedb_database_connect_failed",
                error,
            )
        })?,
    );
    let journal = std::sync::Arc::new(
        type_bridge_orm::Database::connect_prepared_secure_with_options(
            environment.uri(),
            &journal_name,
            &username,
            &password,
            options,
        )
        .await
        .map_err(|error| {
            sanitize_connected_error(
                "cannot connect the journal database".to_owned(),
                "typedb_database_connect_failed",
                error,
            )
        })?,
    );
    type_bridge_schema_migration_typedb::require_supported_migration_execution_binding(
        &managed,
        &journal,
        workspace.delta_context(),
    )
    .map_err(display)?;
    Ok((managed, journal, journal_name))
}

/// The migration runner of one connected environment pair.
fn environment_runner(
    workspace: &TypeBridgeWorkspace,
    directory: &type_bridge_workspace::MigrationDirectoryAuthority,
    managed: std::sync::Arc<type_bridge_orm::Database>,
    journal: std::sync::Arc<type_bridge_orm::Database>,
) -> Result<type_bridge_schema_migration_typedb::TypeDbMigrationRunner, String> {
    let genesis = workspace.migration_genesis_in(directory).map_err(display)?;
    let lowering =
        type_bridge_schema_migration::SchemaLoweringBinding::for_context(workspace.delta_context())
            .map_err(display)?;
    Ok(
        type_bridge_schema_migration_typedb::TypeDbMigrationRunner::new(
            managed,
            journal,
            genesis,
            workspace.delta_context().clone(),
            lowering,
            workspace.config().migration_policy().clone(),
        ),
    )
}

fn migration_id_text(id: &type_bridge_contract::migration::MigrationId) -> String {
    format!("{}/{}", id.app_label().as_str(), id.name().as_str())
}

/// Check `--to` before history discovery, file writes or credentials.
///
/// The command never edits `typebridge.yaml`: the user moves
/// `compatibility.semantic-profile` first, and `--to` repeats it so a stale
/// workspace cannot record a bridge to the wrong line.
fn require_profile_upgrade_target(
    workspace_profile: &type_bridge_contract::fingerprint::SemanticProfileId,
    to: &str,
) -> Result<(), String> {
    let target = type_bridge_contract::fingerprint::SemanticProfileId::new(to).map_err(display)?;
    type_bridge_schema_migration_typedb::require_supported_migration_profile(&target)
        .map_err(display)?;
    if &target != workspace_profile {
        let diagnostic = Diagnostic::new(
            type_bridge_contract::diagnostic::DiagnosticCategory::InvalidContract,
            type_bridge_contract::diagnostic::DiagnosticCode::new(
                "migration_upgrade_profile_target_not_workspace_profile",
            )
            .expect("static diagnostic code"),
            format!(
                "--to {} is not the workspace semantic profile {}",
                target.as_str(),
                workspace_profile.as_str()
            ),
        )
        .with_detail(
            "hint",
            format!(
                "set `compatibility.semantic-profile: {}` in the workspace manifest first",
                target.as_str()
            ),
        );
        return Err(display_diagnostic(diagnostic));
    }
    Ok(())
}

/// The profile-upgrade bridge the connected step records.
struct ProfileUpgradeBridge {
    id: type_bridge_contract::migration::MigrationId,
}

/// Author and publish the profile-upgrade bridge, or find the one present.
///
/// Discovery, authoring and publication run under the canonical authoring
/// lock, so the bridge can never continue a stale head. The bridge's
/// identity follows `migration make`: the next ordinal prefix and `name`.
/// A file created here is removed again when the published history does
/// not replay-verify. An already bridged history reuses the committed bridge
/// and repairs only its derived preview before retrying the connection.
/// TypeBridge 3.0 replays histories on a retired profile but never authors
/// their bridge: the release that still supports that TypeDB line does.
fn retired_profile_upgrade_refusal(
    from: type_bridge_schema_migration::MigrationProfile,
) -> Diagnostic {
    let diagnostic = Diagnostic::new(
        type_bridge_contract::diagnostic::DiagnosticCategory::UnsupportedCapability,
        type_bridge_contract::diagnostic::DiagnosticCode::new(
            "migration_upgrade_profile_retired_history",
        )
        .expect("static diagnostic code"),
        format!(
            "the migration history is on the retired profile {}; this release cannot bridge it",
            from.semantic_profile_id().as_str()
        ),
    );
    match from.retired_upgrade_hint() {
        Some(hint) => diagnostic.with_detail("hint", hint),
        None => diagnostic,
    }
}

fn publish_profile_upgrade_bridge(
    workspace: &TypeBridgeWorkspace,
    migration_directory: &type_bridge_workspace::MigrationDirectoryAuthority,
    name: Option<&str>,
) -> Result<ProfileUpgradeBridge, String> {
    publish_profile_upgrade_bridge_from(
        workspace,
        migration_directory,
        name,
        type_bridge_schema_migration::MigrationProfile::is_retired,
    )
}

/// [`publish_profile_upgrade_bridge`] with the profiles it refuses to bridge
/// from. With one active profile no history reaches the authoring branch, so
/// unit tests pass `|_| false` to let the retired 3.12.1 history stand in
/// for an active older profile.
fn publish_profile_upgrade_bridge_from(
    workspace: &TypeBridgeWorkspace,
    migration_directory: &type_bridge_workspace::MigrationDirectoryAuthority,
    name: Option<&str>,
    retired: fn(type_bridge_schema_migration::MigrationProfile) -> bool,
) -> Result<ProfileUpgradeBridge, String> {
    let directory = migration_directory.directory();
    let _lock = directory.try_acquire_authoring_lock().map_err(|error| {
        if error.kind() == std::io::ErrorKind::WouldBlock {
            "profile upgrade conflicts with another canonical history publisher".to_owned()
        } else {
            format!("cannot lock canonical migration publication: {error}")
        }
    })?;
    let genesis = workspace
        .migration_genesis_in(migration_directory)
        .map_err(display_workspace)?;
    let (graph, from, parent) =
        match type_bridge_schema_migration::discover_history_for_profile_upgrade_in(
            directory,
            &genesis,
            workspace.delta_context(),
        )
        .map_err(display_diagnostic)?
        {
            type_bridge_schema_migration::MigrationProfileUpgrade::Bridged { graph, bridge } => {
                let manifest = graph.manifest(&bridge).ok_or_else(|| {
                    "profile bridge is absent from its verified history".to_owned()
                })?;
                let preview = type_bridge_schema_migration::render_migration_preview(
                    manifest,
                    workspace.delta_context(),
                )
                .map_err(display)?;
                migration_directory
                    .__internal_output_directory()?
                    .write_atomic(
                        format!("{}.typeql", bridge.name().as_str()).as_ref(),
                        preview.as_bytes(),
                    )?;
                return Ok(ProfileUpgradeBridge { id: bridge });
            }
            type_bridge_schema_migration::MigrationProfileUpgrade::Pending { from, .. }
                if retired(from) =>
            {
                return Err(display_diagnostic(retired_profile_upgrade_refusal(from)));
            }
            type_bridge_schema_migration::MigrationProfileUpgrade::Pending {
                graph,
                from,
                parent,
            } => (graph, from, parent),
        };
    let base_name = match name {
        Some(name) => name.to_owned(),
        None => default_profile_bridge_name(workspace.config().semantic_profile())?,
    };
    let id = type_bridge_contract::migration::MigrationId::new(
        workspace.config().app_label().as_str(),
        type_bridge_schema_migration::allocate_migration_name(&graph, &base_name),
    )
    .map_err(display)?;
    let parent_schema = graph
        .manifest(&parent)
        .ok_or_else(|| "internal profile bridge parent is not in the history".to_owned())?
        .target_schema();
    let draft = type_bridge_schema_migration::SchemaMigrationDraft::profile_bridge(
        id.clone(),
        parent,
        from,
    )
    .map_err(display)?;
    let bridge = type_bridge_schema_migration::build_verified_manifest(
        draft,
        (parent_schema, workspace.delta_context()),
    )
    .map_err(display)?;
    let bytes = type_bridge_schema_migration::encode_verified_manifest(&bridge).map_err(display)?;
    let file_name = format!("{}.tbmigration.json", id.name().as_str());
    let preview_name = format!("{}.typeql", id.name().as_str());
    let preview =
        type_bridge_schema_migration::render_migration_preview(&bridge, workspace.delta_context())
            .map_err(display)?;
    let preview_created = publish_authority(directory, &preview_name, preview.as_bytes())?;
    let created = match publish_authority(directory, &file_name, &bytes) {
        Ok(created) => created,
        Err(error) => {
            if preview_created {
                directory
                    .remove_file(preview_name.as_ref())
                    .and_then(|()| directory.sync_all())
                    .map_err(|cleanup| {
                        format!("{error}; cannot remove newly published bridge preview: {cleanup}")
                    })?;
            }
            return Err(error);
        }
    };
    if let Err(error) = workspace.discover_migrations_in(migration_directory) {
        let primary = display_workspace(error);
        if !created {
            return Err(primary);
        }
        return Err(
            match directory
                .remove_file(file_name.as_ref())
                .and_then(|()| {
                    if preview_created {
                        directory.remove_file(preview_name.as_ref())
                    } else {
                        Ok(())
                    }
                })
                .and_then(|()| directory.sync_all())
            {
                Ok(()) => primary,
                Err(cleanup) => {
                    format!("{primary}; cannot remove newly published profile bridge: {cleanup}")
                }
            },
        );
    }
    println!(
        "wrote {}",
        migration_directory
            .display_path()
            .join(&file_name)
            .display()
    );
    Ok(ProfileUpgradeBridge { id })
}

/// `profile_upgrade_typedb_3_13_6` for `typedb-3.13.6/v1`.
fn default_profile_bridge_name(
    profile: &type_bridge_contract::fingerprint::SemanticProfileId,
) -> Result<String, String> {
    let profile = type_bridge_schema_migration::MigrationProfile::for_semantic_profile(profile)
        .ok_or_else(|| format!("{} is not a migration profile", profile.as_str()))?;
    Ok(format!(
        "profile_upgrade_typedb_{}",
        profile.provider_version().replace('.', "_")
    ))
}

fn publish_authority(
    directory: &type_bridge_schema_migration::MigrationDirectory,
    name: &str,
    bytes: &[u8],
) -> Result<bool, String> {
    use std::io::Write;
    if let Some(existing) = read_existing_authority(directory, name)? {
        if existing == bytes {
            return Ok(false);
        }
        return Err(format!(
            "{name} already exists with different authority bytes"
        ));
    }
    let mut temporary = None;
    for attempt in 0..128_u64 {
        let candidate = unique_authority_temporary_name(name, attempt);
        match directory.create_new(candidate.as_ref()) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
                    let _ = directory.remove_file(candidate.as_ref());
                    return Err(format!("cannot write {candidate}: {error}"));
                }
                temporary = Some(candidate);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!("cannot create {candidate}: {error}"));
            }
        }
    }
    let temporary = temporary.ok_or_else(|| {
        format!("cannot allocate a unique temporary authority file beside {name}")
    })?;
    let publication = directory.hard_link(temporary.as_ref(), name.as_ref());
    match publication {
        Ok(()) => {
            if let Err(error) = directory.sync_all() {
                let _ = directory.remove_file(temporary.as_ref());
                return Err(format!("cannot flush migration directory: {error}"));
            }
            let _ = directory.remove_file(temporary.as_ref());
            directory
                .sync_all()
                .map_err(|error| format!("cannot flush migration directory: {error}"))?;
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = directory.remove_file(temporary.as_ref());
            let existing = read_existing_authority(directory, name)?
                .ok_or_else(|| format!("{name} disappeared during no-replace publication"))?;
            if existing == bytes {
                Ok(false)
            } else {
                Err(format!(
                    "{name} was concurrently published with different authority bytes"
                ))
            }
        }
        Err(error) => {
            let _ = directory.remove_file(temporary.as_ref());
            Err(format!("cannot publish {name}: {error}"))
        }
    }
}

fn read_existing_authority(
    directory: &type_bridge_schema_migration::MigrationDirectory,
    name: &str,
) -> Result<Option<Vec<u8>>, String> {
    use std::io::Read;
    let file = match directory.open_regular_readonly(name.as_ref()) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("cannot read {name}: {error}")),
    };
    let limit = type_bridge_contract::limits::MAX_CANONICAL_BYTES;
    let mut bytes = Vec::new();
    file.take(u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| format!("cannot read {name}: {error}"))?;
    if bytes.len() > limit {
        return Err(format!("{name} exceeds the 16 MiB authority ceiling"));
    }
    Ok(Some(bytes))
}

fn unique_authority_temporary_name(name: &str, attempt: u64) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_AUTHORITY_TEMPORARY: AtomicU64 = AtomicU64::new(1);
    let nonce = NEXT_AUTHORITY_TEMPORARY.fetch_add(1, Ordering::Relaxed);
    format!(".{name}.{}.{}.{}.tmp", std::process::id(), nonce, attempt)
}

fn resolve_credential(
    reference: &type_bridge_workspace::SecretReference,
) -> Result<String, String> {
    resolve_credential_with(reference, |name| std::env::var(name).ok())
}

fn resolve_credential_with(
    reference: &type_bridge_workspace::SecretReference,
    read: impl FnOnce(&str) -> Option<String>,
) -> Result<String, String> {
    let value = read(reference.environment_variable()).ok_or_else(|| {
        format!(
            "credential environment variable {:?} is not set",
            reference.environment_variable()
        )
    })?;
    if value.is_empty() {
        return Err(format!(
            "credential environment variable {:?} is empty",
            reference.environment_variable()
        ));
    }
    Ok(value)
}

#[cfg(test)]
mod credential_error_redaction_tests {
    use super::*;
    use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticCode};
    use type_bridge_typedb_runtime::RuntimeError;

    #[test]
    fn environment_credentials_refuse_missing_and_empty_values() {
        let reference =
            type_bridge_workspace::SecretReference::environment("TEST_CREDENTIAL").unwrap();
        assert!(resolve_credential_with(&reference, |_| None).is_err());
        assert!(resolve_credential_with(&reference, |_| Some(String::new())).is_err());
        assert_eq!(
            resolve_credential_with(&reference, |_| Some("secret".into())).unwrap(),
            "secret"
        );
    }

    const PROVIDER_TEXT: &str =
        "TB_ADDRESS_SECRET TB_USERNAME_SECRET TB_PASSWORD_SECRET TB_PROVIDER_SECRET";
    const SECRETS: [&str; 4] = [
        "TB_ADDRESS_SECRET",
        "TB_USERNAME_SECRET",
        "TB_PASSWORD_SECRET",
        "TB_PROVIDER_SECRET",
    ];

    fn hostile_secure_error() -> type_bridge_orm::SecureConnectError {
        type_bridge_orm::SecureConnectError::Runtime(RuntimeError::Connection(
            PROVIDER_TEXT.to_owned(),
        ))
    }

    #[test]
    fn connected_lifecycle_contexts_drop_hostile_provider_text() {
        for (context, code) in [
            (
                "cannot check database \"managed\"",
                "typedb_database_exists_failed",
            ),
            (
                "cannot ensure database \"managed\"",
                "typedb_database_ensure_failed",
            ),
            (
                "cannot connect the managed database",
                "typedb_database_connect_failed",
            ),
        ] {
            let sanitized =
                sanitize_connected_error(context.to_owned(), code, hostile_secure_error());
            let rendered = format!("{sanitized}\n{sanitized:?}");
            for secret in SECRETS {
                assert!(!rendered.contains(secret), "{secret}: {rendered}");
            }
            assert!(rendered.contains(context), "{rendered}");
            assert!(rendered.contains(code), "{rendered}");
        }
    }

    #[test]
    fn connected_orm_lifecycle_contexts_drop_hostile_provider_text() {
        for (context, code) in [
            (
                "cannot check database \"managed\"",
                "typedb_database_exists_failed",
            ),
            (
                "cannot ensure database \"managed\"",
                "typedb_database_ensure_failed",
            ),
        ] {
            let sanitized = sanitize_connected_orm_error(
                context.to_owned(),
                code,
                type_bridge_orm::OrmError::Connection(PROVIDER_TEXT.to_owned()),
            );
            let rendered = format!("{sanitized}\n{sanitized:?}");
            for secret in SECRETS {
                assert!(!rendered.contains(secret), "{secret}: {rendered}");
            }
            assert!(rendered.contains(context), "{rendered}");
            assert!(rendered.contains(code), "{rendered}");
        }
    }

    #[test]
    fn connected_lifecycle_preserves_only_typed_safe_diagnostics() {
        let sanitized = sanitize_connected_error(
            "cannot connect the managed database".to_owned(),
            "typedb_database_connect_failed",
            type_bridge_orm::SecureConnectError::DriverTlsConfiguration { band: 9 },
        );
        assert!(
            sanitized.contains("tls_driver_lowering_failed"),
            "{sanitized}"
        );
        assert!(sanitized.contains("driver band 9"), "{sanitized}");
        assert!(
            !sanitized.contains("typedb_database_connect_failed"),
            "{sanitized}"
        );
    }

    #[test]
    fn migration_runner_display_omits_provider_details() {
        let diagnostic = Diagnostic::new(
            DiagnosticCategory::InvalidContract,
            DiagnosticCode::new("migration_provider_test_failed").expect("static code"),
            "migration provider operation failed",
        )
        .with_detail("provider", PROVIDER_TEXT);
        let error = type_bridge_schema_migration_typedb::MigrationDirectoryApplyError::Diagnostic(
            diagnostic,
        );

        let rendered = display(error);
        for secret in SECRETS {
            assert!(!rendered.contains(secret), "{secret}: {rendered}");
        }
        assert!(
            rendered.contains("migration_provider_test_failed"),
            "{rendered}"
        );
    }

    #[test]
    fn migration_outcome_projection_omits_provider_details_for_apply_and_adopt() {
        use type_bridge_contract::migration::MigrationId;
        use type_bridge_schema_migration::{MigrationExecutionOutcome, MigrationExecutionPosition};

        let diagnostic = || {
            Diagnostic::new(
                DiagnosticCategory::InvalidContract,
                DiagnosticCode::new("migration_provider_test_failed").expect("static code"),
                "migration provider operation failed",
            )
            .with_detail("provider", PROVIDER_TEXT)
        };
        for context in [
            "apply did not complete",
            "adoption checkpoint did not complete",
        ] {
            for (outcome, expected_state, expected_position) in [
                (
                    MigrationExecutionOutcome::RetrySafe {
                        migration_id: MigrationId::new("example", "0001_initial")
                            .expect("migration id"),
                        position: MigrationExecutionPosition::TransactionGroup(7),
                        diagnostic: diagnostic(),
                    },
                    "retry-safe",
                    "transaction group 7",
                ),
                (
                    MigrationExecutionOutcome::RequiresExplicitRecovery {
                        migration_id: MigrationId::new("example", "0001_initial")
                            .expect("migration id"),
                        position: MigrationExecutionPosition::ManifestCheckpoint,
                        diagnostic: diagnostic(),
                    },
                    "explicit recovery required",
                    "manifest checkpoint",
                ),
            ] {
                let rendered = sanitize_migration_execution_outcome(context, outcome);
                for secret in SECRETS {
                    assert!(!rendered.contains(secret), "{secret}: {rendered}");
                }
                for expected in [
                    context,
                    expected_state,
                    "example/0001_initial",
                    expected_position,
                    "migration_provider_test_failed",
                    "migration provider operation failed",
                ] {
                    assert!(rendered.contains(expected), "{expected}: {rendered}");
                }
            }
        }
    }
}

#[cfg(all(test, unix))]
mod output_authority_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn retained_output_authority_survives_component_swap_without_redirecting() {
        let workspace = tempfile::tempdir().expect("workspace directory");
        let outside = tempfile::tempdir().expect("outside directory");
        fs::create_dir_all(workspace.path().join("generated/python")).expect("output directory");
        let authority = WorkspaceDirectoryAuthority::open(
            WorkspaceRoot::new(fs::canonicalize(workspace.path()).expect("canonical workspace"))
                .expect("workspace root"),
        )
        .expect("workspace authority");
        let root = authority.output_root().expect("output authority");
        let output = root
            .open_beneath(Path::new("generated/python"))
            .expect("output authority");

        let held = workspace.path().join("generated/python-held");
        fs::rename(workspace.path().join("generated/python"), &held)
            .expect("move retained output directory");
        symlink(outside.path(), workspace.path().join("generated/python"))
            .expect("redirect configured output path");

        output
            .write_atomic("_models.py".as_ref(), b"retained authority")
            .expect("publication remains handle-relative");
        assert_eq!(
            fs::read(held.join("_models.py")).expect("retained output reads"),
            b"retained authority"
        );
        assert!(
            !outside.path().join("_models.py").exists(),
            "component replacement redirected output outside the workspace"
        );
    }

    #[test]
    fn retained_output_root_survives_root_entry_swap_without_redirecting() {
        let workspace = tempfile::tempdir().expect("workspace directory");
        let outside = tempfile::tempdir().expect("outside directory");
        fs::create_dir_all(workspace.path().join("generated/python")).expect("output directory");
        let authority = WorkspaceDirectoryAuthority::open(
            WorkspaceRoot::new(fs::canonicalize(workspace.path()).expect("canonical workspace"))
                .expect("workspace root"),
        )
        .expect("workspace authority");
        let root = authority.output_root().expect("output authority");
        let held = workspace
            .path()
            .parent()
            .expect("temporary parent")
            .join(format!(
                "{}-retained",
                workspace
                    .path()
                    .file_name()
                    .expect("temporary name")
                    .to_string_lossy()
            ));
        fs::rename(workspace.path(), &held).expect("workspace root moves after validation");
        symlink(outside.path(), workspace.path()).expect("workspace name redirects outside");

        let output = root
            .open_beneath(Path::new("generated/python"))
            .expect("output opens through retained root");
        output
            .write_atomic("_models.py".as_ref(), b"retained root authority")
            .expect("publication remains rooted in the retained handle");
        assert_eq!(
            fs::read(held.join("generated/python/_models.py")).expect("retained output reads"),
            b"retained root authority"
        );
        assert!(
            !outside.path().join("generated/python/_models.py").exists(),
            "root replacement redirected output outside the workspace"
        );

        fs::remove_file(workspace.path()).expect("replacement symlink removes");
        fs::rename(&held, workspace.path()).expect("workspace restores for cleanup");
    }
}

fn bind_approvals(
    graph: &type_bridge_schema_migration::MigrationHistoryGraph,
    approvals: &[String],
) -> Result<Vec<type_bridge_schema_migration::MigrationApplyApproval>, String> {
    if approvals.is_empty() {
        return Ok(Vec::new());
    }
    approvals
        .iter()
        .map(|compound| {
            let (app_label, name) = compound
                .split_once('/')
                .ok_or_else(|| format!("approval {compound:?} must be app-label/name"))?;
            let id = type_bridge_contract::migration::MigrationId::from_components(
                type_bridge_contract::migration::MigrationAppLabel::new(app_label.to_owned())
                    .map_err(display)?,
                type_bridge_contract::migration::MigrationName::new(name.to_owned())
                    .map_err(display)?,
            );
            let manifest = graph.manifest(&id).ok_or_else(|| {
                format!("approval target {compound:?} is not in the committed history")
            })?;
            type_bridge_schema_migration::MigrationApplyApproval::for_manifest(manifest)
                .map_err(display)
        })
        .collect()
}

fn parse_migration_id(
    compound: &str,
    kind: &str,
) -> Result<type_bridge_contract::migration::MigrationId, String> {
    let (app_label, name) = compound
        .split_once('/')
        .ok_or_else(|| format!("{kind} {compound:?} must be app-label/name"))?;
    Ok(
        type_bridge_contract::migration::MigrationId::from_components(
            type_bridge_contract::migration::MigrationAppLabel::new(app_label.to_owned())
                .map_err(display)?,
            type_bridge_contract::migration::MigrationName::new(name.to_owned())
                .map_err(display)?,
        ),
    )
}

fn parse_migration_ids(
    graph: &type_bridge_schema_migration::MigrationHistoryGraph,
    values: &[String],
    kind: &str,
) -> Result<BTreeSet<type_bridge_contract::migration::MigrationId>, String> {
    let mut ids = BTreeSet::new();
    for compound in values {
        let id = parse_migration_id(compound, kind)?;
        if graph.manifest(&id).is_none() {
            return Err(format!(
                "{kind} target {compound:?} is not in the committed history"
            ));
        }
        if !ids.insert(id) {
            return Err(format!("{kind} target {compound:?} is duplicated"));
        }
    }
    Ok(ids)
}

fn bind_rollback_approvals(
    graph: &type_bridge_schema_migration::MigrationHistoryGraph,
    approvals: &[String],
) -> Result<Vec<type_bridge_schema_migration::MigrationApplyApproval>, String> {
    let ids = parse_migration_ids(graph, approvals, "rollback approval")?;
    let mut bound = Vec::new();
    for id in ids {
        let manifest = graph
            .manifest(&id)
            .ok_or_else(|| "internal rollback approval target disappeared".to_owned())?;
        for safety in [
            type_bridge_schema::SafetyClass::FormalOnly,
            type_bridge_schema::SafetyClass::SchemaMetadata,
            type_bridge_schema::SafetyClass::Additive,
            type_bridge_schema::SafetyClass::Conditional,
            type_bridge_schema::SafetyClass::Destructive,
            type_bridge_schema::SafetyClass::Opaque,
        ] {
            bound.push(
                type_bridge_schema_migration::MigrationApplyApproval::for_rollback(
                    manifest, safety,
                )
                .map_err(display)?,
            );
        }
    }
    Ok(bound)
}

#[cfg(test)]
mod transport_option_tests {
    use super::*;

    fn environment(policy: WorkspaceTransportPolicy) -> WorkspaceEnvironment {
        WorkspaceEnvironment::new(
            "typedb.example:1729",
            "example",
            SecretReference::environment("TYPEBRIDGE_TEST_USERNAME").expect("username reference"),
            SecretReference::environment("TYPEBRIDGE_TEST_PASSWORD").expect("password reference"),
        )
        .expect("environment")
        .with_transport_policy(policy)
    }

    fn custom_root_workspace(root_bytes: &[u8]) -> (tempfile::TempDir, TypeBridgeWorkspace) {
        let directory = tempfile::tempdir().expect("workspace directory");
        fs::create_dir_all(directory.path().join("schema/fragments")).expect("schema directory");
        fs::create_dir_all(directory.path().join("migrations/v2")).expect("migration directory");
        fs::create_dir_all(directory.path().join("certs")).expect("certificate directory");
        fs::write(
            directory.path().join("schema/schema.yaml"),
            "format: typebridge.schema-set/v1\nsources: [fragments/*.yaml]\n",
        )
        .expect("schema set writes");
        fs::write(
            directory.path().join("schema/fragments/model.yaml"),
            "format: typebridge.schema/v2\nentities: {person: {}}\n",
        )
        .expect("schema writes");
        fs::write(directory.path().join("certs/root.pem"), root_bytes).expect("certificate writes");
        let manifest = directory.path().join("typebridge.yaml");
        fs::write(
            &manifest,
            "format: typebridge.workspace/v1\n\
             schema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: tls-test\n\
             compatibility:\n  semantic-profile: typedb-3.13.6/v1\n\
             migrations:\n  directory: migrations/v2\n  app-label: tlstest\n\
             environments:\n  dev:\n    database: tls_test\n    uri: never-contact.invalid:1729\n    \
             tls: 'true'\n    tls-root-ca: certs/root.pem\n    credential:\n      username: \
             env:TYPEBRIDGE_TEST_USERNAME\n      password: env:TYPEBRIDGE_TEST_PASSWORD\n",
        )
        .expect("manifest writes");
        let workspace = load_workspace(&manifest).expect("custom-root workspace loads");
        (directory, workspace)
    }

    #[test]
    fn workspace_transport_policy_maps_without_changing_plaintext_defaults() {
        let defaults = type_bridge_orm::SecureConnectOptions::default();
        let disabled = secure_connect_options(&environment(WorkspaceTransportPolicy::Disabled));
        assert_eq!(disabled.tls_mode, type_bridge_orm::TlsMode::Disabled);
        assert_eq!(disabled.http_port, defaults.http_port);
        assert_eq!(disabled.server_version, defaults.server_version);

        let native = secure_connect_options(
            &environment(WorkspaceTransportPolicy::NativeRoots).with_http_port(9443),
        );
        assert_eq!(native.tls_mode, type_bridge_orm::TlsMode::NativeRoots);
        assert_eq!(native.http_port, 9443);
        assert_eq!(native.server_version, defaults.server_version);
    }

    #[test]
    fn custom_root_mapping_preserves_the_validated_canonical_path() {
        let directory = tempfile::tempdir().expect("workspace directory");
        let canonical = fs::canonicalize(directory.path()).expect("canonical workspace");
        fs::create_dir_all(canonical.join("certs")).expect("certificate directory");
        fs::write(
            canonical.join("certs/root.pem"),
            b"not parsed at workspace boundary\n",
        )
        .expect("certificate writes");
        let root = WorkspaceRoot::new(canonical.clone()).expect("workspace root");
        let root_ca = type_bridge_workspace::WorkspaceRootCa::new(
            &root,
            "certs/root.pem",
            &SystemSchemaSourceService,
        )
        .expect("confined root CA");

        let options = secure_connect_options(
            &environment(WorkspaceTransportPolicy::CustomRootCa(root_ca)).with_http_port(8443),
        );
        assert_eq!(
            options.tls_mode,
            type_bridge_orm::TlsMode::CustomRootCa(canonical.join("certs/root.pem"))
        );
        assert_eq!(options.http_port, 8443);
    }

    #[test]
    fn malformed_custom_root_fails_transport_preflight_before_credentials_are_needed() {
        let (_directory, workspace) = custom_root_workspace(b"definitely not a certificate\n");

        let error = preflight_secure_connect_options(&workspace, "dev")
            .expect_err("PEM parsing must happen before credential resolution");
        assert!(error.contains("tls_custom_root_ca_invalid_pem"), "{error}");
        assert!(!error.contains("TYPEBRIDGE_TEST_USERNAME"), "{error}");
        assert!(!error.contains("TYPEBRIDGE_TEST_PASSWORD"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn workspace_root_swap_to_outside_symlink_is_rejected_at_transport_preflight() {
        use std::os::unix::fs::symlink;

        let (directory, workspace) = custom_root_workspace(b"initial regular root\n");
        let outside = tempfile::tempdir().expect("outside directory");
        let configured = directory.path().join("certs/root.pem");

        let outside_root = outside.path().join("malicious.pem");
        fs::write(
            &outside_root,
            include_bytes!("../../core/tests/fixtures/valid-root.pem"),
        )
        .expect("write outside replacement root");
        fs::remove_file(&configured).expect("remove validated confined root");
        symlink(&outside_root, &configured).expect("install outside symlink after validation");

        let error = preflight_secure_connect_options(&workspace, "dev")
            .expect_err("retained workspace paths must never follow a replacement symlink");
        assert!(error.contains("tls_custom_root_ca_unreadable"), "{error}");
        assert!(!error.contains("tls_custom_root_ca_invalid_pem"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn real_directory_root_replacement_cannot_substitute_custom_trust() {
        let (directory, workspace) =
            custom_root_workspace(include_bytes!("../../core/tests/fixtures/valid-root.pem"));
        let configured_root = directory.path().to_path_buf();
        let held_root = configured_root.with_extension("retained-custom-root-ca");
        fs::rename(&configured_root, &held_root).expect("move retained workspace root");
        fs::create_dir_all(configured_root.join("certs")).expect("replacement root creates");
        fs::write(
            configured_root.join("certs/root.pem"),
            b"attacker-controlled replacement is not a certificate\n",
        )
        .expect("replacement root writes");

        let preflight = preflight_secure_connect_options(&workspace, "dev");

        fs::remove_dir_all(&configured_root).expect("replacement root removes");
        fs::rename(&held_root, &configured_root).expect("retained root restores");
        preflight.expect("transport must use the CA under the retained original root");
    }
}

#[cfg(test)]
mod rollback_cli_contract_tests {
    use super::*;

    #[test]
    fn abandon_plan_grammar_requires_an_exact_environment() {
        assert!(Cli::try_parse_from(["type-bridge", "migration", "abandon-plan"]).is_err());
        let cli = Cli::try_parse_from([
            "type-bridge",
            "migration",
            "abandon-plan",
            "--environment",
            "dev",
        ])
        .unwrap();
        assert!(matches!(cli.command, Command::Migration {
            command: MigrationCommand::AbandonPlan { environment }
        } if environment == "dev"));
    }

    #[test]
    fn rollback_grammar_requires_environment_and_explicit_removal() {
        assert!(Cli::try_parse_from(["type-bridge", "migration", "rollback"]).is_err());
        assert!(
            Cli::try_parse_from([
                "type-bridge",
                "migration",
                "rollback",
                "--environment",
                "live",
            ])
            .is_err()
        );
        let cli = Cli::try_parse_from([
            "type-bridge",
            "migration",
            "rollback",
            "--environment",
            "live",
            "--remove",
            "example/0002_contract",
            "--remove",
            "example/0001_expand",
            "--approve",
            "example/0002_contract",
            "--output",
            "json",
        ])
        .expect("explicit preview grammar parses");
        let Command::Migration {
            command:
                MigrationCommand::Rollback {
                    environment,
                    removals,
                    approvals,
                    execute,
                    output,
                },
        } = cli.command
        else {
            panic!("rollback command parsed into another command")
        };
        assert_eq!(environment, "live");
        assert_eq!(removals.len(), 2);
        assert_eq!(approvals, ["example/0002_contract"]);
        assert!(!execute, "preview is the non-mutating default");
        assert_eq!(output, ReportOutput::Json);
    }

    #[test]
    fn rollback_execution_requires_an_explicit_flag() {
        let cli = Cli::try_parse_from([
            "type-bridge",
            "migration",
            "rollback",
            "--environment",
            "live",
            "--remove",
            "example/0002_contract",
            "--execute",
        ])
        .expect("explicit execution grammar parses");
        assert!(matches!(
            cli.command,
            Command::Migration {
                command: MigrationCommand::Rollback { execute: true, .. }
            }
        ));
    }
}

#[cfg(test)]
mod migration_command_tests {
    use super::*;

    fn write_workspace_manifest(root: &Path, semantic_profile: &str) -> PathBuf {
        fs::create_dir_all(root.join("schema/fragments")).expect("schema directory");
        fs::write(
            root.join("schema/schema.yaml"),
            "format: typebridge.schema-set/v1\nsources: [fragments/*.yaml]\n",
        )
        .expect("schema set writes");
        fs::write(
            root.join("schema/fragments/model.yaml"),
            "format: typebridge.schema/v2\nentities: {person: {}}\n",
        )
        .expect("schema writes");
        let manifest = root.join("typebridge.yaml");
        fs::write(
            &manifest,
            format!(
                "format: typebridge.workspace/v1\n\
                 schema:\n  root: schema/schema.yaml\n  ownership: exclusive\n  managed-scope: command-test\n\
                 compatibility:\n  semantic-profile: {semantic_profile}\n\
                 migrations:\n  directory: migrations/v2\n  app-label: commandtest\n\
                 environments:\n  dev:\n    database: command_test\n    uri: never-contact.invalid:1729\n    migrate: 'true'\n    credential:\n      username: env:TYPEBRIDGE_COMMAND_TEST_USERNAME\n      password: env:TYPEBRIDGE_COMMAND_TEST_PASSWORD\n"
            ),
        )
        .expect("manifest writes");
        manifest
    }

    #[test]
    fn migration_make_creates_its_missing_authoring_directory() {
        let directory = tempfile::tempdir().expect("workspace directory");
        let manifest = write_workspace_manifest(directory.path(), "typedb-3.13.6/v1");
        let migration_directory = directory.path().join("migrations/v2");
        assert!(!migration_directory.exists());

        run(&Cli {
            manifest,
            command: Command::Migration {
                command: MigrationCommand::Make {
                    name: "initial".to_owned(),
                    backfill_intent: None,
                    data_step: Vec::new(),
                },
            },
        })
        .expect("migration make creates and publishes into its authoring directory");

        assert!(
            migration_directory
                .join("0001_initial.tbmigration.json")
                .is_file()
        );
        assert!(migration_directory.join("0001_initial.typeql").is_file());
    }

    #[test]
    fn migration_make_accepts_a_confined_backfill_intent() {
        let directory = tempfile::tempdir().expect("workspace directory");
        let manifest = write_workspace_manifest(directory.path(), "typedb-3.13.6/v1");
        fs::write(
            directory.path().join("schema/fragments/model.yaml"),
            "format: typebridge.schema/v2\nattributes:\n  display-name: { value: string }\n  legacy-name: { value: string }\n  person-id: { value: string }\nentities:\n  person:\n    owns:\n      display-name: {}\n      legacy-name: {}\n      person-id: { key: true }\n",
        )
        .expect("backfill schema writes");
        let initial = Cli {
            manifest: manifest.clone(),
            command: Command::Migration {
                command: MigrationCommand::Make {
                    name: "initial".to_owned(),
                    backfill_intent: None,
                    data_step: Vec::new(),
                },
            },
        };
        run(&initial).expect("initial migration");
        fs::write(
            directory.path().join("migrations/v2/copy-name.backfill.yaml"),
            "format: typebridge.migration-backfill-intent/v2\ncopy-attribute:\n  mode: isa\n  owner-kind: entity\n  owner: person\n  source: legacy-name\n  destination: display-name\n  partition-key: person-id\n  batch-rows: 128\n  reverse: remove-equal-copied-destination\n",
        )
        .expect("backfill intent writes");

        run(&Cli {
            manifest,
            command: Command::Migration {
                command: MigrationCommand::Make {
                    name: "copy-name".to_owned(),
                    backfill_intent: Some(PathBuf::from("copy-name.backfill.yaml")),
                    data_step: Vec::new(),
                },
            },
        })
        .expect("backfill migration authors");

        assert!(
            directory
                .path()
                .join("migrations/v2/0002_copy-name.tbmigration.json")
                .is_file()
        );
    }

    #[test]
    fn rollback_preview_runs_while_the_history_has_two_heads() {
        let directory = tempfile::tempdir().expect("workspace directory");
        let manifest = write_workspace_manifest(directory.path(), "typedb-3.13.6/v1");
        let migrations = directory.path().join("migrations/v2");
        let held = directory.path().join("held");
        fs::create_dir(&held).expect("held directory");
        let make = |entities: &str, name: &str| {
            fs::write(
                directory.path().join("schema/fragments/model.yaml"),
                format!("format: typebridge.schema/v2\nentities: {{{entities}}}\n"),
            )
            .expect("schema writes");
            run(&Cli {
                manifest: manifest.clone(),
                command: Command::Migration {
                    command: MigrationCommand::Make {
                        name: name.to_owned(),
                        backfill_intent: None,
                        data_step: Vec::new(),
                    },
                },
            })
            .expect("migration make");
        };
        let move_company = |from: &Path, to: &Path| {
            for file in ["0002_company.tbmigration.json", "0002_company.typeql"] {
                fs::rename(from.join(file), to.join(file)).expect("move branch file");
            }
        };
        // Two branches authored from one head, as two developers would.
        make("person: {}", "initial");
        make("person: {}, company: {}", "company");
        move_company(&migrations, &held);
        make("person: {}, team: {}", "team");
        move_company(&held, &migrations);

        let workspace = load_workspace(&manifest).expect("workspace loads");
        for head in ["commandtest/0002_team", "commandtest/0002_company"] {
            run_migration_rollback(
                &workspace,
                "dev",
                &[head.to_owned()],
                &[],
                false,
                ReportOutput::Text,
            )
            .expect("the preview assumes the database is at the removed head");
        }
    }

    #[test]
    fn merge_joins_two_branches_that_make_apply_and_verify_refuse_with_a_hint() {
        let directory = tempfile::tempdir().expect("workspace directory");
        let manifest = write_workspace_manifest(directory.path(), "typedb-3.13.6/v1");
        let migrations = directory.path().join("migrations/v2");
        let held = directory.path().join("held");
        fs::create_dir(&held).expect("held directory");
        let schema = |entities: &str| {
            fs::write(
                directory.path().join("schema/fragments/model.yaml"),
                format!("format: typebridge.schema/v2\nentities: {{{entities}}}\n"),
            )
            .expect("schema writes");
        };
        let migration = |command| {
            run(&Cli {
                manifest: manifest.clone(),
                command: Command::Migration { command },
            })
        };
        let make = |name: &str| MigrationCommand::Make {
            name: name.to_owned(),
            backfill_intent: None,
            data_step: Vec::new(),
        };
        let merge = |heads: &[&str]| MigrationCommand::Merge {
            name: "sync".to_owned(),
            heads: heads.iter().map(|head| (*head).to_owned()).collect(),
            accepted_drops: Vec::new(),
            output: ReportOutput::Text,
        };
        let move_company = |from: &Path, to: &Path| {
            for file in ["0002_company.tbmigration.json", "0002_company.typeql"] {
                fs::rename(from.join(file), to.join(file)).expect("move branch file");
            }
        };
        schema("person: {}");
        migration(make("initial")).expect("initial");
        schema("person: {}, company: {}");
        migration(make("company")).expect("company");
        move_company(&migrations, &held);
        schema("person: {}, team: {}");
        migration(make("team")).expect("team");
        move_company(&held, &migrations);

        // Every default-head command refuses offline, naming merge and rebase.
        for command in [
            make("next"),
            MigrationCommand::Plan,
            MigrationCommand::Apply {
                environment: "dev".to_owned(),
                approvals: Vec::new(),
            },
            MigrationCommand::Verify {
                environment: "dev".to_owned(),
            },
        ] {
            let error = migration(command).expect_err("two heads have no default head");
            assert!(
                error.contains("migration_history_ambiguous_default_head")
                    && error.contains(
                        "hint: join the heads with `type-bridge migration merge --name <name>`"
                    )
                    && error.contains("`type-bridge migration rebase --onto <head>`"),
                "{error}"
            );
        }

        let error = migration(merge(&["commandtest/0002_team"])).expect_err("one head named");
        assert!(error.contains("give `--head` twice"), "{error}");
        // A workspace that kept only one side drops the other side's change.
        let error = migration(merge(&[])).expect_err("team is dropped");
        assert!(error.contains("migration_merge_dropped_change"), "{error}");
        assert!(!migrations.join("0003_sync.tbmigration.json").exists());

        schema("person: {}, company: {}, team: {}");
        migration(merge(&[
            "commandtest/0002_team",
            "commandtest/0002_company",
        ]))
        .expect("the merged workspace keeps both sides");
        for file in [
            "0003_sync-arm-1.tbmigration.json",
            "0003_sync-arm-1.typeql",
            "0003_sync-arm-2.tbmigration.json",
            "0003_sync-arm-2.typeql",
            "0003_sync.tbmigration.json",
        ] {
            assert!(migrations.join(file).is_file(), "{file}");
        }
        let preview =
            fs::read_to_string(migrations.join("0003_sync.typeql")).expect("join preview");
        assert!(
            preview.starts_with("-- join commandtest/0003_sync: "),
            "{preview}"
        );

        // The joined history plans, keeps its previews current and is up to date.
        migration(MigrationCommand::Plan).expect("plan");
        migration(MigrationCommand::RegeneratePreviews { check: true }).expect("previews");
        migration(make("noop")).expect("the join reaches the workspace schema");
        assert!(!migrations.join("0004_noop.tbmigration.json").exists());
        let workspace = load_workspace(&manifest).expect("workspace loads");
        let plan = workspace.migration_plan(&BTreeSet::new()).expect("plan");
        let join = plan.last().expect("the join is planned last");
        assert_eq!(join.id().name().as_str(), "0003_sync");
        assert_eq!(
            join.join_parents()
                .iter()
                .map(|parent| parent.id().name().as_str())
                .collect::<Vec<_>>(),
            ["0003_sync-arm-1", "0003_sync-arm-2"]
        );
    }

    #[test]
    fn merge_accepts_an_undecided_change_named_with_accept_drop() {
        let directory = tempfile::tempdir().expect("workspace directory");
        let manifest = write_workspace_manifest(directory.path(), "typedb-3.13.6/v1");
        let migrations = directory.path().join("migrations/v2");
        let held = directory.path().join("held");
        fs::create_dir(&held).expect("held directory");
        // Narrow moves both age ranges (valid only together) and bounds
        // `level` at 150; bounded bounds person's `level` at 200, which the
        // attribute bound collides with. The workspace keeps bounded.
        let schema = |age: [u32; 4], level: &str, owns_level: &str| {
            fs::write(
                directory.path().join("schema/fragments/model.yaml"),
                format!(
                    "format: typebridge.schema/v2\nattributes:\n  age: {{ value: {{ type: integer, \
                     range: {{ min: {}, max: {} }} }} }}\n  level: {{ value: {{ type: integer{level} }} }}\n\
                     entities:\n  person:\n    owns:\n      \
                     age: {{ range: {{ min: {}, max: {} }} }}\n      level: {{{owns_level}}}\n",
                    age[0], age[1], age[2], age[3]
                ),
            )
            .expect("schema writes");
        };
        let migration = |command| {
            run(&Cli {
                manifest: manifest.clone(),
                command: Command::Migration { command },
            })
        };
        let make = |name: &str| MigrationCommand::Make {
            name: name.to_owned(),
            backfill_intent: None,
            data_step: Vec::new(),
        };
        let merge = |accepted_drops: &BTreeSet<String>| MigrationCommand::Merge {
            name: "sync".to_owned(),
            heads: Vec::new(),
            accepted_drops: accepted_drops.iter().cloned().collect(),
            output: ReportOutput::Text,
        };
        let move_narrow = |from: &Path, to: &Path| {
            for file in ["0002_narrow.tbmigration.json", "0002_narrow.typeql"] {
                fs::rename(from.join(file), to.join(file)).expect("move branch file");
            }
        };
        schema([0, 10, 0, 5], "", "");
        migration(make("initial")).expect("initial");
        schema([100, 200, 150, 160], ", range: { min: 0, max: 150 }", "");
        migration(make("narrow")).expect("narrow");
        move_narrow(&migrations, &held);
        schema([0, 10, 0, 5], "", " range: { min: 0, max: 200 } ");
        migration(make("bounded")).expect("bounded");
        move_narrow(&held, &migrations);

        let error = migration(merge(&BTreeSet::new())).expect_err("both ranges are dropped");
        assert!(
            error.contains("drops 2 change(s)")
                && error.contains("1 the merge could not decide")
                && error.contains("`--accept-drop <key>`"),
            "{error}"
        );
        let workspace = load_workspace(&manifest).expect("workspace loads");
        let directory_authority = workspace.open_migration_directory().expect("directory");
        let type_bridge_workspace::MigrationMergeOutcome::Refused { report, .. } = workspace
            .migration_merge_in(&directory_authority, "sync", None, &BTreeSet::new())
            .expect("the merge classifies")
        else {
            panic!("the workspace drops changes it could keep");
        };
        let keys = |undecided_only: bool| {
            report
                .entries()
                .iter()
                .filter(|entry| match entry.outcome() {
                    type_bridge_schema_migration::SchemaMergeOutcome::Undecided { .. } => true,
                    type_bridge_schema_migration::SchemaMergeOutcome::Dropped(_) => !undecided_only,
                    _ => false,
                })
                .map(|entry| entry.key().to_string())
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(keys(true).len(), 1);
        drop(directory_authority);

        let error = migration(merge(&keys(true))).expect_err("the ranges still block");
        assert!(error.contains("drops 2 change(s)"), "{error}");
        migration(merge(&keys(false))).expect("every blocking change is accepted");
        // The join preview holds no report, so it never re-runs the merge.
        let preview =
            fs::read_to_string(migrations.join("0003_sync.typeql")).expect("join preview");
        assert!(!preview.contains("accepted"), "{preview}");
        migration(MigrationCommand::RegeneratePreviews { check: true }).expect("previews");
        migration(make("noop")).expect("the join reaches the workspace schema");
        assert!(!migrations.join("0004_noop.tbmigration.json").exists());
    }

    #[test]
    fn a_diagnostic_prints_its_leftover_files_then_its_hint() {
        let diagnostic = Diagnostic::new(
            type_bridge_contract::diagnostic::DiagnosticCategory::InvalidContract,
            type_bridge_contract::diagnostic::DiagnosticCode::new(
                "workspace_migration_rebase_remove_failed",
            )
            .unwrap(),
            "rebased branch file could not be removed",
        )
        .with_detail(
            "leftover",
            vec![
                "m/0003_unit.typeql".to_owned(),
                "m/0002_team.typeql".to_owned(),
            ],
        )
        .with_detail("hint", "delete them");
        assert!(display_diagnostic(diagnostic).ends_with(
            "\n  leftover: m/0003_unit.typeql\n  leftover: m/0002_team.typeql\n  hint: delete them"
        ));
    }

    #[test]
    fn rebase_moves_a_branch_and_unbundle_recovers_a_history() {
        let directory = tempfile::tempdir().expect("workspace directory");
        let manifest = write_workspace_manifest(directory.path(), "typedb-3.13.6/v1");
        let migrations = directory.path().join("migrations/v2");
        let held = directory.path().join("held");
        fs::create_dir(&held).expect("held directory");
        let schema = |entities: &str| {
            fs::write(
                directory.path().join("schema/fragments/model.yaml"),
                format!("format: typebridge.schema/v2\nentities: {{{entities}}}\n"),
            )
            .expect("schema writes");
        };
        let migration = |command| {
            run(&Cli {
                manifest: manifest.clone(),
                command: Command::Migration { command },
            })
        };
        let make = |name: &str| MigrationCommand::Make {
            name: name.to_owned(),
            backfill_intent: None,
            data_step: Vec::new(),
        };
        let move_company = |from: &Path, to: &Path| {
            for file in ["0002_company.tbmigration.json", "0002_company.typeql"] {
                fs::rename(from.join(file), to.join(file)).expect("move branch file");
            }
        };
        schema("person: {}");
        migration(make("initial")).expect("initial");
        schema("person: {}, company: {}");
        migration(make("company")).expect("company");
        move_company(&migrations, &held);
        schema("person: {}, team: {}");
        migration(make("team")).expect("team");
        schema("person: {}, team: {}, unit: {}");
        migration(make("unit")).expect("unit");
        move_company(&held, &migrations);

        // A wrong head is refused offline, before any environment is read.
        let error = migration(MigrationCommand::Rebase {
            onto: "commandtest/0009_absent".to_owned(),
            branch: None,
            environments: vec!["dev".to_owned()],
            accepted_drops: Vec::new(),
            output: ReportOutput::Text,
        })
        .expect_err("unknown onto");
        assert!(
            error.contains("migration_rebase_unknown_migration"),
            "{error}"
        );

        schema("person: {}, company: {}, team: {}, unit: {}");
        let workspace = load_workspace(&manifest).expect("workspace loads");
        let authority = workspace.open_migration_directory().expect("history");
        let onto = parse_migration_id("commandtest/0002_company", "onto").unwrap();
        let none = BTreeSet::new();
        let type_bridge_workspace::MigrationRebaseOutcome::Rebased(rebase) = workspace
            .migration_rebase_in(&authority, &onto, None, &[("dev", &none)], &BTreeSet::new())
            .expect("rebase")
        else {
            panic!("the workspace keeps both sides");
        };
        assert!(rebase.reaches_workspace());
        for (gone, written) in [("0002_team", "0004_team"), ("0003_unit", "0005_unit")] {
            assert!(!migrations.join(format!("{gone}.tbmigration.json")).exists());
            assert!(!migrations.join(format!("{gone}.typeql")).exists());
            assert!(
                migrations
                    .join(format!("{written}.tbmigration.json"))
                    .is_file()
            );
            assert!(migrations.join(format!("{written}.typeql")).is_file());
        }
        migration(MigrationCommand::Plan).expect("one head again");
        migration(MigrationCommand::RegeneratePreviews { check: true }).expect("previews");

        // The bundle a generated package embeds recovers the same history.
        let bundle = directory.path().join("migration-history.json");
        fs::write(&bundle, workspace.migration_history_bundle_bytes().unwrap()).unwrap();
        let recovered = tempfile::tempdir().expect("recovered workspace");
        let recovered_manifest = write_workspace_manifest(recovered.path(), "typedb-3.13.6/v1");
        fs::copy(
            directory.path().join("schema/fragments/model.yaml"),
            recovered.path().join("schema/fragments/model.yaml"),
        )
        .unwrap();
        let unbundle = || {
            run(&Cli {
                manifest: recovered_manifest.clone(),
                command: Command::Migration {
                    command: MigrationCommand::Unbundle {
                        bundle: bundle.clone(),
                    },
                },
            })
        };
        unbundle().expect("unbundle into a missing directory");
        for name in ["0001_initial", "0002_company", "0004_team", "0005_unit"] {
            let original = fs::read(migrations.join(format!("{name}.tbmigration.json"))).unwrap();
            let copy = fs::read(
                recovered
                    .path()
                    .join(format!("migrations/v2/{name}.tbmigration.json")),
            )
            .unwrap();
            assert_eq!(original, copy, "{name}");
        }
        let recovered_workspace = load_workspace(&recovered_manifest).unwrap();
        assert_eq!(
            recovered_workspace
                .migration_plan(&BTreeSet::new())
                .unwrap()
                .len(),
            4
        );
        let error = unbundle().expect_err("the directory is no longer empty");
        assert!(
            error.contains("workspace_migration_unbundle_directory_not_empty"),
            "{error}"
        );

        // A bundle of another application lineage is refused before any write.
        let foreign = tempfile::tempdir().expect("foreign workspace");
        let foreign_manifest = write_workspace_manifest(foreign.path(), "typedb-3.13.6/v1");
        let text = fs::read_to_string(&foreign_manifest).unwrap();
        fs::write(
            &foreign_manifest,
            text.replace("app-label: commandtest", "app-label: otherapp"),
        )
        .unwrap();
        let error = run(&Cli {
            manifest: foreign_manifest,
            command: Command::Migration {
                command: MigrationCommand::Unbundle {
                    bundle: bundle.clone(),
                },
            },
        })
        .expect_err("another lineage");
        assert!(
            error.contains("migration_generation_foreign_app_label"),
            "{error}"
        );
        let written = fs::read_dir(foreign.path().join("migrations/v2"))
            .map(|entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                    .filter(|name| name.ends_with(".tbmigration.json"))
                    .count()
            })
            .unwrap_or(0);
        assert_eq!(written, 0);
    }

    /// The merge and rebase reports the migration reference shows: branches
    /// `0002_company` and `0002_team` of `0001_person` in app `example`.
    fn reference_reports() -> (String, String) {
        let branched = || {
            let directory = tempfile::tempdir().expect("workspace directory");
            let manifest = write_workspace_manifest(directory.path(), "typedb-3.13.6/v1");
            let config = fs::read_to_string(&manifest)
                .unwrap()
                .replace(
                    "managed-scope: command-test",
                    "managed-scope: example-schema",
                )
                .replace("app-label: commandtest", "app-label: example");
            fs::write(&manifest, config).unwrap();
            let migrations = directory.path().join("migrations/v2");
            let held = directory.path().join("held");
            fs::create_dir(&held).unwrap();
            let schema = |entities: &str| {
                fs::write(
                    directory.path().join("schema/fragments/model.yaml"),
                    format!("format: typebridge.schema/v2\nentities: {{{entities}}}\n"),
                )
                .unwrap();
            };
            let make = |name: &str| {
                run(&Cli {
                    manifest: manifest.clone(),
                    command: Command::Migration {
                        command: MigrationCommand::Make {
                            name: name.to_owned(),
                            backfill_intent: None,
                            data_step: Vec::new(),
                        },
                    },
                })
                .unwrap();
            };
            schema("person: {}");
            make("person");
            schema("person: {}, company: {}");
            make("company");
            for file in ["0002_company.tbmigration.json", "0002_company.typeql"] {
                fs::rename(migrations.join(file), held.join(file)).unwrap();
            }
            schema("person: {}, team: {}");
            make("team");
            for file in ["0002_company.tbmigration.json", "0002_company.typeql"] {
                fs::rename(held.join(file), migrations.join(file)).unwrap();
            }
            schema("person: {}, company: {}, team: {}");
            let workspace = load_workspace(&manifest).unwrap();
            (directory, workspace)
        };
        let id = |text: &str| parse_migration_id(text, "reference").unwrap();
        let base = id("example/0001_person");

        let (_merged, workspace) = branched();
        let authority = workspace.open_migration_directory().unwrap();
        let type_bridge_workspace::MigrationMergeOutcome::Merged(merge) = workspace
            .migration_merge_in(&authority, "sync", None, &BTreeSet::new())
            .unwrap()
        else {
            panic!("the reference merge keeps both sides");
        };
        let merge_report =
            merge_report_json(merge.heads(), Some(&base), merge.report(), Some(&merge)).unwrap();

        let (_rebased, workspace) = branched();
        let authority = workspace.open_migration_directory().unwrap();
        let none = BTreeSet::new();
        let onto = id("example/0002_company");
        let type_bridge_workspace::MigrationRebaseOutcome::Rebased(rebase) = workspace
            .migration_rebase_in(
                &authority,
                &onto,
                None,
                &[("staging", &none)],
                &BTreeSet::new(),
            )
            .unwrap()
        else {
            panic!("the reference rebase keeps both sides");
        };
        let rebase_report = rebase_report_json(
            [rebase.onto(), rebase.branch()],
            Some(&base),
            rebase.report(),
            Some(&rebase),
            &["staging"],
        )
        .unwrap();
        (merge_report, rebase_report)
    }

    fn reference_fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../../tests/contracts/migration/{name}"))
    }

    #[test]
    fn the_referenced_merge_and_rebase_reports_are_re_derived() {
        let (merge, rebase) = reference_reports();
        for (name, report) in [("merge-report.json", merge), ("rebase-report.json", rebase)] {
            assert_eq!(
                fs::read_to_string(reference_fixture(name)).unwrap(),
                report,
                "{name}"
            );
        }
    }

    #[test]
    #[ignore = "rewrites committed fixtures; run explicitly and review the diff"]
    fn regenerate_the_referenced_reports() {
        let (merge, rebase) = reference_reports();
        fs::write(reference_fixture("merge-report.json"), merge).unwrap();
        fs::write(reference_fixture("rebase-report.json"), rebase).unwrap();
    }

    #[test]
    fn migration_make_authors_ordered_repeatable_data_intents() {
        let directory = tempfile::tempdir().unwrap();
        let manifest = write_workspace_manifest(directory.path(), "typedb-3.13.6/v1");
        run(&Cli {
            manifest: manifest.clone(),
            command: Command::Migration {
                command: MigrationCommand::Make {
                    name: "initial".into(),
                    backfill_intent: None,
                    data_step: vec![],
                },
            },
        })
        .unwrap();
        for (name, id) in [("first.data.yaml", "first"), ("second.data.yaml", "second")] {
            fs::write(directory.path().join("migrations/v2").join(name), format!("format: typebridge.migration-data-step-intent/v1\nid: {id}\nforward:\n  user: {id}\n")).unwrap();
        }
        let cli = Cli::try_parse_from([
            "type-bridge",
            "--manifest",
            manifest.to_str().unwrap(),
            "migration",
            "make",
            "--name",
            "derive",
            "--data-step",
            "first.data.yaml",
            "--data-step",
            "second.data.yaml",
        ])
        .unwrap();
        run(&cli).unwrap();
        let value: serde_json::Value = serde_json::from_slice(
            &fs::read(
                directory
                    .path()
                    .join("migrations/v2/0002_derive.tbmigration.json"),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(value["steps"][0]["step"]["id"], "first");
        assert_eq!(value["steps"][1]["step"]["id"], "second");
        assert_eq!(value["safety"]["reversible"], false);
        let preview =
            fs::read_to_string(directory.path().join("migrations/v2/0002_derive.typeql")).unwrap();
        assert!(preview.contains("IRREVERSIBLE"));
        assert!(
            Cli::try_parse_from([
                "type-bridge",
                "migration",
                "make",
                "--name",
                "bad",
                "--data-step",
                "first.data.yaml",
                "--backfill-intent",
                "copy.yaml"
            ])
            .is_err()
        );
    }

    fn connected_actions(_directory: &Path) -> [ConnectedAction; 2] {
        [
            ConnectedAction::Apply {
                approvals: Vec::new(),
            },
            ConnectedAction::Verify,
        ]
    }

    #[test]
    fn retired_workspace_profile_rejects_before_credentials_or_filesystem_mutation() {
        for retired in [11, 12] {
            let profile = format!(
                "typedb-3.{retired}.{}/v1",
                if retired == 11 { 5 } else { 1 }
            );
            let directory = tempfile::tempdir().expect("workspace directory");
            let manifest = write_workspace_manifest(directory.path(), &profile);
            let error = load_workspace(&manifest)
                .err()
                .expect("retired workspace profile must refuse");
            assert!(
                error.contains("workspace requires the frozen TypeDB 3.13.6 semantic profile"),
                "{error}"
            );
            assert!(error.contains(&profile), "{error}");
            // Only the 3.12.1 profile has a 2.3.x upgrade path to name.
            assert_eq!(
                error.contains(
                    "hint: run TypeBridge 2.3.x `migration upgrade-profile --environment <env> \
                     --to typedb-3.13.6/v1` first"
                ),
                retired == 12,
                "{error}"
            );
            assert!(
                !error.contains("credential environment variable")
                    && !error.contains("cannot connect")
                    && !error.contains("cannot check database"),
                "profile gate ran after external setup: {error}"
            );
            assert!(
                !directory.path().join("migrations/v2").exists(),
                "profile rejection must not create the migration directory"
            );
        }
    }

    #[test]
    fn paired_execution_profiles_pass_the_profile_gate() {
        let directory = tempfile::tempdir().expect("workspace directory");
        let manifest = write_workspace_manifest(directory.path(), NEW_PROFILE);
        let workspace = load_workspace(&manifest).expect("workspace loads");

        for action in connected_actions(directory.path()) {
            // The fixture has no migration directory or archive, so each
            // action stops at the directory step after the profile gate.
            let error = run_connected(&workspace, "dev", action)
                .expect_err("the fixture cannot complete a connected operation");
            assert!(
                !error.contains("migration_typedb_semantic_profile_unsupported"),
                "{NEW_PROFILE} must pass the profile gate: {error}"
            );
            assert!(error.contains("migration directory"), "{error}");
        }
    }

    /// The retired profile 2.x histories may still be recorded on.
    const OLD_PROFILE: &str = "typedb-3.12.1/v1";
    const NEW_PROFILE: &str = "typedb-3.13.6/v1";

    /// A workspace on `NEW_PROFILE` with a one-migration history authored on
    /// `history`. A retired history is authored through the library, as a
    /// 2.x release recorded it.
    fn profiled_history(history: &str) -> (tempfile::TempDir, PathBuf, TypeBridgeWorkspace) {
        let directory = tempfile::tempdir().expect("workspace directory");
        let manifest = write_workspace_manifest(directory.path(), NEW_PROFILE);
        if history == NEW_PROFILE {
            run(&Cli {
                manifest: manifest.clone(),
                command: Command::Migration {
                    command: MigrationCommand::Make {
                        name: "initial".to_owned(),
                        backfill_intent: None,
                        data_step: Vec::new(),
                    },
                },
            })
            .expect("the history authors on its own profile");
        } else {
            let history_directory = directory.path().join("migrations/v2");
            fs::create_dir_all(&history_directory).expect("migration directory");
            let workspace = load_workspace(&manifest).expect("workspace loads");
            let context = type_bridge_schema::ManagedDeltaContext::new(
                workspace.delta_context().scope_id().clone(),
                type_bridge_contract::fingerprint::SemanticProfileId::new(history)
                    .expect("history profile"),
                workspace.delta_context().available_capabilities().clone(),
            );
            let genesis = workspace.migration_genesis().expect("genesis");
            let graph =
                type_bridge_schema_migration::MigrationHistoryGraph::from_verified(Vec::new())
                    .expect("empty history");
            let type_bridge_schema_migration::MigrationGenerationOutcome::Generated(generated) =
                type_bridge_schema_migration::generate_next_migration(
                    &graph,
                    &type_bridge_schema_migration::MigrationGenerationRequest {
                        app_label: workspace.config().app_label().as_str(),
                        base_name: "initial",
                        genesis_source: &genesis,
                        desired: workspace.declared_schema(),
                        context: &context,
                    },
                )
                .expect("the retired history authors offline")
            else {
                panic!("expected a migration")
            };
            fs::write(
                history_directory.join(generated.file_name()),
                generated.canonical_bytes(),
            )
            .expect("manifest writes");
            fs::write(
                history_directory.join(generated.preview_file_name()),
                type_bridge_schema_migration::render_migration_preview(
                    generated.manifest(),
                    &context,
                )
                .expect("preview renders"),
            )
            .expect("preview writes");
        }
        let workspace = load_workspace(&manifest).expect("workspace loads");
        (directory, manifest, workspace)
    }

    /// Record the bridge 2.3.x `migration upgrade-profile` authored.
    fn bridge_retired_history(directory: &Path, workspace: &TypeBridgeWorkspace) {
        let history = type_bridge_schema_migration::MigrationDirectory::open_ambient(
            &directory.join("migrations/v2"),
        )
        .expect("history opens");
        let genesis = workspace.migration_genesis().expect("genesis");
        let type_bridge_schema_migration::MigrationProfileUpgrade::Pending {
            graph,
            from,
            parent,
        } = type_bridge_schema_migration::discover_history_for_profile_upgrade_in(
            &history,
            &genesis,
            workspace.delta_context(),
        )
        .expect("the retired history needs a bridge")
        else {
            panic!("the retired history carries no bridge")
        };
        let id = type_bridge_contract::migration::MigrationId::new(
            "commandtest",
            "0002_profile_upgrade_typedb_3_13_6",
        )
        .expect("bridge id");
        let parent_schema = graph.manifest(&parent).expect("parent").target_schema();
        let draft =
            type_bridge_schema_migration::SchemaMigrationDraft::profile_bridge(id, parent, from)
                .expect("bridge draft");
        let bridge = type_bridge_schema_migration::build_verified_manifest(
            draft,
            (parent_schema, workspace.delta_context()),
        )
        .expect("bridge builds");
        fs::write(
            directory.join("migrations/v2/0002_profile_upgrade_typedb_3_13_6.tbmigration.json"),
            type_bridge_schema_migration::encode_verified_manifest(&bridge).expect("encodes"),
        )
        .expect("bridge writes");
        fs::write(
            directory.join("migrations/v2/0002_profile_upgrade_typedb_3_13_6.typeql"),
            b"\n",
        )
        .expect("preview writes");
    }

    fn upgrade(to: &str, name: Option<&str>) -> ConnectedAction {
        ConnectedAction::UpgradeProfile {
            to: to.to_owned(),
            name: name.map(str::to_owned),
        }
    }

    fn canonical_files(directory: &Path) -> Vec<String> {
        let mut names = fs::read_dir(directory.join("migrations/v2"))
            .expect("migration directory lists")
            .map(|entry| {
                entry
                    .expect("migration entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| name.ends_with(".tbmigration.json"))
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    fn assert_before_credentials(error: &str) {
        assert!(
            !error.contains("credential environment variable") && !error.contains("cannot connect"),
            "the refusal ran after external setup: {error}"
        );
    }

    #[test]
    fn upgrade_profile_grammar_requires_environment_and_target() {
        assert!(
            Cli::try_parse_from([
                "type-bridge",
                "migration",
                "upgrade-profile",
                "--to",
                NEW_PROFILE,
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from([
                "type-bridge",
                "migration",
                "upgrade-profile",
                "--environment",
                "live",
            ])
            .is_err()
        );
        let cli = Cli::try_parse_from([
            "type-bridge",
            "migration",
            "upgrade-profile",
            "--environment",
            "live",
            "--to",
            NEW_PROFILE,
            "--name",
            "line-313",
        ])
        .expect("explicit upgrade grammar parses");
        let Command::Migration {
            command:
                MigrationCommand::UpgradeProfile {
                    environment,
                    to,
                    name,
                },
        } = cli.command
        else {
            panic!("upgrade-profile parsed into another command")
        };
        assert_eq!(environment, "live");
        assert_eq!(to, NEW_PROFILE);
        assert_eq!(name.as_deref(), Some("line-313"));

        let help = <Cli as clap::CommandFactory>::command()
            .find_subcommand_mut("migration")
            .expect("migration command")
            .render_help()
            .to_string();
        assert!(help.contains("upgrade-profile"), "{help}");
    }

    #[test]
    fn upgrade_profile_refuses_targets_before_credentials_or_writes() {
        let (directory, _, workspace) = profiled_history(OLD_PROFILE);
        let before = canonical_files(directory.path());

        for target in ["typedb-9.9.9/v1", OLD_PROFILE] {
            let unknown = run_connected(&workspace, "dev", upgrade(target, None))
                .expect_err("a target without connected migrations is refused");
            assert!(
                unknown.contains("migration_typedb_semantic_profile_unsupported"),
                "{unknown}"
            );
            assert_before_credentials(&unknown);
        }

        let (same_directory, _, same) = profiled_history(NEW_PROFILE);
        let error = run_connected(&same, "dev", upgrade(NEW_PROFILE, None))
            .expect_err("a history on the workspace profile is refused");
        assert!(
            error.contains("migration_upgrade_profile_same_profile"),
            "{error}"
        );
        assert_before_credentials(&error);
        assert_eq!(
            canonical_files(same_directory.path()),
            ["0001_initial.tbmigration.json"]
        );

        assert_eq!(canonical_files(directory.path()), before);
    }

    #[test]
    fn upgrade_profile_refuses_to_bridge_a_retired_history() {
        let (directory, _, workspace) = profiled_history(OLD_PROFILE);
        for name in [None, Some("line-313")] {
            let error = run_connected(&workspace, "dev", upgrade(NEW_PROFILE, name))
                .expect_err("this release does not bridge a retired history");
            assert!(
                error.contains("migration_upgrade_profile_retired_history"),
                "{error}"
            );
            assert!(
                error.contains(
                    "hint: run TypeBridge 2.3.x `migration upgrade-profile --environment <env> --to typedb-3.13.6/v1` first"
                ),
                "{error}"
            );
            assert_before_credentials(&error);
            assert_eq!(
                canonical_files(directory.path()),
                ["0001_initial.tbmigration.json"]
            );
        }
    }

    #[test]
    fn unbridged_retired_history_names_the_2_3_upgrade_in_its_refusal() {
        let (_directory, manifest, workspace) = profiled_history(OLD_PROFILE);
        let hint = "hint: run TypeBridge 2.3.x `migration upgrade-profile --environment <env> --to typedb-3.13.6/v1` first";

        let plan = run(&Cli {
            manifest,
            command: Command::Migration {
                command: MigrationCommand::Plan,
            },
        })
        .expect_err("plan refuses an unbridged older history");
        assert!(
            plan.contains("migration_history_profile_upgrade_required"),
            "{plan}"
        );
        assert!(plan.contains(hint), "{plan}");

        for action in [
            ConnectedAction::Apply {
                approvals: Vec::new(),
            },
            ConnectedAction::Verify,
        ] {
            let error = run_connected(&workspace, "dev", action)
                .expect_err("connected commands refuse an unbridged older history");
            assert!(error.contains(hint), "{error}");
            assert_before_credentials(&error);
        }
    }

    #[test]
    fn a_history_bridged_by_2_3_replays_and_continues() {
        let (directory, manifest, workspace) = profiled_history(OLD_PROFILE);
        bridge_retired_history(directory.path(), &workspace);
        let bridge = directory
            .path()
            .join("migrations/v2/0002_profile_upgrade_typedb_3_13_6.tbmigration.json");
        let published = fs::read(&bridge).expect("bridge");
        let preview = directory
            .path()
            .join("migrations/v2/0002_profile_upgrade_typedb_3_13_6.typeql");

        // The bridged history is ordinary; upgrade-profile only re-renders
        // the bridge preview before it records the bridge live.
        let plan = workspace
            .migration_plan_in(
                &workspace
                    .open_migration_directory()
                    .expect("migration directory"),
                &BTreeSet::new(),
            )
            .expect("the bridged history plans under the new profile");
        assert_eq!(plan.len(), 2);
        assert!(!plan[1].reversible());
        fs::write(&preview, b"tampered review artifact").unwrap();
        let error = run_connected(&workspace, "dev", upgrade(NEW_PROFILE, None)).unwrap_err();
        assert!(error.contains("credential environment variable"), "{error}");
        assert_eq!(fs::read(&preview).unwrap(), b"\n");
        assert_eq!(fs::read(&bridge).unwrap(), published);

        // The next authored migration continues after the bridge.
        fs::write(
            directory.path().join("schema/fragments/model.yaml"),
            "format: typebridge.schema/v2\nentities: {person: {}, company: {}}\n",
        )
        .expect("schema evolves");
        run(&Cli {
            manifest,
            command: Command::Migration {
                command: MigrationCommand::Make {
                    name: "company".to_owned(),
                    backfill_intent: None,
                    data_step: Vec::new(),
                },
            },
        })
        .expect("make continues after the bridge");
        assert!(
            directory
                .path()
                .join("migrations/v2/0003_company.tbmigration.json")
                .is_file()
        );
    }

    /// Publish a bridge as `migration upgrade-profile` does from an active
    /// older profile. The retired 3.12.1 history stands in for one: with a
    /// single active profile no history reaches this branch otherwise.
    fn publish_bridge_from_an_active_profile(
        workspace: &TypeBridgeWorkspace,
        name: Option<&str>,
    ) -> Result<ProfileUpgradeBridge, String> {
        publish_profile_upgrade_bridge_from(
            workspace,
            &workspace
                .open_migration_directory()
                .expect("migration directory"),
            name,
            |_| false,
        )
    }

    #[test]
    fn upgrade_profile_names_the_bridge_like_make() {
        let (directory, _, workspace) = profiled_history(OLD_PROFILE);
        publish_bridge_from_an_active_profile(&workspace, Some("line-313"))
            .expect("the named bridge publishes");
        assert_eq!(
            canonical_files(directory.path()),
            [
                "0001_initial.tbmigration.json",
                "0002_line-313.tbmigration.json",
            ]
        );
        assert!(
            directory
                .path()
                .join("migrations/v2/0002_line-313.typeql")
                .is_file()
        );

        let (directory, _, workspace) = profiled_history(OLD_PROFILE);
        publish_bridge_from_an_active_profile(&workspace, Some("Bad Name"))
            .err()
            .expect("an invalid name is refused");
        assert_eq!(
            canonical_files(directory.path()),
            ["0001_initial.tbmigration.json"]
        );
        assert!(
            !directory
                .path()
                .join("migrations/v2/0002_Bad Name.typeql")
                .exists()
        );
    }

    #[test]
    fn upgrade_profile_publishes_the_bridge_once_before_connecting() {
        let (directory, _, workspace) = profiled_history(OLD_PROFILE);
        let bridge = directory
            .path()
            .join("migrations/v2/0002_profile_upgrade_typedb_3_13_6.tbmigration.json");
        publish_bridge_from_an_active_profile(&workspace, None).expect("the bridge publishes");
        let published = fs::read(&bridge).expect("the bridge is published");
        let preview = directory
            .path()
            .join("migrations/v2/0002_profile_upgrade_typedb_3_13_6.typeql");
        assert_eq!(fs::read(&preview).unwrap(), b"\n");

        // The bridged history is ordinary again; a retry reuses the bridge.
        let error = run_connected(&workspace, "dev", upgrade(NEW_PROFILE, Some("again")))
            .expect_err("the fixture has no credentials");
        assert!(error.contains("credential environment variable"), "{error}");
        assert_eq!(
            canonical_files(directory.path()),
            [
                "0001_initial.tbmigration.json",
                "0002_profile_upgrade_typedb_3_13_6.tbmigration.json",
            ]
        );
        assert_eq!(fs::read(&bridge).expect("bridge"), published);
        fs::remove_file(&preview).unwrap();
        let directory_authority = workspace.open_migration_directory().unwrap();
        let mismatch = workspace
            .migration_plan_in(&directory_authority, &BTreeSet::new())
            .unwrap_err();
        assert!(mismatch.to_string().contains("migration upgrade-profile"));
        for check in [true, false] {
            let mismatch = workspace
                .migration_regenerate_previews_in(&directory_authority, check)
                .unwrap_err();
            assert!(mismatch.to_string().contains("migration upgrade-profile"));
            assert!(!preview.exists());
            assert_eq!(fs::read(&bridge).unwrap(), published);
        }
        let error = run_connected(&workspace, "dev", upgrade(NEW_PROFILE, None)).unwrap_err();
        assert!(error.contains("credential environment variable"), "{error}");
        assert_eq!(fs::read(&preview).unwrap(), b"\n");
    }
}
