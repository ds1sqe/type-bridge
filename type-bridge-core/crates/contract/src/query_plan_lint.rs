//! Lints: statements TypeDB runs whose answer the caller may not expect.
//!
//! The library refuses only what TypeDB refuses. What it could object to
//! beyond that is a lint: a code from the error table, found in a built
//! plan without reading data or the server, and a level the caller sets.
//! [`LINTS`] is the one table of lints; a lint is one entry in it.

use super::*;

/// How the library reacts to a lint when a statement is staged.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum LintLevel {
    /// Nothing is reported.
    Allow,
    /// One `tracing` warning on the `type_bridge.plan` target, with the code.
    #[default]
    Warn,
    /// The statement is refused with the lint's code before any I/O.
    Deny,
}

/// The levels a handle applies: one for every lint, and one per code.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LintLevels {
    default: LintLevel,
    codes: BTreeMap<ErrorCode, LintLevel>,
}

impl LintLevels {
    /// Every lint at `level`.
    #[must_use]
    pub const fn new(level: LintLevel) -> Self {
        Self {
            default: level,
            codes: BTreeMap::new(),
        }
    }

    /// These levels with `code` at `level`.
    ///
    /// # Errors
    ///
    /// Refuses a code that names no lint (`unknown_lint_code`).
    pub fn with(mut self, code: &str, level: LintLevel) -> Result<Self, Diagnostic> {
        let code = LINTS
            .iter()
            .map(|lint| lint.code)
            .find(|lint| lint.as_str() == code)
            .ok_or_else(|| {
                Diagnostic::new(ErrorCode::UNKNOWN_LINT_CODE, "the code names no lint")
            })?;
        self.codes.insert(code, level);
        Ok(self)
    }

    /// The level of `code`.
    #[must_use]
    pub fn level(&self, code: ErrorCode) -> LintLevel {
        self.codes.get(&code).copied().unwrap_or(self.default)
    }
}

/// Every lint at its default level, `warn`: the levels of a handle that
/// sets none.
pub static DEFAULT_LINT_LEVELS: LintLevels = LintLevels::new(LintLevel::Warn);

/// One lint found in a built plan.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Lint {
    code: ErrorCode,
    stage: usize,
}

impl Lint {
    /// The lint's code, a row of the error table.
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        self.code
    }

    /// The index of the plan stage it was found at.
    #[must_use]
    pub const fn stage(&self) -> usize {
        self.stage
    }

    /// What the lint reports: its code's message.
    #[must_use]
    pub fn message(&self) -> &'static str {
        self.code.message()
    }

    /// The refusal a `deny` level makes of it.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        Diagnostic::new(self.code, self.code.message())
    }
}

/// One lint of the table: its code and its detector.
pub struct LintEntry {
    code: ErrorCode,
    detect: fn(&Scan<'_>) -> Vec<usize>,
}

impl LintEntry {
    /// The lint's code.
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        self.code
    }
}

/// The lints, one entry each.
pub const LINTS: &[LintEntry] = &[
    LintEntry {
        code: ErrorCode::LINT_DISCONNECTED,
        detect: disconnected,
    },
    LintEntry {
        code: ErrorCode::LINT_WINDOW_ORDER,
        detect: window_order,
    },
    LintEntry {
        code: ErrorCode::LINT_DELETED_VALUE,
        detect: deleted_value,
    },
    LintEntry {
        code: ErrorCode::LINT_CLEAR_PRODUCT,
        detect: clear_product,
    },
    LintEntry {
        code: ErrorCode::LINT_SET_VALUES,
        detect: set_values,
    },
    LintEntry {
        code: ErrorCode::LINT_WRITE_PER_ROW,
        detect: write_per_row,
    },
];

/// What a detector reads: the plan, its schema, which window the library
/// wrote itself, and the pairs of things the caller crossed.
pub struct Scan<'a> {
    plan: &'a QueryPlan,
    facts: Facts<'a>,
    utility_window: Option<usize>,
    crosses: &'a BTreeSet<(BindingId, BindingId)>,
}

/// The schema a scope is read against: which fields are keys and which a
/// thing can own several of.
pub(super) struct Facts<'a> {
    pub(super) index: SchemaIndex<'a>,
    pub(super) profile: crate::semantic_profile::SemanticProfile,
}

