//! Three-way merge of declared schemas for divergent migration histories.
//!
//! The merge never produces a schema. The workspace's declared schema is the
//! developer's resolution; the merge classifies, key by key, how that schema
//! treats each change the two heads made relative to their base, and refuses
//! when it silently drops a change that it could have kept.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;

use type_bridge_contract::capability::CapabilityId;
use type_bridge_contract::codec::FormatVersion;
use type_bridge_contract::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticCode};
use type_bridge_contract::id::{Label, TypeId};
use type_bridge_contract::schema::{
    DeclaredSchema, DocumentId, SchemaFact, SchemaFactId, SourceSpan,
};
use type_bridge_schema::{
    DeltaError, FactAssembler, FactDependencyGraph, ManagedDeltaContext, managed_schema_state,
};

use crate::function_dependencies::references;
use crate::manifest::delta_diagnostic;

/// The unit a three-way schema merge compares.
///
/// Types are keyed by label, so one label added with two kinds is one key;
/// subtype edges are keyed by subtype, so one type given two supertypes is one
/// key. Every other fact is keyed by its identity and every required
/// capability by its id. Keys order by kind in this order, then by identity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum SchemaMergeKey {
    /// A type declaration; its value is the type kind.
    Type(Label),
    /// The direct subtype edge of a type; its value is the supertype.
    Sub(TypeId),
    /// A value, owns, relates, plays, annotation, function or struct fact,
    /// keyed by its fact identity (never a type or sub identity).
    Fact(SchemaFactId),
    /// A required schema capability; its value is presence.
    Capability(CapabilityId),
}

/// What one schema holds under a [`SchemaMergeKey`].
///
/// Facts compare by structural equality: source spans are ignored and no
/// semantic normalization applies, so an explicit default annotation differs
/// from its absence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaMergeItem {
    /// A declared schema fact.
    Fact(SchemaFact),
    /// A required schema capability.
    Capability(CapabilityId),
}

impl SchemaMergeItem {
    /// Return the key this item merges under.
    pub fn key(&self) -> SchemaMergeKey {
        match self {
            Self::Fact(fact) => fact_key(fact.id()),
            Self::Capability(id) => SchemaMergeKey::Capability(id.clone()),
        }
    }
}

/// The head, or heads, that made a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaMergeSide {
    /// Only the first head changed the key.
    Ours,
    /// Only the second head changed the key.
    Theirs,
    /// Both heads made the same change.
    Both,
}

/// How the two heads changed one key incompatibly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaConflictKind {
    /// Absent from the base, added by both heads with different values.
    AddAdd,
    /// Present in all three schemas with three different values.
    ModifyModify,
    /// Removed by one head and changed by the other.
    ModifyDelete,
}

/// How the workspace schema treats one key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaMergeOutcome {
    /// The workspace holds the changed value.
    Kept(SchemaMergeSide),
    /// The workspace holds the base value although applying the change (with
    /// the same side's dropped changes it needs) keeps the workspace valid.
    /// Any dropped entry refuses the merge.
    Dropped(SchemaMergeSide),
    /// The workspace holds the base value and cannot take the change: applying
    /// it, with the same side's dropped changes it needs, is refused by schema
    /// validation with `cause`, because it collides with another change.
    Structural {
        /// The head, or heads, that made the change.
        side: SchemaMergeSide,
        /// The validator code that refuses the change in the workspace.
        cause: DiagnosticCode,
    },
    /// The workspace holds a value that is neither the base nor the change.
    Overridden(SchemaMergeSide),
    /// The heads changed the key incompatibly; the workspace value resolves it.
    Conflict(SchemaConflictKind),
    /// Neither head changed the key and the workspace did.
    WorkspaceOnly,
}

/// One classified key of a three-way merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaMergeEntry {
    key: SchemaMergeKey,
    base: Option<SchemaMergeItem>,
    ours: Option<SchemaMergeItem>,
    theirs: Option<SchemaMergeItem>,
    workspace: Option<SchemaMergeItem>,
    outcome: SchemaMergeOutcome,
}

impl SchemaMergeEntry {
    /// Return the merge key.
    pub const fn key(&self) -> &SchemaMergeKey {
        &self.key
    }

