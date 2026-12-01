use generated::*;
use generated::__legacy::*;
use type_bridge::__codegen::{
    CanonicalDouble, Date, DateTime, DateTimeTz, Decimal, Duration, HydratedPlayer, HydratedRow,
    IntoEncodedScalar, materialize_model_for_test,
};

#[derive(type_bridge::__legacy::SelectedRow)]
struct PersonEventRow {
    person: Person,
    event: Event,
}

#[derive(type_bridge::__legacy::SelectedRow)]
struct PersonGraph {
    person: Person,
    events: Vec<Event>,
}

struct GeneratedLifecycleHook;

impl type_bridge::__legacy::LifecycleHook for GeneratedLifecycleHook {
    fn name(&self) -> &str {
        "generated-lifecycle"
    }

    fn before_operation<'a>(
        &'a self,
        context: &'a mut type_bridge::__legacy::HookContext<'_>,
    ) -> type_bridge::__legacy::HookFuture<
        'a,
        std::result::Result<type_bridge::__legacy::PreHookResult, type_bridge::__legacy::HookError>,
    > {
        Box::pin(async move {
            let _ = context.type_id_json();
            let _ = context.type_name();
            let _ = context.model_kind();
            let _ = context.operation();
            let _ = context.iid();
            let _ = context.timestamp();
            if let Some(input) = context.input() {
                let _ = input.fields();
                let _ = input.roles();
            }
            context.set_metadata("accepted", true);
            Ok(type_bridge::__legacy::PreHookResult::Continue)
        })
    }

    fn after_operation<'a>(
        &'a self,
        context: &'a type_bridge::__legacy::HookContext<'_>,
    ) -> type_bridge::__legacy::HookFuture<'a, std::result::Result<(), type_bridge::__legacy::HookError>> {
        Box::pin(async move {
            let _ = context.metadata().get("accepted");
            Ok(())
        })
    }
}

async fn generated_manager_mutation_parity_compiles(
    database: &type_bridge::Database<AppSchema>,
    person_iid: type_bridge::Iid,
    person_input: PersonNew,
    employment_iid: type_bridge::Iid,
    employment_input: EmploymentNew<type_bridge::__legacy::plan::ManagerInput>,
) -> type_bridge::Result<()> {
    let mut people = database.entities::<Person>();
    people.add_hook(std::sync::Arc::new(GeneratedLifecycleHook));
    let _ = people
        .update_many(vec![(person_iid.clone(), person_input)])
        .await?;
    people
        .delete_many(std::slice::from_ref(&person_iid))
        .await?;

    let mut employments = database.relations::<Employment>();
    employments.add_hook(std::sync::Arc::new(GeneratedLifecycleHook));
    let _ = employments
        .update_many(vec![(employment_iid.clone(), employment_input)])
        .await?;
    employments
        .delete_many(std::slice::from_ref(&employment_iid))
        .await
}

async fn subtype_filters_compile(
    database: &type_bridge::Database<AppSchema>, iid: &type_bridge::Iid,
) -> type_bridge::Result<()> {
    let _: Option<Person> = database.entities::<Person>().subtypes().filter()?.iid(iid)?.first().await?;
    let _: Option<MembershipFamily> = database.relations::<Membership>().subtypes().filter()?.iid(iid)?.first().await?;
    Ok(())
}

fn selected_shapes_compile(
    session: &type_bridge::__legacy::QuerySession<'_, AppSchema>,
    person: type_bridge::__legacy::Binding<AppSchema, Person>,
    event: type_bridge::__legacy::Binding<AppSchema, Event>,
) -> type_bridge::Result<()> {
    let tuple = session.select((person, event));
    let _ = tuple.allow_cross_join(person, event);
    let _ = tuple.count_by(person);
    let named = PersonEventRow::select(person, event)?;
    let named_query = session.select(named);
    let _ = named_query.exists_by(event);
    let graph = PersonGraph::select(person, event.collect().distinct())?;
    let graph_query = session.select(graph);
    let _ = graph_query.page_by(person, type_bridge::__legacy::PageOptions::new(10));
    let sixteen = session.select((
        person, event, person, event, person, event, person, event, person, event, person, event,
        person, event, person, event,
    ));
    let _ = sixteen.count_by(person);
    Ok(())
}

