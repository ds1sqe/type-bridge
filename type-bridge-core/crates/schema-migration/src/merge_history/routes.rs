//! Derive replay schedules from graph edges. Verify a historical arm against
//! its donor's schedule, independently of the origin labels it claims.
use std::collections::BTreeSet;

use type_bridge_contract::schema::DeclaredSchema;
use type_bridge_contract::{
    diagnostic::Diagnostic,
    error_code::ErrorCode,
    migration::{MigrationId, MigrationStep},
};
use type_bridge_schema::{ManagedDeltaContext, managed_schema_state};

use super::{arm_join_name, owning_join};
use crate::JoinResolution;
use crate::history::{MigrationHistoryGraph, MigrationMergeBase, display_id};
use crate::manifest::{
    ArmBoundaryState, ArmProvenance, ArmStepOrigin, ArmStepSource,
    VerifiedSchemaMigrationManifest as Manifest, delta_diagnostic,
};
use crate::merge::{SchemaMergeKey, combined_base, items};

type Ids = BTreeSet<MigrationId>;
type Effects = BTreeSet<ArmStepOrigin>;

pub(super) struct Comparison {
    pub base: MigrationMergeBase,
    pub schema: DeclaredSchema,
    pub alternatives: Vec<(MigrationMergeBase, DeclaredSchema)>,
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
}

impl MigrationHistoryGraph {
    pub(crate) fn is_merge_arm(&self, m: &Manifest) -> bool {
        m.arm_provenance().is_some() || owning_join(self, m).is_some()
    }
}

