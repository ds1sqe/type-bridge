//! The generated step layer: every plan's result type is written out, and
//! plans are explained without a connection. Typed creates go through the
//! codec.
use std::marker::PhantomData;

use generated::*;

fn out<P: IntoPlan>(_: &P) -> PhantomData<P::Out> {
    PhantomData
}

fn explained<P: IntoPlan>(plan: &P) {
    plan.explain().expect("explains without a connection");
    let (step, _) = plan.__statement();
    let result = step.record().unwrap().result;
    assert!(
        <P::Out as type_bridge::step::Decode>::__accepts(&result),
        "{result:?}"
    );
}

// The acceptance consumer runs offline. Type-check both firing methods.
#[allow(dead_code)]
async fn fire(db: &type_bridge::Database<AppSchema>) -> type_bridge::Result<()> {
    let _: Employee = db
        .write(
            Employee::insert()
                .party_name("Ann")
                .rank(3)
                .identifier("E1")
                .one(),
        )
        .await?;
    let person = Person::get("P1");
    let lines = Interaction::where_(Interaction::TARGET.eq(&person));
    let _: Vec<(Person, Interaction)> = db.read(select((&person, &lines))).await?;
    let _: u64 = db
        .read(select((&person, &lines)).distinct().count())
        .await?;
    let _: bool = db.read(select((&person, person.score())).exists()).await?;
    let _: u64 = db
        .write(plan((lines.delete(), select((&person,)))).count())
        .await?;
    let _: Vec<(String, Vec<Interaction>)> = db
        .read(select((person.identifier(), collect(&lines))))
        .await?;
    let _: Vec<(Person, i64, Option<i64>)> = db
        .read(select((&person, person.score(), person.foo__bar())))
        .await?;
    let _: Vec<(Option<i64>, Option<i64>, Option<Interaction>)> = db
        .read(select((
            person.score(),
            person.foo__bar(),
            optional(&lines),
        )))
        .await?;
    let _: Vec<(Option<i64>,)> = db
        .read(select((qualifying_score(&person, person.foo__bar()),)))
        .await?;
    let _: Vec<(Option<i64>, Option<i64>, Option<i64>, Option<i64>)> = db
        .read(select((
            person.score() + 1,
            person.foo__bar() - 1,
            person.score() + person.foo__bar(),
            person.foo__bar() - person.score(),
        )))
        .await?;
    let _ = person
        .clone()
        .where_(person.foo__bar().gt(person.score() + 1));
    let _ = person.set(Person::SCORE, person.score() + person.foo__bar());
    let other = Interaction::where_(Interaction::TARGET.eq(&person));
    let _: Vec<(Option<String>, Option<Interaction>, Option<Interaction>)> = db
        .read(select((
            person.identifier(),
            optional(&lines),
            optional(&other),
        )))
        .await?;
    Ok(())
}

