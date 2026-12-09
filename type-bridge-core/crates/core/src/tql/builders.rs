use super::{Query, TqlError};
use type_bridge_contract::value::{CanonicalValue, ValueTypeTag};
use typeql::{
    Variable,
    common::{identifier::Identifier, token},
    expression::{self, Expression},
    pattern,
    query::{
        self, QueryStructure,
        stage::{
            self, delete, fetch, modifier, reduce,
            write_pattern::{WriteCondition, WritePattern, WritePatternIf},
        },
    },
    schema::definable::function::Argument,
    statement::{self, comparison, thing},
    type_::{self, NamedType, NamedTypeAny, TypeRef, TypeRefAny},
    value::{self, IntegerLiteral, StringLiteral},
};

macro_rules! node {
    ($name:ident, $inner:ty) => {
        #[derive(Clone, Debug)]
        pub struct $name {
            pub(super) inner: $inner,
        }
    };
}
node!(Pattern, pattern::Pattern);
node!(Expr, Expression);
node!(Constraint, thing::Constraint);
node!(Stage, stage::Stage);
node!(FetchValue, fetch::FetchSome);
node!(Deletable, delete::Deletable);
node!(Reducer, reduce::Reducer);

pub(super) fn variable(name: &str) -> Result<Variable, TqlError> {
    let name = name.strip_prefix('$').unwrap_or(name);
    if name == "_" {
        return Ok(Variable::Anonymous {
            span: None,
            optional: None,
        });
    }
    if !typeql::common::identifier::is_valid_var_identifier(name) {
        return Err(TqlError::InvalidIdentifier);
    }
    Ok(Variable::Named {
        span: None,
        ident: Identifier::from(name),
        optional: None,
    })
}

pub(super) fn type_ref(name: &str) -> Result<TypeRef, TqlError> {
    if name.starts_with('$') {
        return variable(name).map(TypeRef::Variable);
    }
    if let Some((scope, name)) = name.split_once(':') {
        return Ok(TypeRef::Scoped(type_::ScopedLabel::new(
            None,
            typeql::parse_label(scope).map_err(|_| TqlError::InvalidIdentifier)?,
            typeql::parse_label(name).map_err(|_| TqlError::InvalidIdentifier)?,
        )));
    }
    typeql::parse_label(name)
        .map(TypeRef::Label)
        .map_err(|_| TqlError::InvalidIdentifier)
}

pub fn var(name: &str) -> Result<Expr, TqlError> {
    Ok(Expr {
        inner: Expression::Variable(variable(name)?),
    })
}

/// Parse a caller-owned literal slot without changing its domain or precision.
pub fn literal_source(source: &str) -> Result<Expr, TqlError> {
    let inner = typeql::parse_value(source).map_err(|_| TqlError::InvalidLiteral)?;
    Ok(Expr {
        inner: Expression::Value(value::Literal { span: None, inner }),
    })
}

/// Build a string literal without imposing a canonical-value payload limit.
pub fn string(value: &str) -> Result<Expr, TqlError> {
    literal_source(&serde_json::to_string(value).map_err(|_| TqlError::InvalidLiteral)?)
}

/// A named display-only scalar at a checked literal operand position.
pub fn literal_placeholder(name: &str) -> Result<Expr, TqlError> {
    variable(name)?;
    Ok(Expr {
        inner: Expression::Value(value::Literal {
            span: None,
            inner: value::ValueLiteral::String(StringLiteral {
                value: format!("{{{name}}}"),
            }),
        }),
    })
}

