//! Joining two divergent history heads, the library half of `migration merge`.
//!
//! Each head that needs work gets an *arm*: an ordinary manifest whose steps
//! transplant the other head's migrations onto it, in order and with their
//! backfills and data steps, and end at the workspace's declared schema. A
//! step-free join (format v2) names the arms, so a database at either head
//! applies its own arm and then the join.

use std::collections::BTreeSet;

use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticCategory};
use type_bridge_contract::migration::{MigrationId, MigrationStep, MigrationStepId};
use type_bridge_contract::migration_backfill::AttributeBackfillPlan;
use type_bridge_contract::migration_data::{DataProgram, DataStep};
use type_bridge_contract::schema::DeclaredSchema;
use type_bridge_schema::{ManagedDeltaContext, managed_schema_state};

use crate::function_dependencies::apply_delta;
use crate::generate::{
    GeneratedMigration, allocate_migration_name, author_delta_segment, failure, next_ordinal,
    require_app_label, unnumbered_name, verify_steps,
};
use crate::history::{MigrationHistoryGraph, MigrationMergeBase, display_id};
use crate::manifest::{SchemaMigrationDraft, build_verified_manifest, delta_diagnostic};
use crate::merge::{
    MigrationMergeError, SchemaMergeKey, SchemaMergeReport, merge_declared_schemas, merged_schema,
};

/// Inputs joining two heads of one application lineage.
#[derive(Clone, Copy, Debug)]
pub struct MigrationMergeRequest<'a> {
    /// Durable application label binding the migration lineage.
    pub app_label: &'a str,
    /// Author-supplied descriptive name; the ordinal prefix is allocated.
    pub base_name: &'a str,
    /// The two heads to join, from [`select_merge_heads`].
    pub heads: &'a [MigrationId; 2],
    /// Exact declared genesis of the history.
    pub genesis_source: &'a DeclaredSchema,
    /// The workspace's declared schema: the merged result.
    pub desired: &'a DeclaredSchema,
    /// The dropped or undecided changes dropped on purpose, by report key
    /// (see [`merge_declared_schemas`]).
    pub accepted_drops: &'a BTreeSet<String>,
    /// Managed scope, semantic profile, and available capabilities.
    pub context: &'a ManagedDeltaContext,
}

/// A verified merge ready to publish, with its review report.
#[derive(Clone, Debug)]
pub struct GeneratedMerge {
    heads: [MigrationId; 2],
    base: MigrationMergeBase,
    arms: Vec<GeneratedMigration>,
    join: GeneratedMigration,
    join_preview: String,
    report: SchemaMergeReport,
    opaque_transplants: Vec<(MigrationId, MigrationStepId)>,
}

impl GeneratedMerge {
    /// Return the joined heads in identity order ("ours", then "theirs").
    pub const fn heads(&self) -> &[MigrationId; 2] {
        &self.heads
    }

    /// Return the three-way merge base.
    pub const fn base(&self) -> &MigrationMergeBase {
        &self.base
    }

    /// Return the arms in head order. A head that needs no step has none;
    /// the join names it directly.
    pub fn arms(&self) -> &[GeneratedMigration] {
        &self.arms
    }

    /// Return the join; publish it after the arms.
    pub const fn join(&self) -> &GeneratedMigration {
        &self.join
    }

    /// Return the join's review preview, as [`render_join_preview`] renders it.
    pub fn join_preview(&self) -> &str {
        &self.join_preview
    }

    /// Return the classification of every changed key.
    pub const fn report(&self) -> &SchemaMergeReport {
        &self.report
    }

    /// Return the arm steps whose TypeQL or user programs were copied
    /// verbatim onto a schema they were not written for.
    pub fn opaque_transplants(&self) -> &[(MigrationId, MigrationStepId)] {
        &self.opaque_transplants
    }
}

