//! Canonical review documents for a generated or refused history merge.

use crate::history::{MigrationComparisonBase, MigrationMergeBase, display_id};
use crate::{GeneratedMerge, SchemaMergeEntry, SchemaMergeItem, SchemaMergeKey};
use serde::{Serialize, Serializer, ser::SerializeMap};
use std::collections::BTreeSet;
use std::fmt;
use type_bridge_contract::{
    codec::to_canonical_json, diagnostic::Diagnostic, migration::MigrationId,
};

impl MigrationMergeBase {
    /// The selected common ancestor, or no identities for genesis.
    pub fn sources(&self) -> &[MigrationId] {
        match self {
            Self::Genesis => &[],
            Self::Migration(id) => std::slice::from_ref(id),
        }
    }
}

impl fmt::Display for MigrationMergeBase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Genesis => f.write_str("genesis"),
            Self::Migration(id) => f.write_str(&display_id(id)),
        }
    }
}

impl Serialize for MigrationMergeBase {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        serialize_base(self.sources(), s)
    }
}

impl MigrationComparisonBase {
    /// Migration identities contributing this base, in identity order. Genesis has none.
    pub fn sources(&self) -> &[MigrationId] {
        match self {
            Self::Genesis => &[],
            Self::Migration(id) => std::slice::from_ref(id),
            Self::Combined(ids) => ids,
        }
    }
}

impl fmt::Display for MigrationComparisonBase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Genesis => f.write_str("genesis"),
            Self::Migration(id) => f.write_str(&display_id(id)),
            Self::Combined([a, b]) => write!(f, "combined {} and {}", display_id(a), display_id(b)),
        }
    }
}

impl Serialize for MigrationComparisonBase {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        serialize_base(self.sources(), s)
    }
}

fn serialize_base<S: Serializer>(sources: &[MigrationId], s: S) -> Result<S::Ok, S::Error> {
    let kind = match sources {
        [] => "genesis",
        [_] => "migration",
        _ => "combined",
    };
    let mut map = s.serialize_map(Some(2))?;
    map.serialize_entry("kind", kind)?;
    map.serialize_entry(
        "sources",
        &sources.iter().map(display_id).collect::<Vec<_>>(),
    )?;
    map.end()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct HistoryReport {
    pub heads: [MigrationId; 2],
    pub base: MigrationComparisonBase,
    pub comparisons: Vec<MergeComparison>,
    pub fallbacks: Vec<Diagnostic>,
    pub resolutions: Vec<JoinResolution>,
}

/// One distinct comparison schema. Equal schemas share a comparison and retain all base labels.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct MergeComparison {
    /// The fork, tips or combined bases with this schema, in identity order.
    pub bases: Vec<MigrationComparisonBase>,
    /// Zero-based indices into the top-level entries, in merge-key order.
    pub entries: Vec<usize>,
}

/// One historical join input's value under the resolution key.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct JoinInputValue {
    /// Logical input head, before its arm.
    #[serde(serialize_with = "serialize_id")]
    pub input: MigrationId,
    /// Value on this input, or absence.
    pub value: Option<SchemaMergeItem>,
}

fn serialize_id<S: Serializer>(id: &MigrationId, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&display_id(id))
}

fn serialize_ids<S: Serializer>(ids: &BTreeSet<MigrationId>, s: S) -> Result<S::Ok, S::Error> {
    ids.iter().map(display_id).collect::<Vec<_>>().serialize(s)
}

/// A historical join's choice for a disputed key or departure from its inputs' natural merge.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct JoinResolution {
    /// Historical join whose verified target records the choice.
    #[serde(serialize_with = "serialize_id")]
    pub join: MigrationId,
    /// Affected declaration, fact or capability.
    pub key: SchemaMergeKey,
    /// Both logical inputs and their values, in identity order.
    pub inputs: [JoinInputValue; 2],
    /// Value recorded at the join; absence represents a removal.
    pub recorded: Option<SchemaMergeItem>,
    /// First subsequent change on each path toward the selected heads, deduplicated by identity.
    #[serde(serialize_with = "serialize_ids")]
    pub overrides: BTreeSet<MigrationId>,
    /// Value requested by the current workspace, including on refusal.
    pub workspace: Option<SchemaMergeItem>,
}

/// Review document built from the same comparisons that admitted or refused the workspace.
#[derive(Clone, Copy, Debug)]
pub struct MigrationMergeReport<'a> {
    pub(crate) history: &'a HistoryReport,
    pub(crate) entries: &'a [SchemaMergeEntry],
    pub(crate) generated: Option<&'a GeneratedMerge>,
}