pub fn literal(value: &CanonicalValue) -> Result<Expr, TqlError> {
    let source = match value {
        CanonicalValue::String(value) => {
            serde_json::to_string(value.as_str()).map_err(|_| TqlError::InvalidLiteral)?
        }
        CanonicalValue::Long(value) => value.to_string(),
        CanonicalValue::Double(value) => {
            let mut source = value.get().to_string();
            if !source.contains(['.', 'e', 'E']) {
                source.push_str(".0");
            }
            source
        }
        CanonicalValue::Boolean(value) => value.to_string(),
        CanonicalValue::Date(value) => value.to_string(),
        CanonicalValue::DateTime(value) => value.to_string(),
        CanonicalValue::DateTimeTz(value) => match value.zone() {
            type_bridge_contract::temporal::TimeZoneDesignator::Named(name) => {
                format!("{} {name}", value.local())
            }
            _ => value.to_string(),
        },
        CanonicalValue::Decimal(value) => format!("{}dec", value.as_str()),
        CanonicalValue::Duration(value) => value.to_string(),
        // Each element as the exact double it widens to, as TypeDB prints
        // it; the debug form keeps the sign of zero and uses an exponent
        // where TypeQL's double literal takes one.
        CanonicalValue::Vector(value) => format!(
            "vector([{}], \"float32\")",
            value
                .elements()
                .map(|element| format!("{:?}", f64::from(element)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    let inner = typeql::parse_value(&source).map_err(|_| TqlError::InvalidLiteral)?;
    Ok(Expr {
        inner: Expression::Value(value::Literal { span: None, inner }),
    })
}

/// Retain the released assertion emitter's compact spelling for extreme doubles.
pub fn compact_literal(value: &CanonicalValue) -> Result<Expr, TqlError> {
    if let CanonicalValue::Double(value) = value {
        let absolute = value.get().abs();
        if absolute >= 1e21 || absolute != 0.0 && absolute < 1e-6 {
            return literal_source(&format!("{:e}", value.get()));
        }
    }
    literal(value)
}

pub fn function(name: &str, args: Vec<Expr>) -> Result<Expr, TqlError> {
    let name = if token::Function::NAMES.contains(&name) {
        expression::FunctionName::Builtin(expression::BuiltinFunctionName::new(
            None,
            token::Function::from(name),
        ))
    } else if name.contains("::")
        && name.split("::").all(|part| {
            typeql::common::identifier::is_valid_label(part)
                && Identifier::from(part).as_str_unreserved().is_ok()
        })
    {
        expression::FunctionName::Namespaced(expression::NamespacedFunctionName::new(
            None,
            name.to_owned(),
        ))
    } else {
        let ident = Identifier::from(name);
        if !typeql::common::identifier::is_valid_label(name) || ident.as_str_unreserved().is_err() {
            return Err(TqlError::InvalidIdentifier);
        }
        expression::FunctionName::Identifier(ident)
    };
    Ok(Expr {
        inner: Expression::Function(expression::FunctionCall::new(
            None,
            name,
            args.into_iter().map(|v| v.inner).collect(),
        )),
    })
}

pub fn arithmetic(left: Expr, operator: &str, right: Expr) -> Result<Expr, TqlError> {
    if !token::ArithmeticOperator::NAMES.contains(&operator) {
        return Err(TqlError::InvalidOperator);
    }
    let operation = Expression::Operation(Box::new(expression::Operation::new(
        token::ArithmeticOperator::from(operator),
        left.inner,
        right.inner,
    )));
    Ok(Expr {
        inner: Expression::Paren(Box::new(expression::Paren {
            span: None,
            inner: operation,
        })),
    })
}

fn comparison(operator: &str, rhs: Expr) -> Result<comparison::Comparison, TqlError> {
    if !token::Comparator::NAMES.contains(&operator) {
        return Err(TqlError::InvalidOperator);
    }
    Ok(comparison::Comparison {
        span: None,
        comparator: token::Comparator::from(operator),
        rhs: rhs.inner,
    })
}

pub fn compare(left: Expr, operator: &str, right: Expr) -> Result<Pattern, TqlError> {
    Ok(Pattern {
        inner: pattern::Pattern::Statement(statement::Statement::Comparison(
            comparison::ComparisonStatement::new(None, left.inner, comparison(operator, right)?),
        )),
    })
}

pub fn isa(name: &str, exact: bool) -> Result<Constraint, TqlError> {
    Ok(Constraint {
        inner: thing::Constraint::Isa(thing::isa::Isa::new(
            None,
            if exact {
                thing::isa::IsaKind::Exact
            } else {
                thing::isa::IsaKind::Subtype
            },
            type_ref(name)?,
            None,
        )),
    })
}

pub fn iid(value: &str) -> Result<Constraint, TqlError> {
    if !value
        .strip_prefix("0x")
        .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(TqlError::InvalidLiteral);
    }
    Ok(Constraint {
        inner: thing::Constraint::Iid(thing::Iid {
            span: None,
            iid: value.to_owned(),
        }),
    })
}

/// Display-only IID operand in a value-free inspection tree.
pub fn iid_placeholder(name: &str) -> Result<Constraint, TqlError> {
    variable(name)?;
    Ok(Constraint {
        inner: thing::Constraint::Iid(thing::Iid {
            span: None,
            iid: format!("{{{name}}}"),
        }),
    })
}

pub fn has(name: &str, value: Expr) -> Result<Constraint, TqlError> {
    let value = match value.inner {
        Expression::Variable(v) => thing::HasValue::Variable(v),
        v => thing::HasValue::Expression(v),
    };
    Ok(Constraint {
        inner: thing::Constraint::Has(thing::Has::new(
            None,
            Some(TypeRefAny::Type(type_ref(name)?)),
            value,
        )),
    })
}

pub fn has_comparison(name: &str, operator: &str, value: Expr) -> Result<Constraint, TqlError> {
    Ok(Constraint {
        inner: thing::Constraint::Has(thing::Has::new(
            None,
            Some(TypeRefAny::Type(type_ref(name)?)),
            thing::HasValue::Comparison(comparison(operator, value)?),
        )),
    })
}

pub(super) fn relation(players: Vec<(&str, &str)>) -> Result<thing::Relation, TqlError> {
    let role_players = players
        .into_iter()
        .map(|(role, player)| {
            Ok(thing::RolePlayer::Typed(
                TypeRefAny::Type(type_ref(role)?),
                variable(player)?,
            ))
        })
        .collect::<Result<_, TqlError>>()?;
    Ok(thing::Relation {
        span: None,
        role_players,
    })
}

pub fn links(players: Vec<(&str, &str)>) -> Result<Constraint, TqlError> {
    Ok(Constraint {
        inner: thing::Constraint::Links(thing::Links::new(None, relation(players)?)),
    })
}

pub fn thing(name: &str, constraints: Vec<Constraint>) -> Result<Pattern, TqlError> {
    Ok(Pattern {
        inner: pattern::Pattern::from(thing::Thing::new(
            None,
            thing::Head::Variable(variable(name)?),
            constraints.into_iter().map(|v| v.inner).collect(),
        )),
    })
}

pub fn let_value(names: &[&str], value: Expr, stream: bool) -> Result<Pattern, TqlError> {
    let lhs = names
        .iter()
        .map(|name| variable(name))
        .collect::<Result<_, _>>()?;
    let stmt = if stream {
        statement::Statement::InIterable(statement::InIterable {
            span: None,
            lhs,
            rhs: value.inner,
        })
    } else {
        statement::Statement::Assignment(statement::Assignment::new(
            None,
            statement::AssignmentPattern::Variables(lhs),
            value.inner,
        ))
    };
    Ok(Pattern {
        inner: pattern::Pattern::Statement(stmt),
    })
}

/// An optional conjunction in a match (`try { .. }`). A write's block is
/// [`write_optional`].
pub fn optional(patterns: Vec<Pattern>) -> Pattern {
    Pattern {
        inner: pattern::Pattern::Optional(pattern::Optional {
            span: None,
            patterns: patterns.into_iter().map(|v| v.inner).collect(),
        }),
    }
}
/// How the server's TypeDB line spells what it does with optional
/// variables: a write block, a match that reads one, a presence check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OptionalForm {
    /// Before TypeDB 3.15: a write block is `try { .. }`, a match reads an
    /// optional variable bare, presence is `$v == $v`.
    Try,
    /// TypeDB 3.15 and newer, which warn on the forms above: a write block
    /// is `if { isset $a; .. } then { .. }`, a block of a match that reads
    /// an optional variable starts with `isset`, presence is `isset $v`.
    /// The form without a server at hand.
    #[default]
    IsSet,
}

impl OptionalForm {
    /// The form `server` accepts; the newest line's form when no server
    /// version is known.
    pub fn for_server(server: Option<&crate::version::Version>) -> Self {
        use crate::version::{Feature, check_feature_supported};
        match server {
            Some(server) if check_feature_supported(Feature::IsSet, server).is_err() => Self::Try,
            _ => Self::IsSet,
        }
    }

    /// `isset $v;` for each guarded variable; `None` when nothing is guarded.
    fn conditions(guarded: &[&str]) -> Result<Option<Vec<WriteCondition>>, TqlError> {
        if guarded.is_empty() {
            return Ok(None);
        }
        guarded
            .iter()
            .map(|name| {
                Ok(WriteCondition::IsSet(statement::IsSet::new(
                    None,
                    vec![variable(name)?],
                )))
            })
            .collect::<Result<_, _>>()
            .map(Some)
    }
}

/// One item of an insert, put or update stage: a statement or a write block.
#[derive(Clone, Debug)]
pub struct WriteItem {
    inner: WritePattern,
}

/// A statement of a write stage. A write stage holds statements and write
/// blocks only; any other pattern (a match `try`, a negation, a disjunction,
/// a bare conjunction) has no write meaning.
pub fn write(pattern: Pattern) -> Result<WriteItem, TqlError> {
    match pattern.inner {
        pattern::Pattern::Statement(inner) => Ok(WriteItem {
            inner: WritePattern::Statement(inner),
        }),
        _ => Err(TqlError::InvalidShape),
    }
}

/// The write block of an insert or update: `pattern` runs only in the rows
/// where every `guarded` variable (each optional variable it reads) is set.
/// This is the one place that spells it; [`delete_optional`] is its delete
/// form. With nothing guarded, the `if` form is the statement itself.
pub fn write_optional(
    block: OptionalForm,
    guarded: &[&str],
    pattern: Pattern,
) -> Result<WriteItem, TqlError> {
    let pattern::Pattern::Statement(statement) = pattern.inner else {
        return Err(TqlError::InvalidShape);
    };
    let inner = match block {
        OptionalForm::Try => WritePattern::Optional(pattern::Optional {
            span: None,
            patterns: vec![pattern::Pattern::Statement(statement)],
        }),
        OptionalForm::IsSet => match OptionalForm::conditions(guarded)? {
            Some(conditions) => WritePattern::If(WritePatternIf::new(
                None,
                conditions,
                vec![WritePattern::Statement(statement)],
            )),
            None => WritePattern::Statement(statement),
        },
    };
    Ok(WriteItem { inner })
}
pub fn not(patterns: Vec<Pattern>) -> Pattern {
    Pattern {
        inner: pattern::Pattern::Negation(pattern::Negation {
            span: None,
            patterns: patterns.into_iter().map(|v| v.inner).collect(),
        }),
    }
}
pub fn or(branches: Vec<Vec<Pattern>>) -> Pattern {
    Pattern {
        inner: pattern::Pattern::Disjunction(pattern::Disjunction {
            span: None,
            branches: branches
                .into_iter()
                .map(|b| b.into_iter().map(|v| v.inner).collect())
                .collect(),
        }),
    }
}

pub fn match_stage(patterns: Vec<Pattern>) -> Stage {
    Stage {
        inner: stage::Stage::Match(stage::Match {
            span: None,
            patterns: patterns.into_iter().map(|v| v.inner).collect(),
        }),
    }
}

/// A match stage whose statements may read `optional`, the variables that
/// may be absent in a row (bound in an earlier `try`, an unset reduce
/// output, an optional input). In the [`OptionalForm::IsSet`] form each
/// block (the root, a `try`, a `not`, an `or` branch) whose own statements
/// read some of them starts with one `isset` naming them, the guard TypeDB
/// 3.15 injects (with a deprecation warning) when it is missing, so the
/// rows are the same. A presence check `$v == $v` on an optional variable
/// is that `isset`. The [`OptionalForm::Try`] form is the patterns as
/// given.
pub fn match_reading(form: OptionalForm, optional: &[&str], patterns: Vec<Pattern>) -> Stage {
    let patterns = patterns.into_iter().map(|pattern| pattern.inner).collect();
    Stage {
        inner: stage::Stage::Match(stage::Match {
            span: None,
            patterns: match form {
                OptionalForm::Try => patterns,
                OptionalForm::IsSet => isset_block(patterns, optional),
            },
        }),
    }
}

fn isset_block(block: Vec<pattern::Pattern>, optional: &[&str]) -> Vec<pattern::Pattern> {
    let mut read: Vec<Variable> = Vec::new();
    let mut note = |variable: &Variable| {
        if let Variable::Named { ident, .. } = variable
            && optional.contains(&ident.as_str_unchecked())
            && !read.iter().any(|seen| seen.name() == variable.name())
        {
            read.push(variable.clone());
        }
    };
    let mut output = Vec::with_capacity(block.len() + 1);
    for pattern in block {
        match pattern {
            pattern::Pattern::Statement(statement::Statement::IsSet(isset)) => {
                isset.variables.iter().for_each(&mut note);
            }
            pattern::Pattern::Statement(statement) => {
                if let statement::Statement::Comparison(comparison) = &statement
                    && let Some(variable) = presence(comparison, optional)
                {
                    note(variable);
                    continue;
                }
                statement_reads(&statement, &mut note);
                output.push(pattern::Pattern::Statement(statement));
            }
            pattern::Pattern::Conjunction(conjunction) => {
                output.push(pattern::Pattern::Conjunction(pattern::Conjunction {
                    span: None,
                    patterns: isset_block(conjunction.patterns, optional),
                }))
            }
            pattern::Pattern::Negation(negation) => {
                output.push(pattern::Pattern::Negation(pattern::Negation {
                    span: None,
                    patterns: isset_block(negation.patterns, optional),
                }))
            }
            pattern::Pattern::Optional(block) => {
                output.push(pattern::Pattern::Optional(pattern::Optional {
                    span: None,
                    patterns: isset_block(block.patterns, optional),
                }))
            }
            pattern::Pattern::Disjunction(disjunction) => {
                output.push(pattern::Pattern::Disjunction(pattern::Disjunction {
                    span: None,
                    branches: disjunction
                        .branches
                        .into_iter()
                        .map(|branch| isset_block(branch, optional))
                        .collect(),
                }))
            }
        }
    }
    if !read.is_empty() {
        output.insert(
            0,
            pattern::Pattern::Statement(statement::Statement::IsSet(statement::IsSet::new(
                None, read,
            ))),
        );
    }
    output
}

/// The variable of a presence check `$v == $v` on an optional variable.
fn presence<'a>(
    comparison: &'a comparison::ComparisonStatement,
    optional: &[&str],
) -> Option<&'a Variable> {
    match (&comparison.lhs, &comparison.comparison) {
        (
            Expression::Variable(left @ Variable::Named { ident, .. }),
            comparison::Comparison {
                comparator: token::Comparator::Eq,
                rhs: Expression::Variable(right),
                ..
            },
        ) if right.name() == left.name() && optional.contains(&ident.as_str_unchecked()) => {
            Some(left)
        }
        _ => None,
    }
}

