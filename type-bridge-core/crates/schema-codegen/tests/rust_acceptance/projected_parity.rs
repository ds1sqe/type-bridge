use std::any::TypeId as RustTypeId;
use std::collections::BTreeSet;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use generated::*;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use type_bridge::__codegen::{
    CompleteModel, EncodedCreate, EncodedReference, EncodedScalar, IntoEncodedCreate,
    MaterializeModel,
};
use type_bridge_contract::codec::from_canonical_json;
use type_bridge_contract::id::{AttributeId, TypeId, TypeKind};
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::sdk_diagnostic::SdkExecutionDiagnostic;
use type_bridge_contract::value::CanonicalValue;
use type_bridge_orm::{InstalledRuntimeProjection, ProjectedAttributeValue, ProjectedCreate};

const REPORT_FORMAT: &str = "typebridge.projected-parity-report/v1";
const SEMANTIC_PROFILE_ENV: &str = "TYPE_BRIDGE_PROJECTED_SEMANTIC_PROFILE";
const REPORT_ENV: &str = "TYPE_BRIDGE_PROJECTED_RUST_REPORT";
const ROOT_ENV: &str = "TYPE_BRIDGE_PROJECTED_REPOSITORY_ROOT";
const SCHEMA_RELATIVE: &str = "tests/contracts/sdk_conformance/models/schema.yaml";
const JOURNEY_RELATIVE: &str = "tests/contracts/sdk_conformance/models/journey.json";
const MAX_REPORT_BYTES: usize = 256 * 1024;
const MAX_AUTHORITY_BYTES: u64 = 1024 * 1024;

struct Constructed {
    ada: EncodedCreate,
    dana: EncodedCreate,
    negative_robot: EncodedCreate,
    positive_robot: EncodedCreate,
    plain: EncodedCreate,
    interaction_person: EncodedCreate,
    interaction_robot: EncodedCreate,
    interaction_absent: EncodedCreate,
    link: EncodedCreate,
    container: EncodedCreate,
    /// The create records, in the order a store keeps them.
    records: Vec<Vec<u8>>,
}

fn person_create(
    identifier: &str,
    nickname: &str,
    aliases: &[&str],
    score: i64,
    foo_bar: Option<i64>,
    score_gte: Option<i64>,
) -> Result<PersonNew, ValidationError> {
    let mut input = Person::new()
        .aliases(aliases.iter().copied())
        .identifier(identifier)
        .nickname(nickname)
        .score(score)
        .val_bool(false)
        .val_constrained(score)
        .val_date(Date::try_new("2026-08-12")?)
        .val_datetime(DateTime::try_new("2026-08-12T09:30:00")?)
        .val_datetime_tz(DateTimeTz::try_new("2026-08-12T09:30:00Z")?)
        .val_decimal(Decimal::try_new("38.5")?)
        .val_double(38.0)
        .val_duration(Duration::try_new("PT38S")?);
    if let Some(value) = foo_bar {
        input = input.foo__bar(value);
    }
    if let Some(value) = score_gte {
        input = input.score__gte(value);
    }
    input.build()
}

fn person_ref(identifier: &str) -> Result<PersonRef, ValidationError> {
    PersonRef::from_key(Identifier::new(identifier)?)
}

fn constructed_observations() -> Result<Constructed, Box<dyn std::error::Error>> {
    let ada = person_create(
        "data-ada",
        "Ada",
        &["analyst", "mathematician"],
        38,
        Some(1),
        Some(2),
    )?;
    let dana = person_create("data-dana", "Dana", &[], 41, None, None)?;
    let negative_robot = Robot::new()
        .robot_id(RobotId::new(-7)?)
        .val_constrained(ValConstrained::new(38)?);
    let positive_robot = Robot::new()
        .robot_id(RobotId::new(7)?)
        .val_constrained(ValConstrained::new(38)?);
    let plain = PlainActivity::new(person_ref("data-ada")?);
    let interaction_person = Interaction::new(
        Identifier::new("interaction-person")?,
        person_ref("data-ada")?,
    )
    .actor(InteractionActorRef::Person(person_ref("data-ada")?));
    let interaction_robot = Interaction::new(Identifier::new("interaction-robot")?, person_ref("data-ada")?).actor(InteractionActorRef::Robot(RobotRef::from_key(
            RobotId::new(7)?,
        )?));
    let interaction_absent = Interaction::new(
        Identifier::new("interaction-absent")?,
        person_ref("data-ada")?,
    );
    let link = NetworkLink::new().identifier(Identifier::new("network-link-ordered")?).destination(person_ref("data-dana")?).origin(person_ref("data-ada")?)
    .participant(vec![person_ref("data-ada")?, person_ref("data-dana")?]);
    let container = Container::new().item(vec![EventRef::from_iid(
        type_bridge::Iid::new("0x01").unwrap(),
    )?]);
    let records = vec![
        SCHEMA.encode_create(ada.clone())?,
        SCHEMA.encode_create(dana.clone())?,
        SCHEMA.encode_create(negative_robot.clone())?,
        SCHEMA.encode_create(positive_robot.clone())?,
        SCHEMA.encode_create(plain.clone())?,
        SCHEMA.encode_create(link.clone())?,
        SCHEMA.encode_create(interaction_person.clone())?,
        SCHEMA.encode_create(interaction_robot.clone())?,
        SCHEMA.encode_create(interaction_absent.clone())?,
        SCHEMA.encode_create(container.clone())?,
    ];
    Ok(Constructed {
        records,
        ada: ada.into_encoded_create()?,
        dana: dana.into_encoded_create()?,
        negative_robot: negative_robot.into_encoded_create()?,
        positive_robot: positive_robot.into_encoded_create()?,
        plain: plain.into_encoded_create()?,
        interaction_person: interaction_person.into_encoded_create()?,
        interaction_robot: interaction_robot.into_encoded_create()?,
        interaction_absent: interaction_absent.into_encoded_create()?,
        link: link.into_encoded_create()?,
        container: container.into_encoded_create()?,
    })
}

