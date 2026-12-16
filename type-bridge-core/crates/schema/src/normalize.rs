use std::collections::{BTreeMap, BTreeSet};

use type_bridge_contract::capability::{CapabilityId, CapabilitySet};
use type_bridge_contract::codec::FormatVersion;
use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::error_code::ErrorCode;
use type_bridge_contract::id::{
    AttributeId, FunctionId, Label, RoleId, StructId, TypeId, TypeKind,
};
use type_bridge_contract::schema::{
    AnnotationFact, AnnotationFactId, AnnotationKindId, AnnotationSubjectId, CanonicalValueRange,
    CanonicalValueSet, CollectionMode, DeclaredSchema, DocText, FunctionBody, FunctionFact,
    FunctionParameter, FunctionReturnElement, FunctionReturnMode, FunctionSignature, OwnsFact,
    OwnsFactId, PlaysFact, PlaysFactId, RegexPattern, RelatesFact, RelatesFactId,
    SchemaAnnotationValue, SchemaDiagnostic, SchemaDiagnostics, SchemaFact, SchemaFactId,
    SourceSpan, SourcedSchemaFact, StructFact, StructField, SubFact, SubFactId, TypeFact,
    TypeReference, ValueFact, ValueFactId, VectorIndex,
};
use type_bridge_contract::temporal::{CanonicalDate, CanonicalDateTime, CanonicalDuration};
use type_bridge_contract::value::{
    CanonicalDouble, CanonicalString, CanonicalValue, Cardinality, DecimalValue, ValueTypeTag,
};

use crate::parse_provider_datetime_tz;
use crate::{
    FactAssembler, SchemaDocument, SchemaDocumentSet, YamlMapping, YamlNode, YamlScalar,
    YamlScalarStyle,
};

/// Exact discriminator for the first YAML Schema V2 document grammar.
pub const SCHEMA_V2_FORMAT: &str = "typebridge.schema/v2";

/// Normalize a lossless document set into provider-independent direct facts.
pub fn normalize_documents(
    documents: &SchemaDocumentSet,
) -> Result<DeclaredSchema, SchemaDiagnostics> {
    if documents.is_empty() {
        return Err(error(
            ErrorCode::EMPTY_SCHEMA_DOCUMENT_SET,
            "a schema document set must contain at least one document",
            None,
        ));
    }

    let mut normalizer = Normalizer::default();
    for (_, document) in documents.iter() {
        normalizer.normalize_document(document)?;
    }
    normalizer.finish()
}

#[derive(Default)]
struct Normalizer {
    facts: Vec<SourcedSchemaFact>,
    pending: Vec<PendingAnnotation>,
    pending_relates: Vec<PendingRelates>,
    pending_plays: Vec<YamlNode>,
    capabilities: CapabilitySet,
    capability_sources: BTreeMap<CapabilityId, SourceSpan>,
    type_labels: BTreeMap<String, (TypeId, SourceSpan)>,
}

impl Normalizer {
    fn normalize_document(&mut self, document: &SchemaDocument) -> Result<(), SchemaDiagnostics> {
        let root = document.root();
        check_keys(
            root,
            &[
                "format",
                "capabilities",
                "attributes",
                "entities",
                "relations",
                "plays",
                "functions",
                "structs",
                "extensions",
            ],
        )?;

        let format = required_entry(root, "format")?;
        let format = scalar(format.value())?;
        if format.value() != SCHEMA_V2_FORMAT {
            return Err(error(
                ErrorCode::UNSUPPORTED_SCHEMA_DOCUMENT_FORMAT,
                format!("schema document format must be exactly `{SCHEMA_V2_FORMAT}`"),
                Some(format.span().clone()),
            ));
        }

        if let Some(entry) = entry(root, "capabilities") {
            self.normalize_capabilities(entry.value())?;
        }
        if let Some(entry) = entry(root, "extensions") {
            self.normalize_extensions(entry.value())?;
        }

        self.normalize_type_section(root, "attributes", TypeKind::Attribute)?;
        self.normalize_type_section(root, "entities", TypeKind::Entity)?;
        self.normalize_type_section(root, "relations", TypeKind::Relation)?;

        if let Some(entry) = entry(root, "plays") {
            self.pending_plays.push(entry.value().clone());
        }
        if let Some(entry) = entry(root, "functions") {
            self.normalize_functions(document, entry.value())?;
        }
        if let Some(entry) = entry(root, "structs") {
            self.normalize_structs(entry.value())?;
        }

        Ok(())
    }

    fn normalize_structs(&mut self, node: &YamlNode) -> Result<(), SchemaDiagnostics> {
        let declarations = mapping(node)?;

        for declaration in declarations.entries() {
            let id = contract(
                StructId::new(declaration.key().value()),
                declaration.key().span(),
            )?;
            let body = mapping(declaration.value())?;
            check_keys(body, &["fields"])?;

            let fields_node = required_entry(body, "fields")?.value();
            let fields_sequence = sequence(fields_node)?;
            let mut fields = Vec::with_capacity(fields_sequence.items().len());
            let mut field_sources = BTreeMap::<Label, SourceSpan>::new();

            for field_node in fields_sequence.items() {
                let field_body = mapping(field_node)?;
                check_keys(field_body, &["name", "type", "optional"])?;

                let name = scalar(required_entry(field_body, "name")?.value())?;
                let name_id = contract(Label::new(name.value()), name.span())?;

                if let Some(previous) = field_sources.insert(name_id.clone(), name.span().clone()) {
                    return Err(crate::yaml::diagnostic_with_related(
                        ErrorCode::DUPLICATE_STRUCT_FIELD,
                        format!("struct field `{}` is declared more than once", name.value()),
                        name.span().clone(),
                        previous,
                        "first field declaration is here",
                    ));
                }

                let value_type =
                    parse_value_type(scalar(required_entry(field_body, "type")?.value())?)?;
                let optional = entry(field_body, "optional")
                    .map(|entry| strict_bool(entry.value()))
                    .transpose()?
                    .unwrap_or(false);

                fields.push(StructField::new(name_id, value_type, optional));
            }

            let fact = contract(StructFact::new(id, fields), body.span())?;
            self.push(SchemaFact::Struct(fact), body.span().clone());
        }

        Ok(())
    }

