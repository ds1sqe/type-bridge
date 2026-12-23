//! Incremental construction of one `query-plan/v3` program.
//!
//! The builder is the one rule set every SDK builder calls, so the same
//! program gives the same canonical bytes in every language:
//!
//! - Binding identities are dense and follow creation order.
//! - `exact`, `subtypes`, `field`, `links`, `compare` and `let_` add to the
//!   plan's single leading `match`, in call order. `not`, `optional` and
//!   `or` open a nested conjunction that later patterns join until `end`;
//!   an assignment in `optional` stays in its body.
//!   After [`PlanBuilder::rematch`] they join a match stage after the
//!   stages so far instead; a read keeps that stage's patterns in call
//!   order.
//! - Write and read-stage calls (`select`, `distinct`, `reduce`, `sort`,
//!   `limit`, ...) append to one stage list in call order. Consecutive
//!   calls of the same write kind (`update`, `insert`, `put`, `delete`)
//!   share one stage. Plan validation decides which orders are valid.
//! - Derived variable names come from labels (`item`, `item_stock`), with
//!   `_2`, `_3`, ... appended on collision. Explicit names (`input`, `let_`)
//!   must be fresh.
//! - A read plan (one without write stages) is built in its canonical form:
//!   conjunctions are canonicalized and alternatives keep their order.
//!   Comparison and function literals travel as parameters. A window
//!   without a sort is ordered by IID. A count or exists counts the rows
//!   that reach it: the canonical form adds no stage. Bindings created by `exact` and `subtypes` and explicit
//!   input columns keep their ids. See the `canonical` module.
//!
//! Every method is infallible; the first invalid call is kept and returned
//! by [`PlanBuilder::build`], which also runs full plan validation.

use super::*;
use crate::error_code::ErrorCode;
use crate::id::FunctionId;
use crate::limits::MAX_OUTPUT_NAME_BYTES;
use crate::value::CanonicalString;
use canonical::{Origin, ReadPlan, variable_stem};
use std::sync::Arc;

#[path = "query_plan_canonical.rs"]
mod canonical;

/// How a step's answer reads a value: a group key is bound with `has`,
/// any other value in a `try`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldRead {
    GroupKey,
    ReducerInput,
    Value,
}

/// The binding and field receiving a caller value. Use `"key"` for a
/// positional key match, or the attribute label for comparisons and writes.
#[derive(Clone, Debug)]
pub struct Site {
    /// The matched or created thing receiving the value.
    pub binding: BindingId,
    /// Attribute label, or `key` for a positional key match.
    pub field: String,
}

impl Site {
    /// Identify the binding and attribute from which an input name is derived.
    #[must_use]
    pub fn new(binding: BindingId, field: impl Into<String>) -> Self {
        Self {
            binding,
            field: field.into(),
        }
    }
}

