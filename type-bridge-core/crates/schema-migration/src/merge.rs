//! Three-way merge of declared schemas for divergent migration histories.
//!
//! The merge check never produces the merged schema. The workspace's declared
//! schema is the developer's resolution; the merge classifies, key by key, how
//! that schema treats each change the two heads made relative to their base,
//! and refuses while it drops, without the developer accepting it, a change
//! it could keep or one the classification cannot decide. Only
//! the intermediate schemas an arm passes through while transplanting a
//! branch are merged here (`merged_schema`).

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;
use type_bridge_contract::error_code::ErrorCode;

use serde::Serialize;
use type_bridge_contract::capability::CapabilityId;
use type_bridge_contract::codec::{FormatVersion, to_canonical_json};
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::id::{AttributeId, FunctionId, Label, RoleId, TypeId, TypeKind};
use type_bridge_contract::schema::{
    AnnotationFactId, AnnotationKindId, AnnotationSubjectId, DeclaredSchema, DocumentId,
    OwnsFactId, PlaysFactId, RelatesFactId, SchemaFact, SchemaFactId, SourceSpan, SubFactId,
    ValueFactId,
};
use type_bridge_schema::{
    DeltaError, FactAssembler, FactDependencyGraph, ManagedDeltaContext, managed_schema_state,
};

use crate::MigrationComparisonBase;
use crate::function_dependencies::references;
use crate::manifest::delta_diagnostic;
use crate::merge_report::{HistoryReport, MergeComparison, MigrationMergeReport};

/// The unit a three-way schema merge compares.
///
/// Types and structs share one label namespace and are keyed by label, so one
/// label declared twice (two type kinds, or a type and a struct) is one key;
/// subtype edges are keyed by subtype, so one type given two supertypes is one
/// key. Every other fact is keyed by its identity and every required
/// capability by its id. Keys order by kind in this order, then by identity.
///
/// Serializes as `{"kind":"declaration"|"sub"|"fact"|"capability","value":V}`.
/// Displays and parses ([`str::parse`]) as one text spelling, the one the
/// text report prints and `--accept-drop` takes:
///
/// ```text
/// KEY     = "declaration " LABEL | "sub " TYPE | "capability " CAPABILITY
///         | "annotation " SUBJECT " @" ANNOTATION | FACT
/// FACT    = "value " LABEL | "owns " TYPE "." LABEL | "relates " LABEL ":" LABEL
///         | "plays " TYPE " " LABEL ":" LABEL | "function " LABEL
/// SUBJECT = "type " TYPE | "sub " TYPE " " LABEL | FACT
/// TYPE    = ("entity" | "relation" | "attribute" | "struct") " " LABEL
/// ANNOTATION = "abstract" | "independent" | "key" | "unique" | "distinct"
///         | "card" | "regex" | "range" | "values" | "doc" | "meta(" LABEL ")"
/// ```
///
/// `relates` names the relation and its role; `plays` the player and the
/// role's declaring relation and label; a `sub` subject the subtype and its
/// supertype (same kind). Labels never contain a space, `.`, `:`, `@` or
/// parentheses, so no spelling needs escaping.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum SchemaMergeKey {
    /// A type or struct declaration; its value is that declaration.
    Declaration(Label),
    /// The direct subtype edge of a type; its value is the supertype.
    Sub(TypeId),
    /// A value, owns, relates, plays, annotation or function fact, keyed by
    /// its fact identity.
    Fact(SchemaFactId),
    /// A required schema capability; its value is presence.
    Capability(CapabilityId),
}

/// What one schema holds under a [`SchemaMergeKey`].
///
/// Facts compare by structural equality: source spans are ignored and no
/// semantic normalization applies, so an explicit default annotation differs
/// from its absence.
///
/// Serializes as `{"kind":"fact"|"capability","value":V}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SchemaMergeSide {
    /// Only the first head changed the key.
    Ours,
    /// Only the second head changed the key.
    Theirs,
    /// Both heads made the same change.
    Both,
}

/// How the two heads changed one key incompatibly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SchemaConflictKind {
    /// Absent from the base, added by both heads with different values.
    AddAdd,
    /// Present in all three schemas with three different values.
    ModifyModify,
    /// Removed by one head and changed by the other.
    ModifyDelete,
}

/// How the workspace schema treats one key.
///
/// Serializes as `{"kind":K,"value":V}`, `V` being the side, the conflict
/// kind, `{"cause":C,"side":S}` or the accepted outcome, and absent for
/// `workspace_only`. Displays as the report prints it: `dropped ours`,
/// `structural theirs (CODE)`, `unresolved modify_modify`,
/// `accepted dropped ours`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum SchemaMergeOutcome {
    /// The workspace holds the changed value.
    Kept(SchemaMergeSide),
    /// The workspace holds the base value although re-applying the change
    /// with some of the other dropped changes validates. Blocks until
    /// accepted.
    Dropped(SchemaMergeSide),
    /// The workspace holds the base value and the infeasibility rule proves
    /// the change cannot be kept: a prerequisite it needs is absent, or a
    /// fact the workspace keeps needs what it removes, and neither a dropped
    /// change nor any resolution of an unresolved conflict can supply or
    /// remove it. `cause` is the validator code for the change and the
    /// dropped changes it is connected to. The only non-blocking way to lose
    /// a change.
    Structural {
        /// The head, or heads, that made the change.
        side: SchemaMergeSide,
        /// The validator code that refuses the change in the workspace.
        cause: ErrorCode,
    },
    /// The workspace holds the base value, and the search neither found a
    /// workspace that keeps the change nor proved that none exists. Blocks
    /// until accepted; `cause` is as for [`Self::Structural`].
    Undecided {
        /// The head, or heads, that made the change.
        side: SchemaMergeSide,
        /// The validator code that refuses the change with its connected set.
        cause: ErrorCode,
    },
    /// A dropped, undecided or unresolved entry the developer accepted on
    /// purpose (the `accepted` keys of [`merge_declared_schemas`]), holding
    /// the outcome it had; it no longer blocks.
    Accepted(Box<SchemaMergeOutcome>),
    /// The workspace holds a value that is neither the base nor the change.
    Overridden(SchemaMergeSide),
    /// The heads changed the key incompatibly; the workspace value (one
    /// side's or a third) resolves it.
    Conflict(SchemaConflictKind),
    /// The heads changed the key incompatibly and the workspace holds the
    /// base value, keeping neither change. Blocks until accepted.
    Unresolved(SchemaConflictKind),
    /// Neither head changed the key and the workspace did.
    WorkspaceOnly,
}

