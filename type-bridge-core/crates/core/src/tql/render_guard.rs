use super::UnsupportedConstruct;
use typeql::{
    Annotation, Expression,
    pattern::Pattern,
    query::{
        QueryStructure,
        schema::SchemaQuery,
        stage::{
            Stage,
            delete::{Deletable, DeletableKind},
            fetch::{FetchObjectBody, FetchSingle, FetchSome, FetchStream},
            write_pattern::{WriteCondition, WritePattern},
        },
    },
    schema::definable::Definable,
    statement::{
        AssignmentPattern, Statement,
        thing::{
            Constraint, HasValue,
            isa::{Isa, IsaInstanceConstraint},
        },
    },
    value::{DateTimeTZLiteral, Literal, TimeZone, ValueLiteral},
};

/// Retain the lexical separator missing from typeql value.rs:311–315.
/// Remove this compatibility formatter when upstream IANA Display is fixed.
fn render_datetime_tz_iana_literal(value: &mut DateTimeTZLiteral) {
    if let TimeZone::IANA(zone) = &mut value.timezone
        && !zone.starts_with(' ')
    {
        zone.insert(0, ' ');
    }
}

pub(super) fn prepare(query: &mut typeql::Query) -> (Option<UnsupportedConstruct>, usize) {
    let mut visitor = Prepare {
        pattern_nodes: 0,
        inspection_position: None,
        unsupported: query
            .has_explicit_end
            .then_some(UnsupportedConstruct::ExplicitEnd),
    };
    match &mut query.structure {
        QueryStructure::Pipeline(pipeline) => {
            for preamble in &mut pipeline.preambles {
                visitor.annotations(&mut preamble.function.annotations);
                visitor.stages(&mut preamble.function.block.stages);
            }
            visitor.stages(&mut pipeline.stages);
        }
        QueryStructure::Schema(schema) => {
            let definables = match schema {
                SchemaQuery::Define(query) => &mut query.definables,
                SchemaQuery::Redefine(query) => {
                    if query.definables.len() > 1 {
                        visitor
                            .unsupported
                            .get_or_insert(UnsupportedConstruct::RedefineSequence);
                    }
                    &mut query.definables
                }
                SchemaQuery::Undefine(_) => return (visitor.unsupported, visitor.pattern_nodes),
            };
            for definable in definables {
                match definable {
                    Definable::TypeRename(_) | Definable::RoleTypeRename(_) => {
                        visitor
                            .unsupported
                            .get_or_insert(UnsupportedConstruct::SchemaRename);
                    }
                    Definable::Function(function) => {
                        visitor.annotations(&mut function.annotations);
                        visitor.stages(&mut function.block.stages);
                    }
                    Definable::Struct(value) => {
                        visitor.annotations(&mut value.annotations);
                        for field in &mut value.fields {
                            visitor.annotations(&mut field.annotations);
                        }
                    }
                    Definable::TypeDeclaration(value) => {
                        visitor.annotations(&mut value.annotations);
                        for capability in &mut value.capabilities {
                            visitor.annotations(&mut capability.annotations);
                        }
                    }
                }
            }
        }
    }
    (visitor.unsupported, visitor.pattern_nodes)
}

struct Prepare {
    pattern_nodes: usize,
    inspection_position: Option<usize>,
    unsupported: Option<UnsupportedConstruct>,
}
impl Prepare {
    fn placeholder(&mut self, role: &str) -> Option<String> {
        let index = self.inspection_position.as_mut()?;
        let name = format!("{{{role}_{index}}}");
        *index += 1;
        Some(name)
    }

    fn stages(&mut self, items: &mut [Stage]) {
        for stage in items {
            match stage {
                Stage::Match(value) => self.patterns(&mut value.patterns),
                Stage::Insert(value) => self.write_patterns(&mut value.patterns),
                Stage::Update(value) => self.write_patterns(&mut value.patterns),
                Stage::Put(value) => self.write_patterns(&mut value.patterns),
                Stage::Delete(value) => self.deletables(&mut value.deletables),
                Stage::Fetch(value) => self.object(&mut value.object.body),
                Stage::Given(_) | Stage::Operator(_) => {}
            }
        }
    }