struct ForeignFenceObservation {
    construction: SdkExecutionDiagnostic,
    hydration: type_bridge::Error,
    hydration_public_result_published: bool,
    provider_text_exposed: bool,
}

fn install_projection<S: type_bridge::Schema>(
    package: type_bridge::SchemaPackage<S>,
) -> Result<InstalledRuntimeProjection, Box<dyn std::error::Error>> {
    Ok(InstalledRuntimeProjection::from_verified_rust_json(
        package.runtime_projection_json().as_bytes(),
        package.semantic_fingerprint_json().as_bytes(),
        package.projection_fingerprint_json().as_bytes(),
    )?)
}

fn foreign_construction_diagnostic(
    local: &InstalledRuntimeProjection,
    foreign: &InstalledRuntimeProjection,
) -> Result<SdkExecutionDiagnostic, Box<dyn std::error::Error>> {
    let generated = foreign::Counter::new(foreign::CounterValue::new(38)?);
    let encoded = generated.into_encoded_create()?;
    let encoded_type: TypeId = from_canonical_json(encoded.type_id_json().as_bytes())?;
    let foreign_type: TypeId = from_canonical_json(foreign::Counter::TYPE_ID_JSON.as_bytes())?;
    let local_type: TypeId = from_canonical_json(Counter::TYPE_ID_JSON.as_bytes())?;
    if encoded_type != foreign_type || foreign_type != local_type {
        return Err(
            "generated Counter construction did not retain its exact model identity".into(),
        );
    }
    let [(owns_json, encoded_values)] = encoded.fields() else {
        return Err("generated foreign Counter create did not encode exactly one field".into());
    };
    if *owns_json != foreign::Counter::COUNTER_VALUE.owns_id_json() {
        return Err("generated foreign Counter create encoded the wrong ownership identity".into());
    }
    let owns = OwnsFactId::new(foreign_type.clone(), AttributeId::new("counter_value")?)?;
    let [EncodedScalar::Long(value)] = encoded_values.as_slice() else {
        return Err("generated foreign Counter create encoded the wrong scalar evidence".into());
    };
    let attribute_type = TypeId::new(TypeKind::Attribute, owns.attribute().label().as_str())?;
    let projected_value =
        ProjectedAttributeValue::try_new(foreign, attribute_type, CanonicalValue::Long(*value))?;
    let projected = ProjectedCreate::try_new(
        foreign,
        foreign_type,
        vec![(owns, vec![projected_value])],
        vec![],
    )?;
    if projected.semantic_fingerprint() != foreign.projection().semantic_fingerprint()
        || projected.projection_fingerprint() != foreign.projection().projection_fingerprint()
        || projected.semantic_fingerprint() == local.projection().semantic_fingerprint()
    {
        return Err(
            "foreign generated construction was not branded by its installed package".into(),
        );
    }
    projected
        .validate_for(local)
        .err()
        .ok_or_else(|| "foreign generated construction unexpectedly validated locally".into())
}

struct Hydrated {
    ada: Person,
    negative_robot: Robot,
    positive_robot: Robot,
    plain: PlainActivity,
    interaction_person: Interaction,
    interaction_robot: Interaction,
    interaction_absent: Interaction,
    link: NetworkLink,
    container: Container,
    foreign_fence: ForeignFenceObservation,
}

/// Seal `record` as a store keeps it, under the schema and profile of `like`.
fn stored(like: &[u8], record: Value) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut envelope: Value = serde_json::from_slice(like)?;
    let mut seal = envelope
        .as_object_mut()
        .and_then(|envelope| envelope.remove("fingerprint"))
        .ok_or("a record is sealed")?;
    envelope["record"] = record;
    fn field(digest: &mut Sha256, value: &[u8]) {
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value);
    }
    let text = |name: &str| seal[name].as_str().map(str::as_bytes).ok_or("a seal is text");
    let mut digest = Sha256::new();
    digest.update(b"typebridge.fingerprint/v1\0");
    field(&mut digest, text("domain")?);
    field(&mut digest, text("canonicalization")?);
    digest.update([1]); // a semantic profile follows
    field(&mut digest, text("semantic_profile")?);
    field(&mut digest, &serde_json::to_vec(&envelope)?);
    seal["digest"] = json!(format!("{:x}", digest.finalize()));
    envelope["fingerprint"] = seal;
    Ok(serde_json::to_vec(&envelope)?)
}

/// The records a store keeps; a value is read back by decoding its record.
/// A relation's stored record embeds each player's stored record, so a
/// player is stored before the relations it plays in.
#[derive(Default)]
struct Store {
    records: Vec<Value>,
}

impl Store {
    fn read<M>(&mut self, created: &[u8]) -> Result<M, Box<dyn std::error::Error>>
    where
        M: CompleteModel<Schema = AppSchema> + MaterializeModel,
    {
        let envelope: Value = serde_json::from_slice(created)?;
        let mut record = envelope["record"].clone();
        let kind = record["kind"].as_str().ok_or("a record has a kind")?;
        record["kind"] = json!(kind.replace("_create", "_snapshot"));
        record["iid"] = json!(format!("0x{:02x}", self.records.len() + 1));
        let players = record
            .get_mut("roles")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .filter_map(|role| role["member"].get_mut("values").and_then(Value::as_array_mut))
            .flatten();
        for player in players {
            if player["reference"].get("iid").is_none() {
                // Named by its key: embed what is stored.
                let stored = self.named(&player["reference"]);
                player["reference"]["iid"] = stored["iid"].clone();
                player["form"] = json!("complete");
                player["fields"] = stored["fields"].clone();
            }
        }
        let bytes = stored(created, record.clone())?;
        self.records.push(record);
        Ok(SCHEMA.decode_snapshot(&bytes)?)
    }

