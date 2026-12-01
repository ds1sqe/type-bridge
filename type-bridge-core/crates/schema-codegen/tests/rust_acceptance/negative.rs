use generated::*;
use generated::__legacy::*;

#[derive(type_bridge::__legacy::SelectedRow)]
struct WrongSelectedOutput {
    event: Event,
}

#[derive(type_bridge::__legacy::SelectedRow)]
struct WrongCollectedOutput {
    events: Vec<Person>,
}

#[derive(type_bridge::__legacy::SelectedRow)]
struct TooManySelectedOutputs {
    a: Person,
    b: Person,
    c: Person,
    d: Person,
    e: Person,
    f: Person,
    g: Person,
    h: Person,
    i: Person,
    j: Person,
    k: Person,
    l: Person,
    m: Person,
    n: Person,
    o: Person,
    p: Person,
    q: Person,
}

fn selected_output_type_is_static(
    person: type_bridge::__legacy::Binding<AppSchema, Person>,
    event: type_bridge::__legacy::Binding<AppSchema, Event>,
) {
    let _ = WrongSelectedOutput::select(person);
    let _ = WrongCollectedOutput::select(event.collect());
}

fn collections_have_page_terminals_only(
    session: &type_bridge::__legacy::QuerySession<'_, AppSchema>,
    person: type_bridge::__legacy::Binding<AppSchema, Person>,
    event: type_bridge::__legacy::Binding<AppSchema, Event>,
) {
    let query = session.select((person, event.collect()));
    let _ = query.rows(type_bridge::__legacy::RowsOptions::new(10));
}

async fn active_read_borrow_prevents_close(read: type_bridge::__legacy::ReadTransaction<'_, AppSchema>) {
    let mut session = read.query();
    let person = session.exact::<Person>();
    let query = session.select(person);
    read.close().await.unwrap();
    let _ = query.count().await;
}

fn manager_filter_owner_and_value_are_static(database: &type_bridge::Database<AppSchema>) {
    let identifier = Identifier::new("data-ada").unwrap();
    let _ = database.entities::<Person>().where_(
        Robot::ROBOT_ID,
        type_bridge::__legacy::ProjectedManagerComparison::Eq,
        &RobotId::new(7).unwrap(),
    );
    let _ = database.entities::<Person>().where_(
        Person::SCORE,
        type_bridge::__legacy::ProjectedManagerComparison::Eq,
        &identifier,
    );
}

fn canonical_filter_exposes_no_mutations(database: &type_bridge::Database<AppSchema>) {
    let identifier = Identifier::new("data-ada").unwrap();
    let filter = database
        .entities::<Person>()
        .where_(
            Person::IDENTIFIER,
            type_bridge::__legacy::ProjectedManagerComparison::Eq,
            &identifier,
        )
        .unwrap();
    let _ = filter.insert();
}

async fn active_manager_filter_borrow_prevents_close(
    read: type_bridge::__legacy::ReadTransaction<'_, AppSchema>,
) {
    let filter = read.entities::<Person>().filter().unwrap();
    read.close().await.unwrap();
    let _ = filter.count().await;
}

fn requires_event_reference(_: EventRef) {}

fn complete_is_not_reference(value: Event) {
    requires_event_reference(value);
}

fn role_owner_is_nominal() {
    let _: RoleToken<Membership, MembershipMemberPlayer> = Event::SUBJECT;
}

fn reachability_endpoint_roles_are_static(
    session: &type_bridge::__legacy::QuerySession<'_, AppSchema>,
    person: type_bridge::__legacy::Binding<AppSchema, Person>,
    event: type_bridge::__legacy::Binding<AppSchema, Event>,
) {
    let _ = session.reachable(
        NetworkLink::TOKEN,
        NetworkLink::ORIGIN,
        NetworkLink::DESTINATION,
        person,
        event,
        1,
        2,
    );
}

fn required_create_inputs_are_static() {
    let _ = Event::new();
}

fn function_call_domain_is_static(
    session: &type_bridge::__legacy::QuerySession<'_, AppSchema>,
    person: type_bridge::__legacy::Binding<AppSchema, Person>,
    wrong_domain: &type_bridge::__legacy::FunctionCall<AppSchema, bool>,
) {
    let _ = __legacy::qualifying_score(session, person, wrong_domain);
}

fn main() {
    let _ = type_bridge::__legacy::ProjectedManagerComparison::Gte;
}

fn raw_write_domain_mismatches() {
    let _ = Person::new().identifier(false);
    let _ = Person::new().score("42");
    let _ = Person::new().val_bool(1_i64);
    let _ = Person::new().val_double(false);
    let _ = Person::new().val_decimal(1_i64);
    let _ = Person::new().val_date(false);
    let _ = Person::new().val_datetime(false);
    let _ = Person::new().val_datetime_tz(false);
    let _ = Person::new().val_duration(1_i64);
}
