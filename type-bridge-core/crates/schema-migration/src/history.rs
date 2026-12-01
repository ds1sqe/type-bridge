//! Canonical V2 discovery and pure migration-history graph planning.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use type_bridge_contract::error_code::ErrorCode;

use serde_json::Value;
use type_bridge_contract::codec::from_canonical_json;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::migration::{MigrationFormat, MigrationId, MigrationManifestDigest};
use type_bridge_contract::schema::DeclaredSchema;
use type_bridge_schema::ManagedDeltaContext;

use crate::manifest::{
    peek_manifest_declares_legacy_bridge, peek_manifest_identity, peek_manifest_semantic_profile,
};
use crate::profile::MigrationProfile;
use crate::{
    MigrationDirectory, VerifiedSchemaMigrationManifest, decode_verified_manifest,
    encode_verified_manifest,
};

const CANONICAL_MIGRATION_SUFFIX: &str = ".tbmigration.json";

#[derive(Clone, Eq, PartialEq)]
struct CanonicalMigrationFileEvidence {
    bytes: Vec<u8>,
    digest: MigrationManifestDigest,
}

/// Exact canonical-file authority retained from one successful discovery.
///
/// The evidence binds direct canonical membership, the exact bytes used for
/// verification, and their raw SHA-256 digests. Revalidation always reads
/// through the same caller-retained [`MigrationDirectory`] capability, so a
/// later ambient pathname replacement cannot redirect the comparison.
#[derive(Clone, Eq, PartialEq)]
pub struct CanonicalMigrationHistoryEvidence {
    files: BTreeMap<PathBuf, CanonicalMigrationFileEvidence>,
}

impl fmt::Debug for CanonicalMigrationHistoryEvidence {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let files = self
            .files
            .iter()
            .map(|(path, evidence)| (path, evidence.bytes.len(), evidence.digest.to_hex()))
            .collect::<Vec<_>>();
        formatter
            .debug_struct("CanonicalMigrationHistoryEvidence")
            .field("files", &files)
            .finish()
    }
}

impl CanonicalMigrationHistoryEvidence {
    fn from_candidates(candidates: Vec<CanonicalCandidate>) -> Self {
        let files = candidates
            .into_iter()
            .map(|candidate| {
                let digest = MigrationManifestDigest::compute(&candidate.bytes);
                (
                    candidate.path,
                    CanonicalMigrationFileEvidence {
                        digest,
                        bytes: candidate.bytes,
                    },
                )
            })
            .collect();
        Self { files }
    }

    /// Require canonical membership and every discovered byte to remain exact.
    pub fn require_unchanged(&self, directory: &MigrationDirectory) -> Result<(), Diagnostic> {
        let candidates = collect_canonical_candidates(directory).map_err(|cause| {
            Diagnostic::new(ErrorCode::MIGRATION_HISTORY_AUTHORITY_REVALIDATION_FAILED, "canonical migration authority cannot be revalidated through its retained directory")
            .with_detail("cause_code", cause.code().as_str().to_owned())
            .with_detail("cause", cause.to_string())
        })?;

        let expected_names = self.files.keys().cloned().collect::<BTreeSet<_>>();
        let observed_names = candidates
            .iter()
            .map(|candidate| candidate.path.clone())
            .collect::<BTreeSet<_>>();
        if expected_names != observed_names {
            let added = observed_names
                .difference(&expected_names)
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>();
            let removed = expected_names
                .difference(&observed_names)
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>();
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_HISTORY_AUTHORITY_MEMBERSHIP_CHANGED,
                "canonical migration file membership changed after discovery",
            )
            .with_detail("added", added)
            .with_detail("removed", removed));
        }

        for candidate in candidates {
            let path = candidate.path;
            let expected = &self.files[&path];
            let observed_digest = MigrationManifestDigest::compute(&candidate.bytes);
            if observed_digest != expected.digest {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_HISTORY_AUTHORITY_DIGEST_CHANGED,
                    "canonical migration file digest changed after discovery",
                )
                .with_detail("file", path.display().to_string())
                .with_detail("expected_digest", expected.digest.to_hex())
                .with_detail("observed_digest", observed_digest.to_hex()));
            }
            // The byte comparison remains authoritative even in the presence
            // of a hypothetical digest collision.
            if candidate.bytes != expected.bytes {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_HISTORY_AUTHORITY_BYTES_CHANGED,
                    "canonical migration file bytes changed after discovery",
                )
                .with_detail("file", path.display().to_string()));
            }
        }
        Ok(())
    }
}

/// The fork selected by [`MigrationHistoryGraph::merge_base`], or genesis.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum MigrationMergeBase {
    /// No common ancestor. Use the history's genesis schema.
    Genesis,
    /// Use this common ancestor's verified target schema.
    Migration(MigrationId),
}

/// The base used to compare the two heads of a history merge.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum MigrationComparisonBase {
    /// The heads share no ancestor. Compare against genesis.
    Genesis,
    /// Compare against this migration's verified target schema.
    Migration(MigrationId),
    /// Combine the two frontier members, in identity order, over their fork.
    Combined([MigrationId; 2]),
}

/// A validated DAG whose only node authority is a verified canonical manifest.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigrationHistoryGraph {
    children: BTreeMap<MigrationId, BTreeSet<MigrationId>>,
    heads: Vec<MigrationId>,
    manifests: BTreeMap<MigrationId, VerifiedSchemaMigrationManifest>,
    parents: BTreeMap<MigrationId, BTreeSet<MigrationId>>,
    topological: Vec<MigrationId>,
}

