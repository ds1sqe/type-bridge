//! Joining two divergent history heads, the library half of `migration merge`.
//!
//! Each head that needs work gets an *arm*: an ordinary manifest whose steps
//! transplant the other head's migrations onto it, in order and with their
//! backfills and data steps, and end at the workspace's declared schema. A
//! step-free join (format v2) names the arms, so a database at either head
//! applies its own arm and then the join.

use std::collections::BTreeSet;
mod resolutions;
mod routes;
use crate::merge_report::{HistoryReport, MigrationMergeReport};
use crate::{
    MigrationApplyPlanError, MigrationApplyTarget, SchemaLoweringBinding,
    build_verified_migration_apply_preview,
};
use routes::{Replay, Routes};
use type_bridge_contract::error_code::ErrorCode;

use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::migration::{MigrationId, MigrationStep, MigrationStepId};
use type_bridge_contract::migration_backfill::AttributeBackfillPlan;
use type_bridge_contract::migration_data::{DataProgram, DataStep};
use type_bridge_contract::schema::DeclaredSchema;
use type_bridge_schema::{ManagedDeltaContext, managed_schema_state};

use crate::function_dependencies::apply_delta;
use crate::generate::{
    GeneratedMigration, allocate_migration_name, author_delta_segment, next_ordinal,
    require_app_label, unnumbered_name, verify_steps,
};
use crate::history::{MigrationHistoryGraph, MigrationMergeBase, display_id};
use crate::manifest::{
    ArmDerivedStep, ArmProvenance, ArmSegment, ArmStepOrigin, ArmStepSource, SchemaMigrationDraft,
    VerifiedSchemaMigrationManifest, build_verified_manifest, delta_diagnostic,
};
use crate::merge::{
    MigrationMergeError, SchemaMergeKey, SchemaMergeReport, compare_bases, differing_keys,
    merge_declared_schemas, merged_schema, preserves_retained,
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
    /// The dropped, undecided or unresolved changes given up on purpose, by
    /// report key
    /// (see [`merge_declared_schemas`]).
    pub accepted_drops: &'a BTreeSet<String>,
    /// Managed scope, semantic profile, and available capabilities.
    pub context: &'a ManagedDeltaContext,
}

/// A verified merge ready to publish, with its review report.
#[derive(Clone, Debug)]
pub struct GeneratedMerge {
    arms: Vec<GeneratedMigration>,
    join: GeneratedMigration,
    join_preview: String,
    report: SchemaMergeReport,
    opaque_transplants: Vec<(MigrationId, MigrationStepId)>,
}

impl GeneratedMerge {
    const fn history_report(&self) -> &HistoryReport {
        self.report
            .history
            .as_ref()
            .expect("generation attaches the history comparison")
    }

