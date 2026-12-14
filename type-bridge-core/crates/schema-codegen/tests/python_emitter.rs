use std::collections::{BTreeMap, BTreeSet};

use type_bridge_contract::fingerprint::SemanticProfileId;
use type_bridge_contract::id::{
    AttributeId, FunctionId, Label, RoleId, StructId, TypeId, TypeKind,
};
use type_bridge_contract::projection::{
    BindingTarget, CodeResourceDigest, CompleteReadProjection, CreateFieldProjection,
    CreateProjection, CreateRoleProjection, DeclarationProjection, DeclaredRoleProjection,
    DirectSubProjection, EmissionPlan, FieldTokenProjection, FunctionParameterProjection,
    FunctionProjection, FunctionReturnElementProjection, FunctionReturnProjection, ModelProjection,
    PlayingProjection, ProjectedModelForm, ProjectedModelUse, ProjectedMultiplicity,
    ProjectedTypeRef, ProjectionConfig, QueryTokenProjection, ReadFieldProjection,
    ReadRoleProjection, ReferenceReadProjection, RoleTokenProjection, RuntimeProjection,
    StructFieldProjection, StructProjection, TargetIdentifier,
};
use type_bridge_contract::schema::{
    AnnotationFactId, DocumentId, OwnsFactId, PlaysFactId, SchemaFactId, SubFactId,
};
use type_bridge_contract::schema_fingerprint::SemanticSchemaFingerprint;
use type_bridge_contract::value::{Cardinality, ValueTypeTag};
use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};
use type_bridge_schema_codegen::PythonEmitter;

mod support;

const COMPOUND_AUTHORITY_SOURCE: &str =
    "format: typebridge.schema/v2\nentities:\n  compound-fixture: {}\n";

fn multiplicity(min: u64, max: Option<u64>) -> ProjectedMultiplicity {
    ProjectedMultiplicity::from_cardinality(Cardinality::new(min, max).unwrap())
}

fn annotations() -> BTreeMap<AnnotationFactId, type_bridge_contract::projection::ProjectedAnnotation>
{
    BTreeMap::new()
}

fn direct_sub(subtype: &TypeId, supertype: &TypeId) -> DirectSubProjection {
    let id = SubFactId::new(subtype.clone(), supertype.clone()).unwrap();
    DirectSubProjection::new(id.clone(), SchemaFactId::Sub(id), annotations()).unwrap()
}

fn projected(
    source: &str,
    resources: &[CodeResourceDigest],
) -> (
    type_bridge_contract::projection::RuntimeProjection,
    type_bridge_schema::VerifiedSchemaAuthority,
) {
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("python-emitter.yaml").unwrap(), source)])
            .unwrap();
    let declared = normalize_documents(&documents).unwrap();
    let resolved = resolve(
        &declared,
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let projection = project(
        &resolved,
        BindingTarget::Python,
        &ProjectionConfig::python(),
        &PythonEmitter::new().generator_handlers(),
        resources,
    )
    .unwrap();
    (projection, support::authority(source))
}

