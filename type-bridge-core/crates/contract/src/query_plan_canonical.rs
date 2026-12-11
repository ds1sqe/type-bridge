//! The canonical form of a built read plan.
//!
//! A read plan's bytes depend on what it asks, not on the order its
//! conditions were recorded in:
//!
//! - Bindings the caller creates (`exact`, `subtypes`) keep their ids, so
//!   the caller's handles stay valid. Every other binding (fields, lets,
//!   function and reducer results) is derived.
//! - Each conjunction is sorted by a key built from labels, comparators,
//!   values and the ids of created bindings, never from derived ids; `let`s
//!   keep dependency order. Derived bindings then take the remaining ids in
//!   first-occurrence order.
//! - Every literal of a value comparison or function call becomes a typed
//!   parameter, named after the compared attribute, in first-occurrence
//!   order after the caller's own input columns.
//! - Names come from labels and are assigned last, so collision suffixes
//!   cannot follow recording order.
//! - A run's first window without a sort is ordered by the IIDs of its
//!   selected things, then by its visible ordered value columns; after a
//!   reduce only when no window ran before it. Every other window keeps
//!   the rows TypeDB chooses.

use super::*;
use crate::error_code::ErrorCode;
use crate::id::FunctionId;
use crate::limits::MAX_OUTPUT_NAME_BYTES;

/// How a binding's name derives, and whether it keeps its id.
#[derive(Clone, Debug)]
pub(super) enum Origin {
    /// Created by `exact`, `subtypes`, `insert` or `put`; keeps its id.
    Thing(String),
    /// The value of `owner`'s ownership of the attribute with this stem.
    Field { owner: BindingId, attribute: String },
    /// A `let` named from a site.
    Site { binding: BindingId, field: String },
    /// A `let` with a caller-chosen name.
    Named,
    /// A schema-function result.
    Function(String),
    /// A reducer result.
    Reduced {
        reducer: Reducer,
        input: Option<BindingId>,
    },
}

/// The pieces of a plan before and after canonicalization: every read
/// plan, and every write plan without a bulk table. A write plan's stages
/// carry its fetch in place; a read plan's fetch is its terminal.
pub(super) struct ReadPlan {
    pub(super) bindings: Vec<AssertionBinding>,
    pub(super) origins: Vec<Origin>,
    pub(super) patterns: Vec<Pattern>,
    pub(super) stages: Vec<Stage>,
    pub(super) fetch: Option<ThingDocument>,
    pub(super) output: Vec<BindingId>,
    pub(super) inputs: Vec<InputColumn>,
    pub(super) rows: Vec<InputRow>,
    /// The inputs are `bind_value` cells, one row, and read as literals.
    pub(super) implicit: bool,
}

const RANK_ISA: &str = "00";
const RANK_IID: &str = "01";
const RANK_HAS: &str = "02";
const RANK_LINKS: &str = "03";
const RANK_REACHABLE: &str = "04";
const RANK_CALL: &str = "05";
const RANK_LET: &str = "06";
const RANK_VALUE: &str = "07";
const RANK_OR: &str = "08";
const RANK_NOT: &str = "09";
const RANK_TRY: &str = "10";

fn id(n: usize) -> BindingId {
    BindingId::new(u16::try_from(n).expect("bindings fit the canonical range"))
        .expect("a declared binding id is valid")
}

fn json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("plan values serialize")
}

/// Visit every binding of a pattern in a fixed order.
fn pattern_bindings(pattern: &mut QueryPattern, f: &mut dyn FnMut(&mut BindingId)) {
    match pattern {
        QueryPattern::Let { binding, expr } => {
            expr_bindings(expr, f);
            f(binding);
        }
        QueryPattern::Isa { binding, .. } => f(binding),
        QueryPattern::Iid { binding, iid } => {
            f(binding);
            operand_bindings(iid, f);
        }
        QueryPattern::Has {
            owner, attribute, ..
        }
        | QueryPattern::HasType {
            owner, attribute, ..
        } => {
            f(owner);
            f(attribute);
        }
        QueryPattern::Links {
            players, relation, ..
        } => {
            f(relation);
            for player in players {
                let mut binding = player.player();
                f(&mut binding);
                *player = AssertionRolePlayer::new(player.role().clone(), binding);
            }
        }
        QueryPattern::Value { left, right, .. } => {
            operand_bindings(left, f);
            operand_bindings(right, f);
        }
        QueryPattern::Or { branches } => {
            for pattern in branches.iter_mut().flatten() {
                pattern_bindings(pattern, f);
            }
        }
        QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
            for pattern in patterns {
                pattern_bindings(pattern, f);
            }
        }
        QueryPattern::Reachable { source, target, .. } => {
            f(source);
            f(target);
        }
        QueryPattern::FunctionCall {
            arguments,
            assigned,
            ..
        } => {
            for argument in arguments {
                operand_bindings(argument, f);
            }
            f(assigned);
        }
    }
}

fn operand_bindings(operand: &mut QueryOperand, f: &mut dyn FnMut(&mut BindingId)) {
    if let QueryOperand::Binding { binding } = operand {
        f(binding);
    }
}

fn expr_bindings(expr: &mut Expr, f: &mut dyn FnMut(&mut BindingId)) {
    match expr {
        Expr::Operand(operand) => operand_bindings(operand, f),
        Expr::Iid { binding } => f(binding),
        Expr::Arith { lhs, rhs, .. } => {
            expr_bindings(lhs, f);
            expr_bindings(rhs, f);
        }
        Expr::Call { args, .. } => {
            for arg in args {
                expr_bindings(arg, f);
            }
        }
    }
}

fn root_bindings(pattern: &mut Pattern, f: &mut dyn FnMut(&mut BindingId)) {
    match pattern {
        Pattern::Read(pattern) => pattern_bindings(pattern, f),
        Pattern::Let { binding, expr } => {
            expr_bindings(expr, f);
            f(binding);
        }
        Pattern::Iid { binding, .. } => f(binding),
    }
}