impl<'a> MigrationMergeReport<'a> {
    /// The selected heads in identity order.
    pub fn heads(&self) -> &'a [MigrationId; 2] {
        &self.history.heads
    }

    /// The comparison base chosen during generation.
    pub fn base(&self) -> &'a MigrationComparisonBase {
        &self.history.base
    }

    /// All classified entries in merge-key order. Comparison indices address this slice.
    pub fn entries(&self) -> &'a [SchemaMergeEntry] {
        self.entries
    }

    /// Distinct labelled comparisons for an extended report.
    pub fn comparisons(&self) -> &'a [MergeComparison] {
        &self.history.comparisons
    }

    /// Earlier choices examined for a combined base.
    pub fn resolutions(&self) -> &'a [JoinResolution] {
        &self.history.resolutions
    }

    /// Validation diagnostics from using a complete fork in place of an invalid combination.
    pub fn base_fallbacks(&self) -> &'a [Diagnostic] {
        &self.history.fallbacks
    }

    /// Unaccepted keys that still prevent publication, in merge-key order.
    pub fn blocking_keys(&self) -> BTreeSet<&'a SchemaMergeKey> {
        self.entries
            .iter()
            .filter(|e| e.blocks())
            .map(SchemaMergeEntry::key)
            .collect()
    }

    /// Encode the complete v1 (genesis or one tip) or v2 (combined base) document.
    pub fn canonical_json(&self) -> Result<Vec<u8>, Diagnostic> {
        to_canonical_json(self)
    }
}

impl Serialize for MigrationMergeReport<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        if matches!(self.base(), MigrationComparisonBase::Combined(_)) {
            map.serialize_entry("format", "typebridge.migration-merge-report/v2")?;
            map.serialize_entry("base", self.base())?;
            map.serialize_entry("comparisons", self.comparisons())?;
            map.serialize_entry(
                "blocking_keys",
                &self
                    .blocking_keys()
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
            )?;
            map.serialize_entry("base_fallbacks", self.base_fallbacks())?;
            map.serialize_entry("resolutions", self.resolutions())?;
        } else {
            map.serialize_entry("format", "typebridge.migration-merge-report/v1")?;
            map.serialize_entry("base", &self.base().sources().first().map(display_id))?;
        }
        #[derive(Serialize)]
        struct Arm {
            id: String,
            parent: String,
            safety: type_bridge_schema::SafetyClass,
            reversible: bool,
        }
        #[derive(Serialize)]
        struct Opaque<'a> {
            arm: String,
            step: &'a str,
        }
        let mut arms = Vec::new();
        let mut opaque = Vec::new();
        if let Some(merge) = self.generated {
            for arm in merge.arms() {
                let manifest = arm.manifest();
                arms.push(Arm {
                    id: display_id(manifest.id()),
                    parent: display_id(&manifest.parents()[0]),
                    reversible: manifest.reversible(),
                    safety: manifest.safety(),
                });
            }
            opaque.extend(merge.opaque_transplants().iter().map(|(id, step)| Opaque {
                arm: display_id(id),
                step: step.as_str(),
            }));
        }
        map.serialize_entry("arms", &arms)?;
        map.serialize_entry("opaque_transplants", &opaque)?;
        map.serialize_entry("entries", self.entries)?;
        map.serialize_entry("heads", &self.heads().each_ref().map(display_id))?;
        map.serialize_entry(
            "join",
            &self.generated.map(|m| display_id(m.join().manifest().id())),
        )?;
        map.serialize_entry(
            "status",
            if self.generated.is_some() {
                "merged"
            } else {
                "refused"
            },
        )?;
        map.end()
    }
}

impl fmt::Display for MigrationMergeReport<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !matches!(self.base(), MigrationComparisonBase::Combined(_)) {
            if self.entries.is_empty() {
                return writeln!(f, "report: no key changed");
            }
            writeln!(f, "report:")?;
            for entry in self.entries {
                for line in entry.to_string().lines() {
                    writeln!(f, "  {line}")?;
                }
            }
            return Ok(());
        }
        for group in self.comparisons() {
            writeln!(
                f,
                "comparison: {}",
                group
                    .bases
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )?;
            for index in &group.entries {
                writeln!(
                    f,
                    "  {}",
                    self.entries[*index].to_string().replace('\n', "\n  ")
                )?;
            }
        }
        let keys = self
            .blocking_keys()
            .into_iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        writeln!(
            f,
            "blocking keys: {}",
            if keys.is_empty() {
                "none".into()
            } else {
                keys.join(", ")
            }
        )?;
        for fallback in self.base_fallbacks() {
            writeln!(f, "base fallback: {fallback}")?;
        }
        for choice in self.resolutions() {
            writeln!(f, "resolution {}: {}", display_id(&choice.join), choice.key)?;
            for input in &choice.inputs {
                writeln!(
                    f,
                    "  {}: {}",
                    display_id(&input.input),
                    crate::merge::display_value(input.value.as_ref())
                )?;
            }
            writeln!(
                f,
                "  recorded: {}",
                crate::merge::display_value(choice.recorded.as_ref())
            )?;
            for id in &choice.overrides {
                writeln!(f, "  overridden by {}", display_id(id))?;
            }
            writeln!(
                f,
                "  workspace: {}",
                crate::merge::display_value(choice.workspace.as_ref())
            )?;
        }
        Ok(())
    }
}