/// One classified key of a three-way merge.
///
/// Serializes with members `base`, `key`, `key_text` (the key's text
/// spelling), `ours`, `outcome`, `theirs` and `workspace`; an absent value is
/// `null`.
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
/// Keys that no schema changed relative to the base are omitted. Serializes
/// as the array of entries; displays one block per entry: the outcome and the
/// key, then the four values, a fact as its canonical JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct SchemaMergeReport {
    #[serde(skip)]
    pub(crate) history: Option<Box<HistoryReport>>,
    entries: Vec<SchemaMergeEntry>,
}

impl SchemaMergeReport {
    /// Return the classified entries in key order.
    pub fn entries(&self) -> &[SchemaMergeEntry] {
        &self.entries
    }

    /// Return the canonical JSON array of the entries.
    pub fn canonical_json(&self) -> Result<Vec<u8>, Diagnostic> {
        to_canonical_json(self)
    }

    /// Complete history document when merge generation refused the workspace.
    /// Pure schema comparisons and rebases have no history merge document.
    pub fn refused_migration_report(&self) -> Option<MigrationMergeReport<'_>> {
        let history = self.history.as_deref()?;
        self.entries
            .iter()
            .any(SchemaMergeEntry::blocks)
            .then_some(MigrationMergeReport {
                history,
                entries: &self.entries,
                generated: None,
            })
    }

    /// Accept the blocking entries `keys` names (see [`merge_declared_schemas`]).
    fn accept_drops(mut self, keys: &BTreeSet<String>) -> Result<Self, MigrationMergeError> {
        let blocking: BTreeSet<_> = self
            .entries
            .iter()
            .filter(|entry| entry.blocks())
            .map(|entry| &entry.key)
            .collect();
        let mut accepted = BTreeSet::new();
        for text in keys {
            let Some(key) = parse_key(text).filter(|key| blocking.contains(key)) else {
                let candidates = blocking.iter().map(ToString::to_string).collect::<Vec<_>>();
                return Err(unknown_key(text, &candidates).into());
            };
            accepted.insert(key);
        }
        for entry in &mut self.entries {
            if accepted.contains(&entry.key) {
                entry.accept();
            }
        }
        if self.entries.iter().any(SchemaMergeEntry::blocks) {
            return Err(MigrationMergeError::Refused(Box::new(self)));
        }
        Ok(self)
    }

    /// The keys the workspace leaves at the base value without blocking:
    /// structural and accepted entries.
    pub(crate) fn unkept(&self) -> BTreeSet<SchemaMergeKey> {
        self.entries
            .iter()
            .filter(|entry| {
                matches!(
                    entry.outcome,
                    SchemaMergeOutcome::Structural { .. } | SchemaMergeOutcome::Accepted(_)
                )
            })
            .map(|entry| entry.key.clone())
            .collect()
    }

    fn count(&self, outcome: fn(&SchemaMergeOutcome) -> bool) -> usize {
        self.entries
            .iter()
            .filter(|entry| outcome(&entry.outcome))
            .map(|entry| &entry.key)
            .collect::<BTreeSet<_>>()
            .len()
    }

    fn counts(&self) -> [usize; 3] {
        [
            self.count(|outcome| matches!(outcome, SchemaMergeOutcome::Dropped(_))),
            self.count(|outcome| matches!(outcome, SchemaMergeOutcome::Undecided { .. })),
            self.count(|outcome| matches!(outcome, SchemaMergeOutcome::Unresolved(_))),
        ]
    }
}

impl Serialize for SchemaMergeEntry {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            base: &'a Option<SchemaMergeItem>,
            key: &'a SchemaMergeKey,
            key_text: String,
            ours: &'a Option<SchemaMergeItem>,
            outcome: &'a SchemaMergeOutcome,
            theirs: &'a Option<SchemaMergeItem>,
            workspace: &'a Option<SchemaMergeItem>,
        }
        Wire {
            base: &self.base,
            key: &self.key,
            key_text: self.key.to_string(),
            ours: &self.ours,
            outcome: &self.outcome,
            theirs: &self.theirs,
            workspace: &self.workspace,
        }
        .serialize(serializer)
    }
}

impl SchemaMergeEntry {
    pub(crate) fn blocks(&self) -> bool {
        matches!(
            self.outcome,
            SchemaMergeOutcome::Dropped(_)
                | SchemaMergeOutcome::Undecided { .. }
                | SchemaMergeOutcome::Unresolved(_)
        )
    }

    fn accept(&mut self) {
        if self.blocks() {
            self.outcome = SchemaMergeOutcome::Accepted(Box::new(self.outcome.clone()));
        }
    }
}

impl fmt::Display for SchemaMergeKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Declaration(label) => write!(formatter, "declaration {label}"),
            Self::Sub(id) => write!(formatter, "sub {}", TypeText(id)),
            Self::Fact(id) => match id {
                SchemaFactId::Annotation(id) => {
                    formatter.write_str("annotation ")?;
                    match id.subject() {
                        AnnotationSubjectId::Type(id) => write!(formatter, "type {}", TypeText(id)),
                        AnnotationSubjectId::Sub(id) => write!(
                            formatter,
                            "sub {} {}",
                            TypeText(id.subtype()),
                            id.supertype().label()
                        ),
                        AnnotationSubjectId::Value(id) => {
                            fact_text(formatter, &SchemaFactId::Value(id.clone()))
                        }
                        AnnotationSubjectId::Owns(id) => {
                            fact_text(formatter, &SchemaFactId::Owns(id.clone()))
                        }
                        AnnotationSubjectId::Relates(id) => {
                            fact_text(formatter, &SchemaFactId::Relates(id.clone()))
                        }
                        AnnotationSubjectId::Plays(id) => {
                            fact_text(formatter, &SchemaFactId::Plays(id.clone()))
                        }
                        AnnotationSubjectId::Function(id) => {
                            fact_text(formatter, &SchemaFactId::Function(id.clone()))
                        }
                    }?;
                    match id.kind() {
                        AnnotationKindId::Meta(key) => write!(formatter, " @meta({key})"),
                        kind => write!(formatter, " @{}", annotation_text(kind)),
                    }
                }
                id => fact_text(formatter, id),
            },
            Self::Capability(id) => write!(formatter, "capability {}", id.as_str()),
        }
    }
}