    fn named(&self, reference: &Value) -> &Value {
        let keys = reference["keys"].as_array().expect("a named reference has keys");
        self.records
            .iter()
            .find(|record| {
                record["type"] == reference["type"]
                    && keys.iter().all(|key| {
                        record["fields"].as_array().into_iter().flatten().any(|field| {
                            field["identity"] == key["identity"]
                                && field["member"]["values"] == json!([key["value"]])
                        })
                    })
            })
            .expect("a role player is stored before its relation")
    }
}

fn hydrated_observations(
    constructed: &Constructed,
) -> Result<Hydrated, Box<dyn std::error::Error>> {
    // A missing required member is refused when the value is encoded.
    let missing = SCHEMA.encode_create(Robot::new().robot_id(7)).unwrap_err();
    assert_eq!(missing.code(), "missing_required_field");
    assert_eq!(
        format!("{:?}", missing.path()),
        r#"[Identifier("entity:robot"), Identifier("robot:val_constrained")]"#
    );

    let mut store = Store::default();
    let [ada, dana, negative_robot, positive_robot, plain, link, person, robot, absent, container] =
        &constructed.records[..]
    else {
        return Err("a store keeps the ten constructed records".into());
    };
    let ada = store.read(ada)?;
    store.read::<Person>(dana)?;
    let negative_robot = store.read(negative_robot)?;
    let positive_robot = store.read(positive_robot)?;
    let plain = store.read(plain)?;
    let link = store.read(link)?;
    let interaction_person = store.read(person)?;
    let interaction_robot = store.read(robot)?;
    let interaction_absent = store.read(absent)?;
    let container = store.read(container)?;

    let local_installed = install_projection(SCHEMA)?;
    let foreign_installed = install_projection(foreign::SCHEMA)?;
    let construction = foreign_construction_diagnostic(&local_installed, &foreign_installed)?;
    // The local package's public decode refuses a foreign package's record
    // by its schema identity, before any value is published.
    let foreign_record = foreign::SCHEMA.encode_attribute(foreign::Identifier::new("data-ada")?)?;
    let (hydration, hydration_public_result_published) =
        match SCHEMA.decode_attribute::<Identifier>(&foreign_record) {
            Ok(_) => return Err("a foreign record decoded in the local package".into()),
            Err(error) => (error, false),
        };
    let provider_text_exposed =
        ["data-ada", "Ada", "analyst", "mathematician"]
            .iter()
            .any(|provider_text| {
                construction.message().as_str().contains(provider_text)
                    || hydration.to_string().contains(provider_text)
            });
    if provider_text_exposed {
        return Err("foreign package-fence diagnostic exposed provider evidence".into());
    }
    let foreign_fence = ForeignFenceObservation {
        construction,
        hydration,
        hydration_public_result_published,
        provider_text_exposed,
    };

    Ok(Hydrated {
        ada,
        negative_robot,
        positive_robot,
        plain,
        interaction_person,
        interaction_robot,
        interaction_absent,
        link,
        container,
        foreign_fence,
    })
}

fn with_field(
    encoded: &EncodedCreate,
    token: &'static str,
    values: Vec<EncodedScalar>,
) -> EncodedCreate {
    let mut fields = encoded.fields().to_vec();
    if let Some((_, existing)) = fields.iter_mut().find(|(candidate, _)| *candidate == token) {
        *existing = values;
    } else {
        fields.push((token, values));
    }
    EncodedCreate::new(encoded.type_id_json(), fields, encoded.roles().to_vec())
}

fn without_field(encoded: &EncodedCreate, token: &'static str) -> EncodedCreate {
    EncodedCreate::new(
        encoded.type_id_json(),
        encoded
            .fields()
            .iter()
            .filter(|(candidate, _)| *candidate != token)
            .cloned()
            .collect(),
        encoded.roles().to_vec(),
    )
}

fn with_role(
    encoded: &EncodedCreate,
    token: &'static str,
    players: Vec<EncodedReference>,
) -> EncodedCreate {
    let mut roles = encoded.roles().to_vec();
    if let Some((_, existing)) = roles.iter_mut().find(|(candidate, _)| *candidate == token) {
        *existing = players;
    } else {
        roles.push((token, players));
    }
    EncodedCreate::new(encoded.type_id_json(), encoded.fields().to_vec(), roles)
}

fn without_role(encoded: &EncodedCreate, token: &'static str) -> EncodedCreate {
    EncodedCreate::new(
        encoded.type_id_json(),
        encoded.fields().to_vec(),
        encoded
            .roles()
            .iter()
            .filter(|(candidate, _)| *candidate != token)
            .cloned()
            .collect(),
    )
}

fn rejected<T>(
    families: &mut BTreeSet<&'static str>,
    family: &'static str,
    result: Result<T, ValidationError>,
    expected_codes: &[&str],
) -> ValidationError {
    let error = result.err().unwrap_or_else(|| {
        panic!("provider-free {family} projection probe unexpectedly succeeded")
    });
    assert!(
        expected_codes.contains(&error.code().as_str()),
        "{family} returned unexpected code {} at {}",
        error.code(),
        error.field()
    );
    assert!(
        families.insert(family),
        "duplicate rejection family {family}"
    );
    error
}

struct ConstraintEvidence {
    observation: Value,
    scalar_duplicate: ValidationError,
    player_duplicate: ValidationError,
}