impl MigrationHistoryGraph {
    /// Build and validate a complete history graph from verified manifests only.
    pub fn from_verified(
        manifests: impl IntoIterator<Item = VerifiedSchemaMigrationManifest>,
    ) -> Result<Self, Diagnostic> {
        let mut by_id = BTreeMap::new();
        for manifest in manifests {
            let id = manifest.id().clone();
            if by_id.insert(id, manifest).is_some() {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_HISTORY_DUPLICATE_ID,
                    "migration history contains a duplicate compound identity",
                ));
            }
        }

        // The legacy-frontier bridge is unique per lineage and, when present,
        // is the sole root: every other manifest must descend from it so the
        // scope has one graph frontier rather than two competing histories.
        let bridges = by_id
            .values()
            .filter(|manifest| manifest.is_legacy_bridge())
            .map(|manifest| manifest.id().clone())
            .collect::<Vec<_>>();
        if bridges.len() > 1 {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_HISTORY_MULTIPLE_LEGACY_BRIDGES,
                "migration history contains more than one legacy-frontier bridge",
            ));
        }
        if let Some(bridge) = bridges.first() {
            for (id, manifest) in &by_id {
                if manifest.parents().is_empty() && id != bridge {
                    return Err(Diagnostic::new(
                        ErrorCode::MIGRATION_HISTORY_ROOT_BESIDE_LEGACY_BRIDGE,
                        "a bridged lineage admits no root other than its legacy bridge",
                    ));
                }
            }
        }

        let mut parents = BTreeMap::new();
        let mut children = by_id
            .keys()
            .cloned()
            .map(|id| (id, BTreeSet::new()))
            .collect::<BTreeMap<_, _>>();
        for (id, manifest) in &by_id {
            let direct = manifest.parents().iter().cloned().collect::<BTreeSet<_>>();
            if direct.contains(id) {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_HISTORY_SELF_PARENT,
                    "migration history contains a self-parent edge",
                ));
            }
            for parent in &direct {
                if !by_id.contains_key(parent) {
                    return Err(Diagnostic::new(
                        ErrorCode::MIGRATION_HISTORY_MISSING_PARENT,
                        "migration history references a missing parent",
                    ));
                }
                children
                    .get_mut(parent)
                    .expect("validated parent has a child set")
                    .insert(id.clone());
            }
            parents.insert(id.clone(), direct);
        }

        let topological = topological_order(&parents, &children)?;
        validate_profile_lineage(&by_id, &parents, &children)?;
        // Directory discovery replays each manifest from its first parent's
        // target, but a history bundle carries its own source schemas, so the
        // graph itself requires every edge to continue its parent exactly.
        // The profile bridge's edge crosses profiles; the lineage rules above
        // check it.
        for (id, manifest) in &by_id {
            if manifest.is_profile_bridge() {
                continue;
            }
            for parent in &parents[id] {
                if by_id[parent].target_state() != manifest.source_state() {
                    return Err(Diagnostic::new(
                        ErrorCode::MIGRATION_HISTORY_PARENT_STATE_MISMATCH,
                        "a migration does not start at its parent's verified target state",
                    )
                    .with_detail("migration_id", display_id(id))
                    .with_detail("parent", display_id(parent)));
                }
            }
        }
        let heads = children
            .iter()
            .filter(|(_, children)| children.is_empty())
            .map(|(id, _)| id.clone())
            .collect();
        let graph = Self {
            children,
            heads,
            manifests: by_id,
            parents,
            topological,
        };
        for (id, children) in &graph.children {
            if children.len() > 1 && graph.is_merge_arm(&graph.manifests[id]) {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_MANIFEST_JOIN_SHAPE,
                    "a merge arm can have only its owning join as a child",
                )
                .with_detail("arm", display_id(id))
                .with_detail(
                    "children",
                    children.iter().map(display_id).collect::<Vec<_>>(),
                ));
            }
        }
        Ok(graph)
    }

    /// Return the number of verified history nodes.
    pub fn len(&self) -> usize {
        self.manifests.len()
    }

    /// Return whether the history is empty.
    pub fn is_empty(&self) -> bool {
        self.manifests.is_empty()
    }

    /// Return one verified manifest by compound identity.
    pub fn manifest(&self, id: &MigrationId) -> Option<&VerifiedSchemaMigrationManifest> {
        self.manifests.get(id)
    }

    /// Iterate verified manifests in compound-identity order.
    pub fn manifests(
        &self,
    ) -> impl ExactSizeIterator<Item = (&MigrationId, &VerifiedSchemaMigrationManifest)> {
        self.manifests.iter()
    }

    /// Return the history's single profile-upgrade bridge and its ancestors.
    ///
    /// Graph validation admits at most one bridge, and every manifest on the
    /// profile it moves from is one of these ancestors.
    pub(crate) fn profile_bridge_with_ancestors(
        &self,
    ) -> Option<(&VerifiedSchemaMigrationManifest, BTreeSet<MigrationId>)> {
        let bridge = self
            .manifests
            .values()
            .find(|manifest| manifest.is_profile_bridge())?;
        Some((bridge, reachable(bridge.id(), &self.parents)))
    }

    /// Return deterministic topological order with compound-ID ready-node ties.
    pub fn topological_order(&self) -> &[MigrationId] {
        &self.topological
    }

    pub(crate) fn children_of(&self, id: &MigrationId) -> &BTreeSet<MigrationId> {
        &self.children[id]
    }

    /// Return every graph head in compound-identity order.
    pub fn heads(&self) -> &[MigrationId] {
        &self.heads
    }

    /// Return the implicit default head, rejecting ambiguous multi-head history.
    ///
    /// The refusal, `migration_history_ambiguous_default_head`, lists the
    /// `heads` and carries a `hint` naming `migration merge` and
    /// `migration rebase`.
    pub fn default_head(&self) -> Result<Option<&MigrationId>, Diagnostic> {
        match self.heads.as_slice() {
            [] => Ok(None),
            [head] => Ok(Some(head)),
            heads => Err(divergent_heads(
                Diagnostic::new(
                    ErrorCode::MIGRATION_HISTORY_AMBIGUOUS_DEFAULT_HEAD,
                    "implicit default head is ambiguous in a multi-head history",
                ),
                heads,
            )),
        }
    }

    /// Require an applied set to be valid for this history.
    ///
    /// Every parent of an applied manifest must be applied, except that an
    /// applied join needs only one applied parent: a database reaches a join
    /// through one of its arms. Without joins this is downward closure.
    pub fn validate_applied(&self, applied: &BTreeSet<MigrationId>) -> Result<(), Diagnostic> {
        for id in applied {
            let direct = self.parents.get(id).ok_or_else(|| {
                Diagnostic::new(
                    ErrorCode::MIGRATION_HISTORY_UNKNOWN_APPLIED_ID,
                    "applied set contains an identity outside verified history",
                )
            })?;
            if self.manifests[id].is_join() {
                if !direct.iter().any(|parent| applied.contains(parent)) {
                    return Err(Diagnostic::new(
                        ErrorCode::MIGRATION_HISTORY_JOIN_WITHOUT_APPLIED_PARENT,
                        "an applied join has no applied parent",
                    )
                    .with_detail("migration_id", display_id(id)));
                }
            } else if direct.iter().any(|parent| !applied.contains(parent)) {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_HISTORY_APPLIED_NOT_DOWNWARD_CLOSED,
                    "applied set omits an ancestor of an applied migration",
                ));
            }
        }
        Ok(())
    }

    /// Return the covered set: `applied` plus every ancestor of it.
    ///
    /// A covered manifest that is not applied lies on a branch an applied
    /// join superseded, and is never planned. Without joins the covered set
    /// equals `applied`.
    pub fn covered(
        &self,
        applied: &BTreeSet<MigrationId>,
    ) -> Result<BTreeSet<MigrationId>, Diagnostic> {
        self.validate_applied(applied)?;
        let mut covered = applied.clone();
        let mut pending = applied.iter().collect::<Vec<_>>();
        while let Some(id) = pending.pop() {
            for parent in &self.parents[id] {
                if covered.insert(parent.clone()) {
                    pending.push(parent);
                }
            }
        }
        Ok(covered)
    }

    /// Return maximal applied nodes, which form the applied reachability frontier.
    pub fn applied_frontier(
        &self,
        applied: &BTreeSet<MigrationId>,
    ) -> Result<Vec<MigrationId>, Diagnostic> {
        // An applied join can cover a path through an unapplied arm to another
        // applied head. Maxima of the ancestor closure include only applied tips.
        Ok(self.maximal(&self.covered(applied)?))
    }

    fn maximal(&self, applied: &BTreeSet<MigrationId>) -> Vec<MigrationId> {
        applied
            .iter()
            .filter(|id| {
                self.children[*id]
                    .iter()
                    .all(|child| !applied.contains(child))
            })
            .cloned()
            .collect()
    }

    /// Plan the unapplied manifests that bring `applied` to `targets`.
    ///
    /// The walk goes down from each target and stops at applied manifests.
    /// At an unapplied join it continues through one parent only: an applied
    /// parent when the join continues the whole frontier, otherwise (with
    /// no applied parent) the smallest parent continuing the whole frontier.
    /// No reachable entry is `migration_apply_join_unreachable`. Each
    /// non-join continues through all its parents. Reaching a manifest an
    /// applied join superseded (covered but not applied) is
    /// `migration_apply_target_superseded`. The result is in deterministic
    /// topological order. Two nodes supplying the same ordinary effect in the
    /// outcome are refused with `migration_apply_duplicate_effect`.
    pub fn plan_apply(
        &self,
        applied: &BTreeSet<MigrationId>,
        targets: &BTreeSet<MigrationId>,
    ) -> Result<Vec<MigrationId>, Diagnostic> {
        let route = self.apply_route(applied, targets)?;
        let mut outcome = applied.clone();
        outcome.extend(route.iter().cloned());
        self.check_apply_effects(&outcome)?;
        Ok(route)
    }

    /// Merge also uses the walk to schedule donors from a logical common
    /// lineage, which can contain alternate entries never applied together.
    pub(crate) fn apply_route(
        &self,
        applied: &BTreeSet<MigrationId>,
        targets: &BTreeSet<MigrationId>,
    ) -> Result<Vec<MigrationId>, Diagnostic> {
        let covered = self.covered(applied)?;
        let frontier = self.maximal(&covered);
        let required = self.walk_apply(targets, applied, &covered, |join| {
            self.reachable_join_parent(join, applied, &frontier)
        })?;
        // An explicit target can reach an arm without its join.
        if !frontier.is_empty() {
            for id in &required {
                if self.is_merge_arm(&self.manifests[id]) && !self.continues_frontier(id, &frontier)
                {
                    return Err(Diagnostic::new(
                        ErrorCode::MIGRATION_APPLY_JOIN_UNREACHABLE,
                        "the requested merge arm does not continue the whole applied frontier",
                    )
                    .with_detail("migration_id", display_id(id)));
                }
            }
        }
        order_apply_subset(&required, applied, &self.parents, &self.children)
    }

    /// Walk down from `targets`, returning the visited unapplied manifests.
    fn walk_apply(
        &self,
        targets: &BTreeSet<MigrationId>,
        applied: &BTreeSet<MigrationId>,
        covered: &BTreeSet<MigrationId>,
        join_parent: impl Fn(&MigrationId) -> Result<MigrationId, Diagnostic>,
    ) -> Result<BTreeSet<MigrationId>, Diagnostic> {
        let mut visited = BTreeSet::new();
        let mut pending = targets.iter().cloned().collect::<Vec<_>>();
        while let Some(id) = pending.pop() {
            let direct = self.parents.get(&id).ok_or_else(|| {
                Diagnostic::new(
                    ErrorCode::MIGRATION_HISTORY_UNKNOWN_APPLY_TARGET,
                    "apply target is outside verified history",
                )
            })?;
            if applied.contains(&id) {
                continue;
            }
            if covered.contains(&id) {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_APPLY_TARGET_SUPERSEDED,
                    "the target builds on a migration an applied join superseded",
                )
                .with_detail("migration_id", display_id(&id)));
            }
            if !visited.insert(id.clone()) {
                continue;
            }
            if self.manifests[&id].is_join() {
                pending.push(join_parent(&id)?);
            } else {
                pending.extend(direct.iter().cloned());
            }
        }
        Ok(visited)
    }

    fn reachable_join_parent(
        &self,
        join: &MigrationId,
        applied: &BTreeSet<MigrationId>,
        frontier: &[MigrationId],
    ) -> Result<MigrationId, Diagnostic> {
        let parents = &self.parents[join];
        let parent = match parents.iter().find(|id| applied.contains(*id)) {
            // The join can unite several applied tips. A held parent is not
            // permission to re-enter an unrelated or already outgrown join.
            Some(held) => self.continues_frontier(join, frontier).then_some(held),
            None => parents
                .iter()
                .find(|id| self.continues_frontier(id, frontier)),
        };
        parent.cloned().ok_or_else(|| {
            Diagnostic::new(
                ErrorCode::MIGRATION_APPLY_JOIN_UNREACHABLE,
                "no parent of the join continues the applied frontier",
            )
            .with_detail("migration_id", display_id(join))
        })
    }

    fn continues_frontier(&self, id: &MigrationId, frontier: &[MigrationId]) -> bool {
        if frontier.is_empty() {
            return true;
        }
        let lineage = self.lineage(id);
        frontier.iter().all(|member| lineage.contains(member))
    }

    /// Return `id` and every ancestor of it.
    pub(crate) fn lineage(&self, id: &MigrationId) -> BTreeSet<MigrationId> {
        let mut lineage = reachable(id, &self.parents);
        lineage.insert(id.clone());
        lineage
    }

    /// Return the applied set an offline rollback preview of `removals`
    /// assumes, without reading any ledger.
    ///
    /// It is the apply path from an empty database of every head that is,
    /// or descends from, a removal. At a join the path takes the smallest
    /// parent that is, or descends from, a removal, else the smallest
    /// parent. For a history with one head and no joins this is the whole
    /// history. An identity outside history is
    /// `migration_history_unknown_rollback_target`.
    pub fn rollback_preview_basis(
        &self,
        removals: &BTreeSet<MigrationId>,
    ) -> Result<BTreeSet<MigrationId>, Diagnostic> {
        if removals.iter().any(|id| !self.manifests.contains_key(id)) {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_HISTORY_UNKNOWN_ROLLBACK_TARGET,
                "rollback target is outside verified history",
            ));
        }
        let leads_to_removal = |id: &MigrationId| !self.lineage(id).is_disjoint(removals);
        let heads = self
            .heads
            .iter()
            .filter(|head| leads_to_removal(head))
            .cloned()
            .collect();
        let none = BTreeSet::new();
        self.walk_apply(&heads, &none, &none, |join| {
            let parents = &self.parents[join];
            Ok(parents
                .iter()
                .find(|parent| leads_to_removal(parent))
                .or(parents.first())
                .expect("a join has parents")
                .clone())
        })
    }

    /// Plan application to the sole implicit head.
    pub fn plan_apply_to_default_head(
        &self,
        applied: &BTreeSet<MigrationId>,
    ) -> Result<Vec<MigrationId>, Diagnostic> {
        let Some(head) = self.default_head()? else {
            self.validate_applied(applied)?;
            return Ok(Vec::new());
        };
        self.plan_apply(applied, &BTreeSet::from([head.clone()]))
    }

    /// Return the base of a three-way merge of two history nodes.
    ///
    /// The common ancestors are the nodes that are, or are ancestors of, both
    /// `left` and `right` over every parent edge. With none the base is
    /// genesis. Otherwise their maximal elements must all reach one declared
    /// schema identity, and the smallest of them names the base; maximal
    /// elements with different declared schemas (a criss-cross history) are
    /// refused with `migration_merge_ambiguous_base`, listing them as
    /// `candidates`. An identity outside history is
    /// `migration_merge_unknown_head`.
    pub fn merge_base(
        &self,
        left: &MigrationId,
        right: &MigrationId,
    ) -> Result<MigrationMergeBase, Diagnostic> {
        let maximal = self.common_frontier(left, right)?;
        let Some(first) = maximal.first() else {
            return Ok(MigrationMergeBase::Genesis);
        };
        let identity = |id: &MigrationId| {
            self.manifests[id]
                .target_schema()
                .declared_identity_fingerprint()
        };
        if maximal.iter().any(|id| identity(id) != identity(first)) {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_MERGE_AMBIGUOUS_BASE,
                "the merged heads have several latest common ancestors with different schemas",
            )
            .with_detail(
                "candidates",
                maximal.iter().map(display_id).collect::<Vec<_>>(),
            ));
        }
        Ok(MigrationMergeBase::Migration(first.clone()))
    }

    /// Identify the physical frontier for merge generation, allowing a binary
    /// comparison base. The real-node query `merge_base` retains its own rules.
    pub(crate) fn comparison_base(
        &self,
        left: &MigrationId,
        right: &MigrationId,
    ) -> Result<MigrationComparisonBase, Diagnostic> {
        let frontier = self.common_frontier(left, right)?;
        Ok(match frontier.as_slice() {
            [] => MigrationComparisonBase::Genesis,
            [id] => MigrationComparisonBase::Migration(id.clone()),
            [a, b] => MigrationComparisonBase::Combined([a.clone(), b.clone()]),
            _ => {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_MERGE_COMMON_CUT_UNPROVEN,
                    "more than two common frontier members require a different grouping",
                )
                .with_detail(
                    "frontier",
                    frontier.iter().map(display_id).collect::<Vec<_>>(),
                ));
            }
        })
    }

    fn common_frontier(
        &self,
        left: &MigrationId,
        right: &MigrationId,
    ) -> Result<Vec<MigrationId>, Diagnostic> {
        for id in [left, right] {
            if self.manifest(id).is_none() {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_MERGE_UNKNOWN_HEAD,
                    "merge head is outside verified history",
                ));
            }
        }
        Ok(self.maximal(&self.common_lineage(left, right)))
    }

    pub(crate) fn common_lineage(
        &self,
        left: &MigrationId,
        right: &MigrationId,
    ) -> BTreeSet<MigrationId> {
        self.lineage(left)
            .intersection(&self.lineage(right))
            .cloned()
            .collect()
    }

    /// Reverse-topologically order an explicit rollback set.
    ///
    /// A node cannot be rolled back while any applied descendant remains.
    pub fn plan_rollback(
        &self,
        applied: &BTreeSet<MigrationId>,
        removals: &BTreeSet<MigrationId>,
    ) -> Result<Vec<MigrationId>, Diagnostic> {
        self.validate_applied(applied)?;
        for id in removals {
            if !self.manifests.contains_key(id) {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_HISTORY_UNKNOWN_ROLLBACK_TARGET,
                    "rollback target is outside verified history",
                ));
            }
            if !applied.contains(id) {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_HISTORY_ROLLBACK_NOT_APPLIED,
                    "rollback target is not in the applied set",
                ));
            }
            if self.children[id]
                .iter()
                .any(|child| applied.contains(child) && !removals.contains(child))
            {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_HISTORY_REMAINING_APPLIED_DESCENDANT,
                    "rollback would leave an applied descendant without its ancestor",
                ));
            }
        }
        order_rollback_subset(removals, &self.parents, &self.children)
    }
}