/// A type as `KIND LABEL`.
struct TypeText<'a>(&'a TypeId);

impl fmt::Display for TypeText<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.0.kind() {
            TypeKind::Entity => "entity",
            TypeKind::Relation => "relation",
            TypeKind::Attribute => "attribute",
            TypeKind::Struct => "struct",
        };
        write!(formatter, "{kind} {}", self.0.label())
    }
}

const ANNOTATION_KINDS: [(AnnotationKindId, &str); 10] = [
    (AnnotationKindId::Abstract, "abstract"),
    (AnnotationKindId::Independent, "independent"),
    (AnnotationKindId::Key, "key"),
    (AnnotationKindId::Unique, "unique"),
    (AnnotationKindId::Distinct, "distinct"),
    (AnnotationKindId::Card, "card"),
    (AnnotationKindId::Regex, "regex"),
    (AnnotationKindId::Range, "range"),
    (AnnotationKindId::Values, "values"),
    (AnnotationKindId::Doc, "doc"),
];

fn annotation_text(kind: &AnnotationKindId) -> &'static str {
    ANNOTATION_KINDS
        .iter()
        .find(|(known, _)| known == kind)
        .map_or("meta", |(_, text)| text)
}

/// Write a value, owns, relates, plays or function identity.
fn fact_text(formatter: &mut fmt::Formatter<'_>, id: &SchemaFactId) -> fmt::Result {
    match id {
        SchemaFactId::Value(id) => write!(formatter, "value {}", id.attribute()),
        SchemaFactId::Owns(id) => write!(
            formatter,
            "owns {}.{}",
            TypeText(id.owner()),
            id.attribute()
        ),
        SchemaFactId::Relates(id) => {
            write!(
                formatter,
                "relates {}:{}",
                id.relation().label(),
                id.role().label()
            )
        }
        SchemaFactId::Plays(id) => write!(
            formatter,
            "plays {} {}:{}",
            TypeText(id.player()),
            id.role().declaring_relation(),
            id.role().label()
        ),
        SchemaFactId::Function(id) => write!(formatter, "function {id}"),
        // Types, structs, subtypes and annotations have their own keys.
        other => formatter.write_str(&json(other)),
    }
}

/// Parses the spelling [`SchemaMergeKey`]'s `Display` prints; anything else,
/// including a label the label grammar refuses, is
/// `migration_merge_unknown_accepted_drop`.
impl std::str::FromStr for SchemaMergeKey {
    type Err = Diagnostic;

    fn from_str(text: &str) -> Result<Self, Diagnostic> {
        parse_key(text).ok_or_else(|| unknown_key(text, &[]))
    }
}

fn parse_key(text: &str) -> Option<SchemaMergeKey> {
    let (head, rest) = text.split_once(' ')?;
    match head {
        "declaration" => Label::new(rest).ok().map(SchemaMergeKey::Declaration),
        "sub" => parse_type(rest).map(SchemaMergeKey::Sub),
        "capability" => CapabilityId::new(rest).ok().map(SchemaMergeKey::Capability),
        "annotation" => {
            let (subject, kind) = rest.rsplit_once(" @")?;
            let kind = match kind
                .strip_prefix("meta(")
                .and_then(|key| key.strip_suffix(')'))
            {
                Some(key) => AnnotationKindId::Meta(Label::new(key).ok()?),
                None => ANNOTATION_KINDS
                    .iter()
                    .find(|(_, spelling)| *spelling == kind)?
                    .0
                    .clone(),
            };
            Some(SchemaMergeKey::Fact(SchemaFactId::Annotation(
                AnnotationFactId::new(parse_subject(subject)?, kind),
            )))
        }
        _ => parse_fact(text).map(SchemaMergeKey::Fact),
    }
}

fn parse_type(text: &str) -> Option<TypeId> {
    let (kind, label) = text.split_once(' ')?;
    let kind = match kind {
        "entity" => TypeKind::Entity,
        "relation" => TypeKind::Relation,
        "attribute" => TypeKind::Attribute,
        "struct" => TypeKind::Struct,
        _ => return None,
    };
    TypeId::new(kind, label).ok()
}

fn parse_fact(text: &str) -> Option<SchemaFactId> {
    let (head, rest) = text.split_once(' ')?;
    Some(match head {
        "value" => SchemaFactId::Value(ValueFactId::new(AttributeId::new(rest).ok()?)),
        "owns" => {
            let (owner, attribute) = rest.rsplit_once('.')?;
            SchemaFactId::Owns(
                OwnsFactId::new(parse_type(owner)?, AttributeId::new(attribute).ok()?).ok()?,
            )
        }
        "relates" => {
            let (relation, role) = rest.split_once(':')?;
            SchemaFactId::Relates(
                RelatesFactId::new(
                    TypeId::new(TypeKind::Relation, relation).ok()?,
                    RoleId::new(relation, role).ok()?,
                )
                .ok()?,
            )
        }
        "plays" => {
            let (player, role) = rest.rsplit_once(' ')?;
            let (relation, role) = role.split_once(':')?;
            SchemaFactId::Plays(
                PlaysFactId::new(parse_type(player)?, RoleId::new(relation, role).ok()?).ok()?,
            )
        }
        "function" => SchemaFactId::Function(FunctionId::new(rest).ok()?),
        _ => return None,
    })
}

fn parse_subject(text: &str) -> Option<AnnotationSubjectId> {
    let (head, rest) = text.split_once(' ')?;
    Some(match head {
        "type" => AnnotationSubjectId::Type(parse_type(rest)?),
        "sub" => {
            let (subtype, supertype) = rest.rsplit_once(' ')?;
            let subtype = parse_type(subtype)?;
            let supertype = TypeId::new(subtype.kind(), supertype).ok()?;
            AnnotationSubjectId::Sub(SubFactId::new(subtype, supertype).ok()?)
        }
        _ => match parse_fact(text)? {
            SchemaFactId::Value(id) => AnnotationSubjectId::Value(id),
            SchemaFactId::Owns(id) => AnnotationSubjectId::Owns(id),
            SchemaFactId::Relates(id) => AnnotationSubjectId::Relates(id),
            SchemaFactId::Plays(id) => AnnotationSubjectId::Plays(id),
            SchemaFactId::Function(id) => AnnotationSubjectId::Function(id),
            _ => return None,
        },
    })
}

