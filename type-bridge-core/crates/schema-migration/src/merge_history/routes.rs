//! Derive replay schedules from graph edges. Verify a historical arm against
//! its donor schedule, without trusting labels in the manifest.
mod arm;
use std::collections::{BTreeMap, BTreeSet};

use type_bridge_contract::schema::DeclaredSchema;
use type_bridge_contract::{
    diagnostic::Diagnostic,
    error_code::ErrorCode,
    fingerprint::FingerprintDigest,
    migration::{MigrationId, MigrationStep, MigrationStepId},
    schema_delta::ManagedSchemaState,
};
use type_bridge_schema::{ManagedDeltaContext, managed_schema_state};

use super::owning_join;
use crate::JoinResolution;
use crate::history::{MigrationComparisonBase, MigrationHistoryGraph, display_id};
use crate::manifest::{VerifiedSchemaMigrationManifest as Manifest, delta_diagnostic};
use crate::merge::{SchemaMergeKey, combined_base, items};

type Ids = BTreeSet<MigrationId>;
type Effects = BTreeSet<Origin>;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Origin {
    migration_id: MigrationId,
    step_id: MigrationStepId,
}

/// Receiver-side state at the end of a whole donor, including empty donors.
struct Boundary {
    donor: MigrationId,
    end: usize,
    state: [FingerprintDigest; 3],
}

fn state_digests(state: &ManagedSchemaState) -> [FingerprintDigest; 3] {
    [
        state.managed_declared_identity().as_fingerprint().digest(),
        state.declared_identity().as_fingerprint().digest(),
        state.managed_semantic_schema().as_fingerprint().digest(),
    ]
}

#[derive(Default)]
pub(super) struct ProvedArm {
    boundaries: Vec<Boundary>,
    // Physical data and backfill positions, in execution order.
    effects: BTreeMap<usize, Origin>,
}

pub(super) struct Comparison {
    pub base: MigrationComparisonBase,
    pub schema: DeclaredSchema,
    pub alternatives: Vec<(MigrationComparisonBase, DeclaredSchema)>,
    pub disputed: BTreeSet<SchemaMergeKey>,
    pub fallbacks: Vec<Diagnostic>,
}

#[derive(Clone, Debug)]
pub(super) struct Replay {
    pub donor: MigrationId,
    pub offset: usize,
    pub project_target: bool,
}

impl Replay {
    pub fn whole(id: &MigrationId) -> Self {
        Self {
            donor: id.clone(),
            offset: 0,
            project_target: false,
        }
    }
}

pub(super) struct Routes<'a> {
    pub graph: &'a MigrationHistoryGraph,
    pub genesis: &'a DeclaredSchema,
    pub context: &'a ManagedDeltaContext,
    /// Verified in topological order, so nested copies resolve to ordinary steps.
    pub(super) derived: BTreeMap<MigrationId, ProvedArm>,
}

impl MigrationHistoryGraph {
    pub(crate) fn is_merge_arm(&self, m: &Manifest) -> bool {
        owning_join(self, m).is_some()
    }

    fn ordinary_effects<'a>(&self, lineage: impl IntoIterator<Item = &'a MigrationId>) -> Effects {
        lineage
            .into_iter()
            .map(|id| self.manifest(id).expect("verified history edge"))
            .filter(|m| !self.is_merge_arm(m))
            .flat_map(|m| {
                m.steps().iter().filter(|s| is_effect(s)).map(|s| Origin {
                    migration_id: m.id().clone(),
                    step_id: s.id().clone(),
                })
            })
            .collect()
    }

    pub(crate) fn check_apply_effects(&self, outcome: &Ids) -> Result<(), Diagnostic> {
        let mut copies = BTreeMap::new();
        for id in outcome {
            let node = self.manifest(id).expect("validated apply outcome");
            let Some(join) = owning_join(self, node) else {
                continue;
            };
            // The join includes all input lineages. Arms and the step-free
            // join contribute no ordinary origins of their own.
            let joined = self.lineage(join.id());
            let receiver = self.lineage(&node.parents()[0]);
            for origin in self.ordinary_effects(joined.difference(&receiver)) {
                let other = if outcome.contains(&origin.migration_id) {
                    Some(&origin.migration_id)
                } else {
                    copies.insert(origin.clone(), id)
                };
                if let Some(other) = other {
                    let (source, step) =
                        (display_id(&origin.migration_id), origin.step_id.as_str());
                    let nodes = [display_id(other), display_id(id)];
                    return Err(Diagnostic::new(
                        ErrorCode::MIGRATION_APPLY_DUPLICATE_EFFECT,
                        format!("{} and {} both supply {source}/{step}", nodes[0], nodes[1]),
                    )
                    .with_detail("origin", source)
                    .with_detail("step", step.to_owned())
                    .with_detail("migrations", nodes.to_vec()));
                }
            }
        }
        Ok(())
    }
}

