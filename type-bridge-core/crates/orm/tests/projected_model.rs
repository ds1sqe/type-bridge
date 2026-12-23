use type_bridge_contract::error_code::ErrorCategory;
use type_bridge_contract::fingerprint::{Fingerprint, SemanticProfileId};
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::limits::MAX_CANONICAL_STRING_BYTES;
use type_bridge_contract::projection::{
    BindingTarget, CSymbolPrefix, ProjectedModelForm, ProjectionConfig, ProjectionHandler,
};
use type_bridge_contract::schema::{DocumentId, OwnsFactId};
use type_bridge_contract::sdk_diagnostic::{
    SdkDiagnosticDetailValue, SdkDiagnosticName, SdkDiagnosticPathSegment,
};
use type_bridge_contract::value::{CanonicalString, CanonicalValue};
use type_bridge_orm::{
    AttributeValue, InstalledRuntimeProjection, ProjectedAttributeValue, ProjectedCreate,
    ProjectedReference, ProjectedRolePlayer, ProjectedThing,
};
use type_bridge_schema::{SchemaDocumentSet, normalize_documents, project, resolve};

const SCHEMA: &str = r#"format: typebridge.schema/v2
attributes:
  identifier:
    value:
      type: string
      regex: "^[a-z]+$"
  email: { value: string }
  nickname: { value: string }
entities:
  actor:
    abstract: true
    owns:
      identifier: { key: true }
  person:
    sub: actor
    owns:
      email: { key: true }
      nickname:
        card: { min: 0 }
        regex: "^nickname-.+$"
  organization:
    owns:
      identifier: { key: true }
  account:
    owns:
      identifier: { key: true }
  premium-account:
    sub: account
relations:
  membership:
    relates:
      member: { card: 1 }
      observer: { card: { min: 0, max: 2 } }
      premium: { card: { min: 0, max: 1 } }
  event:
    owns:
      identifier: { key: true }
plays:
  actor:
    membership: [member]
  person:
    membership: [observer]
  organization:
    membership: [observer]
  premium-account:
    membership: [premium]
  event:
    membership: [observer]
"#;

const ORDERED_SCHEMA: &str = r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
  tag: { value: string }
entities:
  person:
    owns:
      identifier: { key: true }
      tag:
        ordered: true
        distinct: true
        card: { min: 0 }
relations:
  collaboration:
    relates:
      participant:
        ordered: true
        distinct: true
        card: { min: 0 }
plays:
  person:
    collaboration: [participant]
"#;

const CONSTRAINT_SCHEMA: &str = r#"format: typebridge.schema/v2
attributes:
  identifier: { value: string }
  nickname:
    value:
      type: string
      regex: "^[A-Z][a-z]+$"
      values: [Ada, Dana]
  handle: { value: string }
  robot-id: { value: integer }
  val-constrained:
    value:
      type: integer
      range: { min: 0, max: 80 }
entities:
  person:
    owns:
      identifier: { key: true }
      nickname: { card: 1 }
      handle: { unique: true, card: { min: 0, max: 2 } }
      val-constrained: { card: 1, range: { min: 20, max: 80 } }
  robot:
    owns:
      robot-id: { key: true }
      val-constrained: { card: 1, range: { min: 0, max: 50 } }
"#;

fn installed(target: BindingTarget, source: &str) -> InstalledRuntimeProjection {
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("projected-model.yaml").unwrap(), source)])
            .unwrap();
    let resolved = resolve(
        &normalize_documents(&documents).unwrap(),
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let (config, handlers) = match target {
        BindingTarget::Python => (
            ProjectionConfig::python(),
            vec![ProjectionHandler::python_v1()],
        ),
        BindingTarget::TypeScript => (
            ProjectionConfig::typescript(),
            vec![ProjectionHandler::typescript_v1()],
        ),
        BindingTarget::Rust => (ProjectionConfig::rust(), vec![ProjectionHandler::rust_v1()]),
        _ => panic!("the focused fixture does not need another binding target"),
    };
    let runtime = project(&resolved, target, &config, &handlers, &[]).unwrap();
    InstalledRuntimeProjection::try_new(runtime).unwrap()
}