/// `migration_merge_unknown_accepted_drop` for `text`, naming the nearest of
/// `candidates` (the blocking keys' spellings).
fn unknown_key(text: &str, candidates: &[String]) -> Diagnostic {
    let mut nearest = candidates.iter().collect::<Vec<_>>();
    nearest.sort_by_key(|candidate| (edit_distance(text, candidate), (*candidate).clone()));
    nearest.truncate(3);
    let mut diagnostic = Diagnostic::new(
        ErrorCode::MIGRATION_MERGE_UNKNOWN_ACCEPTED_DROP,
        "an accepted drop names no dropped, undecided or unresolved entry",
    )
    .with_detail("key", text.to_owned());
    if !nearest.is_empty() {
        diagnostic = diagnostic.with_detail(
            "hint",
            format!(
                "the nearest blocking keys are: {}",
                nearest
                    .iter()
                    .map(|key| format!("`{key}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    }
    diagnostic
}

/// Levenshtein distance over characters.
fn edit_distance(left: &str, right: &str) -> usize {
    let right = right.chars().collect::<Vec<_>>();
    let mut row = (0..=right.len()).collect::<Vec<_>>();
    for (i, left) in left.chars().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, right) in right.iter().enumerate() {
            let current = row[j + 1];
            row[j + 1] = (previous + usize::from(left != *right))
                .min(row[j] + 1)
                .min(current + 1);
            previous = current;
        }
    }
    row[right.len()]
}

impl fmt::Display for SchemaMergeReport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, entry) in self.entries.iter().enumerate() {
            if index > 0 {
                formatter.write_str("\n")?;
            }
            entry.fmt(formatter)?;
        }
        Ok(())
    }
}

impl fmt::Display for SchemaMergeOutcome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let side = |side: &SchemaMergeSide| match side {
            SchemaMergeSide::Ours => "ours",
            SchemaMergeSide::Theirs => "theirs",
            SchemaMergeSide::Both => "both",
        };
        let kind = |kind: &SchemaConflictKind| match kind {
            SchemaConflictKind::AddAdd => "add_add",
            SchemaConflictKind::ModifyModify => "modify_modify",
            SchemaConflictKind::ModifyDelete => "modify_delete",
        };
        match self {
            Self::Kept(s) => write!(formatter, "kept {}", side(s)),
            Self::Dropped(s) => write!(formatter, "dropped {}", side(s)),
            Self::Structural { side: s, cause } => {
                write!(formatter, "structural {} ({})", side(s), cause.as_str())
            }
            Self::Undecided { side: s, cause } => {
                write!(formatter, "undecided {} ({})", side(s), cause.as_str())
            }
            Self::Accepted(outcome) => write!(formatter, "accepted {outcome}"),
            Self::Overridden(s) => write!(formatter, "overridden {}", side(s)),
            Self::Conflict(k) => write!(formatter, "conflict {}", kind(k)),
            Self::Unresolved(k) => write!(formatter, "unresolved {}", kind(k)),
            Self::WorkspaceOnly => formatter.write_str("workspace_only"),
        }
    }
}

impl fmt::Display for SchemaMergeEntry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.outcome, self.key)?;
        for (name, value) in [
            ("base", &self.base),
            ("ours", &self.ours),
            ("theirs", &self.theirs),
            ("workspace", &self.workspace),
        ] {
            write!(formatter, "\n  {name}: {}", display_value(value.as_ref()))?;
        }
        Ok(())
    }
}

pub(crate) fn display_value(value: Option<&SchemaMergeItem>) -> String {
    match value {
        None => "absent".to_owned(),
        Some(SchemaMergeItem::Fact(fact)) => json(fact),
        Some(SchemaMergeItem::Capability(_)) => "required".to_owned(),
    }
}

fn json(value: &impl Serialize) -> String {
    to_canonical_json(value)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_else(|| "<over the canonical ceiling>".to_owned())
}

/// Why a merge of divergent histories cannot proceed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MigrationMergeError {
    /// `migration_merge_dropped_change`: the workspace loses at least one
    /// change it was not proven unable to keep (a
    /// [`SchemaMergeOutcome::Dropped`], [`SchemaMergeOutcome::Undecided`] or
    /// [`SchemaMergeOutcome::Unresolved`] entry) and the change is not
    /// accepted. The report holds every entry.
    Refused(Box<SchemaMergeReport>),
    /// An input, history or validation contract failed.
    Contract(Diagnostic),
}

impl MigrationMergeError {
    /// Return the error as a diagnostic: a refusal is
    /// `migration_merge_dropped_change` with the `dropped`, `undecided` and
    /// `unresolved` counts of distinct keys in each class.
    pub fn diagnostic(&self) -> Diagnostic {
        match self {
            Self::Refused(report) => {
                let [dropped, undecided, unresolved] = report
                    .counts()
                    .map(|count| i64::try_from(count).unwrap_or(i64::MAX));
                Diagnostic::new(
                    ErrorCode::MIGRATION_MERGE_DROPPED_CHANGE,
                    "the workspace schema loses changes of the merged heads it was not proven \
                     unable to keep",
                )
                .with_detail("dropped", dropped)
                .with_detail("undecided", undecided)
                .with_detail("unresolved", unresolved)
            }
            Self::Contract(diagnostic) => diagnostic.clone(),
        }
    }
}