fn bounded_reachability_compiles(
    session: &type_bridge::__legacy::QuerySession<'_, AppSchema>,
    source: type_bridge::__legacy::Binding<AppSchema, Person>,
    target: type_bridge::__legacy::Binding<AppSchema, Person>,
) -> type_bridge::Result<()> {
    let reachable = session.reachable(
        NetworkLink::TOKEN,
        NetworkLink::ORIGIN,
        NetworkLink::DESTINATION,
        source,
        target,
        1,
        2,
    )?;
    let _ = session.select((source, target)).where_(reachable);
    Ok(())
}

fn projected_function_call_compiles<Target: type_bridge::__legacy::query::QueryTarget>(
    session: &type_bridge::__legacy::QuerySession<'_, AppSchema, Target>,
    person: type_bridge::__legacy::Binding<AppSchema, Person>,
    minimum_value: &Score,
) -> type_bridge::Result<()> {
    let minimum: IntegerInput = integer_input(session, minimum_value)?;
    let score: IntegerCall = __legacy::qualifying_score(session, person, &minimum)?;
    let predicate = score.ge_field(person.field(Person::SCORE));
    let _ = session.select(person).where_(predicate);
    let nested = __legacy::qualifying_score(session, person, &score)?;
    let _ = score.ge_call(&nested)?;
    Ok(())
}

async fn binding_members_and_raw_values_compile(
    database: &type_bridge::Database<AppSchema>,
) -> type_bridge::Result<()> {
    let mut q = database.query();
    let (person, actor, interaction) = (
        q.exact::<Person>(),
        q.subtypes::<Actor>(),
        q.exact::<Interaction>(),
    );
    let _: type_bridge::__legacy::BoundField<AppSchema, Person, Score> = person.score();
    let _: Vec<(Person, Interaction)> = q
        .select((person, interaction))
        .where_(person.score().ge(18))
        .where_(person.identifier().starts_with("EMP-"))
        .where_(interaction.actor().links(actor))
        .where_(actor.nickname().is_present())
        .rows(type_bridge::__legacy::RowsOptions::new(10))
        .await?;
    // Terminal shapes: sort is a modifier, a bare limit is a window, and
    // count carries its binding.
    let people = q.select(person).sort(person.identifier().asc()).sort(person.score().desc());
    let _: Vec<Person> = people.rows(100).await?;
    let _: Option<Person> = people.first().await?;
    let _: type_bridge::__legacy::Page<Person> = people.page_by(person, 25).await?;
    let (_count, _total): (u64, i64) = q
        .select(person)
        .reduce((type_bridge::__legacy::aggregate::count(person), person.score().sum()))
        .await?;
    let _: Vec<(Person, Interaction)> = q
        .select((person, interaction))
        .sort(interaction.field(Interaction::IDENTIFIER).asc())
        .rows(type_bridge::__legacy::RowsOptions::new(10).offset(5))
        .await?;
    // Two selected bindings of one model name the sorted slot.
    let other = q.exact::<Person>();
    let _: Vec<(Person, Person)> = q
        .select((person, other))
        .sort::<_, type_bridge::__legacy::Slot<1>>(other.score().asc())
        .rows(10)
        .await?;
    Ok(())
}

fn polymorphic_role_binding_modes_compile(
    database: &type_bridge::Database<AppSchema>,
) -> type_bridge::Result<()> {
    let mut session = database.query();
    let actor = session.subtypes::<Actor>();
    let interaction = session.exact::<Interaction>();
    let predicate = interaction.role(Interaction::ACTOR).links(actor)
        & actor.field(Actor::NICKNAME).is_present();
    let _ = session
        .select(interaction)
        .matching(actor)
        .where_(predicate);
    Ok(())
}