fn constraint_observation(
    constructed: &Constructed,
) -> Result<ConstraintEvidence, Box<dyn std::error::Error>> {
    let validator = SCHEMA.generated_projection_validator()?;
    let ada = constructed.ada.clone();
    let plain = constructed.plain.clone();
    let container = constructed.container.clone();
    let mut families = BTreeSet::new();

    rejected(
        &mut families,
        "abstract_constructibility",
        validator.validate_create(&EncodedCreate::new(Actor::TYPE_ID_JSON, vec![], vec![])),
        &["model_not_constructible"],
    );
    rejected(
        &mut families,
        "allowed_values",
        Nickname::new("Grace"),
        &["values_constraint_violation"],
    );
    rejected(
        &mut families,
        "field_constructibility",
        validator.validate_create(&with_field(
            &ada,
            Party::PARTY_NAME.owns_id_json(),
            vec![EncodedScalar::String("Ada".to_owned())],
        )),
        &["unexpected_field_evidence"],
    );
    rejected(
        &mut families,
        "inherited_owns",
        validator.validate_create(&with_field(
            &ada,
            Person::NICKNAME.owns_id_json(),
            vec![EncodedScalar::Long(38)],
        )),
        &["wrong_scalar_domain"],
    );
    rejected(
        &mut families,
        "inherited_plays",
        validator.validate_create(&with_role(
            &plain,
            PlainActivity::PARTICIPANT.role_id_json(),
            vec![RobotRef::from_key(RobotId::new(7)?)?.into_encoded_reference()?],
        )),
        &["role_player_not_accepted"],
    );
    rejected(
        &mut families,
        "inherited_relates",
        validator.validate_create(&without_role(
            &plain,
            PlainActivity::PARTICIPANT.role_id_json(),
        )),
        &["missing_required_role"],
    );
    let event = Event::new(person_ref("data-ada")?).into_encoded_create()?;
    rejected(
        &mut families,
        "invalid_player_type",
        validator.validate_create(&with_role(
            &event,
            Event::SUBJECT.role_id_json(),
            vec![RobotRef::from_key(RobotId::new(7)?)?.into_encoded_reference()?],
        )),
        &["role_player_not_accepted"],
    );
    rejected(
        &mut families,
        "key",
        validator.validate_create(&without_field(&ada, Person::IDENTIFIER.owns_id_json())),
        &["missing_required_field"],
    );
    rejected(
        &mut families,
        "maximum_cardinality",
        validator.validate_create(&with_field(
            &ada,
            Person::ALIASES.owns_id_json(),
            ["one", "two", "three", "four"]
                .into_iter()
                .map(|value| EncodedScalar::String(value.to_owned()))
                .collect(),
        )),
        &["field_cardinality_violation"],
    );
    let player_duplicate = rejected(
        &mut families,
        "ordered_distinct_player",
        NetworkLink::new().identifier(Identifier::new("network-link-duplicate")?).destination(person_ref("data-dana")?).origin(person_ref("data-ada")?).participant(vec![person_ref("data-ada")?, person_ref("data-ada")?]).build(),
        &["ordered_distinct_duplicate"],
    );
    let scalar_duplicate = rejected(
        &mut families,
        "ordered_distinct_scalar",
        person_create(
            "data-ada",
            "Ada",
            &["analyst", "analyst"],
            38,
            Some(1),
            Some(2),
        ),
        &["ordered_distinct_duplicate"],
    );
    rejected(
        &mut families,
        "ownership_cardinality",
        validator.validate_create(&with_field(
            &ada,
            Person::SCORE.owns_id_json(),
            vec![EncodedScalar::Long(38), EncodedScalar::Long(39)],
        )),
        &["field_cardinality_violation"],
    );
    let range_error = rejected(
        &mut families,
        "range",
        validator.validate_create(&with_field(
            &ada,
            Person::VAL_CONSTRAINED.owns_id_json(),
            vec![EncodedScalar::Long(81)],
        )),
        &["range_constraint_violation"],
    );
    rejected(
        &mut families,
        "regex",
        validator.validate_create(&with_field(
            &ada,
            Person::NICKNAME.owns_id_json(),
            vec![EncodedScalar::String("ada".to_owned())],
        )),
        &["regex_constraint_violation"],
    );
    rejected(
        &mut families,
        "required_cardinality",
        validator.validate_create(&EncodedCreate::new(Counter::TYPE_ID_JSON, vec![], vec![])),
        &["missing_required_field"],
    );
    rejected(
        &mut families,
        "role_cardinality",
        validator.validate_create(&with_role(
            &container,
            Container::ITEM.role_id_json(),
            ["0x01", "0x02", "0x03"]
                .into_iter()
                .map(|iid| EventRef::from_iid(type_bridge::Iid::new(iid).unwrap()).and_then(|value| value.into_encoded_reference()))
                .collect::<Result<Vec<_>, _>>()?,
        )),
        &["role_cardinality_violation"],
    );
    let employment = Employment::new(person_ref("data-ada")?).into_encoded_create()?;
    rejected(
        &mut families,
        "role_constructibility",
        validator.validate_create(&with_role(
            &employment,
            Membership::MEMBER.role_id_json(),
            vec![person_ref("data-ada")?.into_encoded_reference()?],
        )),
        &["role_not_creatable"],
    );
    rejected(
        &mut families,
        "scalar_domain",
        validator.validate_create(&with_field(
            &ada,
            Person::SCORE.owns_id_json(),
            vec![EncodedScalar::String("38".to_owned())],
        )),
        &["wrong_scalar_domain"],
    );

    let expected = BTreeSet::from([
        "abstract_constructibility",
        "allowed_values",
        "field_constructibility",
        "inherited_owns",
        "inherited_plays",
        "inherited_relates",
        "invalid_player_type",
        "key",
        "maximum_cardinality",
        "ordered_distinct_player",
        "ordered_distinct_scalar",
        "ownership_cardinality",
        "range",
        "regex",
        "required_cardinality",
        "role_cardinality",
        "role_constructibility",
        "scalar_domain",
    ]);
    assert_eq!(
        families, expected,
        "projected rejection-family ledger is complete"
    );
    assert_eq!(range_error.code(), "range_constraint_violation");
    assert_eq!(
        range_error.field(),
        "entity:person.person:val_constrained",
        "generated validation answers the core's typed path"
    );
    assert!(
        scalar_duplicate.field().contains("aliases[1]"),
        "scalar duplicate retained its rejected index"
    );
    assert!(
        player_duplicate.field().contains("participant[1]"),
        "player duplicate retained its rejected index"
    );

    let aliases_metadata: Value = serde_json::from_str(Person::ALIASES.metadata_json())?;
    assert_eq!(
        aliases_metadata["unique"], true,
        "provider-owned uniqueness is retained"
    );
    let range_metadata: Value = serde_json::from_str(Person::VAL_CONSTRAINED.metadata_json())?;
    let range_annotation = range_metadata["annotations"]
        .as_array()
        .and_then(|annotations| {
            annotations
                .iter()
                .find(|annotation| annotation["id"]["kind"]["kind"] == "range")
        })
        .expect("val_constrained retains its generated range annotation");
    assert_eq!(
        range_annotation["value"]["value"]["upper"],
        json!({"kind": "long", "value": "80"})
    );
    let rejection_families = families
        .into_iter()
        .map(|family| {
            json!({
                "family": family,
                "rejected": true,
                "rejected_before_provider_io": true,
            })
        })
        .collect::<Vec<_>>();

    Ok(ConstraintEvidence {
        observation: json!({
            "provider_enforced_families": [{
                "family": "unique",
                "local_preflight": "not_applicable",
                "projection_fact_retained": true,
                "provider_enforced": true,
            }],
            "rejection_families": rejection_families,
            "representative_diagnostic": {
                "category": "invalid_input",
                "code": "range_constraint_violation",
                "details": {
                    "actual": {"kind": "signed", "value": "81"},
                    "maximum": {"kind": "signed", "value": "80"},
                },
                "path": [
                    {"kind": "type", "value": "entity:person"},
                    {"kind": "field", "value": "person:val_constrained"},
                ],
                "provider_calls": 0,
            },
            "scalar_domains": [
                "boolean", "date", "datetime", "datetime_tz", "decimal", "double",
                "duration", "long", "string",
            ],
        }),
        scalar_duplicate,
        player_duplicate,
    })
}