fn compound_projection(
    identifier_field: &str,
    resources: &[CodeResourceDigest],
    semantic_fingerprint: SemanticSchemaFingerprint,
) -> RuntimeProjection {
    let emitter = PythonEmitter::new();
    let identifier = TypeId::new(TypeKind::Attribute, "identifier").unwrap();
    let person = TypeId::new(TypeKind::Entity, "person").unwrap();
    let membership = TypeId::new(TypeKind::Relation, "membership").unwrap();
    let employment = TypeId::new(TypeKind::Relation, "employment").unwrap();
    let member = RoleId::new("membership", "member").unwrap();
    let employee = RoleId::new("employment", "employee").unwrap();
    let plays_member = PlaysFactId::new(person.clone(), member.clone()).unwrap();
    let plays_employee = PlaysFactId::new(person.clone(), employee.clone()).unwrap();
    let one = multiplicity(1, Some(1));
    let many = multiplicity(0, None);
    let owns_identifier =
        OwnsFactId::new(person.clone(), AttributeId::new("identifier").unwrap()).unwrap();

    let identifier_model = ModelProjection::new(
        identifier.clone(),
        TargetIdentifier::python("Identifier").unwrap(),
        DeclarationProjection::new(
            None,
            Some(ValueTypeTag::String),
            false,
            true,
            annotations(),
            vec![],
            BTreeMap::new(),
            BTreeSet::new(),
        )
        .unwrap(),
        CreateProjection::new(true, vec![], BTreeMap::new()).unwrap(),
        CompleteReadProjection::new(vec![], BTreeMap::new(), vec![]).unwrap(),
        ReferenceReadProjection::new(None, vec![]).unwrap(),
        QueryTokenProjection::new(identifier.clone(), BTreeMap::new(), BTreeMap::new()).unwrap(),
    )
    .unwrap();

    let person_model = ModelProjection::new(
        person.clone(),
        TargetIdentifier::python("Person").unwrap(),
        DeclarationProjection::new(
            None,
            None,
            false,
            true,
            annotations(),
            vec![owns_identifier.clone()],
            BTreeMap::new(),
            BTreeSet::from([plays_member.clone(), plays_employee.clone()]),
        )
        .unwrap(),
        CreateProjection::new(
            true,
            vec![CreateFieldProjection::new(
                owns_identifier.clone(),
                ProjectedTypeRef::Model(ProjectedModelUse::new(
                    identifier.clone(),
                    ProjectedModelForm::Complete,
                )),
                one,
            )],
            BTreeMap::new(),
        )
        .unwrap(),
        CompleteReadProjection::new(
            vec![ReadFieldProjection::new(
                owns_identifier.clone(),
                ProjectedTypeRef::Model(ProjectedModelUse::new(
                    identifier.clone(),
                    ProjectedModelForm::Complete,
                )),
                one,
            )],
            BTreeMap::new(),
            vec![],
        )
        .unwrap(),
        ReferenceReadProjection::new(
            Some(TargetIdentifier::python("PersonRef").unwrap()),
            vec![owns_identifier.clone()],
        )
        .unwrap(),
        QueryTokenProjection::new(
            person.clone(),
            BTreeMap::from([(
                owns_identifier.clone(),
                FieldTokenProjection::new(
                    owns_identifier.clone(),
                    owns_identifier.clone(),
                    TargetIdentifier::python(identifier_field).unwrap(),
                    one,
                    true,
                    false,
                    annotations(),
                )
                .unwrap(),
            )]),
            BTreeMap::new(),
        )
        .unwrap(),
    )
    .unwrap();

    let membership_token = RoleTokenProjection::new(
        membership.clone(),
        member.clone(),
        TargetIdentifier::python("member").unwrap(),
        BTreeSet::from([person.clone()]),
        None,
        many,
        false,
        annotations(),
    )
    .unwrap();
    let membership_model = ModelProjection::new(
        membership.clone(),
        TargetIdentifier::python("Membership").unwrap(),
        DeclarationProjection::new(
            None,
            None,
            false,
            true,
            annotations(),
            vec![],
            BTreeMap::from([(
                member.clone(),
                DeclaredRoleProjection::new(member.clone(), None),
            )]),
            BTreeSet::new(),
        )
        .unwrap(),
        CreateProjection::new(
            true,
            vec![],
            BTreeMap::from([(
                member.clone(),
                CreateRoleProjection::new(
                    member.clone(),
                    BTreeSet::from([ProjectedModelUse::new(
                        person.clone(),
                        ProjectedModelForm::Complete,
                    )]),
                    many,
                )
                .unwrap(),
            )]),
        )
        .unwrap(),
        CompleteReadProjection::new(
            vec![],
            BTreeMap::from([(
                member.clone(),
                ReadRoleProjection::new(
                    member.clone(),
                    BTreeSet::from([ProjectedModelUse::new(
                        person.clone(),
                        ProjectedModelForm::Reference,
                    )]),
                    many,
                )
                .unwrap(),
            )]),
            vec![],
        )
        .unwrap(),
        ReferenceReadProjection::new(
            Some(TargetIdentifier::python("MembershipRef").unwrap()),
            vec![],
        )
        .unwrap(),
        QueryTokenProjection::new(
            membership.clone(),
            BTreeMap::new(),
            BTreeMap::from([(member.clone(), membership_token)]),
        )
        .unwrap(),
    )
    .unwrap();

    let employment_token = RoleTokenProjection::new(
        employment.clone(),
        employee.clone(),
        TargetIdentifier::python("employee").unwrap(),
        BTreeSet::from([person.clone()]),
        Some(member.clone()),
        one,
        false,
        annotations(),
    )
    .unwrap();
    let employment_model = ModelProjection::new(
        employment.clone(),
        TargetIdentifier::python("Employment").unwrap(),
        DeclarationProjection::new(
            Some(membership.clone()),
            None,
            false,
            true,
            annotations(),
            vec![],
            BTreeMap::from([(
                employee.clone(),
                DeclaredRoleProjection::new(employee.clone(), Some(member.clone())),
            )]),
            BTreeSet::new(),
        )
        .unwrap()
        .with_direct_sub(Some(direct_sub(&employment, &membership)))
        .unwrap(),
        CreateProjection::new(
            true,
            vec![],
            BTreeMap::from([(
                employee.clone(),
                CreateRoleProjection::new(
                    employee.clone(),
                    BTreeSet::from([ProjectedModelUse::new(
                        person.clone(),
                        ProjectedModelForm::Complete,
                    )]),
                    one,
                )
                .unwrap(),
            )]),
        )
        .unwrap(),
        CompleteReadProjection::new(
            vec![],
            BTreeMap::from([(
                employee.clone(),
                ReadRoleProjection::new(
                    employee.clone(),
                    BTreeSet::from([ProjectedModelUse::new(
                        person.clone(),
                        ProjectedModelForm::Reference,
                    )]),
                    one,
                )
                .unwrap(),
            )]),
            vec![membership.clone()],
        )
        .unwrap(),
        ReferenceReadProjection::new(
            Some(TargetIdentifier::python("EmploymentRef").unwrap()),
            vec![],
        )
        .unwrap(),
        QueryTokenProjection::new(
            employment.clone(),
            BTreeMap::new(),
            BTreeMap::from([(employee.clone(), employment_token)]),
        )
        .unwrap(),
    )
    .unwrap();

    let stats_id = StructId::new("player-stats").unwrap();
    let structure = StructProjection::new(
        stats_id.clone(),
        TargetIdentifier::python("PlayerStats").unwrap(),
        vec![
            StructFieldProjection::new(
                Label::new("wins").unwrap(),
                TargetIdentifier::python("wins").unwrap(),
                ValueTypeTag::Long,
                false,
            ),
            StructFieldProjection::new(
                Label::new("nickname").unwrap(),
                TargetIdentifier::python("nickname").unwrap(),
                ValueTypeTag::String,
                true,
            ),
        ],
    )
    .unwrap();
    let function_id = FunctionId::new("find-employment").unwrap();
    let function = FunctionProjection::new(
        function_id.clone(),
        TargetIdentifier::python("find_employment").unwrap(),
        vec![FunctionParameterProjection::new(
            Label::new("person").unwrap(),
            TargetIdentifier::python("person").unwrap(),
            ProjectedTypeRef::Model(ProjectedModelUse::new(
                person.clone(),
                ProjectedModelForm::Complete,
            )),
        )],
        FunctionReturnProjection::Stream(vec![FunctionReturnElementProjection::new(
            ProjectedTypeRef::Model(ProjectedModelUse::new(
                employment.clone(),
                ProjectedModelForm::Reference,
            )),
            false,
        )]),
    )
    .unwrap();
    let playing = BTreeMap::from([
        (
            plays_member.clone(),
            PlayingProjection::new(plays_member.clone(), member, many, annotations()).unwrap(),
        ),
        (
            plays_employee.clone(),
            PlayingProjection::new(plays_employee.clone(), employee, one, annotations()).unwrap(),
        ),
    ]);
    let models = BTreeMap::from([
        (identifier.clone(), identifier_model),
        (person.clone(), person_model),
        (membership.clone(), membership_model),
        (employment.clone(), employment_model),
    ]);
    let structs = BTreeMap::from([(stats_id.clone(), structure)]);
    let functions = BTreeMap::from([(function_id.clone(), function)]);
    let emission = EmissionPlan::new(
        vec![
            identifier.clone(),
            person.clone(),
            membership.clone(),
            employment.clone(),
        ],
        vec![
            BTreeSet::from([identifier]),
            BTreeSet::from([person]),
            BTreeSet::from([membership, employment]),
        ],
        vec![stats_id],
        vec![function_id],
    )
    .unwrap();
    RuntimeProjection::try_new(
        BindingTarget::Python,
        ProjectionConfig::python(),
        semantic_fingerprint,
        &emitter.generator_handlers(),
        resources,
        models,
        structs,
        functions,
        playing,
        emission,
    )
    .unwrap()
}