    /// Return the base value; `None` when the key is absent there.
    pub const fn base(&self) -> Option<&SchemaMergeItem> {
        self.base.as_ref()
    }

    /// Return the first head's value.
    pub const fn ours(&self) -> Option<&SchemaMergeItem> {
        self.ours.as_ref()
    }

    /// Return the second head's value.
    pub const fn theirs(&self) -> Option<&SchemaMergeItem> {
        self.theirs.as_ref()
    }

    /// Return the workspace value.
    pub const fn workspace(&self) -> Option<&SchemaMergeItem> {
        self.workspace.as_ref()
    }

    /// Return the classification.
    pub const fn outcome(&self) -> &SchemaMergeOutcome {
        &self.outcome
    }
}

/// Every key a head or the workspace changed, in key order.
///
/// Keys that no schema changed relative to the base are omitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaMergeReport {
    entries: Vec<SchemaMergeEntry>,
}

impl SchemaMergeReport {
    /// Return the classified entries in key order.
    pub fn entries(&self) -> &[SchemaMergeEntry] {
        &self.entries
    }
}

/// Why a merge of divergent histories cannot proceed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MigrationMergeError {
    /// `migration_merge_dropped_change`: the workspace drops at least one
    /// non-conflicting change. The report holds every entry, the
    /// [`SchemaMergeOutcome::Dropped`] ones among them.
    Refused(Box<SchemaMergeReport>),
    /// An input, history or validation contract failed.
    Contract(Diagnostic),
}

impl fmt::Display for MigrationMergeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(report) => {
                let dropped = report
                    .entries()
                    .iter()
                    .filter(|entry| matches!(entry.outcome(), SchemaMergeOutcome::Dropped(_)))
                    .count();
                write!(
                    formatter,
                    "migration_merge_dropped_change: the workspace schema drops {dropped} \
                     non-conflicting change(s) of the merged heads"
                )
            }
            Self::Contract(diagnostic) => diagnostic.fmt(formatter),
        }
    }
}

impl Error for MigrationMergeError {}

impl From<Diagnostic> for MigrationMergeError {
    fn from(value: Diagnostic) -> Self {
        Self::Contract(value)
    }
}