/// The lints of `plan`, in stage order. `utility_window` says the plan's
/// last `limit` is the library's own (the default row cap or `one()`'s
/// `limit 2`), not the caller's; `crosses` are the pairs of things the
/// caller crossed ([`PlanBuilder::crosses`]).
///
/// # Errors
///
/// Returns a plan whose managed semantics name no profile.
pub fn plan_lints(
    plan: &QueryPlan,
    schema: &DeclaredSchema,
    utility_window: bool,
    crosses: &BTreeSet<(BindingId, BindingId)>,
) -> Result<Vec<Lint>, Diagnostic> {
    let scan = Scan {
        crosses,
        plan,
        facts: Facts {
            index: SchemaIndex::new(schema),
            profile: plan_profile(plan.managed_semantics())?,
        },
        utility_window: utility_window
            .then(|| {
                plan.pipeline()
                    .iter()
                    .rposition(|stage| matches!(stage, Stage::Limit { .. }))
            })
            .flatten(),
    };
    let mut lints: Vec<Lint> = LINTS
        .iter()
        .flat_map(|entry| {
            (entry.detect)(&scan).into_iter().map(|stage| Lint {
                code: entry.code,
                stage,
            })
        })
        .collect();
    lints.sort_by_key(|lint| (lint.stage, lint.code));
    Ok(lints)
}

/// The lints of `bound`, a plan carrying `lints` given other rows. Only
/// `lint_window_order` reads the given rows, so it is judged again and
/// every other lint is kept. A plan is given rows after it is built only
/// as a builder's template, whose every window is its caller's.
///
/// # Errors
///
/// Returns a plan whose managed semantics name no profile.
pub(crate) fn rebound_lints(
    lints: &[Lint],
    bound: &QueryPlan,
    schema: &DeclaredSchema,
) -> Result<Vec<Lint>, Diagnostic> {
    let window = |lint: &Lint| lint.code == ErrorCode::LINT_WINDOW_ORDER;
    let mut rebound: Vec<Lint> = lints.iter().filter(|lint| !window(lint)).copied().collect();
    rebound.extend(
        plan_lints(bound, schema, false, &BTreeSet::new())?
            .into_iter()
            .filter(window),
    );
    rebound.sort_by_key(|lint| (lint.stage, lint.code));
    Ok(rebound)
}

/// The lints of `built`, a deletion snapshot's plan, judged on `written`,
/// the same statement built without its snapshot. The snapshot orders each
/// window before its capture by IID, so its capture and its delete cut the
/// same rows; that fixes which rows the two agree on, not which tied rows
/// the caller meant. Each lint keeps its stage: the snapshot adds only
/// matches, sorts and its fetch, so the n-th stage of a lint's kind in
/// `written` is the n-th of that kind in `built`.
///
/// # Errors
///
/// Returns a plan whose managed semantics name no profile.
pub fn snapshot_lints(
    written: &QueryPlan,
    built: &QueryPlan,
    schema: &DeclaredSchema,
    utility_window: bool,
    crosses: &BTreeSet<(BindingId, BindingId)>,
) -> Result<Vec<Lint>, Diagnostic> {
    Ok(plan_lints(written, schema, utility_window, crosses)?
        .into_iter()
        .map(|lint| {
            let kind = std::mem::discriminant(&written.pipeline()[lint.stage]);
            let of_kind = |plan: &QueryPlan| -> Vec<usize> {
                (0..plan.pipeline().len())
                    .filter(|stage| std::mem::discriminant(&plan.pipeline()[*stage]) == kind)
                    .collect()
            };
            let nth = of_kind(written)
                .iter()
                .position(|stage| *stage == lint.stage)
                .expect("a lint's stage is one of its kind");
            Lint {
                stage: of_kind(built)[nth],
                ..lint
            }
        })
        .collect())
}