/// Choose the two heads a merge joins, in identity order.
///
/// `requested` must name two distinct heads of `graph`; without it the
/// history must have exactly two heads. Refusals: one head or none,
/// `migration_merge_not_divergent`; more than two heads and none named, or a
/// named migration that is not a distinct head, `migration_merge_heads_required`
/// (with the `heads`); a named identity outside history,
/// `migration_merge_unknown_head`.
pub fn select_merge_heads(
    graph: &MigrationHistoryGraph,
    requested: Option<&[MigrationId; 2]>,
) -> Result<[MigrationId; 2], Diagnostic> {
    let heads = graph.heads();
    let heads_required = || {
        failure(
            DiagnosticCategory::InvalidContract,
            "migration_merge_heads_required",
            "a merge joins exactly two distinct history heads",
        )
        .with_detail("heads", heads.iter().map(display_id).collect::<Vec<_>>())
    };
    let mut pair = match (requested, heads) {
        (Some(pair), _) => {
            for id in pair {
                if graph.manifest(id).is_none() {
                    return Err(failure(
                        DiagnosticCategory::InvalidContract,
                        "migration_merge_unknown_head",
                        "merge head is outside verified history",
                    )
                    .with_detail("migration_id", display_id(id)));
                }
                if !heads.contains(id) {
                    return Err(heads_required().with_detail("migration_id", display_id(id)));
                }
            }
            if pair[0] == pair[1] {
                return Err(heads_required());
            }
            pair.clone()
        }
        (None, [first, second]) => [first.clone(), second.clone()],
        (None, [] | [_]) => {
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_merge_not_divergent",
                "the history has at most one head; there is nothing to merge",
            ));
        }
        (None, _) => return Err(heads_required()),
    };
    pair.sort();
    Ok(pair)
}

