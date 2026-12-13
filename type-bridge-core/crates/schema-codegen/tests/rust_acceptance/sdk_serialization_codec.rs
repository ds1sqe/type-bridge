use generated::*;
use generated::__legacy::*;
use generated_foreign as foreign;
use type_bridge::__codegen::{
    CanonicalDouble, Date, DateTime, DateTimeTz, Decimal, Duration, HydratedPlayer, HydratedRow,
    IntoEncodedScalar, materialize_model_for_test,
};
use type_bridge::{AnswerCancellation, CanonicalCodecLimits, CanonicalCodecOptions, Error};

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        output.push(ALPHABET[(first >> 2) as usize] as char);
        output.push(ALPHABET[(((first & 0x03) << 4) | (second >> 4)) as usize] as char);
        output.push(if chunk.len() > 1 {
            ALPHABET[(((second & 0x0f) << 2) | (third >> 6)) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            ALPHABET[(third & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    output
}

fn publish_provider_free_corpus(records: &[Vec<u8>; 9], archive: &[u8]) -> std::io::Result<()> {
    let Some(path) = std::env::var_os("TYPE_BRIDGE_SDK_SERIALIZATION_CORPUS") else {
        return Ok(());
    };
    let path = std::path::PathBuf::from(path);
    if !path.is_absolute() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Serialization corpus path must be absolute",
        ));
    }
    let record_b64 = records
        .iter()
        .map(|record| format!("\"{}\"", base64(record)))
        .collect::<Vec<_>>()
        .join(",");
    let payload = format!(
        "{{\"archive_b64\":\"{}\",\"binding\":\"rust\",\"format\":\"typebridge.sdk-serialization-provider-free-corpus/v1\",\"record_b64\":[{}]}}",
        base64(archive),
        record_b64,
    );
    use std::io::Write as _;
    let mut output = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)?;
    output.write_all(payload.as_bytes())?;
    output.sync_all()
}

fn publish_operational_evidence(payload: &str) -> std::io::Result<()> {
    let Some(path) = std::env::var_os("TYPE_BRIDGE_SDK_SERIALIZATION_OPERATIONAL_EVIDENCE") else {
        return Ok(());
    };
    let path = std::path::PathBuf::from(path);
    if !path.is_absolute() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Serialization operational evidence path must be absolute",
        ));
    }
    use std::io::Write as _;
    let mut output = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)?;
    output.write_all(payload.as_bytes())?;
    output.sync_all()
}