/// The things and fields a window's rows differ by, and what pins them:
/// what `lint_window_order` checks a sort against and what the tie-break
/// step appends to one.
#[derive(Default)]
pub(super) struct Scope {
    /// The things a row differs by. A deleted thing stays: its rows do.
    pub(super) things: BTreeMap<BindingId, Option<TypeId>>,
    /// Things bound only in a `try` or an `or` branch: a row may lack them.
    pub(super) optional: BTreeSet<BindingId>,
    /// Bindings of fields a thing can own several of, and reduce groups
    /// that are values: only a sort term orders them. A duration has no
    /// order in TypeDB and is not one.
    pub(super) values: BTreeSet<BindingId>,
    /// Things a key or IID condition at the top of a match pins to one
    /// thing, and things inserted into rows of pinned things alone.
    pub(super) pinned: BTreeSet<BindingId>,
    /// A binding that names a thing's IID or key, by the thing.
    pub(super) identifies: BTreeMap<BindingId, BindingId>,
    /// What a value is read from: the things of the row it differs by.
    /// A value missing here, a thing or a field a thing can own several
    /// of, is read from itself.
    reads: BTreeMap<BindingId, BTreeSet<BindingId>>,
    /// Whether every stage so far keeps one row per input row.
    one_row: bool,
}

impl Scope {
    /// What `binding` is read from.
    fn read_from(&self, binding: BindingId) -> BTreeSet<BindingId> {
        self.reads
            .get(&binding)
            .cloned()
            .unwrap_or_else(|| BTreeSet::from([binding]))
    }

    /// Whether `binding` differs only with things pinned by a key or IID
    /// and with `thing`.
    fn read_only_from(&self, binding: BindingId, thing: Option<BindingId>) -> bool {
        self.read_from(binding)
            .iter()
            .all(|from| Some(*from) == thing || self.pinned.contains(from))
    }

    fn assign(&mut self, binding: BindingId, expr: &Expr) {
        if let Expr::Iid { binding: thing } = expr {
            self.identifies.insert(binding, *thing);
        }
        let mut from = BTreeSet::new();
        expr.visit_bindings(&mut |read| from.extend(self.read_from(read)));
        self.reads.insert(binding, from);
    }
}