fn main() {
    let person = Person::get("P1");
    // A key lookup answers rows; first() and one() narrow.
    let _: PhantomData<Vec<Person>> = out(&person);
    let _: PhantomData<Option<Person>> = out(&person.clone().first());
    let _: PhantomData<Person> = out(&person.clone().one());
    explained(&person);
    explained(&select((&person, count_(&person), select_())));
    // A write answers a value its rows bind, as TypeDB does.
    explained(&plan((
        person.set(Person::SCORE, 3),
        select((&person, person.identifier())),
    )));
    let score = qualifying_score(&person, 1);
    explained(
        &person
            .clone()
            .where_(score.clone().gt(1).and(Person::SCORE.gt(0))),
    );
    let disjunction = person
        .clone()
        .where_(Person::SCORE.gt(0).or(score.clone().eq(1)));
    assert_eq!(
        disjunction.explain().unwrap_err().code().as_str(),
        "query_plan_function_in_negation"
    );
    // TypeDB orders strings.
    explained(&Person::where_(Person::IDENTIFIER.gt("s")));
    // TypeDB accepts a schema function in a write's value: `let $v =
    // bonus($p); update $p has score == $v;` stores the result.
    explained(&person.set(Person::SCORE, score));
    let clear = person.set(Person::NICKNAME, None);
    let _: PhantomData<Vec<Person>> = out(&clear);
    explained(&clear);

    let ranked = Person::where_(Person::SCORE.ge(10).and(!Person::VAL_BOOL.eq(true)))
        .sort((Person::SCORE.desc(), Person::IDENTIFIER))
        .limit(5);
    let _: PhantomData<Vec<Person>> = out(&ranked);
    explained(&ranked);

    // A family reads every subtype; its root's conditions apply.
    let parties = Party::all()
        .where_(Party::PARTY_NAME.starts_with("A"))
        .limit(10);
    let _: PhantomData<Vec<PartyFamily>> = out(&parties);
    explained(&parties);
    let named: PhantomData<Option<PartyFamily>> = out(&Party::all().first());
    let _ = named;

    let _: PhantomData<Vec<PartyFamily>> = out(&Party::get("E1"));
    let _: PhantomData<Vec<EmployeeFamily>> = out(&Employee::all());
    let _: PhantomData<Vec<EmployeeFamily>> = out(&Employee::where_(Employee::RANK.gt(1)));
    let _: PhantomData<Vec<EmployeeFamily>> = out(&Employee::get("E1"));
    let _: PhantomData<Vec<Employee>> = out(&Employee::get_exact("E1"));
    let parent = Employee::put().rank(3).identifier("E1").party_name("Ann");
    let _: PhantomData<Vec<EmployeeFamily>> = out(&parent);
    let _: PhantomData<Vec<(EmployeeFamily, Person)>> =
        out(&plan((&parent, select((&parent, &person)))));
    let _: PhantomData<Vec<EmployeeFamily>> = out(&Employee::put_many([parent]));
    let exact = Employee::put_exact()
        .rank(3)
        .identifier("E1")
        .party_name("Ann");
    let _: PhantomData<Vec<Employee>> = out(&exact);
    let _: PhantomData<Vec<Employee>> = out(&Employee::put_exact_many([exact]));
    let _: PhantomData<Vec<Employee>> = out(&Employee::exact().where_(Employee::RANK.gt(1)));
    let _: PhantomData<Vec<Person>> = out(&Person::all());
    assert!(
        Employee::all()
            .explain()
            .unwrap()
            .text()
            .contains(" isa employee")
    );
    assert!(
        Employee::exact()
            .explain()
            .unwrap()
            .text()
            .contains(" isa! employee")
    );

    // Required members are arguments; a literal insert answers its rows.
    let counter = Counter::insert(1);
    let _: PhantomData<Vec<Counter>> = out(&counter);
    explained(&counter);
    let bumped = Counter::all();
    let bump = bumped.set(Counter::COUNTER_VALUE, bumped.counter_value() + 1);
    let _: PhantomData<Vec<Counter>> = out(&bump);
    explained(&bump);
    let _: PhantomData<u64> = out(&bumped.delete().count());

    // A required role is an argument, an optional one a setter; reading a
    // binding makes the insert rows.
    let interaction = Interaction::insert("I1", &person).nickname("hello");
    let _: PhantomData<Vec<Interaction>> = out(&interaction);
    explained(&interaction);

    // The write returns the inserted interaction with its matched target.
    let selected = select((&interaction, &person));
    let pairs = plan((&interaction, selected.clone()));
    let _: PhantomData<Vec<(Interaction, Person)>> = out(&pairs);
    explained(&pairs);
    let first = pairs.clone().first();
    let _: PhantomData<Option<(Interaction, Person)>> = out(&first);
    explained(&first);
    let limited = pairs.limit(2);
    let _: PhantomData<Vec<(Interaction, Person)>> = out(&limited);
    explained(&limited);

    let windowed = plan((&interaction, selected.clone().offset(1).limit(2)));
    let _: PhantomData<Vec<(Interaction, Person)>> = out(&windowed);
    explained(&windowed);
    let missing = plan((Interaction::insert("I2", &person), selected));
    let error = missing
        .explain()
        .expect_err("the plan inserted a different interaction");
    assert_eq!(error.code().as_str(), "query_plan_step_not_created");

    let charged = plan((
        person.set(Person::SCORE, person.score() - 1),
        Interaction::insert("I2", &person),
    ))
    .first();
    let _: PhantomData<Option<Interaction>> = out(&charged);
    explained(&charged);

    // Two required members of one domain: every member is a setter, in any
    // order, and the insert is a plan once every required one is set.
    let employee = Employee::insert()
        .rank(3)
        .identifier("E1")
        .party_name("Ann");
    let _: PhantomData<Vec<Employee>> = out(&employee);
    explained(&employee);
    let rows = plan((&employee, select((&employee, &person))));
    let _: PhantomData<Vec<(Employee, Person)>> = out(&rows);
    // The person, first named by the answer, is matched after the insert.
    explained(&rows);
    // Fully set named rows and decoded rows share exactly the same insert state.
    let input = type_bridge::Create::<Employee>::from_json(
        r#"{"rank": 4, "identifier": "E2", "party_name": "Bob"}"#,
    )
    .unwrap();
    let hires = Employee::insert_many([employee.clone(), Employee::insert_from(input.clone())]);
    let _: PhantomData<Vec<Employee>> = out(&hires);
    explained(&hires);
    let _: PhantomData<Vec<EmployeeFamily>> =
        out(&Employee::put_many([Employee::put_from(input.clone())]));
    let _: PhantomData<Vec<Employee>> =
        out(&Employee::put_exact_many([Employee::put_exact_from(input)]));
    let hired_count = hires.count();
    let _: PhantomData<u64> = out(&hired_count);
    explained(&hired_count);
    let invalid = Employee::insert()
        .rank(4)
        .identifier("E2")
        .party_name("x".repeat(2 * 1024 * 1024));
    let refused = Employee::insert_many([employee.clone(), invalid])
        .explain()
        .unwrap_err();
    assert_eq!(refused.code().as_str(), "canonical_string_limit_exceeded");
    let hired = plan((bump, employee));
    let _: PhantomData<Vec<Employee>> = out(&hired);
    explained(&hired);

    // Required setters can be called again, including role setters.
    let repeated = NetworkLink::insert()
        .origin(&person)
        .identifier("L1")
        .destination(&person)
        .origin(&Person::get("P2"));
    let _: PhantomData<Vec<NetworkLink>> = out(&repeated);

    // Every concrete actor (person, robot) is a member, so an actor binding
    // plays the role in a match and in an insert. A robot plays no employee:
    // TypeDB narrows the binding to the persons in a match, and refuses to
    // write it as one (the negative cases).
    let joined = Membership::where_(Membership::MEMBER.eq(&Actor::all()));
    let _: PhantomData<Vec<MembershipFamily>> = out(&joined);
    explained(&joined);
    let enrolled = Membership::insert(&Actor::all());
    let _: PhantomData<Vec<Membership>> = out(&enrolled);
    explained(&enrolled);
    explained(&Employment::where_(Employment::EMPLOYEE.eq(&Actor::all())));

    // A multi-valued field takes its values as a list.
    let insert = |double: f64| {
        Person::insert()
            .identifier("P9")
            .aliases(["first", "second"])
            .score(42)
            .val_bool(true)
            .val_constrained(50)
            .val_date(Date::try_new("2026-07-28").expect("date"))
            .val_datetime(DateTime::try_new("2026-07-28T03:55:00").expect("datetime"))
            .val_datetime_tz(DateTimeTz::try_new("2026-07-28T03:55:00Z").expect("datetime-tz"))
            .val_decimal(Decimal::try_new("123.45").expect("decimal"))
            .val_double(double)
            .val_duration(Duration::try_new("P1D").expect("duration"))
    };
    let aliased = insert(3.14);
    let _: PhantomData<Vec<Person>> = out(&aliased);
    explained(&aliased);

    // A non-finite double is the one value of the right host type outside
    // its field's domain. Wherever it is written it is one refusal,
    // wrong_scalar_domain, naming the field with its declaring owner, as an
    // owner constraint's refusal does.
    let built = Person::new()
        .aliases(["first"])
        .identifier("P9")
        .score(42)
        .val_bool(true)
        .val_constrained(50)
        .val_date(Date::try_new("2026-07-28").expect("date"))
        .val_datetime(DateTime::try_new("2026-07-28T03:55:00").expect("datetime"))
        .val_datetime_tz(DateTimeTz::try_new("2026-07-28T03:55:00Z").expect("datetime-tz"))
        .val_decimal(Decimal::try_new("123.45").expect("decimal"))
        .val_double(f64::NAN)
        .val_duration(Duration::try_new("P1D").expect("duration"))
        .build()
        .unwrap_err();
    assert_eq!(
        (built.code().as_str(), built.field()),
        ("wrong_scalar_domain", "entity:person.person:val_double"),
    );
    let field = [
        type_bridge::ErrorPathSegment::Identifier("entity:person".into()),
        type_bridge::ErrorPathSegment::Identifier("person:val_double".into()),
    ];
    for refused in [
        insert(f64::NAN).explain(),
        person.set(Person::VAL_DOUBLE, f64::INFINITY).explain(),
        Person::where_(Person::VAL_DOUBLE.gt(f64::NAN)).explain(),
        person
            .clone()
            .where_(person.val_double().gt(f64::NAN))
            .explain(),
    ] {
        let refused = refused.unwrap_err();
        assert_eq!(
            (refused.category(), refused.code().as_str(), refused.path()),
            (
                type_bridge::ErrorCategory::InvalidInput,
                "wrong_scalar_domain",
                &field[..]
            ),
        );
    }

    // The compared field is named for its own literal only. A refusal from
    // inside another operand, arithmetic or a key lookup, keeps its path.
    let long = "x".repeat(1_048_577);
    let computed = || person.val_double() + f64::NAN;
    let unmatched = Person::get(long.as_str());
    let looked_up = [
        type_bridge::ErrorPathSegment::Identifier("entity:person".into()),
        type_bridge::ErrorPathSegment::Identifier("person:identifier".into()),
    ];
    for (refused, code, path) in [
        (
            Person::where_(Person::VAL_DOUBLE.gt(computed())).explain(),
            "wrong_scalar_domain",
            &[][..],
        ),
        (
            person
                .clone()
                .where_(person.val_double().gt(computed()))
                .explain(),
            "wrong_scalar_domain",
            &[][..],
        ),
        (
            Person::where_(Person::VAL_DOUBLE.eq(unmatched.val_double())).explain(),
            "canonical_string_limit_exceeded",
            &looked_up[..],
        ),
    ] {
        let refused = refused.unwrap_err();
        assert_eq!((refused.code().as_str(), refused.path()), (code, path));
    }

    // A relation's typed create names its players by reference. It is the
    // model's create value, and the codec carries it both ways unchanged.
    let target = PersonRef::from_iid(type_bridge::Iid::new("0x1e00").unwrap()).unwrap();
    let refused = Interaction::insert("I1", &target).explain().unwrap_err();
    assert_eq!(refused.code().as_str(), "incompatible_role_player");
    let created: InteractionNew = Interaction::new(Identifier::new("I1").unwrap(), target)
        .nickname(Nickname::new("Ada").unwrap())
        .build()
        .expect("a complete interaction");
    let bytes = SCHEMA.encode_create(created.clone()).unwrap();
    let decoded: <Interaction as CompleteModel>::Create = SCHEMA.decode_create(&bytes).unwrap();
    assert_eq!(format!("{decoded:?}"), format!("{created:?}"));
    assert_eq!(SCHEMA.encode_create(decoded).unwrap(), bytes);

    let lines = Interaction::where_(Interaction::TARGET.eq(&person));
    let rows = select((&person, optional(&lines))).limit(10);
    let _: PhantomData<Vec<(Person, Option<Interaction>)>> = out(&rows);
    explained(&rows);
    let pairs = plan((
        lines.clone(),
        select((&person, &lines)).distinct(),
        lines.clone(),
    ));
    let _: PhantomData<Vec<Interaction>> = out(&pairs);
    explained(&pairs);
    let selected = select((&person,)).distinct();
    let _: PhantomData<Vec<(Person,)>> = out(&selected);
    explained(&selected);
    let unique = person.clone().distinct();
    let _: PhantomData<Vec<Person>> = out(&unique);
    explained(&unique);
    // Narrowing still ends the plan.
    let first = select((&person, optional(&lines))).offset(1).first();
    let _: PhantomData<Option<(Person, Option<Interaction>)>> = out(&first);
    explained(&first);
    let people = Person::all();
    let groups = plan((
        people.set(Person::VAL_BOOL, true),
        people.clone().group_by(Person::SCORE).reduce((count(),)),
    ));
    let _: PhantomData<Vec<(i64, (u64,))>> = out(&groups);
    explained(&groups);
    let collected = select((&person, collect(&lines))).limit(10);
    let _: PhantomData<Vec<(Person, Vec<Interaction>)>> = out(&collected);
    explained(&collected);
    let pairs = cross((&Counter::all(), &Person::all())).limit(10);
    let _: PhantomData<Vec<(Counter, Person)>> = out(&pairs);
    explained(&pairs);

    let reduced = Person::all().reduce((
        count(),
        sum(Person::SCORE),
        max(Person::SCORE),
        mean(Person::SCORE),
    ));
    let _: PhantomData<(u64, i64, Option<i64>, Option<f64>)> = out(&reduced);
    explained(&reduced);
    let _: PhantomData<(f64, Option<f64>, Decimal, Option<Decimal>)> =
        out(&Person::all().reduce((
            sum(Person::VAL_DOUBLE),
            mean(Person::VAL_DOUBLE),
            sum(Person::VAL_DECIMAL),
            median(Person::VAL_DECIMAL),
        )));
    let grouped = Person::all().group_by(Person::SCORE).reduce((count(),));
    let _: PhantomData<Vec<(i64, (u64,))>> = out(&grouped);
    explained(&grouped);
    println!("step plans explained");
}
