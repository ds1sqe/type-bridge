//! Recover an arm's donor boundaries and ordinary origins from its physical
//! program. A donor occupies its schedule index even when it emits no steps.
use super::{
    ArmProvenance, ArmStepOrigin, ArmStepSource, Manifest, Replay, Routes, owning_join, unverified,
};
use crate::history::display_id;
use crate::manifest::{ArmDerivedStep, ArmSegment, delta_diagnostic};
use crate::merge_history::{apply_delta, bind_backfill};
use type_bridge_contract::migration_data::DataProgram;
use type_bridge_contract::{
    diagnostic::Diagnostic,
    migration::{MigrationId, MigrationStep},
    schema::DeclaredSchema,
};
use type_bridge_schema::managed_schema_state;

impl Routes<'_> {
    pub(super) fn proved_arm(
        &self,
        join: &Manifest,
        arm: &Manifest,
    ) -> Result<&ArmProvenance, Diagnostic> {
        self.derived
            .get(arm.id())
            .ok_or_else(|| unverified(join.id(), arm.id(), "donor arm has no proved entry route"))
    }

    /// A nested copy keeps its first ordinary origin, but its immediate donor
    /// step is the physical step named after the outer ordinal.
    pub(super) fn copied_source(
        &self,
        donor: &Manifest,
        index: usize,
    ) -> Result<ArmStepSource, Diagnostic> {
        let step_id = donor.steps()[index].id();
        let origin = if let Some(join) = owning_join(self.graph, donor) {
            match &self.proved_arm(join, donor)?.step_sources[index] {
                ArmStepSource::Copied { origin, .. } => origin.clone(),
                source @ ArmStepSource::Derived { .. } => return Ok(source.clone()),
            }
        } else {
            ArmStepOrigin {
                migration_id: donor.id().clone(),
                step_id: step_id.clone(),
            }
        };
        Ok(ArmStepSource::Copied {
            donor_step: step_id.clone(),
            origin,
        })
    }

    pub(super) fn derive_arm(
        &self,
        join: &MigrationId,
        arm: &MigrationId,
        start: &DeclaredSchema,
        steps: &[MigrationStep],
        path: &[Replay],
    ) -> Result<ArmProvenance, Diagnostic> {
        let mut result = ArmProvenance {
            segments: Vec::new(),
            step_sources: Vec::with_capacity(steps.len()),
        };
        if steps.is_empty() {
            return Ok(result);
        }
        // Verification couples each run of assertions to the following delta.
        // Group by kind so an assertion's spelling cannot move the boundary.
        let mut groups = steps
            .split_inclusive(|s| s.as_assertion().is_none())
            .map(|group| (group.len(), group.last().expect("nonempty step group")))
            .peekable();
        let mut schema = start.clone();
        for (ordinal, replay) in path.iter().enumerate() {
            let donor = self.get(&replay.donor);
            let prefix = format!("t{ordinal}-");
            let mut originals = donor.steps().iter().enumerate().skip(replay.offset);
            while let Some((len, step)) =
                groups.next_if(|(_, step)| step.id().as_str().starts_with(&prefix))
            {
                let name = &step.id().as_str()[prefix.len()..];
                let fail = |message| {
                    unverified(join, arm, message)
                        .with_detail("donor", display_id(donor.id()))
                        .with_detail("step", step.id().as_str().to_owned())
                };
                let source = if replay.project_target
                    && donor.is_join()
                    && name == "resolve-schema-delta"
                    && step.as_schema_delta().is_some()
                {
                    ArmStepSource::Derived {
                        derived: ArmDerivedStep::Resolution,
                    }
                } else {
                    let (index, original) = originals
                        .find(|(_, s)| s.id().as_str() == name)
                        .ok_or_else(|| {
                            fail("arm step does not name a donor step in replay order")
                        })?;
                    if !same_copy(original, step, &schema).map_err(|cause| {
                        fail("donor step cannot be rebound at the copy")
                            .with_detail("cause", cause.code().as_str().to_owned())
                    })? {
                        return Err(fail("copied step differs from its donor"));
                    }
                    self.copied_source(donor, index)?
                };
                append_group(&mut result, len, source);
                if let Some(delta) = step.as_schema_delta() {
                    schema = apply_delta(&schema, delta.delta(), self.context)
                        .map_err(delta_diagnostic)?;
                }
            }
            let state = managed_schema_state(&schema, self.context).map_err(delta_diagnostic)?;
            result.segments.push(ArmSegment {
                donor: replay.donor.clone(),
                end: result.step_sources.len(),
                state_after: (&state).into(),
            });
        }
        if let Some((len, step)) = groups.next() {
            if step.id().as_str() != "resolve-schema-delta"
                || step.as_schema_delta().is_none()
                || groups.next().is_some()
            {
                return Err(unverified(
                    join,
                    arm,
                    "arm step is outside its donor schedule or final resolution",
                )
                .with_detail("step", step.id().as_str().to_owned()));
            }
            append_group(
                &mut result,
                len,
                ArmStepSource::Derived {
                    derived: ArmDerivedStep::Resolution,
                },
            );
        }
        Ok(result)
    }
}

fn append_group(result: &mut ArmProvenance, len: usize, source: ArmStepSource) {
    result.step_sources.extend(std::iter::repeat_n(
        ArmStepSource::Derived {
            derived: ArmDerivedStep::Assertion,
        },
        len - 1,
    ));
    result.step_sources.push(source);
}

/// Schema deltas are projected. Data programs must match in both directions
/// after rebinding. Historical backfills normalize to format 2 with isa mode.
fn same_copy(
    donor: &MigrationStep,
    copy: &MigrationStep,
    schema: &DeclaredSchema,
) -> Result<bool, Diagnostic> {
    if let (Some(old), Some(new)) = (donor.as_data(), copy.as_data()) {
        return Ok(
            same_program(Some(old.forward()), Some(new.forward()), schema)?
                && same_program(old.reverse(), new.reverse(), schema)?,
        );
    }
    if let (Some((_, old)), Some((_, new))) = (donor.as_backfill(), copy.as_backfill()) {
        let semantics = new.managed_semantics();
        return Ok(bind_backfill(old, semantics)? == bind_backfill(new, semantics)?);
    }
    Ok(donor.as_schema_delta().is_some() && copy.as_schema_delta().is_some())
}

fn same_program(
    original: Option<&DataProgram>,
    copy: Option<&DataProgram>,
    schema: &DeclaredSchema,
) -> Result<bool, Diagnostic> {
    match (original, copy) {
        (Some(DataProgram::Plan { plan: old }), Some(DataProgram::Plan { plan: new })) => {
            Ok(old.rebind(new.managed_semantics().clone(), schema)? == **new)
        }
        _ => Ok(original == copy),
    }
}
