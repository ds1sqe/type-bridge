//! Attribute choices to historical joins and overrides to logical migrations.
//! An arm is a physical entry to its join, never a separate schema author here.
use super::routes::{Comparison, Routes};
use crate::merge::{Items, is_resolution, items};
use crate::{JoinInputValue, JoinResolution, VerifiedSchemaMigrationManifest};
use std::collections::{BTreeMap, BTreeSet};
use type_bridge_contract::{diagnostic::Diagnostic, migration::MigrationId};

impl Routes<'_> {
    pub(super) fn join_resolutions(
        &self,
        join: &VerifiedSchemaMigrationManifest,
        comparison: &Comparison,
        workspace: &Items,
    ) -> Result<Vec<JoinResolution>, Diagnostic> {
        let entries = self.entries(join);
        let [(a, _), (b, _)] = entries.as_slice() else {
            unreachable!("route proof checked the binary join")
        };
        let fork = items(&comparison.schema)?;
        let left = items(self.get(a).target_schema())?;
        let right = items(self.get(b).target_schema())?;
        let target = items(join.target_schema())?;
        let keys = fork
            .keys()
            .chain(left.keys())
            .chain(right.keys())
            .chain(target.keys())
            .collect::<BTreeSet<_>>();
        let mut choices = Vec::new();
        for key in keys {
            let values = [left.get(key), right.get(key)];
            if is_resolution(
                fork.get(key),
                values,
                target.get(key),
                comparison.disputed.contains(key),
            ) {
                choices.push(JoinResolution {
                    join: join.id().clone(),
                    key: key.clone(),
                    inputs: [(*a, values[0]), (*b, values[1])].map(|(id, value)| JoinInputValue {
                        input: id.clone(),
                        value: value.cloned(),
                    }),
                    recorded: target.get(key).cloned(),
                    overrides: BTreeSet::new(),
                    workspace: workspace.get(key).cloned(),
                });
            }
        }
        Ok(choices)
    }

    pub(super) fn trace_overrides(
        &self,
        a: &MigrationId,
        b: &MigrationId,
        choices: &mut [JoinResolution],
    ) -> Result<(), Diagnostic> {
        if choices.is_empty() {
            return Ok(());
        }
        choices.sort_by(|a, b| (&a.join, &a.key).cmp(&(&b.join, &b.key)));
        let mut starts: BTreeMap<_, Vec<usize>> = BTreeMap::new();
        for (index, choice) in choices.iter().enumerate() {
            starts.entry(choice.join.clone()).or_default().push(index);
        }
        let mut selected = self.graph.lineage(a);
        selected.extend(self.graph.lineage(b));
        // Forward live choices only to pending children. Passing through an
        // arm leaves its choice for the join to record on the logical edge.
        let mut pending: BTreeMap<&MigrationId, BTreeSet<usize>> = BTreeMap::new();
        for id in self
            .graph
            .topological_order()
            .iter()
            .filter(|id| selected.contains(*id))
        {
            let m = self.get(id);
            let mut inherited = pending.remove(id).unwrap_or_default();
            if !inherited.is_empty() && !self.is_arm(m) {
                let target = items(m.target_schema())?;
                inherited.retain(|&idx| {
                    let choice = &mut choices[idx];
                    if target.get(&choice.key) == choice.recorded.as_ref() {
                        true
                    } else {
                        choice.overrides.insert(id.clone());
                        false
                    }
                });
            }
            inherited.extend(starts.remove(id).into_iter().flatten());
            if !inherited.is_empty() {
                for child in self
                    .graph
                    .children_of(id)
                    .iter()
                    .filter(|child| selected.contains(*child))
                {
                    pending.entry(child).or_default().extend(&inherited);
                }
            }
        }
        Ok(())
    }
}