impl<'g> Routes<'g> {
    pub(super) fn get(&self, id: &MigrationId) -> &'g Manifest {
        self.graph.manifest(id).expect("verified history edge")
    }

    pub(super) fn is_arm(&self, m: &Manifest) -> bool {
        self.graph.is_merge_arm(m)
    }

    pub fn comparison(&self, a: &MigrationId, b: &MigrationId) -> Result<Comparison, Diagnostic> {
        self.comparison_from(self.graph.comparison_base(a, b)?)
    }

    pub fn comparison_from(&self, base: MigrationComparisonBase) -> Result<Comparison, Diagnostic> {
        let mut fork = base.clone();
        let mut pairs = Vec::new();
        let initial = loop {
            match fork {
                MigrationComparisonBase::Genesis => break self.genesis,
                MigrationComparisonBase::Migration(ref id) => break self.get(id).target_schema(),
                MigrationComparisonBase::Combined(ref ids) => {
                    pairs.push(ids.clone());
                    fork = self.graph.comparison_base(&ids[0], &ids[1])?;
                }
            }
        };
        let mut schema = initial.clone();
        let mut disputed = BTreeSet::new();
        let mut alternatives = Vec::new();
        let mut fallbacks = Vec::new();
        for [a, b] in pairs.into_iter().rev() {
            let (left, right) = (self.get(&a).target_schema(), self.get(&b).target_schema());
            let (combined, cause) =
                combined_base(&schema, left, right, &mut disputed, self.context)?;
            let next = MigrationComparisonBase::Combined([a.clone(), b.clone()]);
            if let Some(cause) = cause {
                fallbacks.push(
                    cause
                        .with_detail(
                            "sources",
                            next.sources().iter().map(display_id).collect::<Vec<_>>(),
                        )
                        .with_detail(
                            "fork_sources",
                            fork.sources().iter().map(display_id).collect::<Vec<_>>(),
                        ),
                );
            }
            alternatives.extend([
                (fork, schema),
                (MigrationComparisonBase::Migration(a), left.clone()),
                (MigrationComparisonBase::Migration(b), right.clone()),
            ]);
            fork = next;
            schema = combined;
        }
        Ok(Comparison {
            base,
            schema,
            alternatives,
            disputed,
            fallbacks,
        })
    }

    /// Return (original input, physical parent) in input identity order.
    pub(super) fn entries(&self, join: &'g Manifest) -> Vec<(&'g MigrationId, &'g Manifest)> {
        let mut entries: Vec<_> = join
            .parents()
            .iter()
            .map(|parent| {
                let m = self.get(parent);
                let input = super::join_arm_input(self.graph, join.id(), m).unwrap_or(parent);
                (input, m)
            })
            .collect();
        entries.sort_by_key(|(input, _)| *input);
        entries
    }

    /// A common checkpoint needs no copies. Verify each join that can
    /// contribute exclusive work, including either entry of its donor joins.
    pub fn prove_inputs(
        &mut self,
        a: &MigrationId,
        b: &MigrationId,
        report_workspace: Option<&DeclaredSchema>,
    ) -> Result<Vec<JoinResolution>, Diagnostic> {
        let workspace = report_workspace.map(items).transpose()?;
        let mut resolutions = Vec::new();
        let mut needed: Ids = self
            .graph
            .lineage(a)
            .symmetric_difference(&self.graph.lineage(b))
            .filter(|id| self.get(id).parents().len() > 1)
            .cloned()
            .collect();
        // Proving an entry relies on its input having the right lifetime
        // counts. Check joins in both input histories, even a common nested
        // join. A shared checkpoint by itself never initiates a proof.
        for id in self.graph.topological_order().iter().rev() {
            if needed.contains(id) {
                needed.extend(self.get(id).parents().iter().cloned());
            }
        }
        for id in self.graph.topological_order() {
            if !needed.contains(id) {
                continue;
            }
            let m = self.get(id);
            if m.is_join() {
                let comparison = self.prove_join(m)?;
                if let Some(workspace) = &workspace {
                    resolutions.extend(self.join_resolutions(m, &comparison, workspace)?);
                }
            } else if m.parents().len() > 1 {
                self.prove_required_parents(m)?;
            }
        }
        self.trace_overrides(a, b, &mut resolutions)?;
        Ok(resolutions)
    }

    /// A v1 multi-parent migration executes *all* parents. Two verified
    /// joins can each supply a valid copy of the same ordinary origin and
    /// still duplicate it when an ordinary migration requires both joins.
    /// Each overlapping effect must already belong to a physical checkpoint
    /// that both parent routes necessarily execute.
    fn prove_required_parents(&self, m: &Manifest) -> Result<(), Diagnostic> {
        let parents: Vec<_> = m
            .parents()
            .iter()
            .map(|id| {
                let ancestors = self.graph.lineage(id);
                let effects = self.graph.ordinary_effects(&ancestors);
                (id, ancestors, effects)
            })
            .collect();
        for (i, (a, left, lhs)) in parents.iter().enumerate() {
            for (b, right, rhs) in &parents[..i] {
                let mut shared: Effects = lhs.intersection(rhs).cloned().collect();
                if shared.is_empty() || !left.union(right).any(|id| self.get(id).is_join()) {
                    continue;
                }
                for checkpoint in self
                    .graph
                    .topological_order()
                    .iter()
                    .rev()
                    .filter(|id| left.contains(*id) && right.contains(*id))
                {
                    let node = self.get(checkpoint);
                    if self.is_arm(node) || (!node.is_join() && !node.steps().iter().any(is_effect))
                    {
                        continue;
                    }
                    if self.both_require(checkpoint, a, b, left, right) {
                        let proven = self.graph.ordinary_effects(&self.graph.lineage(checkpoint));
                        shared.retain(|e| !proven.contains(e));
                        if shared.is_empty() {
                            break;
                        }
                    }
                }
                if let Some(effect) = shared.first() {
                    let error = Diagnostic::new(
                        ErrorCode::MIGRATION_MERGE_JOIN_PROVENANCE_UNVERIFIED,
                        "required parent routes cannot establish one shared execution of this effect",
                    );
                    return Err(error
                        .with_detail("migration_id", display_id(m.id()))
                        .with_detail("parents", vec![display_id(a), display_id(b)])
                        .with_detail("origin", display_id(&effect.migration_id))
                        .with_detail("step", effect.step_id.as_str().to_owned()));
                }
            }
        }
        Ok(())
    }

    fn both_require(
        &self,
        checkpoint: &MigrationId,
        a: &MigrationId,
        b: &MigrationId,
        left: &Ids,
        right: &Ids,
    ) -> bool {
        let mut required = Ids::from([checkpoint.clone()]);
        for id in self
            .graph
            .topological_order()
            .iter()
            .filter(|id| left.contains(*id) || right.contains(*id))
        {
            let m = self.get(id);
            let always = if m.is_join() {
                m.parents().iter().all(|p| required.contains(p))
            } else {
                m.parents().iter().any(|p| required.contains(p))
            };
            if always {
                required.insert(id.clone());
            }
        }
        required.contains(a) && required.contains(b)
    }

    fn prove_join(&mut self, join: &'g Manifest) -> Result<Comparison, Diagnostic> {
        let entries = self.entries(join);
        let [(a, arm_a), (b, arm_b)] = entries.as_slice() else {
            return Err(cut(
                join.id(),
                join.parents(),
                "the join has more than two inputs",
            ));
        };
        let common = self.graph.common_lineage(a, b);
        let comparison = self.comparison(a, b)?;
        for (input, parent, donor) in [(*a, *arm_a, *b), (*b, *arm_b, *a)] {
            let path = self.schedule(donor, &common, &comparison)?;
            let is_arm = input != parent.id();
            let steps = if is_arm { parent.steps() } else { &[] };
            let derived = self.verify_entry(join.id(), input, donor, parent.id(), steps, &path)?;
            if is_arm {
                self.derived.insert(parent.id().clone(), derived);
            }
        }
        Ok(comparison)
    }

    /// Check multiplicity before order: each physical entry must supply the
    /// missing ordinary effects once, including when the entry is direct.
    pub(super) fn verify_entry(
        &self,
        join: &MigrationId,
        receiver: &MigrationId,
        donor: &MigrationId,
        arm: &MigrationId,
        steps: &[MigrationStep],
        path: &[Replay],
    ) -> Result<ProvedArm, Diagnostic> {
        let derived =
            self.derive_arm(join, arm, self.get(receiver).target_schema(), steps, path)?;
        let actual: Vec<_> = derived.effects.values().cloned().collect();
        check_effects(
            join,
            arm,
            steps,
            &actual,
            &self.graph.ordinary_effects(&self.graph.lineage(receiver)),
            &self.graph.ordinary_effects(&self.graph.lineage(donor)),
        )?;
        let mut expected = Vec::new();
        for replay in path {
            let m = self.get(&replay.donor);
            for (i, step) in m.steps().iter().enumerate().skip(replay.offset) {
                if is_effect(step) {
                    expected.push(self.copied_origin(m, i)?);
                }
            }
        }
        check_order(join, arm, steps, &actual, &expected)?;
        Ok(derived)
    }

    pub fn schedule(
        &self,
        donor: &MigrationId,
        common: &Ids,
        comparison: &Comparison,
    ) -> Result<Vec<Replay>, Diagnostic> {
        let frontier = self.graph.applied_frontier(common)?;
        if self.is_arm(self.get(donor)) || frontier.iter().any(|id| self.is_arm(self.get(id))) {
            return Err(cut(donor, &frontier, "the comparison exposes a merge arm"));
        }
        let path = if frontier.len() <= 1 {
            self.graph
                .apply_route(common, &Ids::from([donor.clone()]))?
                .iter()
                .map(Replay::whole)
                .collect()
        } else {
            let logical: Ids = common
                .iter()
                .filter(|id| !self.is_arm(self.get(id)))
                .cloned()
                .collect();
            let mut tail = Vec::new();
            let mut j = self.get(donor);
            while !j.is_join() {
                let [parent] = j.parents() else {
                    return Err(cut(
                        donor,
                        &frontier,
                        "no join separates common inputs from the donor",
                    ));
                };
                tail.push(Replay::whole(j.id()));
                j = self.get(parent);
            }
            let mut schedule = self.join_suffix(j, &logical, &comparison.schema, &frontier)?;
            schedule.push(Replay {
                donor: j.id().clone(),
                offset: 0,
                project_target: true,
            });
            schedule.extend(tail.into_iter().rev());
            schedule
        };
        let selected: BTreeSet<_> = path.iter().map(|r| &r.donor).collect();
        for replay in &path {
            let m = self.get(&replay.donor);
            if self.is_arm(m)
                && !owning_join(self.graph, m).is_some_and(|j| selected.contains(j.id()))
            {
                return Err(cut(m.id(), &frontier, "an arm is exposed outside its join"));
            }
            for parent in m.parents().iter().map(|id| self.get(id)) {
                if self.is_arm(parent)
                    && owning_join(self.graph, parent).is_none_or(|j| j.id() != m.id())
                {
                    return Err(cut(
                        parent.id(),
                        &frontier,
                        "a manifest continues an arm outside its join",
                    ));
                }
            }
        }
        Ok(path)
    }

    fn join_suffix(
        &self,
        join: &'g Manifest,
        common: &Ids,
        base: &DeclaredSchema,
        frontier: &[MigrationId],
    ) -> Result<Vec<Replay>, Diagnostic> {
        let logical_lineage = |id: &MigrationId| {
            self.graph
                .lineage(id)
                .into_iter()
                .filter(|id| !self.is_arm(self.get(id)))
                .collect::<Ids>()
        };
        let entries = self.entries(join);
        let mut inputs = Ids::new();
        for (input, _) in &entries {
            inputs.extend(logical_lineage(input));
        }
        if &inputs == common {
            return Ok(Vec::new());
        }
        let wanted = self.graph.ordinary_effects(common);
        let state =
            state_digests(&managed_schema_state(base, self.context).map_err(delta_diagnostic)?);
        for (input, arm) in entries {
            let mut covered = logical_lineage(input);
            if !covered.is_subset(common) {
                continue;
            }
            let mut effects = self.graph.ordinary_effects(&covered);
            if input == arm.id() {
                if &covered == common
                    && effects == wanted
                    && state_digests(arm.target_state()) == state
                {
                    return Ok(Vec::new());
                }
                continue;
            }
            let derived = self.proved_arm(join, arm)?;
            let mut start = 0;
            for segment in &derived.boundaries {
                let d = self.get(&segment.donor);
                if let Some(owner) = owning_join(self.graph, d) {
                    let mut contribution = logical_lineage(owner.id());
                    contribution.remove(owner.id());
                    covered.extend(contribution);
                } else {
                    covered.extend(logical_lineage(d.id()));
                }
                if !covered.is_subset(common) {
                    break;
                }
                effects.extend(
                    derived
                        .effects
                        .range(start..segment.end)
                        .map(|(_, o)| o.clone()),
                );
                if &covered == common && effects == wanted && segment.state == state {
                    return Ok(vec![Replay {
                        donor: arm.id().clone(),
                        offset: segment.end,
                        project_target: false,
                    }]);
                }
                start = segment.end;
            }
        }
        Err(cut(
            join.id(),
            frontier,
            "no complete donor prefix covers the common work at the comparison base",
        ))
    }
}