/// Every variable `statement` reads; an assignment's targets are not read.
fn statement_reads(statement: &statement::Statement, note: &mut impl FnMut(&Variable)) {
    match statement {
        statement::Statement::Is(is) => {
            note(&is.lhs);
            note(&is.rhs);
        }
        statement::Statement::InIterable(iterable) => expression_reads(&iterable.rhs, note),
        statement::Statement::Comparison(comparison) => {
            expression_reads(&comparison.lhs, note);
            expression_reads(&comparison.comparison.rhs, note);
        }
        statement::Statement::Assignment(assignment) => expression_reads(&assignment.rhs, note),
        statement::Statement::IsSet(isset) => isset.variables.iter().for_each(note),
        statement::Statement::Thing(thing) => {
            match &thing.head {
                thing::Head::Variable(variable) => note(variable),
                thing::Head::Relation(type_, relation) => {
                    if let Some(TypeRef::Variable(variable)) = type_ {
                        note(variable);
                    }
                    relation_reads(relation, note);
                }
            }
            for constraint in &thing.constraints {
                match constraint {
                    thing::Constraint::Isa(isa) => {
                        if let TypeRef::Variable(variable) = &isa.type_ {
                            note(variable);
                        }
                        match &isa.constraint {
                            Some(thing::isa::IsaInstanceConstraint::Relation(relation)) => {
                                relation_reads(relation, note)
                            }
                            Some(thing::isa::IsaInstanceConstraint::Expression(expression)) => {
                                expression_reads(expression, note)
                            }
                            Some(thing::isa::IsaInstanceConstraint::Comparison(comparison)) => {
                                expression_reads(&comparison.rhs, note)
                            }
                            _ => {}
                        }
                    }
                    thing::Constraint::Iid(_) => {}
                    thing::Constraint::Has(has) => {
                        if let Some(TypeRefAny::Type(TypeRef::Variable(variable))) = &has.type_ {
                            note(variable);
                        }
                        match &has.value {
                            thing::HasValue::Variable(variable) => note(variable),
                            thing::HasValue::Expression(expression) => {
                                expression_reads(expression, note)
                            }
                            thing::HasValue::Comparison(comparison) => {
                                expression_reads(&comparison.rhs, note)
                            }
                        }
                    }
                    thing::Constraint::Links(links) => relation_reads(&links.relation, note),
                }
            }
        }
        statement::Statement::Type(type_) => {
            if let TypeRef::Variable(variable) = &type_.type_ {
                note(variable);
            }
        }
    }
}