impl Facts<'_> {
    fn key(&self, owner: Option<&TypeId>, attribute: &AttributeId) -> bool {
        owner.is_some_and(|owner| self.index.type_owns_key(owner, attribute))
    }

    fn several_players(&self, role: &RoleId) -> bool {
        self.index
            .role_cardinality(role, &self.profile)
            .max()
            .is_none_or(|maximum| maximum > 1)
    }

    fn multi_valued(&self, owner: Option<&TypeId>, attribute: &AttributeId) -> bool {
        owner.is_none_or(|owner| {
            self.index
                .type_ownership_bounds(owner, attribute, &self.profile)
                .is_none_or(|(_, maximum)| maximum.is_none_or(|maximum| maximum > 1))
        })
    }

    /// The scope of the rows `stages` leave.
    pub(super) fn scope(&self, stages: &[Stage]) -> Scope {
        let mut scope = Scope {
            one_row: true,
            ..Scope::default()
        };
        for stage in stages {
            match stage {
                Stage::Match { patterns } => {
                    let mut reads = Vec::new();
                    let mut lets = Vec::new();
                    for pattern in patterns {
                        match pattern {
                            Pattern::Read(pattern) => reads.push(pattern),
                            Pattern::Iid { binding, .. } => {
                                scope.pinned.insert(*binding);
                            }
                            Pattern::Let { binding, expr } => lets.push((*binding, expr)),
                        }
                    }
                    if !reads.is_empty() {
                        scope.one_row = false;
                    }
                    self.read(&reads, &mut scope);
                    for (binding, expr) in lets {
                        scope.assign(binding, expr);
                    }
                }
                Stage::Insert { things } | Stage::Put { things, .. } => {
                    // An insert writes one thing per row: after a match of
                    // pinned things alone, at most one row, what it writes
                    // is one thing too. A put can find several.
                    let pins = matches!(stage, Stage::Insert { .. })
                        && !scope.one_row
                        && scope.values.is_empty()
                        && scope
                            .things
                            .keys()
                            .all(|thing| scope.pinned.contains(thing));
                    for thing in things {
                        scope
                            .things
                            .insert(thing.binding, Some(thing.type_id.clone()));
                        scope.optional.remove(&thing.binding);
                        if pins {
                            scope.pinned.insert(thing.binding);
                        }
                    }
                    scope.one_row &= matches!(stage, Stage::Insert { .. });
                }
                Stage::Select { bindings } => {
                    scope.things.retain(|thing, _| bindings.contains(thing));
                    scope.optional.retain(|thing| bindings.contains(thing));
                    scope.values.retain(|value| bindings.contains(value));
                }
                Stage::Reduce {
                    assignments,
                    groups,
                } => {
                    for assignment in assignments {
                        scope
                            .reads
                            .insert(assignment.assigned(), groups.iter().copied().collect());
                    }
                    scope.things.retain(|thing, _| groups.contains(thing));
                    scope.optional.retain(|thing| groups.contains(thing));
                    scope.values = groups
                        .iter()
                        .filter(|group| !scope.things.contains_key(group))
                        .copied()
                        .collect();
                    scope.one_row = groups.is_empty();
                }
                _ => {}
            }
        }
        scope
    }

    fn read(&self, patterns: &[&QueryPattern], scope: &mut Scope) {
        let mut types = BTreeMap::new();
        let mut fields = Vec::new();
        let mut equal = Vec::new();
        // A thing an earlier stage bound for every row stays required.
        let mut required: BTreeSet<BindingId> = scope
            .things
            .keys()
            .filter(|thing| !scope.optional.contains(thing))
            .copied()
            .collect();
        let mut nested = BTreeSet::new();
        let mut lets = Vec::new();
        for pattern in patterns {
            let top = std::ptr::from_ref::<QueryPattern>(pattern);
            walk_positive(pattern, &mut |pattern| {
                let mut bound = |thing: BindingId| {
                    if std::ptr::eq(pattern, top) {
                        required.insert(thing);
                    } else {
                        nested.insert(thing);
                    }
                };
                match pattern {
                    QueryPattern::Isa {
                        binding, type_id, ..
                    } if matches!(type_id.kind(), TypeKind::Entity | TypeKind::Relation) => {
                        types.insert(*binding, type_id.clone());
                        scope.things.entry(*binding).or_insert(None);
                        bound(*binding);
                    }
                    QueryPattern::Links {
                        relation,
                        relation_id,
                        players,
                        ..
                    } => {
                        types.insert(*relation, relation_id.clone());
                        scope.things.entry(*relation).or_insert(None);
                        bound(*relation);
                        for player in players {
                            scope.things.entry(player.player()).or_insert(None);
                            bound(player.player());
                        }
                    }
                    _ => {}
                }
            });
            // Only a key or IID condition every row meets pins a thing:
            // one in an `or` branch or a `try` admits other things.
            match pattern {
                QueryPattern::Iid { binding, .. } => {
                    scope.pinned.insert(*binding);
                }
                QueryPattern::Value {
                    comparator: ValueComparator::Equal,
                    left,
                    right,
                } => {
                    for (bound, other) in [(left, right), (right, left)] {
                        if let QueryOperand::Binding { binding } = bound
                            && matches!(
                                other,
                                QueryOperand::Literal { .. } | QueryOperand::Input { .. }
                            )
                        {
                            equal.push(*binding);
                        }
                    }
                }
                _ => {}
            }
            walk_positive(pattern, &mut |pattern| match pattern {
                QueryPattern::Let { binding, expr } => lets.push((*binding, expr)),
                QueryPattern::Has {
                    attribute,
                    attribute_id,
                    owner,
                }
                | QueryPattern::HasType {
                    attribute,
                    attribute_id,
                    owner,
                    ..
                } => fields.push((*attribute, attribute_id, *owner)),
                _ => {}
            });
        }
        scope.optional.extend(nested.difference(&required));
        scope.optional.retain(|thing| !required.contains(thing));
        for (thing, type_id) in &mut scope.things {
            if type_id.is_none() {
                *type_id = types.get(thing).cloned();
            }
        }
        for (attribute, attribute_id, owner) in fields {
            let owner_type = scope.things.get(&owner).cloned().flatten();
            let key = self.key(owner_type.as_ref(), attribute_id);
            let several = !key && self.multi_valued(owner_type.as_ref(), attribute_id);
            if !several {
                scope.reads.insert(attribute, BTreeSet::from([owner]));
            }
            if key {
                scope.identifies.insert(attribute, owner);
                if equal.contains(&attribute) {
                    scope.pinned.insert(owner);
                }
            } else if several
                && self.index.attribute_domain(attribute_id) != Some(ValueTypeTag::Duration)
            {
                scope.values.insert(attribute);
            }
        }
        for (binding, expr) in lets {
            scope.assign(binding, expr);
        }
    }
}