    /// Complete, versioned review document for this merge.
    pub fn migration_report(&self) -> MigrationMergeReport<'_> {
        MigrationMergeReport {
            history: self.history_report(),
            entries: self.report.entries(),
            generated: Some(self),
        }
    }

    /// Return the joined heads in identity order ("ours", then "theirs").
    pub const fn heads(&self) -> &[MigrationId; 2] {
        &self.history_report().heads
    }

    /// Return the three-way merge base.
    pub const fn base(&self) -> &MigrationMergeBase {
        &self.history_report().base
    }

    /// Assembly failures for which a complete fork schema supplied the comparison base.
    pub fn base_fallbacks(&self) -> &[Diagnostic] {
        &self.history_report().fallbacks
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
        Diagnostic::new(
            ErrorCode::MIGRATION_MERGE_HEADS_REQUIRED,
            "a merge joins exactly two distinct history heads",
        )
        .with_detail("heads", heads.iter().map(display_id).collect::<Vec<_>>())
    };
    let mut pair = match (requested, heads) {
        (Some(pair), _) => {
            for id in pair {
                if graph.manifest(id).is_none() {
                    return Err(Diagnostic::new(
                        ErrorCode::MIGRATION_MERGE_UNKNOWN_HEAD,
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
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MERGE_NOT_DIVERGENT,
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
/// With two common tips, combine their targets over their own fork. Check
/// the workspace against every consulted base and tip before accepting drops.
/// Prove both entries to each earlier join needed for replay. Transplant the
/// missing work onto each head in donor order:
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
/// Skip an already shared pair of inputs and project the joined target. For
/// partial overlap, begin only at a recorded boundary covering exactly the
/// common work at the comparison base. Each arm must supply each missing
/// effect exactly once, including when a direct edge supplies none.
///
/// A final `resolve-schema-delta` brings the arm to the workspace schema.
/// The `k`-th transplanted manifest's steps are named `t<k>-<step id>`, a
/// delta's assertions `<delta id>-assert-<operation>-<n>`. Arms are named
/// `NNNN_<base>-arm-<i>` and the join `NNNN_<base>`, `NNNN` allocated once. A
/// head that needs no step gets no arm. Every arm and the join are verified
/// from their exact source states and the merged history is validated as a
/// graph. A nonempty arm is v3. It records every donor boundary (including
/// zero-output donors) and carries the ordinary origin of each copied step.
/// Replaying a legacy arm without records refuses with
/// `migration_merge_join_provenance_unverified`.
/// A step that cannot be re-bound is `migration_merge_step_unbindable`;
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
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MERGE_PROFILE_DIVERGENCE,
                "a merged head is on another semantic profile than the workspace",
            )
            .with_detail("migration_id", display_id(head))
            .with_detail("profile", profile.as_str().to_owned())
            .into());
        }
    }
    let routes = Routes {
        graph,
        genesis: request.genesis_source,
        context: request.context,
    };
    let base = graph.comparison_base(&heads[0], &heads[1]);
    let extended = matches!(base, Ok(MigrationMergeBase::Combined(_)));
    let resolutions =
        routes.prove_inputs(&heads[0], &heads[1], extended.then_some(request.desired))?;
    let mut comparison = routes.comparison_from(base?)?;
    let base_schema = &comparison.schema;
    let targets = [&heads[0], &heads[1]].map(|head| manifest(head).target_schema());
    let history = HistoryReport {
        heads: heads.clone(),
        base: comparison.base.clone(),
        comparisons: Vec::new(),
        fallbacks: std::mem::take(&mut comparison.fallbacks),
        resolutions,
    };
    let report = compare_bases(
        history,
        std::iter::once((&comparison.base, base_schema)).chain(
            comparison
                .alternatives
                .iter()
                .map(|(label, schema)| (label, schema)),
        ),
        targets,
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
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_GENERATION_DUPLICATE_NAME,
            "allocated migration identity already exists in verified history",
        )
        .into());
    }

    let mut workspace_keys = report.unkept();
    let mut arms = Vec::new();
    let mut parents = Vec::new();
    let mut opaque_transplants = Vec::new();
    let common = graph.common_lineage(&heads[0], &heads[1]);
    let frontier = graph.applied_frontier(&common)?;
    let paths = [
        routes.schedule(&heads[1], &common, &comparison)?,
        routes.schedule(&heads[0], &common, &comparison)?,
    ];
    if !comparison.disputed.is_empty() {
        workspace_keys.extend(
            comparison
                .disputed
                .intersection(&differing_keys(targets[0], targets[1])?)
                .cloned(),
        );
    }
    for (index, head) in heads.iter().enumerate() {
        let transplant = Transplant {
            graph,
            base: base_schema,
            workspace: request.desired,
            workspace_keys: &workspace_keys,
            context: request.context,
            head,
            start: targets[index],
            protected_frontier: (frontier.len() == 2).then_some(frontier.as_slice()),
        };
        let arm_id = &arm_ids[index];
        let mut opaque = Vec::new();
        let arm = transplant.onto(arm_id, &paths[index], &mut opaque)?;
        routes.verify_new_arm(
            head,
            &heads[1 - index],
            &join_id,
            arm.as_ref(),
            &paths[index],
        )?;
        let Some(arm) = arm else {
            parents.push(head.clone());
            continue;
        };
        arms.push(arm);
        opaque_transplants.extend(opaque.into_iter().map(|step| (arm_id.clone(), step)));
        parents.push(arm_id.clone());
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
    preview_routes(
        &merged,
        &heads,
        &arm_ids,
        &join,
        request.desired,
        request.context,
    )?;
    let join_preview = render_join_preview(&merged, &join_id)?;
    Ok(GeneratedMerge {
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

fn preview_routes(
    graph: &MigrationHistoryGraph,
    heads: &[MigrationId; 2],
    arms: &[MigrationId; 2],
    join: &VerifiedSchemaMigrationManifest,
    workspace: &DeclaredSchema,
    ctx: &ManagedDeltaContext,
) -> Result<(), Diagnostic> {
    let binding = SchemaLoweringBinding::for_context(ctx)
        .map_err(|e| Diagnostic::new(e.code(), e.message()))?;
    let state = managed_schema_state(workspace, ctx).map_err(delta_diagnostic)?;
    let preview_to = |applied: &BTreeSet<MigrationId>, id: &MigrationId| {
        let target = MigrationApplyTarget::Explicit(BTreeSet::from([id.clone()]));
        build_verified_migration_apply_preview(graph, applied, &target, ctx, &binding).map_err(
            |error| match error {
                MigrationApplyPlanError::Contract(d) => d,
                MigrationApplyPlanError::Schema(e) => delta_diagnostic(e),
                MigrationApplyPlanError::Lowering(e) => Diagnostic::new(e.code(), e.message()),
            },
        )
    };
    let preview_join = |applied: &BTreeSet<MigrationId>| {
        let plan = preview_to(applied, join.id())?;
        if plan.target_state() != Some(&state) {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_APPLY_STATE_CHAIN_MISMATCH,
                "planned join does not reach the exact workspace state",
            ));
        }
        Ok(plan)
    };
    let fresh = preview_join(&BTreeSet::new())?;
    let mut fresh_paths = Vec::new();
    for (head, arm) in heads.iter().zip(arms) {
        // A topological prefix may contain two transitions that both need
        // the same source schema. Replay it before using it as an applied set.
        let prefix_plan = preview_to(&BTreeSet::new(), head)?;
        let prefix = prefix_plan
            .migrations()
            .iter()
            .map(|m| m.manifest().id().clone());
        let applied = prefix.clone().collect();
        let plan = preview_join(&applied)?;
        let expected = join
            .parents()
            .contains(arm)
            .then_some(arm)
            .into_iter()
            .chain([join.id()])
            .cloned()
            .collect::<Vec<_>>();
        if !plan
            .migrations()
            .iter()
            .map(|m| m.manifest().id())
            .eq(expected.iter())
        {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_APPLY_JOIN_UNREACHABLE,
                "the planned merge does not follow the receiving head's arm",
            )
            .with_detail("head", display_id(head)));
        }
        fresh_paths.push(prefix.chain(expected).collect::<Vec<_>>());
    }
    if !fresh_paths
        .iter()
        .any(|p| fresh.migrations().iter().map(|m| m.manifest().id()).eq(p))
    {
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_APPLY_JOIN_UNREACHABLE,
            "fresh apply does not follow a complete merge entry",
        ));
    }
    Ok(())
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
    /// The dropped, undecided or unresolved changes given up on purpose, by
    /// report key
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
        Diagnostic::new(
            ErrorCode::MIGRATION_REBASE_HEADS_REQUIRED,
            "a rebase moves one history head onto another",
        )
        .with_detail("heads", heads.iter().map(display_id).collect::<Vec<_>>())
    };
    for id in std::iter::once(onto).chain(branch) {
        if graph.manifest(id).is_none() {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_REBASE_UNKNOWN_MIGRATION,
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
/// point, `onto` and the branch head as for a merge, so a dropped,
/// undecided or unresolved change that `accepted_drops` does not name
/// refuses with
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
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_REBASE_NONLINEAR_BRANCH,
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
            return Err(Diagnostic::new(ErrorCode::MIGRATION_REBASE_BRANCH_APPLIED, "an environment holds a migration of the rebased branch, applied or in an open plan")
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
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MERGE_PROFILE_DIVERGENCE,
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
        MigrationMergeBase::Combined(_) => unreachable!("real-node base query"),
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
    let workspace_keys = report.unkept();
    let transplant = Transplant {
        graph,
        base: base_schema,
        workspace: request.desired,
        workspace_keys: &workspace_keys,
        context: request.context,
        head: onto,
        start,
        protected_frontier: None,
    };

    let mut ordinal = next_ordinal(graph);
    let mut parent = (onto.clone(), start.clone());
    let mut current = start.clone();
    let (mut migrations, mut skipped, mut opaque_transplants) =
        (Vec::new(), Vec::new(), Vec::new());
    for id in &removed {
        let mut opaque = Vec::new();
        let steps = transplant.replay(
            &Replay::whole(id),
            "",
            &mut current,
            &mut opaque,
            None,
            &mut None,
        )?;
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

/// Render the review-only preview of a join: comments naming the join, the
/// merged heads, their base and the join's parents.
///
/// A parent named `<join name>-arm-<n>` with one parent is an arm and its
/// parent is a merged head; any other parent is itself a merged head. The
/// preview reads only what history records: it never re-runs the merge
/// classification, whose report `migration merge` prints and does not store.
/// The base line is left out when history does not determine one base.
pub fn render_join_preview(
    graph: &MigrationHistoryGraph,
    join: &MigrationId,
) -> Result<String, Diagnostic> {
    let manifest = graph
        .manifest(join)
        .filter(|manifest| manifest.is_join())
        .ok_or_else(|| {
            Diagnostic::new(
                ErrorCode::MIGRATION_PREVIEW_NOT_A_JOIN,
                "join preview requested for a migration that is not a join in history",
            )
        })?;
    let mut parents = Vec::new();
    let mut heads = Vec::new();
    for parent in manifest.parents() {
        let arm_head = match graph.manifest(parent).map(|arm| arm.parents()) {
            Some([head]) if arm_join_name(parent) == Some(join.name().as_str()) => Some(head),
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
    if let [ours, theirs] = heads.as_slice() {
        match graph.merge_base(ours, theirs) {
            Ok(MigrationMergeBase::Genesis) => lines.push("-- base: genesis".to_owned()),
            Ok(MigrationMergeBase::Migration(id)) => {
                lines.push(format!("-- base: {}", display_id(&id)));
            }
            Ok(MigrationMergeBase::Combined(_)) | Err(_) => {}
        }
        lines.push(format!("-- ours: {}", display_id(ours)));
        lines.push(format!("-- theirs: {}", display_id(theirs)));
    }
    lines.extend(parents);
    Ok(format!("{}\n", lines.join("\n")))
}

/// Recognize the same arm suffix for preview rendering and legacy provenance.
fn arm_join_name(arm: &MigrationId) -> Option<&str> {
    let (join, ordinal) = arm.name().as_str().rsplit_once("-arm-")?;
    (!ordinal.is_empty() && ordinal.bytes().all(|b| b.is_ascii_digit())).then_some(join)
}

fn owning_join<'a>(
    graph: &'a MigrationHistoryGraph,
    arm: &VerifiedSchemaMigrationManifest,
) -> Option<&'a VerifiedSchemaMigrationManifest> {
    let [_] = arm.parents() else { return None };
    let join_id = MigrationId::new(arm.id().app_label().as_str(), arm_join_name(arm.id())?).ok()?;
    graph
        .manifest(&join_id)
        .filter(|join| join.is_join() && join.parents().contains(arm.id()))
}

/// Replays one side's migrations onto another head (5.5 of the spec).
struct Transplant<'a> {
    graph: &'a MigrationHistoryGraph,
    base: &'a DeclaredSchema,
    workspace: &'a DeclaredSchema,
    /// Keys for which every projection takes the workspace value.
    workspace_keys: &'a BTreeSet<SchemaMergeKey>,
    context: &'a ManagedDeltaContext,
    /// The head the replayed steps continue, and its target schema.
    head: &'a MigrationId,
    start: &'a DeclaredSchema,
    protected_frontier: Option<&'a [MigrationId]>,
}

impl Transplant<'_> {
    /// Build the arm and record each donor boundary on the receiving route.
    fn onto(
        &self,
        arm_id: &MigrationId,
        path: &[Replay],
        opaque: &mut Vec<MigrationStepId>,
    ) -> Result<Option<VerifiedSchemaMigrationManifest>, Diagnostic> {
        let mut current = self.start.clone();
        let mut steps = Vec::new();
        let mut provenance = ArmProvenance {
            segments: Vec::with_capacity(path.len()),
            step_sources: Vec::new(),
        };
        let mut pending = None;
        for (ordinal, replay) in path.iter().enumerate() {
            let id = &replay.donor;
            let prefix = format!("t{ordinal}-");
            steps.extend(self.replay(
                replay,
                &prefix,
                &mut current,
                opaque,
                Some(&mut provenance.step_sources),
                &mut pending,
            )?);
            let state = managed_schema_state(&current, self.context).map_err(delta_diagnostic)?;
            provenance.segments.push(ArmSegment {
                donor: id.clone(),
                end: steps.len(),
                state_after: (&state).into(),
            });
        }
        let resolve = author_delta_segment(
            &current,
            self.workspace,
            self.context,
            "resolve-schema-delta",
        )
        .map_err(|cause| {
            Diagnostic::new(
                ErrorCode::MIGRATION_MERGE_ARM_UNREPRESENTABLE,
                "no schema delta can bring the arm to the workspace schema",
            )
            .with_detail("head", display_id(self.head))
            .with_detail("step", "resolve-schema-delta")
            .with_detail("cause", cause.code().as_str().to_owned())
        })?;
        if let Some((segment, _)) = resolve {
            record_step_group(
                &mut provenance.step_sources,
                &segment,
                ArmStepSource::Derived {
                    derived: ArmDerivedStep::Resolution,
                },
            );
            steps.extend(segment);
        }
        if steps.is_empty() {
            return Ok(None);
        }
        let draft =
            SchemaMigrationDraft::arm(arm_id.clone(), self.head.clone(), steps, provenance)?;
        build_verified_manifest(draft, (self.start, self.context)).map(Some)
    }

    /// Return the steps replaying manifest `id` from `current`, which they
    /// advance; each step id is `prefix` and the original id, and verbatim
    /// copies are added to `opaque`.
    fn replay(
        &self,
        replay: &Replay,
        prefix: &str,
        current: &mut DeclaredSchema,
        opaque: &mut Vec<MigrationStepId>,
        mut sources: Option<&mut Vec<ArmStepSource>>,
        pending: &mut Option<Diagnostic>,
    ) -> Result<Vec<MigrationStep>, Diagnostic> {
        let id = &replay.donor;
        let manifest = self
            .graph
            .manifest(id)
            .expect("a replayed migration is in history");
        if sources.is_some()
            && manifest.arm_provenance().is_none()
            && let Some(join) = owning_join(self.graph, manifest)
        {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MERGE_JOIN_PROVENANCE_UNVERIFIED,
                "the donor arm has no step origins; regenerate this merge",
            )
            .with_detail("join", display_id(join.id()))
            .with_detail("arm", display_id(id)));
        }
        let mut side = manifest.source_schema().clone();
        let mut steps = Vec::new();
        if replay.project_target {
            let Some(projected) = self.project(id, manifest.target_schema(), pending)? else {
                return Ok(steps);
            };
            if let Some((segment, reached)) = author_delta_segment(
                current,
                &projected,
                self.context,
                &format!("{prefix}resolve-schema-delta"),
            )
            .map_err(|cause| {
                step_failure(
                    ErrorCode::MIGRATION_MERGE_ARM_UNREPRESENTABLE,
                    "cannot project the joined target",
                    id,
                    "resolve-schema-delta",
                    &cause,
                )
                .with_detail("head", display_id(self.head))
            })? {
                record_step_group(
                    sources.as_mut().expect("merge target projection"),
                    &segment,
                    ArmStepSource::Derived {
                        derived: ArmDerivedStep::Resolution,
                    },
                );
                *current = reached;
                steps.extend(segment);
            }
            return Ok(steps);
        }
        for (index, step) in manifest.steps().iter().enumerate() {
            if index < replay.offset {
                if let Some(delta) = step.as_schema_delta() {
                    side = apply_delta(&side, delta.delta(), self.context)
                        .map_err(delta_diagnostic)?;
                }
                continue;
            }
            if let Some(cause) = pending.as_ref()
                && sources.is_some()
                && (step.as_data().is_some() || step.as_backfill().is_some())
            {
                return Err(step_failure(
                    ErrorCode::MIGRATION_MERGE_STEP_UNBINDABLE,
                    "an effect follows an unresolved intermediate schema projection",
                    id,
                    step.id().as_str(),
                    cause,
                )
                .with_detail("head", display_id(self.head)));
            }
            let start = steps.len();
            let step_id = format!("{prefix}{}", step.id().as_str());
            let refusal = |code, message, cause: Diagnostic| {
                step_failure(code, message, id, step.id().as_str(), &cause)
                    .with_detail("head", display_id(self.head))
            };
            let unbindable = |cause| {
                refusal(
                    ErrorCode::MIGRATION_MERGE_STEP_UNBINDABLE,
                    "a transplanted step cannot be bound to the merged schema",
                    cause,
                )
            };
            if let Some(delta) = step.as_schema_delta() {
                side = apply_delta(&side, delta.delta(), self.context).map_err(delta_diagnostic)?;
                let Some(target) = self.project(id, &side, pending)? else {
                    continue;
                };
                let segment = author_delta_segment(current, &target, self.context, &step_id)
                    .map_err(|cause| {
                        refusal(
                            ErrorCode::MIGRATION_MERGE_ARM_UNREPRESENTABLE,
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
            // A donor assertion emits nothing. Its delta authors a whole new group.
            if let Some(labels) = sources.as_deref_mut()
                && steps.len() > start
            {
                let source = self.projected_source(manifest, index)?;
                record_step_group(labels, &steps[start..], source);
            }
        }
        Ok(steps)
    }

    /// A later donor schema step can repair an invalid intermediate. Save
    /// the validator cause so any intervening effect fails at its own step.
    fn project(
        &self,
        donor: &MigrationId,
        side: &DeclaredSchema,
        pending: &mut Option<Diagnostic>,
    ) -> Result<Option<DeclaredSchema>, Diagnostic> {
        let target = match merged_schema(
            self.base,
            self.start,
            side,
            self.workspace,
            self.workspace_keys,
            self.context,
        )? {
            Ok(schema) => schema,
            Err(cause) => {
                *pending = Some(delta_diagnostic(cause));
                return Ok(None);
            }
        };
        *pending = None;
        if let Some(frontier) = self.protected_frontier
            && !preserves_retained(self.start, self.workspace, &target)?
        {
            return Err(routes::cut(
                donor,
                frontier,
                "the transplant would change a retained receiver fact",
            ));
        }
        Ok(Some(target))
    }

    fn projected_source(
        &self,
        donor: &VerifiedSchemaMigrationManifest,
        index: usize,
    ) -> Result<ArmStepSource, Diagnostic> {
        let step_id = donor.steps()[index].id();
        let origin = match donor
            .arm_provenance()
            .map(|records| &records.step_sources[index])
        {
            None => ArmStepOrigin {
                migration_id: donor.id().clone(),
                step_id: step_id.clone(),
            },
            Some(ArmStepSource::Derived { derived }) => {
                return Ok(ArmStepSource::Derived { derived: *derived });
            }
            Some(ArmStepSource::Copied { origin, .. }) => {
                if !self.graph.manifest(&origin.migration_id).is_some_and(|m| {
                    !m.steps().is_empty()
                        && m.arm_provenance().is_none()
                        && owning_join(self.graph, m).is_none()
                }) {
                    let mut error = Diagnostic::new(
                        ErrorCode::MIGRATION_MERGE_JOIN_PROVENANCE_UNVERIFIED,
                        "the copied step's origin must name an ordinary migration in history",
                    )
                    .with_detail("arm", display_id(donor.id()))
                    .with_detail("step", step_id.as_str().to_owned())
                    .with_detail("origin", display_id(&origin.migration_id));
                    if let Some(join) = owning_join(self.graph, donor) {
                        error = error.with_detail("join", display_id(join.id()));
                    }
                    return Err(error);
                }
                origin.clone()
            }
        };
        Ok(ArmStepSource::Copied {
            donor_step: step_id.clone(),
            origin,
        })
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

/// An authored group is a data/backfill step or a delta preceded by its assertions.
fn record_step_group(
    labels: &mut Vec<ArmStepSource>,
    steps: &[MigrationStep],
    source: ArmStepSource,
) {
    labels.extend(steps.iter().map(|step| {
        if step.as_assertion().is_some() {
            ArmStepSource::Derived {
                derived: ArmDerivedStep::Assertion,
            }
        } else {
            source.clone()
        }
    }));
}

fn step_failure(
    code: ErrorCode,
    message: &'static str,
    migration: &MigrationId,
    step: &str,
    cause: &Diagnostic,
) -> Diagnostic {
    Diagnostic::new(code, message)
        .with_detail("migration_id", display_id(migration))
        .with_detail("step", step.to_owned())
        .with_detail("cause", cause.code().as_str().to_owned())
}