fn relation_reads(relation: &thing::Relation, note: &mut impl FnMut(&Variable)) {
    for player in &relation.role_players {
        match player {
            thing::RolePlayer::Typed(role, variable) => {
                if let TypeRefAny::Type(TypeRef::Variable(role)) = role {
                    note(role);
                }
                note(variable);
            }
            thing::RolePlayer::Untyped(variable) => note(variable),
        }
    }
}

fn expression_reads(expression: &Expression, note: &mut impl FnMut(&Variable)) {
    match expression {
        Expression::Variable(variable) => note(variable),
        Expression::ListIndex(index) => {
            note(&index.variable);
            expression_reads(&index.index, note);
        }
        Expression::Function(call) => {
            for argument in &call.args {
                expression_reads(argument, note);
            }
        }
        Expression::Operation(operation) => {
            expression_reads(&operation.left, note);
            expression_reads(&operation.right, note);
        }
        Expression::Paren(paren) => expression_reads(&paren.inner, note),
        Expression::List(list) => {
            for item in &list.items {
                expression_reads(item, note);
            }
        }
        Expression::ListIndexRange(range) => {
            note(&range.var);
            expression_reads(&range.from, note);
            expression_reads(&range.to, note);
        }
        Expression::Value(_) | Expression::ScopedLabel(_) | Expression::Label(_) => {}
    }
}

fn write_patterns(items: Vec<WriteItem>) -> Vec<WritePattern> {
    items.into_iter().map(|item| item.inner).collect()
}
pub fn insert(items: Vec<WriteItem>) -> Stage {
    Stage {
        inner: stage::Stage::Insert(stage::Insert {
            span: None,
            patterns: write_patterns(items),
        }),
    }
}
pub fn put(items: Vec<WriteItem>) -> Stage {
    Stage {
        inner: stage::Stage::Put(stage::Put {
            span: None,
            patterns: write_patterns(items),
        }),
    }
}
pub fn update(items: Vec<WriteItem>) -> Stage {
    Stage {
        inner: stage::Stage::Update(stage::Update {
            span: None,
            patterns: write_patterns(items),
        }),
    }
}
pub fn delete_thing(name: &str) -> Result<Deletable, TqlError> {
    Ok(Deletable {
        inner: delete::Deletable::new(
            None,
            delete::DeletableKind::Concept {
                variable: variable(name)?,
            },
        ),
    })
}
pub fn delete_has(owner: &str, attribute: &str) -> Result<Deletable, TqlError> {
    Ok(Deletable {
        inner: delete::Deletable::new(
            None,
            delete::DeletableKind::Has {
                owner: variable(owner)?,
                attribute: variable(attribute)?,
            },
        ),
    })
}

/// Build `links ($role: $player, ...) of $relation`, which removes only the
/// listed role players from the relation bound to `relation`; the relation
/// and the players remain. `players` pairs a role label with a player
/// variable name, both without sigils.
pub fn delete_links(relation: &str, players: Vec<(&str, &str)>) -> Result<Deletable, TqlError> {
    Ok(Deletable {
        inner: delete::Deletable::new(
            None,
            delete::DeletableKind::Links {
                players: self::relation(players)?,
                relation: variable(relation)?,
            },
        ),
    })
}

/// The write block of a delete: see [`write_optional`].
pub fn delete_optional(
    block: OptionalForm,
    guarded: &[&str],
    item: Deletable,
) -> Result<Deletable, TqlError> {
    let kind = match block {
        OptionalForm::Try => delete::DeletableKind::Optional {
            deletables: vec![item.inner],
        },
        OptionalForm::IsSet => match OptionalForm::conditions(guarded)? {
            Some(conditions) => delete::DeletableKind::If {
                conditions,
                deletables: vec![item.inner],
            },
            None => return Ok(item),
        },
    };
    Ok(Deletable {
        inner: delete::Deletable::new(None, kind),
    })
}

pub fn delete(items: Vec<Deletable>) -> Stage {
    Stage {
        inner: stage::Stage::Delete(stage::Delete::new(
            None,
            items.into_iter().map(|v| v.inner).collect(),
        )),
    }
}