    fn patterns(&mut self, items: &mut [Pattern]) {
        self.pattern_nodes += items.len();
        for pattern in items {
            match pattern {
                Pattern::Conjunction(value) => self.patterns(&mut value.patterns),
                Pattern::Negation(value) => self.patterns(&mut value.patterns),
                Pattern::Optional(value) => self.patterns(&mut value.patterns),
                Pattern::Disjunction(value) => {
                    for branch in &mut value.branches {
                        self.patterns(branch);
                    }
                }
                Pattern::Statement(statement) => self.statement(statement),
            }
        }
    }

    fn write_patterns(&mut self, items: &mut [WritePattern]) {
        self.pattern_nodes += items.len();
        for pattern in items {
            match pattern {
                WritePattern::Statement(statement) => self.statement(statement),
                WritePattern::Optional(value) => self.patterns(&mut value.patterns),
                WritePattern::If(value) => {
                    self.conditions(&mut value.conditions);
                    self.write_patterns(&mut value.then);
                }
            }
        }
    }

    /// Deleted items name only variables; a write block's conditions are
    /// the one place a delete stage can hold a literal.
    fn deletables(&mut self, items: &mut [Deletable]) {
        for item in items {
            match &mut item.kind {
                DeletableKind::Optional { deletables } => self.deletables(deletables),
                DeletableKind::If {
                    conditions,
                    deletables,
                } => {
                    self.conditions(conditions);
                    self.deletables(deletables);
                }
                DeletableKind::Has { .. }
                | DeletableKind::Links { .. }
                | DeletableKind::Concept { .. } => {}
            }
        }
    }

    /// A block's conditions are not pattern nodes: an `if` block counts as
    /// the `try` block it replaces.
    fn conditions(&mut self, items: &mut [WriteCondition]) {
        for condition in items {
            match condition {
                WriteCondition::Comparison(value) => {
                    self.expression(&mut value.lhs);
                    self.expression(&mut value.comparison.rhs);
                }
                WriteCondition::Isa { isa, .. } => self.isa(isa),
                WriteCondition::IsSet(_) => {}
            }
        }
    }

    fn isa(&mut self, value: &mut Isa) {
        match &mut value.constraint {
            Some(IsaInstanceConstraint::Value(value) | IsaInstanceConstraint::Struct(value)) => {
                self.literal(value)
            }
            Some(IsaInstanceConstraint::Expression(value)) => self.expression(value),
            Some(IsaInstanceConstraint::Comparison(value)) => self.expression(&mut value.rhs),
            Some(IsaInstanceConstraint::Relation(_)) | None => {}
        }
    }

    fn statement(&mut self, statement: &mut Statement) {
        match statement {
            Statement::Assignment(value) => {
                if matches!(value.lhs, AssignmentPattern::Deconstruct(_)) {
                    // Upstream statement/mod.rs:151 calls todo!() for this variant.
                    self.unsupported
                        .get_or_insert(UnsupportedConstruct::StructDestructuring);
                }
                self.expression(&mut value.rhs);
            }
            Statement::InIterable(value) => self.expression(&mut value.rhs),
            Statement::Comparison(value) => {
                self.expression(&mut value.lhs);
                self.expression(&mut value.comparison.rhs);
            }
            Statement::Thing(value) => {
                for constraint in &mut value.constraints {
                    match constraint {
                        Constraint::Isa(value) => self.isa(value),
                        Constraint::Has(value) => match &mut value.value {
                            HasValue::Expression(value) => self.expression(value),
                            HasValue::Comparison(value) => self.expression(&mut value.rhs),
                            HasValue::Variable(_) => {}
                        },
                        Constraint::Iid(value) => {
                            if !value.iid.starts_with('{')
                                && let Some(name) = self.placeholder("iid")
                            {
                                value.iid = name;
                            }
                        }
                        Constraint::Links(_) => {}
                    }
                }
            }
            Statement::Type(value) => {
                for constraint in &mut value.constraints {
                    self.annotations(&mut constraint.annotations);
                }
            }
            Statement::Is(_) | Statement::IsSet(_) => {}
        }
    }