/// Return whether any direct canonical candidate declares a legacy bridge.
///
/// The result is routing evidence only, never manifest authority. Every
/// candidate still has to replay-verify through normal chain discovery before
/// graph, planning, or execution use.
pub fn canonical_history_declares_legacy_bridge_in(
    directory: &MigrationDirectory,
) -> Result<bool, Diagnostic> {
    canonical_history_declared_legacy_bridge_count_in(directory).map(|count| count != 0)
}

/// Count direct canonical candidates that declare a legacy bridge.
///
/// Like [`canonical_history_declares_legacy_bridge_in`], this is routing
/// evidence only and does not replace replay verification.
pub fn canonical_history_declared_legacy_bridge_count_in(
    directory: &MigrationDirectory,
) -> Result<usize, Diagnostic> {
    let mut count = 0usize;
    for candidate in collect_canonical_candidates(directory)? {
        sniff_format(&candidate.bytes)?;
        if peek_manifest_declares_legacy_bridge(&candidate.bytes)? {
            count = count.saturating_add(1);
        }
    }
    Ok(count)
}

/// Require adopted genesis and the unique canonical legacy bridge to exist as
/// one inseparable authority pair.
pub fn require_adoption_authority_pair(
    graph: &MigrationHistoryGraph,
    adopted_genesis_present: bool,
) -> Result<(), Diagnostic> {
    let bridge_count = graph
        .manifests()
        .filter(|(_, manifest)| manifest.is_legacy_bridge())
        .count();
    require_adoption_authority_pair_state(adopted_genesis_present, bridge_count)
}