pub fn fetch_expr(value: Expr) -> FetchValue {
    FetchValue {
        inner: fetch::FetchSome::Single(fetch::FetchSingle::Expression(value.inner)),
    }
}
pub fn fetch_attributes(name: &str) -> Result<FetchValue, TqlError> {
    fetch_read_attributes(OptionalForm::Try, name, false)
}

/// `{ $name.* }` over a variable that may be absent in the row
/// (`optional`): see [`fetch_read`].
pub fn fetch_read_attributes(
    form: OptionalForm,
    name: &str,
    optional: bool,
) -> Result<FetchValue, TqlError> {
    Ok(FetchValue {
        inner: fetch::FetchSome::Object(fetch::FetchObject::new(
            None,
            fetch::FetchObjectBody::AttributesAll(fetched(form, name, optional)?),
        )),
    })
}

/// A fetch entry reading `name`. A variable that may be absent in the row
/// (`optional`) is read `$name?` in the [`OptionalForm::IsSet`] form, the
/// read TypeDB 3.15 and newer take without a deprecation warning; TypeDB
/// 3.14 reads it bare. Either answers null where it is absent.
pub fn fetch_read(form: OptionalForm, name: &str, optional: bool) -> Result<FetchValue, TqlError> {
    Ok(FetchValue {
        inner: fetch::FetchSome::Single(fetch::FetchSingle::Expression(Expression::Variable(
            fetched(form, name, optional)?,
        ))),
    })
}

/// A fetch entry `function($name)` (`iid`, `label`). Over a variable that
/// may be absent in the row, the [`OptionalForm::IsSet`] form computes it
/// in the match instead, as `let $value = function($name);`, which the
/// caller puts in the block that binds `name` (a `try`), and the entry
/// reads `$value?`: TypeDB 3.15 and newer warn on the call over an
/// optional variable, `function($name?)` included.
pub fn fetch_function(
    form: OptionalForm,
    function: &str,
    name: &str,
    optional: bool,
    value: &str,
) -> Result<(Option<Pattern>, FetchValue), TqlError> {
    let call = self::function(function, vec![var(name)?])?;
    if optional && form == OptionalForm::IsSet {
        Ok((
            Some(let_value(&[value], call, false)?),
            fetch_read(form, value, true)?,
        ))
    } else {
        Ok((None, fetch_expr(call)))
    }
}

fn fetched(form: OptionalForm, name: &str, optional: bool) -> Result<Variable, TqlError> {
    if !(optional && form == OptionalForm::IsSet) {
        return variable(name);
    }
    // typeql has no public constructor for the `?` marker; take it from a
    // parsed `$v?`.
    static MARKED: std::sync::LazyLock<Option<Variable>> = std::sync::LazyLock::new(|| {
        let query = typeql::parse_query("match let $v? = 1;").ok()?;
        let QueryStructure::Pipeline(pipeline) = query.structure else {
            return None;
        };
        let Some(stage::Stage::Match(stage::Match { patterns, .. })) =
            pipeline.stages.into_iter().next()
        else {
            return None;
        };
        let Some(pattern::Pattern::Statement(statement::Statement::Assignment(
            statement::Assignment {
                lhs: statement::AssignmentPattern::Variables(variables),
                ..
            },
        ))) = patterns.into_iter().next()
        else {
            return None;
        };
        variables.into_iter().next()
    });
    let (
        Variable::Named { ident, .. },
        Some(Variable::Named {
            optional: optional @ Some(_),
            ..
        }),
    ) = (variable(name)?, MARKED.clone())
    else {
        return Err(TqlError::InvalidShape);
    };
    Ok(Variable::Named {
        span: None,
        ident,
        optional,
    })
}
pub fn fetch(entries: Vec<(&str, FetchValue)>) -> Result<Stage, TqlError> {
    let entries = entries
        .into_iter()
        .map(|(key, value)| {
            Ok(fetch::FetchObjectEntry::new(
                None,
                StringLiteral {
                    value: serde_json::to_string(key).map_err(|_| TqlError::InvalidLiteral)?,
                },
                value.inner,
            ))
        })
        .collect::<Result<_, TqlError>>()?;
    Ok(Stage {
        inner: stage::Stage::Fetch(stage::Fetch::new(
            None,
            fetch::FetchObject::new(None, fetch::FetchObjectBody::Entries(entries)),
        )),
    })
}

pub fn select(names: &[&str]) -> Result<Stage, TqlError> {
    Ok(Stage {
        inner: stage::Stage::Operator(modifier::Operator::Select(modifier::Select::new(
            None,
            names
                .iter()
                .map(|name| variable(name))
                .collect::<Result<_, _>>()?,
        ))),
    })
}
pub fn sort(fields: &[(&str, bool)]) -> Result<Stage, TqlError> {
    let fields = fields
        .iter()
        .map(|(name, descending)| {
            Ok(modifier::OrderedVariable::new(
                None,
                variable(name)?,
                Some(if *descending {
                    token::Order::Desc
                } else {
                    token::Order::Asc
                }),
            ))
        })
        .collect::<Result<_, TqlError>>()?;
    Ok(Stage {
        inner: stage::Stage::Operator(modifier::Operator::Sort(modifier::Sort::new(None, fields))),
    })
}
/// Sort using the grammar's implicit ascending order.
pub fn sort_default(names: &[&str]) -> Result<Stage, TqlError> {
    let fields = names
        .iter()
        .map(|name| Ok(modifier::OrderedVariable::new(None, variable(name)?, None)))
        .collect::<Result<_, TqlError>>()?;
    Ok(Stage {
        inner: stage::Stage::Operator(modifier::Operator::Sort(modifier::Sort::new(None, fields))),
    })
}

pub fn offset(value: u64) -> Stage {
    Stage {
        inner: stage::Stage::Operator(modifier::Operator::Offset(modifier::Offset::new(
            None,
            IntegerLiteral {
                value: value.to_string(),
            },
        ))),
    }
}
pub fn limit(value: u64) -> Stage {
    Stage {
        inner: stage::Stage::Operator(modifier::Operator::Limit(modifier::Limit::new(
            None,
            IntegerLiteral {
                value: value.to_string(),
            },
        ))),
    }
}
pub fn count(target: &str, input: Option<&str>, group: &[&str]) -> Result<Stage, TqlError> {
    reduce_stage(vec![(target, reducer("count", input)?)], group)
}