    fn expression(&mut self, value: &mut Expression) {
        match value {
            Expression::Value(value) => self.literal(value),
            Expression::Function(value) => {
                for argument in &mut value.args {
                    self.expression(argument);
                }
            }
            Expression::Operation(value) => {
                self.expression(&mut value.left);
                self.expression(&mut value.right);
            }
            Expression::Paren(value) => self.expression(&mut value.inner),
            Expression::List(value) => {
                for item in &mut value.items {
                    self.expression(item);
                }
            }
            Expression::ListIndex(value) => self.expression(&mut value.index),
            Expression::ListIndexRange(value) => {
                self.expression(&mut value.from);
                self.expression(&mut value.to);
            }
            Expression::Variable(_) | Expression::Label(_) | Expression::ScopedLabel(_) => {}
        }
    }

    fn literal(&mut self, literal: &mut Literal) {
        // The inspection builder emits a bare brace token. A provider string
        // retains its lexical quotes, including a string containing braces.
        if matches!(&literal.inner, ValueLiteral::String(s) if s.value.starts_with('{')) {
            return;
        }
        if let Some(value) = self.placeholder("value") {
            literal.inner = ValueLiteral::String(typeql::value::StringLiteral { value });
        } else if let ValueLiteral::DateTimeTz(value) = &mut literal.inner {
            render_datetime_tz_iana_literal(value);
        }
    }

    fn annotations(&mut self, annotations: &mut [Annotation]) {
        for annotation in annotations {
            match annotation {
                Annotation::Range(value) => {
                    if let Some(value) = &mut value.min {
                        self.literal(value);
                    }
                    if let Some(value) = &mut value.max {
                        self.literal(value);
                    }
                }
                Annotation::Values(value) => {
                    for value in &mut value.values {
                        self.literal(value);
                    }
                }
                _ => {}
            }
        }
    }

    fn object(&mut self, body: &mut FetchObjectBody) {
        if let FetchObjectBody::Entries(entries) = body {
            for entry in entries {
                match &mut entry.value {
                    FetchSome::Object(value) => self.object(&mut value.body),
                    FetchSome::Single(FetchSingle::FunctionBlock(value)) => {
                        self.stages(&mut value.stages)
                    }
                    FetchSome::Single(FetchSingle::Expression(value)) => self.expression(value),
                    FetchSome::Single(FetchSingle::Attribute(_)) => {}
                    FetchSome::List(value) => match &mut value.stream {
                        FetchStream::SubQueryFetch(value) => self.stages(value),
                        FetchStream::SubQueryFunctionBlock(value) => self.stages(&mut value.stages),
                        FetchStream::Function(value) => {
                            for argument in &mut value.args {
                                self.expression(argument);
                            }
                        }
                        FetchStream::Attribute(_) => {}
                    },
                }
            }
        }
    }
}

pub(super) fn prepare_pattern(pattern: &mut Pattern) -> Option<UnsupportedConstruct> {
    let mut visitor = Prepare {
        pattern_nodes: 0,
        unsupported: None,
        inspection_position: None,
    };
    visitor.patterns(std::slice::from_mut(pattern));
    visitor.unsupported
}

pub(super) fn prepare_expression(value: &mut Expression) {
    Prepare {
        pattern_nodes: 0,
        unsupported: None,
        inspection_position: None,
    }
    .expression(value);
}

/// Render only the typed data pipeline admitted by the staged plan validator.
pub(super) fn inspection(query: &mut typeql::Query) -> Option<String> {
    let QueryStructure::Pipeline(pipeline) = &mut query.structure else {
        return None;
    };
    let mut visitor = Prepare {
        pattern_nodes: 0,
        unsupported: None,
        inspection_position: Some(0),
    };
    for preamble in &mut pipeline.preambles {
        visitor.annotations(&mut preamble.function.annotations);
        visitor.stages(&mut preamble.function.block.stages);
    }
    visitor.stages(&mut pipeline.stages);
    visitor.unsupported.is_none().then(|| query.to_string())
}