/// Require the raw adoption-authority presence state to be complete.
///
/// This entry point lets discovery reject bridge-without-genesis before it
/// attempts replay against an empty genesis. A verified graph should use
/// [`require_adoption_authority_pair`] instead.
pub fn require_adoption_authority_pair_state(
    adopted_genesis_present: bool,
    legacy_bridge_count: usize,
) -> Result<(), Diagnostic> {
    if (adopted_genesis_present && legacy_bridge_count == 1)
        || (!adopted_genesis_present && legacy_bridge_count == 0)
    {
        return Ok(());
    }
    Err(Diagnostic::new(
        ErrorCode::MIGRATION_ADOPTION_AUTHORITY_INCOMPLETE,
        "adopted genesis and one sole-root legacy bridge must be present together",
    )
    .with_detail("adopted_genesis_present", adopted_genesis_present)
    .with_detail(
        "legacy_bridge_count",
        i64::try_from(legacy_bridge_count).unwrap_or(i64::MAX),
    ))
}

/// Discover only direct canonical V2 children and verify each before graph use.
///
/// The callback is the context provider: it must call `decode_verified_manifest`
/// with the honest source/context for the candidate bytes. Discovery additionally
/// requires the returned verified artifact to re-encode byte-identically.
pub fn discover_verified_migrations<F>(
    directory: &Path,
    verify: F,
) -> Result<MigrationHistoryGraph, Diagnostic>
where
    F: FnMut(&Path, &[u8]) -> Result<VerifiedSchemaMigrationManifest, Diagnostic>,
{
    let directory = open_directory(directory)?;
    discover_verified_migrations_in(&directory, verify)
}