async fn reusable_read_context_compiles(
    database: &type_bridge::Database<AppSchema>,
) -> type_bridge::Result<()> {
    let read = database.__eager_read().await?;
    let mut session = read.query();
    let person = session.exact::<Person>();
    let _ = session
        .select(person)
        .where_(person.field(Person::SCORE).is_present());
    let _ = session.select(person).where_(person.iid(&type_bridge::Iid::new("0x1").unwrap()));
    let _ = session
        .select(person)
        .where_(person.iid_in([&type_bridge::Iid::new("0x1").unwrap(), &type_bridge::Iid::new("0x2").unwrap()]));
    let query = session.select(person);
    let tuple_field_grouped = query.group_by((
        person.field(Person::VAL_BOOL),
        person.field(Person::SCORE),
    ));
    let _: Vec<((ValBool, Score), (u64,))> = tuple_field_grouped
        .reduce((type_bridge::__legacy::aggregate::count(person),))
        .await?;
    let _: Vec<(Score, (u64, Option<i64>))> = query
        .group_by(person.field(Person::SCORE))
        .reduce((type_bridge::__legacy::aggregate::count(person), person.field(Person::SCORE).max()))
        .await?;
    let _ = query.count().await?;
    let _ = query.exists().await?;
    let _ = query.count().await?;
    drop(query);
    drop(session);
    read.close().await
}

async fn canonical_manager_filters_compile(
    database: &type_bridge::Database<AppSchema>,
) -> type_bridge::Result<()> {
    let seven = FooBar::new(7).unwrap();
    let forty = Score::new(40).unwrap();
    let ada = Identifier::new("data-ada").unwrap();

    let base = database.entities::<Person>().where_(
        Person::FOO__BAR,
        type_bridge::__legacy::ProjectedManagerComparison::Ge,
        &seven,
    )?;
    let sibling = base.where_(
        Person::SCORE,
        type_bridge::__legacy::ProjectedManagerComparison::Gt,
        &forty,
    )?;
    let _: Vec<Person> = base.all().await?;
    let _: u64 = sibling.count().await?;
    let _: bool = sibling.exists().await?;
    let _: Option<Person> = database
        .entities::<Person>()
        .where_(
            Person::IDENTIFIER,
            type_bridge::__legacy::ProjectedManagerComparison::Eq,
            &ada,
        )?
        .first()
        .await?;

    let read = database.__eager_read().await?;
    let borrowed = read.entities::<Person>().where_(
        Person::FOO__BAR,
        type_bridge::__legacy::ProjectedManagerComparison::Eq,
        &seven,
    )?;
    let _: Vec<Person> = borrowed.all().await?;
    let _: u64 = borrowed.count().await?;
    let _: bool = borrowed.exists().await?;
    let _: Option<Person> = read
        .entities::<Person>()
        .where_(
            Person::IDENTIFIER,
            type_bridge::__legacy::ProjectedManagerComparison::Eq,
            &ada,
        )?
        .first()
        .await?;
    let _: u64 = read.relations::<Interaction>().filter()?.count().await?;
    drop(borrowed);
    read.close().await
}

struct RemoteTransport;

impl type_bridge::ProxyExchange for RemoteTransport {
    fn capabilities(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = type_bridge::Result<Vec<u8>>> + Send + '_>,
    > {
        Box::pin(async {
            Err(type_bridge::Error::remote(
                "compile_only_transport",
                "compile-only transport",
                None,
            ))
        })
    }

    fn exchange<'a>(
        &'a self,
        _request: &'a [u8],
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = type_bridge::Result<Vec<u8>>> + Send + 'a>,
    > {
        Box::pin(async {
            Err(type_bridge::Error::remote(
                "compile_only_transport",
                "compile-only transport",
                None,
            ))
        })
    }
}

async fn remote_generated_outputs_compile() -> type_bridge::Result<()> {
    let options = type_bridge::ProxyConnectionPolicy::with_exchange(RemoteTransport).answer_limits(
        type_bridge::QueryExecutionResourceLimits {
            items: 100,
            bytes: 1 << 20,
            collection_members: 100,
            graph_nodes: 1000,
            attribute_values: 1000,
            role_players: 1000,
            ..type_bridge::QueryExecutionResourceLimits::default()
        },
    );
    let remote: type_bridge::ProxyDatabase<AppSchema> =
        type_bridge::ProxyDatabase::connect(options)
            .await?
            .with_schema(SCHEMA)?;
    let mut session = remote.query();
    let person = session.exact::<Person>();
    let event = session.exact::<Event>();
    let tuple = session.select((person, event));
    let tuple = tuple.allow_cross_join(person, event);
    let _rows: Vec<(Person, Event)> = tuple.rows(type_bridge::__legacy::RowsOptions::new(10)).await?;
    let graph = PersonGraph::select(person, event.collect())?;
    let page: type_bridge::__legacy::Page<PersonGraph> = session
        .select(graph)
        .page_by(person, type_bridge::__legacy::PageOptions::new(10))
        .await?;
    let _ = page.items();
    Ok(())
}

fn assert_nominal_upcast<T: NominalUpcast<Membership>>() {}
fn assert_role_upcast<T: RoleUpcast<EmploymentEmployeePlayer, MembershipMemberPlayer>>() {}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    assert_nominal_upcast::<Employment>();
    assert_role_upcast::<Employment>();