impl Routes<'_> {
    pub(super) fn get(&self, id: &MigrationId) -> &Manifest {
        self.graph.manifest(id).expect("verified history edge")
    }

    pub(super) fn is_arm(&self, m: &Manifest) -> bool {
        self.graph.is_merge_arm(m)
    }

    pub fn comparison(&self, a: &MigrationId, b: &MigrationId) -> Result<Comparison, Diagnostic> {
        self.comparison_from(self.graph.comparison_base(a, b)?)
    }

    pub fn comparison_from(&self, base: MigrationMergeBase) -> Result<Comparison, Diagnostic> {
        let mut fork = base.clone();
        let mut pairs = Vec::new();
        let initial = loop {
            match fork {
                MigrationMergeBase::Genesis => break self.genesis,
                MigrationMergeBase::Migration(ref id) => break self.get(id).target_schema(),
                MigrationMergeBase::Combined(ref ids) => {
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
            let next = MigrationMergeBase::Combined([a.clone(), b.clone()]);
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
                (MigrationMergeBase::Migration(a), left.clone()),
                (MigrationMergeBase::Migration(b), right.clone()),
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
    pub(super) fn entries<'a>(
        &'a self,
        join: &'a Manifest,
    ) -> Vec<(&'a MigrationId, &'a Manifest)> {
        let mut entries: Vec<_> = join
            .parents()
            .iter()
            .map(|parent| {
                let m = self.get(parent);
                let input = match m.parents() {
                    [input] if arm_join_name(parent) == Some(join.id().name().as_str()) => input,
                    _ => parent,
                };
                (input, m)
            })
            .collect();
        entries.sort_by_key(|(input, _)| *input);
        entries
    }

    fn ordinary_effects(&self, lineage: &Ids) -> Effects {
        lineage
            .iter()
            .map(|id| self.get(id))
            .filter(|m| !self.is_arm(m))
            .flat_map(|m| {
                m.steps()
                    .iter()
                    .filter(|s| is_effect(s))
                    .map(|s| ArmStepOrigin {
                        migration_id: m.id().clone(),
                        step_id: s.id().clone(),
                    })
            })
            .collect()
    }

    /// A common checkpoint needs no copies. Verify each join that can
    /// contribute exclusive work, including either entry of its donor joins.
    pub fn prove_inputs(
        &self,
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
                let effects = self.ordinary_effects(&ancestors);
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
                        let proven = self.ordinary_effects(&self.graph.lineage(checkpoint));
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

    fn prove_join(&self, join: &Manifest) -> Result<Comparison, Diagnostic> {
        let entries = self.entries(join);
        let [(a, arm_a), (b, arm_b)] = entries.as_slice() else {
            return Err(cut(
                join.id(),
                join.parents(),
                "the join has more than two inputs",
            ));
        };
        let common = self.graph.common_lineage(a, b);
        let effects_a = self.ordinary_effects(&self.graph.lineage(a));
        let effects_b = self.ordinary_effects(&self.graph.lineage(b));
        // Check multiplicity before trying a split. A pre-guard duplicate
        // is bad provenance, including on an entry the planner would skip.
        for (input, arm, already, other) in [
            (*a, *arm_a, &effects_a, &effects_b),
            (*b, *arm_b, &effects_b, &effects_a),
        ] {
            let origins = self.arm_effects(join, input, arm)?;
            check_effects(join.id(), arm, &origins, already, other)?;
        }
        let comparison = self.comparison(a, b)?;
        for (input, arm, donor) in [(*a, *arm_a, *b), (*b, *arm_b, *a)] {
            let schedule = self.schedule(donor, &common, &comparison)?;
            let actual = self.arm_effects(join, input, arm)?;
            let expected = self.schedule_effects(&schedule)?;
            check_order(join.id(), arm, &actual, &expected)?;
            if input != arm.id() {
                let records = records(join, arm)?;
                let mut start = 0;
                for (segment, replay) in records.segments.iter().zip(&schedule) {
                    if segment.donor != replay.donor {
                        return Err(unverified(
                            join.id(),
                            arm.id(),
                            "recorded donor differs from the selected replay path",
                        )
                        .with_detail("donor", display_id(&replay.donor)));
                    }
                    self.verify_labels(join, arm, start..segment.end, replay)?;
                    start = segment.end;
                }
                let matched = records.segments.len().min(schedule.len());
                if let Some(donor) = records
                    .segments
                    .get(matched)
                    .map(|s| &s.donor)
                    .or_else(|| schedule.get(matched).map(|s| &s.donor))
                {
                    return Err(unverified(
                        join.id(),
                        arm.id(),
                        "a donor segment is missing or extra",
                    )
                    .with_detail("donor", display_id(donor)));
                }
            }
        }
        Ok(comparison)
    }

    fn arm_effects(
        &self,
        join: &Manifest,
        input: &MigrationId,
        arm: &Manifest,
    ) -> Result<Vec<ArmStepOrigin>, Diagnostic> {
        if input == arm.id() {
            return Ok(Vec::new());
        }
        records(join, arm)?;
        self.effects_in(arm, 0)
    }

    fn effects_in(&self, m: &Manifest, offset: usize) -> Result<Vec<ArmStepOrigin>, Diagnostic> {
        let mut effects = Vec::new();
        for (i, step) in m.steps().iter().enumerate().skip(offset) {
            if is_effect(step) {
                effects.push(
                    self.origin(m, i)?
                        .expect("discovery requires a copy label on every effect"),
                );
            }
        }
        Ok(effects)
    }

    fn origin(&self, m: &Manifest, index: usize) -> Result<Option<ArmStepOrigin>, Diagnostic> {
        if let Some(labels) = m.arm_provenance() {
            Ok(match &labels.step_sources[index] {
                ArmStepSource::Copied { origin, .. } => Some(origin.clone()),
                ArmStepSource::Derived { .. } => None,
            })
        } else if let Some(join) = owning_join(self.graph, m) {
            Err(missing_records(join, m))
        } else {
            Ok(Some(ArmStepOrigin {
                migration_id: m.id().clone(),
                step_id: m.steps()[index].id().clone(),
            }))
        }
    }

    fn verify_labels(
        &self,
        join: &Manifest,
        arm: &Manifest,
        range: std::ops::Range<usize>,
        replay: &Replay,
    ) -> Result<(), Diagnostic> {
        let donor = self.get(&replay.donor);
        let labels = &records(join, arm)?.step_sources;
        let mut cursor = replay.offset;
        let mut projected = false;
        for i in range {
            let step = &arm.steps()[i];
            let fail = || {
                unverified(
                    join.id(),
                    arm.id(),
                    "arm step does not match the selected donor step and ordinary origin",
                )
                .with_detail("step", step.id().as_str().to_owned())
                .with_detail("donor", display_id(donor.id()))
            };
            match &labels[i] {
                ArmStepSource::Derived { .. } if step.as_assertion().is_some() => continue,
                ArmStepSource::Derived { .. } if replay.project_target && !projected => {
                    projected = true;
                }
                label => {
                    let mut found = false;
                    while cursor < donor.steps().len() {
                        let pos = cursor;
                        cursor += 1;
                        let original = &donor.steps()[pos];
                        let matches = match label {
                            ArmStepSource::Copied { donor_step, origin } => {
                                donor_step == original.id()
                                    && step.kind() == original.kind()
                                    && self.origin(donor, pos)?.as_ref() == Some(origin)
                            }
                            ArmStepSource::Derived { .. } => {
                                original.as_schema_delta().is_some()
                                    && self.origin(donor, pos)?.is_none()
                            }
                        };
                        if matches {
                            found = true;
                            break;
                        }
                        if is_effect(original) {
                            break;
                        }
                    }
                    if !found {
                        return Err(fail());
                    }
                }
            }
        }
        Ok(())
    }

    fn schedule_effects(&self, path: &[Replay]) -> Result<Vec<ArmStepOrigin>, Diagnostic> {
        let mut effects = Vec::new();
        for replay in path {
            effects.extend(self.effects_in(self.get(&replay.donor), replay.offset)?);
        }
        Ok(effects)
    }

    pub fn verify_new_arm(
        &self,
        receiver: &MigrationId,
        donor: &MigrationId,
        join: &MigrationId,
        arm: Option<&Manifest>,
        path: &[Replay],
    ) -> Result<(), Diagnostic> {
        let expected = self.schedule_effects(path)?;
        let actual = match arm {
            None => Vec::new(),
            Some(m) => self.effects_in(m, 0)?,
        };
        let parent = arm.unwrap_or_else(|| self.get(receiver));
        check_effects(
            join,
            parent,
            &actual,
            &self.ordinary_effects(&self.graph.lineage(receiver)),
            &self.ordinary_effects(&self.graph.lineage(donor)),
        )?;
        check_order(join, parent, &actual, &expected)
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
                .plan_apply(common, &Ids::from([donor.clone()]))?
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
        join: &Manifest,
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
        let wanted = self.ordinary_effects(common);
        let state = ArmBoundaryState::from(
            &managed_schema_state(base, self.context).map_err(delta_diagnostic)?,
        );
        for (input, arm) in entries {
            let mut covered = logical_lineage(input);
            if !covered.is_subset(common) {
                continue;
            }
            let mut effects = self.ordinary_effects(&covered);
            if input == arm.id() {
                if &covered == common
                    && effects == wanted
                    && ArmBoundaryState::from(arm.target_state()) == state
                {
                    return Ok(Vec::new());
                }
                continue;
            }
            let records = records(join, arm)?;
            let mut start = 0;
            for segment in &records.segments {
                let d = self.graph.manifest(&segment.donor).ok_or_else(|| {
                    unverified(join.id(), arm.id(), "recorded segment donor is missing")
                        .with_detail("donor", display_id(&segment.donor))
                })?;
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
                for index in start..segment.end {
                    if is_effect(&arm.steps()[index]) {
                        effects.insert(self.origin(arm, index)?.expect("verified effect"));
                    }
                }
                if &covered == common && effects == wanted && segment.state_after == state {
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
            "no complete recorded donor prefix covers the common work at the comparison base",
        ))
    }
}

fn records<'a>(join: &Manifest, arm: &'a Manifest) -> Result<&'a ArmProvenance, Diagnostic> {
    arm.arm_provenance()
        .ok_or_else(|| missing_records(join, arm))
}
fn missing_records(join: &Manifest, arm: &Manifest) -> Diagnostic {
    unverified(
        join.id(),
        arm.id(),
        "the donor arm has no step origins; regenerate this merge",
    )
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
    origin: &ArmStepOrigin,
) -> Diagnostic {
    unverified(join, arm, msg)
        .with_detail("origin", display_id(&origin.migration_id))
        .with_detail("step", origin.step_id.as_str().to_owned())
}
fn check_order(
    join: &MigrationId,
    arm: &Manifest,
    actual: &[ArmStepOrigin],
    expected: &[ArmStepOrigin],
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
        arm.id(),
        "effect sequence differs from donor order",
        origin,
    );
    if let Some(step) = arm.steps().iter().filter(|s| is_effect(s)).nth(index) {
        error = error.with_detail("physical_step", step.id().as_str().to_owned());
    }
    Err(error)
}

fn check_effects(
    join: &MigrationId,
    arm: &Manifest,
    actual: &[ArmStepOrigin],
    input: &Effects,
    other: &Effects,
) -> Result<(), Diagnostic> {
    let mut seen = Effects::new();
    for (effect, physical) in actual
        .iter()
        .zip(arm.steps().iter().filter(|s| is_effect(s)))
    {
        if input.contains(effect) || !seen.insert(effect.clone()) {
            return Err(effect_error(
                join,
                arm.id(),
                "the entry would run an effect twice",
                effect,
            )
            .with_detail("physical_step", physical.id().as_str().to_owned()));
        }
        if !other.contains(effect) {
            return Err(effect_error(
                join,
                arm.id(),
                "the entry has an extra or foreign effect",
                effect,
            )
            .with_detail("physical_step", physical.id().as_str().to_owned()));
        }
    }
    if let Some(missing) = other.difference(input).find(|e| !seen.contains(*e)) {
        return Err(effect_error(
            join,
            arm.id(),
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