/// Discover through a retained directory capability.
pub fn discover_verified_migrations_in<F>(
    directory: &MigrationDirectory,
    mut verify: F,
) -> Result<MigrationHistoryGraph, Diagnostic>
where
    F: FnMut(&Path, &[u8]) -> Result<VerifiedSchemaMigrationManifest, Diagnostic>,
{
    let mut verified = Vec::new();
    for candidate in collect_canonical_candidates(directory)? {
        sniff_format(&candidate.bytes)?;
        let manifest = verify(&candidate.path, &candidate.bytes)?;
        if encode_verified_manifest(&manifest)? != candidate.bytes {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_DISCOVERY_VERIFIER_BYTES_MISMATCH,
                "injected verifier returned an artifact for different bytes",
            ));
        }
        require_stem_binding(&manifest, &candidate.stem)?;
        verified.push(manifest);
    }
    MigrationHistoryGraph::from_verified(verified)
}

/// Discover, order, and replay-verify one complete canonical migration chain.
///
/// Each manifest verifies against its authoring source schema: `genesis_source`
/// for parentless manifests, otherwise its parents' verified target. Decoding
/// therefore runs in dependency order regardless of filename order. A manifest
/// with several parents (a v1 merge or a v2 join) is accepted only when every
/// parent reached the same verified target state
/// (`migration_discovery_divergent_merge_sources`); divergent branches are
/// joined through one arm per branch instead. Every candidate must re-encode
/// byte-identically through `decode_verified_manifest`.
pub fn discover_verified_migration_chain(
    directory: &Path,
    genesis_source: &DeclaredSchema,
    context: &ManagedDeltaContext,
) -> Result<MigrationHistoryGraph, Diagnostic> {
    let directory = open_directory(directory)?;
    discover_verified_migration_chain_in(&directory, genesis_source, context)
}

/// Discover and replay-verify through a retained directory capability.
pub fn discover_verified_migration_chain_in(
    directory: &MigrationDirectory,
    genesis_source: &DeclaredSchema,
    context: &ManagedDeltaContext,
) -> Result<MigrationHistoryGraph, Diagnostic> {
    discover_verified_migration_chain_with_evidence_in(directory, genesis_source, context)
        .map(|(graph, _)| graph)
}

/// Discover and replay-verify through a retained directory while preserving
/// the exact canonical-file authority used to build the graph.
pub fn discover_verified_migration_chain_with_evidence_in(
    directory: &MigrationDirectory,
    genesis_source: &DeclaredSchema,
    context: &ManagedDeltaContext,
) -> Result<(MigrationHistoryGraph, CanonicalMigrationHistoryEvidence), Diagnostic> {
    let (graph, evidence) = discover_any_profile_history_in(directory, genesis_source, context)?;
    require_workspace_profile_heads(&graph, context.semantic_profile())?;
    Ok((graph, evidence))
}

/// Where a canonical history stands for `migration upgrade-profile`.
#[derive(Debug)]
pub enum MigrationProfileUpgrade {
    /// The history ends wholly on an older profile at one head. A bridge from
    /// `from` with `parent` as its only parent moves it to the workspace.
    Pending {
        /// The verified history, every manifest on `from`.
        graph: MigrationHistoryGraph,
        /// The profile the history is on.
        from: MigrationProfile,
        /// The single history head the bridge continues.
        parent: MigrationId,
    },
    /// The history already crosses into the workspace profile at `bridge`.
    Bridged {
        /// The verified bridged history.
        graph: MigrationHistoryGraph,
        /// The profile-upgrade bridge identity.
        bridge: MigrationId,
    },
}

/// Discover a history that the workspace profile may have moved past.
///
/// Ordinary discovery refuses a history wholly on an older profile with
/// `migration_history_profile_upgrade_required`. This entry point replays it
/// anyway, each manifest under its own profile, and reports either the single
/// older-profile head to author a bridge from or the bridge already present.
/// It refuses an empty history, several heads, a history already on the
/// workspace profile (`migration_upgrade_profile_same_profile`) and one on a
/// newer profile (`migration_upgrade_profile_downgrade`). A `Pending` source
/// may be retired (see [`MigrationProfile::is_retired`]); callers that author
/// bridges decide whether to accept it.
pub fn discover_history_for_profile_upgrade_in(
    directory: &MigrationDirectory,
    genesis_source: &DeclaredSchema,
    workspace: &ManagedDeltaContext,
) -> Result<MigrationProfileUpgrade, Diagnostic> {
    let target =
        MigrationProfile::for_semantic_profile(workspace.semantic_profile()).ok_or_else(|| {
            Diagnostic::new(
                ErrorCode::MIGRATION_UPGRADE_PROFILE_UNSUPPORTED_TARGET,
                "the workspace semantic profile is not a migration profile",
            )
            .with_detail(
                "workspace_profile",
                workspace.semantic_profile().as_str().to_owned(),
            )
        })?;
    let (graph, _) = discover_any_profile_history_in(directory, genesis_source, workspace)?;
    let bridge = graph
        .manifests()
        .find(|(_, manifest)| manifest.is_profile_bridge())
        .map(|(id, _)| id.clone());
    if let Some(bridge) = bridge {
        require_workspace_profile_heads(&graph, workspace.semantic_profile())?;
        return Ok(MigrationProfileUpgrade::Bridged { graph, bridge });
    }
    let parent = match graph.heads() {
        [] => {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_UPGRADE_PROFILE_EMPTY_HISTORY,
                "an empty migration history has no TypeDB line to upgrade from",
            ));
        }
        [head] => head.clone(),
        heads => {
            return Err(divergent_heads(
                Diagnostic::new(
                    ErrorCode::MIGRATION_UPGRADE_PROFILE_DIVERGENT_HEADS,
                    "a profile upgrade needs one history head; merge the heads first",
                ),
                heads,
            ));
        }
    };
    // Without a bridge the lineage rules keep every manifest on one profile.
    let history_profile = graph.manifests[&parent].semantic_profile().id();
    let from = MigrationProfile::for_semantic_profile(history_profile).ok_or_else(|| {
        Diagnostic::new(
            ErrorCode::MIGRATION_UPGRADE_PROFILE_UNSUPPORTED_HISTORY,
            "the migration history is on a profile with no migration registry",
        )
        .with_detail("history_profile", history_profile.as_str().to_owned())
    })?;
    let refusal = match from.cmp(&target) {
        std::cmp::Ordering::Less => {
            return Ok(MigrationProfileUpgrade::Pending {
                graph,
                from,
                parent,
            });
        }
        std::cmp::Ordering::Equal => Diagnostic::new(
            ErrorCode::MIGRATION_UPGRADE_PROFILE_SAME_PROFILE,
            "the migration history is already on the workspace profile",
        ),
        std::cmp::Ordering::Greater => Diagnostic::new(
            ErrorCode::MIGRATION_UPGRADE_PROFILE_DOWNGRADE,
            "the migration history is on a newer profile than the workspace",
        ),
    };
    Err(refusal
        .with_detail("history_profile", history_profile.as_str().to_owned())
        .with_detail(
            "workspace_profile",
            workspace.semantic_profile().as_str().to_owned(),
        ))
}