/// One selected terminal over an immutable recording.
#[derive(Clone, Copy, Debug)]
pub enum BuildSelection<'a> {
    /// Preserve terminals explicitly recorded through the raw builder.
    Recorded,
    /// Default generated result: count reads and keep matched writes.
    Matched,
    /// Count the matched read rows.
    Count,
    /// Test whether any read row matches.
    Exists,
    /// Project existing bindings in order.
    Rows(&'a [BindingId]),
    /// Hold one model fetch, including the existing deletion-snapshot rules.
    Model(&'a ThingDocument),
}

#[cfg(test)]
std::thread_local! { static BUILDER_CLONES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
#[cfg(test)]
#[derive(Debug, Default)]
struct CloneProbe;
#[cfg(test)]
impl Clone for CloneProbe {
    fn clone(&self) -> Self {
        BUILDER_CLONES.with(|count| count.set(count.get() + 1));
        Self
    }
}

/// One program under construction. See the module documentation for the
/// identity and naming rules.
#[derive(Clone, Debug, Default)]
pub struct PlanBuilder {
    #[cfg(test)]
    _clone_probe: CloneProbe,
    limits: QueryLimits,
    /// The sorts a tie-break completes, by stage.
    tie_breaks: BTreeSet<usize>,
    // Two row variables can read the same ownership independently. The
    // flag says whether the owner's subtypes may own the field.
    step_fields: BTreeSet<(OwnsFactId, bool)>,
    step_condition_count: usize,
    // Positions of step answer reads, before canonicalization.
    step_reads: Vec<(Option<usize>, usize)>,
    // The match that reads a step's answer columns after its window.
    step_answer: Option<usize>,
    bindings: Vec<AssertionBinding>,
    origins: Vec<Origin>,
    types: BTreeMap<BindingId, TypeId>,
    /// Bindings created by [`Self::subtypes`].
    subtyped: BTreeSet<BindingId>,
    field_values: BTreeMap<(BindingId, AttributeId), BindingId>,
    names: BTreeSet<String>,
    inputs: Vec<InputColumn>,
    rows: Vec<InputRow>,
    implicit_inputs: bool,
    bulk_inputs: bool,
    bulk_model: Option<(BindingId, Arc<Vec<BulkRows>>)>,
    /// A rows write recorded row by row, each a single write with the
    /// thing it creates ([`Self::bind_statement_rows`]).
    statement_rows: Option<Arc<[(PlanBuilder, BindingId)]>>,
    patterns: Vec<Pattern>,
    crosses: BTreeSet<(BindingId, BindingId)>,
    scopes: Vec<Scope>,
    stages: Vec<Stage>,
    /// The stage index of the match `rematch` opened, which later
    /// patterns join instead of the leading match.
    rematch: Option<usize>,
    output: Vec<BindingId>,
    read: Option<Operation>,
    returning_called: bool,
    fetch: Option<(usize, ThingDocument)>,
    error: Option<Diagnostic>,
}

/// A nested conjunction still open for patterns.
#[derive(Clone, Copy, Debug)]
enum ScopeKind {
    Not,
    Try,
    Or,
}

#[derive(Clone, Debug)]
struct Scope {
    kind: ScopeKind,
    patterns: Vec<QueryPattern>,
    /// Finished branches of an `or`; `patterns` holds the open one.
    branches: Vec<Vec<QueryPattern>>,
    /// `field_value` bindings first read in this scope (or branch).
    fields: BTreeMap<(BindingId, AttributeId), BindingId>,
}

fn builder_error(code: ErrorCode, message: &'static str) -> Diagnostic {
    invalid(code, message)
}

impl PlanBuilder {
    /// An empty program.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record with one explicit query policy, shared by binding and validation.
    #[must_use]
    pub fn with_limits(limits: QueryLimits) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    /// The policy selected when this recording was created.
    #[must_use]
    pub const fn limits(&self) -> QueryLimits {
        self.limits
    }

    /// Whether a boundary handle names a binding allocated by this recording.
    #[must_use]
    pub fn contains_binding(&self, binding: BindingId) -> bool {
        self.bindings
            .get(usize::from(binding.get()))
            .is_some_and(|known| known.id() == binding)
    }

    fn fail(&mut self, error: Diagnostic) {
        self.error.get_or_insert(error);
    }

    fn placeholder() -> BindingId {
        BindingId::new(0).expect("zero is a valid binding")
    }

    fn derived_name(&self, stem: &str) -> String {
        let mut stem = stem.to_owned();
        stem.truncate(MAX_OUTPUT_NAME_BYTES - 8);
        if !self.names.contains(&stem) {
            return stem;
        }
        (2..)
            .map(|n| format!("{stem}_{n}"))
            .find(|name| !self.names.contains(name))
            .expect("an unused suffix exists")
    }

    /// Declare a binding named from `stem`.
    fn fresh(&mut self, stem: &str, origin: Origin) -> BindingId {
        let name = self.derived_name(stem);
        self.declare(name, origin)
    }

    fn push_read(&mut self, pattern: QueryPattern) {
        match self.scopes.last_mut() {
            Some(scope) => scope.patterns.push(pattern),
            None => self.push_root(pattern.into()),
        }
    }

    /// Add an unnested pattern to the open match stage.
    fn push_root(&mut self, pattern: Pattern) {
        match self.rematch.and_then(|index| self.stages.get_mut(index)) {
            Some(Stage::Match { patterns }) => patterns.push(pattern),
            _ => self.patterns.push(pattern),
        }
    }

    fn declare(&mut self, name: String, origin: Origin) -> BindingId {
        if self.bindings.len() >= self.limits.structural.bindings {
            self.fail(Diagnostic::new(
                crate::error_code::ErrorCode::QUERY_PLAN_BINDING_LIMIT,
                "the plan declares more bindings than its configured ceiling",
            ));
            return Self::placeholder();
        }
        let id = u16::try_from(self.bindings.len())
            .map_err(|_| ())
            .and_then(|n| BindingId::new(n).map_err(|_| ()));
        let variable = QueryVariable::new(name.clone());
        match (id, variable) {
            (Ok(id), Ok(variable)) if !self.names.contains(&name) => {
                self.names.insert(name);
                self.bindings.push(AssertionBinding::new(id, variable));
                self.origins.push(origin);
                id
            }
            (Err(()), _) => {
                self.fail(Diagnostic::new(
                    crate::error_code::ErrorCode::QUERY_PLAN_BINDING_LIMIT,
                    "the plan declares more bindings than the canonical ceiling",
                ));
                Self::placeholder()
            }
            (_, Err(error)) => {
                self.fail(error);
                Self::placeholder()
            }
            _ => {
                self.fail(builder_error(
                    ErrorCode::QUERY_PLAN_BUILDER_DUPLICATE_NAME,
                    "a binding or input with this name already exists",
                ));
                Self::placeholder()
            }
        }
    }

    fn thing(&mut self, type_id: TypeId, include_subtypes: bool) -> BindingId {
        let stem = variable_stem(type_id.label().as_str());
        let binding = self.fresh(&stem, Origin::Thing(stem.clone()));
        self.types.insert(binding, type_id.clone());
        if include_subtypes {
            self.subtyped.insert(binding);
        }
        self.isa(binding, type_id, include_subtypes);
        binding
    }

    /// The variable `binding` is named by, as a diagnostic names it.
    pub(crate) fn variable_name(&self, binding: BindingId) -> Option<&str> {
        self.bindings
            .get(usize::from(binding.get()))
            .map(|binding| binding.variable().as_str())
    }

    /// Match things of exactly `type_id`.
    pub fn exact(&mut self, type_id: TypeId) -> BindingId {
        self.thing(type_id, false)
    }

    /// Match things of `type_id` or any subtype.
    pub fn subtypes(&mut self, type_id: TypeId) -> BindingId {
        self.thing(type_id, true)
    }

    /// Constrain an existing binding to `type_id`, or to it or a subtype.
    pub fn isa(
        &mut self,
        binding: BindingId,
        type_id: TypeId,
        include_subtypes: bool,
    ) -> &mut Self {
        self.push_read(QueryPattern::Isa {
            binding,
            include_subtypes,
            type_id,
        });
        self
    }

    /// Restrict a matched thing to a canonical provider IID.
    pub fn by_iid(&mut self, binding: BindingId, iid: &str) -> &mut Self {
        if self.scopes.is_empty() {
            self.push_root(Pattern::Iid {
                binding,
                iid: iid.to_owned(),
            });
        } else {
            match CanonicalString::new(iid) {
                Ok(iid) => self.push_read(QueryPattern::Iid {
                    binding,
                    iid: QueryOperand::Literal {
                        value: CanonicalValue::String(iid),
                    },
                }),
                Err(error) => self.fail(error),
            }
        }
        self
    }

    /// Restrict a matched thing to an IID supplied by one invocation column.
    /// The column can be authored as a staged result reference at finalization.
    pub fn by_iid_input(&mut self, binding: BindingId, column: InputColumnId) -> &mut Self {
        self.push_read(QueryPattern::Iid {
            binding,
            iid: QueryOperand::Input { column },
        });
        self
    }

    /// Bind the value of `owner`'s `attribute` ownership. Owners without
    /// that ownership do not match.
    pub fn field(&mut self, owner: BindingId, attribute: AttributeId) -> BindingId {
        self.field_pattern(owner, attribute, None)
    }

    /// Bind an ownership with an explicit `isa` or `isa!` attribute type mode.
    pub fn field_with_mode(
        &mut self,
        owner: BindingId,
        attribute: AttributeId,
        mode: TypeMatchMode,
    ) -> BindingId {
        self.field_pattern(owner, attribute, Some(mode))
    }

    fn field_pattern(
        &mut self,
        owner: BindingId,
        attribute: AttributeId,
        mode: Option<TypeMatchMode>,
    ) -> BindingId {
        let value = self.field_binding(owner, &attribute);
        let pattern = match mode {
            None => QueryPattern::Has {
                attribute: value,
                attribute_id: attribute,
                owner,
            },
            Some(mode) => QueryPattern::HasType {
                attribute: value,
                attribute_id: attribute,
                owner,
                mode,
            },
        };
        self.push_read(pattern);
        value
    }

    fn field_binding(&mut self, owner: BindingId, attribute: &AttributeId) -> BindingId {
        let owner_name = self
            .bindings
            .get(usize::from(owner.get()))
            .map_or_else(|| "v".to_owned(), |b| b.variable().as_str().to_owned());
        let attribute_stem = variable_stem(attribute.label().as_str());
        self.fresh(
            &format!("{owner_name}_{attribute_stem}"),
            Origin::Field {
                owner,
                attribute: attribute_stem,
            },
        )
    }

    /// Bind a generated handle's field on first use, reusing that binding on
    /// later accesses. Explicit [`Self::field`] calls remain independent.
    /// A first use inside a nested pattern (or one `or` branch) is reused
    /// only inside it.
    pub fn field_value(&mut self, owner: BindingId, attribute: AttributeId) -> BindingId {
        let key = (owner, attribute);
        let known = self
            .scopes
            .iter()
            .rev()
            .find_map(|scope| scope.fields.get(&key))
            .or_else(|| self.field_values.get(&key));
        if let Some(value) = known {
            return *value;
        }
        let value = self.field(owner, key.1.clone());
        match self.scopes.last_mut() {
            Some(scope) => scope.fields.insert(key, value),
            None => self.field_values.insert(key, value),
        };
        value
    }

    /// Require `relation` to link `player` in `role`. The relation must be
    /// a binding from [`Self::exact`] or [`Self::subtypes`]; a subtypes
    /// binding also matches through its subtypes.
    pub fn links(&mut self, relation: BindingId, role: RoleId, player: BindingId) -> &mut Self {
        let Some(relation_id) = self.types.get(&relation).cloned() else {
            self.fail(builder_error(
                ErrorCode::QUERY_PLAN_BUILDER_UNTYPED_RELATION,
                "links requires a matched relation binding",
            ));
            return self;
        };
        self.push_read(QueryPattern::Links {
            include_subtypes: self.subtyped.contains(&relation),
            players: vec![AssertionRolePlayer::new(role, player)],
            relation,
            relation_id,
        });
        self
    }

    /// Require `relation`, read as exactly a `relation_id`, to link `player`
    /// in `role`; one branch per concrete type matches a subtyped relation.
    pub fn links_as(
        &mut self,
        relation: BindingId,
        relation_id: TypeId,
        role: RoleId,
        player: BindingId,
    ) -> &mut Self {
        self.push_read(QueryPattern::Links {
            include_subtypes: false,
            players: vec![AssertionRolePlayer::new(role, player)],
            relation,
            relation_id,
        });
        self
    }

    /// Require `target` to be reachable from `source` in `depth` hops, each
    /// one `relation` from its `role_from` player to its `role_to` player.
    pub fn reachable(
        &mut self,
        source: BindingId,
        target: BindingId,
        relation: TypeId,
        role_from: RoleId,
        role_to: RoleId,
        depth: std::ops::RangeInclusive<u8>,
    ) -> &mut Self {
        self.push_read(QueryPattern::Reachable {
            min_depth: *depth.start(),
            max_depth: *depth.end(),
            relation,
            role_from,
            role_to,
            source,
            target,
        });
        self
    }

    /// Say that a read pairs the things `left` and `right` although no
    /// pattern relates them: every combination of their matches is a row,
    /// as TypeDB answers it either way. It is not part of the plan bytes;
    /// it silences `lint_disconnected` for the pair.
    pub fn cross(&mut self, left: BindingId, right: BindingId) -> &mut Self {
        let known = |binding: BindingId| usize::from(binding.get()) < self.bindings.len();
        if known(left) && known(right) {
            self.crosses.insert((left.min(right), left.max(right)));
        } else {
            self.fail(builder_error(
                ErrorCode::PLAN_BUILDER_UNKNOWN_SITE,
                "a cross join must name existing bindings",
            ));
        }
        self
    }

    /// The pairs [`Self::cross`] named, smaller binding first. A created
    /// thing keeps its binding in the built plan, so the pairs name the
    /// plan's things.
    #[must_use]
    pub const fn crosses(&self) -> &BTreeSet<(BindingId, BindingId)> {
        &self.crosses
    }

    /// Bind the scalar result of the schema function `function` called with
    /// `arguments`.
    pub fn function_call(
        &mut self,
        function: FunctionId,
        arguments: Vec<QueryOperand>,
    ) -> BindingId {
        let stem = variable_stem(function.label().as_str());
        let assigned = self.fresh(&stem, Origin::Function(stem.clone()));
        self.push_read(QueryPattern::FunctionCall {
            arguments,
            assigned,
            function,
        });
        assigned
    }

    /// Require `left comparator right`.
    pub fn compare(
        &mut self,
        left: QueryOperand,
        comparator: ValueComparator,
        right: QueryOperand,
    ) -> &mut Self {
        self.push_read(QueryPattern::Value {
            comparator,
            left,
            right,
        });
        self
    }

    fn open(&mut self, kind: ScopeKind) -> &mut Self {
        self.scopes.push(Scope {
            kind,
            patterns: vec![],
            branches: vec![],
            fields: BTreeMap::new(),
        });
        self
    }

    /// Open a negated conjunction; later patterns join it until [`Self::end`].
    pub fn not(&mut self) -> &mut Self {
        self.open(ScopeKind::Not)
    }

    /// Open an optional conjunction (TypeQL `try`): rows keep matching when
    /// it does not, and its own bindings are then absent. Closed by
    /// [`Self::end`].
    pub fn optional(&mut self) -> &mut Self {
        self.open(ScopeKind::Try)
    }

    /// Open a disjunction whose first branch starts here. Start each later
    /// branch with [`Self::or_branch`]; close it with [`Self::end`].
    pub fn or(&mut self) -> &mut Self {
        self.open(ScopeKind::Or)
    }

    /// Start the next branch of the innermost open [`Self::or`].
    pub fn or_branch(&mut self) -> &mut Self {
        match self.scopes.last_mut() {
            Some(scope) if matches!(scope.kind, ScopeKind::Or) => {
                let branch = std::mem::take(&mut scope.patterns);
                scope.branches.push(branch);
                scope.fields.clear();
            }
            _ => self.fail(builder_error(
                ErrorCode::QUERY_PLAN_BUILDER_SCOPE,
                "or_branch requires an open or",
            )),
        }
        self
    }

    /// Close the innermost open `not`, `optional` or `or`.
    pub fn end(&mut self) -> &mut Self {
        let Some(Scope {
            kind,
            patterns,
            mut branches,
            ..
        }) = self.scopes.pop()
        else {
            self.fail(builder_error(
                ErrorCode::QUERY_PLAN_BUILDER_SCOPE,
                "end requires an open nested pattern",
            ));
            return self;
        };
        match kind {
            ScopeKind::Not => self.push_read(QueryPattern::Not { patterns }),
            ScopeKind::Try => self.push_read(QueryPattern::Try { patterns }),
            ScopeKind::Or => {
                branches.push(patterns);
                self.push_read(QueryPattern::Or { branches });
            }
        }
        self
    }

    /// Declare a typed input column named `name`; rows supply its values.
    pub fn input(&mut self, name: &str, value_type: ValueTypeTag, optional: bool) -> InputColumnId {
        if self.implicit_inputs {
            self.mixed_inputs();
            return InputColumnId::new(0);
        }
        self.input_column(name, value_type, optional)
    }

    /// Declared columns, for bindings that marshal sparse input cells.
    #[must_use]
    pub fn input_columns(&self) -> &[InputColumn] {
        &self.inputs
    }

    fn input_column(
        &mut self,
        name: &str,
        value_type: ValueTypeTag,
        optional: bool,
    ) -> InputColumnId {
        let column = InputColumnId::new(u16::try_from(self.inputs.len()).unwrap_or(u16::MAX));
        match QueryVariable::new(name) {
            Ok(_) if self.names.contains(name) => self.fail(builder_error(
                ErrorCode::QUERY_PLAN_BUILDER_DUPLICATE_NAME,
                "a binding or input with this name already exists",
            )),
            Ok(variable) => {
                self.names.insert(name.to_owned());
                self.inputs
                    .push(InputColumn::new(column, variable, value_type, optional));
            }
            Err(error) => self.fail(error),
        }
        column
    }

    fn mixed_inputs(&mut self) {
        self.fail(builder_error(
            ErrorCode::PLAN_BUILDER_MIXED_INPUTS,
            "explicit, implicit scalar and bulk input forms cannot be combined",
        ));
    }

    fn site_name(&mut self, site: &Site) -> Option<String> {
        let Some(binding) = self.bindings.get(usize::from(site.binding.get())) else {
            self.fail(builder_error(
                ErrorCode::PLAN_BUILDER_UNKNOWN_SITE,
                "an implicit input site must name an existing binding",
            ));
            return None;
        };
        Some(self.derived_name(&format!(
            "{}_{}",
            binding.variable().as_str(),
            variable_stem(&site.field)
        )))
    }

    /// Bind a caller value as a required typed input and return its operand.
    /// Names derive from `{binding variable}_{field}`, with collision suffixes.
    /// Explicit `input`/`row` calls cannot be mixed with implicit values.
    pub fn bind_value(&mut self, site: Site, value: CanonicalValue) -> QueryOperand {
        if self.bulk_inputs
            || (!self.implicit_inputs && (!self.inputs.is_empty() || !self.rows.is_empty()))
        {
            self.mixed_inputs();
            return QueryOperand::Input {
                column: InputColumnId::new(0),
            };
        }
        let Some(name) = self.site_name(&site) else {
            return QueryOperand::Input {
                column: InputColumnId::new(0),
            };
        };
        let column = self.input_column(&name, value.value_type(), false);
        self.implicit_inputs = true;
        if self.rows.is_empty() {
            self.rows.push(InputRow::new(vec![]));
        }
        self.rows[0].values.push(Some(value));
        QueryOperand::Input { column }
    }

    /// Bind a bulk input table, with one required typed column per site.
    /// A builder accepts one bulk table, without explicit inputs or scalar
    /// `bind_value` calls. Row arity and value types are validated at build.
    pub fn bind_rows(
        &mut self,
        columns: Vec<(Site, ValueTypeTag)>,
        rows: Vec<Vec<CanonicalValue>>,
    ) -> Vec<QueryOperand> {
        if self.implicit_inputs || !self.inputs.is_empty() || !self.rows.is_empty() {
            self.mixed_inputs();
            return vec![];
        }
        if rows.iter().any(|row| row.len() != columns.len()) {
            self.fail(builder_error(
                ErrorCode::PLAN_BUILDER_ROW_ARITY,
                "every bulk input row must have one value per column",
            ));
            return vec![];
        }
        let mut operands = Vec::with_capacity(columns.len());
        for (site, value_type) in columns {
            let Some(name) = self.site_name(&site) else {
                return vec![];
            };
            operands.push(QueryOperand::Input {
                column: self.input_column(&name, value_type, false),
            });
        }
        self.rows = rows
            .into_iter()
            .map(|row| InputRow::new(row.into_iter().map(Some).collect()))
            .collect();
        self.implicit_inputs = true;
        self.bulk_inputs = true;
        operands
    }

    /// Record a scalar entity bulk write, in runs of rows with the same present
    /// fields.
    /// Finalize with [`Self::build_plans`] so limits can split the groups.
    pub fn bind_model_rows(
        &mut self,
        thing: BindingId,
        rows: Vec<Vec<(OwnsFactId, CanonicalValue)>>,
    ) -> &mut Self {
        if self.implicit_inputs || !self.inputs.is_empty() || !self.rows.is_empty() {
            self.mixed_inputs();
            return self;
        }
        match group_bulk_rows(rows) {
            Ok(groups) => {
                self.bulk_model = Some((thing, Arc::new(groups)));
                self.bulk_inputs = true;
                self.implicit_inputs = true;
            }
            Err(error) => self.fail(error),
        }
        self
    }

    /// Record a rows write as `rows`, each a single insert or put with the
    /// thing it creates. Built, each row is its own plan, and consecutive
    /// rows whose plans differ only in their given rows share one statement,
    /// split by the limits. The statements keep the rows' order, so each row
    /// sees what the rows before it wrote; TypeQL runs each statement as
    /// written. A count or exists set on this builder
    /// applies to every statement.
    pub fn bind_statement_rows(&mut self, rows: Vec<(PlanBuilder, BindingId)>) -> &mut Self {
        self.statement_rows = Some(rows.into());
        self
    }

    /// Bind bulk cells with one ownership metadata table for the whole call.
    /// Missing cells omit that ownership; grouping and split semantics are unchanged.
    pub fn bind_model_columns(
        &mut self,
        thing: BindingId,
        columns: Vec<OwnsFactId>,
        rows: Vec<Vec<Option<CanonicalValue>>>,
    ) -> &mut Self {
        if self.implicit_inputs || !self.inputs.is_empty() || !self.rows.is_empty() {
            self.mixed_inputs();
            return self;
        }
        match group_bulk_columns(columns, rows) {
            Ok(groups) => {
                self.bulk_model = Some((thing, Arc::new(groups)));
                self.bulk_inputs = true;
                self.implicit_inputs = true;
            }
            Err(error) => self.fail(error),
        }
        self
    }

    /// Bind `name` to `expr` in the current scope. A binding assigned
    /// in a negation or a disjunction arm is local to that block.
    /// A binding assigned in an optional body can be absent outside it.
    pub fn let_(&mut self, name: &str, expr: Expr) -> BindingId {
        if self.names.contains(name) {
            self.fail(builder_error(
                ErrorCode::QUERY_PLAN_BUILDER_DUPLICATE_NAME,
                "a binding or input with this name already exists",
            ));
            return Self::placeholder();
        }
        let binding = self.declare(name.to_owned(), Origin::Named);
        if !self.scopes.is_empty() {
            self.push_read(QueryPattern::Let { binding, expr });
        } else {
            self.push_root(Pattern::Let { binding, expr });
        }
        binding
    }

    /// Bind an assigned expression named from `stem`, with a collision
    /// suffix.
    pub(crate) fn let_fresh(&mut self, stem: &str, expr: Expr) -> BindingId {
        let name = self.derived_name(stem);
        self.let_(&name, expr)
    }

    /// Bind an assigned expression using the shared site naming rule.
    pub fn let_value(&mut self, site: Site, expr: Expr) -> BindingId {
        let Some(name) = self.site_name(&site) else {
            return Self::placeholder();
        };
        let binding = self.let_(&name, expr);
        if let Some(origin) = self.origins.get_mut(usize::from(binding.get()))
            && self.bindings.len() == usize::from(binding.get()) + 1
        {
            *origin = Origin::Site {
                binding: site.binding,
                field: site.field,
            };
        }
        binding
    }

    /// Append a match over retained bindings. Step statements use it for
    /// answer values and collected models after row selection, windows and writes.
    /// Fields are bound afresh because a preceding `select` may drop them.
    pub fn rematch(&mut self) -> &mut Self {
        if !self.scopes.is_empty() {
            self.fail(builder_error(
                ErrorCode::QUERY_PLAN_BUILDER_SCOPE,
                "rematch requires every nested pattern to be closed",
            ));
            return self;
        }
        self.rematch = Some(self.stages.len());
        self.stages.push(Stage::Match { patterns: vec![] });
        self.field_values.clear();
        self
    }

    /// Complete the sort just recorded with the IID of every thing in
    /// scope and every value a row can hold several of; anywhere else it
    /// records nothing (the step refuses it first).
    pub(crate) fn tie_break(&mut self) {
        if matches!(self.stages.last(), Some(Stage::Sort { .. })) {
            self.tie_breaks.insert(self.stages.len() - 1);
        }
    }

    /// The `offset` and `limit` stages recorded so far.
    pub(crate) fn windows(&self) -> usize {
        self.stages
            .iter()
            .filter(|stage| matches!(stage, Stage::Offset { .. } | Stage::Limit { .. }))
            .count()
    }

    /// Intersect a result window with an immediately preceding authored limit.
    pub(crate) fn step_limit(&mut self, maximum: u64) {
        if let Some(Stage::Limit { rows }) = self.stages.last_mut() {
            *rows = (*rows).min(maximum);
        } else {
            self.limit(maximum);
        }
    }

    pub(crate) fn step_field(&mut self, field: OwnsFactId, subtypes: bool) {
        self.step_fields.insert((field, subtypes));
    }

    pub(crate) fn end_step_conditions(&mut self) {
        self.step_condition_count = self.patterns.len();
    }

    pub(crate) fn step_read(&mut self) {
        let patterns = match self.rematch.map(|i| &self.stages[i]) {
            Some(Stage::Match { patterns }) => patterns,
            _ => &self.patterns,
        };
        self.step_reads.push((self.rematch, patterns.len() - 1));
    }

    /// The answer's columns are read in the match `rematch` opened: a
    /// multi-valued one moves the window after it (see
    /// [`Self::window_after_rows`]).
    pub(crate) fn step_answer(&mut self) {
        self.step_answer = self.rematch;
    }

    /// A window counts the answer's rows, so it follows the match that
    /// reads a multi-valued answer column: read after it, each value would
    /// add a row past the limit.
    fn window_after_rows(
        &self,
        index: &SchemaIndex<'_>,
        profile: &crate::semantic_profile::SemanticProfile,
        stages: &mut [Stage],
    ) {
        let Some(read) = self.step_answer else {
            return;
        };
        let Some(Stage::Match { patterns }) = stages.get(read) else {
            return;
        };
        let multi = |pattern: &QueryPattern| match pattern {
            QueryPattern::Has {
                owner,
                attribute_id,
                ..
            } => self.types.get(owner).is_none_or(|type_id| {
                index
                    .type_ownership_bounds(type_id, attribute_id, profile)
                    .is_none_or(|(_, maximum)| maximum.is_none_or(|maximum| maximum > 1))
            }),
            _ => false,
        };
        // Collected members are not windowed: their match stays after it.
        let collects = patterns.iter().any(|pattern| {
            matches!(pattern, Pattern::Read(QueryPattern::Try { patterns })
                if patterns.iter().any(|p| matches!(p, QueryPattern::Isa { .. })))
        });
        let multi_valued = patterns.iter().any(|pattern| match pattern {
            Pattern::Read(QueryPattern::Try { patterns }) => patterns.iter().any(multi),
            Pattern::Read(pattern) => multi(pattern),
            _ => false,
        });
        let window = stages[..read]
            .iter()
            .rev()
            .take_while(|stage| {
                matches!(
                    stage,
                    Stage::Sort { .. } | Stage::Offset { .. } | Stage::Limit { .. }
                )
            })
            .count();
        if multi_valued && !collects && window > 0 {
            stages[read - window..=read].rotate_right(1);
        }
    }

    fn resolve_step_fields(
        &self,
        schema: &DeclaredSchema,
        semantics: &ManagedSemanticSchemaFingerprint,
        leading: &mut Vec<Pattern>,
        stages: &mut [Stage],
    ) -> Result<(), Diagnostic> {
        if self.step_fields.is_empty() && self.step_reads.is_empty() {
            return Ok(());
        }
        let index = SchemaIndex::new(schema);
        let profile = plan_profile(semantics)?;
        let conditions = &self.patterns[..self.step_condition_count];
        let types = Self::step_types(&index, conditions, stages)?;
        let guards: BTreeSet<_> = conditions
            .iter()
            .filter_map(|pattern| match pattern {
                Pattern::Read(QueryPattern::Has {
                    owner,
                    attribute_id,
                    ..
                }) => Some((*owner, attribute_id)),
                _ => None,
            })
            .collect();
        let field_guaranteed_present = |owner, attribute: &AttributeId| {
            guards.contains(&(owner, attribute))
                || types.get(&owner).is_some_and(|candidates| {
                    candidates.iter().all(|ty| {
                        index.is_abstract(ty)
                            || index
                                .type_ownership_bounds(ty, attribute, &profile)
                                .is_some_and(|(minimum, _)| minimum > 0)
                    })
                })
        };
        // A multi-valued field binds one row per value, as TypeQL's `has`
        // does, wherever a step reads it. TypeDB types the owner through
        // every type it can be, so a parent reads a field its subtypes own
        // (`$o isa stock-owner; $o has price $p;` answers the items'
        // prices); only a field no such type owns is refused, as TypeDB
        // refuses it (`INF11`).
        for (field, subtypes) in &self.step_fields {
            if index.candidates(field.owner(), *subtypes).iter().all(|ty| {
                index
                    .type_ownership_bounds(ty, field.attribute(), &profile)
                    .is_none()
            }) {
                return Err(builder_error(
                    ErrorCode::QUERY_PLAN_UNDECLARED_OWNS,
                    ErrorCode::QUERY_PLAN_UNDECLARED_OWNS.message(),
                ));
            }
        }
        // Resolve only the scopes the step recorded for its answer.
        // Work backwards so expanding a read preserves earlier positions.
        for &(stage, position) in self.step_reads.iter().rev() {
            let patterns = match stage.map(|i| &mut stages[i]) {
                Some(Stage::Match { patterns }) => patterns,
                _ => &mut *leading,
            };
            let Pattern::Read(QueryPattern::Try { patterns: body }) = &mut patterns[position]
            else {
                unreachable!("recorded step read")
            };
            let mut direct = Vec::new();
            let mut optional = Vec::new();
            for pattern in std::mem::take(body) {
                match pattern {
                    QueryPattern::Has {
                        owner,
                        ref attribute_id,
                        ..
                    } if field_guaranteed_present(owner, attribute_id) => {
                        direct.push(Pattern::Read(pattern))
                    }
                    QueryPattern::Let { binding, expr }
                        if optional.is_empty()
                            && expr
                                .binding_inputs()
                                .iter()
                                .all(|b| !self.types.contains_key(b) || types.contains_key(b)) =>
                    {
                        direct.push(Pattern::Let { binding, expr })
                    }
                    p => optional.push(p),
                }
            }
            if !optional.is_empty() {
                direct.push(Pattern::Read(QueryPattern::Try { patterns: optional }));
            }
            patterns.splice(position..=position, direct);
        }
        self.window_after_rows(&index, &profile, stages);
        Ok(())
    }

    pub(crate) fn collect_members(&mut self, bindings: Vec<BindingId>) {
        self.stages.push(Stage::Collect { bindings });
    }

    /// Keep only the rows' `bindings`, in ascending order.
    pub fn select(&mut self, mut bindings: Vec<BindingId>) -> &mut Self {
        bindings.sort();
        bindings.dedup();
        self.stages.push(Stage::Select { bindings });
        self
    }

    /// Keep only the rows where the optional `bindings` are present.
    pub fn require(&mut self, mut bindings: Vec<BindingId>) -> &mut Self {
        bindings.sort();
        bindings.dedup();
        self.stages.push(Stage::Require { bindings });
        self
    }

    /// Drop duplicate rows.
    pub fn distinct(&mut self) -> &mut Self {
        self.stages.push(Stage::Distinct);
        self
    }

    /// Reduce the rows to one per `groups` key (one in all without groups),
    /// returning a fresh binding per reducer, in order. A reducer's input is
    /// a binding for all but `count`.
    pub fn reduce(
        &mut self,
        mut groups: Vec<BindingId>,
        reducers: &[(Reducer, Option<BindingId>)],
    ) -> Vec<BindingId> {
        groups.sort();
        groups.dedup();
        let mut assignments = Vec::with_capacity(reducers.len());
        for (reducer, input) in reducers {
            let stem = match input.and_then(|input| self.bindings.get(usize::from(input.get()))) {
                Some(input) => format!("{}_{}", reducer.spelling(), input.variable().as_str()),
                None => reducer.spelling().to_owned(),
            };
            let origin = Origin::Reduced {
                reducer: *reducer,
                input: *input,
            };
            assignments.push(ReduceAssignment::new(
                self.fresh(&stem, origin),
                *reducer,
                *input,
            ));
        }
        let assigned = assignments.iter().map(ReduceAssignment::assigned).collect();
        self.stages.push(Stage::Reduce {
            assignments,
            groups,
        });
        assigned
    }

    /// Order the rows by `terms`, the first term most significant.
    pub fn sort(&mut self, terms: Vec<OrderTerm>) -> &mut Self {
        self.stages.push(Stage::Sort { terms });
        self
    }

    /// Skip the first `rows` sorted rows.
    pub fn offset(&mut self, rows: u64) -> &mut Self {
        self.stages.push(Stage::Offset { rows });
        self
    }

    /// Keep at most `rows` sorted rows.
    pub fn limit(&mut self, rows: u64) -> &mut Self {
        self.stages.push(Stage::Limit { rows });
        self
    }

    fn write_stage(&mut self, same: impl FnOnce(&Stage) -> bool, fresh: Stage) -> &mut Stage {
        if (matches!(fresh, Stage::Delete { .. })
            && self
                .fetch
                .as_ref()
                .is_some_and(|(after, _)| *after == self.stages.len()))
            || !self.stages.last().is_some_and(same)
        {
            self.stages.push(fresh);
        }
        self.stages
            .last_mut()
            .expect("a write stage was just ensured")
    }

    fn writes(&self) -> bool {
        self.stages.iter().any(Stage::is_write)
    }

    /// Replace `owner`'s `field` value with `operand`.
    pub fn update(
        &mut self,
        owner: BindingId,
        field: OwnsFactId,
        operand: QueryOperand,
    ) -> &mut Self {
        self.push_set(Set::Field {
            optional: false,
            owner,
            field,
            operand,
        })
    }

    /// Replace `owner`'s `field` value with `operand` in the rows where the
    /// optional bindings it reads are present; the other rows keep theirs.
    pub fn update_optional(
        &mut self,
        owner: BindingId,
        field: OwnsFactId,
        operand: QueryOperand,
    ) -> &mut Self {
        self.push_set(Set::Field {
            optional: true,
            owner,
            field,
            operand,
        })
    }

    /// Set `relation`'s `role` player to `player`.
    pub fn update_player(
        &mut self,
        relation: BindingId,
        role: RoleId,
        player: BindingId,
    ) -> &mut Self {
        self.push_set(Set::Link {
            relation,
            role,
            player,
        })
    }

    /// Add a role player, preserving the relation's existing players.
    pub fn link(&mut self, relation: BindingId, role: RoleId, player: BindingId) -> &mut Self {
        self.push_attach(AttachItem::Links {
            optional: false,
            relation,
            role,
            player,
        })
    }

    /// Add `item` to an already bound thing, in an attach stage.
    pub(crate) fn push_attach(&mut self, item: AttachItem) -> &mut Self {
        if let Stage::Attach { items } = self.write_stage(
            |stage| matches!(stage, Stage::Attach { .. }),
            Stage::Attach { items: vec![] },
        ) {
            items.push(item);
        }
        self
    }

    /// Add `set` to an update stage.
    pub(crate) fn push_set(&mut self, set: Set) -> &mut Self {
        if let Stage::Update { sets } = self.write_stage(
            |stage| matches!(stage, Stage::Update { .. }),
            Stage::Update { sets: vec![] },
        ) {
            sets.push(set);
        }
        self
    }

    pub(crate) fn new_thing(&mut self, type_id: TypeId, mode: Creation) -> BindingId {
        let stem = variable_stem(type_id.label().as_str());
        let binding = self.fresh(&stem, Origin::Thing(stem.clone()));
        self.types.insert(binding, type_id.clone());
        let thing = InsertThing {
            binding,
            type_id,
            fields: vec![],
            players: vec![],
        };
        let stage = if mode == Creation::Insert {
            self.write_stage(
                |stage| matches!(stage, Stage::Insert { .. }),
                Stage::Insert { things: vec![] },
            )
        } else {
            let inclusive = mode == Creation::Put;
            if inclusive {
                self.subtyped.insert(binding);
            }
            self.write_stage(
                |stage| matches!(stage, Stage::Put { include_subtypes, .. } if *include_subtypes == inclusive),
                Stage::Put {
                    things: vec![],
                    include_subtypes: inclusive,
                },
            )
        };
        if let Stage::Insert { things } | Stage::Put { things, .. } = stage {
            things.push(thing);
        }
        binding
    }

    /// Create a thing of `type_id`. Add its fields and players with
    /// [`Self::thing_field`] and [`Self::thing_player`].
    pub fn insert(&mut self, type_id: TypeId) -> BindingId {
        self.new_thing(type_id, Creation::Insert)
    }

    /// Match `type_id` or a subtype with the given fields and players.
    /// Create a thing of `type_id` when nothing matches (TypeQL `put ... isa`).
    pub fn put(&mut self, type_id: TypeId) -> BindingId {
        self.new_thing(type_id, Creation::Put)
    }

    /// Match only `type_id` before creating it (TypeQL `put ... isa!`).
    pub fn put_exact(&mut self, type_id: TypeId) -> BindingId {
        self.new_thing(type_id, Creation::PutExact)
    }

    /// Models a step write can return, including subtype matches and
    /// restrictions imposed by the caller before the write.
    ///
    /// # Errors
    ///
    /// Returns the diagnostic of an invalid type pattern.
    pub fn step_model_types(
        &self,
        schema: &DeclaredSchema,
        binding: BindingId,
    ) -> Result<BTreeSet<TypeId>, Diagnostic> {
        let index = SchemaIndex::new(schema);
        let mut types = Self::step_types(&index, &self.patterns, &self.stages)?;
        for stage in &self.stages {
            if let Stage::Match { patterns } = stage {
                for pattern in patterns {
                    if let Pattern::Read(p) = pattern {
                        index.pattern_types(p, &mut types)?;
                    }
                }
            }
        }
        Ok(types.remove(&binding).unwrap_or_default())
    }

    fn step_types(
        index: &SchemaIndex<'_>,
        leading: &[Pattern],
        stages: &[Stage],
    ) -> Result<BTreeMap<BindingId, BTreeSet<TypeId>>, Diagnostic> {
        let mut types = BTreeMap::new();
        for pattern in leading {
            if let Pattern::Read(
                p @ (QueryPattern::Isa { .. }
                | QueryPattern::Links { .. }
                | QueryPattern::Or { .. }),
            ) = pattern
            {
                index.pattern_types(p, &mut types)?;
            }
        }
        for stage in stages {
            if let Stage::Insert { things } | Stage::Put { things, .. } = stage {
                let inclusive = matches!(
                    stage,
                    Stage::Put {
                        include_subtypes: true,
                        ..
                    }
                );
                for thing in things {
                    types.insert(thing.binding, index.candidates(&thing.type_id, inclusive));
                }
            }
        }
        Ok(types)
    }

    fn created(&mut self, thing: BindingId) -> Option<&mut InsertThing> {
        self.stages
            .iter_mut()
            .rev()
            .filter_map(|stage| match stage {
                Stage::Insert { things } | Stage::Put { things, .. } => Some(things),
                _ => None,
            })
            .flatten()
            .find(|candidate| candidate.binding == thing)
    }

    fn missing_thing(&mut self) {
        self.fail(builder_error(
            ErrorCode::QUERY_PLAN_BUILDER_NOT_CREATED,
            "fields and players attach only to an inserted or put thing",
        ));
    }

    /// Give an inserted or put `thing` the `field` value `operand`.
    pub fn thing_field(
        &mut self,
        thing: BindingId,
        field: OwnsFactId,
        operand: QueryOperand,
    ) -> &mut Self {
        match self.created(thing) {
            Some(created) => created.fields.push((field, operand)),
            None => self.missing_thing(),
        }
        self
    }

    /// Give an inserted or put relation `thing` the `player` in `role`.
    pub fn thing_player(&mut self, thing: BindingId, role: RoleId, player: BindingId) -> &mut Self {
        match self.created(thing) {
            Some(created) => created.players.push((role, player)),
            None => self.missing_thing(),
        }
        self
    }

    /// Add `item` to a delete stage.
    pub(crate) fn push_delete(&mut self, item: DeleteItem) -> &mut Self {
        if let Stage::Delete { items } = self.write_stage(
            |stage| matches!(stage, Stage::Delete { .. }),
            Stage::Delete { items: vec![] },
        ) {
            items.push(item);
        }
        self
    }

    /// Delete `thing`.
    pub fn delete(&mut self, thing: BindingId) -> &mut Self {
        self.push_delete(DeleteItem::Thing {
            optional: false,
            binding: thing,
        })
    }

    /// Delete `owner`'s `field` ownership, keeping the owner.
    pub fn delete_field(&mut self, owner: BindingId, field: OwnsFactId) -> &mut Self {
        self.push_delete(DeleteItem::Has {
            optional: false,
            owner,
            field,
        })
    }

    /// Remove only the ownership of a bound attribute, keeping both things.
    pub fn delete_field_value(
        &mut self,
        owner: BindingId,
        field: OwnsFactId,
        value: BindingId,
    ) -> &mut Self {
        self.push_delete(DeleteItem::HasValue {
            optional: false,
            owner,
            field,
            value,
        })
    }

    /// Remove `player` from `relation`'s `role`.
    pub fn delete_player(
        &mut self,
        relation: BindingId,
        role: RoleId,
        player: BindingId,
    ) -> &mut Self {
        self.push_delete(DeleteItem::Links {
            optional: false,
            relation,
            role,
            player,
        })
    }

    /// Add one input row, positional by input column.
    pub fn row(&mut self, values: Vec<Option<CanonicalValue>>) -> &mut Self {
        if self.implicit_inputs {
            self.mixed_inputs();
            return self;
        }
        self.rows.push(InputRow::new(values));
        self
    }

    /// Project `columns`, in order. A write plan then answers rows from
    /// the same pipeline instead of the matched count.
    pub fn returning(&mut self, columns: Vec<BindingId>) -> &mut Self {
        self.check_fetch_conflict();
        self.returning_called = true;
        self.output = columns;
        self
    }

    fn check_fetch_conflict(&mut self) {
        if self.fetch.is_some() {
            self.fail(builder_error(
                ErrorCode::QUERY_PLAN_BUILDER_TERMINAL_CONFLICT,
                "fetch cannot be combined with returning, count or exists",
            ));
        }
    }

    /// Answer documents describing `thing` and the players of the listed roles.
    /// A role lists all its players, including none. Call `links` to match a player.
    /// A subsequent delete snapshots the thing before deleting it.
    pub fn fetch(&mut self, thing: BindingId, roles: Vec<RoleId>) -> &mut Self {
        if self.fetch.is_some() {
            self.fail(builder_error(
                ErrorCode::QUERY_PLAN_BUILDER_FETCH_ONCE,
                "a plan can fetch only once",
            ));
        } else if self.returning_called || self.read.is_some() {
            self.fail(builder_error(
                ErrorCode::QUERY_PLAN_BUILDER_TERMINAL_CONFLICT,
                "fetch cannot be combined with returning, count or exists",
            ));
        } else {
            self.fetch = Some((self.stages.len(), ThingDocument::new(thing, roles)));
        }
        self
    }

    /// Select a held write's documents after the surrounding program is
    /// recorded. A later deletion snapshots this binding before removing it.
    pub fn fetch_held(&mut self, thing: BindingId, roles: Vec<RoleId>) -> &mut Self {
        if self.fetch.is_some() || self.returning_called || self.read.is_some() {
            return self.fetch(thing, roles);
        }
        self.fetch = Some((0, ThingDocument::new(thing, roles)));
        self
    }

    /// Answer the number of matched rows: of a read plan, or the rows a
    /// write plan wrote (its matched count, read back as one number).
    pub fn count(&mut self) -> &mut Self {
        self.check_fetch_conflict();
        self.read = Some(Operation::Count);
        self
    }

    /// Answer whether a read plan matches any row.
    pub fn exists(&mut self) -> &mut Self {
        self.check_fetch_conflict();
        self.read = Some(Operation::Exists);
        self
    }

    /// Validate the program against `schema`, under `semantics`.
    ///
    /// A plan with write stages is a write: it answers the matched count,
    /// or rows when [`Self::returning`] named columns or [`Self::fetch`] requests documents. A read answers rows,
    /// or [`Self::count`] / [`Self::exists`]. The plan carries its lints,
    /// every window judged as the caller's.
    ///
    /// # Errors
    ///
    /// Returns the first invalid builder call, a write plan that also asked
    /// for count or exists, or any plan validation failure.
    pub fn build(
        &self,
        schema: &DeclaredSchema,
        semantics: ManagedSemanticSchemaFingerprint,
    ) -> Result<QueryPlan, Diagnostic> {
        let mut plan = self.build_selected(schema, semantics, BuildSelection::Recorded)?;
        plan.set_lints(super::lint::plan_lints(
            &plan,
            schema,
            false,
            &self.crosses,
        )?);
        Ok(plan)
    }

    /// Build one staged entry through the ordinary plan validator.
    ///
    /// Reference columns contain `None` in the invocation template; their
    /// future IID values are bound only by the staged transaction executor.
    /// The complete stack validates source order and type compatibility.
    pub fn build_staged(
        &self,
        schema: &DeclaredSchema,
        semantics: ManagedSemanticSchemaFingerprint,
        rows: Vec<InputRow>,
        result_refs: Vec<crate::query_remote::StagedResultRef>,
    ) -> Result<crate::query_remote::StagedPlan, Diagnostic> {
        let plan = self.build(schema, semantics)?;
        // A read's literals travel in its own given rows; a caller that
        // brings no rows runs it on them.
        let rows = match plan.given_rows() {
            Some(given) if rows.is_empty() => given.to_vec(),
            _ => rows,
        };
        crate::query_remote::StagedPlan::new_with_result_refs(&plan, rows, result_refs, schema)
    }

    /// Build one selected terminal without copying the recording first,
    /// without lints: its caller lints the statement once. Bulk programs
    /// use [`Self::build_selected_plans`] instead.
    pub fn build_selected(
        &self,
        schema: &DeclaredSchema,
        semantics: ManagedSemanticSchemaFingerprint,
        selection: BuildSelection<'_>,
    ) -> Result<QueryPlan, Diagnostic> {
        // The plan stage; spans carry no fields, so no user value leaves.
        let _stage = tracing::info_span!("tb.orm.plan").entered();
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        let mut stages = self.stages.clone();
        let mut patterns = self.patterns.clone();
        self.resolve_step_fields(schema, &semantics, &mut patterns, &mut stages)?;
        if !self.scopes.is_empty() {
            return Err(builder_error(
                ErrorCode::QUERY_PLAN_BUILDER_SCOPE,
                "every nested pattern must be closed with end",
            ));
        }
        if self.bulk_model.is_some() {
            return Err(builder_error(
                ErrorCode::PLAN_BUILDER_BULK_SPLIT_REQUIRED,
                "finalize model bulk writes with build_plans",
            ));
        }
        let (read, fetch) = match selection {
            BuildSelection::Recorded => (
                self.read,
                self.fetch
                    .as_ref()
                    .map(|(after, document)| (*after, document)),
            ),
            BuildSelection::Matched => {
                if !self.writes() && self.fetch.is_some() {
                    return Err(builder_error(
                        ErrorCode::QUERY_PLAN_BUILDER_TERMINAL_CONFLICT,
                        "fetch cannot be combined with returning, count or exists",
                    ));
                }
                (
                    if !self.writes() {
                        Some(Operation::Count)
                    } else {
                        self.read
                    },
                    self.fetch
                        .as_ref()
                        .map(|(after, document)| (*after, document)),
                )
            }
            BuildSelection::Count | BuildSelection::Exists | BuildSelection::Rows(_) => {
                if self.fetch.is_some() {
                    return Err(builder_error(
                        ErrorCode::QUERY_PLAN_BUILDER_TERMINAL_CONFLICT,
                        "fetch cannot be combined with returning, count or exists",
                    ));
                }
                (
                    match selection {
                        BuildSelection::Count => Some(Operation::Count),
                        BuildSelection::Exists => Some(Operation::Exists),
                        _ => self.read,
                    },
                    None,
                )
            }
            BuildSelection::Model(document) => {
                if self.fetch.is_some() {
                    return Err(builder_error(
                        ErrorCode::QUERY_PLAN_BUILDER_FETCH_ONCE,
                        "a plan can fetch only once",
                    ));
                }
                if self.returning_called || self.read.is_some() {
                    return Err(builder_error(
                        ErrorCode::QUERY_PLAN_BUILDER_TERMINAL_CONFLICT,
                        "fetch cannot be combined with returning, count or exists",
                    ));
                }
                (None, Some((0, document)))
            }
        };
        let columns = match selection {
            BuildSelection::Rows(columns) => columns,
            _ => &self.output,
        };
        let operation = match (!self.writes(), read) {
            (true, read) => read.unwrap_or(Operation::Rows),
            (false, None) => Operation::Write {
                returns: if columns.is_empty() && fetch.is_none() {
                    WriteReturns::Matched
                } else {
                    WriteReturns::Rows
                },
            },
            // A write's count is the number of rows it wrote; nothing is
            // read back.
            (false, Some(Operation::Count)) => Operation::Write {
                returns: WriteReturns::Matched,
            },
            (false, Some(_)) => {
                return Err(builder_error(
                    ErrorCode::QUERY_PLAN_BUILDER_WRITE_OPERATION,
                    "a write plan answers its count, matched rows or projected rows",
                ));
            }
        };
        let columns = if matches!(
            operation,
            Operation::Count
                | Operation::Exists
                | Operation::Write {
                    returns: WriteReturns::Matched
                }
        ) {
            vec![]
        } else {
            columns.to_vec()
        };
        let spec = if self.writes() && (self.bulk_inputs || self.bulk_model.is_some()) {
            // A bulk table keeps its rows as given and its stages as recorded.
            let mut pipeline = Vec::with_capacity(self.stages.len() + 2);
            if !self.patterns.is_empty() {
                pipeline.push(Stage::Match { patterns });
            }
            pipeline.extend(stages);
            if let Some((after, document)) = fetch {
                let deletion = self.stages[after..].iter().position(|stage| {
                    matches!(stage, Stage::Delete { items } if items.iter().any(|item| {
                        matches!(item, DeleteItem::Thing { binding, .. } if *binding == document.thing)
                    }))
                });
                let position = deletion.map_or(pipeline.len(), |offset| {
                    after + offset + usize::from(!self.patterns.is_empty())
                });
                pipeline.insert(position, Stage::Fetch(document.clone()));
            }
            PlanSpec {
                bindings: self.bindings.clone(),
                inputs: self.inputs.clone(),
                given_rows: (self.implicit_inputs || !self.rows.is_empty())
                    .then(|| self.rows.clone()),
                operation,
                pipeline,
                output: QueryOutput::Rows { columns },
                managed_semantics: semantics,
                functions: vec![],
            }
        } else {
            // A write's fetch sits in its stages: before the delete of the
            // fetched thing (a snapshot), else after the last write.
            let mut tie_breaks = self.tie_breaks.clone();
            let (stages, fetch) = if self.writes() {
                if let Some((after, document)) = fetch {
                    let deletion = self.stages[after..].iter().position(|stage| {
                        matches!(stage, Stage::Delete { items } if items.iter().any(|item| {
                            matches!(item, DeleteItem::Thing { binding, .. } if *binding == document.thing)
                        }))
                    });
                    let position = deletion.map_or(stages.len(), |offset| after + offset);
                    stages.insert(position, Stage::Fetch(document.clone()));
                    tie_breaks = tie_breaks
                        .into_iter()
                        .map(|sort| sort + usize::from(sort >= position))
                        .collect();
                }
                (stages, None)
            } else {
                (stages, fetch.map(|(_, document)| document.clone()))
            };
            let read = ReadPlan {
                bindings: self.bindings.clone(),
                origins: self.origins.clone(),
                patterns,
                stages,
                fetch,
                output: columns,
                inputs: self.inputs.clone(),
                rows: self.rows.clone(),
                implicit: self.implicit_inputs && !self.bulk_inputs,
            }
            .canonical(schema, &semantics, &tie_breaks)?;
            let mut pipeline = Vec::with_capacity(read.stages.len() + 2);
            if !read.patterns.is_empty() {
                pipeline.push(Stage::Match {
                    patterns: read.patterns,
                });
            }
            pipeline.extend(read.stages);
            pipeline.extend(read.fetch.map(Stage::Fetch));
            PlanSpec {
                bindings: read.bindings,
                given_rows: (!read.rows.is_empty()).then_some(read.rows),
                inputs: read.inputs,
                operation,
                pipeline,
                output: QueryOutput::Rows {
                    columns: read.output,
                },
                managed_semantics: semantics,
                functions: vec![],
            }
        };
        let mut plan = QueryPlan::new_with_limits(spec, schema, self.limits)?;
        plan.seal_manager_parameters();
        // The shape fingerprint costs a full canonical encoding; only a
        // listener pays for it.
        if tracing::enabled!(target: "type_bridge.plan", tracing::Level::DEBUG)
            && let Ok(fingerprint) = plan.shape_fingerprint()
        {
            tracing::debug!(target: "type_bridge.plan", origin = "builder", fingerprint = %fingerprint.digest().to_hex(), operation = ?plan.operation(), stages = plan.pipeline().len(), statements = plan.statement_counts().0 + plan.statement_counts().1, writes = plan.writes(), "type_bridge.plan.build");
        }
        Ok(plan)
    }

    /// Build the generated context's default count-only result. Writes keep
    /// their matched answer; reads count rows without projecting bindings.
    ///
    /// # Errors
    /// Returns the same construction and validation errors as [`Self::build`].
    pub fn build_matched(
        &self,
        schema: &DeclaredSchema,
        semantics: ManagedSemanticSchemaFingerprint,
    ) -> Result<QueryPlan, Diagnostic> {
        self.build_selected(schema, semantics, BuildSelection::Matched)
    }

    /// Build a generated program, splitting scalar entity bulk rows only when
    /// a row changes the field shape or the supplied row/byte limits require
    /// it. All
    /// returned plans belong to the same transaction.
    ///
    /// # Errors
    /// Refuses mixed programs, list ownerships, unsplittable rows, or ordinary
    /// plan construction/validation failures.
    pub fn build_plans(
        &self,
        schema: &DeclaredSchema,
        semantics: ManagedSemanticSchemaFingerprint,
        matched: bool,
        limits: crate::split::SplitLimits,
    ) -> Result<BuiltPlans, Diagnostic> {
        self.build_selected_plans(
            schema,
            semantics,
            if matched {
                BuildSelection::Matched
            } else {
                BuildSelection::Recorded
            },
            limits,
        )
    }

    /// Select a terminal and split bulk rows through the same borrowed recording.
    pub fn build_selected_plans(
        &self,
        schema: &DeclaredSchema,
        semantics: ManagedSemanticSchemaFingerprint,
        selection: BuildSelection<'_>,
        limits: crate::split::SplitLimits,
    ) -> Result<BuiltPlans, Diagnostic> {
        let mut built = self.split_plans(schema, semantics, selection, limits)?;
        // Every window is the caller's: the library adds none here. An
        // empty list of rows sends no statement, so it has none to lint.
        if let Some(plan) = built.plans().first() {
            let lints = super::lint::plan_lints(plan, schema, false, &self.crosses)?;
            built.set_lints(lints);
        }
        Ok(built)
    }

    /// Fetch the models of a step over literal rows: each statement's
    /// rows as TypeDB answers them, one per row of an insert and every
    /// thing a put matches or inserts for each row.
    pub fn build_step_row_models(
        &self,
        schema: &DeclaredSchema,
        semantics: ManagedSemanticSchemaFingerprint,
        thing: BindingId,
        roles: Vec<RoleId>,
    ) -> Result<BuiltPlans, Diagnostic> {
        self.split_plans(
            schema,
            semantics,
            BuildSelection::Model(&ThingDocument::new(thing, roles)),
            crate::split::SplitLimits::CANONICAL,
        )
    }

    fn split_plans(
        &self,
        schema: &DeclaredSchema,
        semantics: ManagedSemanticSchemaFingerprint,
        selection: BuildSelection<'_>,
        limits: crate::split::SplitLimits,
    ) -> Result<BuiltPlans, Diagnostic> {
        let finish = |builder: &Self| builder.build_selected(schema, semantics.clone(), selection);
        if let Some(rows) = &self.statement_rows {
            return self.statement_plans(rows, schema, semantics.clone(), selection, limits);
        }
        let Some((thing, groups)) = &self.bulk_model else {
            return finish(self).map(BuiltPlans::single);
        };
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        // shortcut: bulk writes are standalone entity stages; extend for a specified compound bulk program.
        if !self.patterns.is_empty()
            || self.stages.len() != 1
            || !matches!(&self.stages[0], Stage::Insert { things } | Stage::Put { things, .. } if things.len() == 1 && things[0].binding == *thing && things[0].type_id.kind() == TypeKind::Entity && things[0].fields.is_empty() && things[0].players.is_empty())
        {
            return Err(builder_error(
                ErrorCode::PLAN_BUILDER_MIXED_INPUTS,
                "bulk rows require one standalone entity insert or put",
            ));
        }
        let mut base = self.clone();
        base.bulk_model = None;
        base.bulk_inputs = false;
        base.implicit_inputs = false;
        let empty = finish(&base)?;
        let documents = empty.fetch_document_shape().is_some();
        if !documents
            && !matches!(
                empty.operation(),
                Operation::Write {
                    returns: WriteReturns::Matched
                }
            )
        {
            return Err(builder_error(
                ErrorCode::PLAN_BUILDER_BULK_PROJECTION,
                "model bulk writes answer matched counts or fetched documents",
            ));
        }
        let type_id = &self.types[thing];
        let profile = crate::semantic_profile::SemanticProfile::resolve(
            semantics
                .as_fingerprint()
                .semantic_profile()
                .expect("managed semantics has a profile"),
        )?;
        if SchemaIndex::new(schema).has_list_ownership(type_id, &profile) {
            return Err(builder_error(
                ErrorCode::PLAN_BUILDER_BULK_SCALAR_OWNERSHIPS,
                "generated bulk writes require scalar ownerships",
            ));
        }
        // Every row is sent as given: TypeDB runs a put once per row, and
        // its put does not see what it put for an earlier equal row.
        let groups = Arc::clone(groups);
        let mut plans = Vec::new();
        let mut chunks = Vec::new();
        for (group_index, group) in groups.iter().enumerate() {
            if group.fields.is_empty() {
                if limits.max_rows == 0 || empty.canonical_bytes()?.len() > limits.max_bytes {
                    return Err(builder_error(
                        ErrorCode::QUERY_INVOCATION_INPUT_BYTE_LIMIT,
                        "bulk input cannot fit the plan row/byte limits",
                    ));
                }
                for position in 0..group.positions.len() {
                    plans.push(empty.clone());
                    chunks.push(BulkChunk {
                        group: group_index,
                        range: position..position + 1,
                    });
                }
                continue;
            }
            let mut builder = base.clone();
            let mut columns = Vec::new();
            for (field, value) in group.fields.iter().zip(&group.values[0]) {
                let name = builder
                    .site_name(&Site::new(*thing, field.attribute().label().as_str()))
                    .expect("validated bulk binding exists");
                let column = builder.input(&name, value.value_type(), false);
                columns.push((field.clone(), QueryOperand::Input { column }));
            }
            builder
                .created(*thing)
                .expect("validated created thing exists")
                .fields = columns;
            let template = finish(&builder)?;
            let rows: Vec<InputRow> = group
                .values
                .iter()
                .map(|row| InputRow::new(row.iter().cloned().map(Some).collect()))
                .collect();
            for range in self.split_rows(&template, &rows, limits)? {
                plans.push(template.with_given_rows(rows[range.clone()].to_vec(), schema)?);
                chunks.push(BulkChunk {
                    group: group_index,
                    range,
                });
            }
        }
        let correlated = matches!(&self.stages[0], Stage::Insert { .. });
        Ok(BuiltPlans::bulk(plans, groups, chunks, empty, correlated))
    }

    /// The ranges of `rows` that fit one statement of `template` each,
    /// within `limits` and this recording's input limits.
    fn split_rows(
        &self,
        template: &QueryPlan,
        rows: &[InputRow],
        limits: crate::split::SplitLimits,
    ) -> Result<Vec<std::ops::Range<usize>>, Diagnostic> {
        let plan_bytes = template.canonical_bytes()?.len() + b",\"given_rows\":[]".len() - 1;
        let units = rows
            .iter()
            .map(|row| {
                serde_json::to_vec(row)
                    .map(|bytes| crate::split::SplitUnit {
                        rows: 1,
                        bytes: bytes.len() + 1,
                    })
                    .map_err(|_| {
                        builder_error(
                            ErrorCode::QUERY_INVOCATION_INPUTS_UNENCODABLE,
                            "bulk row cannot be encoded",
                        )
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let limits = crate::split::SplitLimits::new(
            limits
                .max_rows
                .min(crate::limits::MAX_INPUT_ROWS)
                .min(self.limits.structural.input_rows),
            limits
                .max_bytes
                .min(crate::limits::MAX_REMOTE_ENVELOPE_BYTES)
                .min(self.limits.codec.max_bytes)
                .min(plan_bytes.saturating_add(crate::limits::MAX_INPUT_BYTES - 1))
                .min(
                    plan_bytes.saturating_add(self.limits.structural.input_bytes.saturating_sub(1)),
                ),
        );
        crate::split::split(plan_bytes, &units, limits).map_err(|_| {
            builder_error(
                ErrorCode::QUERY_INVOCATION_INPUT_BYTE_LIMIT,
                "bulk input cannot fit the plan row/byte limits",
            )
        })
    }

    /// The statements of a rows write recorded row by row: each row built
    /// as its own plan (a model selection fetches the thing the row
    /// creates), then consecutive rows of plans equal but for their given
    /// rows merged into one statement, as TypeQL runs `given` rows.
    fn statement_plans(
        &self,
        rows: &[(PlanBuilder, BindingId)],
        schema: &DeclaredSchema,
        semantics: ManagedSemanticSchemaFingerprint,
        selection: BuildSelection<'_>,
        limits: crate::split::SplitLimits,
    ) -> Result<BuiltPlans, Diagnostic> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        if rows.is_empty() {
            // No statement. The models' shape is a read of the type's
            // documents, never sent.
            let projection = match selection {
                BuildSelection::Model(document) => {
                    let type_id = self.types.get(&document.thing).ok_or_else(|| {
                        builder_error(
                            ErrorCode::PLAN_BUILDER_MIXED_INPUTS,
                            "a rows write fetches the thing it creates",
                        )
                    })?;
                    let mut read = PlanBuilder::with_limits(self.limits);
                    let thing = read.exact(type_id.clone());
                    let document = ThingDocument {
                        scalars: document.scalars.clone(),
                        thing,
                        roles: document.roles.clone(),
                    };
                    Some(read.build_selected(
                        schema,
                        semantics,
                        BuildSelection::Model(&document),
                    )?)
                }
                _ => None,
            };
            return Ok(BuiltPlans::statements(vec![], projection));
        }
        // Each run of one template with its canonical bytes and its rows; a
        // plan with no given rows is a statement of its own.
        type Group = (QueryPlan, Option<(Vec<u8>, Vec<InputRow>)>);
        let mut groups: Vec<Group> = Vec::new();
        for (row, created) in rows {
            let mut row = row.clone();
            row.read = row.read.or(self.read);
            let plan = match selection {
                BuildSelection::Model(document) => {
                    let document = ThingDocument {
                        scalars: document.scalars.clone(),
                        thing: *created,
                        roles: document.roles.clone(),
                    };
                    row.build_selected(schema, semantics.clone(), BuildSelection::Model(&document))?
                }
                selection => row.build_selected(schema, semantics.clone(), selection)?,
            };
            let Some(given) = plan.given_rows().map(<[InputRow]>::to_vec) else {
                groups.push((plan, None));
                continue;
            };
            let template = plan.without_given_rows(schema)?;
            let bytes = template.canonical_bytes()?;
            match groups
                .last_mut()
                .and_then(|(_, group)| group.as_mut())
                .filter(|(seen, _)| *seen == bytes)
            {
                Some((_, merged)) => merged.extend(given),
                None => groups.push((template, Some((bytes, given)))),
            }
        }
        let mut plans = Vec::new();
        for (template, group) in groups {
            let Some((_, given)) = group else {
                plans.push(template);
                continue;
            };
            for range in self.split_rows(&template, &given, limits)? {
                plans.push(template.with_given_rows(given[range].to_vec(), schema)?);
            }
        }
        Ok(BuiltPlans::statements(plans, None))
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    fn fixture() -> (DeclaredSchema, ManagedSemanticSchemaFingerprint, TypeId) {
        use crate::schema::*;
        let entity = TypeId::new(TypeKind::Entity, "other").unwrap();
        let span =
            SourceSpan::new(DocumentId::new("selection.yaml").unwrap(), 0, 1, 1, 1, 1, 2).unwrap();
        let schema = DeclaredSchema::from_facts(
            crate::codec::FormatVersion::V1,
            crate::capability::CapabilitySet::new(),
            [SourcedSchemaFact::new(
                SchemaFact::Type(TypeFact::new(entity.clone()).unwrap()),
                span,
            )],
        )
        .unwrap();
        let semantics = ManagedSemanticSchemaFingerprint::compute(
            crate::fingerprint::SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
            b"selection-test",
        )
        .unwrap();
        (schema, semantics, entity)
    }
    #[test]
    fn scalar_metadata_is_optional_and_does_not_change_canonical_bytes() {
        let (schema, semantics, entity) = fixture();
        let mut builder = PlanBuilder::new();
        let thing = builder.exact(entity);
        let value = builder.let_(
            "number",
            Expr::Operand(QueryOperand::Literal {
                value: CanonicalValue::Long(7),
            }),
        );
        let counted = builder.build_matched(&schema, semantics.clone()).unwrap();
        assert!(counted.scalar_types.is_none());
        let modeled = builder
            .build_selected(
                &schema,
                semantics.clone(),
                BuildSelection::Model(&ThingDocument::new(thing, vec![])),
            )
            .unwrap();
        assert!(modeled.scalar_types.is_none());
        builder.returning(vec![thing, value]);
        let selected = builder.build(&schema, semantics).unwrap();
        assert_eq!(selected.scalar_value_type(value), Some(ValueTypeTag::Long));
        assert_eq!(selected.scalar_types.as_ref().unwrap().len(), 1);
        let bytes = selected.canonical_bytes().unwrap();
        let mut without_metadata = selected.clone();
        without_metadata.scalar_types = None;
        assert_eq!(without_metadata.canonical_bytes().unwrap(), bytes);
        let decoded = super::super::decode_query_plan(&bytes, &schema).unwrap();
        assert_eq!(decoded.canonical_bytes().unwrap(), bytes);
        assert_eq!(decoded.scalar_value_type(value), Some(ValueTypeTag::Long));
        let counted_bytes = counted.canonical_bytes().unwrap();
        let decoded = super::super::decode_query_plan(&counted_bytes, &schema).unwrap();
        assert!(decoded.scalar_types.is_none());
        assert_eq!(decoded.canonical_bytes().unwrap(), counted_bytes);
    }

    #[test]
    fn matched_selection_never_clones_the_recorder() {
        let (schema, semantics, entity) = fixture();
        let mut builder = PlanBuilder::new();
        builder.exact(entity);
        let before = BUILDER_CLONES.with(std::cell::Cell::get);
        let plan = builder.build_matched(&schema, semantics).unwrap();
        assert!(matches!(plan.operation(), Operation::Count));
        assert_eq!(BUILDER_CLONES.with(std::cell::Cell::get), before);
    }
    #[test]
    fn bulk_builder_copies_and_built_chunks_share_the_original_rows() {
        let (schema, semantics, entity) = fixture();
        let mut builder = PlanBuilder::new();
        let thing = builder.insert(entity);
        builder.bind_model_rows(thing, vec![vec![], vec![]]);
        let copied = builder.clone();
        let source = &builder.bulk_model.as_ref().unwrap().1;
        assert!(Arc::ptr_eq(source, &copied.bulk_model.as_ref().unwrap().1));
        let built = builder
            .build_plans(
                &schema,
                semantics,
                false,
                crate::split::SplitLimits::CANONICAL,
            )
            .unwrap();
        assert!(Arc::ptr_eq(source, built.bulk_source().unwrap()));
        let chunk = built.bulk_chunks().unwrap().next().unwrap();
        assert!(std::ptr::eq(
            chunk.values.as_ptr(),
            source[0].values.as_ptr()
        ));
    }
    #[test]
    fn borrowed_model_selection_matches_recorded_fetch_and_does_not_clone_the_recorder() {
        let (schema, semantics, entity) = fixture();
        let mut builder = PlanBuilder::new();
        let thing = builder.exact(entity);
        let document = ThingDocument::new(thing, vec![]);
        let before = BUILDER_CLONES.with(std::cell::Cell::get);
        let selected = builder
            .build_selected(&schema, semantics.clone(), BuildSelection::Model(&document))
            .unwrap();
        assert_eq!(BUILDER_CLONES.with(std::cell::Cell::get), before);
        builder.fetch_held(thing, vec![]);
        assert_eq!(
            selected.canonical_bytes().unwrap(),
            builder
                .build(&schema, semantics)
                .unwrap()
                .canonical_bytes()
                .unwrap()
        );
    }
}