pub fn reducer(name: &str, input: Option<&str>) -> Result<Reducer, TqlError> {
    let input = input.map(variable).transpose()?;
    let inner = match (name, input) {
        ("count", input) => reduce::Reducer::Count(reduce::Count::new(None, input)),
        ("list", Some(input)) => reduce::Reducer::Collect(reduce::Collect::new(
            None,
            token::ReduceOperatorCollect::List,
            input,
        )),
        (name, Some(input)) if token::ReduceOperatorStat::NAMES.contains(&name) => {
            reduce::Reducer::Stat(reduce::Stat::new(
                None,
                token::ReduceOperatorStat::from(name),
                input,
            ))
        }
        _ => return Err(TqlError::InvalidOperator),
    };
    Ok(Reducer { inner })
}

pub fn reduce_stage(assignments: Vec<(&str, Reducer)>, group: &[&str]) -> Result<Stage, TqlError> {
    let assignments = assignments
        .into_iter()
        .map(|(name, reducer)| {
            Ok(reduce::ReduceAssign {
                variable: variable(name)?,
                reducer: reducer.inner,
            })
        })
        .collect::<Result<_, TqlError>>()?;
    let groupby = if group.is_empty() {
        None
    } else {
        Some(
            group
                .iter()
                .map(|name| variable(name))
                .collect::<Result<_, _>>()?,
        )
    };
    Ok(Stage {
        inner: stage::Stage::Operator(modifier::Operator::Reduce(stage::Reduce::new(
            None,
            assignments,
            groupby,
        ))),
    })
}
pub fn given(columns: &[(&str, ValueTypeTag)]) -> Result<Stage, TqlError> {
    given_columns(columns.iter().map(|(name, domain)| (*name, *domain, false)))
}

/// Build a native given header retaining each scalar column's optionality.
pub fn given_nullable(columns: &[(&str, ValueTypeTag, bool)]) -> Result<Stage, TqlError> {
    given_columns(columns.iter().copied())
}

fn given_columns<'a>(
    columns: impl Iterator<Item = (&'a str, ValueTypeTag, bool)>,
) -> Result<Stage, TqlError> {
    let arguments = columns
        .map(|(name, domain, optional)| {
            let domain = if optional {
                NamedTypeAny::Optional(type_::NamedTypeOptional::new(
                    None,
                    builtin_named_type(domain),
                ))
            } else {
                builtin_value_type(domain)
            };
            Ok(Argument::new(None, variable(name)?, domain))
        })
        .collect::<Result<_, TqlError>>()?;
    Ok(Stage {
        inner: stage::Stage::Given(stage::Given::new(None, arguments)),
    })
}

pub fn pipeline(stages: Vec<Stage>) -> Query {
    pipeline_with_functions(Vec::new(), stages)
}

pub fn conjunction(patterns: Vec<Pattern>) -> Pattern {
    Pattern {
        inner: pattern::Pattern::Conjunction(pattern::Conjunction {
            span: None,
            patterns: patterns.into_iter().map(|value| value.inner).collect(),
        }),
    }
}

pub fn distinct() -> Stage {
    Stage {
        inner: stage::Stage::Operator(modifier::Operator::Distinct(modifier::Distinct::new(None))),
    }
}

pub fn identity(left: &str, right: &str) -> Result<Pattern, TqlError> {
    Ok(Pattern {
        inner: pattern::Pattern::Statement(statement::Statement::Is(statement::Is {
            span: None,
            lhs: variable(left)?,
            rhs: variable(right)?,
        })),
    })
}

pub fn subtype(name: &str, parent: &str) -> Result<Pattern, TqlError> {
    use statement::type_::{Constraint, ConstraintBase, Sub, SubKind, Type};
    Ok(Pattern {
        inner: pattern::Pattern::Statement(statement::Statement::Type(Type::new(
            None,
            None,
            type_ref(name)?,
            vec![Constraint::new(
                None,
                ConstraintBase::Sub(Sub::new(None, SubKind::Transitive, type_ref(parent)?)),
                vec![],
            )],
        ))),
    })
}

pub fn isa_value(name: &str, exact: bool, value: Expr) -> Result<Constraint, TqlError> {
    let mut result = isa(name, exact)?;
    let thing::Constraint::Isa(isa) = &mut result.inner else {
        unreachable!()
    };
    isa.constraint = Some(match value.inner {
        Expression::Value(value) => thing::isa::IsaInstanceConstraint::Value(value),
        value => thing::isa::IsaInstanceConstraint::Expression(value),
    });
    Ok(result)
}

pub fn isa_relation(name: &str, players: Vec<(&str, &str)>) -> Result<Constraint, TqlError> {
    let mut result = isa(name, false)?;
    let thing::Constraint::Isa(isa) = &mut result.inner else {
        unreachable!()
    };
    isa.constraint = Some(thing::isa::IsaInstanceConstraint::Relation(relation(
        players,
    )?));
    Ok(result)
}

pub fn anonymous_relation(
    players: Vec<(&str, &str)>,
    constraints: Vec<Constraint>,
) -> Result<Pattern, TqlError> {
    Ok(Pattern {
        inner: pattern::Pattern::from(thing::Thing::new(
            None,
            thing::Head::Relation(None, relation(players)?),
            constraints.into_iter().map(|value| value.inner).collect(),
        )),
    })
}

pub fn fetch_attribute(owner: &str, name: &str, list: bool) -> Result<FetchValue, TqlError> {
    let attribute = fetch::FetchAttribute {
        span: None,
        owner: variable(owner)?,
        attribute: TypeRefAny::Type(type_ref(name)?),
    };
    Ok(FetchValue {
        inner: if list {
            fetch::FetchSome::List(fetch::FetchList::new(
                None,
                fetch::FetchStream::Attribute(attribute),
            ))
        } else {
            fetch::FetchSome::Single(fetch::FetchSingle::Attribute(attribute))
        },
    })
}

pub fn typed_literal(value: &crate::ast::TypedLiteral) -> Result<Expr, TqlError> {
    use crate::ast::TypedLiteral as L;
    let source = match value {
        L::String(value) => serde_json::to_string(value).map_err(|_| TqlError::InvalidLiteral)?,
        L::Long(value) => value.to_string(),
        L::Double(value) if value.is_finite() => {
            let s = value.to_string();
            if s.contains(['.', 'e', 'E']) {
                s
            } else {
                format!("{s}.0")
            }
        }
        L::Double(_) => return Err(TqlError::InvalidLiteral),
        L::Boolean(value) => value.to_string(),
        L::Decimal(value) => format!("{}dec", value.strip_suffix("dec").unwrap_or(value)),
        L::Date(value) | L::DateTime(value) | L::DateTimeTz(value) | L::Duration(value) => {
            value.clone()
        }
    };
    Ok(Expr {
        inner: Expression::Value(value::Literal {
            span: None,
            inner: typeql::parse_value(&source).map_err(|_| TqlError::InvalidLiteral)?,
        }),
    })
}