/// Visit the patterns that bind rows: `try` and `or` branches, not `not`.
fn walk_positive<'a>(pattern: &'a QueryPattern, f: &mut dyn FnMut(&'a QueryPattern)) {
    f(pattern);
    match pattern {
        QueryPattern::Or { branches } => {
            for branch in branches {
                for pattern in branch {
                    walk_positive(pattern, f);
                }
            }
        }
        QueryPattern::Try { patterns } => {
            for pattern in patterns {
                walk_positive(pattern, f);
            }
        }
        _ => {}
    }
}

/// `lint_window_order`: a caller's `limit` or `offset` whose cut rows are
/// not fixed. The last sort since the last match or reduce orders the
/// rows totally when every thing in scope has its IID or key among its
/// terms or is pinned by a key or IID condition, and every field a thing
/// can own several of, and every value a reduce grouped by, is a term.
fn window_order(scan: &Scan<'_>) -> Vec<usize> {
    let pipeline = scan.plan.pipeline();
    let one_input_row = scan.plan.given_rows().is_none_or(|rows| rows.len() <= 1);
    pipeline
        .iter()
        .enumerate()
        .filter(|(index, stage)| {
            matches!(stage, Stage::Offset { .. } | Stage::Limit { .. })
                && Some(*index) != scan.utility_window
        })
        .filter(|(index, _)| {
            let before = &pipeline[..*index];
            let scope = scan.facts.scope(before);
            if scope.one_row && one_input_row {
                return false;
            }
            let terms: Vec<BindingId> = before
                .iter()
                .rev()
                .take_while(|stage| !matches!(stage, Stage::Match { .. } | Stage::Reduce { .. }))
                .find_map(|stage| match stage {
                    Stage::Sort { terms } => Some(terms.iter().map(OrderTerm::binding).collect()),
                    _ => None,
                })
                .unwrap_or_default();
            let ordered = |thing: &BindingId| {
                scope.pinned.contains(thing)
                    || terms
                        .iter()
                        .any(|term| scope.identifies.get(term) == Some(thing))
            };
            !(scope.things.keys().all(ordered)
                && scope.values.iter().all(|value| terms.contains(value)))
        })
        .map(|(index, _)| index)
        .collect()
}

/// `lint_disconnected`: things of the leading match (outside `not`, `try`
/// and `or`) that no positive pattern, write link or cross connects;
/// TypeDB answers every combination of their matches. `links`,
/// `reachable`, a function call and a value comparison connect the things
/// whose fields, IIDs or lets they read; an `or` connects the pairs every
/// branch connects; the players of an inserted or put thing, and a linked
/// or unlinked relation and player, are connected. A thing pinned by a key
/// or IID is at most one row and need not be connected, but it connects
/// the things that join it.
fn disconnected(scan: &Scan<'_>) -> Vec<usize> {
    let pipeline = scan.plan.pipeline();
    let Some(Stage::Match { patterns }) = pipeline.first() else {
        return vec![];
    };
    let roots: BTreeSet<BindingId> = patterns
        .iter()
        .filter_map(|pattern| match pattern {
            Pattern::Read(QueryPattern::Isa {
                binding, type_id, ..
            }) if matches!(type_id.kind(), TypeKind::Entity | TypeKind::Relation) => Some(*binding),
            _ => None,
        })
        .collect();
    let pinned = scan.facts.scope(&pipeline[..1]).pinned;
    // What a binding is derived from: a field from its owner, a `let` and
    // a function's result from what they read.
    let mut sources: BTreeMap<BindingId, Vec<BindingId>> = BTreeMap::new();
    let mut derive = |pattern: &QueryPattern| match pattern {
        QueryPattern::Has {
            attribute, owner, ..
        }
        | QueryPattern::HasType {
            attribute, owner, ..
        } => {
            sources.insert(*attribute, vec![*owner]);
        }
        QueryPattern::Let { binding, expr } => {
            let mut reads = Vec::new();
            expr.visit_bindings(&mut |read| reads.push(read));
            sources.insert(*binding, reads);
        }
        QueryPattern::FunctionCall {
            assigned,
            arguments,
            ..
        } => {
            let reads = arguments.iter().filter_map(|argument| match argument {
                QueryOperand::Binding { binding } => Some(*binding),
                _ => None,
            });
            sources.insert(*assigned, reads.collect());
        }
        _ => {}
    };
    for stage in pipeline {
        let Stage::Match { patterns } = stage else {
            continue;
        };
        for pattern in patterns {
            match pattern {
                Pattern::Read(read) => walk_positive(read, &mut derive),
                Pattern::Let { binding, expr } => {
                    derive(&QueryPattern::Let {
                        binding: *binding,
                        expr: expr.clone(),
                    });
                }
                Pattern::Iid { .. } => {}
            }
        }
    }
    // The things a binding's value depends on.
    let anchors = |binding: BindingId| {
        let mut found = BTreeSet::new();
        let mut pending = vec![binding];
        let mut seen = BTreeSet::new();
        while let Some(next) = pending.pop() {
            if seen.insert(next) {
                match sources.get(&next) {
                    Some(reads) => pending.extend(reads),
                    None => {
                        found.insert(next);
                    }
                }
            }
        }
        found
    };
    let mut groups: Vec<BTreeSet<BindingId>> = Vec::new();
    for pattern in patterns {
        if let Pattern::Read(read) = pattern {
            groups.extend(positive_groups(read, &anchors));
        }
    }
    for stage in pipeline {
        groups.extend(write_groups(stage, &anchors));
    }
    for (left, right) in scan.crosses {
        let mut group = anchors(*left);
        group.extend(anchors(*right));
        groups.push(group);
    }
    let mut components: Vec<BTreeSet<BindingId>> =
        roots.iter().map(|root| BTreeSet::from([*root])).collect();
    for group in groups {
        let (joined, apart): (Vec<_>, Vec<_>) = components
            .into_iter()
            .partition(|component| !component.is_disjoint(&group));
        components = apart;
        components.push(joined.into_iter().flatten().collect());
    }
    let unpinned = components
        .iter()
        .filter(|component| component.iter().any(|thing| !pinned.contains(thing)))
        .count();
    if unpinned > 1 { vec![0] } else { vec![] }
}