impl fmt::Display for MigrationMergeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(report) => {
                let [dropped, undecided, unresolved] = report.counts();
                write!(
                    formatter,
                    "migration_merge_dropped_change: the workspace schema drops {dropped} \
                     change(s) of the merged heads it could keep, {undecided} the merge could \
                     not decide and {unresolved} unresolved conflict(s)"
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
/// then classifies it as a [`SchemaMergeOutcome`]. A conflict the workspace
/// leaves at the base value is *unresolved*. A changed key the workspace left
/// at the base value is a drop candidate:
///
/// - *structural* when the infeasibility rule proves it cannot be kept: an
///   intrinsic prerequisite of its changed fact is neither in the workspace,
///   nor supplied by a feasible candidate, nor at an unresolved key; or the
///   workspace keeps an intrinsic dependent of the fact it removes that is
///   not at an unresolved key and that no feasible candidate removes or
///   changes to a value that no longer needs it; decided over the
///   candidates of both heads to a fixed point;
/// - *dropped* otherwise, when re-applying it with a tried set of other
///   feasible candidates validates (fact assembler, declared-schema checks,
///   resolver, dependency completeness);
/// - *undecided* otherwise.
///
/// Dropped, undecided and unresolved entries block: the merge is refused
/// with [`MigrationMergeError::Refused`] unless `accepted` names each of them
/// by its displayed key ([`SchemaMergeKey`]'s `Display`), which reports it as
/// [`SchemaMergeOutcome::Accepted`]; an accepted key that names no blocking
/// entry is `migration_merge_unknown_accepted_drop`. A merge therefore never
/// succeeds while a dropped or conflicting change the workspace did not keep
/// is unaccepted, unless the infeasibility rule proves it impossible whatever
/// value resolves each unresolved conflict; a change that depends on an
/// unresolved conflict is never structural, so accepting the conflict
/// still leaves it blocking under its own key. Kept, overridden,
/// resolved-conflict and workspace-only entries never block.
///
/// The search only tells dropped from undecided, for the report. The sets
/// tried, in order: the connected set (the prerequisites of a changed fact
/// in that side's head, the dependents of a replaced fact in the base); then,
/// for a feasible candidate, its reduced connected set (less the value
/// changes of facts the workspace already holds, which a prerequisite edge
/// pulls in by identity alone); all feasible candidates together; the
/// candidate with every candidate whose connected set lies in the feasible
/// candidates and validates; and all feasible candidates less one failing
/// candidate and those whose reduced connected sets hold it. For `N`
/// candidates this validates at most `4N + 2` schemas.
///
/// All four schemas are read under `context`; the workspace must validate
/// under it. Pure: no history, file or provider access.
pub fn merge_declared_schemas(
    base: &DeclaredSchema,
    ours: &DeclaredSchema,
    theirs: &DeclaredSchema,
    workspace: &DeclaredSchema,
    accepted: &BTreeSet<String>,
    context: &ManagedDeltaContext,
) -> Result<SchemaMergeReport, MigrationMergeError> {
    let entries = compare(base, ours, theirs, workspace, context)?;
    SchemaMergeReport {
        entries,
        history: None,
    }
    .accept_drops(accepted)
}

/// Keep aliases of identical schemas, classify each distinct schema once and
/// attach the exact entry indices before accepting drops across comparisons.
pub(crate) fn compare_bases<'a>(
    mut history: HistoryReport,
    bases: impl IntoIterator<Item = (&'a MigrationComparisonBase, &'a DeclaredSchema)>,
    targets: [&DeclaredSchema; 2],
    workspace: &DeclaredSchema,
    accepted: &BTreeSet<String>,
    context: &ManagedDeltaContext,
) -> Result<SchemaMergeReport, MigrationMergeError> {
    let mut grouped = BTreeMap::new();
    for (label, schema) in bases {
        let (_, labels) = grouped
            .entry(
                schema
                    .declared_identity_fingerprint()
                    .as_fingerprint()
                    .digest(),
            )
            .or_insert_with(|| (schema, BTreeSet::new()));
        labels.insert(label.clone());
    }
    let mut groups: Vec<_> = grouped.into_values().collect();
    groups.sort_by(|(_, a), (_, b)| a.cmp(b));
    let extended = matches!(history.base, MigrationComparisonBase::Combined(_));
    let mut tagged = Vec::new();
    for (index, (schema, labels)) in groups.into_iter().enumerate() {
        if extended {
            history.comparisons.push(MergeComparison {
                bases: labels.into_iter().collect(),
                entries: Vec::new(),
            });
        }
        tagged.extend(
            compare(schema, targets[0], targets[1], workspace, context)?
                .into_iter()
                .map(|entry| (index, entry)),
        );
    }
    tagged.sort_by(|(_, a), (_, b)| a.key.cmp(&b.key));
    let mut entries = Vec::with_capacity(tagged.len());
    for (group, entry) in tagged {
        if extended {
            history.comparisons[group].entries.push(entries.len());
        }
        entries.push(entry);
    }
    SchemaMergeReport {
        entries,
        history: Some(Box::new(history)),
    }
    .accept_drops(accepted)
}

fn compare(
    base: &DeclaredSchema,
    ours: &DeclaredSchema,
    theirs: &DeclaredSchema,
    workspace: &DeclaredSchema,
    context: &ManagedDeltaContext,
) -> Result<Vec<SchemaMergeEntry>, Diagnostic> {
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
    let mut unresolved = BTreeSet::new();
    for key in keys {
        let (bv, ov, tv, wv) = (b.get(key), o.get(key), t.get(key), w.get(key));
        let outcome = match classify(bv, ov, tv) {
            Change::Unchanged if wv == bv => continue,
            Change::Unchanged => SchemaMergeOutcome::WorkspaceOnly,
            Change::Conflict(kind) if wv == bv => {
                unresolved.insert(key.clone());
                SchemaMergeOutcome::Unresolved(kind)
            }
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
            workspace: FactEdges::of(workspace)?,
        };
        let mut probe = Probe {
            workspace: &w,
            drops: &drops,
            format: workspace.format(),
            context,
            results: BTreeMap::new(),
        };
        let connected = drops
            .iter()
            .map(|(key, (side, _))| {
                (
                    key.clone(),
                    connected_drops(key, *side, &drops, &b, &graphs),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut search = Search {
            drops: &drops,
            base: &b,
            workspace: &w,
            graphs: &graphs,
            connected: &connected,
            unresolved: &unresolved,
            pool: None,
        };
        for entry in &mut entries {
            let SchemaMergeOutcome::Dropped(side) = entry.outcome else {
                continue;
            };
            let Err(cause) = probe.check(&connected[&entry.key]) else {
                continue;
            };
            entry.outcome = match search.decide(&entry.key, &mut probe) {
                Found::Valid => continue,
                Found::Impossible => SchemaMergeOutcome::Structural { side, cause },
                Found::Unknown => SchemaMergeOutcome::Undecided { side, cause },
            };
        }
    }

    Ok(entries)
}

pub(crate) type Items = BTreeMap<SchemaMergeKey, SchemaMergeItem>;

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

/// A natural, one-sided change is inherited. Record a choice for conflicts
/// (even if the join kept the fork) and for any departure from inheritance.
pub(crate) fn is_resolution(
    fork: Option<&SchemaMergeItem>,
    inputs: [Option<&SchemaMergeItem>; 2],
    joined: Option<&SchemaMergeItem>,
    disputed: bool,
) -> bool {
    if disputed && inputs[0] != inputs[1] {
        return true;
    }
    match classify(fork, inputs[0], inputs[1]) {
        Change::Unchanged => fork != joined,
        Change::Changed(_, value) => value != joined,
        Change::Conflict(_) => true,
    }
}

fn fact_key(id: SchemaFactId) -> SchemaMergeKey {
    match id {
        SchemaFactId::Type(id) => SchemaMergeKey::Declaration(id.label().clone()),
        SchemaFactId::Struct(id) => SchemaMergeKey::Declaration(id.label().clone()),
        SchemaFactId::Sub(id) => SchemaMergeKey::Sub(id.subtype().clone()),
        id => SchemaMergeKey::Fact(id),
    }
}

pub(crate) fn items(schema: &DeclaredSchema) -> Result<Items, Diagnostic> {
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
                ErrorCode::MIGRATION_MERGE_AMBIGUOUS_KEY,
                "a merged schema declares one label twice or one type with two supertypes",
            ));
        }
    }
    Ok(items)
}