/// Author the arms and the join that merge two divergent heads.
///
/// The base is [`MigrationHistoryGraph::merge_base`]; the workspace schema is
/// checked with [`merge_declared_schemas`]: a dropped or undecided change
/// that `accepted_drops` does not name refuses with
/// [`MigrationMergeError::Refused`]. For each head (in identity order) the
/// other head's exclusive path (its apply path from a database holding the
/// common ancestors of both heads) is transplanted step by step:
///
/// - a schema step moves the arm to the per-key merge of the base, this
///   head's target and the other side after that step, where a conflicting,
///   structural or accepted key takes the workspace's value; the arm authors that move
///   as `make` would (assertions, then the delta with its verified reverse).
///   A merged schema that does not validate is skipped and reached later;
/// - a backfill or query-plan program is re-bound to the arm's schema at
///   that point; TypeQL and user programs are copied verbatim and listed in
///   [`GeneratedMerge::opaque_transplants`];
/// - assertions are dropped and re-derived for every delta the arm authors.
///
/// A final `resolve-schema-delta` brings the arm to the workspace schema.
/// The `k`-th transplanted manifest's steps are named `t<k>-<step id>`, a
/// delta's assertions `<delta id>-assert-<operation>-<n>`. Arms are named
/// `NNNN_<base>-arm-<i>` and the join `NNNN_<base>`, `NNNN` allocated once. A
/// head that needs no step gets no arm. Every arm and the join are verified
/// from their exact source states and the merged history is validated as a
/// graph. A step that cannot be re-bound is `migration_merge_step_unbindable`;
/// a move no delta can express is `migration_merge_arm_unrepresentable`; heads
/// on another semantic profile than `context` are
/// `migration_merge_profile_divergence`. Pure: nothing is written.
pub fn generate_merge_migration(
    graph: &MigrationHistoryGraph,
    request: &MigrationMergeRequest<'_>,
) -> Result<GeneratedMerge, MigrationMergeError> {
    require_app_label(graph, request.app_label)?;
    let heads = select_merge_heads(graph, Some(request.heads))?;
    let manifest = |id: &MigrationId| graph.manifest(id).expect("a selected head is in history");
    for head in &heads {
        let profile = manifest(head).semantic_profile().id();
        if profile != request.context.semantic_profile() {
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_merge_profile_divergence",
                "a merged head is on another semantic profile than the workspace",
            )
            .with_detail("migration_id", display_id(head))
            .with_detail("profile", profile.as_str().to_owned())
            .into());
        }
    }
    let base = graph.merge_base(&heads[0], &heads[1])?;
    let base_schema = match &base {
        MigrationMergeBase::Genesis => request.genesis_source,
        MigrationMergeBase::Migration(id) => manifest(id).target_schema(),
    };
    let targets = [&heads[0], &heads[1]].map(|head| manifest(head).target_schema());
    let report = merge_declared_schemas(
        base_schema,
        targets[0],
        targets[1],
        request.desired,
        request.accepted_drops,
        request.context,
    )?;

    let name = allocate_migration_name(graph, request.base_name);
    let join_id = MigrationId::new(request.app_label, name.clone())?;
    let arm_id = |index: usize| MigrationId::new(request.app_label, format!("{name}-arm-{index}"));
    let arm_ids = [arm_id(1)?, arm_id(2)?];
    if std::iter::once(&join_id)
        .chain(&arm_ids)
        .any(|id| graph.manifest(id).is_some())
    {
        return Err(failure(
            DiagnosticCategory::InvalidContract,
            "migration_generation_duplicate_name",
            "allocated migration identity already exists in verified history",
        )
        .into());
    }

    let unkept = report.unkept();
    let mut arms = Vec::new();
    let mut parents = Vec::new();
    let mut opaque_transplants = Vec::new();
    // The common ancestors are parent-closed and end at the base, so the
    // walk from there passes an earlier join through the parent above the
    // base, never through a branch this head already holds.
    let common = graph
        .lineage(&heads[0])
        .intersection(&graph.lineage(&heads[1]))
        .cloned()
        .collect::<BTreeSet<_>>();
    for (index, head) in heads.iter().enumerate() {
        let path = graph.plan_apply(&common, &BTreeSet::from([heads[1 - index].clone()]))?;
        let transplant = Transplant {
            graph,
            base: base_schema,
            workspace: request.desired,
            unkept: &unkept,
            context: request.context,
            head,
            start: targets[index],
        };
        let (steps, opaque) = transplant.onto(&path)?;
        if steps.is_empty() {
            parents.push(head.clone());
            continue;
        }
        let arm_id = arm_ids[index].clone();
        let draft = SchemaMigrationDraft::new(arm_id.clone(), vec![head.clone()], steps)?;
        arms.push(build_verified_manifest(
            draft,
            (targets[index], request.context),
        )?);
        opaque_transplants.extend(opaque.into_iter().map(|step| (arm_id.clone(), step)));
        parents.push(arm_id);
    }

    let first = parents.iter().min().expect("a merge has two parents");
    let first_target = arms.iter().find(|arm| arm.id() == first).map_or_else(
        || manifest(first).target_schema(),
        |arm| arm.target_schema(),
    );
    let join = build_verified_manifest(
        SchemaMigrationDraft::join(join_id.clone(), parents)?,
        (first_target, request.context),
    )?;
    // Exact states on every edge: each arm and the join continue their parents.
    let merged = MigrationHistoryGraph::from_verified(
        graph
            .manifests()
            .map(|(_, manifest)| manifest.clone())
            .chain(arms.iter().cloned())
            .chain([join.clone()]),
    )?;
    let join_preview =
        render_join_preview(&merged, &join_id, request.genesis_source, request.context)?;
    Ok(GeneratedMerge {
        heads,
        base,
        arms: arms
            .into_iter()
            .map(GeneratedMigration::new)
            .collect::<Result<_, _>>()?,
        join: GeneratedMigration::new(join)?,
        join_preview,
        report,
        opaque_transplants,
    })
}

/// Inputs moving an unpublished branch onto another head.
#[derive(Clone, Copy, Debug)]
pub struct MigrationRebaseRequest<'a> {
    /// Durable application label binding the migration lineage.
    pub app_label: &'a str,
    /// The head the branch moves onto.
    pub onto: &'a MigrationId,
    /// The head of the branch, from [`select_rebase_branch`].
    pub branch: &'a MigrationId,
    /// The migrations each named environment holds, by name: its applied
    /// set and those of an open plan. None may be a branch migration.
    pub environments: &'a [(&'a str, &'a BTreeSet<MigrationId>)],
    /// Exact declared genesis of the history.
    pub genesis_source: &'a DeclaredSchema,
    /// The workspace's declared schema, the resolution of every conflict.
    pub desired: &'a DeclaredSchema,
    /// The dropped or undecided changes dropped on purpose, by report key
    /// (see [`merge_declared_schemas`]).
    pub accepted_drops: &'a BTreeSet<String>,
    /// Managed scope, semantic profile, and available capabilities.
    pub context: &'a ManagedDeltaContext,
}