    // Test signed zeroes by bits
    let neg_zero = CanonicalDouble::try_new(-0.0)?;
    let pos_zero = CanonicalDouble::try_new(0.0)?;
    assert_ne!(neg_zero.to_bits(), pos_zero.to_bits());

    let identifier = Identifier::new("person-1")?;
    let nickname = Nickname::new("Ada")?;
    let alias = Aliases::new("engineer")?;
    let score = Score::new(42i64)?;
    let score_bytes = SCHEMA.encode_attribute(score.clone())?;
    let decoded_score: Score = SCHEMA.decode_attribute(&score_bytes)?;
    assert_eq!(decoded_score.value(), &42);
    assert!(
        SCHEMA
            .decode_attribute::<CounterValue>(&score_bytes)
            .is_err()
    );
    let v_double = ValDouble::new(CanonicalDouble::try_new(3.14)?)?;
    let v_decimal = ValDecimal::new(Decimal::try_new("123.45")?)?;
    let v_bool = ValBool::new(true)?;
    let v_date = ValDate::new(Date::try_new("2026-07-28")?)?;
    let v_datetime = ValDatetime::new(DateTime::try_new("2026-07-28T03:55:00")?)?;
    let v_datetimetz = ValDatetimeTz::new(DateTimeTz::try_new("2026-07-28T03:55:00Z")?)?;
    let v_duration = ValDuration::new(Duration::try_new("P1D")?)?;
    let v_constrained = ValConstrained::new(50i64)?;

    let incomplete = Robot::new().robot_id(7);
    let error = incomplete.build().unwrap_err();
    assert_eq!(
        (error.code().as_str(), error.field()),
        ("missing_required_member", "val_constrained")
    );
    let error = Plan::build(|p| Robot::__insert(p, Robot::new().robot_id(7)))
        .err()
        .expect("missing required input rejected before execution");
    assert!(error.to_string().contains("missing_required_member"));
    let person_create = Person::new()
        .aliases(vec![alias.clone(), alias.clone()])
        .identifier(identifier.clone())
        .nickname(nickname)
        .score(score.clone())
        .val_bool(v_bool.clone())
        .val_constrained(v_constrained.clone())
        .val_date(v_date.clone())
        .val_datetime(v_datetime.clone())
        .val_datetime_tz(v_datetimetz.clone())
        .val_decimal(v_decimal.clone())
        .val_double(v_double.clone())
        .val_duration(v_duration.clone());