fn field_values<'a>(value: &'a EncodedCreate, field: &str) -> &'a [EncodedScalar] {
    &value
        .fields()
        .iter()
        .find(|(token, _)| *token == field)
        .expect("fixture field")
        .1
}

fn role_players<'a>(value: &'a EncodedCreate, role: &str) -> &'a [EncodedReference] {
    value
        .roles()
        .iter()
        .find(|(token, _)| *token == role)
        .map_or(&[], |(_, values)| values.as_slice())
}

fn scalar_values_create(person: &EncodedCreate) -> Value {
    json!({
        "boolean": {"kind": "boolean", "value": field_values(person, Person::VAL_BOOL.owns_id_json())[0].as_boolean().unwrap()},
        "date": {"kind": "date", "value": field_values(person, Person::VAL_DATE.owns_id_json())[0].as_date().unwrap().as_str()},
        "datetime": {"kind": "datetime", "value": field_values(person, Person::VAL_DATETIME.owns_id_json())[0].as_datetime().unwrap().as_str()},
        "datetime_tz": {"kind": "datetime_tz", "value": field_values(person, Person::VAL_DATETIME_TZ.owns_id_json())[0].as_datetime_tz().unwrap().as_str()},
        "decimal": {"kind": "decimal", "value": field_values(person, Person::VAL_DECIMAL.owns_id_json())[0].as_decimal().unwrap().as_str()},
        "double": {
            "bits": format!("{:016x}", field_values(person, Person::VAL_DOUBLE.owns_id_json())[0].as_double().unwrap().to_bits()),
            "kind": "double",
        },
        "duration": {"kind": "duration", "value": field_values(person, Person::VAL_DURATION.owns_id_json())[0].as_duration().unwrap().as_str()},
        "long": {"kind": "long", "value": field_values(person, Person::SCORE.owns_id_json())[0].as_long().unwrap().to_string()},
        "string": {"kind": "string", "value": field_values(person, Person::NICKNAME.owns_id_json())[0].as_string().unwrap()},
    })
}

fn scalar_values_hydrated(person: &Person) -> Value {
    json!({
        "boolean": {"kind": "boolean", "value": person.val_bool().value()},
        "date": {"kind": "date", "value": person.val_date().value().as_str()},
        "datetime": {"kind": "datetime", "value": person.val_datetime().value().as_str()},
        "datetime_tz": {"kind": "datetime_tz", "value": person.val_datetime_tz().value().as_str()},
        "decimal": {"kind": "decimal", "value": person.val_decimal().value().as_str()},
        "double": {
            "bits": format!("{:016x}", person.val_double().value().to_bits()),
            "kind": "double",
        },
        "duration": {"kind": "duration", "value": person.val_duration().value().as_str()},
        "long": {"kind": "long", "value": person.score().value().to_string()},
        "string": {"kind": "string", "value": person.nickname().expect("fixture nickname").value()},
    })
}

fn token_observation(token: &'static str, binding_name: &str) -> Result<Value, serde_json::Error> {
    let identity: Value = serde_json::from_str(token)?;
    let owner = &identity["owner"];
    let attribute = identity["attribute"]
        .as_str()
        .expect("generated owns identity has an attribute");
    let owner_kind = owner["kind"]
        .as_str()
        .expect("generated owns identity has an owner kind");
    let owner_label = owner["label"]
        .as_str()
        .expect("generated owns identity has an owner label");
    Ok(json!({
        "binding_name": binding_name,
        "canonical_attribute": format!("attribute:{attribute}"),
        "canonical_owner": format!("{owner_kind}:{owner_label}"),
        "owns_fact": format!("{owner_label}:{attribute}"),
    }))
}