    fn normalize_capabilities(&mut self, node: &YamlNode) -> Result<(), SchemaDiagnostics> {
        let body = mapping(node)?;
        check_keys(body, &["required"])?;
        if let Some(required) = entry(body, "required") {
            let sequence = sequence(required.value())?;
            for item in sequence.items() {
                let capability = scalar(item)?;
                let id = contract(CapabilityId::new(capability.value()), capability.span())?;
                self.insert_capability(id, capability.span().clone())?;
            }
        }
        Ok(())
    }

    fn normalize_extensions(&mut self, node: &YamlNode) -> Result<(), SchemaDiagnostics> {
        let extensions = mapping(node)?;
        for extension in extensions.entries() {
            let id = contract(
                CapabilityId::new(extension.key().value()),
                extension.key().span(),
            )?;
            let body = mapping(extension.value())?;
            // V1 extension declarations are requirement-only. Payload-bearing
            // handlers are intentionally reserved for a future format version;
            // accepting and ignoring a payload would make it semantic dead data.
            check_keys(body, &["required"])?;
            let required = entry(body, "required")
                .map(|entry| strict_bool(entry.value()))
                .transpose()?
                .unwrap_or(false);
            if required {
                self.insert_capability(id, extension.key().span().clone())?;
            }
        }
        Ok(())
    }

    fn insert_capability(
        &mut self,
        id: CapabilityId,
        source: SourceSpan,
    ) -> Result<(), SchemaDiagnostics> {
        if let Some(previous) = self.capability_sources.get(&id) {
            return Err(crate::yaml::diagnostic_with_related(
                ErrorCode::DUPLICATE_REQUIRED_CAPABILITY,
                format!("required capability `{}` is duplicated", id.as_str()),
                source,
                previous.clone(),
                "first requirement is here",
            ));
        }
        self.capabilities.insert(id.clone());
        self.capability_sources.insert(id, source);
        Ok(())
    }

    fn normalize_type_section(
        &mut self,
        root: &YamlMapping,
        section_name: &str,
        kind: TypeKind,
    ) -> Result<(), SchemaDiagnostics> {
        let Some(section) = entry(root, section_name) else {
            return Ok(());
        };
        let section = mapping(section.value())?;

        for declaration in section.entries() {
            let id = contract(
                TypeId::new(kind, declaration.key().value()),
                declaration.key().span(),
            )?;
            self.register_type(id.clone(), declaration.key().span().clone())?;
            self.push(
                SchemaFact::Type(contract(
                    TypeFact::new(id.clone()),
                    declaration.key().span(),
                )?),
                declaration.key().span().clone(),
            );

            let body = mapping(declaration.value())?;
            let allowed = match kind {
                TypeKind::Attribute => {
                    &["sub", "value", "abstract", "independent", "doc", "meta"][..]
                }
                TypeKind::Entity => &["sub", "owns", "abstract", "doc", "meta"][..],
                TypeKind::Relation => &["sub", "owns", "relates", "abstract", "doc", "meta"][..],
                TypeKind::Struct => &[][..],
            };
            check_keys(body, allowed)?;

            self.queue_presence(
                body,
                "abstract",
                AnnotationSubjectId::Type(id.clone()),
                AnnotationKindId::Abstract,
            )?;
            if kind == TypeKind::Attribute {
                self.queue_presence(
                    body,
                    "independent",
                    AnnotationSubjectId::Type(id.clone()),
                    AnnotationKindId::Independent,
                )?;
            }
            self.queue_doc_meta(body, AnnotationSubjectId::Type(id.clone()))?;

            if let Some(sub) = entry(body, "sub") {
                let (parent, annotations) = match sub.value() {
                    YamlNode::Scalar(parent) => (parent, None),
                    YamlNode::Mapping(expanded) => {
                        check_keys(expanded, &["type", "doc", "meta"])?;
                        let parent = scalar(required_entry(expanded, "type")?.value())?;
                        (parent, Some(expanded))
                    }
                    YamlNode::Sequence(sequence) => {
                        return Err(error(
                            ErrorCode::INVALID_SCHEMA_SUB_SHAPE,
                            "sub must be a scalar or mapping",
                            Some(sequence.span().clone()),
                        ));
                    }
                };
                let parent_id = contract(TypeId::new(kind, parent.value()), parent.span())?;
                let sub_id = contract(SubFactId::new(id.clone(), parent_id), parent.span())?;
                self.push(
                    SchemaFact::Sub(SubFact::new(sub_id.clone())),
                    parent.span().clone(),
                );
                if let Some(annotations) = annotations {
                    self.queue_doc_meta(annotations, AnnotationSubjectId::Sub(sub_id))?;
                }
            }

            if kind == TypeKind::Attribute
                && let Some(value) = entry(body, "value")
            {
                self.normalize_value(&id, value.value())?;
            }
            if matches!(kind, TypeKind::Entity | TypeKind::Relation)
                && let Some(owns) = entry(body, "owns")
            {
                self.normalize_owns(&id, owns.value())?;
            }
            if kind == TypeKind::Relation
                && let Some(relates) = entry(body, "relates")
            {
                self.normalize_relates(&id, relates.value())?;
            }
        }
        Ok(())
    }