    // Exercise independent field and role evidence checks on pristine generated materializers.
    use type_bridge::__codegen::{
        DecodedCreate, IntoEncodedCreate, MaterializeCreate, ValidationPath,
    };
    let encoded = person_create.clone().into_encoded_create()?;
    let raw = Person::new()
        .aliases(["engineer", "engineer"])
        .identifier("person-1")
        .nickname("Ada")
        .score(42)
        .val_bool(true)
        .val_constrained(50)
        .val_date(type_bridge::value::Date::new("2026-07-28")?)
        .val_datetime(type_bridge::value::DateTime::new("2026-07-28T03:55:00")?)
        .val_datetime_tz(type_bridge::value::DateTimeTz::new("2026-07-28T03:55:00Z")?)
        .val_decimal(Decimal::try_new("123.45")?)
        .val_double(3.14)
        .val_duration(Duration::try_new("P1D")?);
    assert_eq!(
        SCHEMA.encode_create(raw)?,
        SCHEMA.encode_create(person_create.clone())?
    );
    let fields: Vec<_> = encoded
        .fields()
        .iter()
        .map(|(token, values)| ((*token).to_owned(), values.clone()))
        .collect();
    let valid = DecodedCreate::new(Person::TYPE_ID_JSON.to_owned(), fields.clone(), vec![]);
    let materialized = PersonNew::materialize_create(&valid, &ValidationPath::root())?;
    assert_eq!(materialized.into_encoded_create()?, encoded);
    let mut duplicates = fields.clone();
    duplicates.push(fields[0].clone());
    let duplicate = DecodedCreate::new(Person::TYPE_ID_JSON.to_owned(), duplicates, vec![]);
    assert_eq!(
        PersonNew::materialize_create(&duplicate, &ValidationPath::root())
            .unwrap_err()
            .code(),
        "duplicate_scalar_evidence"
    );
    let mut unexpected = fields;
    unexpected.push(("unexpected".to_owned(), vec![]));
    let unexpected = DecodedCreate::new(Person::TYPE_ID_JSON.to_owned(), unexpected, vec![]);
    assert_eq!(
        PersonNew::materialize_create(&unexpected, &ValidationPath::root())
            .unwrap_err()
            .code(),
        "unexpected_field_evidence"
    );
    let role = Container::ITEM.role_id_json().to_owned();
    let duplicate = DecodedCreate::new(
        Container::TYPE_ID_JSON.to_owned(),
        vec![],
        vec![(role.clone(), vec![]), (role.clone(), vec![])],
    );
    assert_eq!(
        ContainerNew::<type_bridge::__legacy::plan::ManagerInput>::materialize_create(&duplicate, &ValidationPath::root())
            .unwrap_err()
            .code(),
        "duplicate_role_evidence"
    );
    let unexpected = DecodedCreate::new(
        Container::TYPE_ID_JSON.to_owned(),
        vec![],
        vec![("unexpected".to_owned(), vec![])],
    );
    assert_eq!(
        ContainerNew::<type_bridge::__legacy::plan::ManagerInput>::materialize_create(&unexpected, &ValidationPath::root())
            .unwrap_err()
            .code(),
        "unexpected_role_evidence"
    );
    let valid = DecodedCreate::new(
        Container::TYPE_ID_JSON.to_owned(),
        vec![],
        vec![(role, vec![])],
    );
    ContainerNew::<type_bridge::__legacy::plan::ManagerInput>::materialize_create(
        &valid,
        &ValidationPath::root(),
    )?;

    let person_create_bytes = SCHEMA.encode_create(person_create.clone())?;
    let decoded_person_create: PersonNew = SCHEMA.decode_create(&person_create_bytes)?;
    assert_eq!(
        SCHEMA.encode_create(decoded_person_create)?,
        person_create_bytes
    );
    assert!(
        SCHEMA
            .decode_create::<CounterNew>(&person_create_bytes)
            .is_err()
    );

    let id_scalar = identifier.value().into_encoded_scalar();
    let score_scalar = score.value().into_encoded_scalar();
    let double_scalar = v_double.value().into_encoded_scalar();
    let decimal_scalar = v_decimal.value().into_encoded_scalar();
    let bool_scalar = v_bool.value().into_encoded_scalar();
    let date_scalar = v_date.value().into_encoded_scalar();
    let datetime_scalar = v_datetime.value().into_encoded_scalar();
    let datetimetz_scalar = v_datetimetz.value().into_encoded_scalar();
    let duration_scalar = v_duration.value().into_encoded_scalar();
    let constrained_scalar = v_constrained.value().into_encoded_scalar();