fn unverified(join: &MigrationId, arm: &MigrationId, message: &'static str) -> Diagnostic {
    Diagnostic::new(
        ErrorCode::MIGRATION_MERGE_JOIN_PROVENANCE_UNVERIFIED,
        message,
    )
    .with_detail("join", display_id(join))
    .with_detail("arm", display_id(arm))
}
fn effect_error(
    join: &MigrationId,
    arm: &MigrationId,
    msg: &'static str,
    origin: &Origin,
) -> Diagnostic {
    unverified(join, arm, msg)
        .with_detail("origin", display_id(&origin.migration_id))
        .with_detail("step", origin.step_id.as_str().to_owned())
}
fn check_order(
    join: &MigrationId,
    arm: &MigrationId,
    steps: &[MigrationStep],
    actual: &[Origin],
    expected: &[Origin],
) -> Result<(), Diagnostic> {
    if actual == expected {
        return Ok(());
    }
    let index = actual
        .iter()
        .zip(expected)
        .take_while(|(a, b)| a == b)
        .count();
    let origin = actual
        .get(index)
        .or_else(|| expected.get(index))
        .expect("different sequences");
    let mut error = effect_error(
        join,
        arm,
        "effect sequence differs from donor order",
        origin,
    );
    if let Some(step) = steps.iter().filter(|s| is_effect(s)).nth(index) {
        error = error.with_detail("physical_step", step.id().as_str().to_owned());
    }
    Err(error)
}