    fn register_type(&mut self, id: TypeId, source: SourceSpan) -> Result<(), SchemaDiagnostics> {
        let label = id.label().as_str().to_owned();
        if let Some((_, previous)) = self.type_labels.get(&label) {
            return Err(crate::yaml::diagnostic_with_related(
                ErrorCode::DUPLICATE_SCHEMA_TYPE_LABEL,
                format!("schema type label `{label}` is duplicated"),
                source,
                previous.clone(),
                "first type label is here",
            ));
        }
        self.type_labels.insert(label, (id, source));
        Ok(())
    }

    fn normalize_value(
        &mut self,
        attribute: &TypeId,
        node: &YamlNode,
    ) -> Result<(), SchemaDiagnostics> {
        let (value_type, source, annotations) = match node {
            YamlNode::Scalar(value) => (parse_value_type(value)?, value.span().clone(), None),
            YamlNode::Mapping(body) => {
                check_keys(body, &["type", "regex", "range", "values", "index"])?;
                let value = required_entry(body, "type")?;
                let value = scalar(value.value())?;
                (parse_value_type(value)?, value.span().clone(), Some(body))
            }
            YamlNode::Sequence(sequence) => {
                return Err(error(
                    ErrorCode::INVALID_SCHEMA_VALUE_SHAPE,
                    "attribute value must be a scalar or mapping",
                    Some(sequence.span().clone()),
                ));
            }
        };

        let attribute_id = contract(AttributeId::new(attribute.label().as_str()), &source)?;
        let value_id = ValueFactId::new(attribute_id);
        self.push(
            SchemaFact::Value(ValueFact::new(value_id.clone(), value_type)),
            source,
        );

        if let Some(body) = annotations {
            self.queue_if_present(
                body,
                "index",
                AnnotationSubjectId::Value(value_id.clone()),
                AnnotationKindId::Index,
                PendingInput::Index,
            )?;
            self.queue_value_annotations(body, AnnotationSubjectId::Value(value_id))?;
        }
        Ok(())
    }

    fn normalize_owns(&mut self, owner: &TypeId, node: &YamlNode) -> Result<(), SchemaDiagnostics> {
        for named in named_bodies(node)? {
            let attribute = contract(AttributeId::new(named.name.value()), named.name.span())?;
            let id = contract(OwnsFactId::new(owner.clone(), attribute), &named.source)?;
            let collection_mode = named
                .body
                .as_ref()
                .map(collection_mode)
                .transpose()?
                .unwrap_or_default();
            self.push(
                SchemaFact::Owns(OwnsFact::new_with_collection_mode(
                    id.clone(),
                    collection_mode,
                )),
                named.source.clone(),
            );

            if let Some(body) = &named.body {
                check_keys(
                    body,
                    &[
                        "ordered", "distinct", "key", "unique", "card", "regex", "range", "values",
                        "doc", "meta",
                    ],
                )?;
                let subject = AnnotationSubjectId::Owns(id);
                self.queue_collection_distinct(body, subject.clone())?;
                self.queue_presence(body, "key", subject.clone(), AnnotationKindId::Key)?;
                self.queue_presence(body, "unique", subject.clone(), AnnotationKindId::Unique)?;
                self.queue_if_present(
                    body,
                    "card",
                    subject.clone(),
                    AnnotationKindId::Card,
                    PendingInput::Card,
                )?;
                self.queue_value_annotations(body, subject.clone())?;
                self.queue_doc_meta(body, subject)?;
            }
        }
        Ok(())
    }

    fn normalize_relates(
        &mut self,
        relation: &TypeId,
        node: &YamlNode,
    ) -> Result<(), SchemaDiagnostics> {
        for named in named_bodies(node)? {
            let role = contract(
                RoleId::new(relation.label().as_str(), named.name.value()),
                named.name.span(),
            )?;
            let specializes = if let Some(body) = &named.body {
                if let Some(specializes) = entry(body, "as") {
                    let specializes = scalar(specializes.value())?;
                    Some((specializes.value().to_owned(), specializes.span().clone()))
                } else {
                    None
                }
            } else {
                None
            };
            let collection_mode = named
                .body
                .as_ref()
                .map(collection_mode)
                .transpose()?
                .unwrap_or_default();
            let id = contract(RelatesFactId::new(relation.clone(), role), &named.source)?;
            self.pending_relates.push(PendingRelates {
                id: id.clone(),
                specializes,
                collection_mode,
                source: named.source.clone(),
            });

            if let Some(body) = &named.body {
                check_keys(
                    body,
                    &[
                        "as", "ordered", "distinct", "abstract", "card", "doc", "meta",
                    ],
                )?;
                let subject = AnnotationSubjectId::Relates(id);
                self.queue_collection_distinct(body, subject.clone())?;
                self.queue_presence(
                    body,
                    "abstract",
                    subject.clone(),
                    AnnotationKindId::Abstract,
                )?;
                self.queue_if_present(
                    body,
                    "card",
                    subject.clone(),
                    AnnotationKindId::Card,
                    PendingInput::Card,
                )?;
                self.queue_doc_meta(body, subject)?;
            }
        }
        Ok(())
    }