/// One rebased migration and the migration it replaces.
#[derive(Clone, Debug)]
pub struct RebasedMigration {
    migration: GeneratedMigration,
    replaces: MigrationId,
}

impl RebasedMigration {
    /// Return the new migration.
    pub const fn migration(&self) -> &GeneratedMigration {
        &self.migration
    }

    /// Return the branch migration it replaces.
    pub const fn replaces(&self) -> &MigrationId {
        &self.replaces
    }
}

/// A verified rebase ready to publish, with its review report.
#[derive(Clone, Debug)]
pub struct GeneratedRebase {
    onto: MigrationId,
    branch: MigrationId,
    base: MigrationMergeBase,
    removed: Vec<MigrationId>,
    migrations: Vec<RebasedMigration>,
    skipped: Vec<MigrationId>,
    report: SchemaMergeReport,
    opaque_transplants: Vec<(MigrationId, MigrationStepId)>,
    reaches_workspace: bool,
}

impl GeneratedRebase {
    /// Return the head the branch moved onto.
    pub const fn onto(&self) -> &MigrationId {
        &self.onto
    }

    /// Return the former branch head.
    pub const fn branch(&self) -> &MigrationId {
        &self.branch
    }

    /// Return the three-way merge base (the fork point).
    pub const fn base(&self) -> &MigrationMergeBase {
        &self.base
    }

    /// Return the branch migrations the rebase replaces, in order; delete
    /// them after publishing [`Self::migrations`], the last first.
    pub fn removed(&self) -> &[MigrationId] {
        &self.removed
    }

    /// Return the rebased migrations in order, the first a child of
    /// [`Self::onto`].
    pub fn migrations(&self) -> &[RebasedMigration] {
        &self.migrations
    }

    /// Return the branch migrations whose replay has no step.
    pub fn skipped(&self) -> &[MigrationId] {
        &self.skipped
    }

    /// Return the classification of every changed key.
    pub const fn report(&self) -> &SchemaMergeReport {
        &self.report
    }

    /// Return the rebased steps whose TypeQL or user programs were copied
    /// verbatim onto a schema they were not written for.
    pub fn opaque_transplants(&self) -> &[(MigrationId, MigrationStepId)] {
        &self.opaque_transplants
    }

    /// Return whether the rebased head reaches the workspace schema; when it
    /// does not, author the rest with `migration make`.
    pub const fn reaches_workspace(&self) -> bool {
        self.reaches_workspace
    }
}

/// Choose the branch a rebase moves onto `onto`.
///
/// `onto` and the branch must be distinct heads; without `branch` the
/// history must have exactly one other head. Refusals:
/// `migration_rebase_unknown_migration` (an identity outside history) and
/// `migration_rebase_heads_required` (with the `heads`).
pub fn select_rebase_branch(
    graph: &MigrationHistoryGraph,
    onto: &MigrationId,
    branch: Option<&MigrationId>,
) -> Result<MigrationId, Diagnostic> {
    let heads = graph.heads();
    let heads_required = || {
        failure(
            DiagnosticCategory::InvalidContract,
            "migration_rebase_heads_required",
            "a rebase moves one history head onto another",
        )
        .with_detail("heads", heads.iter().map(display_id).collect::<Vec<_>>())
    };
    for id in std::iter::once(onto).chain(branch) {
        if graph.manifest(id).is_none() {
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_rebase_unknown_migration",
                "rebase names a migration outside verified history",
            )
            .with_detail("migration_id", display_id(id)));
        }
        if !heads.contains(id) {
            return Err(heads_required().with_detail("migration_id", display_id(id)));
        }
    }
    let branch = match branch {
        Some(branch) => branch.clone(),
        None => match heads
            .iter()
            .filter(|head| *head != onto)
            .collect::<Vec<_>>()[..]
        {
            [branch] => branch.clone(),
            _ => return Err(heads_required()),
        },
    };
    if &branch == onto {
        return Err(heads_required());
    }
    Ok(branch)
}