/// Discover and replay-verify a history without requiring its heads to be on
/// the workspace profile. Lineage rules still apply.
fn discover_any_profile_history_in(
    directory: &MigrationDirectory,
    genesis_source: &DeclaredSchema,
    context: &ManagedDeltaContext,
) -> Result<(MigrationHistoryGraph, CanonicalMigrationHistoryEvidence), Diagnostic> {
    let candidates = collect_canonical_candidates(directory)?;
    let mut headers = Vec::with_capacity(candidates.len());
    let mut index_by_id = BTreeMap::new();
    for (index, candidate) in candidates.iter().enumerate() {
        sniff_format(&candidate.bytes)?;
        let (id, parents) = peek_manifest_identity(&candidate.bytes)?;
        if index_by_id.insert(id.clone(), index).is_some() {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_DISCOVERY_DUPLICATE_ID,
                "two canonical migration files claim the same migration identity",
            ));
        }
        headers.push((id, parents));
    }
    for (_, parents) in &headers {
        for parent in parents {
            if !index_by_id.contains_key(parent) {
                return Err(Diagnostic::new(
                    ErrorCode::MIGRATION_DISCOVERY_UNKNOWN_PARENT,
                    "canonical migration references a parent absent from the directory",
                ));
            }
        }
    }
    let order = order_candidate_headers(&headers, &index_by_id)?;

    let mut verified_by_id: BTreeMap<MigrationId, VerifiedSchemaMigrationManifest> =
        BTreeMap::new();
    for id in order {
        let index = index_by_id[&id];
        let candidate = &candidates[index];
        let parents = &headers[index].1;
        let source = match parents.split_first() {
            None => genesis_source,
            Some((first, rest)) => {
                let first_parent = &verified_by_id[first];
                for parent in rest {
                    if verified_by_id[parent].target_state() != first_parent.target_state() {
                        return Err(Diagnostic::new(
                            ErrorCode::MIGRATION_DISCOVERY_DIVERGENT_MERGE_SOURCES,
                            "merge manifest parents reached different verified target states",
                        ));
                    }
                }
                first_parent.target_schema()
            }
        };
        let manifest = decode_verified_manifest_in_own_profile(&candidate.bytes, source, context)?;
        require_stem_binding(&manifest, &candidate.stem)?;
        verified_by_id.insert(id, manifest);
    }
    let graph =
        MigrationHistoryGraph::from_verified(verified_by_id.into_values().collect::<Vec<_>>())?;
    let evidence = CanonicalMigrationHistoryEvidence::from_candidates(candidates);
    Ok((graph, evidence))
}

/// Replay one manifest under its own recorded semantic profile.
///
/// The workspace context supplies scope and capabilities only. Histories may
/// cross one profile bridge, so a manifest is never replayed under another
/// manifest's profile; the graph and head checks decide whether its profile
/// is allowed.
pub(crate) fn decode_verified_manifest_in_own_profile(
    bytes: &[u8],
    source: &DeclaredSchema,
    context: &ManagedDeltaContext,
) -> Result<VerifiedSchemaMigrationManifest, Diagnostic> {
    let profile = peek_manifest_semantic_profile(bytes)?;
    if &profile == context.semantic_profile() {
        return decode_verified_manifest(bytes, (source, context));
    }
    let own_context = ManagedDeltaContext::new(
        context.scope_id().clone(),
        profile,
        context.available_capabilities().clone(),
    );
    decode_verified_manifest(bytes, (source, &own_context))
}

/// Enforce the single profile-upgrade bridge rules on a structurally valid DAG.
///
/// A history stays on one profile except across at most one bridge: every
/// edge keeps its parent's profile unless the child is the bridge moving from
/// exactly that parent's profile, and every manifest is the bridge, one of its
/// ancestors (old profile) or one of its descendants (new profile).
fn validate_profile_lineage(
    by_id: &BTreeMap<MigrationId, VerifiedSchemaMigrationManifest>,
    parents: &BTreeMap<MigrationId, BTreeSet<MigrationId>>,
    children: &BTreeMap<MigrationId, BTreeSet<MigrationId>>,
) -> Result<(), Diagnostic> {
    let bridges = by_id
        .values()
        .filter(|manifest| manifest.is_profile_bridge())
        .collect::<Vec<_>>();
    if bridges.len() > 1 {
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_HISTORY_MULTIPLE_PROFILE_BRIDGES,
            "migration history crosses more than one profile-upgrade bridge",
        ));
    }
    for (id, manifest) in by_id {
        for parent in &parents[id] {
            let parent = &by_id[parent];
            match manifest.profile_bridge() {
                Some(bridge) => {
                    if parent.semantic_profile() != bridge.from_semantic_profile()
                        || parent.lowering_profile() != bridge.from_lowering_profile()
                    {
                        return Err(Diagnostic::new(
                            ErrorCode::MIGRATION_HISTORY_PROFILE_BRIDGE_PARENT_MISMATCH,
                            "a profile bridge must move from its parent's exact profile",
                        ));
                    }
                    if parent.target_state() != manifest.source_state() {
                        return Err(Diagnostic::new(
                            ErrorCode::MIGRATION_HISTORY_PROFILE_BRIDGE_STATE_MISMATCH,
                            "a profile bridge must start at its parent's verified target state",
                        ));
                    }
                }
                None => {
                    if parent.semantic_profile() != manifest.semantic_profile()
                        || parent.lowering_profile() != manifest.lowering_profile()
                    {
                        return Err(Diagnostic::new(
                            ErrorCode::MIGRATION_HISTORY_PROFILE_CHANGE_WITHOUT_BRIDGE,
                            "a migration changes profile from its parent without a profile bridge",
                        ));
                    }
                }
            }
        }
    }
    let Some(bridge) = bridges.first() else {
        return Ok(());
    };
    let ancestors = reachable(bridge.id(), parents);
    let descendants = reachable(bridge.id(), children);
    for (id, manifest) in by_id {
        if id == bridge.id() || ancestors.contains(id) || descendants.contains(id) {
            continue;
        }
        return Err(
            if manifest.semantic_profile() == bridge.semantic_profile() {
                Diagnostic::new(
                    ErrorCode::MIGRATION_HISTORY_ROOT_BESIDE_PROFILE_BRIDGE,
                    "a bridged lineage admits no new-profile migration outside the bridge's descendants",
                )
            } else {
                Diagnostic::new(
                    ErrorCode::MIGRATION_HISTORY_OLD_PROFILE_NOT_BRIDGE_ANCESTOR,
                    "every migration on the old profile must be an ancestor of the profile bridge",
                )
            },
        );
    }
    Ok(())
}