    let person_row = HydratedRow::new(
        Person::TYPE_ID_JSON,
        "0x1".to_owned(),
        vec![
            (
                Person::IDENTIFIER.owns_id_json(),
                vec![id_scalar.clone()],
            ),
            (Person::SCORE.owns_id_json(), vec![score_scalar]),
            (Person::VAL_DOUBLE.owns_id_json(), vec![double_scalar]),
            (Person::VAL_DECIMAL.owns_id_json(), vec![decimal_scalar]),
            (Person::VAL_BOOL.owns_id_json(), vec![bool_scalar]),
            (Person::VAL_DATE.owns_id_json(), vec![date_scalar]),
            (
                Person::VAL_DATETIME.owns_id_json(),
                vec![datetime_scalar],
            ),
            (
                Person::VAL_DATETIME_TZ.owns_id_json(),
                vec![datetimetz_scalar],
            ),
            (
                Person::VAL_DURATION.owns_id_json(),
                vec![duration_scalar],
            ),
            (
                Person::VAL_CONSTRAINED.owns_id_json(),
                vec![constrained_scalar],
            ),
        ],
        vec![],
    );
    let invalid_iid_row = HydratedRow::new(
        Counter::TYPE_ID_JSON, "not-an-iid".to_owned(),
        vec![(Counter::COUNTER_VALUE.owns_id_json(), vec![1i64.into_encoded_scalar()])], vec![],
    );
    let invalid_iid = materialize_model_for_test::<Counter>(&invalid_iid_row).unwrap_err();
    assert_eq!((invalid_iid.code().as_str(), invalid_iid.field()), ("invalid_iid", "iid"));
    let person: Person = materialize_model_for_test(&person_row)?;
    let _: &type_bridge::Iid = person.iid();
    assert!(std::ptr::eq(person.iid(), person.iid()));
    assert_eq!(person.iid().as_str(), "0x1");
    let person_debug = format!("{person:?}");
    assert!(person_debug.starts_with("Person { iid:"));
    assert!(!person_debug.contains("__tb_origin"));
    assert!(!person_debug.contains("ReferenceOrigin"));
    let person_snapshot_bytes = SCHEMA.encode_snapshot(person.clone())?;
    let decoded_person: Person = SCHEMA.decode_snapshot(&person_snapshot_bytes)?;
    assert_eq!(decoded_person.iid().as_str(), "0x1");
    assert_eq!(decoded_person.identifier().value(), "person-1");
    assert!(
        SCHEMA
            .decode_snapshot::<Event>(&person_snapshot_bytes)
            .is_err()
    );

    let person_ref = person.reference();
    assert_eq!(person_ref.iid().map(type_bridge::Iid::as_str), Some("0x1"));
    let person_ref_debug = format!("{person_ref:?}");
    assert!(person_ref_debug.starts_with("PersonRef { iid:"));
    assert!(!person_ref_debug.contains("__tb_origin"));
    assert!(!person_ref_debug.contains("ReferenceOrigin"));

    let key_ref = PersonRef::from_key(identifier)?;
    assert_eq!(key_ref.iid(), None);
    assert_eq!(key_ref.identifier().unwrap().value(), "person-1");
    let key_ref_bytes = SCHEMA.encode_reference(key_ref.clone())?;
    let decoded_key_ref: PersonRef = SCHEMA.decode_reference(&key_ref_bytes)?;
    assert_eq!(decoded_key_ref.iid(), None);
    assert_eq!(decoded_key_ref.identifier().unwrap().value(), "person-1");
    assert!(SCHEMA.decode_reference::<EventRef>(&key_ref_bytes).is_err());

    let person_player_evidence = HydratedPlayer::from_complete_row(person_row);

    let event_row = HydratedRow::new(
        Event::TYPE_ID_JSON,
        "0xa113".to_owned(),
        vec![],
        vec![(
            Event::SUBJECT.role_id_json(),
            vec![person_player_evidence.clone()],
        )],
    );
    let event: Event = materialize_model_for_test(&event_row)?;
    assert_eq!(event.iid().as_str(), "0xa113");

    let event_reference = EventRef::from_iid(type_bridge::Iid::new("0xa114")?)?;
    let container = Container::new().item(vec![event_reference]);
    assert_eq!(
        container.clone().into_encoded_create()?.roles()[0].1.len(),
        1
    );

    let employment = Employment::new(person_ref);
    let plain_activity = PlainActivity::new(person.reference());
    for encoded in [
        employment.clone().into_encoded_create()?,
        plain_activity.clone().into_encoded_create()?,
    ] {
        assert_eq!(
            encoded.roles()[0].1[0].keys()[0].1.as_string(),
            Some("person-1")
        );
    }
    let counter = Counter::new(1);
    assert_eq!(
        counter.clone().into_encoded_create()?.fields()[0].1[0].as_long(),
        Some(1)
    );