/// Author the rebase of `branch` onto `onto`, replacing the branch.
///
/// The branch is the branch head and its ancestors that are not `onto` or
/// its ancestors; it must be a chain of single-parent ordinary migrations
/// (`migration_rebase_nonlinear_branch`) of which no environment has applied
/// one (`migration_rebase_branch_applied`, with the `environment`, the
/// `migrations` and a `hint`). The workspace is checked against the fork
/// point, `onto` and the branch head as for a merge, so a dropped or
/// undecided change that `accepted_drops` does not name refuses with
/// [`MigrationMergeError::Refused`]. Each branch migration is
/// then transplanted alone onto `onto`, in order, as a merge transplants a
/// path (keeping its step ids), without a final resolution: a rebased
/// migration replays its original, and an unreached workspace schema is left
/// to `migration make` ([`GeneratedRebase::reaches_workspace`]). Rebased
/// migrations keep their base name with a new ordinal, allocated after the
/// largest of the whole history so no removed identity returns; one with no
/// step is skipped. The rebased history is validated as a graph. Pure:
/// nothing is written or deleted.
pub fn generate_rebase(
    graph: &MigrationHistoryGraph,
    request: &MigrationRebaseRequest<'_>,
) -> Result<GeneratedRebase, MigrationMergeError> {
    require_app_label(graph, request.app_label)?;
    let onto = request.onto;
    let branch = select_rebase_branch(graph, onto, Some(request.branch))?;
    let manifest = |id: &MigrationId| {
        graph
            .manifest(id)
            .expect("a rebased migration is in history")
    };
    let (kept, moved) = (graph.lineage(onto), graph.lineage(&branch));
    let removed = graph
        .topological_order()
        .iter()
        .filter(|id| moved.contains(*id) && !kept.contains(*id))
        .cloned()
        .collect::<Vec<_>>();
    for (index, id) in removed.iter().enumerate() {
        let candidate = manifest(id);
        let linear = match candidate.parents() {
            [parent] => index == 0 || parent == &removed[index - 1],
            _ => false,
        };
        if !linear
            || candidate.is_join()
            || candidate.is_profile_bridge()
            || candidate.is_legacy_bridge()
        {
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_rebase_nonlinear_branch",
                "a rebased branch is a chain of single-parent ordinary migrations",
            )
            .with_detail("migration_id", display_id(id))
            .into());
        }
    }
    for (environment, applied) in request.environments {
        let applied = removed
            .iter()
            .filter(|id| applied.contains(*id))
            .map(display_id)
            .collect::<Vec<_>>();
        if !applied.is_empty() {
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_rebase_branch_applied",
                "an environment holds a migration of the rebased branch, applied or in an open plan",
            )
            .with_detail("environment", (*environment).to_owned())
            .with_detail("migrations", applied)
            .with_detail(
                "hint",
                "roll the branch back there with `type-bridge migration rollback --remove \
                 <app/name> --execute`, or join the heads with `type-bridge migration merge`",
            )
            .into());
        }
    }
    for head in [onto, &branch] {
        let profile = manifest(head).semantic_profile().id();
        if profile != request.context.semantic_profile() {
            return Err(failure(
                DiagnosticCategory::InvalidContract,
                "migration_merge_profile_divergence",
                "a rebased head is on another semantic profile than the workspace",
            )
            .with_detail("migration_id", display_id(head))
            .with_detail("profile", profile.as_str().to_owned())
            .into());
        }
    }
    let base = graph.merge_base(onto, &branch)?;
    let base_schema = match &base {
        MigrationMergeBase::Genesis => request.genesis_source,
        MigrationMergeBase::Migration(id) => manifest(id).target_schema(),
    };
    let start = manifest(onto).target_schema();
    let report = merge_declared_schemas(
        base_schema,
        start,
        manifest(&branch).target_schema(),
        request.desired,
        request.accepted_drops,
        request.context,
    )?;
    let unkept = report.unkept();
    let transplant = Transplant {
        graph,
        base: base_schema,
        workspace: request.desired,
        unkept: &unkept,
        context: request.context,
        head: onto,
        start,
    };

    let mut ordinal = next_ordinal(graph);
    let mut parent = (onto.clone(), start.clone());
    let mut current = start.clone();
    let (mut migrations, mut skipped, mut opaque_transplants) =
        (Vec::new(), Vec::new(), Vec::new());
    for id in &removed {
        let mut opaque = Vec::new();
        let steps = transplant.replay(id, "", &mut current, &mut opaque)?;
        if steps.is_empty() {
            skipped.push(id.clone());
            continue;
        }
        let rebased = MigrationId::new(
            request.app_label,
            format!("{ordinal:04}_{}", unnumbered_name(id.name().as_str())),
        )?;
        ordinal = ordinal.saturating_add(1);
        let draft = SchemaMigrationDraft::new(rebased.clone(), vec![parent.0], steps)?;
        let verified = build_verified_manifest(draft, (&parent.1, request.context))?;
        opaque_transplants.extend(opaque.into_iter().map(|step| (rebased.clone(), step)));
        parent = (rebased, verified.target_schema().clone());
        migrations.push(RebasedMigration {
            migration: GeneratedMigration::new(verified)?,
            replaces: id.clone(),
        });
    }
    // Exact states on every edge of the rebased history.
    MigrationHistoryGraph::from_verified(
        graph
            .manifests()
            .filter(|(id, _)| !removed.contains(id))
            .map(|(_, manifest)| manifest.clone())
            .chain(
                migrations
                    .iter()
                    .map(|rebased| rebased.migration.manifest().clone()),
            ),
    )?;
    let reaches_workspace = managed_schema_state(&parent.1, request.context)
        .map_err(delta_diagnostic)?
        == managed_schema_state(request.desired, request.context).map_err(delta_diagnostic)?;
    Ok(GeneratedRebase {
        onto: onto.clone(),
        branch,
        base,
        removed,
        migrations,
        skipped,
        report,
        opaque_transplants,
        reaches_workspace,
    })
}