/// Merge two heads' declared schemas over their base and check the workspace.
///
/// Each key's three values give its change: unchanged, changed by one head,
/// changed alike by both, or a [`SchemaConflictKind`]. The workspace value
/// then classifies it as a [`SchemaMergeOutcome`]. A changed key the workspace
/// left at the base value is re-applied to the workspace together with the
/// same side's other such keys it is connected to (the prerequisites of an
/// added or redefined fact in that side's head, the dependents of a removed or
/// redefined fact in the base) and validated with the fact assembler, the
/// declared-schema checks, the resolver and dependency completeness. A valid
/// result means the change was dropped, which refuses the merge with
/// [`MigrationMergeError::Refused`]; an invalid one is a structural conflict
/// reported with the validator code. Nothing else blocks: the workspace is the
/// resolution of every conflict.
///
/// All four schemas are read under `context`; the workspace must validate
/// under it. Pure: no history, file or provider access.
pub fn merge_declared_schemas(
    base: &DeclaredSchema,
    ours: &DeclaredSchema,
    theirs: &DeclaredSchema,
    workspace: &DeclaredSchema,
    context: &ManagedDeltaContext,
) -> Result<SchemaMergeReport, MigrationMergeError> {
    let [b, o, t, w] = [base, ours, theirs, workspace].map(items);
    let (b, o, t, w) = (b?, o?, t?, w?);
    validate(&w, workspace.format(), context).map_err(delta_diagnostic)?;

    let keys = b
        .keys()
        .chain(o.keys())
        .chain(t.keys())
        .chain(w.keys())
        .collect::<BTreeSet<_>>();
    let mut entries = Vec::new();
    let mut drops = BTreeMap::new();
    for key in keys {
        let (bv, ov, tv, wv) = (b.get(key), o.get(key), t.get(key), w.get(key));
        let outcome = match classify(bv, ov, tv) {
            Change::Unchanged if wv == bv => continue,
            Change::Unchanged => SchemaMergeOutcome::WorkspaceOnly,
            Change::Conflict(kind) => SchemaMergeOutcome::Conflict(kind),
            Change::Changed(side, merged) if wv == merged => SchemaMergeOutcome::Kept(side),
            Change::Changed(side, merged) if wv == bv => {
                drops.insert(key.clone(), (side, merged.cloned()));
                SchemaMergeOutcome::Dropped(side)
            }
            Change::Changed(side, _) => SchemaMergeOutcome::Overridden(side),
        };
        entries.push(SchemaMergeEntry {
            key: key.clone(),
            base: bv.cloned(),
            ours: ov.cloned(),
            theirs: tv.cloned(),
            workspace: wv.cloned(),
            outcome,
        });
    }

    if !drops.is_empty() {
        let graphs = Graphs {
            base: FactEdges::of(base)?,
            ours: FactEdges::of(ours)?,
            theirs: FactEdges::of(theirs)?,
        };
        // ponytail: one full schema validation per dropped key; validate per
        // connected component if merges with many drops get slow.
        for entry in &mut entries {
            let SchemaMergeOutcome::Dropped(side) = entry.outcome else {
                continue;
            };
            let mut candidate = w.clone();
            for key in connected_drops(&entry.key, side, &drops, &b, &graphs) {
                match &drops[&key].1 {
                    Some(item) => candidate.insert(key, item.clone()),
                    None => candidate.remove(&key),
                };
            }
            if let Err(error) = validate(&candidate, workspace.format(), context) {
                entry.outcome = SchemaMergeOutcome::Structural {
                    side,
                    cause: delta_diagnostic(error).code().clone(),
                };
            }
        }
    }

    let report = SchemaMergeReport { entries };
    if report
        .entries
        .iter()
        .any(|entry| matches!(entry.outcome, SchemaMergeOutcome::Dropped(_)))
    {
        return Err(MigrationMergeError::Refused(Box::new(report)));
    }
    Ok(report)
}

type Items = BTreeMap<SchemaMergeKey, SchemaMergeItem>;

/// Drop candidates: the side that changed each key and its changed value.
type Drops = BTreeMap<SchemaMergeKey, (SchemaMergeSide, Option<SchemaMergeItem>)>;

enum Change<'a> {
    Unchanged,
    Changed(SchemaMergeSide, Option<&'a SchemaMergeItem>),
    Conflict(SchemaConflictKind),
}

fn classify<'a>(
    base: Option<&'a SchemaMergeItem>,
    ours: Option<&'a SchemaMergeItem>,
    theirs: Option<&'a SchemaMergeItem>,
) -> Change<'a> {
    if ours == theirs {
        return if ours == base {
            Change::Unchanged
        } else {
            Change::Changed(SchemaMergeSide::Both, ours)
        };
    }
    if ours == base {
        return Change::Changed(SchemaMergeSide::Theirs, theirs);
    }
    if theirs == base {
        return Change::Changed(SchemaMergeSide::Ours, ours);
    }
    Change::Conflict(match (base, ours, theirs) {
        (None, _, _) => SchemaConflictKind::AddAdd,
        (Some(_), Some(_), Some(_)) => SchemaConflictKind::ModifyModify,
        _ => SchemaConflictKind::ModifyDelete,
    })
}

fn fact_key(id: SchemaFactId) -> SchemaMergeKey {
    match id {
        SchemaFactId::Type(id) => SchemaMergeKey::Type(id.label().clone()),
        SchemaFactId::Sub(id) => SchemaMergeKey::Sub(id.subtype().clone()),
        id => SchemaMergeKey::Fact(id),
    }
}

fn items(schema: &DeclaredSchema) -> Result<Items, Diagnostic> {
    let facts = schema.facts().cloned().map(SchemaMergeItem::Fact);
    let capabilities = schema
        .required_capabilities()
        .iter()
        .cloned()
        .map(SchemaMergeItem::Capability);
    let mut items = Items::new();
    for item in facts.chain(capabilities) {
        if items.insert(item.key(), item).is_some() {
            return Err(Diagnostic::new(
                DiagnosticCategory::InvalidContract,
                DiagnosticCode::new("migration_merge_ambiguous_key").expect("static merge code"),
                "a merged schema declares one label with two type kinds or one type with two supertypes",
            ));
        }
    }
    Ok(items)
}