fn check_effects(
    join: &MigrationId,
    arm: &MigrationId,
    steps: &[MigrationStep],
    actual: &[Origin],
    input: &Effects,
    other: &Effects,
) -> Result<(), Diagnostic> {
    let mut seen = Effects::new();
    for (effect, physical) in actual.iter().zip(steps.iter().filter(|s| is_effect(s))) {
        if input.contains(effect) || !seen.insert(effect.clone()) {
            return Err(
                effect_error(join, arm, "the entry would run an effect twice", effect)
                    .with_detail("physical_step", physical.id().as_str().to_owned()),
            );
        }
        if !other.contains(effect) {
            return Err(effect_error(
                join,
                arm,
                "the entry has an extra or foreign effect",
                effect,
            )
            .with_detail("physical_step", physical.id().as_str().to_owned()));
        }
    }
    if let Some(missing) = other.difference(input).find(|e| !seen.contains(*e)) {
        return Err(effect_error(
            join,
            arm,
            "the entry omits a required donor effect",
            missing,
        ));
    }
    Ok(())
}
fn is_effect(step: &MigrationStep) -> bool {
    step.as_data().is_some() || step.as_backfill().is_some()
}
pub(super) fn cut(
    donor: &MigrationId,
    frontier: &[MigrationId],
    message: &'static str,
) -> Diagnostic {
    Diagnostic::new(ErrorCode::MIGRATION_MERGE_COMMON_CUT_UNPROVEN, message)
        .with_detail("donor", display_id(donor))
        .with_detail(
            "frontier",
            frontier.iter().map(display_id).collect::<Vec<_>>(),
        )
}