fn installed_c(source: &str, symbol_prefix: &str) -> InstalledRuntimeProjection {
    let documents =
        SchemaDocumentSet::parse([(DocumentId::new("projected-model.yaml").unwrap(), source)])
            .unwrap();
    let resolved = resolve(
        &normalize_documents(&documents).unwrap(),
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let runtime = project(
        &resolved,
        BindingTarget::C,
        &ProjectionConfig::c(CSymbolPrefix::new(symbol_prefix).unwrap()),
        &[ProjectionHandler::c_v2()],
        &[],
    )
    .unwrap();
    InstalledRuntimeProjection::try_new(runtime).unwrap()
}

fn installed_ordered() -> InstalledRuntimeProjection {
    let documents = SchemaDocumentSet::parse([(
        DocumentId::new("projected-model-ordered.yaml").unwrap(),
        ORDERED_SCHEMA,
    )])
    .unwrap();
    let resolved = resolve(
        &normalize_documents(&documents).unwrap(),
        &SemanticProfileId::new("typedb-3.13.6/v1").unwrap(),
    )
    .unwrap();
    let runtime = project(
        &resolved,
        BindingTarget::Python,
        &ProjectionConfig::python(),
        &[ProjectionHandler::python_v2()],
        &[],
    )
    .unwrap();
    InstalledRuntimeProjection::try_new(runtime).unwrap()
}

fn type_id(kind: TypeKind, label: &str) -> TypeId {
    TypeId::new(kind, label).unwrap()
}

fn field(owner: &TypeId, attribute: &str) -> OwnsFactId {
    OwnsFactId::new(owner.clone(), AttributeId::new(attribute).unwrap()).unwrap()
}

fn string_value(
    installed: &InstalledRuntimeProjection,
    attribute: &str,
    value: impl Into<String>,
) -> ProjectedAttributeValue {
    ProjectedAttributeValue::try_new(
        installed,
        type_id(TypeKind::Attribute, attribute),
        CanonicalValue::String(CanonicalString::new(value).unwrap()),
    )
    .unwrap()
}

fn long_value(
    installed: &InstalledRuntimeProjection,
    attribute: &str,
    value: i64,
) -> ProjectedAttributeValue {
    ProjectedAttributeValue::try_new(
        installed,
        type_id(TypeKind::Attribute, attribute),
        CanonicalValue::Long(value),
    )
    .unwrap()
}

fn person_fields(
    installed: &InstalledRuntimeProjection,
) -> Vec<(OwnsFactId, Vec<ProjectedAttributeValue>)> {
    let person = type_id(TypeKind::Entity, "person");
    vec![
        (
            field(&person, "identifier"),
            vec![string_value(installed, "identifier", "ada")],
        ),
        (
            field(&person, "email"),
            vec![string_value(installed, "email", "ada@example.test")],
        ),
    ]
}

fn iid_reference(
    installed: &InstalledRuntimeProjection,
    type_id: TypeId,
    iid: &str,
) -> ProjectedReference {
    ProjectedReference::try_new(installed, type_id, Some(iid.to_owned()), vec![]).unwrap()
}

fn complete_role_player(
    installed: &InstalledRuntimeProjection,
    relation: &TypeId,
    role: &RoleId,
    player_type: TypeId,
    iid: &str,
    fields: Vec<(OwnsFactId, Vec<ProjectedAttributeValue>)>,
) -> ProjectedRolePlayer {
    let read_role = &installed.projection().models()[relation]
        .complete_read()
        .roles()[role];
    let model = &installed.projection().models()[&player_type];
    let keys = fields
        .iter()
        .flat_map(|(field, values)| {
            values
                .iter()
                .cloned()
                .map(move |value| (field.clone(), value))
        })
        .filter(|(field, _)| model.reference_read().key_fields().contains(field))
        .collect();
    let reference =
        ProjectedReference::try_new(installed, player_type, Some(iid.to_owned()), keys).unwrap();
    ProjectedRolePlayer::try_new_complete_for_hydration(installed, read_role, reference, fields)
        .unwrap()
}

#[track_caller]
fn assert_code(
    diagnostic: &type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic,
    category: ErrorCategory,
    code: &str,
) {
    assert_eq!(diagnostic.category(), category);
    assert_eq!(diagnostic.code().as_str(), code);
}

/// A stored value that breaks an input rule is an integrity refusal naming
/// the rule.
#[track_caller]
fn assert_stored(
    diagnostic: &type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic,
    rule: &str,
) {
    assert_code(
        diagnostic,
        ErrorCategory::Integrity,
        "stored_value_constraint_violation",
    );
    let rule_detail = diagnostic
        .details()
        .iter()
        .find_map(|(name, value)| (name.as_str() == "rule").then_some(value));
    assert!(
        matches!(rule_detail, Some(type_bridge_contract::sdk_diagnostic::SdkDiagnosticDetailValue::Code(code)) if code.as_str() == rule),
        "{rule_detail:?}"
    );
}

fn assert_generated_token_package_mismatch(
    diagnostic: &type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic,
    path: &[SdkDiagnosticPathSegment],
    fingerprints: Option<(&Fingerprint, &Fingerprint)>,
) {
    assert_code(
        diagnostic,
        ErrorCategory::Integrity,
        "generated_token_package_mismatch",
    );
    assert_eq!(
        diagnostic.message().as_str(),
        "The generated token belongs to a different installed schema package",
    );
    assert_eq!(diagnostic.path(), path);
    if let Some((expected, actual)) = fingerprints {
        assert_eq!(
            diagnostic
                .details()
                .get(&SdkDiagnosticName::new("expected_fingerprint").unwrap()),
            Some(&SdkDiagnosticDetailValue::Fingerprint(expected.clone())),
        );
        assert_eq!(
            diagnostic
                .details()
                .get(&SdkDiagnosticName::new("actual_fingerprint").unwrap()),
            Some(&SdkDiagnosticDetailValue::Fingerprint(actual.clone())),
        );
        assert_eq!(diagnostic.details().len(), 2);
    } else {
        assert!(diagnostic.details().is_empty());
    }
}

fn assert_duplicate_details(
    diagnostic: &type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic,
    first_index: u64,
    duplicate_index: u64,
) {
    assert_eq!(
        diagnostic
            .details()
            .get(&SdkDiagnosticName::new("first_index").unwrap()),
        Some(&SdkDiagnosticDetailValue::Count(first_index)),
    );
    assert_eq!(
        diagnostic
            .details()
            .get(&SdkDiagnosticName::new("duplicate_index").unwrap()),
        Some(&SdkDiagnosticDetailValue::Count(duplicate_index)),
    );
}

fn assert_signed_range_details(
    diagnostic: &type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic,
    actual: i64,
    bound_name: &str,
    bound: i64,
) {
    let rule = usize::from(diagnostic.code().as_str() == "stored_value_constraint_violation");
    assert_eq!(diagnostic.details().len(), 2 + rule);
    assert_eq!(
        diagnostic
            .details()
            .get(&SdkDiagnosticName::new("actual").unwrap()),
        Some(&SdkDiagnosticDetailValue::Signed(actual)),
    );
    assert_eq!(
        diagnostic
            .details()
            .get(&SdkDiagnosticName::new(bound_name).unwrap()),
        Some(&SdkDiagnosticDetailValue::Signed(bound)),
    );
    let absent_bound = if bound_name == "minimum" {
        "maximum"
    } else {
        "minimum"
    };
    assert!(
        !diagnostic
            .details()
            .contains_key(&SdkDiagnosticName::new(absent_bound).unwrap())
    );
}

fn projected_strings(values: &[ProjectedAttributeValue]) -> Vec<&str> {
    values
        .iter()
        .map(|value| match value.value() {
            CanonicalValue::String(value) => value.as_str(),
            other => panic!("ordered string fixture changed domain: {other:?}"),
        })
        .collect()
}

#[test]
fn canonical_scalars_and_create_fields_use_exact_semantic_tokens() {
    let installed = installed(BindingTarget::Python, SCHEMA);
    let identifier = type_id(TypeKind::Attribute, "identifier");
    let wrong_domain =
        ProjectedAttributeValue::try_new(&installed, identifier.clone(), CanonicalValue::Long(1))
            .unwrap_err();
    assert_code(
        &wrong_domain,
        ErrorCategory::InvalidInput,
        "wrong_scalar_domain",
    );
    assert!(
        wrong_domain
            .message()
            .as_str()
            .contains("same scalar value type")
    );
    assert!(
        wrong_domain
            .message()
            .as_str()
            .contains("generic Plan builder or raw TypeQL")
    );
    assert_eq!(
        wrong_domain.path(),
        [SdkDiagnosticPathSegment::Type(identifier.clone())]
    );

    let regex = ProjectedAttributeValue::try_new(
        &installed,
        identifier,
        CanonicalValue::String(CanonicalString::new("Ada").unwrap()),
    )
    .unwrap_err();
    assert_code(
        &regex,
        ErrorCategory::InvalidInput,
        "regex_constraint_violation",
    );

    let person = type_id(TypeKind::Entity, "person");
    let create = ProjectedCreate::try_new(
        &installed,
        person.clone(),
        person_fields(&installed),
        vec![],
    )
    .unwrap();
    assert_eq!(create.type_id(), &person);
    assert_eq!(create.fields().len(), 3);
    assert!(create.fields()[&field(&person, "nickname")].is_empty());

    let bad_alias = ProjectedCreate::try_new(
        &installed,
        person.clone(),
        {
            let mut fields = person_fields(&installed);
            fields.push((
                field(&person, "nickname"),
                vec![string_value(&installed, "nickname", "wrong")],
            ));
            fields
        },
        vec![],
    )
    .unwrap_err();
    assert_code(
        &bad_alias,
        ErrorCategory::InvalidInput,
        "regex_constraint_violation",
    );

    let missing = ProjectedCreate::try_new(
        &installed,
        person.clone(),
        vec![person_fields(&installed).remove(0)],
        vec![],
    )
    .unwrap_err();
    assert_code(
        &missing,
        ErrorCategory::InvalidInput,
        "missing_required_field",
    );

    let duplicate_field = field(&person, "identifier");
    let duplicate = ProjectedCreate::try_new(
        &installed,
        person.clone(),
        vec![
            (
                duplicate_field.clone(),
                vec![string_value(&installed, "identifier", "ada")],
            ),
            (
                duplicate_field,
                vec![string_value(&installed, "identifier", "grace")],
            ),
        ],
        vec![],
    )
    .unwrap_err();
    assert_code(
        &duplicate,
        ErrorCategory::InvalidInput,
        "duplicate_field_token",
    );

    let organization = type_id(TypeKind::Entity, "organization");
    let unknown = ProjectedCreate::try_new(
        &installed,
        person,
        vec![
            person_fields(&installed).remove(0),
            (
                field(&organization, "identifier"),
                vec![string_value(&installed, "identifier", "acme")],
            ),
        ],
        vec![],
    )
    .unwrap_err();
    assert_code(&unknown, ErrorCategory::InvalidInput, "field_not_creatable");
}

#[test]
fn scalar_constraints_keep_stable_annotation_order_and_exact_long_bound_details() {
    let installed = installed(BindingTarget::Python, CONSTRAINT_SCHEMA);
    let nickname = type_id(TypeKind::Attribute, "nickname");
    let regex = ProjectedAttributeValue::try_new(
        &installed,
        nickname.clone(),
        CanonicalValue::String(CanonicalString::new("ada").unwrap()),
    )
    .unwrap_err();
    assert_code(
        &regex,
        ErrorCategory::InvalidInput,
        "regex_constraint_violation",
    );
    assert_eq!(
        regex.path(),
        [SdkDiagnosticPathSegment::Type(nickname.clone())],
    );
    assert!(regex.details().is_empty());

    let values = ProjectedAttributeValue::try_new(
        &installed,
        nickname.clone(),
        CanonicalValue::String(CanonicalString::new("Alan").unwrap()),
    )
    .unwrap_err();
    assert_code(
        &values,
        ErrorCategory::InvalidInput,
        "values_constraint_violation",
    );
    assert_eq!(values.path(), [SdkDiagnosticPathSegment::Type(nickname)],);
    assert!(values.details().is_empty());

    let constrained = type_id(TypeKind::Attribute, "val-constrained");
    let upper =
        ProjectedAttributeValue::try_new(&installed, constrained.clone(), CanonicalValue::Long(81))
            .unwrap_err();
    assert_code(
        &upper,
        ErrorCategory::InvalidInput,
        "range_constraint_violation",
    );
    assert_eq!(upper.path(), [SdkDiagnosticPathSegment::Type(constrained)],);
    assert_signed_range_details(&upper, 81, "maximum", 80);
}

#[test]
fn hydration_only_scalar_and_reference_constructors_classify_provider_evidence_as_integrity() {
    let installed = installed(BindingTarget::Python, CONSTRAINT_SCHEMA);
    let nickname = type_id(TypeKind::Attribute, "nickname");
    let scalar = ProjectedAttributeValue::try_from_hydrated_attribute_value(
        &installed,
        nickname.clone(),
        &AttributeValue::String("ada".into()),
    )
    .unwrap_err();
    assert_stored(&scalar, "regex_constraint_violation");
    assert_eq!(
        scalar.path(),
        [SdkDiagnosticPathSegment::Type(nickname.clone())],
    );
    // A stored double the canonical type refuses is a stored value too.
    let not_canonical = ProjectedAttributeValue::try_from_hydrated_attribute_value(
        &installed,
        nickname.clone(),
        &AttributeValue::Double(f64::NAN),
    )
    .unwrap_err();
    assert_stored(&not_canonical, "wrong_scalar_domain");
    assert_eq!(
        not_canonical.path(),
        [SdkDiagnosticPathSegment::Type(nickname)],
    );

    let person = type_id(TypeKind::Entity, "person");
    let reference = ProjectedReference::try_new_for_hydration(
        &installed,
        person.clone(),
        Some("not-a-canonical-iid".into()),
        vec![],
    )
    .unwrap_err();
    assert_stored(&reference, "noncanonical_iid");
    assert_eq!(
        reference.path(),
        [
            SdkDiagnosticPathSegment::Type(person),
            SdkDiagnosticPathSegment::Argument(
                type_bridge_contract::sdk_diagnostic::SdkDiagnosticName::new("iid").unwrap(),
            ),
        ],
    );
}

#[test]
fn owner_long_ranges_preserve_exact_create_and_hydration_diagnostics() {
    let installed = installed(BindingTarget::Python, CONSTRAINT_SCHEMA);
    let person = type_id(TypeKind::Entity, "person");
    let robot = type_id(TypeKind::Entity, "robot");
    let constrained_person = field(&person, "val-constrained");
    let constrained_robot = field(&robot, "val-constrained");
    let person_fields = |value| {
        vec![
            (
                field(&person, "identifier"),
                vec![string_value(&installed, "identifier", "data-ada")],
            ),
            (
                field(&person, "nickname"),
                vec![string_value(&installed, "nickname", "Ada")],
            ),
            (
                constrained_person.clone(),
                vec![long_value(&installed, "val-constrained", value)],
            ),
        ]
    };
    let robot_fields = |value| {
        vec![
            (
                field(&robot, "robot-id"),
                vec![long_value(&installed, "robot-id", -7)],
            ),
            (
                constrained_robot.clone(),
                vec![long_value(&installed, "val-constrained", value)],
            ),
        ]
    };

    let create_lower =
        ProjectedCreate::try_new(&installed, person.clone(), person_fields(19), vec![])
            .unwrap_err();
    assert_code(
        &create_lower,
        ErrorCategory::InvalidInput,
        "range_constraint_violation",
    );
    assert_eq!(
        create_lower.path(),
        [
            SdkDiagnosticPathSegment::Type(person.clone()),
            SdkDiagnosticPathSegment::Field(constrained_person.clone()),
        ],
    );
    assert_signed_range_details(&create_lower, 19, "minimum", 20);

    let create_upper =
        ProjectedCreate::try_new(&installed, robot.clone(), robot_fields(51), vec![]).unwrap_err();
    assert_code(
        &create_upper,
        ErrorCategory::InvalidInput,
        "range_constraint_violation",
    );
    assert_eq!(
        create_upper.path(),
        [
            SdkDiagnosticPathSegment::Type(robot.clone()),
            SdkDiagnosticPathSegment::Field(constrained_robot.clone()),
        ],
    );
    assert_signed_range_details(&create_upper, 51, "maximum", 50);

    let hydration_lower = ProjectedThing::try_new(
        &installed,
        person.clone(),
        "0x10".into(),
        person_fields(19),
        vec![],
    )
    .unwrap_err();
    assert_stored(&hydration_lower, "range_constraint_violation");
    assert_eq!(
        hydration_lower.path(),
        [
            SdkDiagnosticPathSegment::Type(person),
            SdkDiagnosticPathSegment::Field(constrained_person),
        ],
    );
    assert_signed_range_details(&hydration_lower, 19, "minimum", 20);

    let hydration_upper = ProjectedThing::try_new(
        &installed,
        robot.clone(),
        "0x20".into(),
        robot_fields(51),
        vec![],
    )
    .unwrap_err();
    assert_stored(&hydration_upper, "range_constraint_violation");
    assert_eq!(
        hydration_upper.path(),
        [
            SdkDiagnosticPathSegment::Type(robot),
            SdkDiagnosticPathSegment::Field(constrained_robot),
        ],
    );
    assert_signed_range_details(&hydration_upper, 51, "maximum", 50);
}

#[test]
fn keys_and_unique_facts_keep_their_local_preflight_boundaries() {
    let installed = installed(BindingTarget::Python, CONSTRAINT_SCHEMA);
    let person = type_id(TypeKind::Entity, "person");
    let identifier = field(&person, "identifier");
    let handle = field(&person, "handle");
    assert!(
        installed.projection().models()[&person]
            .query_tokens()
            .fields()[&handle]
            .is_unique(),
        "the provider-enforced unique fact must remain in the installed projection",
    );
    let missing_key = ProjectedCreate::try_new(
        &installed,
        person.clone(),
        vec![
            (
                field(&person, "nickname"),
                vec![string_value(&installed, "nickname", "Ada")],
            ),
            (
                field(&person, "val-constrained"),
                vec![long_value(&installed, "val-constrained", 20)],
            ),
        ],
        vec![],
    )
    .unwrap_err();
    assert_code(
        &missing_key,
        ErrorCategory::InvalidInput,
        "missing_required_field",
    );
    assert_eq!(
        missing_key.path(),
        [
            SdkDiagnosticPathSegment::Type(person.clone()),
            SdkDiagnosticPathSegment::Field(identifier.clone()),
        ],
    );
    assert_eq!(
        missing_key
            .details()
            .get(&SdkDiagnosticName::new("actual_count").unwrap()),
        Some(&SdkDiagnosticDetailValue::Count(0)),
    );

    let person_fields = |identifier_value: &str, nickname: &str, handles: Vec<&str>| {
        vec![
            (
                identifier.clone(),
                vec![string_value(&installed, "identifier", identifier_value)],
            ),
            (
                field(&person, "nickname"),
                vec![string_value(&installed, "nickname", nickname)],
            ),
            (
                handle.clone(),
                handles
                    .into_iter()
                    .map(|value| string_value(&installed, "handle", value))
                    .collect(),
            ),
            (
                field(&person, "val-constrained"),
                vec![long_value(&installed, "val-constrained", 38)],
            ),
        ]
    };
    let first = ProjectedCreate::try_new(
        &installed,
        person.clone(),
        person_fields("data-ada", "Ada", vec!["shared", "shared"]),
        vec![],
    )
    .unwrap();
    assert_eq!(first.fields()[&handle].len(), 2);
    let second = ProjectedCreate::try_new(
        &installed,
        person.clone(),
        person_fields("data-dana", "Dana", vec!["shared"]),
        vec![],
    )
    .unwrap();
    assert_eq!(second.fields()[&handle].len(), 1);
}

#[test]
fn references_preserve_iid_precedence_and_exactly_one_key_fallback() {
    let installed = installed(BindingTarget::Python, SCHEMA);
    let person = type_id(TypeKind::Entity, "person");
    let identifier = field(&person, "identifier");
    let email = field(&person, "email");

    let by_key = ProjectedReference::try_new(
        &installed,
        person.clone(),
        None,
        vec![(
            identifier.clone(),
            string_value(&installed, "identifier", "ada"),
        )],
    )
    .unwrap();
    assert_eq!(by_key.iid(), None);
    assert_eq!(by_key.keys().len(), 1);

    let ambiguous = ProjectedReference::try_new(
        &installed,
        person.clone(),
        None,
        vec![
            (identifier, string_value(&installed, "identifier", "ada")),
            (email, string_value(&installed, "email", "ada@example.test")),
        ],
    )
    .unwrap_err();
    assert_code(
        &ambiguous,
        ErrorCategory::InvalidInput,
        "ambiguous_reference_keys",
    );

    let invalid_iid =
        ProjectedReference::try_new(&installed, person, Some("person-1".into()), vec![])
            .unwrap_err();
    assert_code(
        &invalid_iid,
        ErrorCategory::InvalidInput,
        "noncanonical_iid",
    );
}

#[test]
fn abstract_nominal_references_work_but_materialized_values_stay_concrete() {
    let installed = installed(BindingTarget::Python, SCHEMA);
    let actor = type_id(TypeKind::Entity, "actor");
    let actor_ref = iid_reference(&installed, actor.clone(), "0xa");
    assert_eq!(actor_ref.type_id(), &actor);

    let membership = type_id(TypeKind::Relation, "membership");
    let member = RoleId::new("membership", "member").unwrap();
    let create = ProjectedCreate::try_new(
        &installed,
        membership,
        vec![],
        vec![(member, vec![actor_ref.clone()])],
    )
    .unwrap();
    assert_eq!(create.roles().values().map(Vec::len).sum::<usize>(), 1);

    let abstract_create =
        ProjectedCreate::try_new(&installed, actor.clone(), vec![], vec![]).unwrap_err();
    assert_code(
        &abstract_create,
        ErrorCategory::InvalidInput,
        "model_not_constructible",
    );
    let abstract_thing =
        ProjectedThing::try_new(&installed, actor.clone(), "0xa".into(), vec![], vec![])
            .unwrap_err();
    assert_stored(&abstract_thing, "model_not_constructible");
    let abstract_player = ProjectedRolePlayer::try_new(&installed, actor_ref).unwrap_err();
    assert_stored(&abstract_player, "model_not_constructible");
}

#[test]
fn relation_roles_enforce_domain_duplicates_and_cardinality() {
    let installed = installed(BindingTarget::Python, SCHEMA);
    let membership = type_id(TypeKind::Relation, "membership");
    let member = RoleId::new("membership", "member").unwrap();
    let observer = RoleId::new("membership", "observer").unwrap();
    let person = type_id(TypeKind::Entity, "person");
    let organization = type_id(TypeKind::Entity, "organization");

    let missing =
        ProjectedCreate::try_new(&installed, membership.clone(), vec![], vec![]).unwrap_err();
    assert_code(
        &missing,
        ErrorCategory::InvalidInput,
        "missing_required_role",
    );

    let rejected = ProjectedCreate::try_new(
        &installed,
        membership.clone(),
        vec![],
        vec![(
            member.clone(),
            vec![iid_reference(&installed, organization.clone(), "0x1")],
        )],
    )
    .unwrap_err();
    assert_code(
        &rejected,
        ErrorCategory::InvalidInput,
        "role_player_not_accepted",
    );

    let too_many = ProjectedCreate::try_new(
        &installed,
        membership.clone(),
        vec![],
        vec![
            (
                member.clone(),
                vec![iid_reference(&installed, person.clone(), "0x1")],
            ),
            (
                observer.clone(),
                vec![
                    iid_reference(&installed, person.clone(), "0x1"),
                    iid_reference(&installed, organization.clone(), "0x2"),
                    iid_reference(&installed, person, "0x3"),
                ],
            ),
        ],
    )
    .unwrap_err();
    assert_code(
        &too_many,
        ErrorCategory::InvalidInput,
        "role_cardinality_violation",
    );

    let duplicate = ProjectedCreate::try_new(
        &installed,
        membership,
        vec![],
        vec![(member.clone(), vec![]), (member, vec![])],
    )
    .unwrap_err();
    assert_code(
        &duplicate,
        ErrorCategory::InvalidInput,
        "duplicate_role_token",
    );
}

#[test]
fn ordered_distinct_construction_preserves_order_and_rejects_canonical_duplicates() {
    let installed = installed_ordered();
    let person = type_id(TypeKind::Entity, "person");
    let identifier = field(&person, "identifier");
    let alias = field(&person, "tag");
    let ordered_aliases = vec![
        string_value(&installed, "tag", "analyst"),
        string_value(&installed, "tag", "mathematician"),
    ];
    let create = ProjectedCreate::try_new(
        &installed,
        person.clone(),
        vec![
            (
                identifier.clone(),
                vec![string_value(&installed, "identifier", "data-ada")],
            ),
            (alias.clone(), ordered_aliases),
        ],
        vec![],
    )
    .unwrap();
    assert_eq!(
        projected_strings(&create.fields()[&alias]),
        ["analyst", "mathematician"],
    );

    let duplicate = ProjectedCreate::try_new(
        &installed,
        person.clone(),
        vec![
            (
                identifier,
                vec![string_value(&installed, "identifier", "data-ada")],
            ),
            (
                alias.clone(),
                vec![
                    string_value(&installed, "tag", "analyst"),
                    string_value(&installed, "tag", "analyst"),
                ],
            ),
        ],
        vec![],
    )
    .unwrap_err();
    assert_code(
        &duplicate,
        ErrorCategory::InvalidInput,
        "ordered_distinct_duplicate",
    );
    assert_eq!(
        duplicate.path(),
        [
            SdkDiagnosticPathSegment::Type(person.clone()),
            SdkDiagnosticPathSegment::Field(alias),
            SdkDiagnosticPathSegment::Index(1),
        ],
    );
    assert_duplicate_details(&duplicate, 0, 1);
}

#[test]
fn ordered_distinct_players_preserve_order_and_reject_projected_identity_duplicates() {
    let installed = installed_ordered();
    let collaboration = type_id(TypeKind::Relation, "collaboration");
    let participant = RoleId::new("collaboration", "participant").unwrap();
    let person = type_id(TypeKind::Entity, "person");
    let reference = |key: &str| {
        ProjectedReference::try_new(
            &installed,
            person.clone(),
            None,
            vec![(
                field(&person, "identifier"),
                string_value(&installed, "identifier", key),
            )],
        )
        .unwrap()
    };
    let create = ProjectedCreate::try_new(
        &installed,
        collaboration.clone(),
        vec![],
        vec![(
            participant.clone(),
            vec![reference("data-ada"), reference("data-dana")],
        )],
    )
    .unwrap();
    let keys = create.roles()[&participant]
        .iter()
        .map(|reference| {
            let value = reference.keys().values().next().unwrap();
            projected_strings(std::slice::from_ref(value))[0]
        })
        .collect::<Vec<_>>();
    assert_eq!(keys, ["data-ada", "data-dana"]);

    let duplicate = ProjectedCreate::try_new(
        &installed,
        collaboration.clone(),
        vec![],
        vec![(
            participant.clone(),
            vec![reference("data-ada"), reference("data-ada")],
        )],
    )
    .unwrap_err();
    assert_code(
        &duplicate,
        ErrorCategory::InvalidInput,
        "ordered_distinct_duplicate",
    );
    assert_eq!(
        duplicate.path(),
        [
            SdkDiagnosticPathSegment::Type(collaboration),
            SdkDiagnosticPathSegment::Role(participant),
            SdkDiagnosticPathSegment::Index(1),
            SdkDiagnosticPathSegment::Type(person.clone()),
        ],
    );
    assert_duplicate_details(&duplicate, 0, 1);

    let collaboration = type_id(TypeKind::Relation, "collaboration");
    let participant = RoleId::new("collaboration", "participant").unwrap();
    let hydrated_player = |iid: &str, tags: &[&str]| {
        complete_role_player(
            &installed,
            &collaboration,
            &participant,
            person.clone(),
            iid,
            vec![
                (
                    field(&person, "identifier"),
                    vec![string_value(
                        &installed,
                        "identifier",
                        format!("person-{iid}"),
                    )],
                ),
                (
                    field(&person, "tag"),
                    tags.iter()
                        .map(|tag| string_value(&installed, "tag", *tag))
                        .collect(),
                ),
            ],
        )
    };
    let hydrated = ProjectedThing::try_new(
        &installed,
        collaboration.clone(),
        "0x20".into(),
        vec![],
        vec![(
            participant.clone(),
            vec![hydrated_player("0x10", &[]), hydrated_player("0x11", &[])],
        )],
    )
    .unwrap();
    assert_eq!(
        hydrated.roles()[&participant]
            .iter()
            .map(ProjectedRolePlayer::iid)
            .collect::<Vec<_>>(),
        ["0x10", "0x11"],
    );

    let first = hydrated_player("0x10", &["analyst"]);
    let second = hydrated_player("0x10", &["mathematician"]);
    assert_ne!(first, second);
    let duplicate = ProjectedThing::try_new(
        &installed,
        collaboration.clone(),
        "0x21".into(),
        vec![],
        vec![(participant.clone(), vec![first, second])],
    )
    .unwrap_err();
    assert_stored(&duplicate, "ordered_distinct_duplicate");
    assert_duplicate_details(&duplicate, 0, 1);
}

#[test]
fn ordered_distinct_hydration_preserves_order_and_classifies_duplicates_as_integrity() {
    let installed = installed_ordered();
    let person = type_id(TypeKind::Entity, "person");
    let identifier = field(&person, "identifier");
    let alias = field(&person, "tag");
    let thing = ProjectedThing::try_new(
        &installed,
        person.clone(),
        "0x10".into(),
        vec![
            (
                identifier.clone(),
                vec![string_value(&installed, "identifier", "data-ada")],
            ),
            (
                alias.clone(),
                vec![
                    string_value(&installed, "tag", "analyst"),
                    string_value(&installed, "tag", "mathematician"),
                ],
            ),
        ],
        vec![],
    )
    .unwrap();
    assert_eq!(
        projected_strings(&thing.fields()[&alias]),
        ["analyst", "mathematician"],
    );

    let duplicate = ProjectedThing::try_new(
        &installed,
        person.clone(),
        "0x11".into(),
        vec![
            (
                identifier,
                vec![string_value(&installed, "identifier", "data-ada")],
            ),
            (
                alias.clone(),
                vec![
                    string_value(&installed, "tag", "analyst"),
                    string_value(&installed, "tag", "analyst"),
                ],
            ),
        ],
        vec![],
    )
    .unwrap_err();
    assert_stored(&duplicate, "ordered_distinct_duplicate");
    assert_eq!(
        duplicate.path(),
        [
            SdkDiagnosticPathSegment::Type(person),
            SdkDiagnosticPathSegment::Field(alias),
            SdkDiagnosticPathSegment::Index(1),
        ],
    );
    assert_duplicate_details(&duplicate, 0, 1);
}

#[test]
fn unordered_collections_retain_multiplicity_without_a_runtime_order_contract() {
    let installed = installed(BindingTarget::Python, SCHEMA);
    let person = type_id(TypeKind::Entity, "person");
    let nickname = field(&person, "nickname");
    let mut fields = person_fields(&installed);
    fields.push((
        nickname.clone(),
        vec![
            string_value(&installed, "nickname", "nickname-same"),
            string_value(&installed, "nickname", "nickname-same"),
        ],
    ));
    let create = ProjectedCreate::try_new(&installed, person, fields, vec![]).unwrap();
    assert_eq!(create.fields()[&nickname].len(), 2);
}

#[test]
fn hydrated_things_are_complete_nonrecursive_and_classify_result_failures_as_integrity() {
    let installed = installed(BindingTarget::Python, SCHEMA);
    let person = type_id(TypeKind::Entity, "person");
    let person_thing = ProjectedThing::try_new(
        &installed,
        person.clone(),
        "0x10".into(),
        person_fields(&installed),
        vec![],
    )
    .unwrap();
    assert_eq!(person_thing.iid(), "0x10");
    assert!(person_thing.fields()[&field(&person, "nickname")].is_empty());

    let missing_field = ProjectedThing::try_new(
        &installed,
        person.clone(),
        "0x11".into(),
        vec![person_fields(&installed).remove(0)],
        vec![],
    )
    .unwrap_err();
    assert_stored(&missing_field, "missing_required_field");

    let duplicate_field_id = field(&person, "identifier");
    let duplicate_field = ProjectedThing::try_new(
        &installed,
        person.clone(),
        "0x12".into(),
        vec![
            (
                duplicate_field_id.clone(),
                vec![string_value(&installed, "identifier", "ada")],
            ),
            (
                duplicate_field_id,
                vec![string_value(&installed, "identifier", "grace")],
            ),
        ],
        vec![],
    )
    .unwrap_err();
    assert_stored(&duplicate_field, "duplicate_field_token");

    let key_only = ProjectedReference::try_new(
        &installed,
        person.clone(),
        None,
        vec![(
            field(&person, "identifier"),
            string_value(&installed, "identifier", "ada"),
        )],
    )
    .unwrap();
    let missing_player_iid = ProjectedRolePlayer::try_new(&installed, key_only).unwrap_err();
    assert_code(
        &missing_player_iid,
        ErrorCategory::Integrity,
        "hydrated_player_iid_missing",
    );

    let membership = type_id(TypeKind::Relation, "membership");
    let member = RoleId::new("membership", "member").unwrap();
    let player = complete_role_player(
        &installed,
        &membership,
        &member,
        person,
        "0x10",
        person_fields(&installed),
    );
    let relation = ProjectedThing::try_new(
        &installed,
        membership.clone(),
        "0x20".into(),
        vec![],
        vec![(member, vec![player])],
    )
    .unwrap();
    assert_eq!(relation.roles().values().map(Vec::len).sum::<usize>(), 1);

    let duplicate_role = RoleId::new("membership", "member").unwrap();
    let duplicate_role = ProjectedThing::try_new(
        &installed,
        membership.clone(),
        "0x21".into(),
        vec![],
        vec![(duplicate_role.clone(), vec![]), (duplicate_role, vec![])],
    )
    .unwrap_err();
    assert_stored(&duplicate_role, "duplicate_role_token");

    let account = type_id(TypeKind::Entity, "account");
    let nominal_account = iid_reference(&installed, account, "0x30");
    let nominal_create = ProjectedCreate::try_new(
        &installed,
        membership.clone(),
        vec![],
        vec![
            (
                RoleId::new("membership", "member").unwrap(),
                vec![iid_reference(
                    &installed,
                    type_id(TypeKind::Entity, "person"),
                    "0x10",
                )],
            ),
            (
                RoleId::new("membership", "premium").unwrap(),
                vec![nominal_account.clone()],
            ),
        ],
    )
    .unwrap();
    assert_eq!(
        nominal_create.roles()[&RoleId::new("membership", "premium").unwrap()].len(),
        1
    );

    let concrete_account = ProjectedRolePlayer::try_new(&installed, nominal_account).unwrap();
    let exact_hydration = ProjectedThing::try_new(
        &installed,
        membership.clone(),
        "0x31".into(),
        vec![],
        vec![
            (
                RoleId::new("membership", "member").unwrap(),
                vec![complete_role_player(
                    &installed,
                    &membership,
                    &RoleId::new("membership", "member").unwrap(),
                    type_id(TypeKind::Entity, "person"),
                    "0x10",
                    person_fields(&installed),
                )],
            ),
            (
                RoleId::new("membership", "premium").unwrap(),
                vec![concrete_account],
            ),
        ],
    )
    .unwrap_err();
    assert_code(
        &exact_hydration,
        ErrorCategory::Integrity,
        "hydrated_role_player_not_accepted",
    );
}

#[test]
fn repeated_iid_role_players_keep_the_narrower_type_and_inherited_key_evidence() {
    let installed = installed(BindingTarget::Python, SCHEMA);
    let account = type_id(TypeKind::Entity, "account");
    let premium = type_id(TypeKind::Entity, "premium-account");
    let role = RoleId::new("membership", "premium").unwrap();
    let parent = ProjectedReference::try_new(
        &installed,
        account.clone(),
        Some("0x30".into()),
        vec![(
            field(&account, "identifier"),
            string_value(&installed, "identifier", "premium"),
        )],
    )
    .unwrap();
    let child = iid_reference(&installed, premium.clone(), "0x30");
    for references in [
        vec![parent.clone(), child.clone()],
        vec![child.clone(), parent.clone()],
    ] {
        let create = ProjectedCreate::try_new(
            &installed,
            type_id(TypeKind::Relation, "membership"),
            vec![],
            vec![
                (
                    RoleId::new("membership", "member").unwrap(),
                    vec![iid_reference(
                        &installed,
                        type_id(TypeKind::Entity, "person"),
                        "0x10",
                    )],
                ),
                (role.clone(), references),
            ],
        )
        .unwrap();
        let players = &create.roles()[&role];
        assert_eq!(players.len(), 1);
        assert_eq!(players[0].type_id(), &premium);
        assert_eq!(players[0].iid(), Some("0x30"));
        assert_eq!(
            players[0].keys()[&field(&premium, "identifier")],
            string_value(&installed, "identifier", "premium")
        );
    }
}

#[test]
fn role_player_forms_preserve_complete_entity_fields_and_fail_closed() {
    let installed = installed(BindingTarget::Python, SCHEMA);
    let membership = type_id(TypeKind::Relation, "membership");
    let member = RoleId::new("membership", "member").unwrap();
    let read_role = &installed.projection().models()[&membership]
        .complete_read()
        .roles()[&member];
    let person = type_id(TypeKind::Entity, "person");
    let identifier = field(&person, "identifier");
    let email = field(&person, "email");
    let fields = person_fields(&installed);
    assert!(
        read_role.players().iter().any(|player| {
            player.id() == &person && player.form() == ProjectedModelForm::Complete
        })
    );
    let reference = ProjectedReference::try_new(
        &installed,
        person.clone(),
        Some("0x10".into()),
        vec![
            (
                identifier.clone(),
                string_value(&installed, "identifier", "ada"),
            ),
            (
                email.clone(),
                string_value(&installed, "email", "ada@example.test"),
            ),
        ],
    )
    .unwrap();

    let complete = ProjectedRolePlayer::try_new_complete_for_hydration(
        &installed,
        read_role,
        reference.clone(),
        fields.clone(),
    )
    .unwrap();
    assert_eq!(complete.exact_form(), Some(ProjectedModelForm::Complete));
    assert_eq!(
        complete.fields()[&email][0].value(),
        &CanonicalValue::String(CanonicalString::new("ada@example.test").unwrap())
    );
    assert!(complete.fields()[&field(&person, "nickname")].is_empty());
    assert_eq!(complete.keys().len(), 2);

    let missing_complete_key = ProjectedRolePlayer::try_new_complete_for_hydration(
        &installed,
        read_role,
        iid_reference(&installed, person.clone(), "0x11"),
        person_fields(&installed),
    )
    .unwrap_err();
    assert_code(
        &missing_complete_key,
        ErrorCategory::Integrity,
        "hydrated_reference_key_mismatch",
    );

    let observer = RoleId::new("membership", "observer").unwrap();
    let observer_read_role = &installed.projection().models()[&membership]
        .complete_read()
        .roles()[&observer];
    let event = type_id(TypeKind::Relation, "event");
    let event_identifier = field(&event, "identifier");
    let event_reference = ProjectedReference::try_new(
        &installed,
        event.clone(),
        Some("0x12".into()),
        vec![(
            event_identifier,
            string_value(&installed, "identifier", "launch"),
        )],
    )
    .unwrap();
    let exact_reference = ProjectedRolePlayer::try_new_reference_for_hydration(
        &installed,
        observer_read_role,
        event_reference,
    )
    .unwrap();
    assert_eq!(
        exact_reference.exact_form(),
        Some(ProjectedModelForm::Reference)
    );
    assert!(exact_reference.fields().is_empty());
    let missing_reference_key = ProjectedRolePlayer::try_new_reference_for_hydration(
        &installed,
        observer_read_role,
        iid_reference(&installed, event, "0x13"),
    )
    .unwrap_err();
    assert_code(
        &missing_reference_key,
        ErrorCategory::Integrity,
        "hydrated_reference_key_mismatch",
    );

    let legacy = ProjectedRolePlayer::try_new(&installed, reference.clone()).unwrap();
    assert_eq!(legacy.exact_form(), None);
    assert!(legacy.fields().is_empty());
    ProjectedThing::try_new(
        &installed,
        membership.clone(),
        "0x20".into(),
        vec![],
        vec![(member.clone(), vec![legacy])],
    )
    .unwrap();
    let wrong_form = ProjectedRolePlayer::try_new_reference_for_hydration(
        &installed,
        read_role,
        reference.clone(),
    )
    .unwrap_err();
    assert_code(
        &wrong_form,
        ErrorCategory::Integrity,
        "hydrated_role_player_form_mismatch",
    );

    let missing = ProjectedRolePlayer::try_new_complete_for_hydration(
        &installed,
        read_role,
        reference.clone(),
        vec![(
            identifier.clone(),
            vec![string_value(&installed, "identifier", "ada")],
        )],
    )
    .unwrap_err();
    assert_stored(&missing, "missing_required_field");

    let wrong = ProjectedRolePlayer::try_new_complete_for_hydration(
        &installed,
        read_role,
        reference.clone(),
        vec![
            (
                identifier.clone(),
                vec![string_value(&installed, "identifier", "ada")],
            ),
            (
                email.clone(),
                vec![string_value(&installed, "identifier", "ada")],
            ),
        ],
    )
    .unwrap_err();
    assert_stored(&wrong, "field_value_attribute_mismatch");

    let extra = ProjectedRolePlayer::try_new_complete_for_hydration(
        &installed,
        read_role,
        reference.clone(),
        vec![
            (
                identifier.clone(),
                vec![string_value(&installed, "identifier", "ada")],
            ),
            (
                email.clone(),
                vec![string_value(&installed, "email", "ada@example.test")],
            ),
            (
                field(&person, "outside"),
                vec![string_value(&installed, "email", "outside@example.test")],
            ),
        ],
    )
    .unwrap_err();
    assert_code(&extra, ErrorCategory::Integrity, "field_not_readable");

    let organization = type_id(TypeKind::Entity, "organization");
    let outside_domain = ProjectedRolePlayer::try_new_complete_for_hydration(
        &installed,
        read_role,
        iid_reference(&installed, organization, "0x30"),
        vec![],
    )
    .unwrap_err();
    assert_code(
        &outside_domain,
        ErrorCategory::Integrity,
        "hydrated_role_player_not_accepted",
    );

    let complete_relation = ProjectedRolePlayer::try_new_complete_for_hydration(
        &installed,
        read_role,
        iid_reference(&installed, membership, "0x40"),
        vec![],
    )
    .unwrap_err();
    assert_code(
        &complete_relation,
        ErrorCategory::Integrity,
        "complete_relation_role_player_unsupported",
    );

    let mut changed_fields = fields;
    changed_fields.push((
        field(&person, "nickname"),
        vec![string_value(&installed, "nickname", "nickname-other")],
    ));
    let changed = ProjectedRolePlayer::try_new_complete_for_hydration(
        &installed,
        read_role,
        reference,
        changed_fields,
    )
    .unwrap();
    assert_ne!(complete, changed);
}

#[test]
fn brands_fence_binding_targets_and_semantic_schemas() {
    let python = installed(BindingTarget::Python, SCHEMA);
    let typescript = installed(BindingTarget::TypeScript, SCHEMA);
    let person = type_id(TypeKind::Entity, "person");
    let foreign_target = string_value(&typescript, "identifier", "ada");
    let target_error = ProjectedCreate::try_new(
        &python,
        person.clone(),
        vec![
            (field(&person, "identifier"), vec![foreign_target]),
            (
                field(&person, "email"),
                vec![string_value(&python, "email", "ada@example.test")],
            ),
        ],
        vec![],
    )
    .unwrap_err();
    let identifier = field(&person, "identifier");
    let identifier_path = [
        SdkDiagnosticPathSegment::Type(person.clone()),
        SdkDiagnosticPathSegment::Field(identifier),
        SdkDiagnosticPathSegment::Index(0),
    ];
    assert_generated_token_package_mismatch(&target_error, &identifier_path, None);

    let changed_schema = SCHEMA.replace("entities:\n", "entities:\n  robot: {}\n");
    let changed = installed(BindingTarget::Python, &changed_schema);
    let foreign_semantic = string_value(&changed, "identifier", "ada");
    let semantic_error = ProjectedCreate::try_new(
        &python,
        person.clone(),
        vec![
            (field(&person, "identifier"), vec![foreign_semantic]),
            (
                field(&person, "email"),
                vec![string_value(&python, "email", "ada@example.test")],
            ),
        ],
        vec![],
    )
    .unwrap_err();
    assert_generated_token_package_mismatch(
        &semantic_error,
        &identifier_path,
        Some((
            python.projection().semantic_fingerprint().as_fingerprint(),
            changed.projection().semantic_fingerprint().as_fingerprint(),
        )),
    );

    let first_c = installed_c(SCHEMA, "first");
    let second_c = installed_c(SCHEMA, "second");
    let c_person = type_id(TypeKind::Entity, "person");
    let foreign_projection = string_value(&second_c, "identifier", "ada");
    let projection_error = ProjectedCreate::try_new(
        &first_c,
        c_person.clone(),
        vec![
            (field(&c_person, "identifier"), vec![foreign_projection]),
            (
                field(&c_person, "email"),
                vec![string_value(&first_c, "email", "ada@example.test")],
            ),
        ],
        vec![],
    )
    .unwrap_err();
    let c_identifier_path = [
        SdkDiagnosticPathSegment::Type(c_person.clone()),
        SdkDiagnosticPathSegment::Field(field(&c_person, "identifier")),
        SdkDiagnosticPathSegment::Index(0),
    ];
    assert_generated_token_package_mismatch(
        &projection_error,
        &c_identifier_path,
        Some((
            first_c
                .projection()
                .projection_fingerprint()
                .as_fingerprint(),
            second_c
                .projection()
                .projection_fingerprint()
                .as_fingerprint(),
        )),
    );
}

#[test]
fn total_payload_bytes_are_bounded_before_a_create_value_is_returned() {
    let installed = installed(BindingTarget::Python, SCHEMA);
    let person = type_id(TypeKind::Entity, "person");
    let large = format!(
        "nickname-{}",
        "x".repeat(MAX_CANONICAL_STRING_BYTES - "nickname-".len())
    );
    let aliases = (0..17)
        .map(|_| string_value(&installed, "nickname", large.clone()))
        .collect::<Vec<_>>();
    let mut fields = person_fields(&installed);
    fields.push((field(&person, "nickname"), aliases));
    let diagnostic = ProjectedCreate::try_new(&installed, person, fields, vec![]).unwrap_err();
    assert_code(
        &diagnostic,
        ErrorCategory::ResourceLimit,
        "projected_model_byte_limit_exceeded",
    );
}

// Python `__set__` and TypeScript `create` check a member's count through
// this entry before any value is encoded; it must refuse exactly as encoding.
#[test]
fn eager_member_counts_refuse_exactly_as_encoding() {
    use type_bridge_orm::validate_projected_create_member_count;

    let projection = installed(BindingTarget::Python, SCHEMA);
    let membership = type_id(TypeKind::Relation, "membership");
    let member = RoleId::new("membership", "member").unwrap();
    let observer = RoleId::new("membership", "observer").unwrap();
    let person = type_id(TypeKind::Entity, "person");
    let encoded = ProjectedCreate::try_new(
        &projection,
        membership.clone(),
        vec![],
        vec![
            (
                member.clone(),
                vec![iid_reference(&projection, person.clone(), "0x1")],
            ),
            (
                observer,
                vec![
                    iid_reference(&projection, person.clone(), "0x1"),
                    iid_reference(&projection, person.clone(), "0x2"),
                    iid_reference(&projection, person.clone(), "0x3"),
                ],
            ),
        ],
    )
    .unwrap_err();
    let eager = validate_projected_create_member_count(&projection, &membership, "observer", 3)
        .unwrap_err();
    assert_eq!(eager, encoded);
    assert_eq!(eager.code().as_str(), "role_cardinality_violation");
    validate_projected_create_member_count(&projection, &membership, "observer", 2).unwrap();
    let missing =
        validate_projected_create_member_count(&projection, &membership, "member", 0).unwrap_err();
    assert_code(
        &missing,
        ErrorCategory::InvalidInput,
        "missing_required_role",
    );

    let constrained = installed(BindingTarget::Python, CONSTRAINT_SCHEMA);
    let person = type_id(TypeKind::Entity, "person");
    let field_violation =
        validate_projected_create_member_count(&constrained, &person, "handle", 3).unwrap_err();
    assert_code(
        &field_violation,
        ErrorCategory::InvalidInput,
        "field_cardinality_violation",
    );
    assert_eq!(
        field_violation.path(),
        [
            SdkDiagnosticPathSegment::Type(person.clone()),
            SdkDiagnosticPathSegment::Field(field(&person, "handle")),
        ]
    );
    let unknown =
        validate_projected_create_member_count(&constrained, &person, "no_such_member", 1)
            .unwrap_err();
    assert_code(
        &unknown,
        ErrorCategory::InvalidInput,
        "projected_member_unknown",
    );
}

// Python and Node hydrate provider rows member by member through this entry;
// it applies the encoder's rule, naming the encoder's code as the stored
// value's broken rule.
#[test]
fn hydrated_member_counts_refuse_as_integrity_with_the_encoder_codes() {
    use type_bridge_orm::{
        validate_projected_create_member_count, validate_projected_hydrated_member_count,
    };

    let same_refusal_as_integrity = |installed, type_id: &TypeId, member, count, code| {
        let hydrated = validate_projected_hydrated_member_count(installed, type_id, member, count)
            .unwrap_err();
        let eager =
            validate_projected_create_member_count(installed, type_id, member, count).unwrap_err();
        assert_stored(&hydrated, code);
        assert_eq!(eager.code().as_str(), code);
        assert_eq!(hydrated.path(), eager.path());
        let mut stored_details = hydrated.details().clone();
        stored_details.retain(|name, _| name.as_str() != "rule");
        assert_eq!(&stored_details, eager.details());
    };

    let projection = installed(BindingTarget::Python, SCHEMA);
    let membership = type_id(TypeKind::Relation, "membership");
    validate_projected_hydrated_member_count(&projection, &membership, "observer", 2).unwrap();
    same_refusal_as_integrity(
        &projection,
        &membership,
        "observer",
        3,
        "role_cardinality_violation",
    );
    same_refusal_as_integrity(
        &projection,
        &membership,
        "member",
        0,
        "missing_required_role",
    );

    let constrained = installed(BindingTarget::Python, CONSTRAINT_SCHEMA);
    let person = type_id(TypeKind::Entity, "person");
    validate_projected_hydrated_member_count(&constrained, &person, "handle", 0).unwrap();
    same_refusal_as_integrity(
        &constrained,
        &person,
        "handle",
        3,
        "field_cardinality_violation",
    );
    same_refusal_as_integrity(
        &constrained,
        &person,
        "nickname",
        0,
        "missing_required_field",
    );
    let unknown =
        validate_projected_hydrated_member_count(&constrained, &person, "no_such_member", 1)
            .unwrap_err();
    assert_code(
        &unknown,
        ErrorCategory::Integrity,
        "hydrated_member_unknown",
    );
}

fn embedding_projection() -> InstalledRuntimeProjection {
    installed(
        BindingTarget::Rust,
        r#"format: typebridge.schema/v2
attributes:
  name: { value: string }
  embedding: { value: { type: 'vector(4, "float32")' } }
entities:
  item:
    owns:
      name: { key: true }
      embedding: { card: { min: 0, max: 1 } }
"#,
    )
}

#[test]
fn a_noncanonical_stored_vector_is_an_integrity_failure() {
    let installed = embedding_projection();
    let embedding = type_id(TypeKind::Attribute, "embedding");
    for elements in [vec![], vec![f32::NAN, 0.0, 0.0, 0.0], vec![0.0; 65536]] {
        let refused = ProjectedAttributeValue::try_from_hydrated_attribute_value(
            &installed,
            embedding.clone(),
            &AttributeValue::Vector(elements),
        )
        .unwrap_err();
        assert_stored(&refused, "wrong_scalar_domain");
        assert_eq!(
            refused.path(),
            [SdkDiagnosticPathSegment::Type(embedding.clone())]
        );
    }
}

/// A literal a statement writes is checked against its field's value type
/// before anything is sent: a vector of another length is a value of
/// another type, `wrong_scalar_domain` at the written thing and its field.
#[test]
fn a_written_vector_of_another_length_is_refused_at_its_field() {
    use type_bridge_contract::query_steps::{Thing, Value, insert_many};
    use type_bridge_contract::value::CanonicalVector;
    let installed = embedding_projection();
    let item = type_id(TypeKind::Entity, "item");
    let embedding = field(&item, "embedding");
    let vector = |length: usize| {
        Value::literal(CanonicalValue::Vector(
            CanonicalVector::new(vec![1.0; length]).unwrap(),
        ))
    };
    let coke = Thing::get(
        item.clone(),
        AttributeId::new("name").unwrap(),
        Value::literal(CanonicalValue::String(
            CanonicalString::new("Coke").unwrap(),
        )),
    );
    installed
        .validate_written_literals(&coke.set(vec![(embedding.clone(), vector(4))]))
        .unwrap();
    let at_field = [
        SdkDiagnosticPathSegment::Type(item.clone()),
        SdkDiagnosticPathSegment::Field(embedding.clone()),
    ];
    for step in [
        coke.set(vec![(embedding.clone(), vector(3))]),
        insert_many(
            item.clone(),
            vec![
                vec![(embedding.clone(), vector(4))].into(),
                vec![(embedding.clone(), vector(3))].into(),
            ],
        ),
    ] {
        let refused = installed.validate_written_literals(&step).unwrap_err();
        assert_code(&refused, ErrorCategory::InvalidInput, "wrong_scalar_domain");
        assert_eq!(refused.path(), at_field);
    }
}

const PLAYER_SHOP: &str = r#"format: typebridge.schema/v2
attributes:
  sku:
    value:
      type: string
      regex: "^I[0-9]+$"
  stock: { value: integer }
  name: { value: string }
entities:
  item:
    owns:
      sku: { key: true }
      stock: { card: 1 }
  book:
    sub: item
  shop:
    owns: { name: { key: true } }
  listing:
    owns: { sku: { key: true } }
relations:
  purchase:
    relates:
      product: { card: 1 }
      alternatives: { card: { min: 0, max: 2 } }
plays:
  item:
    purchase: [product, alternatives]
  listing:
    purchase: [alternatives]
  shop:
    purchase: [alternatives]
"#;

#[test]
fn relation_record_round_trips_typed_key_matches_without_the_read_iid_or_non_key_fields() {
    let installed = installed(BindingTarget::Python, PLAYER_SHOP);
    let purchase = type_id(TypeKind::Relation, "purchase");
    let product = RoleId::new("purchase", "product").unwrap();
    let alternatives = RoleId::new("purchase", "alternatives").unwrap();
    let book = type_id(TypeKind::Entity, "book");
    let shop = type_id(TypeKind::Entity, "shop");
    let line = ProjectedThing::try_new(
        &installed,
        purchase.clone(),
        "0x1e01".to_owned(),
        vec![],
        vec![
            (
                product.clone(),
                vec![complete_role_player(
                    &installed,
                    &purchase,
                    &product,
                    book.clone(),
                    "0x1e02",
                    vec![
                        (
                            field(&book, "sku"),
                            vec![string_value(&installed, "sku", "I1")],
                        ),
                        (
                            field(&book, "stock"),
                            vec![
                                ProjectedAttributeValue::try_new(
                                    &installed,
                                    type_id(TypeKind::Attribute, "stock"),
                                    CanonicalValue::Long(3),
                                )
                                .unwrap(),
                            ],
                        ),
                    ],
                )],
            ),
            (
                alternatives.clone(),
                vec![complete_role_player(
                    &installed,
                    &purchase,
                    &alternatives,
                    shop.clone(),
                    "0x1e03",
                    vec![(
                        field(&shop, "name"),
                        vec![string_value(&installed, "name", "North")],
                    )],
                )],
            ),
        ],
    )
    .unwrap();
    let json = line.to_json(&installed).unwrap();
    assert_eq!(
        json,
        r#"{"alternatives":[{"name":"North"}],"product":{"$type":"book","sku":"I1"}}"#
    );
    let input = ProjectedCreate::try_from_json(&installed, purchase, &json).unwrap();
    assert_eq!(input.to_json(&installed).unwrap(), json);
    assert_eq!(
        input.roles()[&product][0].player_key(&installed).unwrap(),
        line.roles()[&product][0]
            .reference()
            .player_key(&installed)
            .unwrap()
    );
    assert_eq!(input.roles()[&product][0].type_id(), &book);
    assert!(input.roles()[&product][0].iid().is_none());
    assert_eq!(input.step_row(&installed).unwrap().players.len(), 2);
}

#[test]
fn role_documents_check_the_player_domain_key_value_names_and_count() {
    let installed = installed(BindingTarget::Rust, PLAYER_SHOP);
    let read = |text| {
        ProjectedCreate::try_from_json(&installed, type_id(TypeKind::Relation, "purchase"), text)
    };
    // A sequence with multiple accepted types and a missing optional role.
    read(r#"{"product":{"$type":"item","sku":"I2"},"alternatives":[{"$type":"listing","sku":"I1"},{"name":"North"}]}"#).unwrap();
    read(r#"{"product":{"$type":"item","sku":"I2"},"alternatives":null}"#).unwrap();
    for (json, code) in [
        (r#"{"product":{"sku":"I1"}}"#, "incompatible_role_player"),
        (
            r#"{"product":{"name":"North"}}"#,
            "incompatible_role_player",
        ),
        (
            r#"{"product":{"$type":"listing","sku":"I1"}}"#,
            "incompatible_role_player",
        ),
        (
            r#"{"product":{"$type":"item","sku":"I1","sku":"I2"}}"#,
            "record_json_malformed",
        ),
        (
            r#"{"product":{"$type":"item","sku":"I1","stock":3}}"#,
            "ambiguous_reference_keys",
        ),
        (
            r#"{"product":{"$type":"item","sku":2}}"#,
            "json_value_invalid",
        ),
        (
            r#"{"product":{"$type":"item","sku":"invalid"}}"#,
            "regex_constraint_violation",
        ),
        (
            r#"{"product":{"$type":"item"}}"#,
            "missing_reference_identity",
        ),
        (r#"{"product":null}"#, "missing_required_role"),
        (
            r#"{"product":[{"$type":"item","sku":"I1"},{"$type":"item","sku":"I2"}]}"#,
            "role_cardinality_violation",
        ),
    ] {
        let error = read(json).unwrap_err();
        assert_eq!(error.code().as_str(), code, "{json}");
        assert!(
            error.path().contains(&SdkDiagnosticPathSegment::Role(
                RoleId::new("purchase", "product").unwrap()
            )),
            "{error:?}"
        );
    }
}

#[test]
fn role_models_without_one_usable_key_require_a_binding() {
    let installed = installed(BindingTarget::Python, SCHEMA);
    let person = type_id(TypeKind::Entity, "person");
    let player = ProjectedReference::try_new(
        &installed,
        person.clone(),
        Some("0x1e01".to_owned()),
        vec![(
            field(&person, "identifier"),
            string_value(&installed, "identifier", "ada"),
        )],
    )
    .unwrap();
    assert_eq!(
        player.step_player(&installed).unwrap_err().code().as_str(),
        "incompatible_role_player"
    );
    let iid_only = iid_reference(&installed, type_id(TypeKind::Entity, "account"), "0x1e02");
    assert_eq!(
        iid_only
            .step_player(&installed)
            .unwrap_err()
            .code()
            .as_str(),
        "incompatible_role_player"
    );
}

#[test]
fn a_bad_second_player_retains_its_row_index_and_an_integer_key_keeps_its_precision() {
    let projection = installed_c(
        r#"format: typebridge.schema/v2
attributes:
  serial: { value: integer }
  instant: { value: datetime-tz }
entities:
  parcel:
    owns: { serial: { key: true } }
  appointment:
    owns: { instant: { key: true } }
relations:
  delivery:
    relates:
      shipment: { card: 1 }
      arrival: { card: { min: 0, max: 1 } }
plays:
  parcel: { delivery: [shipment] }
  appointment: { delivery: [arrival] }
"#,
        "parcel_shop",
    );
    let delivery = type_id(TypeKind::Relation, "delivery");
    let batch = |text: &str| ProjectedCreate::step_rows_from_json(&projection, &delivery, text);
    let one = r#"{"shipment":{"serial":9007199254740993}}"#;
    let record = ProjectedCreate::try_from_json(&projection, delivery.clone(), one).unwrap();
    assert_eq!(record.to_json(&projection).unwrap(), one);
    assert!(batch("[]").unwrap().is_empty());
    assert_eq!(batch(&format!("[{one},{one}]")).unwrap().len(), 2);
    let error = batch(&format!(r#"[{one},{{"shipment":{{"serial":"wrong"}}}}]"#)).unwrap_err();
    assert_eq!(error.code().as_str(), "json_value_invalid");
    assert_eq!(
        error.path().first(),
        Some(&SdkDiagnosticPathSegment::Index(1))
    );
    assert!(error.path().contains(&SdkDiagnosticPathSegment::Role(
        RoleId::new("delivery", "shipment").unwrap()
    )));
    // Zoned datetime equality compares instants. Its key needs an explicit binding.
    let zoned =
        batch(r#"[{"shipment":{"serial":1},"arrival":{"instant":"2026-01-01T00:00:00Z"}}]"#)
            .unwrap_err();
    assert_eq!(zoned.code().as_str(), "incompatible_role_player");
    assert!(zoned.path().contains(&SdkDiagnosticPathSegment::Role(
        RoleId::new("delivery", "arrival").unwrap()
    )));
}