/// Validate a schema the way the workspace compiler and `make` would.
fn validate(
    items: &Items,
    format: FormatVersion,
    context: &ManagedDeltaContext,
) -> Result<(), DeltaError> {
    let span = SourceSpan::new(
        DocumentId::new("typebridge.schema-merge.candidate")?,
        0,
        1,
        1,
        1,
        1,
        2,
    )?;
    let mut assembler = FactAssembler::new(format);
    for item in items.values() {
        match item {
            SchemaMergeItem::Capability(id) => {
                assembler.require_capability(id.clone(), span.clone())?;
            }
            SchemaMergeItem::Fact(fact) => assembler.insert_fact(fact.clone(), span.clone())?,
        }
    }
    let declared = assembler.finish()?;
    managed_schema_state(&declared, context)?;
    FactDependencyGraph::from_declared(&declared)?.validate_complete()?;
    references(declared.facts())?;
    Ok(())
}

/// Direct fact dependencies of one schema, function bodies included.
struct FactEdges {
    prerequisites: BTreeMap<SchemaFactId, BTreeSet<SchemaFactId>>,
    dependents: BTreeMap<SchemaFactId, BTreeSet<SchemaFactId>>,
}

impl FactEdges {
    fn of(schema: &DeclaredSchema) -> Result<Self, Diagnostic> {
        let graph = FactDependencyGraph::from_declared(schema)?;
        let mut bodies = references(schema.facts()).map_err(delta_diagnostic)?;
        let mut prerequisites = BTreeMap::new();
        let mut dependents = BTreeMap::<_, BTreeSet<_>>::new();
        for fact in schema.facts() {
            let id = fact.id();
            let mut required = graph.dependencies(&id).cloned().unwrap_or_default();
            if let SchemaFact::Function(function) = fact {
                required.extend(bodies.remove(function.id()).unwrap_or_default());
            }
            for prerequisite in &required {
                dependents
                    .entry(prerequisite.clone())
                    .or_default()
                    .insert(id.clone());
            }
            prerequisites.insert(id, required);
        }
        Ok(Self {
            prerequisites,
            dependents,
        })
    }
}

struct Graphs {
    base: FactEdges,
    ours: FactEdges,
    theirs: FactEdges,
}

/// Return `root` and the drop candidates it needs, transitively: the
/// prerequisites of a changed value in the changing side's head and the
/// dependents of a replaced base value in the base, restricted to candidates
/// of the root's side or of both heads (any candidate when both heads made the
/// root change).
fn connected_drops(
    root: &SchemaMergeKey,
    root_side: SchemaMergeSide,
    drops: &Drops,
    base: &Items,
    graphs: &Graphs,
) -> BTreeSet<SchemaMergeKey> {
    let compatible = |side: SchemaMergeSide| {
        root_side == SchemaMergeSide::Both || side == root_side || side == SchemaMergeSide::Both
    };
    let mut included = BTreeSet::from([root.clone()]);
    let mut pending = vec![root.clone()];
    while let Some(key) = pending.pop() {
        let (side, changed) = &drops[&key];
        let mut related = Vec::new();
        if let Some(SchemaMergeItem::Fact(fact)) = changed {
            let heads: &[&FactEdges] = match side {
                SchemaMergeSide::Ours => &[&graphs.ours],
                SchemaMergeSide::Theirs => &[&graphs.theirs],
                SchemaMergeSide::Both => &[&graphs.ours, &graphs.theirs],
            };
            for head in heads {
                related.extend(head.prerequisites.get(&fact.id()).into_iter().flatten());
            }
        }
        if let Some(SchemaMergeItem::Fact(fact)) = base.get(&key) {
            related.extend(graphs.base.dependents.get(&fact.id()).into_iter().flatten());
        }
        for id in related {
            let key = fact_key(id.clone());
            if drops.get(&key).is_some_and(|(side, _)| compatible(*side))
                && included.insert(key.clone())
            {
                pending.push(key);
            }
        }
    }
    included
}