fn generated_type_label(type_id_json: &'static str) -> Result<String, serde_json::Error> {
    let identity: Value = serde_json::from_str(type_id_json)?;
    Ok(identity["label"]
        .as_str()
        .expect("generated model identity has a label")
        .to_owned())
}

fn has_annotation(metadata: &Value, kind: &str) -> bool {
    metadata["annotations"]
        .as_array()
        .is_some_and(|annotations| {
            annotations
                .iter()
                .any(|annotation| annotation["id"]["kind"]["kind"] == kind)
        })
}

fn person_key(reference: &EncodedReference) -> &str {
    assert_eq!(reference.type_id_json(), Person::TYPE_ID_JSON);
    reference.keys()[0]
        .1
        .as_string()
        .expect("fixture person key")
}

fn hydrated_person_key(player: &Person) -> &str {
    player.identifier().value()
}

fn build_report(
    root: &Path,
    constructed: &Constructed,
    hydrated: &Hydrated,
) -> Result<Value, Box<dyn std::error::Error>> {
    let constraints = constraint_observation(constructed)?;

    let authored_scalars = json!({
        "boolean": {"kind": "boolean", "value": false},
        "date": {"kind": "date", "value": "2026-08-12"},
        "datetime": {"kind": "datetime", "value": "2026-08-12T09:30:00"},
        "datetime_tz": {"kind": "datetime_tz", "value": "2026-08-12T09:30:00Z"},
        "decimal": {"kind": "decimal", "value": "38.5"},
        "double": {"bits": "4043000000000000", "kind": "double"},
        "duration": {"kind": "duration", "value": "PT38S"},
        "long": {"kind": "long", "value": "38"},
        "string": {"kind": "string", "value": "Ada"},
    });
    let constructed_scalars = scalar_values_create(&constructed.ada);
    let hydrated_scalars = scalar_values_hydrated(&hydrated.ada);
    assert_eq!(authored_scalars, constructed_scalars);
    assert_eq!(constructed_scalars, hydrated_scalars);

    let generated_tokens = vec![
        token_observation(Person::FOO__BAR.owns_id_json(), "foo__bar")?,
        token_observation(Person::SCORE__GTE.owns_id_json(), "score__gte")?,
    ];
    let token_identities_distinct =
        Person::FOO__BAR.owns_id_json() != Person::SCORE__GTE.owns_id_json();
    let package_branded = RustTypeId::of::<PersonRef>() != RustTypeId::of::<foreign::PersonRef>()
        && RustTypeId::of::<Person>() != RustTypeId::of::<foreign::Person>()
        && RustTypeId::of::<PersonNew>() != RustTypeId::of::<foreign::PersonNew>()
        && SCHEMA.projection_fingerprint_json() != foreign::SCHEMA.projection_fingerprint_json();
    assert!(token_identities_distinct && package_branded);

    let person_model = generated_type_label(Person::TYPE_ID_JSON)?;
    let robot_model = generated_type_label(Robot::TYPE_ID_JSON)?;
    let plain_model = generated_type_label(PlainActivity::TYPE_ID_JSON)?;
    let interaction_model = generated_type_label(Interaction::TYPE_ID_JSON)?;
    let container_model = generated_type_label(Container::TYPE_ID_JSON)?;
    let event_model = generated_type_label(Event::TYPE_ID_JSON)?;

    let inherited_role: Value =
        serde_json::from_str(PlainActivity::PARTICIPANT.role_id_json())?;
    let inherited_constructed = person_key(
        &role_players(
            &constructed.plain,
            PlainActivity::PARTICIPANT.role_id_json(),
        )[0],
    ) == "data-ada";
    let inherited_hydrated = hydrated_person_key(hydrated.plain.participant()) == "data-ada";
    let role_identity_preserved =
        inherited_role == json!({"declaring_relation": "base-activity", "label": "participant"});
    assert!(inherited_constructed && inherited_hydrated && role_identity_preserved);

    assert_eq!(
        field_values(&constructed.negative_robot, Robot::ROBOT_ID.owns_id_json())[0]
            .as_long()
            .unwrap(),
        -7
    );
    assert_eq!(*hydrated.negative_robot.robot_id().value(), -7);
    assert_eq!(
        field_values(&constructed.positive_robot, Robot::ROBOT_ID.owns_id_json())[0]
            .as_long()
            .unwrap(),
        7
    );
    assert_eq!(*hydrated.positive_robot.robot_id().value(), 7);

    let constructed_person_actor = person_key(
        &role_players(
            &constructed.interaction_person,
            Interaction::ACTOR.role_id_json(),
        )[0],
    );
    let robot_actor = &role_players(
        &constructed.interaction_robot,
        Interaction::ACTOR.role_id_json(),
    )[0];
    assert_eq!(robot_actor.type_id_json(), Robot::TYPE_ID_JSON);
    let constructed_robot_actor = robot_actor.keys()[0].1.as_long().unwrap();
    let hydrated_person_actor = match hydrated
        .interaction_person
        .actor()
        .expect("hydrated person actor is present")
    {
        InteractionActorPlayer::Person(reference) => reference
            .identifier()
            .map(|identifier| identifier.value())
            .unwrap_or_else(|| hydrated.ada.identifier().value()),
        InteractionActorPlayer::Robot(_) => panic!("hydrated person actor changed variant"),
    };
    let hydrated_robot_actor = match hydrated
        .interaction_robot
        .actor()
        .expect("hydrated robot actor is present")
    {
        InteractionActorPlayer::Robot(reference) => reference
            .robot_id()
            .map(|robot_id| *robot_id.value())
            .unwrap_or_else(|| *hydrated.positive_robot.robot_id().value()),
        InteractionActorPlayer::Person(_) => panic!("hydrated robot actor changed variant"),
    };
    assert_eq!(constructed_person_actor, hydrated_person_actor);
    assert_eq!(constructed_robot_actor, hydrated_robot_actor);
    assert!(
        role_players(
            &constructed.interaction_absent,
            Interaction::ACTOR.role_id_json()
        )
        .is_empty()
    );
    assert!(hydrated.interaction_absent.actor().is_none());

    let relation_player_constructed =
        role_players(&constructed.container, Container::ITEM.role_id_json())
            .first()
            .and_then(EncodedReference::iid)
            == Some("0x01");
    let relation_player_hydrated = matches!(
        hydrated.container.item().first(),
        Some(ContainerItemPlayer::Event(reference)) if reference.iid().map(type_bridge::Iid::as_str) == Some("0x01")
    );
    assert!(relation_player_constructed && relation_player_hydrated);

    let constructed_aliases = field_values(&constructed.ada, Person::ALIASES.owns_id_json())
        .iter()
        .map(|value| value.as_string().unwrap())
        .collect::<Vec<_>>();
    let hydrated_aliases = hydrated
        .ada
        .aliases()
        .iter()
        .map(|value| value.value().clone())
        .collect::<Vec<_>>();
    let constructed_participants = role_players(&constructed.link, NetworkLink::PARTICIPANT.role_id_json())
        .iter()
        .map(person_key)
        .collect::<Vec<_>>();
    let hydrated_participants = hydrated
        .link
        .participant()
        .iter()
        .map(hydrated_person_key)
        .collect::<Vec<_>>();
    assert_eq!(constructed_aliases, ["analyst", "mathematician"]);
    assert_eq!(hydrated_aliases, constructed_aliases);
    assert_eq!(constructed_participants, ["data-ada", "data-dana"]);
    assert_eq!(hydrated_participants, constructed_participants);

    let aliases_metadata: Value = serde_json::from_str(Person::ALIASES.metadata_json())?;
    let participant_metadata: Value =
        serde_json::from_str(NetworkLink::PARTICIPANT.metadata_json())?;
    let container_metadata: Value = serde_json::from_str(Container::ITEM.metadata_json())?;
    let interaction_actor: Value = serde_json::from_str(Interaction::ACTOR.role_id_json())?;
    let aliases_mode = aliases_metadata["multiplicity"]["collection_mode"]
        .as_str()
        .expect("aliases retains ordered-list mode");
    let participant_mode = participant_metadata["multiplicity"]["collection_mode"]
        .as_str()
        .expect("participant retains ordered-list mode");
    assert!(has_annotation(&aliases_metadata, "distinct"));
    assert!(has_annotation(&participant_metadata, "distinct"));
    let unordered_default = container_metadata["multiplicity"]["collection_mode"].is_null()
        && container_metadata["multiplicity"]["container"] == "sequence";
    assert!(unordered_default);
    assert_eq!(
        constraints.scalar_duplicate.code(),
        "ordered_distinct_duplicate"
    );
    assert_eq!(
        constraints.player_duplicate.code(),
        "ordered_distinct_duplicate"
    );

    // The binding-neutral runtime values of a foreign package keep its
    // installed-package brand; the report fields below come from validating
    // them against the local package. A companion negative crate supplies
    // the compile-time nominal proof.
    let local_construction = field_values(&constructed.ada, Person::IDENTIFIER.owns_id_json())[0]
        .as_string()
        .unwrap()
        == "data-ada";
    let local_hydration = hydrated.ada.identifier().value() == "data-ada";
    assert!(local_construction && local_hydration);

    let observations = json!({
        "canonical_scalar_values": {
            "authored": authored_scalars,
            "constructed": constructed_scalars,
            "hydrated": hydrated_scalars,
        },
        "field_name_identity": {
            "generated_tokens": generated_tokens,
            "package_branded": package_branded,
            "token_identities_distinct": token_identities_distinct,
        },
        "inherited_relation_role": {
            "constructed": inherited_constructed,
            "hydrated": inherited_hydrated,
            "inherited_relation": inherited_role["declaring_relation"],
            "inherited_role": inherited_role["label"],
            "model": plain_model,
            "player_model": person_model,
            "role_identity_preserved": role_identity_preserved,
        },
        "integer_key_polymorphic_role": {
            "absent": {
                "relation_ref": hydrated.interaction_absent.identifier().value(),
                "role_present": hydrated.interaction_absent.actor().is_some(),
                "round_trip_exact": field_values(&constructed.interaction_absent, Interaction::IDENTIFIER.owns_id_json())[0].as_string().unwrap()
                    == hydrated.interaction_absent.identifier().value(),
            },
            "integer_keys": [
                {
                    "model": robot_model,
                    "round_trip_exact": field_values(&constructed.negative_robot, Robot::ROBOT_ID.owns_id_json())[0].as_long().unwrap()
                        == *hydrated.negative_robot.robot_id().value(),
                    "sign": "negative",
                    "value": hydrated.negative_robot.robot_id().value().to_string(),
                },
                {
                    "model": robot_model,
                    "round_trip_exact": field_values(&constructed.positive_robot, Robot::ROBOT_ID.owns_id_json())[0].as_long().unwrap()
                        == *hydrated.positive_robot.robot_id().value(),
                    "sign": "positive",
                    "value": hydrated.positive_robot.robot_id().value().to_string(),
                },
            ],
            "optional_role": interaction_actor["label"],
            "polymorphic_players_observed": [person_model, robot_model],
            "present": [
                {
                    "player": {"key": hydrated_person_actor, "model": person_model},
                    "relation_ref": hydrated.interaction_person.identifier().value(),
                },
                {
                    "player": {"key": hydrated_robot_actor.to_string(), "model": robot_model},
                    "relation_ref": hydrated.interaction_robot.identifier().value(),
                },
            ],
            "relation": interaction_model,
            "relation_as_player": {
                "owner_model": container_model,
                "player_model": event_model,
                "preserved": relation_player_constructed && relation_player_hydrated,
                "role": container_metadata["role"]["label"],
            },
        },
        "ordered_distinct_collections": {
            "owns": {
                "authored": ["analyst", "mathematician"],
                "constructed": constructed_aliases,
                "distinct": has_annotation(&aliases_metadata, "distinct"),
                "field": aliases_metadata["id"]["attribute"],
                "hydrated": hydrated_aliases,
                "mode": aliases_mode,
            },
            "player_duplicate": {
                "canonical_player": {"key": "data-ada", "model": person_model},
                "category": "invalid_input",
                "code": constraints.player_duplicate.code(),
                "duplicate_index": 1,
                "first_index": 0,
                "rejected_before_provider_io": true,
            },
            "relates": {
                "authored": ["data-ada", "data-dana"],
                "constructed": constructed_participants,
                "distinct": has_annotation(&participant_metadata, "distinct"),
                "hydrated": hydrated_participants,
                "mode": participant_mode,
                "role": participant_metadata["role"]["label"],
            },
            "scalar_duplicate": {
                "canonical_value": "analyst",
                "category": "invalid_input",
                "code": constraints.scalar_duplicate.code(),
                "duplicate_index": 1,
                "first_index": 0,
                "rejected_before_provider_io": true,
            },
            "unordered_compatibility_default": unordered_default,
        },
        "projected_constraint_validation": constraints.observation,
        "token_package_fencing": {
            "accepted_local": {
                "construction": local_construction,
                "hydration": local_hydration,
            },
            "foreign_rejections": {
                "construction": {
                    "category": hydrated.foreign_fence.construction.category().as_str(),
                    "code": hydrated.foreign_fence.construction.code().as_str(),
                    "rejected_before_provider_io": true,
                },
                "hydration": {
                    "category": hydrated.foreign_fence.hydration.category().as_str(),
                    "code": hydrated.foreign_fence.hydration.code(),
                    "public_result_published": hydrated
                        .foreign_fence
                        .hydration_public_result_published,
                },
            },
            "provider_text_exposed": hydrated.foreign_fence.provider_text_exposed,
        },
    });
    Ok(json!({
        "authority": {
            "journey": source_identity(root, JOURNEY_RELATIVE, "Projected journey")?,
            "schema": source_identity(root, SCHEMA_RELATIVE, "Projected schema")?,
        },
        "binding": "rust",
        "format": REPORT_FORMAT,
        "observations": observations,
        "semantic_profile": semantic_profile()?,
    }))
}