fn stage_bindings(stage: &mut Stage, f: &mut dyn FnMut(&mut BindingId)) {
    match stage {
        Stage::Match { patterns } => {
            for pattern in patterns {
                root_bindings(pattern, f);
            }
        }
        Stage::Select { bindings } | Stage::Require { bindings } => bindings.iter_mut().for_each(f),
        Stage::Reduce {
            assignments,
            groups,
        } => {
            groups.iter_mut().for_each(&mut *f);
            for assignment in assignments {
                let mut input = assignment.input();
                if let Some(input) = &mut input {
                    f(input);
                }
                let mut assigned = assignment.assigned();
                f(&mut assigned);
                *assignment = ReduceAssignment::new(assigned, assignment.reducer(), input);
            }
        }
        Stage::Sort { terms } => {
            for term in terms {
                let mut binding = term.binding();
                f(&mut binding);
                *term = OrderTerm::new(binding, term.direction());
            }
        }
        Stage::Fetch(document) => document_bindings(document, f),
        Stage::Insert { things } | Stage::Put { things, .. } => {
            for thing in things {
                f(&mut thing.binding);
                for (_, operand) in &mut thing.fields {
                    operand_bindings(operand, f);
                }
                for (_, player) in &mut thing.players {
                    f(player);
                }
            }
        }
        Stage::Update { sets } => {
            for set in sets {
                match set {
                    Set::Field { owner, operand, .. } => {
                        f(owner);
                        operand_bindings(operand, f);
                    }
                    Set::Link {
                        relation, player, ..
                    } => {
                        f(relation);
                        f(player);
                    }
                }
            }
        }
        Stage::Delete { items } => {
            for item in items {
                match item {
                    DeleteItem::Thing { binding, .. } => f(binding),
                    DeleteItem::Has { owner, .. }
                    | DeleteItem::Players {
                        relation: owner, ..
                    } => f(owner),
                    DeleteItem::HasValue { owner, value, .. } => {
                        f(owner);
                        f(value);
                    }
                    DeleteItem::Links {
                        relation, player, ..
                    } => {
                        f(relation);
                        f(player);
                    }
                }
            }
        }
        Stage::Attach { items } => {
            for item in items {
                match item {
                    AttachItem::Has { owner, operand, .. } => {
                        f(owner);
                        operand_bindings(operand, f);
                    }
                    AttachItem::Links {
                        relation, player, ..
                    } => {
                        f(relation);
                        f(player);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Visit every value a write stage writes, with the stem of the attribute
/// it writes.
fn stage_operands(stage: &mut Stage, f: &mut dyn FnMut(&mut QueryOperand, String)) {
    let stem = |field: &OwnsFactId| variable_stem(field.attribute().label().as_str());
    match stage {
        Stage::Insert { things } | Stage::Put { things, .. } => {
            for thing in things {
                for (field, operand) in &mut thing.fields {
                    f(operand, stem(field));
                }
            }
        }
        Stage::Update { sets } => {
            for set in sets {
                if let Set::Field { field, operand, .. } = set {
                    f(operand, stem(field));
                }
            }
        }
        Stage::Attach { items } => {
            for item in items {
                if let AttachItem::Has { field, operand, .. } = item {
                    f(operand, stem(field));
                }
            }
        }
        _ => {}
    }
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

fn document_bindings(document: &mut ThingDocument, f: &mut dyn FnMut(&mut BindingId)) {
    f(&mut document.thing);
    for scalar in &mut document.scalars {
        f(&mut scalar.binding);
    }
}

/// Visit every pattern of a conjunction, nested ones included.
fn walk<'a>(patterns: &'a [QueryPattern], f: &mut dyn FnMut(&'a QueryPattern)) {
    for pattern in patterns {
        f(pattern);
        match pattern {
            QueryPattern::Or { branches } => {
                for branch in branches {
                    walk(branch, f);
                }
            }
            QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => walk(patterns, f),
            _ => {}
        }
    }
}

/// Binding keys free of derived ids: created bindings by id, derived ones
/// by their definition.
struct Keys<'a> {
    read: &'a ReadPlan,
    fields: BTreeMap<BindingId, &'a QueryPattern>,
    calls: BTreeMap<BindingId, &'a QueryPattern>,
    lets: BTreeMap<BindingId, &'a Expr>,
    memo: Vec<Option<String>>,
}

impl<'a> Keys<'a> {
    fn new(read: &'a ReadPlan) -> Self {
        let mut keys = Self {
            read,
            fields: BTreeMap::new(),
            calls: BTreeMap::new(),
            lets: BTreeMap::new(),
            memo: vec![None; read.bindings.len()],
        };
        let mut reads = Vec::new();
        for pattern in &read.patterns {
            match pattern {
                Pattern::Read(pattern) => reads.push(pattern),
                Pattern::Let { binding, expr } => {
                    keys.lets.insert(*binding, expr);
                }
                Pattern::Iid { .. } => {}
            }
        }
        for pattern in reads {
            walk(
                std::slice::from_ref(pattern),
                &mut |pattern| match pattern {
                    QueryPattern::Has { attribute, .. }
                    | QueryPattern::HasType { attribute, .. } => {
                        keys.fields.entry(*attribute).or_insert(pattern);
                    }
                    QueryPattern::Let { binding, expr } => {
                        keys.lets.insert(*binding, expr);
                    }
                    QueryPattern::FunctionCall { assigned, .. } => {
                        keys.calls.entry(*assigned).or_insert(pattern);
                    }
                    _ => {}
                },
            );
        }
        keys
    }

    fn key(&mut self, binding: BindingId) -> String {
        let index = usize::from(binding.get());
        if let Some(Some(key)) = self.memo.get(index) {
            return key.clone();
        }
        // A definition only refers to bindings created before it, so the
        // recursion ends; the guard keeps malformed input finite.
        if index >= self.memo.len() {
            return format!("u{index}");
        }
        self.memo[index] = Some(format!("u{index}"));
        let key = match &self.read.origins[index] {
            Origin::Thing(_) => format!("t{index:05}"),
            Origin::Field { .. } => match self.fields.get(&binding).copied() {
                Some(QueryPattern::Has {
                    owner,
                    attribute_id,
                    ..
                }) => format!("f({},{})", self.key(*owner), attribute_id.label().as_str()),
                Some(QueryPattern::HasType {
                    owner,
                    attribute_id,
                    mode,
                    ..
                }) => format!(
                    "f({},{},{})",
                    self.key(*owner),
                    attribute_id.label().as_str(),
                    json(mode)
                ),
                _ => format!("u{index}"),
            },
            Origin::Site { field, .. } => match self.lets.get(&binding).copied() {
                Some(expr) => format!("l({field}:{})", self.expr(expr)),
                None => format!("u{index}"),
            },
            Origin::Named => match self.lets.get(&binding).copied() {
                Some(expr) => format!(
                    "l(={}:{})",
                    self.read.bindings[index].variable().as_str(),
                    self.expr(expr)
                ),
                None => format!("u{index}"),
            },
            Origin::Function(_) => match self.calls.get(&binding).copied() {
                Some(QueryPattern::FunctionCall {
                    function,
                    arguments,
                    ..
                }) => {
                    let arguments: Vec<_> = arguments.iter().map(|a| self.operand(a)).collect();
                    format!("c({}:{})", function.label().as_str(), arguments.join(","))
                }
                _ => format!("u{index}"),
            },
            Origin::Reduced { reducer, input } => format!(
                "r({}:{})",
                reducer.spelling(),
                input.map(|input| self.key(input)).unwrap_or_default()
            ),
        };
        self.memo[index] = Some(key.clone());
        key
    }

    fn operand(&mut self, operand: &QueryOperand) -> String {
        match operand {
            QueryOperand::Binding { binding } => self.key(*binding),
            QueryOperand::Literal { value } => format!("v{}", json(value)),
            QueryOperand::Input { column } => format!(
                "i{}",
                self.read
                    .inputs
                    .get(usize::from(column.get()))
                    .map_or("?", |input| input.public_name().as_str())
            ),
        }
    }

    fn expr(&mut self, expr: &Expr) -> String {
        match expr {
            Expr::Operand(operand) => self.operand(operand),
            Expr::Iid { binding } => format!("iid({})", self.key(*binding)),
            Expr::Arith { op, lhs, rhs } => {
                format!("({}{}{})", self.expr(lhs), json(op), self.expr(rhs))
            }
            Expr::Call { func, args } => {
                let args: Vec<_> = args.iter().map(|arg| self.expr(arg)).collect();
                format!("{}({})", json(func), args.join(","))
            }
        }
    }
}

fn read_definition(pattern: &QueryPattern) -> Option<(BindingId, Vec<BindingId>)> {
    match pattern {
        QueryPattern::Let { binding, expr } => Some((*binding, expr.binding_inputs())),
        QueryPattern::FunctionCall {
            assigned,
            arguments,
            ..
        } => Some((
            *assigned,
            arguments
                .iter()
                .filter_map(|arg| match arg {
                    QueryOperand::Binding { binding } => Some(*binding),
                    _ => None,
                })
                .collect(),
        )),
        _ => None,
    }
}

fn definition(pattern: &Pattern) -> Option<(BindingId, Vec<BindingId>)> {
    match pattern {
        Pattern::Let { binding, expr } => Some((*binding, expr.binding_inputs())),
        Pattern::Read(pattern) => read_definition(pattern),
        Pattern::Iid { .. } => None,
    }
}

fn order_definitions<T>(
    mut keyed: Vec<(T, String)>,
    definition: impl Fn(&T) -> Option<(BindingId, Vec<BindingId>)>,
) -> Vec<(T, String)> {
    keyed.sort_by(|left, right| left.1.cmp(&right.1));
    // A definition (`let` or function call) follows the definitions it
    // reads, so nested calls read inside out.
    let defined: BTreeSet<BindingId> = keyed
        .iter()
        .filter_map(|(pattern, _)| definition(pattern).map(|(binding, _)| binding))
        .collect();
    let mut placed = BTreeSet::new();
    let mut pending: Vec<(T, String)> = Vec::new();
    let mut ordered = Vec::with_capacity(keyed.len());
    let ready = |pattern: &T, placed: &BTreeSet<BindingId>| {
        definition(pattern).is_none_or(|(_, reads)| {
            reads
                .iter()
                .all(|binding| !defined.contains(binding) || placed.contains(binding))
        })
    };
    for entry in keyed {
        pending.push(entry);
        while let Some(position) = pending
            .iter()
            .position(|(pattern, _)| ready(pattern, &placed))
        {
            let (pattern, key) = pending.remove(position);
            if let Some((binding, _)) = definition(&pattern) {
                placed.insert(binding);
            }
            ordered.push((pattern, key));
        }
    }
    ordered.extend(pending);
    ordered
}

/// Sort a pattern's nested conjunctions; return it with its sort key.
fn canonical_pattern(
    pattern: QueryPattern,
    key: &mut dyn FnMut(&QueryOperandOrBinding) -> String,
) -> (QueryPattern, String) {
    let binding = |b: BindingId, key: &mut dyn FnMut(&QueryOperandOrBinding) -> String| {
        key(&QueryOperandOrBinding::Binding(b))
    };
    let operand = |o: &QueryOperand, key: &mut dyn FnMut(&QueryOperandOrBinding) -> String| {
        key(&QueryOperandOrBinding::Operand(o.clone()))
    };
    let conjunction =
        |patterns: Vec<QueryPattern>, key: &mut dyn FnMut(&QueryOperandOrBinding) -> String| {
            let keyed: Vec<_> = patterns
                .into_iter()
                .map(|pattern| canonical_pattern(pattern, key))
                .collect();
            let keyed = order_definitions(keyed, read_definition);
            let joined = keyed
                .iter()
                .map(|(_, key)| key.as_str())
                .collect::<Vec<_>>()
                .join(";");
            (
                keyed.into_iter().map(|(pattern, _)| pattern).collect(),
                joined,
            )
        };
    match pattern {
        QueryPattern::Or { branches } => {
            let mut keyed: Vec<(Vec<QueryPattern>, String)> = branches
                .into_iter()
                .map(|branch| conjunction(branch, key))
                .collect();
            keyed.sort_by(|left, right| left.1.cmp(&right.1));
            let joined = keyed
                .iter()
                .map(|(_, key)| format!("[{key}]"))
                .collect::<String>();
            (
                QueryPattern::Or {
                    branches: keyed.into_iter().map(|(branch, _)| branch).collect(),
                },
                format!("{RANK_OR}or{joined}"),
            )
        }
        QueryPattern::Not { patterns } => {
            let (patterns, joined) = conjunction(patterns, key);
            (
                QueryPattern::Not { patterns },
                format!("{RANK_NOT}not[{joined}]"),
            )
        }
        QueryPattern::Try { patterns } => {
            let (patterns, joined) = conjunction(patterns, key);
            (
                QueryPattern::Try { patterns },
                format!("{RANK_TRY}try[{joined}]"),
            )
        }
        pattern => {
            let text = match &pattern {
                QueryPattern::Isa {
                    binding: b,
                    include_subtypes,
                    type_id,
                } => format!(
                    "{RANK_ISA}isa:{}:{}:{include_subtypes}",
                    binding(*b, key),
                    json(type_id)
                ),
                QueryPattern::Iid { binding: b, iid } => {
                    format!("{RANK_IID}iid:{}:{}", binding(*b, key), operand(iid, key))
                }
                QueryPattern::Has {
                    owner,
                    attribute,
                    attribute_id,
                } => format!(
                    "{RANK_HAS}has:{}:{}:{}",
                    binding(*owner, key),
                    attribute_id.label().as_str(),
                    binding(*attribute, key)
                ),
                QueryPattern::HasType {
                    owner,
                    attribute,
                    attribute_id,
                    mode,
                } => format!(
                    "{RANK_HAS}has:{}:{}:{}:{}",
                    binding(*owner, key),
                    attribute_id.label().as_str(),
                    json(mode),
                    binding(*attribute, key)
                ),
                QueryPattern::Links {
                    include_subtypes,
                    players,
                    relation,
                    relation_id,
                } => {
                    let players: Vec<_> = players
                        .iter()
                        .map(|player| {
                            format!("{}={}", json(player.role()), binding(player.player(), key))
                        })
                        .collect();
                    format!(
                        "{RANK_LINKS}links:{}:{}:{include_subtypes}:{}",
                        binding(*relation, key),
                        json(relation_id),
                        players.join(",")
                    )
                }
                QueryPattern::Value {
                    comparator,
                    left,
                    right,
                } => format!(
                    "{RANK_VALUE}value:{}:{}:{}",
                    json(comparator),
                    operand(left, key),
                    operand(right, key)
                ),
                QueryPattern::Let { binding: b, expr } => {
                    format!("{RANK_LET}let:{}={}", binding(*b, key), expr_key(expr, key))
                }
                QueryPattern::Reachable {
                    min_depth,
                    max_depth,
                    relation,
                    role_from,
                    role_to,
                    source,
                    target,
                } => format!(
                    "{RANK_REACHABLE}reachable:{}:{}:{}:{}:{}:{min_depth}:{max_depth}",
                    binding(*source, key),
                    binding(*target, key),
                    json(relation),
                    json(role_from),
                    json(role_to)
                ),
                QueryPattern::FunctionCall {
                    arguments,
                    assigned,
                    function,
                } => {
                    let arguments: Vec<_> = arguments.iter().map(|a| operand(a, key)).collect();
                    format!(
                        "{RANK_CALL}call:{}:{}:{}",
                        function.label().as_str(),
                        arguments.join(","),
                        binding(*assigned, key)
                    )
                }
                QueryPattern::Or { .. } | QueryPattern::Not { .. } | QueryPattern::Try { .. } => {
                    unreachable!("nested patterns are handled above")
                }
            };
            (pattern, text)
        }
    }
}

fn key_of(
    request: &QueryOperandOrBinding,
    base: &[String],
    own: Option<usize>,
    inputs: &[String],
) -> String {
    let binding = |binding: &BindingId| {
        let index = usize::from(binding.get());
        if Some(index) == own {
            "self".to_owned()
        } else {
            base.get(index).cloned().unwrap_or_default()
        }
    };
    match request {
        QueryOperandOrBinding::Binding(b)
        | QueryOperandOrBinding::Operand(QueryOperand::Binding { binding: b }) => binding(b),
        QueryOperandOrBinding::Operand(QueryOperand::Literal { value }) => {
            format!("v{}", json(value))
        }
        QueryOperandOrBinding::Operand(QueryOperand::Input { column }) => format!(
            "i{}",
            inputs
                .get(usize::from(column.get()))
                .map_or("?", String::as_str)
        ),
    }
}

/// Where a window's tie-break binds an optional thing's IID: in the `try`
/// at this position of the leading match or of a later stage's match, or,
/// for a reduce's group that may be absent, in a `try` of its own.
enum Place {
    Leading(usize),
    Stage(usize, usize),
    Own,
}

/// A key request: one binding, or one operand.
enum QueryOperandOrBinding {
    Binding(BindingId),
    Operand(QueryOperand),
}

impl ReadPlan {
    /// The things in scope at `window` after the reduce at `reduce`: its
    /// group things, then each thing a later match declares, less those a
    /// later `select` or `delete` drops. A thing declared in a `try` is
    /// optional, with its match and the `try`'s position there; an optional
    /// group thing has none.
    fn things_after_reduce(
        &self,
        reduce: usize,
        window: usize,
    ) -> (Vec<BindingId>, BTreeMap<BindingId, Place>) {
        let is_thing = |binding: &BindingId| {
            matches!(
                self.origins.get(usize::from(binding.get())),
                Some(Origin::Thing(_))
            )
        };
        let mut things = BTreeSet::new();
        let mut optional = BTreeMap::new();
        for (index, stage) in self.stages[..window].iter().enumerate().skip(reduce) {
            match stage {
                Stage::Reduce { groups, .. } => {
                    // A group thing matched only in a `try` may be absent:
                    // its IID is bound in a `try` of its own after the reduce.
                    let required = |thing: &BindingId| {
                        self.patterns
                            .iter()
                            .chain(self.stages[..index].iter().flat_map(|stage| match stage {
                                Stage::Match { patterns } => patterns.as_slice(),
                                _ => &[],
                            }))
                            .any(|pattern| {
                                matches!(pattern, Pattern::Read(QueryPattern::Isa { binding, .. })
                                    if binding == thing)
                            })
                    };
                    let (present, absent): (Vec<BindingId>, Vec<BindingId>) =
                        groups.iter().copied().filter(is_thing).partition(required);
                    things = present.into_iter().collect();
                    optional = absent
                        .into_iter()
                        .map(|thing| (thing, Place::Own))
                        .collect();
                }
                Stage::Match { patterns } => {
                    for (position, pattern) in patterns.iter().enumerate() {
                        match pattern {
                            Pattern::Read(QueryPattern::Isa { binding, .. })
                                if is_thing(binding) =>
                            {
                                things.insert(*binding);
                            }
                            Pattern::Read(QueryPattern::Try { patterns }) => {
                                for pattern in patterns {
                                    if let QueryPattern::Isa { binding, .. } = pattern
                                        && is_thing(binding)
                                    {
                                        optional.insert(*binding, Place::Stage(index, position));
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Stage::Select { bindings } => {
                    things.retain(|thing| bindings.contains(thing));
                    optional.retain(|thing, _| bindings.contains(thing));
                }
                Stage::Delete { items } => {
                    for item in items {
                        if let DeleteItem::Thing { binding, .. } = item {
                            things.remove(binding);
                            optional.remove(binding);
                        }
                    }
                }
                _ => {}
            }
        }
        optional.retain(|thing, _| !things.contains(thing));
        (things.into_iter().collect(), optional)
    }

    fn root_things(&self) -> Vec<BindingId> {
        let mut things: Vec<_> = self
            .patterns
            .iter()
            .filter_map(|pattern| match pattern {
                Pattern::Read(QueryPattern::Isa { binding, .. })
                    if matches!(
                        self.origins.get(usize::from(binding.get())),
                        Some(Origin::Thing(_))
                    ) =>
                {
                    Some(*binding)
                }
                _ => None,
            })
            .collect();
        things.sort();
        things.dedup();
        things
    }

    /// Refuse created bindings of the leading match that no positive
    /// pattern or write link connects, unless the caller declared their
    /// cross join. A thing pinned by an IID literal or a key matches at most
    /// one row, so pairing it with anything multiplies no rows.
    fn connected(
        &self,
        crosses: &BTreeSet<(BindingId, BindingId)>,
        schema: &DeclaredSchema,
    ) -> Result<(), Diagnostic> {
        let index = SchemaIndex::new(schema);
        let pinned = |thing: &BindingId| {
            let Some(type_id) = self.patterns.iter().find_map(|pattern| match pattern {
                Pattern::Read(QueryPattern::Isa {
                    binding, type_id, ..
                }) if binding == thing => Some(type_id),
                _ => None,
            }) else {
                return false;
            };
            self.patterns.iter().any(|pattern| {
                if let Pattern::Iid { binding, .. } = pattern {
                    return binding == thing;
                }
                let Pattern::Read(QueryPattern::Has {
                    owner,
                    attribute,
                    attribute_id,
                }) = pattern
                else {
                    return false;
                };
                owner == thing
                    && index.type_owns_key(type_id, attribute_id)
                    && index.attribute_domain(attribute_id).is_some_and(ValueTypeTag::equality_is_identity)
                    && self.patterns.iter().any(|pattern| {
                        let Pattern::Read(QueryPattern::Value {
                            comparator: crate::migration_assertion::ValueComparator::Equal,
                            left,
                            right,
                        }) = pattern
                        else {
                            return false;
                        };
                        let value = |operand: &QueryOperand| {
                            match operand {
                                QueryOperand::Literal { value } => value.value_type().equality_is_identity(),
                                QueryOperand::Input { column } => self.inputs.get(usize::from(column.get()))
                                    .is_some_and(|input| input.value_type().equality_is_identity()),
                                QueryOperand::Binding { .. } => false,
                            }
                        };
                        let key = |operand: &QueryOperand| {
                            matches!(operand, QueryOperand::Binding { binding } if binding == attribute)
                        };
                        (key(left) && value(right)) || (value(left) && key(right))
                    })
            })
        };
        // A pinned thing need not be connected (it is at most one row),
        // but it still connects the things that join it.
        let roots = self.root_things();
        let things: Vec<BindingId> = roots
            .iter()
            .copied()
            .filter(|thing| !pinned(thing))
            .collect();
        if things.len() < 2 {
            return Ok(());
        }
        let mut lets = BTreeMap::new();
        let mut calls = BTreeMap::new();
        for pattern in &self.patterns {
            match pattern {
                Pattern::Let { binding, expr } => {
                    lets.insert(*binding, expr);
                }
                Pattern::Read(read) => walk(std::slice::from_ref(read), &mut |pattern| {
                    if let QueryPattern::FunctionCall {
                        arguments,
                        assigned,
                        ..
                    } = pattern
                    {
                        calls.insert(*assigned, arguments);
                    }
                }),
                Pattern::Iid { .. } => {}
            }
        }
        // The created bindings a binding's value depends on.
        let anchors = |binding: BindingId| {
            let mut found = BTreeSet::new();
            let mut pending = vec![binding];
            let mut seen = BTreeSet::new();
            while let Some(next) = pending.pop() {
                if !seen.insert(next) {
                    continue;
                }
                match self.origins.get(usize::from(next.get())) {
                    Some(Origin::Thing(_)) => {
                        found.insert(next);
                    }
                    Some(Origin::Field { owner, .. }) => pending.push(*owner),
                    Some(Origin::Site { .. } | Origin::Named) => {
                        if let Some(expr) = lets.get(&next) {
                            expr_bindings(&mut (*expr).clone(), &mut |read| pending.push(*read));
                        }
                    }
                    Some(Origin::Function(_)) => {
                        for argument in calls.get(&next).into_iter().flat_map(|a| a.iter()) {
                            if let QueryOperand::Binding { binding } = argument {
                                pending.push(*binding);
                            }
                        }
                    }
                    _ => {}
                }
            }
            found
        };
        let mut parent: BTreeMap<BindingId, BindingId> =
            roots.iter().map(|thing| (*thing, *thing)).collect();
        fn root(parent: &mut BTreeMap<BindingId, BindingId>, binding: BindingId) -> BindingId {
            let next = parent.get(&binding).copied().unwrap_or(binding);
            if next == binding {
                return binding;
            }
            let top = root(parent, next);
            parent.insert(binding, top);
            top
        }
        fn join(parent: &mut BTreeMap<BindingId, BindingId>, group: BTreeSet<BindingId>) {
            let group: Vec<_> = group
                .into_iter()
                .filter(|thing| parent.contains_key(thing))
                .collect();
            for other in group.iter().skip(1) {
                let (left, right) = (root(parent, group[0]), root(parent, *other));
                parent.insert(left, right);
            }
        }
        for pattern in &self.patterns {
            if let Pattern::Read(read) = pattern {
                for group in positive_groups(read, &anchors) {
                    join(&mut parent, group);
                }
            }
        }
        for stage in &self.stages {
            for group in write_groups(stage, &anchors) {
                join(&mut parent, group);
            }
        }
        for (left, right) in crosses {
            let mut group = anchors(*left);
            group.extend(anchors(*right));
            join(&mut parent, group);
        }
        let first = root(&mut parent, things[0]);
        if things
            .iter()
            .all(|thing| root(&mut parent, *thing) == first)
        {
            Ok(())
        } else {
            Err(invalid(
                ErrorCode::QUERY_PLAN_DISCONNECTED,
                "created bindings that no pattern connects need an explicit cross join",
            ))
        }
    }

    /// Order windows and break ties in authored step sorts: a window keeps an earlier
    /// step sort across a write. An unordered window is ordered by the
    /// IIDs of its selected things, then by the visible value columns of
    /// ordered types: a thing that owns several values gives rows that
    /// differ only there. A read plan has one run.
    fn order_window(&mut self, schema: &DeclaredSchema, step_sort: bool) {
        let mut runs = Vec::new();
        let mut start = 0;
        for (index, stage) in self.stages.iter().enumerate() {
            if stage.read_stage().is_none() {
                if start < index {
                    runs.push((start, index));
                }
                start = index + 1;
            } else if matches!(stage, Stage::Select { .. })
                && start < index
                && self.stages[start..index]
                    .iter()
                    .any(|s| matches!(s, Stage::Sort { .. }))
            {
                runs.push((start, index));
                start = index;
            }
        }
        if start < self.stages.len() {
            runs.push((start, self.stages.len()));
        }
        let end = self.stages.len();
        // Later runs first, so inserting a sort leaves earlier indices.
        for (start, stop) in runs.into_iter().rev() {
            self.order_run(start, stop, stop == end, schema, step_sort);
        }
    }

    fn order_run(
        &mut self,
        start: usize,
        stop: usize,
        last: bool,
        schema: &DeclaredSchema,
        step_sort: bool,
    ) {
        let Some(window) = self.stages[start..stop]
            .iter()
            .position(|stage| {
                matches!(stage, Stage::Offset { .. } | Stage::Limit { .. })
                    || step_sort && matches!(stage, Stage::Sort { terms } if !terms.is_empty())
            })
            .map(|offset| start + offset)
        else {
            return;
        };
        let explicit = matches!(self.stages[window], Stage::Sort { .. });
        // A sort since the last match or reduce orders the window, as the
        // truncation rule reads it: a run split at a select must not hide it.
        if !explicit && Stage::stream_is_sorted(&self.stages[..window]) {
            return;
        }
        // The things of the window's rows: the leading match's, or after a
        // reduce its group things and the things later matches declare,
        // less those a select or delete dropped. An optional thing's IID is
        // bound inside its `try`.
        let reduce = self.stages[..window]
            .iter()
            .rposition(|stage| matches!(stage, Stage::Reduce { .. }));
        let (mut things, optional) = match reduce {
            None => {
                let things = self.root_things();
                let mut optional = BTreeMap::new();
                for (position, pattern) in self.patterns.iter().enumerate() {
                    if let Pattern::Read(QueryPattern::Try { patterns }) = pattern {
                        for pattern in patterns {
                            if let QueryPattern::Isa { binding, .. } = pattern
                                && !things.contains(binding)
                            {
                                optional.insert(*binding, Place::Leading(position));
                            }
                        }
                    }
                }
                (things, optional)
            }
            Some(reduce) => self.things_after_reduce(reduce, window),
        };
        things.extend(optional.keys().copied());
        // The patterns that bind the window's values: the leading match's,
        // and those of the matches after the last reduce or in this run. An
        // authored sort keeps its keys; only a value a later match reads in
        // a `try` before the window, a multi-valued answer column, is added.
        let matched_from = reduce.map_or(start, |reduce| reduce + 1);
        let mut pool: Vec<&QueryPattern> = Vec::new();
        if reduce.is_none() && !explicit {
            pool.extend(self.patterns.iter().filter_map(|pattern| match pattern {
                Pattern::Read(pattern) => Some(pattern),
                _ => None,
            }));
        }
        for stage in &self.stages[matched_from..window] {
            if let Stage::Match { patterns } = stage {
                for pattern in patterns {
                    match pattern {
                        Pattern::Read(QueryPattern::Try { patterns }) => pool.extend(patterns),
                        Pattern::Read(pattern) if !explicit => pool.push(pattern),
                        _ => {}
                    }
                }
            }
        }
        let select = self.stages[..window]
            .iter()
            .rposition(|stage| matches!(stage, Stage::Select { .. }))
            .filter(|index| reduce.is_none_or(|reduce| *index > reduce));
        // Only the final run reads the plan's output columns.
        let output = if last { self.output.clone() } else { vec![] };
        let values = {
            let visible = match select.map(|index| &self.stages[index]) {
                Some(Stage::Select { bindings }) => bindings.clone(),
                _ => output.clone(),
            };
            let index = SchemaIndex::new(schema);
            let mut keys = Keys::new(self);
            let mut values: Vec<(String, BindingId)> = visible
                .into_iter()
                .filter(|binding| !things.contains(binding))
                .filter(|binding| {
                    // Only an ownership's value is known to be ordered;
                    // lets and function results are left out.
                    pool.iter().any(|pattern| match pattern {
                        QueryPattern::Has {
                            attribute,
                            attribute_id,
                            ..
                        }
                        | QueryPattern::HasType {
                            attribute,
                            attribute_id,
                            ..
                        } if attribute == binding => index
                            .attribute_domain(attribute_id)
                            .is_some_and(|domain| domain != ValueTypeTag::Duration),
                        _ => false,
                    })
                })
                .map(|binding| (keys.key(binding), binding))
                .collect();
            values.sort();
            values
        };
        let selected: Vec<BindingId> = match select.map(|index| &self.stages[index]) {
            Some(Stage::Select { bindings }) if reduce.is_none() => bindings
                .iter()
                .filter(|binding| things.contains(binding))
                .copied()
                .collect(),
            _ if output.iter().any(|binding| things.contains(binding)) => output
                .iter()
                .filter(|binding| things.contains(binding))
                .copied()
                .collect(),
            _ => things,
        };
        // Two output columns may be one binding: one tie-break orders it.
        let mut seen = BTreeSet::new();
        let selected: Vec<BindingId> = selected
            .into_iter()
            .filter(|thing| seen.insert(*thing))
            .collect();
        let mut declare_iid = |thing| {
            let iid = id(self.bindings.len());
            self.bindings.push(AssertionBinding::new(
                iid,
                QueryVariable::new("iid").expect("static variable"),
            ));
            self.origins.push(Origin::Site {
                binding: thing,
                field: "iid".into(),
            });
            (
                iid,
                Pattern::Let {
                    binding: iid,
                    expr: Expr::Iid { binding: thing },
                },
            )
        };
        let mut terms = Vec::new();
        // An authored IID key already breaks ties for its own thing.
        let mut authored_iids = BTreeSet::new();
        if let Stage::Sort { terms } = &self.stages[window] {
            let reads = self.patterns.iter().chain(
                self.stages[..window]
                    .iter()
                    .filter_map(|s| match s {
                        Stage::Match { patterns } => Some(patterns),
                        _ => None,
                    })
                    .flatten(),
            );
            for pattern in reads {
                if let Pattern::Read(pattern) = pattern {
                    walk(std::slice::from_ref(pattern), &mut |p| {
                        if let QueryPattern::Let {
                            binding,
                            expr: Expr::Iid { binding: owner },
                        } = p
                            && terms.iter().any(|term| term.binding() == *binding)
                        {
                            authored_iids.insert(*owner);
                        }
                    });
                }
            }
        }
        // After a reduce, the stage each IID is bound in, for the selects
        // after it; a required thing's joins the window's own match.
        let mut bound_at = Vec::new();
        let mut after = Vec::new();
        for thing in selected
            .into_iter()
            .filter(|thing| !authored_iids.contains(thing))
        {
            let existing = match reduce {
                None => self.patterns.iter().find_map(|pattern| match pattern {
                    Pattern::Let {
                        binding,
                        expr: Expr::Iid { binding: of },
                    } if *of == thing => Some(*binding),
                    _ => None,
                }),
                Some(_) => None,
            };
            let iid = existing.unwrap_or_else(|| {
                let (iid, pattern) = declare_iid(thing);
                let patterns = match optional.get(&thing) {
                    Some(Place::Leading(position)) => Some(&mut self.patterns[*position]),
                    Some(Place::Stage(stage, position)) => {
                        bound_at.push((iid, *stage));
                        match &mut self.stages[*stage] {
                            Stage::Match { patterns } => Some(&mut patterns[*position]),
                            _ => unreachable!("an optional thing's match"),
                        }
                    }
                    Some(Place::Own) => {
                        after.push(Pattern::Read(QueryPattern::Try {
                            patterns: vec![QueryPattern::Let {
                                binding: iid,
                                expr: Expr::Iid { binding: thing },
                            }],
                        }));
                        None
                    }
                    None if reduce.is_none() => {
                        self.patterns.push(pattern.clone());
                        None
                    }
                    None => {
                        after.push(pattern.clone());
                        None
                    }
                };
                if let Some(Pattern::Read(QueryPattern::Try { patterns })) = patterns {
                    patterns.push(QueryPattern::Let {
                        binding: iid,
                        expr: Expr::Iid { binding: thing },
                    });
                }
                iid
            });
            terms.push(OrderTerm::new(iid, OrderDirection::Ascending));
        }
        terms.extend(
            values
                .into_iter()
                .map(|(_, binding)| OrderTerm::new(binding, OrderDirection::Ascending)),
        );
        let mut window = window;
        if let Some(reduce) = reduce {
            // The last match after the reduce with no select before the
            // window binds the required things' IIDs; else a match of
            // their own right before the window.
            if !after.is_empty() {
                let last = (reduce + 1..window)
                    .rev()
                    .take_while(|index| !matches!(self.stages[*index], Stage::Select { .. }))
                    .find(|index| matches!(self.stages[*index], Stage::Match { .. }));
                match last.map(|index| &mut self.stages[index]) {
                    Some(Stage::Match { patterns }) => patterns.extend(after),
                    _ => {
                        self.stages.insert(window, Stage::Match { patterns: after });
                        window += 1;
                    }
                }
            }
            for (index, stage) in self.stages[..window].iter_mut().enumerate() {
                if let Stage::Select { bindings } = stage {
                    bindings.extend(
                        bound_at
                            .iter()
                            .filter(|(_, at)| *at < index)
                            .map(|(iid, _)| *iid),
                    );
                    bindings.sort();
                    bindings.dedup();
                }
            }
        } else {
            // The tie-break's lets sit in the leading match, so every select
            // before the window keeps them, not only one in this run.
            for stage in &mut self.stages[..window] {
                if let Stage::Select { bindings } = stage {
                    bindings.extend(terms.iter().map(OrderTerm::binding));
                    bindings.sort();
                    bindings.dedup();
                }
            }
        }
        // A created thing's IID is available after the write. Bind it before
        // selecting its owner so select, distinct and sort stay in one run.
        let mut late = Vec::new();
        if (explicit
            || self.stages[stop..]
                .iter()
                .all(|stage| matches!(stage, Stage::Fetch(_))))
            && let [prefix @ .., Stage::Select { bindings }, Stage::Distinct] =
                &mut self.stages[..window]
        {
            for stage in prefix {
                if let Stage::Put { things, .. } | Stage::Insert { things } = stage {
                    for thing in things {
                        if bindings.contains(&thing.binding) {
                            let (iid, pattern) = declare_iid(thing.binding);
                            bindings.push(iid);
                            late.push(pattern);
                            terms.push(OrderTerm::new(iid, OrderDirection::Ascending));
                        }
                    }
                }
            }
        }
        // A window right after an insert or put is ordered first by the
        // IIDs of the things it created, bound after it; so is a window
        // after writes with no matched thing to order it.
        if select.is_none() {
            let created_by = |stages: &[Stage]| -> Vec<BindingId> {
                stages
                    .iter()
                    .flat_map(|stage| match stage {
                        Stage::Put { things, .. } | Stage::Insert { things } => {
                            things.iter().map(|thing| thing.binding).collect()
                        }
                        _ => vec![],
                    })
                    .collect()
            };
            let mut created = created_by(&self.stages[start.saturating_sub(1)..start]);
            if created.is_empty() && terms.is_empty() {
                created = created_by(&self.stages[..window]);
            }
            let mut bound = Vec::new();
            let mut first = Vec::new();
            for thing in created {
                let (iid, pattern) = declare_iid(thing);
                bound.push(pattern);
                first.push(OrderTerm::new(iid, OrderDirection::Ascending));
            }
            if !bound.is_empty() {
                first.append(&mut terms);
                terms = first;
                self.stages.insert(window, Stage::Match { patterns: bound });
                window += 1;
            }
        }
        if terms.is_empty() {
            return;
        }
        if let Stage::Sort { terms: authored } = &mut self.stages[window] {
            terms.retain(|term| !authored.iter().any(|key| key.binding() == term.binding()));
            authored.extend(terms);
        } else {
            self.stages.insert(window, Stage::Sort { terms });
        }
        if !late.is_empty() {
            let before_select = window - 2;
            if let Some(Stage::Match { patterns }) = self.stages[..before_select].last_mut() {
                patterns.extend(late);
            } else {
                self.stages
                    .insert(before_select, Stage::Match { patterns: late });
            }
        }
    }

    /// Read `bind_value` cells back as the literals they carry.
    fn implicit_literals(&mut self) {
        if !self.implicit {
            return;
        }
        let values = self
            .rows
            .first()
            .map(|row| row.values().to_vec())
            .unwrap_or_default();
        let literal = |operand: &mut QueryOperand| {
            if let QueryOperand::Input { column } = operand
                && let Some(Some(value)) = values.get(usize::from(column.get()))
            {
                *operand = QueryOperand::Literal {
                    value: value.clone(),
                };
            }
        };
        for pattern in &mut self.patterns {
            operands(pattern, &mut |operand, _| literal(operand));
        }
        for stage in &mut self.stages {
            if let Stage::Match { patterns } = stage {
                for pattern in patterns {
                    operands(pattern, &mut |operand, _| literal(operand));
                }
            }
            stage_operands(stage, &mut |operand, _| literal(operand));
        }
        self.inputs.clear();
        self.rows.clear();
        self.implicit = false;
    }

    fn sort_patterns(&mut self) {
        let inputs: Vec<String> = self
            .inputs
            .iter()
            .map(|input| input.public_name().as_str().to_owned())
            .collect();
        let base = self.refined_keys(&inputs);
        let mut key = |request: &QueryOperandOrBinding| key_of(request, &base, None, &inputs);
        let keyed: Vec<(Pattern, String)> = std::mem::take(&mut self.patterns)
            .into_iter()
            .map(|pattern| match pattern {
                Pattern::Read(pattern) => {
                    let (pattern, text) = canonical_pattern(pattern, &mut key);
                    (Pattern::Read(pattern), text)
                }
                Pattern::Let { binding, expr } => {
                    let text = format!("{RANK_LET}let:{}", base[usize::from(binding.get())]);
                    (Pattern::Let { binding, expr }, text)
                }
                Pattern::Iid { binding, iid } => {
                    let text = format!("{RANK_IID}iid:{}:{iid}", base[usize::from(binding.get())]);
                    (Pattern::Iid { binding, iid }, text)
                }
            })
            .collect();
        self.patterns = order_definitions(keyed, definition)
            .into_iter()
            .map(|(pattern, _)| pattern)
            .collect();
    }

    /// Binding keys free of derived ids. Derived bindings that share a key
    /// are told apart by the patterns and lets that define or read them,
    /// repeated to a fixpoint. A class refinement cannot split is broken at its lowest id:
    /// canonical when its members are interchangeable (a renaming maps the
    /// plan onto itself and one member onto another). Ceiling: reads whose
    /// tied bindings refinement cannot split yet are not interchangeable
    /// (regular structures of equal fields) can still follow recording
    /// order.
    fn refined_keys(&self, inputs: &[String]) -> Vec<String> {
        let count = self.bindings.len();
        let mut keys = Keys::new(self);
        let initial: Vec<String> = (0..count).map(|n| keys.key(id(n))).collect();
        let derived: Vec<usize> = (0..count)
            .filter(|index| !matches!(self.origins[*index], Origin::Thing(_)))
            .collect();
        // The root patterns and lets that mention each binding. Its own
        // definition is one of them, so a `let` or call whose operands
        // split splits with them.
        let mut readers: Vec<Vec<usize>> = vec![Vec::new(); count];
        for (position, pattern) in self.patterns.iter().enumerate() {
            let mut read = BTreeSet::new();
            match pattern {
                Pattern::Read(pattern) => {
                    pattern_bindings(&mut pattern.clone(), &mut |binding| {
                        read.insert(usize::from(binding.get()));
                    });
                }
                Pattern::Let { binding, expr } => {
                    read.insert(usize::from(binding.get()));
                    expr_bindings(&mut expr.clone(), &mut |binding| {
                        read.insert(usize::from(binding.get()));
                    });
                }
                Pattern::Iid { .. } => {}
            }
            for index in read.into_iter().filter(|index| *index < count) {
                readers[index].push(position);
            }
        }
        let classes = |keys: &[String]| {
            derived
                .iter()
                .map(|index| keys[*index].as_str())
                .collect::<BTreeSet<_>>()
                .len()
        };
        let mut base = initial.clone();
        loop {
            let mut sizes = BTreeMap::<&str, usize>::new();
            for index in &derived {
                *sizes.entry(base[*index].as_str()).or_default() += 1;
            }
            let tied: Vec<usize> = derived
                .iter()
                .filter(|index| sizes[base[**index].as_str()] > 1)
                .copied()
                .collect();
            if tied.is_empty() {
                return base;
            }
            let mut signatures = base.clone();
            for &index in &tied {
                let mut key =
                    |request: &QueryOperandOrBinding| key_of(request, &base, Some(index), inputs);
                let mut signature: Vec<String> = readers[index]
                    .iter()
                    .map(|position| match &self.patterns[*position] {
                        Pattern::Read(pattern) => canonical_pattern(pattern.clone(), &mut key).1,
                        Pattern::Let { binding, expr } => format!(
                            "{RANK_LET}let:{}={}",
                            key(&QueryOperandOrBinding::Binding(*binding)),
                            expr_key(expr, &mut key)
                        ),
                        Pattern::Iid { .. } => String::new(),
                    })
                    .collect();
                signature.sort();
                signatures[index] = format!("{}|{}", base[index], signature.join(";"));
            }
            // A rank among the signatures keeps keys short; it depends only
            // on the signatures, never on ids.
            let order: Vec<&str> = derived
                .iter()
                .map(|index| signatures[*index].as_str())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let mut next = base.clone();
            for index in &derived {
                let rank = order
                    .binary_search(&signatures[*index].as_str())
                    .expect("every signature is ranked");
                next[*index] = format!("{}#{rank:05}", initial[*index]);
            }
            if classes(&next) == classes(&base) {
                let first = tied
                    .iter()
                    .copied()
                    .min_by(|left, right| base[*left].cmp(&base[*right]).then(left.cmp(right)))
                    .expect("a tied binding");
                next[first].push('!');
            }
            base = next;
        }
    }

    /// Give derived bindings the ids created bindings leave, in first
    /// occurrence order.
    fn renumber(&mut self) {
        let count = self.bindings.len();
        let mut slots: Vec<usize> = (0..count)
            .filter(|index| !matches!(self.origins[*index], Origin::Thing(_)))
            .collect();
        slots.reverse();
        let mut map: Vec<Option<usize>> = (0..count)
            .map(|index| matches!(self.origins[index], Origin::Thing(_)).then_some(index))
            .collect();
        let mut visit = |binding: &mut BindingId| {
            let index = usize::from(binding.get());
            if index < count && map[index].is_none() {
                map[index] = slots.pop();
            }
        };
        for pattern in &mut self.patterns.clone() {
            root_bindings(pattern, &mut visit);
        }
        for stage in &mut self.stages.clone() {
            stage_bindings(stage, &mut visit);
        }
        if let Some(document) = &mut self.fetch.clone() {
            document_bindings(document, &mut visit);
        }
        for binding in &mut self.output.clone() {
            visit(binding);
        }
        for entry in &mut map {
            if entry.is_none() {
                *entry = slots.pop();
            }
        }
        let map: Vec<usize> = map
            .into_iter()
            .map(|entry| entry.expect("every binding has a slot"))
            .collect();
        let mut apply = |binding: &mut BindingId| {
            if let Some(new) = map.get(usize::from(binding.get())) {
                *binding = id(*new);
            }
        };
        for pattern in &mut self.patterns {
            root_bindings(pattern, &mut apply);
        }
        for stage in &mut self.stages {
            stage_bindings(stage, &mut apply);
            // Binding sets stay strictly ascending under the new ids.
            if let Stage::Select { bindings }
            | Stage::Require { bindings }
            | Stage::Reduce {
                groups: bindings, ..
            } = stage
            {
                bindings.sort();
                bindings.dedup();
            }
        }
        if let Some(document) = &mut self.fetch {
            document_bindings(document, &mut apply);
        }
        self.output.iter_mut().for_each(&mut apply);
        let mut origins = vec![None; count];
        let mut bindings = vec![None; count];
        for (old, new) in map.iter().enumerate() {
            let mut origin = self.origins[old].clone();
            match &mut origin {
                Origin::Field { owner, .. } => apply(owner),
                Origin::Site { binding, .. } => apply(binding),
                Origin::Reduced {
                    input: Some(input), ..
                } => apply(input),
                _ => {}
            }
            origins[*new] = Some(origin);
            bindings[*new] = Some(AssertionBinding::new(
                id(*new),
                self.bindings[old].variable().clone(),
            ));
        }
        self.origins = origins.into_iter().map(Option::unwrap).collect();
        self.bindings = bindings.into_iter().map(Option::unwrap).collect();
    }

    /// Turn comparison and function-argument literals into parameters,
    /// and in a write plan every other literal too: `let` expressions and
    /// the values its stages write. A read plan's `let` literals stay in
    /// the text: read plan bytes keep their earlier form.
    fn parameters(&mut self) -> Vec<String> {
        let mut stems = Vec::new();
        if !self.inputs.is_empty() && self.rows.is_empty() {
            // A template binds its rows later; it keeps its literals.
            return stems;
        }
        let first = self.inputs.len();
        let mut values = Vec::new();
        let origins = self.origins.clone();
        let stem_of = |operand: &QueryOperand| -> String {
            let QueryOperand::Binding { binding } = operand else {
                return "value".into();
            };
            match origins.get(usize::from(binding.get())) {
                Some(Origin::Field { attribute, .. }) => attribute.clone(),
                Some(Origin::Site { field, .. }) => variable_stem(field),
                Some(Origin::Function(stem)) => stem.clone(),
                Some(Origin::Reduced { reducer, .. }) => reducer.spelling().to_owned(),
                _ => "value".into(),
            }
        };
        let writes = self.stages.iter().any(Stage::is_write);
        let mut parameter = |operand: &mut QueryOperand, stem: String| {
            let QueryOperand::Literal { value } = operand else {
                return;
            };
            let column =
                InputColumnId::new(u16::try_from(first + values.len()).unwrap_or(u16::MAX));
            stems.push(stem);
            values.push(value.clone());
            *operand = QueryOperand::Input { column };
        };
        let assignment_stem = |binding: BindingId| match origins.get(usize::from(binding.get())) {
            Some(Origin::Site { field, .. }) => variable_stem(field),
            Some(Origin::Named) => self.bindings[usize::from(binding.get())]
                .variable()
                .as_str()
                .to_owned(),
            _ => "value".into(),
        };
        // A reduce drops every plan input (TypeDB `REP44`), so a literal
        // after one stays inline.
        let reduced = self
            .stages
            .iter()
            .position(|stage| matches!(stage, Stage::Reduce { .. }))
            .unwrap_or(self.stages.len());
        let later = self.stages[..reduced]
            .iter_mut()
            .filter_map(|stage| match stage {
                Stage::Match { patterns } => Some(patterns),
                _ => None,
            })
            .flatten();
        for pattern in self.patterns.iter_mut().chain(later) {
            match pattern {
                Pattern::Read(pattern) => parameterize(
                    pattern,
                    &mut parameter,
                    &stem_of,
                    writes.then_some(&assignment_stem),
                ),
                Pattern::Let { binding, expr } if writes => {
                    let_parameters(expr, &assignment_stem(*binding), &stem_of, &mut parameter)
                }
                _ => {}
            }
        }
        if writes {
            for stage in &mut self.stages[..reduced] {
                stage_operands(stage, &mut parameter);
            }
        }
        if values.is_empty() {
            return stems;
        }
        for (offset, value) in values.iter().enumerate() {
            self.inputs.push(InputColumn::new(
                InputColumnId::new(u16::try_from(first + offset).unwrap_or(u16::MAX)),
                QueryVariable::new("value").expect("static variable"),
                value.value_type(),
                false,
            ));
        }
        if self.rows.is_empty() {
            self.rows.push(InputRow::new(vec![]));
        }
        for row in &mut self.rows {
            row.values.extend(values.iter().cloned().map(Some));
        }
        stems
    }

    /// Name every binding and parameter from labels, created bindings
    /// first, then derived bindings and parameters by id.
    fn names(&mut self, parameters: &[String]) -> Result<(), Diagnostic> {
        let first = self.inputs.len() - parameters.len();
        let mut used: BTreeSet<String> = self.inputs[..first]
            .iter()
            .map(|input| input.public_name().as_str().to_owned())
            .collect();
        for (binding, origin) in self.bindings.iter().zip(&self.origins) {
            if matches!(origin, Origin::Named) {
                used.insert(binding.variable().as_str().to_owned());
            }
        }
        let mut names: Vec<Option<String>> = vec![None; self.bindings.len()];
        for (index, origin) in self.origins.iter().enumerate() {
            if matches!(origin, Origin::Named) {
                names[index] = Some(self.bindings[index].variable().as_str().to_owned());
            }
        }
        let things: Vec<usize> = (0..self.bindings.len())
            .filter(|index| matches!(self.origins[*index], Origin::Thing(_)))
            .collect();
        let rest: Vec<usize> = (0..self.bindings.len())
            .filter(|index| !matches!(self.origins[*index], Origin::Thing(_)))
            .collect();
        for index in things.into_iter().chain(rest) {
            name(index, &self.origins, &mut names, &mut used);
        }
        for (index, binding) in self.bindings.iter_mut().enumerate() {
            let name = names[index].take().expect("every binding is named");
            *binding = AssertionBinding::new(binding.id(), QueryVariable::new(name)?);
        }
        for (offset, stem) in parameters.iter().enumerate() {
            let input = &mut self.inputs[first + offset];
            *input = InputColumn::new(
                input.id(),
                QueryVariable::new(derive(stem, &mut used))?,
                input.value_type(),
                false,
            );
        }
        Ok(())
    }

    /// Put the plan in its canonical form.
    pub(super) fn canonical(
        mut self,
        crosses: &BTreeSet<(BindingId, BindingId)>,
        schema: &DeclaredSchema,
        step_sort: bool,
    ) -> Result<Self, Diagnostic> {
        self.connected(crosses, schema)?;
        self.order_window(schema, step_sort);
        self.implicit_literals();
        self.sort_patterns();
        self.renumber();
        let parameters = self.parameters();
        self.names(&parameters)?;
        Ok(self)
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

/// Parameterize a `let` expression's literals. A literal beside a
/// binding in arithmetic is named after that binding (`stock - 1` gives
/// `$stock`); any other is named after the `let` itself.
fn let_parameters(
    expr: &mut Expr,
    stem: &str,
    stem_of: &dyn Fn(&QueryOperand) -> String,
    f: &mut dyn FnMut(&mut QueryOperand, String),
) {
    match expr {
        Expr::Operand(operand) => f(operand, stem.to_owned()),
        Expr::Arith { lhs, rhs, .. } => {
            let beside = |other: &Expr| match other {
                Expr::Operand(operand @ QueryOperand::Binding { .. }) => stem_of(operand),
                _ => stem.to_owned(),
            };
            let (left_stem, right_stem) = (beside(rhs), beside(lhs));
            let_parameters(lhs, &left_stem, stem_of, f);
            let_parameters(rhs, &right_stem, stem_of, f);
        }
        Expr::Call { args, .. } => {
            for arg in args {
                let_parameters(arg, stem, stem_of, f);
            }
        }
        Expr::Iid { .. } => {}
    }
}

/// The key text of a `let` expression.
fn expr_key(expr: &Expr, key: &mut dyn FnMut(&QueryOperandOrBinding) -> String) -> String {
    match expr {
        Expr::Operand(operand) => key(&QueryOperandOrBinding::Operand(operand.clone())),
        Expr::Iid { binding } => format!("iid({})", key(&QueryOperandOrBinding::Binding(*binding))),
        Expr::Arith { op, lhs, rhs } => {
            format!("({}{}{})", expr_key(lhs, key), json(op), expr_key(rhs, key))
        }
        Expr::Call { func, args } => {
            let args: Vec<_> = args.iter().map(|arg| expr_key(arg, key)).collect();
            format!("{}({})", json(func), args.join(","))
        }
    }
}

fn derive(stem: &str, used: &mut BTreeSet<String>) -> String {
    let mut stem = stem.to_owned();
    stem.truncate(MAX_OUTPUT_NAME_BYTES - 8);
    let name = if used.contains(&stem) {
        (2..)
            .map(|n| format!("{stem}_{n}"))
            .find(|name| !used.contains(name))
            .expect("an unused suffix exists")
    } else {
        stem
    };
    used.insert(name.clone());
    name
}

fn name(
    index: usize,
    origins: &[Origin],
    names: &mut Vec<Option<String>>,
    used: &mut BTreeSet<String>,
) -> String {
    if let Some(name) = &names[index] {
        return name.clone();
    }
    // Mark before recursing so a malformed self-reference terminates.
    names[index] = Some(format!("v{index}"));
    let of = |binding: BindingId, names: &mut Vec<Option<String>>, used: &mut BTreeSet<String>| {
        let other = usize::from(binding.get());
        if other < origins.len() {
            name(other, origins, names, used)
        } else {
            "v".to_owned()
        }
    };
    let stem = match &origins[index] {
        Origin::Thing(stem) | Origin::Function(stem) => stem.clone(),
        Origin::Field { owner, attribute } => {
            format!("{}_{attribute}", of(*owner, names, used))
        }
        Origin::Site { binding, field } => {
            format!("{}_{}", of(*binding, names, used), variable_stem(field))
        }
        Origin::Reduced { reducer, input } => match input {
            Some(input) => format!("{}_{}", reducer.spelling(), of(*input, names, used)),
            None => reducer.spelling().to_owned(),
        },
        Origin::Named => unreachable!("named bindings are named first"),
    };
    let name = derive(&stem, used);
    names[index] = Some(name.clone());
    name
}

/// Visit every operand of a read pattern; the stem names a parameter that
/// replaces a literal.
fn parameterize(
    pattern: &mut QueryPattern,
    f: &mut dyn FnMut(&mut QueryOperand, String),
    stem_of: &dyn Fn(&QueryOperand) -> String,
    assignment_stem: Option<&dyn Fn(BindingId) -> String>,
) {
    match pattern {
        QueryPattern::Let { binding, expr } => {
            if let Some(stem) = assignment_stem {
                let_parameters(expr, &stem(*binding), stem_of, f);
            }
        }
        QueryPattern::Value { left, right, .. } => {
            let left_stem = stem_of(right);
            let right_stem = stem_of(left);
            f(left, left_stem);
            f(right, right_stem);
        }
        QueryPattern::FunctionCall {
            arguments,
            function,
            ..
        } => {
            let stem = format!("{}_arg", variable_stem(function_label(function)));
            for argument in arguments {
                f(argument, stem.clone());
            }
        }
        QueryPattern::Or { branches } => {
            for pattern in branches.iter_mut().flatten() {
                parameterize(pattern, f, stem_of, assignment_stem);
            }
        }
        QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
            for pattern in patterns {
                parameterize(pattern, f, stem_of, assignment_stem);
            }
        }
        _ => {}
    }
}

fn function_label(function: &FunctionId) -> &str {
    function.label().as_str()
}

/// Visit every operand of a root pattern, `let` expressions included.
fn operands(pattern: &mut Pattern, f: &mut dyn FnMut(&mut QueryOperand, ())) {
    fn query(pattern: &mut QueryPattern, f: &mut dyn FnMut(&mut QueryOperand, ())) {
        match pattern {
            QueryPattern::Let { expr: value, .. } => expr(value, f),
            QueryPattern::Iid { iid, .. } => f(iid, ()),
            QueryPattern::Value { left, right, .. } => {
                f(left, ());
                f(right, ());
            }
            QueryPattern::FunctionCall { arguments, .. } => {
                for argument in arguments {
                    f(argument, ());
                }
            }
            QueryPattern::Or { branches } => {
                for pattern in branches.iter_mut().flatten() {
                    query(pattern, f);
                }
            }
            QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
                for pattern in patterns {
                    query(pattern, f);
                }
            }
            _ => {}
        }
    }
    fn expr(value: &mut Expr, f: &mut dyn FnMut(&mut QueryOperand, ())) {
        match value {
            Expr::Operand(operand) => f(operand, ()),
            Expr::Arith { lhs, rhs, .. } => {
                expr(lhs, f);
                expr(rhs, f);
            }
            Expr::Call { args, .. } => {
                for arg in args {
                    expr(arg, f);
                }
            }
            Expr::Iid { .. } => {}
        }
    }
    match pattern {
        Pattern::Read(pattern) => query(pattern, f),
        Pattern::Let { expr: value, .. } => expr(value, f),
        Pattern::Iid { .. } => {}
    }
}

/// Lowercase a label into a variable spelling: other characters become
/// `_`, and a leading non-letter gains a `v` prefix.
pub(super) fn variable_stem(label: &str) -> String {
    let mut stem: String = label
        .chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '_' => c,
            'A'..='Z' => c.to_ascii_lowercase(),
            _ => '_',
        })
        .collect();
    if !stem.starts_with(|c: char| c.is_ascii_lowercase()) {
        stem.insert(0, 'v');
    }
    stem
}