fn rebuild(
    projection: &RuntimeProjection,
    models: BTreeMap<TypeId, ModelProjection>,
    resources: &[CodeResourceDigest],
) -> RuntimeProjection {
    RuntimeProjection::try_new(
        projection.target(),
        projection.config().clone(),
        projection.semantic_fingerprint().clone(),
        projection.generator_handlers(),
        resources,
        models,
        projection.structs().clone(),
        projection.functions().clone(),
        projection.playing_facts().clone(),
        projection.emission().clone(),
    )
    .unwrap()
}

#[test]
fn reserved_model_member_names_are_escaped_and_reported() {
    // iid is a TypeQL keyword. Use a legal schema label with an explicit
    // projected field name to exercise that Python collision.
    let emitter = PythonEmitter::new();
    let authority = support::authority(COMPOUND_AUTHORITY_SOURCE);
    for field in ["iid", "where", "reachable"] {
        let projection = compound_projection(
            field,
            &emitter.code_resources().unwrap(),
            authority.resolved_schema().semantic_fingerprint().clone(),
        );
        let escaped = format!("{field}_");
        assert!(
            emitter
                .model_member_escapes(&projection)
                .iter()
                .any(|notice| notice.owner == "models.Person"
                    && notice.label == "identifier"
                    && notice.projected == escaped)
        );
    }
}