fn bounded_regular_bytes(path: &Path, label: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("{label} cannot be inspected: {error}"))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(format!("{label} must be a non-symlink regular file").into());
    }
    if metadata.len() > MAX_AUTHORITY_BYTES {
        return Err(format!("{label} exceeds the authority byte ceiling").into());
    }
    let bytes = fs::read(path).map_err(|error| format!("{label} cannot be read: {error}"))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_AUTHORITY_BYTES {
        return Err(format!("{label} exceeds the authority byte ceiling").into());
    }
    Ok(bytes)
}

fn source_identity(
    root: &Path,
    relative: &str,
    label: &str,
) -> Result<Value, Box<dyn std::error::Error>> {
    let bytes = bounded_regular_bytes(&root.join(relative), label)?;
    Ok(json!({
        "path": relative,
        "sha256": format!("{:x}", Sha256::digest(bytes)),
    }))
}

/// The models matrix profile the harness projected the generated packages on.
fn semantic_profile() -> Result<String, Box<dyn std::error::Error>> {
    env::var(SEMANTIC_PROFILE_ENV)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{SEMANTIC_PROFILE_ENV} must be set").into())
}

fn output_path() -> Result<PathBuf, Box<dyn std::error::Error>> {
    let value = env::var_os(REPORT_ENV).ok_or_else(|| format!("{REPORT_ENV} must be set"))?;
    let path = PathBuf::from(value);
    if !path.is_absolute() || path.file_name().is_none() {
        return Err("Projected Rust report path must be an absolute file path".into());
    }
    Ok(path)
}