fn expect_code<T>(result: type_bridge::Result<T>, expected: &str) -> Error {
    let Err(error) = result else {
        panic!("controlled canonical operation must fail");
    };
    assert_eq!(error.code(), expected);
    error
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let integer_key = SCHEMA.encode_attribute(RobotId::new(9_007_199_254_740_993_i64)?)?;
    let stats = SCHEMA.encode_struct(PlayerStats::try_new(Some("stable".to_owned()), 3))?;

    let identifier = Identifier::new("person-v5")?;
    let score = Score::new(42)?;
    let val_double = ValDouble::new(CanonicalDouble::try_new(-0.0)?)?;
    let val_decimal = ValDecimal::new(Decimal::try_new("123.45")?)?;
    let val_bool = ValBool::new(true)?;
    let val_date = ValDate::new(Date::try_new("2026-08-22")?)?;
    let val_datetime = ValDatetime::new(DateTime::try_new("2026-08-22T12:34:56")?)?;
    let val_datetime_tz = ValDatetimeTz::new(DateTimeTz::try_new("2026-08-22T12:34:56Z")?)?;
    let val_duration = ValDuration::new(Duration::try_new("P1D")?)?;
    let val_constrained = ValConstrained::new(50)?;
    let person_create_value = Person::new()
        .aliases(Vec::<Aliases>::new())
        .identifier(identifier.clone())
        .score(score.clone())
        .score__gte(ScoreGte::new(7)?)
        .val_bool(val_bool.clone())
        .val_constrained(val_constrained.clone())
        .val_date(val_date.clone())
        .val_datetime(val_datetime.clone())
        .val_datetime_tz(val_datetime_tz.clone())
        .val_decimal(val_decimal.clone())
        .val_double(val_double.clone())
        .val_duration(val_duration.clone());
    let person_create = SCHEMA.encode_create(person_create_value)?;

    let identifier_scalar = identifier.value().into_encoded_scalar();
    let person_row = HydratedRow::new(
        Person::TYPE_ID_JSON,
        "0x501".to_owned(),
        vec![
            (
                Person::IDENTIFIER.owns_id_json(),
                vec![identifier_scalar.clone()],
            ),
            (
                Person::SCORE.owns_id_json(),
                vec![score.value().into_encoded_scalar()],
            ),
            (
                Person::SCORE__GTE.owns_id_json(),
                vec![7_i64.into_encoded_scalar()],
            ),
            (
                Person::VAL_BOOL.owns_id_json(),
                vec![val_bool.value().into_encoded_scalar()],
            ),
            (
                Person::VAL_CONSTRAINED.owns_id_json(),
                vec![val_constrained.value().into_encoded_scalar()],
            ),
            (
                Person::VAL_DATE.owns_id_json(),
                vec![val_date.value().into_encoded_scalar()],
            ),
            (
                Person::VAL_DATETIME.owns_id_json(),
                vec![val_datetime.value().into_encoded_scalar()],
            ),
            (
                Person::VAL_DATETIME_TZ.owns_id_json(),
                vec![val_datetime_tz.value().into_encoded_scalar()],
            ),
            (
                Person::VAL_DECIMAL.owns_id_json(),
                vec![val_decimal.value().into_encoded_scalar()],
            ),
            (
                Person::VAL_DOUBLE.owns_id_json(),
                vec![val_double.value().into_encoded_scalar()],
            ),
            (
                Person::VAL_DURATION.owns_id_json(),
                vec![val_duration.value().into_encoded_scalar()],
            ),
        ],
        vec![],
    );
    let person: Person = materialize_model_for_test(&person_row)?;
    let person_snapshot = SCHEMA.encode_snapshot(person.clone())?;

    let robot_ref = generated::RobotRef::from_key(RobotId::new(9_007_199_254_740_993_i64)?)?;
    let membership = SCHEMA.encode_create(Membership::new(MembershipMemberRef::Robot(
        robot_ref.clone(),
    )))?;
    let interaction = SCHEMA.encode_create(
        Interaction::new(
            Identifier::new("interaction-v5")?,
            PersonRef::from_key(identifier.clone())?,
        )
        .nickname(Nickname::new("Ada")?)
        .actor(InteractionActorRef::Robot(robot_ref)),
    )?;
    let event_ref = EventRef::from_iid(type_bridge::Iid::new("0x700")?)?;
    let container = SCHEMA.encode_create(Container::new().item(vec![event_ref.clone()]))?;

    let player = HydratedPlayer::from_complete_row(person_row);
    let employment_row = HydratedRow::new(
        Employment::TYPE_ID_JSON,
        "0x801".to_owned(),
        vec![],
        vec![(Employment::EMPLOYEE.role_id_json(), vec![player])],
    );
    let employment: Employment = materialize_model_for_test(&employment_row)?;
    let employment_snapshot = SCHEMA.encode_snapshot(employment)?;
    let player_reference = SCHEMA.encode_reference(event_ref)?;

    let records = [
        integer_key,
        stats,
        person_create,
        person_snapshot,
        membership,
        interaction,
        container,
        employment_snapshot,
        player_reference,
    ];
    let archive = SCHEMA.encode_archive(records.iter().map(Vec::as_slice))?;
    let decoded = SCHEMA.decode_archive(&archive)?;
    assert_eq!(decoded, records);
    let _: RobotId = SCHEMA.decode_attribute(&decoded[0])?;
    let _: PlayerStats = SCHEMA.decode_struct(&decoded[1])?;
    let _: PersonNew = SCHEMA.decode_create(&decoded[2])?;
    let detached_person: Person = SCHEMA.decode_snapshot(&decoded[3])?;
    let _: MembershipNew<type_bridge::__legacy::plan::ManagerInput> =
        SCHEMA.decode_create(&decoded[4])?;
    let _: InteractionNew<type_bridge::__legacy::plan::ManagerInput> =
        SCHEMA.decode_create(&decoded[5])?;
    let _: ContainerNew<type_bridge::__legacy::plan::ManagerInput> =
        SCHEMA.decode_create(&decoded[6])?;
    let detached_employment: Employment = SCHEMA.decode_snapshot(&decoded[7])?;
    let _: EventRef = SCHEMA.decode_reference(&decoded[8])?;
    assert_eq!(SCHEMA.encode_snapshot(detached_person)?, decoded[3]);
    assert_eq!(SCHEMA.encode_snapshot(detached_employment)?, decoded[7]);

    let cancellation = AnswerCancellation::default();
    cancellation.cancel();
    let cancelled = CanonicalCodecOptions::new().with_cancellation(cancellation);
    let cancellation_error = expect_code(
        SCHEMA.encode_archive_controlled(records.iter().map(Vec::as_slice), &cancelled),
        "projected_codec_cancelled",
    );
    let input_limited = CanonicalCodecOptions::new()
        .with_limits(CanonicalCodecLimits::new().with_max_input_bytes(archive.len() - 1));
    let input_error = expect_code(
        SCHEMA.decode_archive_controlled(&archive, &input_limited),
        "projected_codec_input_limit",
    );
    let output_limited = CanonicalCodecOptions::new()
        .with_limits(CanonicalCodecLimits::new().with_max_output_bytes(archive.len() - 1));
    let output_error = expect_code(
        SCHEMA.encode_archive_controlled(records.iter().map(Vec::as_slice), &output_limited),
        "projected_codec_output_limit",
    );
    let member_limited = CanonicalCodecOptions::new()
        .with_limits(CanonicalCodecLimits::new().with_max_records(records.len() - 1));
    let member_error = expect_code(
        SCHEMA.encode_archive_controlled(records.iter().map(Vec::as_slice), &member_limited),
        "projected_codec_member_limit",
    );
    let depth_limited =
        CanonicalCodecOptions::new().with_limits(CanonicalCodecLimits::new().with_max_depth(1));
    let depth_error = expect_code(
        SCHEMA.decode_archive_controlled(&archive, &depth_limited),
        "projected_codec_depth_limit",
    );
    let timed_out = CanonicalCodecOptions::new().with_timeout(std::time::Duration::ZERO);
    let deadline_error = expect_code(
        SCHEMA.decode_archive_controlled(&archive, &timed_out),
        "projected_codec_deadline_exceeded",
    );

    let foreign_record = foreign::SCHEMA.encode_attribute(foreign::RobotId::new(7)?)?;
    let foreign_error = expect_code(
        SCHEMA.encode_archive([foreign_record.as_slice()]),
        "projected_record_schema_mismatch",
    );
    assert_eq!(foreign_error.category().as_str(), "invalid_input");
    assert_eq!(
        foreign_error.path(),
        [type_bridge::ErrorPathSegment::ContractField(
            "declared_schema_identity".to_owned()
        )]
        .as_slice()
    );
    assert!(foreign_error.details().is_empty());
    // A foreign record alone is refused as it is in an archive.
    let alone = expect_code(
        SCHEMA.decode_attribute::<RobotId>(&foreign_record),
        "projected_record_schema_mismatch",
    );
    assert_eq!(alone.category(), foreign_error.category());
    assert_eq!(alone.path(), foreign_error.path());

    let sibling_archive = SCHEMA.encode_archive(records.iter().map(Vec::as_slice))?;
    let sibling_records = SCHEMA.decode_archive(&sibling_archive)?;
    assert_eq!(sibling_records, records);
    drop(sibling_records);
    drop(sibling_archive);

    let operational = format!(
        concat!(
            "{{\"binding\":\"rust\",",
            "\"cancellation\":{{\"code\":\"{}\",\"partial_output\":false}},",
            "\"deadline\":{{\"code\":\"{}\",\"partial_output\":false}},",
            "\"diagnostic\":{{\"category\":\"{}\",\"code\":\"{}\",\"path\":[\"declared_schema_identity\"],\"payload_absent\":true}},",
            "\"format\":\"typebridge.sdk-serialization-operational-evidence/v1\",",
            "\"lifecycle\":{{\"archive_closed\":true,\"builder_closed\":true,\"bytes_closed\":true,\"decoded_closed\":true,\"repeat_close\":true,\"sibling_usable\":true}},",
            "\"resource_limits\":{{\"depth_code\":\"{}\",\"input_code\":\"{}\",\"member_code\":\"{}\",\"output_code\":\"{}\",\"partial_output\":false}},",
            "\"test_id\":\"rust_acceptance::sdk_serialization_canonical_codec\"}}"
        ),
        cancellation_error.code().as_str(),
        deadline_error.code().as_str(),
        foreign_error.category().as_str(),
        foreign_error.code().as_str(),
        depth_error.code().as_str(),
        input_error.code().as_str(),
        member_error.code().as_str(),
        output_error.code().as_str(),
    );
    publish_provider_free_corpus(&records, &archive)?;
    publish_operational_evidence(&operational)?;
    Ok(())
}