/// Combine two common tips without consulting the proposed workspace.
pub(crate) fn combined_base(
    fork: &DeclaredSchema,
    left: &DeclaredSchema,
    right: &DeclaredSchema,
    disputed: &mut BTreeSet<SchemaMergeKey>,
    context: &ManagedDeltaContext,
) -> Result<(DeclaredSchema, Option<Diagnostic>), Diagnostic> {
    let [k, a, b] = [fork, left, right].map(items);
    let (k, a, b) = (k?, a?, b?);
    let mut combined = Items::new();
    for key in k
        .keys()
        .chain(a.keys())
        .chain(b.keys())
        .collect::<BTreeSet<_>>()
    {
        let value = match classify(k.get(key), a.get(key), b.get(key)) {
            Change::Unchanged => k.get(key),
            Change::Changed(_, value) => value,
            Change::Conflict(_) => {
                disputed.insert(key.clone());
                k.get(key)
            }
        };
        if let Some(value) = value {
            combined.insert(key.clone(), value.clone());
        }
    }
    match validated(&combined, fork.format(), context) {
        Ok(schema) => Ok((schema, None)),
        Err(cause) => {
            disputed.extend(
                k.keys()
                    .chain(combined.keys())
                    .filter(|key| k.get(*key) != combined.get(*key))
                    .cloned(),
            );
            Ok((fork.clone(), Some(delta_diagnostic(cause))))
        }
    }
}

pub(crate) fn differing_keys(
    left: &DeclaredSchema,
    right: &DeclaredSchema,
) -> Result<BTreeSet<SchemaMergeKey>, Diagnostic> {
    let (left, right) = (items(left)?, items(right)?);
    Ok(left
        .keys()
        .chain(right.keys())
        .filter(|key| left.get(*key) != right.get(*key))
        .cloned()
        .collect())
}

pub(crate) fn preserves_retained(
    start: &DeclaredSchema,
    workspace: &DeclaredSchema,
    intermediate: &DeclaredSchema,
) -> Result<bool, Diagnostic> {
    let (s, w, i) = (items(start)?, items(workspace)?, items(intermediate)?);
    Ok(s.iter()
        .all(|(k, v)| w.get(k) != Some(v) || i.get(k) == Some(v)))
}

/// The schema a transplanted step reaches: the per-key merge of `base`,
/// `start` and `side` (the head the arm starts at, and the transplanted side
/// after the step). Conflicts and the given workspace keys (structural,
/// accepted, or disputed) take the workspace value. An invalid intermediate
/// is returned as a validation failure; the next schema move may make it
/// representable. Errors reading the input schemas are always fatal.
pub(crate) fn merged_schema(
    base: &DeclaredSchema,
    start: &DeclaredSchema,
    side: &DeclaredSchema,
    workspace: &DeclaredSchema,
    workspace_keys: &BTreeSet<SchemaMergeKey>,
    context: &ManagedDeltaContext,
) -> Result<Result<DeclaredSchema, DeltaError>, Diagnostic> {
    let [b, o, t, w] = [base, start, side, workspace].map(items);
    let (b, o, t, w) = (b?, o?, t?, w?);
    let mut merged = Items::new();
    for key in b
        .keys()
        .chain(o.keys())
        .chain(t.keys())
        .chain(workspace_keys)
    {
        let value = match classify(b.get(key), o.get(key), t.get(key)) {
            _ if workspace_keys.contains(key) => w.get(key),
            Change::Unchanged => b.get(key),
            Change::Changed(_, value) => value,
            Change::Conflict(_) => w.get(key),
        };
        if let Some(value) = value {
            merged.insert(key.clone(), value.clone());
        }
    }
    Ok(validated(&merged, workspace.format(), context))
}

/// Validate a schema the way the workspace compiler and `make` would.
fn validate(
    items: &Items,
    format: FormatVersion,
    context: &ManagedDeltaContext,
) -> Result<(), DeltaError> {
    validated(items, format, context).map(|_| ())
}

/// Assemble `items` and validate the result as [`validate`] does.
fn validated(
    items: &Items,
    format: FormatVersion,
    context: &ManagedDeltaContext,
) -> Result<DeclaredSchema, DeltaError> {
    #[cfg(test)]
    tests::VALIDATIONS.with(|count| count.set(count.get() + 1));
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
    Ok(declared)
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
    workspace: FactEdges,
}

/// Validation of the workspace with some drop candidates re-applied, cached
/// by candidate set.
struct Probe<'a> {
    workspace: &'a Items,
    drops: &'a Drops,
    format: FormatVersion,
    context: &'a ManagedDeltaContext,
    results: BTreeMap<BTreeSet<SchemaMergeKey>, Result<(), ErrorCode>>,
}

impl Probe<'_> {
    fn check(&mut self, keys: &BTreeSet<SchemaMergeKey>) -> Result<(), ErrorCode> {
        if let Some(result) = self.results.get(keys) {
            return *result;
        }
        let mut candidate = self.workspace.clone();
        for key in keys {
            match &self.drops[key].1 {
                Some(item) => candidate.insert(key.clone(), item.clone()),
                None => candidate.remove(key),
            };
        }
        let result = validate(&candidate, self.format, self.context)
            .map_err(|error| delta_diagnostic(error).code());
        self.results.insert(keys.clone(), result);
        result
    }
}