/// Render the review-only preview of a join: comments naming its parents,
/// the merged heads, the base and the merge report.
///
/// A parent named `<join name>-arm-<n>` with one parent is an arm and its
/// parent is a merged head; any other parent is itself a merged head. With
/// two merged heads the report is recomputed from history (the join's target
/// is the workspace schema the merge checked), so the preview is a pure
/// function of the history, the genesis and `context`.
pub fn render_join_preview(
    graph: &MigrationHistoryGraph,
    join: &MigrationId,
    genesis: &DeclaredSchema,
    context: &ManagedDeltaContext,
) -> Result<String, Diagnostic> {
    let manifest = graph
        .manifest(join)
        .filter(|manifest| manifest.is_join())
        .ok_or_else(|| {
            failure(
                DiagnosticCategory::InvalidContract,
                "migration_preview_not_a_join",
                "join preview requested for a migration that is not a join in history",
            )
        })?;
    let arm_prefix = format!("{}-arm-", join.name().as_str());
    let mut parents = Vec::new();
    let mut heads = Vec::new();
    for parent in manifest.parents() {
        let ordinal = parent.name().as_str().strip_prefix(&arm_prefix);
        let arm_head = match graph.manifest(parent).map(|arm| arm.parents()) {
            Some([head])
                if ordinal.is_some_and(|ordinal| {
                    !ordinal.is_empty() && ordinal.bytes().all(|byte| byte.is_ascii_digit())
                }) =>
            {
                Some(head)
            }
            _ => None,
        };
        parents.push(match arm_head {
            Some(head) => format!(
                "-- arm {} brings {} to the merged schema",
                display_id(parent),
                display_id(head)
            ),
            None => format!(
                "-- head {} is already at the merged schema",
                display_id(parent)
            ),
        });
        heads.push(arm_head.unwrap_or(parent).clone());
    }
    heads.sort();
    let mut lines = vec![format!(
        "-- join {}: no steps; a database applies one parent, then the join",
        display_id(join)
    )];
    let [ours, theirs] = heads.as_slice() else {
        lines.extend(parents);
        return Ok(format!("{}\n", lines.join("\n")));
    };
    let base = graph.merge_base(ours, theirs)?;
    let base_schema = match &base {
        MigrationMergeBase::Genesis => {
            lines.push("-- base: genesis".to_owned());
            genesis
        }
        MigrationMergeBase::Migration(id) => {
            lines.push(format!("-- base: {}", display_id(id)));
            graph
                .manifest(id)
                .expect("the base is in history")
                .target_schema()
        }
    };
    lines.push(format!("-- ours: {}", display_id(ours)));
    lines.push(format!("-- theirs: {}", display_id(theirs)));
    lines.extend(parents);
    let target = |id: &MigrationId| {
        graph
            .manifest(id)
            .expect("a head is in history")
            .target_schema()
    };
    let report = match merge_declared_schemas(
        base_schema,
        target(ours),
        target(theirs),
        manifest.target_schema(),
        &BTreeSet::new(),
        context,
    ) {
        Ok(report) => report,
        // The join exists, so its merge accepted every blocking entry.
        Err(MigrationMergeError::Refused(report)) => report.into_merged(),
        Err(MigrationMergeError::Contract(diagnostic)) => return Err(diagnostic),
    };
    if report.entries().is_empty() {
        lines.push("-- report: no key changed".to_owned());
    } else {
        lines.push("-- report:".to_owned());
        lines.extend(
            report
                .to_string()
                .lines()
                .map(|line| format!("--   {line}")),
        );
    }
    Ok(format!("{}\n", lines.join("\n")))
}