#[test]
fn emits_exact_deterministic_compound_package_with_migration_resource() {
    let emitter = PythonEmitter::new();
    let authority = support::authority(COMPOUND_AUTHORITY_SOURCE);
    let projection = compound_projection(
        "identifier",
        &emitter.code_resources().unwrap(),
        authority.resolved_schema().semantic_fingerprint().clone(),
    );
    let first = emitter.emit(&projection, &authority).unwrap();
    let second = emitter.emit(&projection, &authority).unwrap();
    assert_eq!(first, second);
    assert_eq!(
        first.files().keys().map(String::as_str).collect::<Vec<_>>(),
        vec![
            "__init__.py",
            "__init__.pyi",
            "_authority.py",
            "_binding_types.pyi",
            "_legacy/__init__.py",
            "_legacy/__init__.pyi",
            "_legacy/_adapters.py",
            "_models.py",
            "_models.pyi",
            "_query.py",
            "_query.pyi",
            "_runtime.py",
            "_runtime.pyi",
            "_schema.py",
            "models/__init__.py",
            "models/__init__.pyi",
            "models/_attributes_0.py",
            "models/_attributes_0.pyi",
            "models/_models_0.py",
            "models/_models_0.pyi",
            "py.typed",
            "typebridge/authority.json",
            "typebridge/migration-history.json",
            "typebridge/runtime-projection.json",
        ]
    );
    let source = std::str::from_utf8(first.get("_models.py").unwrap()).unwrap();
    let stub = std::str::from_utf8(first.get("_models.pyi").unwrap()).unwrap();
    let schema = std::str::from_utf8(first.get("_schema.py").unwrap()).unwrap();
    let init = std::str::from_utf8(first.get("__init__.py").unwrap()).unwrap();
    let init_stub = std::str::from_utf8(first.get("__init__.pyi").unwrap()).unwrap();
    assert!(init.contains("def open_migration_catalog() -> MigrationCatalog:"));
    assert!(init.contains("typebridge/migration-history.json"));
    assert!(init_stub.contains("def open_migration_catalog() -> MigrationCatalog: ..."));
    assert!(
        source.find("class Employment(Membership):").unwrap()
            < source
                .find("# Projection-owned dependency-first SCC link phase.")
                .unwrap()
    );
    // Unordered snapshots also retain native proofs through weak references.
    for (declaration, slots) in [
        ("Person(_Entity)", "(\"__weakref__\",)"),
        ("PersonRef(_Reference)", "(\"__weakref__\",)"),
        ("Membership(_Relation)", "(\"__weakref__\",)"),
        ("MembershipRef(_Reference)", "(\"__weakref__\",)"),
        ("Employment(Membership)", "()"),
        ("EmploymentRef(MembershipRef)", "()"),
    ] {
        let body = source
            .split_once(&format!("class {declaration}:\n"))
            .unwrap()
            .1;
        let actual = body
            .lines()
            .find(|line| line.contains("__slots__ ="))
            .unwrap();
        assert_eq!(
            actual.trim(),
            format!("__slots__ = {slots}"),
            "{declaration}"
        );
    }
    assert!(source.contains("class PlayerStats(_StructValue):"));
    assert!(
        source
            .contains(r#"    __struct_id__ = "{\"kind\":\"struct\",\"label\":\"player-stats\"}""#)
    );
    let find_employment = source
        .lines()
        .find(|line| line.starts_with("find_employment = "))
        .expect("function token assignment is emitted");
    assert!(find_employment.contains("\"find-employment\""));
    assert!(source.contains("_install_runtime_projection("));
    assert!(
        source
            .contains("from ._authority import SCHEMA_AUTHORITY_BYTES as _SCHEMA_AUTHORITY_BYTES")
    );
    assert!(source.contains("    _SCHEMA_AUTHORITY_BYTES,\n    ["));
    assert!(source.contains("_initialize_attribute(self, value,"));
    assert!(stub.contains(
        "employee: _RoleDescriptor[Employment, Person, _BoundVar[Person] | _SubtypeBoundVar[Person], PersonRef, Person]"
    ));
    assert!(stub.contains("def __init__(self, *, employee: Person) -> None:"));
    assert!(
        stub.contains("find_employment: Final[FunctionRef[[Person], Iterator[EmploymentRef]]]")
    );
    assert!(schema.contains("SEMANTIC_SCHEMA_FINGERPRINT_JSON"));
    assert!(schema.contains("PROJECTION_FINGERPRINT_JSON"));
    assert!(schema.contains(
        "PLAYING_FACTS: Final[_Mapping[str, _Mapping[str, object]]] = _MappingProxyType({"
    ));
    let authority_source = std::str::from_utf8(first.get("_authority.py").unwrap()).unwrap();
    assert!(authority_source.contains("authority.json"));
    assert!(authority_source.contains("SCHEMA_AUTHORITY_BYTES"));
    assert!(!authority_source.contains("DECLARED_SCHEMA_BYTES"));
    assert!(!authority_source.contains("MANAGED_SCOPE_ID"));
    assert!(!authority_source.contains("SEMANTIC_PROFILE_ID"));
}

#[test]
fn emits_safely_escaped_type_and_direct_sub_documentation() {
    let emitter = PythonEmitter::new();
    let resources = emitter.code_resources().unwrap();
    let (projection, authority) = projected(
        r#"format: typebridge.schema/v2
entities:
  actor: {}
  person:
    doc: |-
      Type "doc".
      closing */ kept
    sub:
      type: actor
      doc: |-
        Edge 'doc' \ path
        closes */ safely
"#,
        &resources,
    );
    let package = emitter.emit(&projection, &authority).unwrap();
    let source = std::str::from_utf8(package.get("_models.py").unwrap()).unwrap();
    let stub = std::str::from_utf8(package.get("_models.pyi").unwrap()).unwrap();
    let documentation = "\"Type \\\"doc\\\".\\nclosing */ kept\\n\\nDirect subtype of `actor`:\\nEdge 'doc' \\\\ path\\ncloses */ safely\"";

    assert!(source.contains(&format!("class Person(Actor):\n    {documentation}")));
    assert!(source.contains(&format!("class PersonRef(ActorRef):\n    {documentation}")));
    assert!(stub.contains(&format!("class Person(Actor):\n    {documentation}")));
    for (declaration, slots) in [
        ("Actor(_Entity)", "(\"__weakref__\",)"),
        ("ActorRef(_Reference)", "(\"__weakref__\",)"),
        ("Person(Actor)", "()"),
        ("PersonRef(ActorRef)", "()"),
    ] {
        let body = source
            .split_once(&format!("class {declaration}:\n"))
            .unwrap()
            .1;
        let actual = body
            .lines()
            .find(|line| line.contains("__slots__ ="))
            .unwrap();
        assert_eq!(
            actual.trim(),
            format!("__slots__ = {slots}"),
            "{declaration}"
        );
    }
}

#[test]
fn rejects_mutated_resource_evidence() {
    let emitter = PythonEmitter::new();
    let mut resources = emitter.code_resources().unwrap();
    resources
        .retain(|resource| resource.id().as_str() != "typebridge.generator.python.runtime-source");
    resources.push(
        CodeResourceDigest::from_bytes(
            "typebridge.generator.python.runtime-source",
            b"mutated runtime",
        )
        .unwrap(),
    );
    resources.sort_by(|left, right| left.id().cmp(right.id()));
    let authority = support::authority(COMPOUND_AUTHORITY_SOURCE);
    let projection = compound_projection(
        "identifier",
        &resources,
        authority.resolved_schema().semantic_fingerprint().clone(),
    );
    assert_eq!(
        emitter
            .emit(&projection, &authority)
            .unwrap_err()
            .code()
            .as_str(),
        "python_emitter_evidence_mismatch"
    );
}

#[test]
fn rejects_public_name_collisions_and_missing_parents() {
    let emitter = PythonEmitter::new();
    let resources = emitter.code_resources().unwrap();
    let authority = support::authority(COMPOUND_AUTHORITY_SOURCE);
    let projection = compound_projection(
        "identifier",
        &resources,
        authority.resolved_schema().semantic_fingerprint().clone(),
    );
    let employment_id = TypeId::new(TypeKind::Relation, "employment").unwrap();
    let employment = &projection.models()[&employment_id];
    for name in ["Membership", "WriteResult"] {
        let collision = ModelProjection::new(
            employment.id().clone(),
            TargetIdentifier::python(name).unwrap(),
            employment.declaration().clone(),
            employment.create().clone(),
            employment.complete_read().clone(),
            employment.reference_read().clone(),
            employment.query_tokens().clone(),
        )
        .unwrap();
        let mut models = projection.models().clone();
        models.insert(employment_id.clone(), collision);
        let collision_projection = rebuild(&projection, models, &resources);
        assert_eq!(
            emitter
                .emit(&collision_projection, &authority)
                .unwrap_err()
                .code()
                .as_str(),
            "python_emitter_name_collision"
        );
    }

    let ghost = TypeId::new(TypeKind::Relation, "ghost").unwrap();
    let declaration = DeclarationProjection::new(
        Some(ghost.clone()),
        employment.declaration().value_type(),
        employment.declaration().is_abstract(),
        employment.declaration().is_constructible(),
        employment.declaration().annotations().clone(),
        employment.declaration().direct_fields().to_vec(),
        employment.declaration().direct_roles().clone(),
        employment.declaration().direct_plays().clone(),
    )
    .unwrap()
    .with_direct_sub(Some(direct_sub(employment.id(), &ghost)))
    .unwrap();
    let missing_parent = ModelProjection::new(
        employment.id().clone(),
        employment.target_name().clone(),
        declaration,
        employment.create().clone(),
        employment.complete_read().clone(),
        employment.reference_read().clone(),
        employment.query_tokens().clone(),
    )
    .unwrap();
    let mut models = projection.models().clone();
    models.insert(employment_id, missing_parent);
    assert_eq!(
        RuntimeProjection::try_new(
            projection.target(),
            projection.config().clone(),
            projection.semantic_fingerprint().clone(),
            projection.generator_handlers(),
            &resources,
            models,
            projection.structs().clone(),
            projection.functions().clone(),
            projection.playing_facts().clone(),
            projection.emission().clone(),
        )
        .unwrap_err()
        .code()
        .as_str(),
        "invalid_projection_reference"
    );
}

#[test]
fn fixed_resources_are_distinct_and_content_addressed() {
    let resources = PythonEmitter::new().code_resources().unwrap();
    assert_eq!(resources.len(), 5);
    for (index, left) in resources.iter().enumerate() {
        for right in resources.iter().skip(index + 1) {
            assert_ne!(left.content_fingerprint(), right.content_fingerprint());
        }
    }
}

#[test]
fn scalar_authoring_factories_omit_many_valued_ownerships() {
    let emitter = PythonEmitter::new();
    let source = include_str!("acceptance/schema-plan-idioms.yaml");
    let (projection, authority) = projected(source, &emitter.code_resources().unwrap());
    let package = emitter.emit(&projection, &authority).unwrap();
    let stub = std::str::from_utf8(package.get("_models.pyi").unwrap()).unwrap();
    let item = stub
        .split("class Item(")
        .nth(1)
        .unwrap()
        .split("class ItemHandle")
        .next()
        .unwrap();
    assert!(item.contains("def insert("));
    let many = stub
        .split("class Many(")
        .nth(1)
        .unwrap()
        .split("class ManyHandle")
        .next()
        .unwrap();
    assert!(!many.contains("def insert("));
    let handle = stub
        .split("class ManyHandle(")
        .nth(1)
        .unwrap()
        .split("\nclass ")
        .next()
        .unwrap();
    assert!(handle.contains("def tags("));
    assert!(!handle.contains("def set("));
    let inherited = stub
        .split("class ManyItem(")
        .nth(1)
        .unwrap()
        .split("class ManyItemHandle")
        .next()
        .unwrap();
    assert!(inherited.contains("insert: None = None"));
}

#[test]
fn refuses_a_role_without_admitted_players() {
    let source =
        "format: typebridge.schema/v2\nrelations:\n  gathering:\n    relates: [participant]\n";
    let emitter = PythonEmitter::new();
    let (projection, authority) = projected(source, &emitter.code_resources().unwrap());
    let error = emitter.emit(&projection, &authority).unwrap_err();
    assert_eq!(error.code().as_str(), "python_emitter_facet_mismatch");
    assert!(
        error
            .message()
            .contains("gathering:participant has no admitted player types")
    );
}

#[test]
fn refuses_abstract_attribute_ownership_with_a_source_diagnostic() {
    support::assert_abstract_attribute_ownership_refused(
        type_bridge_contract::projection::BindingTarget::Python,
    );
}

#[test]
fn every_public_binding_attribute_is_a_reserved_member_name() {
    use type_bridge_contract::projection::PYTHON_MODEL_RESERVED_NAMES;

    // Generated binding classes add one property per field and role; a member
    // sharing a public binding attribute's name would shadow that attribute.
    let mut public = BTreeSet::new();
    for (source, classes) in [
        (
            include_str!("../src/python/query.py"),
            &["_Frozen", "BoundVar", "SubtypeBoundVar"][..],
        ),
        (
            include_str!("../src/python/query.pyi"),
            &["Selection", "_MatchBinding", "BoundVar", "SubtypeBoundVar"][..],
        ),
    ] {
        for class in classes {
            let body = source
                .split(&format!("\nclass {class}"))
                .nth(1)
                .unwrap_or_else(|| panic!("class {class} is missing"));
            let body = body.split("\nclass ").next().unwrap();
            let body = body.split("\ndef ").next().unwrap();
            for line in body.lines() {
                let Some(rest) = line.strip_prefix("    def ") else {
                    continue;
                };
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !name.starts_with('_') {
                    public.insert(name);
                }
            }
        }
    }
    assert!(public.contains("is_collection") && public.contains("model"));
    let missing: Vec<_> = public
        .iter()
        .filter(|name| !PYTHON_MODEL_RESERVED_NAMES.contains(&name.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "unreserved binding attributes: {missing:?}"
    );
}

const REDUCER_NAMED_FUNCTIONS: &str = r#"format: typebridge.schema/v2
attributes:
  score: { value: integer }
entities:
  person:
    owns:
      score: { card: 1 }
functions:
  count:
    parameters: []
    returns: { scalar: integer }
    body:
      typeql: |-
        match
          $p isa person;
        reduce $n = count;
        return first $n;
  mean:
    parameters: []
    returns: { scalar: integer }
    body:
      typeql: |-
        match
          $p isa person;
        reduce $n = count;
        return first $n;
  sum:
    parameters: []
    returns: { scalar: integer }
    body:
      typeql: |-
        match
          $p isa person;
        reduce $n = count;
        return first $n;
"#;

#[test]
fn schema_functions_named_like_public_reducers_are_escaped() {
    let emitter = PythonEmitter::new();
    let resources = emitter.code_resources().unwrap();
    let (projection, authority) = projected(REDUCER_NAMED_FUNCTIONS, &resources);
    let names = projection
        .functions()
        .iter()
        .map(|(id, function)| {
            (
                id.label().as_str().to_owned(),
                function.target_name().as_str().to_owned(),
            )
        })
        .collect::<Vec<_>>();
    // `sum` is not a Python public name (the reducer is `sum_`).
    assert_eq!(
        names,
        [("count", "count_"), ("mean", "mean_"), ("sum", "sum")]
            .map(|(label, name)| (label.to_owned(), name.to_owned()))
    );
    let package = emitter.emit(&projection, &authority).unwrap();
    let root = std::str::from_utf8(&package.files()["__init__.pyi"]).unwrap();
    assert!(root.contains("from .models import functions as functions"));
    let functions = std::str::from_utf8(&package.files()["models/functions.pyi"]).unwrap();
    assert!(functions.contains("def count_(") && functions.contains("def mean_("));
    let legacy = std::str::from_utf8(&package.files()["_legacy/__init__.py"]).unwrap();
    assert!(
        legacy.contains("count_") && legacy.contains("mean_"),
        "{legacy}"
    );
}