/// Whether a drop candidate of `side` may be re-applied together with one
/// of `other`: candidates of the other head never are, unless both heads
/// made the root change.
fn compatible(side: SchemaMergeSide, other: SchemaMergeSide) -> bool {
    side == SchemaMergeSide::Both || other == side || other == SchemaMergeSide::Both
}

/// Whether `prerequisite` is required by the fact `id` in every schema, so
/// that dependency completeness refuses any schema holding `id` without it.
/// An ownership's value-type path, a specialization's subtype path and a
/// function's references depend on the rest of the schema and are not.
fn intrinsic(id: &SchemaFactId, prerequisite: &SchemaFactId) -> bool {
    match id {
        SchemaFactId::Owns(_) => matches!(prerequisite, SchemaFactId::Type(_)),
        SchemaFactId::Relates(_) => {
            matches!(
                prerequisite,
                SchemaFactId::Type(_) | SchemaFactId::Relates(_)
            )
        }
        SchemaFactId::Function(_) => false,
        _ => true,
    }
}

/// What [`Search::decide`] learnt about keeping one drop candidate.
enum Found {
    /// A tried set holding the candidate validates.
    Valid,
    /// The infeasibility fixed point excludes the candidate.
    Impossible,
    /// Neither.
    Unknown,
}

/// Decides whether a drop candidate whose connected set fails re-applies
/// together with other candidates, or is proven unable to.
///
/// A head's changes are valid together (they form that head), so a failure
/// comes from a change the root needs without a dependency edge (two
/// annotations on related subjects, say) or from a candidate that collides
/// with the workspace's other content.
struct Search<'a> {
    drops: &'a Drops,
    base: &'a Items,
    workspace: &'a Items,
    graphs: &'a Graphs,
    connected: &'a BTreeMap<SchemaMergeKey, BTreeSet<SchemaMergeKey>>,
    /// Unresolved conflicts: the developer may resolve each to any value, so
    /// their keys can supply a prerequisite or free a dependent.
    unresolved: &'a BTreeSet<SchemaMergeKey>,
    /// The feasible candidates, computed once.
    pool: Option<BTreeSet<SchemaMergeKey>>,
}