/// The created bindings a write stage relates: the players of an inserted
/// or put thing, and a relation with a player it links or unlinks.
fn write_groups(
    stage: &Stage,
    anchors: &dyn Fn(BindingId) -> BTreeSet<BindingId>,
) -> Vec<BTreeSet<BindingId>> {
    let pair = |relation: BindingId, player: BindingId| {
        let mut group = anchors(relation);
        group.extend(anchors(player));
        group
    };
    match stage {
        Stage::Insert { things } | Stage::Put { things, .. } => things
            .iter()
            .map(|thing| {
                thing
                    .players
                    .iter()
                    .flat_map(|(_, player)| anchors(*player))
                    .collect()
            })
            .collect(),
        Stage::Update { sets } => sets
            .iter()
            .filter_map(|set| match set {
                Set::Link {
                    relation, player, ..
                } => Some(pair(*relation, *player)),
                Set::Field { .. } => None,
            })
            .collect(),
        Stage::Attach { items } => items
            .iter()
            .filter_map(|item| match item {
                AttachItem::Links {
                    relation, player, ..
                } => Some(pair(*relation, *player)),
                AttachItem::Has { .. } => None,
            })
            .collect(),
        Stage::Delete { items } => items
            .iter()
            .filter_map(|item| match item {
                DeleteItem::Links {
                    relation, player, ..
                } => Some(pair(*relation, *player)),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

/// The groups of created bindings a positive pattern definitely connects:
/// a disjunction connects the pairs every branch connects, each branch
/// joining transitively through its own things too; `not` and `try`
/// connect nothing.
fn positive_groups(
    pattern: &QueryPattern,
    anchors: &dyn Fn(BindingId) -> BTreeSet<BindingId>,
) -> Vec<BTreeSet<BindingId>> {
    let operand = |operand: &QueryOperand| match operand {
        QueryOperand::Binding { binding } => anchors(*binding),
        _ => BTreeSet::new(),
    };
    match pattern {
        QueryPattern::Links {
            players, relation, ..
        } => {
            let mut group = anchors(*relation);
            for player in players {
                group.extend(anchors(player.player()));
            }
            vec![group]
        }
        QueryPattern::Value { left, right, .. } => {
            let mut group = operand(left);
            group.extend(operand(right));
            vec![group]
        }
        QueryPattern::Reachable { source, target, .. } => {
            let mut group = anchors(*source);
            group.extend(anchors(*target));
            vec![group]
        }
        QueryPattern::FunctionCall { arguments, .. } => {
            vec![arguments.iter().flat_map(operand).collect()]
        }
        QueryPattern::Or { branches } => {
            let pairs = |branch: &Vec<QueryPattern>| {
                let mut components: Vec<BTreeSet<BindingId>> = Vec::new();
                for group in branch
                    .iter()
                    .flat_map(|pattern| positive_groups(pattern, anchors))
                {
                    let (joined, apart): (Vec<_>, Vec<_>) = components
                        .into_iter()
                        .partition(|component| !component.is_disjoint(&group));
                    let mut merged = group;
                    for component in joined {
                        merged.extend(component);
                    }
                    components = apart;
                    components.push(merged);
                }
                let mut pairs = BTreeSet::new();
                for component in components {
                    let members: Vec<_> = component.into_iter().collect();
                    for (index, left) in members.iter().enumerate() {
                        for right in &members[index + 1..] {
                            pairs.insert((*left, *right));
                        }
                    }
                }
                pairs
            };
            let mut branches = branches.iter();
            let Some(first) = branches.next() else {
                return vec![];
            };
            branches
                .fold(pairs(first), |common, branch| {
                    common.intersection(&pairs(branch)).copied().collect()
                })
                .into_iter()
                .map(|(left, right)| BTreeSet::from([left, right]))
                .collect()
        }
        _ => vec![],
    }
}

/// `lint_set_values`: an update of a thing whose value or role player can
/// differ between two rows of that thing. TypeDB writes it once per row,
/// so the last row's stays. A value read only from literals, plan inputs,
/// the thing's single-valued fields, single-valued fields of things pinned
/// by a key or IID, and a reduce grouped by the thing alone is one value;
/// a player is one when it is pinned.
fn set_values(scan: &Scan<'_>) -> Vec<usize> {
    let pipeline = scan.plan.pipeline();
    pipeline
        .iter()
        .enumerate()
        .filter(|(index, stage)| {
            let Stage::Update { sets } = stage else {
                return false;
            };
            let scope = scan.facts.scope(&pipeline[..*index]);
            sets.iter().any(|set| match set {
                Set::Field {
                    owner,
                    operand: QueryOperand::Binding { binding },
                    ..
                } => !scope.read_only_from(*binding, Some(*owner)),
                Set::Link {
                    relation, player, ..
                } => !scope.read_only_from(*player, Some(*relation)),
                Set::Field { .. } => false,
            })
        })
        .map(|(index, _)| index)
        .collect()
}

/// `lint_deleted_value`: a delete of a thing whose field value the
/// statement first reads after the delete. TypeDB answers the value its
/// match read before the delete, while the thing named again after it is
/// matched afresh.
fn deleted_value(scan: &Scan<'_>) -> Vec<usize> {
    let pipeline = scan.plan.pipeline();
    let reads = |stage: &Stage, value: BindingId| {
        let mut operand = |operand: &QueryOperand| matches!(operand, QueryOperand::Binding { binding } if *binding == value);
        stage_has_operand(stage, &mut operand) || match stage {
            Stage::Sort { terms } => terms.iter().any(|term| term.binding() == value),
            Stage::Reduce {
                assignments,
                groups,
            } => {
                groups.contains(&value)
                    || assignments
                        .iter()
                        .any(|assignment| assignment.input() == Some(value))
            }
            Stage::Delete { items } => items.iter().any(
                |item| matches!(item, DeleteItem::HasValue { value: read, .. } if *read == value),
            ),
            _ => false,
        }
    };
    let answered: &[BindingId] = match scan.plan.output() {
        QueryOutput::Rows { columns } => columns,
        QueryOutput::Documents { .. } => &[],
    };
    pipeline
        .iter()
        .enumerate()
        .filter(|(index, stage)| {
            let Stage::Delete { items } = stage else {
                return false;
            };
            let (before, after) = (&pipeline[..*index], &pipeline[index + 1..]);
            items.iter().any(|item| {
                let DeleteItem::Thing { binding: thing, .. } = item else {
                    return false;
                };
                let mut values = Vec::new();
                for stage in before {
                    let Stage::Match { patterns } = stage else {
                        continue;
                    };
                    for pattern in patterns {
                        if let Pattern::Read(read) = pattern {
                            walk_positive(read, &mut |pattern| {
                                if let QueryPattern::Has {
                                    owner, attribute, ..
                                }
                                | QueryPattern::HasType {
                                    owner, attribute, ..
                                } = pattern
                                    && owner == thing
                                {
                                    values.push(*attribute);
                                }
                            });
                        }
                    }
                }
                values.into_iter().any(|value| {
                    !before.iter().any(|stage| reads(stage, value))
                        && (after.iter().any(|stage| reads(stage, value))
                            || answered.contains(&value))
                })
            })
        })
        .map(|(index, _)| index)
        .collect()
}

/// `lint_clear_product`: a statement that clears two fields or roles of
/// one thing that it can own or play several of. Each clear binds the
/// values it removes in rows of their own, so the rows after the clears
/// are the product of their counts, and every later write runs once per
/// row. Reported at the delete that clears the second. The count starts
/// again where the cleared values' rows end: at a reduce, or at a
/// `distinct` after a `select` (which never keeps the values a clear
/// binds).
fn clear_product(scan: &Scan<'_>) -> Vec<usize> {
    let mut cleared: BTreeMap<BindingId, usize> = BTreeMap::new();
    let mut selected = false;
    let mut found = Vec::new();
    for (index, stage) in scan.plan.pipeline().iter().enumerate() {
        let items = match stage {
            Stage::Delete { items } => items,
            Stage::Select { .. } => {
                selected = true;
                continue;
            }
            Stage::Reduce { .. } => {
                cleared.clear();
                continue;
            }
            Stage::Distinct if selected => {
                cleared.clear();
                continue;
            }
            _ => continue,
        };
        let mut product = false;
        for item in items {
            let thing = match item {
                DeleteItem::Has { owner, field, .. }
                    if scan
                        .facts
                        .multi_valued(Some(field.owner()), field.attribute()) =>
                {
                    owner
                }
                DeleteItem::Players { relation, role } if scan.facts.several_players(role) => {
                    relation
                }
                _ => continue,
            };
            // Its values are bound after any earlier select.
            selected = false;
            let count = cleared.entry(*thing).or_default();
            *count += 1;
            product |= *count == 2;
        }
        if product {
            found.push(index);
        }
    }
    found
}

/// `lint_write_per_row`: an insert or put after a match whose values and
/// players read nothing the match's rows differ by, so it writes the same
/// once per row. Things pinned by a key or IID do not differ, and rows of
/// pinned things alone are at most one. An update, delete or attach names
/// a matched thing, so it always reads the rows. An attach right after the
/// insert that adds to a thing it inserted is read with it: an optional
/// insert attaches its fields and its players that may be absent so
/// (`insert $p isa purchase; try { $p links (item: $i); };`).
fn write_per_row(scan: &Scan<'_>) -> Vec<usize> {
    let pipeline = scan.plan.pipeline();
    pipeline
        .iter()
        .enumerate()
        .filter(|(index, stage)| {
            let (Stage::Insert { things } | Stage::Put { things, .. }) = stage else {
                return false;
            };
            let scope = scan.facts.scope(&pipeline[..*index]);
            let rows = !scope.one_row
                && (!scope.values.is_empty()
                    || scope
                        .things
                        .keys()
                        .any(|thing| !scope.pinned.contains(thing)));
            let created: BTreeSet<BindingId> = things.iter().map(|thing| thing.binding).collect();
            let operand = |operand: &QueryOperand| match operand {
                QueryOperand::Binding { binding } => Some(*binding),
                _ => None,
            };
            let reads = things.iter().flat_map(|thing| {
                let fields = thing.fields.iter().filter_map(|(_, value)| operand(value));
                fields.chain(thing.players.iter().map(|(_, player)| *player))
            });
            let attached = pipeline[*index + 1..]
                .iter()
                .map_while(|stage| match stage {
                    Stage::Attach { items } => Some(items),
                    _ => None,
                })
                .flatten()
                .filter_map(|item| match item {
                    AttachItem::Has {
                        owner,
                        operand: value,
                        ..
                    } if created.contains(owner) => operand(value),
                    AttachItem::Links {
                        relation, player, ..
                    } if created.contains(relation) => Some(*player),
                    _ => None,
                });
            rows && reads
                .chain(attached)
                .filter(|binding| !created.contains(binding))
                .all(|binding| scope.read_only_from(binding, None))
        })
        .map(|(index, _)| index)
        .collect()
}