pub fn fetch_object(entries: Vec<(&str, FetchValue)>) -> Result<FetchValue, TqlError> {
    let Stage {
        inner: stage::Stage::Fetch(value),
    } = fetch(entries)?
    else {
        unreachable!()
    };
    Ok(FetchValue {
        inner: fetch::FetchSome::Object(value.object),
    })
}
pub fn fetch_subquery(stages: Vec<Stage>) -> FetchValue {
    FetchValue {
        inner: fetch::FetchSome::List(fetch::FetchList {
            span: None,
            stream: fetch::FetchStream::SubQueryFetch(
                stages.into_iter().map(|v| v.inner).collect(),
            ),
        }),
    }
}

/// Render a validated adapter pattern fragment through official Display.
pub fn render_pattern(value: &Pattern) -> Result<String, TqlError> {
    let mut value = value.clone();
    if let Some(construct) = super::render_guard::prepare_pattern(&mut value.inner) {
        return Err(TqlError::Unsupported { construct });
    }
    Ok(value.inner.to_string())
}

node!(
    FunctionDefinition,
    typeql::schema::definable::function::Function
);

pub fn require(names: &[&str]) -> Result<Stage, TqlError> {
    Ok(Stage {
        inner: stage::Stage::Operator(modifier::Operator::Require(modifier::Require::new(
            None,
            names
                .iter()
                .map(|name| variable(name))
                .collect::<Result<_, _>>()?,
        ))),
    })
}

pub fn function_definition(
    name: &str,
    arguments: &[(&str, &str)],
    output: ValueTypeTag,
    stages: Vec<Stage>,
    result: Reducer,
) -> Result<FunctionDefinition, TqlError> {
    use typeql::schema::definable::function as f;
    let ident = Identifier::from(name);
    if !typeql::common::identifier::is_valid_label(name) || ident.as_str_unreserved().is_err() {
        return Err(TqlError::InvalidIdentifier);
    }
    let arguments = arguments
        .iter()
        .map(|(name, label)| {
            Ok(Argument::new(
                None,
                variable(name)?,
                NamedTypeAny::Simple(NamedType::Label(
                    typeql::parse_label(label).map_err(|_| TqlError::InvalidIdentifier)?,
                )),
            ))
        })
        .collect::<Result<_, TqlError>>()?;
    let output = builtin_value_type(output);
    Ok(FunctionDefinition {
        inner: f::Function::new(
            None,
            f::Signature {
                span: None,
                ident,
                args: arguments,
                output: f::Output::Single(f::Single::new(None, vec![output])),
            },
            vec![],
            f::FunctionBlock::new(
                None,
                stages.into_iter().map(|stage| stage.inner).collect(),
                f::ReturnStatement::Reduce(f::ReturnReduction::Value(vec![result.inner], None)),
            ),
            String::new(),
        ),
    })
}

pub fn pipeline_with_functions(functions: Vec<FunctionDefinition>, stages: Vec<Stage>) -> Query {
    Query::from_ast(typeql::Query {
        span: None,
        structure: QueryStructure::Pipeline(query::Pipeline::new(
            None,
            functions
                .into_iter()
                .map(|function| query::pipeline::Preamble {
                    span: None,
                    function: function.inner,
                })
                .collect(),
            stages.into_iter().map(|stage| stage.inner).collect(),
        )),
        has_explicit_end: false,
    })
}

pub fn fetch_stream(stages: Vec<Stage>, names: &[&str]) -> Result<FetchValue, TqlError> {
    use typeql::schema::definable::function as f;
    if names.is_empty() {
        return Err(TqlError::InvalidShape);
    }
    Ok(FetchValue {
        inner: fetch::FetchSome::List(fetch::FetchList::new(
            None,
            fetch::FetchStream::SubQueryFunctionBlock(f::FunctionBlock::new(
                None,
                stages.into_iter().map(|stage| stage.inner).collect(),
                f::ReturnStatement::Stream(f::ReturnStream {
                    span: None,
                    vars: names
                        .iter()
                        .map(|name| variable(name))
                        .collect::<Result<_, _>>()?,
                }),
            )),
        )),
    })
}

/// A fetch entry `( ..; return first $name; )`: one value read by its own
/// pipeline for each row. A match stage before the fetch would see equal
/// rows once; this entry keeps every row.
pub fn fetch_first(stages: Vec<Stage>, name: &str) -> Result<FetchValue, TqlError> {
    use typeql::schema::definable::function as f;
    Ok(FetchValue {
        inner: fetch::FetchSome::Single(fetch::FetchSingle::FunctionBlock(f::FunctionBlock::new(
            None,
            stages.into_iter().map(|stage| stage.inner).collect(),
            f::ReturnStatement::Single(f::ReturnSingle::new(
                None,
                f::SingleSelector::First,
                vec![variable(name)?],
            )),
        ))),
    })
}

fn builtin_value_type(domain: ValueTypeTag) -> NamedTypeAny {
    NamedTypeAny::Simple(builtin_named_type(domain))
}

pub(super) fn builtin_named_type(domain: ValueTypeTag) -> NamedType {
    let spelling = match domain {
        ValueTypeTag::Long => "integer".into(),
        ValueTypeTag::DateTimeTz => "datetime-tz".into(),
        ValueTypeTag::Vector { length } => {
            return NamedType::Vector(type_::VectorType::new(
                None,
                value::IntegerLiteral {
                    value: length.to_string(),
                },
                token::VectorPrecision::Float32,
            ));
        }
        other => other.as_str(),
    };
    NamedType::BuiltinValueType(type_::BuiltinValueType::new(
        None,
        token::ValueType::from(&*spelling),
    ))
}