fn reachable(
    start: &MigrationId,
    edges: &BTreeMap<MigrationId, BTreeSet<MigrationId>>,
) -> BTreeSet<MigrationId> {
    let mut seen = BTreeSet::new();
    let mut stack = vec![start];
    while let Some(id) = stack.pop() {
        for next in &edges[id] {
            if seen.insert(next.clone()) {
                stack.push(next);
            }
        }
    }
    seen
}

/// Require every history head to be on the workspace semantic profile.
///
/// A lineage still wholly on an older profile is not an error in its
/// manifests: it needs a profile bridge, so the diagnostic names the command
/// that authors one.
pub(crate) fn require_workspace_profile_heads(
    graph: &MigrationHistoryGraph,
    workspace: &SemanticProfileId,
) -> Result<(), Diagnostic> {
    for head in graph.heads() {
        let head_profile = graph.manifests[head].semantic_profile().id();
        if head_profile == workspace {
            continue;
        }
        let bridged = graph
            .manifests
            .values()
            .any(VerifiedSchemaMigrationManifest::is_profile_bridge);
        let history = MigrationProfile::for_semantic_profile(head_profile);
        let older = match (history, MigrationProfile::for_semantic_profile(workspace)) {
            (Some(history), Some(workspace)) => history < workspace,
            _ => false,
        };
        let diagnostic = if older && !bridged {
            let hint = history
                .and_then(MigrationProfile::retired_upgrade_hint)
                .map_or_else(
                    || {
                        format!(
                            "run `migration upgrade-profile --environment <env> --to {}`",
                            workspace.as_str()
                        )
                    },
                    str::to_owned,
                );
            Diagnostic::new(
                ErrorCode::MIGRATION_HISTORY_PROFILE_UPGRADE_REQUIRED,
                "the migration history is on an older TypeDB profile than the workspace",
            )
            .with_detail("hint", hint)
        } else {
            Diagnostic::new(
                ErrorCode::MIGRATION_HISTORY_PROFILE_NOT_WORKSPACE,
                "a migration history head is not on the workspace semantic profile",
            )
        };
        return Err(diagnostic
            .with_detail("history_profile", head_profile.as_str().to_owned())
            .with_detail("workspace_profile", workspace.as_str().to_owned()));
    }
    Ok(())
}

fn require_stem_binding(
    manifest: &VerifiedSchemaMigrationManifest,
    stem: &str,
) -> Result<(), Diagnostic> {
    if manifest.id().name().as_str() != stem {
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_DISCOVERY_FILENAME_MANIFEST_MISMATCH,
            "filename stem does not equal the verified manifest name",
        ));
    }
    Ok(())
}

fn order_candidate_headers(
    headers: &[(MigrationId, Vec<MigrationId>)],
    index_by_id: &BTreeMap<MigrationId, usize>,
) -> Result<Vec<MigrationId>, Diagnostic> {
    let mut parents = BTreeMap::new();
    let mut children: BTreeMap<MigrationId, BTreeSet<MigrationId>> = index_by_id
        .keys()
        .map(|id| (id.clone(), BTreeSet::new()))
        .collect();
    for (id, parent_ids) in headers {
        let parent_set = parent_ids.iter().cloned().collect::<BTreeSet<_>>();
        for parent in &parent_set {
            children
                .get_mut(parent)
                .expect("unknown parents are rejected before ordering")
                .insert(id.clone());
        }
        parents.insert(id.clone(), parent_set);
    }
    let all = parents.keys().cloned().collect::<BTreeSet<_>>();
    order_apply_subset(&all, &BTreeSet::new(), &parents, &children)
}

struct CanonicalCandidate {
    path: PathBuf,
    stem: String,
    bytes: Vec<u8>,
}

/// Maximum entries one canonical history directory may contain.
const MAX_HISTORY_DIRECTORY_ENTRIES: usize = 65_536;
/// Maximum aggregate candidate bytes retained during discovery: 256 MiB.
const MAX_HISTORY_AGGREGATE_BYTES: usize = 256 * 1024 * 1024;

/// Read at most `limit` bytes, failing before the allocation grows past it.
fn read_bounded(
    directory: &MigrationDirectory,
    name: &std::ffi::OsStr,
    limit: usize,
) -> Result<Vec<u8>, Diagnostic> {
    use std::io::Read;

    let file = directory.open_regular_readonly(name).map_err(|_| {
        Diagnostic::new(
            ErrorCode::MIGRATION_DISCOVERY_FILE_UNREADABLE,
            "canonical migration file cannot be read",
        )
    })?;
    let mut bytes = Vec::new();
    let limit_u64 = u64::try_from(limit).unwrap_or(u64::MAX);
    file.take(limit_u64.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| {
            Diagnostic::new(
                ErrorCode::MIGRATION_DISCOVERY_FILE_UNREADABLE,
                "canonical migration file cannot be read",
            )
        })?;
    if bytes.len() > limit {
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_DISCOVERY_FILE_OVERSIZED,
            "canonical migration file exceeds the document byte ceiling",
        ));
    }
    Ok(bytes)
}