impl Search<'_> {
    /// Whether `root` is infeasible, or else whether some set of feasible
    /// candidates holding it validates, as [`merge_declared_schemas`] tries
    /// them. The pool and each set without one failing candidate are shared
    /// by every root, so the whole classification validates at most
    /// `4 * drops + 2` schemas.
    fn decide(&mut self, root: &SchemaMergeKey, probe: &mut Probe<'_>) -> Found {
        let pool = self.feasible().clone();
        if !pool.contains(root) {
            return Found::Impossible;
        }
        let connected = self.connected;
        let held = |key: &SchemaMergeKey| {
            matches!(
                (&self.drops[key].1, self.workspace.get(key)),
                (Some(SchemaMergeItem::Fact(change)), Some(SchemaMergeItem::Fact(held)))
                    if change.id() == held.id()
            )
        };
        let reduced = pool
            .iter()
            .map(|root| {
                let set = connected[root]
                    .iter()
                    .filter(|key| *key == root || (pool.contains(*key) && !held(key)))
                    .cloned()
                    .collect::<BTreeSet<_>>();
                (root, set)
            })
            .collect::<BTreeMap<_, _>>();
        if probe.check(&reduced[root]).is_ok() || probe.check(&pool).is_ok() {
            return Found::Valid;
        }
        let (passing, failing): (Vec<_>, Vec<_>) =
            pool.iter().filter(|key| *key != root).partition(|key| {
                connected[*key].is_subset(&pool) && probe.check(&connected[*key]).is_ok()
            });
        // ponytail: a valid set that leaves out two or more colliding
        // candidates at once is not searched; that root stays undecided.
        let with = std::iter::once(root)
            .chain(passing)
            .flat_map(|key| &connected[key])
            .filter(|key| pool.contains(*key))
            .cloned()
            .collect();
        let found = probe.check(&with).is_ok()
            || failing
                .into_iter()
                .filter(|failing| !reduced[root].contains(*failing))
                .any(|failing| {
                    let without = pool
                        .iter()
                        .filter(|key| !reduced[key].contains(failing))
                        .cloned()
                        .collect();
                    probe.check(&without).is_ok()
                });
        if found { Found::Valid } else { Found::Unknown }
    }

    /// Return the candidates, of either side, that some set of candidates
    /// could re-apply, removing unsupported ones to a fixed point. A
    /// candidate outside it is in no valid workspace the drops can form.
    fn feasible(&mut self) -> &BTreeSet<SchemaMergeKey> {
        if self.pool.is_none() {
            let mut pool = self.drops.keys().cloned().collect::<BTreeSet<_>>();
            while let Some(unsupported) =
                pool.iter().find(|key| !self.supported(key, &pool)).cloned()
            {
                pool.remove(&unsupported);
            }
            self.pool = Some(pool);
        }
        self.pool.as_ref().expect("the pool was computed")
    }

    /// The fact edges of the head whose value a `side` candidate re-applies.
    fn head(&self, side: SchemaMergeSide) -> &FactEdges {
        match side {
            SchemaMergeSide::Theirs => &self.graphs.theirs,
            SchemaMergeSide::Ours | SchemaMergeSide::Both => &self.graphs.ours,
        }
    }

    /// Whether `key` could validate with candidates of `pool`: each intrinsic
    /// prerequisite of its changed fact is in the workspace, supplied by a
    /// candidate of `pool` or at an unresolved key, and each intrinsic
    /// dependent, in the workspace, of the fact it removes is at an
    /// unresolved key, removed by a candidate of `pool`, or changed by one to
    /// a value that no longer needs it (read from that candidate's head,
    /// since a redefinition can drop an edge such as `as`). Unresolved keys
    /// over-approximate: whatever value resolves them, the claim stays
    /// sound.
    fn supported(&self, key: &SchemaMergeKey, pool: &BTreeSet<SchemaMergeKey>) -> bool {
        let holds = |id: &SchemaFactId, item: Option<&SchemaMergeItem>| matches!(item, Some(SchemaMergeItem::Fact(fact)) if fact.id() == *id);
        let (side, changed) = &self.drops[key];
        if let Some(SchemaMergeItem::Fact(fact)) = changed {
            let head = self.head(*side);
            let id = fact.id();
            let supplied = |prerequisite: &SchemaFactId| {
                let at = fact_key(prerequisite.clone());
                holds(prerequisite, self.workspace.get(&at))
                    || self.unresolved.contains(&at)
                    || (pool.contains(&at) && holds(prerequisite, self.drops[&at].1.as_ref()))
            };
            if head
                .prerequisites
                .get(&id)
                .into_iter()
                .flatten()
                .any(|prerequisite| intrinsic(&id, prerequisite) && !supplied(prerequisite))
            {
                return false;
            }
        }
        if let Some(SchemaMergeItem::Fact(removed)) = self.base.get(key)
            && !holds(&removed.id(), changed.as_ref())
        {
            let id = removed.id();
            let needs = |side: SchemaMergeSide, dependent: &SchemaFactId| {
                intrinsic(dependent, &id)
                    && self
                        .head(side)
                        .prerequisites
                        .get(dependent)
                        .is_some_and(|prerequisites| prerequisites.contains(&id))
            };
            let removable = |dependent: &SchemaFactId| {
                let at = fact_key(dependent.clone());
                at == *key
                    || self.unresolved.contains(&at)
                    || (pool.contains(&at)
                        && match &self.drops[&at] {
                            (side, changed) if holds(dependent, changed.as_ref()) => {
                                !needs(*side, dependent)
                            }
                            _ => true,
                        })
            };
            if self
                .graphs
                .workspace
                .dependents
                .get(&id)
                .into_iter()
                .flatten()
                .any(|dependent| intrinsic(dependent, &id) && !removable(dependent))
            {
                return false;
            }
        }
        true
    }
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
            if drops
                .get(&key)
                .is_some_and(|(side, _)| compatible(root_side, *side))
                && included.insert(key.clone())
            {
                pending.push(key);
            }
        }
    }
    included
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use type_bridge_contract::capability::CapabilitySet;
    use type_bridge_contract::fingerprint::SemanticProfileId;
    use type_bridge_contract::managed_scope::ManagedScopeId;
    use type_bridge_schema_compat::typeql_to_declared;

    use super::*;

    thread_local! {
        /// Schemas validated by this thread, counted by `validated`.
        pub(super) static VALIDATIONS: Cell<usize> = const { Cell::new(0) };
    }

    fn schema(text: &str) -> DeclaredSchema {
        typeql_to_declared(
            DocumentId::new("merge-cost.tql").unwrap(),
            &format!("define {text}"),
        )
        .unwrap()
    }

    fn counted(
        base: &str,
        ours: &str,
        theirs: &str,
        workspace: &str,
    ) -> (Result<SchemaMergeReport, MigrationMergeError>, usize) {
        let context = ManagedDeltaContext::new(
            ManagedScopeId::new("merge-cost").unwrap(),
            SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
            type_bridge_schema::BUILTIN_SCHEMA_CAPABILITY_IDS
                .iter()
                .map(|id| CapabilityId::new(*id).unwrap())
                .collect::<CapabilitySet>(),
        );
        let [base, ours, theirs, workspace] = [base, ours, theirs, workspace].map(schema);
        VALIDATIONS.with(|count| count.set(0));
        let result = merge_declared_schemas(
            &base,
            &ours,
            &theirs,
            &workspace,
            &BTreeSet::new(),
            &context,
        );
        (result, VALIDATIONS.with(Cell::get))
    }

    /// Ours gives `company` `n` ownerships and theirs removes `company`: each
    /// ownership is infeasible and costs only its own connected check.
    #[test]
    fn infeasible_drops_cost_one_validation_each() {
        let n = 100;
        let attributes = (0..n)
            .map(|index| format!("attribute n{index}, value string;"))
            .collect::<String>();
        let owns = (0..n)
            .map(|index| format!(", owns n{index}"))
            .collect::<String>();
        let base = format!("entity person; entity company; {attributes}");
        let ours = format!("entity person; entity company{owns}; {attributes}");
        let theirs = format!("entity person; {attributes}");
        let (result, validations) = counted(&base, &ours, &theirs, &theirs);
        let report = result.expect("every ownership is structural");
        let structural = report
            .entries()
            .iter()
            .filter(|entry| matches!(entry.outcome(), SchemaMergeOutcome::Structural { .. }))
            .count();
        assert_eq!(structural, n);
        // The workspace itself, then one connected check per ownership.
        assert_eq!(validations, n + 1);
    }

    /// Four specialization cardinalities valid only together, beside three
    /// ownerships of a type the other side removed, and a key that collides
    /// with the workspace: the cardinalities are found without a subset
    /// search, within the bound.
    #[test]
    fn the_fallback_stays_within_the_linear_bound() {
        let relations = |cards: [&str; 4]| {
            format!(
                "relation r0, relates m0 @card({}); relation r1 sub r0, relates m1 as m0 @card({}); \
                 relation r2 sub r1, relates m2 as m1 @card({}); \
                 relation r3 sub r2, relates m3 as m2 @card({});",
                cards[0], cards[1], cards[2], cards[3]
            )
        };
        let old = relations(["0..10", "0..9", "0..8", "0..7"]);
        let new = relations(["100..110", "101..109", "102..108", "103..107"]);
        let attributes = "attribute n1, value string; attribute n2, value string; \
            attribute n3, value string; attribute code, value string;";
        let base = format!("{old} entity company; entity person, owns code; {attributes}");
        let ours = format!(
            "{new} entity company, owns n1, owns n2, owns n3; \
             entity person, owns code @key; {attributes}"
        );
        let theirs = format!("{old} entity person, owns code @card(0..5); {attributes}");
        let (result, validations) = counted(&base, &ours, &theirs, &theirs);
        let Err(MigrationMergeError::Refused(report)) = result else {
            panic!("the four cardinalities can be kept together");
        };
        let dropped = report
            .entries()
            .iter()
            .filter(|entry| entry.outcome() == &SchemaMergeOutcome::Dropped(SchemaMergeSide::Ours))
            .count();
        assert_eq!(dropped, 4);
        let candidates = 4 + 3 + 1;
        assert!(validations <= 4 * candidates + 2, "{validations}");
    }
}