/// Derive read-only count views without modifying a carried copy statement.
pub fn backfill_count_views(source: &str) -> Result<(Query, Query), TqlError> {
    let query = super::parse(source)?;
    if query.inner.has_explicit_end {
        return Err(TqlError::InvalidShape);
    }
    let QueryStructure::Pipeline(mut pipeline) = query.inner.structure else {
        return Err(TqlError::InvalidShape);
    };
    if !pipeline.preambles.is_empty() || pipeline.stages.len() != 2 {
        return Err(TqlError::InvalidShape);
    }
    let stage::Stage::Insert(insert) = pipeline.stages.pop().unwrap() else {
        return Err(TqlError::InvalidShape);
    };
    let stage::Stage::Match(matched) = pipeline.stages.pop().unwrap() else {
        return Err(TqlError::InvalidShape);
    };
    let [WritePattern::Statement(statement::Statement::Thing(destination))] =
        insert.patterns.as_slice()
    else {
        return Err(TqlError::InvalidShape);
    };
    let thing::Head::Variable(owner) = &destination.head else {
        return Err(TqlError::InvalidShape);
    };
    let [thing::Constraint::Has(destination)] = destination.constraints.as_slice() else {
        return Err(TqlError::InvalidShape);
    };
    let Some(destination_type) = &destination.type_ else {
        return Err(TqlError::InvalidShape);
    };
    let mut guards = 0;
    let mut total = Vec::new();
    for candidate in &matched.patterns {
        let is_guard = match candidate {
            pattern::Pattern::Negation(negation) => match negation.patterns.as_slice() {
                [pattern::Pattern::Statement(statement::Statement::Thing(guard))] => {
                    match (&guard.head, guard.constraints.as_slice()) {
                        (thing::Head::Variable(guard_owner), [thing::Constraint::Has(has)]) => {
                            guard_owner.name() == owner.name()
                                && owner.name().is_some()
                                && matches!(has.value, thing::HasValue::Variable(_))
                                && has.type_.as_ref().is_some_and(|name| {
                                    name.to_string() == destination_type.to_string()
                                })
                        }
                        _ => false,
                    }
                }
                _ => false,
            },
            _ => false,
        };
        if is_guard {
            guards += 1;
        } else {
            total.push(Pattern {
                inner: candidate.clone(),
            });
        }
    }
    if guards > 1 {
        return Err(TqlError::InvalidShape);
    }
    let guarded = matched
        .patterns
        .into_iter()
        .map(|inner| Pattern { inner })
        .collect();
    Ok((
        self::pipeline(vec![match_stage(guarded), count("c", None, &[])?]),
        self::pipeline(vec![match_stage(total), count("c", None, &[])?]),
    ))
}

/// Render an opaque expression using the official AST display form.
pub fn render_expression(value: &Expr) -> String {
    let mut expression = value.inner.clone();
    super::render_guard::prepare_expression(&mut expression);
    expression.to_string()
}

/// Build an instance pattern with a concrete type and ownership fields.
pub fn entity(name: &str, kind: &str, fields: Vec<(&str, Expr)>) -> Result<Pattern, TqlError> {
    let mut constraints = vec![isa(kind, false)?];
    for (name, value) in fields {
        constraints.push(has(name, value)?);
    }
    thing(name, constraints)
}

/// Render an internal probe tag without allowing another TypeQL statement.
pub fn render_commented(query: &Query, comment: &str) -> Result<String, TqlError> {
    if comment.contains(['\n', '\r']) {
        return Err(TqlError::InvalidShape);
    }
    Ok(format!("# {comment}\n{}", super::render(query)?))
}

/// Join already-rendered complete queries for retained document-returning APIs.
pub fn render_query_document(queries: &[String]) -> String {
    queries.join("\n\n")
}

/// Parse a fragment as exactly one official TypeQL match stage.
pub fn parse_patterns(source: &str) -> Result<Vec<Pattern>, TqlError> {
    let source = source.trim().trim_end_matches(';');
    let query = super::parse(&format!("match {source};"))?;
    if query.inner.has_explicit_end {
        return Err(TqlError::InvalidShape);
    }
    let QueryStructure::Pipeline(mut pipeline) = query.inner.structure else {
        return Err(TqlError::InvalidShape);
    };
    if !pipeline.preambles.is_empty() || pipeline.stages.len() != 1 {
        return Err(TqlError::InvalidShape);
    }
    let stage::Stage::Match(value) = pipeline.stages.remove(0) else {
        return Err(TqlError::InvalidShape);
    };
    Ok(value
        .patterns
        .into_iter()
        .map(|inner| Pattern { inner })
        .collect())
}

/// Lower a scalar from a binding's JSON value and declared TypeDB type.
pub fn literal_from_json(value: &serde_json::Value, value_type: &str) -> Result<Expr, TqlError> {
    if ![
        "string",
        "long",
        "integer",
        "double",
        "decimal",
        "boolean",
        "date",
        "datetime",
        "datetime-tz",
        "datetime_tz",
        "duration",
    ]
    .contains(&value_type)
    {
        return Err(TqlError::InvalidLiteral);
    }
    let source = match value {
        serde_json::Value::String(text) if value_type == "string" => {
            serde_json::to_string(text).map_err(|_| TqlError::InvalidLiteral)?
        }
        serde_json::Value::String(text) if value_type == "decimal" => {
            format!("{}dec", text.strip_suffix("dec").unwrap_or(text))
        }
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Number(number) if value_type == "decimal" => {
            format!("{number}dec")
        }
        serde_json::Value::Number(number) if value_type == "double" => {
            let mut source = number.to_string();
            if !source.contains(['.', 'e', 'E']) {
                source.push_str(".0");
            }
            source
        }
        serde_json::Value::Number(number) => number.to_string(),
        serde_json::Value::Bool(value) => value.to_string(),
        _ => return Err(TqlError::InvalidLiteral),
    };
    let inner = typeql::parse_value(&source).map_err(|_| TqlError::InvalidLiteral)?;
    use typeql::value::ValueLiteral as Literal;
    let matches_domain = matches!(
        (value_type, &inner),
        ("string", Literal::String(_))
            | ("long" | "integer", Literal::Integer(_))
            | ("double", Literal::Double(_))
            | ("decimal", Literal::Decimal(_))
            | ("boolean", Literal::Boolean(_))
            | ("date", Literal::Date(_))
            | ("datetime", Literal::DateTime(_))
            | ("datetime-tz" | "datetime_tz", Literal::DateTimeTz(_))
            | ("duration", Literal::Duration(_))
    );
    if !matches_domain {
        return Err(TqlError::InvalidLiteral);
    }
    Ok(Expr {
        inner: Expression::Value(typeql::value::Literal { span: None, inner }),
    })
}