fn collect_canonical_candidates(
    directory: &MigrationDirectory,
) -> Result<Vec<CanonicalCandidate>, Diagnostic> {
    let mut entries = directory
        .entries(MAX_HISTORY_DIRECTORY_ENTRIES)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::InvalidData {
                Diagnostic::new(
                    ErrorCode::MIGRATION_DISCOVERY_ENTRY_LIMIT,
                    "canonical migration directory exceeds the entry ceiling",
                )
            } else {
                Diagnostic::new(
                    ErrorCode::MIGRATION_DISCOVERY_DIRECTORY_UNREADABLE,
                    "canonical migration directory cannot be read",
                )
            }
        })?;
    entries.sort_by(|left, right| left.file_name().cmp(right.file_name()));

    let mut aggregate_bytes = 0usize;
    let mut candidates = Vec::new();
    for entry in entries {
        if entry.is_directory() {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_DISCOVERY_NESTED_AUTHORITY,
                "nested directories cannot contain canonical migration authority",
            ));
        }
        if !entry.is_regular() {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_DISCOVERY_NON_REGULAR_ENTRY,
                "canonical migration directory contains a non-regular entry",
            ));
        }
        let file_name = entry.file_name().to_owned().into_string().map_err(|_| {
            Diagnostic::new(
                ErrorCode::MIGRATION_DISCOVERY_NON_UTF8_FILENAME,
                "canonical migration filename is not valid UTF-8",
            )
        })?;
        let Some(stem) = file_name.strip_suffix(CANONICAL_MIGRATION_SUFFIX) else {
            continue;
        };
        if stem.is_empty() {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_DISCOVERY_EMPTY_STEM,
                "canonical migration filename has an empty manifest-name stem",
            ));
        }
        let path = PathBuf::from(&file_name);
        let bytes = read_bounded(
            directory,
            std::ffi::OsStr::new(&file_name),
            type_bridge_contract::limits::MAX_CANONICAL_BYTES,
        )?;
        // Candidate bytes for the whole history are retained together, so
        // the aggregate is capped before the next allocation, not after.
        aggregate_bytes = aggregate_bytes.saturating_add(bytes.len());
        if aggregate_bytes > MAX_HISTORY_AGGREGATE_BYTES {
            return Err(Diagnostic::new(
                ErrorCode::MIGRATION_DISCOVERY_HISTORY_LIMIT,
                "canonical migration history exceeds the aggregate byte ceiling",
            ));
        }
        candidates.push(CanonicalCandidate {
            path,
            stem: stem.to_owned(),
            bytes,
        });
    }
    Ok(candidates)
}

fn open_directory(path: &Path) -> Result<MigrationDirectory, Diagnostic> {
    MigrationDirectory::open_ambient(path).map_err(|_| {
        Diagnostic::new(
            ErrorCode::MIGRATION_DISCOVERY_DIRECTORY_UNREADABLE,
            "canonical migration directory cannot be read",
        )
    })
}

fn sniff_format(bytes: &[u8]) -> Result<(), Diagnostic> {
    let value = from_canonical_json::<Value>(bytes)?;
    let format = value
        .as_object()
        .and_then(|object| object.get("format"))
        .and_then(Value::as_str);
    if format.is_none_or(|format| MigrationFormat::new(format).is_err()) {
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_DISCOVERY_UNKNOWN_FORMAT,
            "canonical migration format is absent or unsupported",
        ));
    }
    Ok(())
}

fn topological_order(
    parents: &BTreeMap<MigrationId, BTreeSet<MigrationId>>,
    children: &BTreeMap<MigrationId, BTreeSet<MigrationId>>,
) -> Result<Vec<MigrationId>, Diagnostic> {
    let all = parents.keys().cloned().collect::<BTreeSet<_>>();
    let applied = BTreeSet::new();
    let order = order_apply_subset(&all, &applied, parents, children)?;
    if order.len() != parents.len() {
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_HISTORY_CYCLE,
            "migration history contains a parent cycle",
        ));
    }
    Ok(order)
}

fn order_apply_subset(
    required: &BTreeSet<MigrationId>,
    applied: &BTreeSet<MigrationId>,
    parents: &BTreeMap<MigrationId, BTreeSet<MigrationId>>,
    children: &BTreeMap<MigrationId, BTreeSet<MigrationId>>,
) -> Result<Vec<MigrationId>, Diagnostic> {
    let mut remaining = required
        .iter()
        .map(|id| {
            let count = parents[id]
                .iter()
                .filter(|parent| required.contains(*parent) && !applied.contains(*parent))
                .count();
            (id.clone(), count)
        })
        .collect::<BTreeMap<_, _>>();
    let mut ready = remaining
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(id, _)| id.clone())
        .collect::<BTreeSet<_>>();
    let mut order = Vec::with_capacity(required.len());
    while let Some(id) = ready.iter().next().cloned() {
        ready.remove(&id);
        order.push(id.clone());
        for child in &children[&id] {
            if let Some(count) = remaining.get_mut(child) {
                *count -= 1;
                if *count == 0 {
                    ready.insert(child.clone());
                }
            }
        }
        remaining.remove(&id);
    }
    if !remaining.is_empty() {
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_HISTORY_CYCLE,
            "migration history contains a parent cycle",
        ));
    }
    Ok(order)
}

fn order_rollback_subset(
    removals: &BTreeSet<MigrationId>,
    parents: &BTreeMap<MigrationId, BTreeSet<MigrationId>>,
    children: &BTreeMap<MigrationId, BTreeSet<MigrationId>>,
) -> Result<Vec<MigrationId>, Diagnostic> {
    let mut remaining = removals
        .iter()
        .map(|id| {
            (
                id.clone(),
                children[id]
                    .iter()
                    .filter(|child| removals.contains(*child))
                    .count(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let mut ready = remaining
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(id, _)| id.clone())
        .collect::<BTreeSet<_>>();
    let mut order = Vec::with_capacity(removals.len());
    while let Some(id) = ready.iter().next().cloned() {
        ready.remove(&id);
        order.push(id.clone());
        for parent in &parents[&id] {
            if let Some(count) = remaining.get_mut(parent) {
                *count -= 1;
                if *count == 0 {
                    ready.insert(parent.clone());
                }
            }
        }
        remaining.remove(&id);
    }
    if !remaining.is_empty() {
        return Err(Diagnostic::new(
            ErrorCode::MIGRATION_HISTORY_CYCLE,
            "rollback subset contains a parent cycle",
        ));
    }
    Ok(order)
}

/// Name the heads of a refused multi-head history and how to join them.
fn divergent_heads(refusal: Diagnostic, heads: &[MigrationId]) -> Diagnostic {
    refusal
        .with_detail("heads", heads.iter().map(display_id).collect::<Vec<_>>())
        .with_detail(
            "hint",
            "join the heads with `type-bridge migration merge --name <name>`, or move an \
             unpublished branch with `type-bridge migration rebase --onto <head>`",
        )
}

pub(crate) fn display_id(id: &MigrationId) -> String {
    format!("{}/{}", id.app_label().as_str(), id.name().as_str())
}