    fn normalize_plays(&mut self, node: &YamlNode) -> Result<(), SchemaDiagnostics> {
        let players = mapping(node)?;
        for player_entry in players.entries() {
            let Some((player, _)) = self.type_labels.get(player_entry.key().value()).cloned()
            else {
                return Err(error(
                    ErrorCode::UNKNOWN_SCHEMA_PLAYER,
                    "root plays declaration references an unknown player type",
                    Some(player_entry.key().span().clone()),
                ));
            };
            if !matches!(player.kind(), TypeKind::Entity | TypeKind::Relation) {
                return Err(error(
                    ErrorCode::INVALID_SCHEMA_PLAYER_KIND,
                    "only entity and relation types may play roles",
                    Some(player_entry.key().span().clone()),
                ));
            }
            let relations = mapping(player_entry.value())?;
            for relation_entry in relations.entries() {
                let Some((relation, _)) =
                    self.type_labels.get(relation_entry.key().value()).cloned()
                else {
                    return Err(error(
                        ErrorCode::UNKNOWN_SCHEMA_RELATION,
                        "root plays declaration references an unknown relation type",
                        Some(relation_entry.key().span().clone()),
                    ));
                };
                if relation.kind() != TypeKind::Relation {
                    return Err(error(
                        ErrorCode::INVALID_SCHEMA_RELATION_KIND,
                        "root plays relation key must name a relation type",
                        Some(relation_entry.key().span().clone()),
                    ));
                }
                for named in named_bodies(relation_entry.value())? {
                    let role = contract(
                        RoleId::new(relation.label().as_str(), named.name.value()),
                        named.name.span(),
                    )?;
                    let id = contract(PlaysFactId::new(player.clone(), role), &named.source)?;
                    self.push(
                        SchemaFact::Plays(PlaysFact::new(id.clone())),
                        named.source.clone(),
                    );
                    if let Some(body) = &named.body {
                        check_keys(body, &["card", "doc", "meta"])?;
                        let subject = AnnotationSubjectId::Plays(id);
                        self.queue_if_present(
                            body,
                            "card",
                            subject.clone(),
                            AnnotationKindId::Card,
                            PendingInput::Card,
                        )?;
                        self.queue_doc_meta(body, subject)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn normalize_functions(
        &mut self,
        _document: &SchemaDocument,
        node: &YamlNode,
    ) -> Result<(), SchemaDiagnostics> {
        let functions = mapping(node)?;
        for declaration in functions.entries() {
            let body = mapping(declaration.value())?;
            check_keys(body, &["parameters", "returns", "body", "doc", "meta"])?;
            let typeql_body = mapping(required_entry(body, "body")?.value())?;
            check_keys(typeql_body, &["typeql"])?;
            let body_text = scalar(required_entry(typeql_body, "typeql")?.value())?;

            let mut parameters_out = Vec::new();
            let mut parameter_sources = BTreeMap::<Label, SourceSpan>::new();
            if let Some(parameters) = entry(body, "parameters") {
                for parameter_node in sequence(parameters.value())?.items() {
                    let parameter = mapping(parameter_node)?;
                    check_keys(parameter, &["name", "type"])?;
                    let name = scalar(required_entry(parameter, "name")?.value())?;
                    let name_id = contract(Label::new(name.value()), name.span())?;
                    if let Some(previous) =
                        parameter_sources.insert(name_id.clone(), name.span().clone())
                    {
                        return Err(crate::diagnostic::diagnostic_with_related(
                            ErrorCode::DUPLICATE_FUNCTION_PARAMETER,
                            format!("function parameter `{}` is duplicated", name.value()),
                            name.span().clone(),
                            previous,
                            "first parameter declaration is here",
                        ));
                    }
                    let type_token = scalar(required_entry(parameter, "type")?.value())?;
                    let type_ref = contract(
                        TypeReference::from_token(type_token.value()),
                        type_token.span(),
                    )?;
                    parameters_out.push(FunctionParameter::new(name_id, type_ref));
                }
            }

            let returns = mapping(required_entry(body, "returns")?.value())?;
            check_keys(returns, &["scalar", "tuple", "stream"])?;
            let return_kind_count = ["scalar", "tuple", "stream"]
                .into_iter()
                .filter(|kind| entry(returns, kind).is_some())
                .count();
            if return_kind_count != 1 {
                return Err(error(
                    ErrorCode::INVALID_FUNCTION_RETURN_SHAPE,
                    "function returns require exactly one scalar, tuple, or stream shape",
                    Some(returns.span().clone()),
                ));
            }
            let return_element =
                |node: &YamlNode| -> Result<FunctionReturnElement, SchemaDiagnostics> {
                    let type_token = scalar(node)?;
                    let type_ref = contract(
                        TypeReference::from_token(type_token.value()),
                        type_token.span(),
                    )?;
                    Ok(FunctionReturnElement::new(type_ref, false))
                };
            let returns = if let Some(scalar_return) = entry(returns, "scalar") {
                FunctionReturnMode::scalar(return_element(scalar_return.value())?)
            } else {
                let (kind, return_elements) = if let Some(tuple) = entry(returns, "tuple") {
                    ("tuple", sequence(tuple.value())?)
                } else {
                    let stream = required_entry(returns, "stream")?;
                    ("stream", sequence(stream.value())?)
                };
                let elements = return_elements
                    .items()
                    .iter()
                    .map(return_element)
                    .collect::<Result<Vec<_>, _>>()?;
                if kind == "tuple" {
                    contract(FunctionReturnMode::tuple(elements), returns.span())?
                } else {
                    contract(FunctionReturnMode::stream(elements), returns.span())?
                }
            };

            let id = contract(
                FunctionId::new(declaration.key().value()),
                declaration.key().span(),
            )?;
            let signature = contract(FunctionSignature::new(parameters_out, returns), body.span())?;
            let function_body = contract(FunctionBody::new(body_text.value()), body_text.span())?;
            self.push(
                SchemaFact::Function(FunctionFact::new(id.clone(), signature, function_body)),
                body.span().clone(),
            );
            self.queue_doc_meta(body, AnnotationSubjectId::Function(id))?;
        }
        Ok(())
    }

    fn queue_presence(
        &mut self,
        body: &YamlMapping,
        key: &str,
        subject: AnnotationSubjectId,
        kind: AnnotationKindId,
    ) -> Result<(), SchemaDiagnostics> {
        let Some(entry) = entry(body, key) else {
            return Ok(());
        };
        if !strict_bool(entry.value())? {
            return Err(error(
                ErrorCode::FALSE_PRESENCE_ANNOTATION,
                "presence annotations must be omitted rather than set to false",
                Some(entry.value().span().clone()),
            ));
        }
        self.pending.push(PendingAnnotation {
            subject,
            kind,
            input: PendingInput::Presence,
            source: entry.value().span().clone(),
        });
        Ok(())
    }

    fn queue_collection_distinct(
        &mut self,
        body: &YamlMapping,
        subject: AnnotationSubjectId,
    ) -> Result<(), SchemaDiagnostics> {
        let Some(entry) = entry(body, "distinct") else {
            return Ok(());
        };
        require_positive_schema_flag(entry.value())?;
        self.pending.push(PendingAnnotation {
            subject,
            kind: AnnotationKindId::Distinct,
            input: PendingInput::Presence,
            source: entry.value().span().clone(),
        });
        Ok(())
    }

    fn queue_if_present(
        &mut self,
        body: &YamlMapping,
        key: &str,
        subject: AnnotationSubjectId,
        kind: AnnotationKindId,
        input: fn(YamlNode) -> PendingInput,
    ) -> Result<(), SchemaDiagnostics> {
        if let Some(entry) = entry(body, key) {
            self.pending.push(PendingAnnotation {
                subject,
                kind,
                input: input(entry.value().clone()),
                source: entry.value().span().clone(),
            });
        }
        Ok(())
    }

    fn queue_value_annotations(
        &mut self,
        body: &YamlMapping,
        subject: AnnotationSubjectId,
    ) -> Result<(), SchemaDiagnostics> {
        self.queue_if_present(
            body,
            "regex",
            subject.clone(),
            AnnotationKindId::Regex,
            PendingInput::Regex,
        )?;
        self.queue_if_present(
            body,
            "range",
            subject.clone(),
            AnnotationKindId::Range,
            PendingInput::Range,
        )?;
        self.queue_if_present(
            body,
            "values",
            subject,
            AnnotationKindId::Values,
            PendingInput::Values,
        )
    }

    fn queue_doc_meta(
        &mut self,
        body: &YamlMapping,
        subject: AnnotationSubjectId,
    ) -> Result<(), SchemaDiagnostics> {
        self.queue_if_present(
            body,
            "doc",
            subject.clone(),
            AnnotationKindId::Doc,
            PendingInput::Doc,
        )?;
        if let Some(meta) = entry(body, "meta") {
            let meta = mapping(meta.value())?;
            for item in meta.entries() {
                let kind = contract(
                    AnnotationKindId::meta(item.key().value()),
                    item.key().span(),
                )?;
                self.pending.push(PendingAnnotation {
                    subject: subject.clone(),
                    kind,
                    input: PendingInput::Meta(item.value().clone()),
                    source: item.value().span().clone(),
                });
            }
        }
        Ok(())
    }

    fn push(&mut self, fact: SchemaFact, source: SourceSpan) {
        self.facts.push(SourcedSchemaFact::new(fact, source));
    }

    fn finish(mut self) -> Result<DeclaredSchema, SchemaDiagnostics> {
        self.materialize_relates()?;
        for plays in std::mem::take(&mut self.pending_plays) {
            self.normalize_plays(&plays)?;
        }
        let mut assembler = FactAssembler::new(FormatVersion::V1);
        for (capability, source) in &self.capability_sources {
            assembler.require_capability(capability.clone(), source.clone())?;
        }
        for sourced in &self.facts {
            match sourced.fact() {
                SchemaFact::Struct(fact) => {
                    assembler.insert_struct(fact.clone(), sourced.source().clone())?;
                }
                fact => {
                    assembler.insert_fact(fact.clone(), sourced.source().clone())?;
                }
            }
        }
        let structural = assembler.finish()?;
        for pending in self.pending {
            self.facts.push(pending.resolve(&structural)?);
        }
        DeclaredSchema::from_facts(FormatVersion::V1, self.capabilities, self.facts)
    }

    fn materialize_relates(&mut self) -> Result<(), SchemaDiagnostics> {
        let declarations = std::mem::take(&mut self.pending_relates);
        for declaration in &declarations {
            let specializes = declaration
                .specializes
                .as_ref()
                .map(|(label, source)| {
                    self.resolve_inherited_role(
                        declaration.id.relation(),
                        label,
                        source,
                        &declarations,
                    )
                })
                .transpose()?;
            self.push(
                SchemaFact::Relates(contract(
                    RelatesFact::new_with_collection_mode(
                        declaration.id.clone(),
                        specializes,
                        declaration.collection_mode,
                    ),
                    &declaration.source,
                )?),
                declaration.source.clone(),
            );
        }
        Ok(())
    }

    fn resolve_inherited_role(
        &self,
        relation: &TypeId,
        role_label: &str,
        source: &SourceSpan,
        declarations: &[PendingRelates],
    ) -> Result<RoleId, SchemaDiagnostics> {
        let mut current = relation.clone();
        let mut visited = BTreeSet::new();
        loop {
            if !visited.insert(current.clone()) {
                return Err(error(
                    ErrorCode::SCHEMA_INHERITANCE_CYCLE,
                    "relation inheritance contains a cycle",
                    Some(source.clone()),
                ));
            }
            let Some(parent) = self.direct_parent(&current) else {
                return Err(error(
                    ErrorCode::INVALID_ROLE_SPECIALIZATION,
                    "specialized role is not declared by any ancestor relation",
                    Some(source.clone()),
                ));
            };
            if let Some(role) = declarations.iter().find_map(|candidate| {
                (candidate.id.relation() == &parent
                    && candidate.id.role().label().as_str() == role_label)
                    .then(|| candidate.id.role().clone())
            }) {
                return Ok(role);
            }
            current = parent;
        }
    }

    fn direct_parent(&self, subtype: &TypeId) -> Option<TypeId> {
        self.facts.iter().find_map(|sourced| {
            let SchemaFact::Sub(sub) = sourced.fact() else {
                return None;
            };
            (sub.id().subtype() == subtype).then(|| sub.id().supertype().clone())
        })
    }
}

struct PendingRelates {
    id: RelatesFactId,
    specializes: Option<(String, SourceSpan)>,
    collection_mode: CollectionMode,
    source: SourceSpan,
}

struct PendingAnnotation {
    subject: AnnotationSubjectId,
    kind: AnnotationKindId,
    input: PendingInput,
    source: SourceSpan,
}

enum PendingInput {
    Presence,
    Card(YamlNode),
    Regex(YamlNode),
    Range(YamlNode),
    Values(YamlNode),
    Doc(YamlNode),
    Meta(YamlNode),
    Index(YamlNode),
}

impl PendingAnnotation {
    fn resolve(self, schema: &DeclaredSchema) -> Result<SourcedSchemaFact, SchemaDiagnostics> {
        let value = match self.input {
            PendingInput::Presence => SchemaAnnotationValue::Presence,
            PendingInput::Card(node) => {
                SchemaAnnotationValue::Cardinality(parse_cardinality(&node)?)
            }
            PendingInput::Regex(node) => SchemaAnnotationValue::Regex(contract(
                RegexPattern::new(scalar(&node)?.value()),
                node.span(),
            )?),
            PendingInput::Range(node) => {
                let value_type = subject_value_type(schema, &self.subject, &self.source)?;
                SchemaAnnotationValue::Range(parse_range(&node, value_type)?)
            }
            PendingInput::Values(node) => {
                let value_type = subject_value_type(schema, &self.subject, &self.source)?;
                SchemaAnnotationValue::Values(parse_values(&node, value_type)?)
            }
            PendingInput::Doc(node) => SchemaAnnotationValue::Doc(contract(
                DocText::new(scalar(&node)?.value()),
                node.span(),
            )?),
            PendingInput::Index(node) => SchemaAnnotationValue::Index(contract(
                VectorIndex::parse(scalar(&node)?.value()),
                node.span(),
            )?),
            PendingInput::Meta(node) => {
                let scalar = scalar(&node)?;
                SchemaAnnotationValue::Meta(CanonicalValue::String(contract(
                    CanonicalString::new(scalar.value()),
                    scalar.span(),
                )?))
            }
        };
        let fact = contract(
            AnnotationFact::new(AnnotationFactId::new(self.subject, self.kind), value),
            &self.source,
        )?;
        Ok(SourcedSchemaFact::new(
            SchemaFact::Annotation(fact),
            self.source,
        ))
    }
}

#[derive(Clone)]
struct NamedBody {
    name: YamlScalar,
    body: Option<YamlMapping>,
    source: SourceSpan,
}

fn named_bodies(node: &YamlNode) -> Result<Vec<NamedBody>, SchemaDiagnostics> {
    match node {
        YamlNode::Mapping(mapping) => mapping.entries().iter().map(named_mapping_entry).collect(),
        YamlNode::Sequence(sequence) => sequence
            .items()
            .iter()
            .map(|item| match item {
                YamlNode::Scalar(name) => Ok(NamedBody {
                    name: name.clone(),
                    body: None,
                    source: name.span().clone(),
                }),
                YamlNode::Mapping(mapping) if mapping.entries().len() == 1 => {
                    named_mapping_entry(&mapping.entries()[0])
                }
                other => Err(error(
                    ErrorCode::INVALID_NAMED_SCHEMA_FACT,
                    "named facts must be scalars or single-entry mappings",
                    Some(other.span().clone()),
                )),
            })
            .collect(),
        YamlNode::Scalar(value) => Err(error(
            ErrorCode::INVALID_NAMED_SCHEMA_FACT_COLLECTION,
            "named facts must be a sequence or mapping",
            Some(value.span().clone()),
        )),
    }
}

fn named_mapping_entry(entry: &crate::YamlMappingEntry) -> Result<NamedBody, SchemaDiagnostics> {
    let (body, source) = match entry.value() {
        YamlNode::Mapping(body) => (Some(body.clone()), body.span().clone()),
        other => {
            return Err(error(
                ErrorCode::INVALID_NAMED_SCHEMA_FACT_BODY,
                "expanded named fact bodies must be mappings",
                Some(other.span().clone()),
            ));
        }
    };
    Ok(NamedBody {
        name: entry.key().clone(),
        body,
        source,
    })
}

fn subject_value_type(
    schema: &DeclaredSchema,
    subject: &AnnotationSubjectId,
    source: &SourceSpan,
) -> Result<ValueTypeTag, SchemaDiagnostics> {
    let mut attribute = match subject {
        AnnotationSubjectId::Value(id) => id.attribute().clone(),
        AnnotationSubjectId::Owns(id) => id.attribute().clone(),
        _ => {
            return Err(error(
                ErrorCode::ANNOTATION_VALUE_DOMAIN_UNAVAILABLE,
                "value annotation subject has no attribute domain",
                Some(source.clone()),
            ));
        }
    };
    let mut visited = BTreeSet::new();
    loop {
        let type_id = contract(
            TypeId::new(TypeKind::Attribute, attribute.label().as_str()),
            source,
        )?;
        if !visited.insert(type_id.clone()) {
            return Err(error(
                ErrorCode::SCHEMA_VALUE_INHERITANCE_CYCLE,
                "attribute value inheritance contains a cycle",
                Some(source.clone()),
            ));
        }
        let value_id = ValueFactId::new(attribute.clone());
        if let Some(SchemaFact::Value(value)) = schema.fact(&SchemaFactId::Value(value_id)) {
            return Ok(value.value_type());
        }
        let Some(parent) = schema.facts().find_map(|fact| {
            let SchemaFact::Sub(sub) = fact else {
                return None;
            };
            (sub.id().subtype() == &type_id && sub.id().supertype().kind() == TypeKind::Attribute)
                .then(|| sub.id().supertype().clone())
        }) else {
            return Err(error(
                ErrorCode::SCHEMA_VALUE_DOMAIN_MISSING,
                "attribute has no direct or inherited value domain",
                Some(source.clone()),
            ));
        };
        attribute = contract(AttributeId::new(parent.label().as_str()), source)?;
    }
}

fn parse_cardinality(node: &YamlNode) -> Result<Cardinality, SchemaDiagnostics> {
    match node {
        YamlNode::Scalar(value) => {
            let exact = canonical_u64(value)?;
            contract(Cardinality::new(exact, Some(exact)), value.span())
        }
        YamlNode::Mapping(body) => {
            check_keys(body, &["min", "max"])?;
            let min = canonical_u64(scalar(required_entry(body, "min")?.value())?)?;
            let max = entry(body, "max")
                .map(|entry| canonical_u64(scalar(entry.value())?))
                .transpose()?;
            contract(Cardinality::new(min, max), body.span())
        }
        YamlNode::Sequence(sequence) => Err(error(
            ErrorCode::INVALID_CARDINALITY_SHAPE,
            "cardinality must be an integer or a min/max mapping",
            Some(sequence.span().clone()),
        )),
    }
}

fn parse_values(
    node: &YamlNode,
    value_type: ValueTypeTag,
) -> Result<CanonicalValueSet, SchemaDiagnostics> {
    let values = sequence(node)?;
    let canonical = values
        .items()
        .iter()
        .map(|item| canonical_value(value_type, scalar(item)?))
        .collect::<Result<Vec<_>, _>>()?;
    contract(CanonicalValueSet::new(canonical), values.span())
}

fn parse_range(
    node: &YamlNode,
    value_type: ValueTypeTag,
) -> Result<CanonicalValueRange, SchemaDiagnostics> {
    let body = mapping(node)?;
    check_keys(body, &["min", "max"])?;
    let lower = entry(body, "min")
        .map(|entry| canonical_value(value_type, scalar(entry.value())?))
        .transpose()?;
    let upper = entry(body, "max")
        .map(|entry| canonical_value(value_type, scalar(entry.value())?))
        .transpose()?;
    contract(CanonicalValueRange::new(lower, upper), body.span())
}

fn canonical_value(
    value_type: ValueTypeTag,
    scalar: &YamlScalar,
) -> Result<CanonicalValue, SchemaDiagnostics> {
    let spelling = scalar.value();
    match value_type {
        ValueTypeTag::String => Ok(CanonicalValue::String(contract(
            CanonicalString::new(spelling),
            scalar.span(),
        )?)),
        ValueTypeTag::Long => {
            let value = spelling.parse::<i64>().map_err(|_| {
                error(
                    ErrorCode::INVALID_INTEGER_VALUE,
                    "integer annotation value is not an i64",
                    Some(scalar.span().clone()),
                )
            })?;
            if value.to_string() != spelling {
                return Err(error(
                    ErrorCode::NON_CANONICAL_INTEGER_VALUE,
                    "integer annotation value is not canonically spelled",
                    Some(scalar.span().clone()),
                ));
            }
            Ok(CanonicalValue::Long(value))
        }
        ValueTypeTag::Double => {
            let value = spelling.parse::<f64>().map_err(|_| {
                error(
                    ErrorCode::INVALID_DOUBLE_VALUE,
                    "double annotation value is not an f64",
                    Some(scalar.span().clone()),
                )
            })?;
            Ok(CanonicalValue::Double(contract(
                CanonicalDouble::new(value),
                scalar.span(),
            )?))
        }
        ValueTypeTag::Boolean => match spelling {
            "true" => Ok(CanonicalValue::Boolean(true)),
            "false" => Ok(CanonicalValue::Boolean(false)),
            _ => Err(error(
                ErrorCode::INVALID_BOOLEAN_VALUE,
                "boolean annotation value must be exactly `true` or `false`",
                Some(scalar.span().clone()),
            )),
        },
        ValueTypeTag::Date => Ok(CanonicalValue::Date(contract(
            spelling.parse::<CanonicalDate>(),
            scalar.span(),
        )?)),
        ValueTypeTag::DateTime => Ok(CanonicalValue::DateTime(contract(
            spelling.parse::<CanonicalDateTime>(),
            scalar.span(),
        )?)),
        ValueTypeTag::DateTimeTz => Ok(CanonicalValue::DateTimeTz(contract(
            parse_provider_datetime_tz(spelling),
            scalar.span(),
        )?)),
        ValueTypeTag::Decimal => Ok(CanonicalValue::Decimal(contract(
            DecimalValue::new(spelling),
            scalar.span(),
        )?)),
        ValueTypeTag::Duration => Ok(CanonicalValue::Duration(contract(
            spelling.parse::<CanonicalDuration>(),
            scalar.span(),
        )?)),
        ValueTypeTag::Vector { .. } => Err(error(
            ErrorCode::INVALID_ANNOTATION_VALUE_DOMAIN,
            "a vector attribute takes no range or values annotation",
            Some(scalar.span().clone()),
        )),
    }
}

fn parse_value_type(value: &YamlScalar) -> Result<ValueTypeTag, SchemaDiagnostics> {
    match value.value() {
        "string" => Ok(ValueTypeTag::String),
        "integer" => Ok(ValueTypeTag::Long),
        "double" => Ok(ValueTypeTag::Double),
        "boolean" => Ok(ValueTypeTag::Boolean),
        "date" => Ok(ValueTypeTag::Date),
        "datetime" => Ok(ValueTypeTag::DateTime),
        "datetime-tz" => Ok(ValueTypeTag::DateTimeTz),
        "decimal" => Ok(ValueTypeTag::Decimal),
        "duration" => Ok(ValueTypeTag::Duration),
        other => ValueTypeTag::parse_vector(other).ok_or_else(|| {
            error(
                ErrorCode::UNKNOWN_SCHEMA_VALUE_TYPE,
                "value type must use a canonical TypeQL value-type token",
                Some(value.span().clone()),
            )
        }),
    }
}

fn canonical_u64(value: &YamlScalar) -> Result<u64, SchemaDiagnostics> {
    let parsed = value.value().parse::<u64>().map_err(|_| {
        error(
            ErrorCode::INVALID_UNSIGNED_INTEGER,
            "value must be an unsigned integer",
            Some(value.span().clone()),
        )
    })?;
    if parsed.to_string() != value.value() {
        return Err(error(
            ErrorCode::NON_CANONICAL_UNSIGNED_INTEGER,
            "unsigned integer is not canonically spelled",
            Some(value.span().clone()),
        ));
    }
    Ok(parsed)
}

fn collection_mode(body: &YamlMapping) -> Result<CollectionMode, SchemaDiagnostics> {
    let Some(entry) = entry(body, "ordered") else {
        return Ok(CollectionMode::Unordered);
    };
    require_positive_schema_flag(entry.value())?;
    Ok(CollectionMode::OrderedList)
}

fn require_positive_schema_flag(node: &YamlNode) -> Result<(), SchemaDiagnostics> {
    let value = scalar(node)?;
    if value.style() != YamlScalarStyle::Plain {
        return Err(error(
            ErrorCode::INVALID_SCHEMA_BOOLEAN,
            "schema collection flags must use the plain Boolean token `true`",
            Some(value.span().clone()),
        ));
    }
    match value.value() {
        "true" => Ok(()),
        "false" => Err(error(
            ErrorCode::FALSE_PRESENCE_ANNOTATION,
            "collection flags must be omitted rather than set to false",
            Some(value.span().clone()),
        )),
        _ => Err(error(
            ErrorCode::INVALID_SCHEMA_BOOLEAN,
            "schema collection flags must use the plain Boolean token `true`",
            Some(value.span().clone()),
        )),
    }
}

fn strict_bool(node: &YamlNode) -> Result<bool, SchemaDiagnostics> {
    let value = scalar(node)?;
    match value.value() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(error(
            ErrorCode::INVALID_SCHEMA_BOOLEAN,
            "schema boolean must be exactly `true` or `false`",
            Some(value.span().clone()),
        )),
    }
}

fn check_keys(mapping: &YamlMapping, allowed: &[&str]) -> Result<(), SchemaDiagnostics> {
    for entry in mapping.entries() {
        if !allowed.contains(&entry.key().value()) {
            return Err(error(
                ErrorCode::UNKNOWN_SCHEMA_DOCUMENT_KEY,
                format!("unknown schema key `{}`", entry.key().value()),
                Some(entry.key().span().clone()),
            ));
        }
    }
    Ok(())
}

fn entry<'a>(mapping: &'a YamlMapping, key: &str) -> Option<&'a crate::YamlMappingEntry> {
    mapping
        .entries()
        .iter()
        .find(|entry| entry.key().value() == key)
}

fn required_entry<'a>(
    mapping: &'a YamlMapping,
    key: &str,
) -> Result<&'a crate::YamlMappingEntry, SchemaDiagnostics> {
    entry(mapping, key).ok_or_else(|| {
        error(
            ErrorCode::MISSING_SCHEMA_DOCUMENT_KEY,
            format!("required schema key `{key}` is missing"),
            Some(mapping.span().clone()),
        )
    })
}