fn publish_report(path: &Path, report: &Value) -> Result<(), Box<dyn std::error::Error>> {
    let mut payload = type_bridge_contract::codec::to_canonical_json(report)?;
    payload.push(b'\n');
    if payload.len() > MAX_REPORT_BYTES {
        return Err("canonical Projected Rust report exceeds its byte ceiling".into());
    }
    let parent = path
        .parent()
        .ok_or("Projected Rust report path has no parent")?;
    let parent_metadata = fs::symlink_metadata(parent)?;
    if parent_metadata.file_type().is_symlink() || !parent_metadata.is_dir() {
        return Err("Projected Rust report parent must be a non-symlink directory".into());
    }
    let mut destination = OpenOptions::new().write(true).create_new(true).open(path)?;
    destination.write_all(&payload)?;
    destination.sync_all()?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root =
        PathBuf::from(env::var_os(ROOT_ENV).ok_or_else(|| format!("{ROOT_ENV} must be set"))?);
    if !root.is_absolute() {
        return Err("Projected repository root must be absolute".into());
    }
    let constructed = constructed_observations()?;
    assert_eq!(
        field_values(&constructed.dana, Person::IDENTIFIER.owns_id_json())[0]
            .as_string()
            .unwrap(),
        "data-dana"
    );
    let hydrated = hydrated_observations(&constructed)?;
    let report = build_report(&root, &constructed, &hydrated)?;
    publish_report(&output_path()?, &report)
}