/// Replays one side's migrations onto another head (5.5 of the spec).
struct Transplant<'a> {
    graph: &'a MigrationHistoryGraph,
    base: &'a DeclaredSchema,
    workspace: &'a DeclaredSchema,
    /// The changes the workspace does not keep and no step re-applies.
    unkept: &'a BTreeSet<SchemaMergeKey>,
    context: &'a ManagedDeltaContext,
    /// The head the replayed steps continue, and its target schema.
    head: &'a MigrationId,
    start: &'a DeclaredSchema,
}

impl Transplant<'_> {
    /// Return the steps bringing the head through `path` to the workspace
    /// schema, the `k`-th manifest's steps prefixed `t<k>-`, and the steps
    /// copied verbatim.
    fn onto(
        &self,
        path: &[MigrationId],
    ) -> Result<(Vec<MigrationStep>, Vec<MigrationStepId>), Diagnostic> {
        let mut current = self.start.clone();
        let mut steps = Vec::new();
        let mut opaque = Vec::new();
        for (ordinal, id) in path.iter().enumerate() {
            let prefix = format!("t{ordinal}-");
            steps.extend(self.replay(id, &prefix, &mut current, &mut opaque)?);
        }
        let resolve = author_delta_segment(
            &current,
            self.workspace,
            self.context,
            "resolve-schema-delta",
        )
        .map_err(|cause| {
            failure(
                DiagnosticCategory::InvalidContract,
                "migration_merge_arm_unrepresentable",
                "no schema delta can bring the arm to the workspace schema",
            )
            .with_detail("head", display_id(self.head))
            .with_detail("step", "resolve-schema-delta")
            .with_detail("cause", cause.code().as_str().to_owned())
        })?;
        if let Some((segment, _)) = resolve {
            steps.extend(segment);
        }
        Ok((steps, opaque))
    }

    /// Return the steps replaying manifest `id` from `current`, which they
    /// advance; each step id is `prefix` and the original id, and verbatim
    /// copies are added to `opaque`.
    fn replay(
        &self,
        id: &MigrationId,
        prefix: &str,
        current: &mut DeclaredSchema,
        opaque: &mut Vec<MigrationStepId>,
    ) -> Result<Vec<MigrationStep>, Diagnostic> {
        let manifest = self
            .graph
            .manifest(id)
            .expect("a replayed migration is in history");
        let mut side = manifest.source_schema().clone();
        let mut steps = Vec::new();
        for step in manifest.steps() {
            let step_id = format!("{prefix}{}", step.id().as_str());
            let refusal = |code, message, cause: Diagnostic| {
                step_failure(code, message, id, step.id().as_str(), &cause)
                    .with_detail("head", display_id(self.head))
            };
            let unbindable = |cause| {
                refusal(
                    "migration_merge_step_unbindable",
                    "a transplanted step cannot be bound to the merged schema",
                    cause,
                )
            };
            if let Some(delta) = step.as_schema_delta() {
                side = apply_delta(&side, delta.delta(), self.context).map_err(delta_diagnostic)?;
                let Some(target) = merged_schema(
                    self.base,
                    self.start,
                    &side,
                    self.workspace,
                    self.unkept,
                    self.context,
                )?
                else {
                    continue;
                };
                let segment = author_delta_segment(current, &target, self.context, &step_id)
                    .map_err(|cause| {
                        refusal(
                            "migration_merge_arm_unrepresentable",
                            "no schema delta can express a transplanted step",
                            cause,
                        )
                    })?;
                if let Some((segment, reached)) = segment {
                    steps.extend(segment);
                    *current = reached;
                }
            } else if let Some((_, plan)) = step.as_backfill() {
                let rebound = self.rebind_backfill(plan, current, &step_id);
                steps.push(rebound.map_err(unbindable)?);
            } else if let Some(data) = step.as_data() {
                let (rebound, verbatim) = self
                    .rebind_data(data, current, &step_id)
                    .map_err(unbindable)?;
                if verbatim {
                    opaque.push(rebound.id().clone());
                }
                steps.push(rebound);
            }
            // Assertions are re-derived for every delta the transplant authors.
        }
        Ok(steps)
    }

    fn rebind_backfill(
        &self,
        plan: &AttributeBackfillPlan,
        current: &DeclaredSchema,
        step_id: &str,
    ) -> Result<MigrationStep, Diagnostic> {
        let state = managed_schema_state(current, self.context).map_err(delta_diagnostic)?;
        let plan = AttributeBackfillPlan::new(
            plan.owner().clone(),
            plan.source().clone(),
            plan.destination().clone(),
            plan.mode(),
            plan.partition().clone(),
            state.managed_semantic_schema().clone(),
            plan.reverse(),
        )?;
        let step = MigrationStep::backfill(MigrationStepId::new(step_id)?, plan)?;
        verify_steps(vec![step.clone()], current, self.context)?;
        Ok(step)
    }

    /// Re-bind query-plan programs; copy TypeQL and user programs, which the
    /// returned flag reports.
    fn rebind_data(
        &self,
        data: &DataStep,
        current: &DeclaredSchema,
        step_id: &str,
    ) -> Result<(MigrationStep, bool), Diagnostic> {
        let state = managed_schema_state(current, self.context).map_err(delta_diagnostic)?;
        let mut verbatim = false;
        let mut rebind = |program: &DataProgram| -> Result<DataProgram, Diagnostic> {
            match program {
                DataProgram::Plan { plan } => Ok(DataProgram::Plan {
                    plan: Box::new(plan.rebind(state.managed_semantic_schema().clone(), current)?),
                }),
                DataProgram::Typeql { .. } | DataProgram::User { .. } => {
                    verbatim = true;
                    Ok(program.clone())
                }
            }
        };
        let forward = rebind(data.forward())?;
        let reverse = data.reverse().map(&mut rebind).transpose()?;
        let step = MigrationStep::Data(DataStep::new(
            MigrationStepId::new(step_id)?,
            forward,
            reverse,
        )?);
        verify_steps(vec![step.clone()], current, self.context)?;
        Ok((step, verbatim))
    }
}

fn step_failure(
    code: &'static str,
    message: &'static str,
    migration: &MigrationId,
    step: &str,
    cause: &Diagnostic,
) -> Diagnostic {
    failure(DiagnosticCategory::InvalidContract, code, message)
        .with_detail("migration_id", display_id(migration))
        .with_detail("step", step.to_owned())
        .with_detail("cause", cause.code().as_str().to_owned())
}