    let emp_row = HydratedRow::new(
        Employment::TYPE_ID_JSON,
        "0xa115".to_owned(),
        vec![],
        vec![(
            Employment::EMPLOYEE.role_id_json(),
            vec![person_player_evidence],
        )],
    );
    let emp_read: Employment = materialize_model_for_test(&emp_row)?;
    let family = MembershipFamily::Employment(emp_read);
    assert_eq!(family.iid().as_str(), "0xa115");
    assert_eq!(family.exact_type(), "employment");
    let membership_row = HydratedRow::new(Membership::TYPE_ID_JSON, "0xa116".to_owned(), vec![], vec![(Membership::MEMBER.role_id_json(), emp_row.roles()[0].1.clone())]);
    let membership = MembershipFamily::Membership(materialize_model_for_test(&membership_row)?);
    assert_eq!(membership.exact_type(), "membership");
    assert!(family.as_employment().is_some());

    let role: RoleToken<Container, ContainerItemPlayer> = Container::ITEM;
    assert!(role.role_id_json().contains("item"));
    let _: PlaysToken<Event, Container, ContainerItemPlayer> = plays_event_container_item;
    let _: FunctionToken<AppSchema, (Event,), Stream<Event>> = find_events;

    let stats = PlayerStats::try_new(Some("stable".to_owned()), 3);
    assert_eq!(*stats.wins(), 3);
    let stats_bytes = SCHEMA.encode_struct(stats)?;
    let decoded_stats: PlayerStats = SCHEMA.decode_struct(&stats_bytes)?;
    assert_eq!(decoded_stats.nickname().map(String::as_str), Some("stable"));
    assert_eq!(*decoded_stats.wins(), 3);
    assert!(
        SCHEMA
            .decode_struct::<PlayerStats>(&person_snapshot_bytes)
            .is_err()
    );
    let archive_bytes = SCHEMA.encode_archive([
        score_bytes.as_slice(),
        person_create_bytes.as_slice(),
        key_ref_bytes.as_slice(),
        person_snapshot_bytes.as_slice(),
        stats_bytes.as_slice(),
    ])?;
    let archive_records = SCHEMA.decode_archive(&archive_bytes)?;
    assert_eq!(
        archive_records,
        vec![
            score_bytes,
            person_create_bytes,
            key_ref_bytes,
            person_snapshot_bytes,
            stats_bytes,
        ]
    );
    let _: Score = SCHEMA.decode_attribute(&archive_records[0])?;
    let _: PersonNew = SCHEMA.decode_create(&archive_records[1])?;
    let _: PersonRef = SCHEMA.decode_reference(&archive_records[2])?;
    let _: Person = SCHEMA.decode_snapshot(&archive_records[3])?;
    let _: PlayerStats = SCHEMA.decode_struct(&archive_records[4])?;
    assert_eq!(PLAYING_FACTS.len(), 12);
    assert!(RUNTIME_PROJECTION_JSON.contains("validated-create-input"));
    assert!(
        MODEL_LINK_COMPONENTS
            .iter()
            .any(|component| component.len() > 1)
    );
    Ok(())
}


async fn staged_query_terminals_keep_their_output_types(
    tx: &mut type_bridge::__legacy::staged::Transaction<AppSchema>,
) -> type_bridge::Result<()> {
    let pending: type_bridge::__legacy::query::Pending<Person> = {
        let mut session = tx.query();
        let person = session.exact::<Person>();
        projected_function_call_compiles(&session, person, &Score::new(1).unwrap())?;
        session.select(person).one().await?
    };
    tx.commit().await?;
    let _: Person = pending.result()?;
    Ok(())
}

fn nominal_iid_authoring_compiles(iid: type_bridge::Iid) {
    let mut plan = type_bridge::__legacy::plan::PlanBuilder::<AppSchema>::new();
    let _ = plan.by_iid::<Person>(&iid);
    let column = plan.input::<type_bridge::Iid>("iid");
    let _ = plan.by_iid_input::<Person>(column);
    let _ = column.value(iid.clone());
    let _ = column.result_ref::<Person>(0, 0).unwrap();
    let mut recording = type_bridge::__legacy::plan::recording::Recording::<AppSchema>::new(Default::default());
    let _ = Person::by_iid(&mut recording, &iid);
}