fn scalar(node: &YamlNode) -> Result<&YamlScalar, SchemaDiagnostics> {
    node.as_scalar().ok_or_else(|| {
        error(
            ErrorCode::SCHEMA_SCALAR_REQUIRED,
            "schema value must be a scalar",
            Some(node.span().clone()),
        )
    })
}

fn mapping(node: &YamlNode) -> Result<&YamlMapping, SchemaDiagnostics> {
    node.as_mapping().ok_or_else(|| {
        error(
            ErrorCode::SCHEMA_MAPPING_REQUIRED,
            "schema value must be a mapping",
            Some(node.span().clone()),
        )
    })
}

fn sequence(node: &YamlNode) -> Result<&crate::YamlSequence, SchemaDiagnostics> {
    node.as_sequence().ok_or_else(|| {
        error(
            ErrorCode::SCHEMA_SEQUENCE_REQUIRED,
            "schema value must be a sequence",
            Some(node.span().clone()),
        )
    })
}

fn contract<T>(result: Result<T, Diagnostic>, span: &SourceSpan) -> Result<T, SchemaDiagnostics> {
    result.map_err(|diagnostic| {
        SchemaDiagnostics::one(SchemaDiagnostic::new(diagnostic, Some(span.clone())))
    })
}

fn error(
    code: ErrorCode,
    message: impl Into<String>,
    primary: Option<SourceSpan>,
) -> SchemaDiagnostics {
    crate::yaml::diagnostic(code, message, primary)
}
