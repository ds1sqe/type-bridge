//! A statement written as steps records the same plan as the builder calls
//! it stands for, whatever order its values were made in.

#[path = "support/plan.rs"]
#[allow(dead_code)]
mod support;

use support::*;
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::migration_assertion::ValueComparator;
use type_bridge_contract::query_plan::{
    ArithOp, Expr, Operation, OrderDirection, PlanBuilder, QueryOperand, QueryOutput, QueryPattern,
    QueryPlan, Reducer, Site, Stage, WriteReturns,
};
use type_bridge_contract::query_steps::{
    Column, Condition, Models, ResultColumn, Step, StepResult, Thing, Value, cross, insert, plan,
    select,
};
use type_bridge_contract::schema::{
    AnnotationFact, AnnotationFactId, AnnotationKindId, AnnotationSubjectId, OwnsFact, OwnsFactId,
    SchemaAnnotationValue, SchemaFact,
};
use type_bridge_contract::value::{CanonicalString, CanonicalValue};

fn attribute(name: &str) -> AttributeId {
    AttributeId::new(name).unwrap()
}
fn purchase_type() -> TypeId {
    TypeId::new(TypeKind::Relation, "purchase").unwrap()
}
fn owns(owner: TypeId, name: &str) -> OwnsFactId {
    OwnsFactId::new(owner, attribute(name)).unwrap()
}
fn text(value: &str) -> CanonicalValue {
    CanonicalValue::String(CanonicalString::new(value).unwrap())
}
fn long(value: i64) -> Value {
    Value::literal(CanonicalValue::Long(value))
}
fn buyer_role() -> RoleId {
    RoleId::new("purchase", "buyer").unwrap()
}
fn item_role() -> RoleId {
    RoleId::new("purchase", "item").unwrap()
}
fn build(step: &Step) -> QueryPlan {
    step.record()
        .unwrap()
        .builder
        .build(&schema(), semantics())
        .unwrap()
}
fn bytes(step: &Step) -> Vec<u8> {
    build(step).canonical_bytes().unwrap()
}
fn refusal(step: &Step) -> String {
    let error = match step.record() {
        Ok(recorded) => recorded.builder.build(&schema(), semantics()).unwrap_err(),
        Err(error) => error,
    };
    error.code().as_str().to_owned()
}

/// The purchase's things: the item in stock, and a buyer who can pay for it.
fn purchase_things() -> (Thing, Thing) {
    let item = Thing::get(
        entity("item"),
        attribute("item-id"),
        Value::literal(text("item-1")),
    );
    let item = item.and(
        item.field(attribute("stock"))
            .compare(ValueComparator::Greater, &long(0)),
    );
    let buyer = Thing::get(
        entity("account"),
        attribute("id"),
        Value::literal(text("buyer-1")),
    );
    let buyer = buyer.and(buyer.field(attribute("balance")).compare(
        ValueComparator::GreaterOrEqual,
        &item.field(attribute("price")),
    ));
    (item, buyer)
}

/// The purchase as the design writes it: two updates and an insert.
fn purchase_steps() -> Vec<Step> {
    let (item, buyer) = purchase_things();
    purchase_steps_of(item, buyer)
}

/// The purchase's steps over `item` and `buyer`.
fn purchase_steps_of(item: Thing, buyer: Thing) -> Vec<Step> {
    let take = item.set(vec![(
        owns(entity("item"), "stock"),
        Value::arith(ArithOp::Sub, item.field(attribute("stock")), long(1)),
    )]);
    let pay = buyer.set(vec![(
        owns(entity("account"), "balance"),
        Value::arith(
            ArithOp::Sub,
            buyer.field(attribute("balance")),
            item.field(attribute("price")),
        ),
    )]);
    let (order, _) = insert(
        purchase_type(),
        vec![(
            owns(purchase_type(), "purchase-id"),
            Value::literal(text("purchase-1")),
        )],
        vec![(buyer_role(), buyer), (item_role(), item)],
    );
    vec![take, pay, order]
}

/// The same purchase recorded through the builder, every value bound in
/// place: each comparison reads its own field binding, as typed reads
/// record a predicate, the writes share theirs, and the writes run over
/// the distinct matches of what they read.
fn purchase_recording() -> QueryPlan {
    let binding = |binding| QueryOperand::Binding { binding };
    let sub = |left, right| Expr::Arith {
        op: ArithOp::Sub,
        lhs: Box::new(Expr::Operand(left)),
        rhs: Box::new(Expr::Operand(right)),
    };
    let mut p = PlanBuilder::new();
    let item = p.subtypes(entity("item"));
    let key = p.field(item, attribute("item-id"));
    let value = p.bind_value(Site::new(item, "item-id"), text("item-1"));
    p.compare(binding(key), ValueComparator::Equal, value);
    let stock = p.field(item, attribute("stock"));
    let zero = p.bind_value(Site::new(item, "stock"), CanonicalValue::Long(0));
    p.compare(binding(stock), ValueComparator::Greater, zero);
    let buyer = p.subtypes(entity("account"));
    let id = p.field(buyer, attribute("id"));
    let value = p.bind_value(Site::new(buyer, "id"), text("buyer-1"));
    p.compare(binding(id), ValueComparator::Equal, value);
    let balance = p.field(buyer, attribute("balance"));
    let price = p.field(item, attribute("price"));
    p.compare(
        binding(balance),
        ValueComparator::GreaterOrEqual,
        binding(price),
    );
    let stock = p.field_value(item, attribute("stock"));
    let one = p.bind_value(Site::new(item, "stock"), CanonicalValue::Long(1));
    let taken = p.let_value(Site::new(item, "stock"), sub(binding(stock), one));
    let balance = p.field_value(buyer, attribute("balance"));
    let price = p.field_value(item, attribute("price"));
    let charged = p.let_value(
        Site::new(buyer, "balance"),
        sub(binding(balance), binding(price)),
    );
    // The insert's value is kept by a `let`, since the select drops
    // parameters; each write runs once per distinct match of what the
    // writes read.
    let value = p.bind_value(Site::new(item, "purchase-id"), text("purchase-1"));
    let purchase_id = p.let_value(Site::new(item, "purchase-id"), Expr::Operand(value));
    p.select(vec![item, buyer, taken, charged, purchase_id])
        .distinct();
    p.update(item, owns(entity("item"), "stock"), binding(taken));
    p.update(buyer, owns(entity("account"), "balance"), binding(charged));
    let order = p.insert(purchase_type());
    p.thing_field(
        order,
        owns(purchase_type(), "purchase-id"),
        binding(purchase_id),
    );
    p.thing_player(order, buyer_role(), buyer);
    p.thing_player(order, item_role(), item);
    p.build(&schema(), semantics()).unwrap()
}

#[test]
fn the_purchase_as_three_steps_records_the_builder_plan() {
    let steps = plan(&purchase_steps());
    let recorded = steps.record().unwrap();
    let order_type = purchase_type();
    assert_eq!(
        recorded.result,
        StepResult::Rows(vec![ResultColumn::Model {
            type_id: order_type.clone(),
            optional: false,
        }])
    );
    assert!(matches!(&recorded.models, Models::Written { type_id, .. } if *type_id == order_type));
    assert!(!recorded.default_window);
    let built = recorded.builder.build(&schema(), semantics()).unwrap();
    assert_eq!(
        built.operation(),
        Operation::Write {
            returns: WriteReturns::Matched
        }
    );
    let recording = purchase_recording();
    assert_eq!(
        built.canonical_bytes().unwrap(),
        recording.canonical_bytes().unwrap()
    );
    assert_eq!(
        built.fingerprint().unwrap(),
        recording.fingerprint().unwrap()
    );
}

#[test]
fn bytes_do_not_depend_on_the_order_values_are_made_in() {
    let make = |reverse: bool| {
        let item = Thing::exact(entity("item"));
        let mut conditions = vec![
            item.field(attribute("stock"))
                .compare(ValueComparator::Greater, &long(0)),
            item.field(attribute("price"))
                .compare(ValueComparator::Less, &long(10)),
        ];
        if reverse {
            conditions.reverse();
        }
        conditions
            .into_iter()
            .fold(item.clone(), |thing, condition| thing.and(condition))
    };
    assert_eq!(bytes(&make(false).step()), bytes(&make(true).step()));

    // The purchase's values made in another order: the buyer first, its
    // condition added after the item exists.
    let buyer = Thing::get(
        entity("account"),
        attribute("id"),
        Value::literal(text("buyer-1")),
    );
    let item = Thing::get(
        entity("item"),
        attribute("item-id"),
        Value::literal(text("item-1")),
    );
    let item = item.and(
        item.field(attribute("stock"))
            .compare(ValueComparator::Greater, &long(0)),
    );
    let buyer = buyer.and(buyer.field(attribute("balance")).compare(
        ValueComparator::GreaterOrEqual,
        &item.field(attribute("price")),
    ));
    let charge = buyer.set(vec![(
        owns(entity("account"), "balance"),
        Value::arith(
            ArithOp::Sub,
            buyer.field(attribute("balance")),
            item.field(attribute("price")),
        ),
    )]);
    let take = item.set(vec![(
        owns(entity("item"), "stock"),
        Value::arith(ArithOp::Sub, item.field(attribute("stock")), long(1)),
    )]);
    let (order, _) = insert(
        purchase_type(),
        vec![(
            owns(purchase_type(), "purchase-id"),
            Value::literal(text("purchase-1")),
        )],
        vec![(buyer_role(), buyer), (item_role(), item)],
    );
    assert_eq!(
        bytes(&plan(&purchase_steps())),
        bytes(&plan(&[take, charge, order]))
    );
}

#[test]
fn refinements_share_one_variable_and_roots_do_not() {
    let item = Thing::exact(entity("item"));
    let in_stock = item.and(
        item.field(attribute("stock"))
            .compare(ValueComparator::Greater, &long(0)),
    );
    let cheap = item.and(
        item.field(attribute("price"))
            .compare(ValueComparator::Less, &long(10)),
    );
    assert!(in_stock.same(&cheap));
    // Each refinement mentioned in one plan adds its conditions to the one
    // variable: the same plan as both conditions on one value.
    let both = in_stock.and(
        item.field(attribute("price"))
            .compare(ValueComparator::Less, &long(10)),
    );
    // A sort reads the second refinement, so its condition joins the first.
    let price = |thing: &Thing| {
        vec![(
            thing.field(attribute("price")),
            type_bridge_contract::query_plan::OrderDirection::Ascending,
        )]
    };
    let one = build(&in_stock.step().sort(price(&cheap)));
    let things = |plan: &QueryPlan| {
        plan.bindings()
            .iter()
            .filter(|binding| {
                plan.binding_types(binding.id())
                    .is_some_and(|types| types.contains(&entity("item")))
            })
            .count()
    };
    assert_eq!(things(&one), 1);
    assert_eq!(
        one.fingerprint().unwrap(),
        build(&both.step().sort(price(&both)))
            .fingerprint()
            .unwrap()
    );
    // Two roots are two variables; nothing connects them, so the plan needs
    // a cross join.
    let other = Thing::exact(entity("item"));
    assert!(!other.same(&item));
    let apart = select(vec![
        Column::Model(item.clone()),
        Column::Model(other.clone()),
    ]);
    assert_eq!(refusal(&apart), "query_plan_disconnected");
    let crossed = build(&cross(&item, &other));
    assert_eq!(things(&crossed), 2);
}

#[test]
fn at_most_one_lookups_need_no_connection() {
    let item = Thing::get(
        entity("item"),
        attribute("item-id"),
        Value::literal(text("item-1")),
    );
    let buyer = Thing::exact(entity("account"));
    let rows = select(vec![Column::Model(item), Column::Model(buyer)]);
    assert_eq!(build(&rows).operation(), Operation::Rows);

    let pin = |iid| {
        let t = Thing::exact(entity("account"));
        t.and(
            t.iid()
                .compare(ValueComparator::Equal, &Value::literal(text(iid))),
        )
    };
    let a = pin("0x1e00000000000000000001");
    let b = pin("0x1e00000000000000000002");
    let pair =
        |x: &Thing, y: &Thing| select(vec![Column::Model(x.clone()), Column::Model(y.clone())]);
    build(&pair(&a, &b));
    let source = b.and(b.has(attribute("score")));
    build(
        &a.set(vec![(field("score"), source.field(attribute("score")))])
            .count(),
    );
    let apart = select(vec![
        Column::Model(a),
        Column::Model(Thing::exact(entity("account"))),
        Column::Model(Thing::exact(entity("item"))),
    ]);
    assert_eq!(refusal(&apart), "query_plan_disconnected");
}

#[test]
fn the_last_step_decides_the_result() {
    let item = Thing::exact(entity("item"));
    let model = |optional| ResultColumn::Model {
        type_id: entity("item"),
        optional,
    };
    let shape = |step: Step| step.record().unwrap().result;

    let all = item.step().record().unwrap();
    assert_eq!(all.result, StepResult::Rows(vec![model(false)]));
    assert_eq!(all.models, Models::Columns);
    assert!(all.default_window);
    let limits = |plan: &QueryPlan| {
        plan.pipeline()
            .iter()
            .filter_map(|stage| match stage {
                Stage::Limit { rows } => Some(*rows),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let built = all.builder.build(&schema(), semantics()).unwrap();
    assert_eq!(limits(&built), vec![100_001]);
    // Distinct rows of what it returns, ordered by IID, as a typed read.
    assert!(matches!(
        built.pipeline(),
        [
            Stage::Match { .. },
            Stage::Select { .. },
            Stage::Distinct,
            Stage::Sort { .. },
            Stage::Limit { .. }
        ]
    ));

    let page = item
        .step()
        .sort(vec![(
            item.field(attribute("price")),
            type_bridge_contract::query_plan::OrderDirection::Ascending,
        )])
        .limit(10)
        .record()
        .unwrap();
    assert!(!page.default_window);
    assert_eq!(
        limits(&page.builder.build(&schema(), semantics()).unwrap()),
        vec![10]
    );

    let key = Thing::get(
        entity("item"),
        attribute("item-id"),
        Value::literal(text("item-1")),
    );
    // A key lookup is a read like any other: TypeDB answers its rows, in
    // the default window. Only `first()` and `one()` narrow.
    assert_eq!(shape(key.step()), StepResult::Rows(vec![model(false)]));
    assert_eq!(limits(&build(&key.step())), vec![100_001]);
    assert_eq!(shape(key.step().one()), StepResult::One(vec![model(false)]));
    assert_eq!(limits(&build(&key.step().one())), vec![2]);
    assert_eq!(
        shape(item.step().first()),
        StepResult::Optional(vec![model(false)])
    );
    assert_eq!(limits(&build(&item.step().first())), vec![1]);
    assert_eq!(
        shape(item.step().one()),
        StepResult::One(vec![model(false)])
    );
    assert_eq!(shape(item.step().count()), StepResult::Count);
    assert_eq!(build(&item.step().count()).operation(), Operation::Count);
    assert_eq!(shape(item.step().exists()), StepResult::Exists);
    assert_eq!(
        shape(item.step().reduce(
            vec![],
            vec![
                (Reducer::Count, None),
                (Reducer::Sum, Some(item.field(attribute("stock"))))
            ]
        )),
        StepResult::Values {
            groups: 0,
            reducers: vec![Reducer::Count, Reducer::Sum],
        }
    );
    assert_eq!(
        shape(select(vec![
            Column::Model(item.clone()),
            Column::Value(item.field(attribute("price"))),
        ])),
        StepResult::Rows(vec![model(false), ResultColumn::Value { optional: false }])
    );

    // A write answers the models it wrote; `.count()` only their number.
    let restock = item.set(vec![(owns(entity("item"), "stock"), long(10))]);
    let written = restock.record().unwrap();
    assert_eq!(written.result, StepResult::Rows(vec![model(false)]));
    assert!(matches!(written.models, Models::Written { .. }));
    assert_eq!(
        shape(restock.first()),
        StepResult::Optional(vec![model(false)])
    );
    let counted = restock.count().record().unwrap();
    assert_eq!(counted.result, StepResult::Count);
    assert_eq!(counted.models, Models::None);
    assert_eq!(
        counted
            .builder
            .build(&schema(), semantics())
            .unwrap()
            .operation(),
        Operation::Write {
            returns: WriteReturns::Matched
        }
    );

    // An insert of literals answers its rows like any statement (one row
    // here); only `one()` narrows it. One that reads a matched thing
    // answers a row per match.
    let (literal, _) = insert(
        entity("item"),
        vec![(
            owns(entity("item"), "item-id"),
            Value::literal(text("item-9")),
        )],
        vec![],
    );
    assert_eq!(shape(literal.clone()), StepResult::Rows(vec![model(false)]));
    assert_eq!(shape(literal.one()), StepResult::One(vec![model(false)]));
    let (copied, _) = insert(
        entity("item"),
        vec![(
            owns(entity("item"), "stock"),
            item.field(attribute("stock")),
        )],
        vec![],
    );
    assert_eq!(shape(copied), StepResult::Rows(vec![model(false)]));
}

#[test]
fn an_optional_column_is_matched_in_its_try() {
    let buyer = Thing::exact(entity("account"));
    let order = Thing::exact(purchase_type());
    let order = order.and(order.links(buyer_role(), &buyer));
    let rows = select(vec![Column::Model(buyer), Column::Optional(order)]);
    let recorded = rows.record().unwrap();
    assert_eq!(
        recorded.result,
        StepResult::Rows(vec![
            ResultColumn::Model {
                type_id: entity("account"),
                optional: false,
            },
            ResultColumn::Model {
                type_id: purchase_type(),
                optional: true,
            },
        ])
    );
    recorded.builder.build(&schema(), semantics()).unwrap();
}

#[test]
fn a_created_thing_is_visible_only_after_its_step() {
    let (create, created) = insert(
        entity("item"),
        vec![(
            owns(entity("item"), "item-id"),
            Value::literal(text("item-9")),
        )],
        vec![],
    );
    let early = created.set(vec![(owns(entity("item"), "stock"), long(1))]);
    assert_eq!(
        refusal(&plan(&[early.clone(), create.clone()])),
        "query_plan_step_not_created"
    );
    let (_, missing) = insert(entity("item"), vec![], vec![]);
    assert_eq!(
        refusal(&plan(&[
            create.clone(),
            select(vec![Column::Model(missing)])
        ])),
        "query_plan_step_not_created"
    );
    plan(&[create, early]).record().unwrap();
}

fn binds(plan: &QueryPlan, type_id: &TypeId) -> bool {
    plan.bindings().iter().any(|binding| {
        plan.binding_types(binding.id())
            .is_some_and(|types| types.contains(type_id))
    })
}

#[test]
fn an_earlier_or_parent_step_keeps_its_things_and_conditions() {
    // Accounts that bought something: the purchase is the filter.
    let account = Thing::exact(entity("account"));
    let bought = Thing::exact(purchase_type());
    let bought = bought.and(bought.links(buyer_role(), &account));
    let zero = || vec![(owns(entity("account"), "balance"), long(0))];
    for step in [
        plan(&[bought.step(), account.set(zero())]),
        bought.step().set(&account, zero()),
        bought.step().reduce(
            vec![account.field(attribute("id"))],
            vec![(Reducer::Count, None)],
        ),
    ] {
        assert!(
            binds(&build(&step), &purchase_type()),
            "the purchase filter was dropped"
        );
    }
}

#[test]
fn first_and_one_narrow_only_the_last_step() {
    let item = Thing::exact(entity("item"));
    let sorted = item.step().sort(vec![(
        item.field(attribute("price")),
        type_bridge_contract::query_plan::OrderDirection::Ascending,
    )]);
    let restock = || vec![(owns(entity("item"), "stock"), long(10))];
    for step in [
        sorted.first().set(&item, restock()),
        sorted.one().set(&item, restock()),
        plan(&[sorted.first(), item.set(restock())]),
        sorted.first().count(),
    ] {
        assert_eq!(refusal(&step), "query_plan_step_narrowed_early");
    }
    // A limit narrows before a write: the update runs on one row.
    let one = build(&sorted.limit(1).set(&item, restock()));
    let stages = one
        .pipeline()
        .iter()
        .map(|stage| match stage {
            Stage::Limit { rows } => format!("limit {rows}"),
            Stage::Update { .. } => "update".to_owned(),
            other => format!("{other:?}")
                .split_whitespace()
                .next()
                .unwrap()
                .to_owned(),
        })
        .collect::<Vec<_>>();
    let limit = stages
        .iter()
        .position(|stage| stage == "limit 1")
        .expect("a limit");
    let update = stages
        .iter()
        .position(|stage| stage == "update")
        .expect("an update");
    assert!(limit < update, "{stages:?}");
    // An executor that runs no read stage before a write refuses it.
    assert!(
        one.required_capabilities()
            .iter()
            .any(|capability| capability.as_str() == "query.pipeline.write-projection")
    );
}

/// Patterns of the leading match, and of every nested conjunction, as
/// (depth, pattern) pairs.
fn patterns(plan: &QueryPlan) -> Vec<(usize, QueryPattern)> {
    fn walk(depth: usize, patterns: &[QueryPattern], out: &mut Vec<(usize, QueryPattern)>) {
        for pattern in patterns {
            out.push((depth, pattern.clone()));
            match pattern {
                QueryPattern::Or { branches } => {
                    for branch in branches {
                        walk(depth + 1, branch, out);
                    }
                }
                QueryPattern::Not { patterns } | QueryPattern::Try { patterns } => {
                    walk(depth + 1, patterns, out)
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for stage in plan.pipeline() {
        if let Stage::Match { patterns } = stage {
            let reads: Vec<QueryPattern> = patterns
                .iter()
                .filter_map(|pattern| match pattern {
                    type_bridge_contract::query_plan::Pattern::Read(read) => Some(read.clone()),
                    _ => None,
                })
                .collect();
            walk(0, &reads, &mut out);
        }
    }
    out
}

#[test]
fn each_comparison_reads_its_own_value() {
    // Two comparisons of one attribute are about two of its values.
    let account = Thing::exact(entity("account"));
    let both = account
        .and(
            account
                .field(attribute("score"))
                .compare(ValueComparator::Equal, &long(1)),
        )
        .and(
            account
                .field(attribute("score"))
                .compare(ValueComparator::Equal, &long(2)),
        );
    let scores = patterns(&build(&both.step()))
        .into_iter()
        .filter(|(_, pattern)| {
            matches!(pattern, QueryPattern::Has { attribute_id, .. } if attribute_id.label().as_str() == "score")
        })
        .count();
    assert_eq!(scores, 2);
}

#[test]
fn an_insert_that_reads_no_matched_thing_runs_at_most_once() {
    let item = Thing::get(
        entity("item"),
        attribute("item-id"),
        Value::literal(text("I1")),
    );
    let (record, _) = insert(
        entity("item"),
        vec![(
            owns(entity("item"), "item-id"),
            Value::literal(text("item-9")),
        )],
        vec![],
    );
    let recorded = plan(&[
        item.set(vec![(owns(entity("item"), "stock"), long(0))]),
        record.clone(),
    ])
    .record()
    .unwrap();
    // It runs once (the match is pinned by key) and answers the list of
    // rows it made, not one model.
    assert!(matches!(recorded.result, StepResult::Rows(_)));
    recorded.builder.build(&schema(), semantics()).unwrap();
    // Behind a match of every item it runs once, under `limit 1`, and
    // still answers a list: one row, or none when nothing matched.
    let every = plan(&[Thing::exact(entity("item")).step(), record])
        .record()
        .unwrap();
    assert!(matches!(every.result, StepResult::Rows(_)));
    let built = every.builder.build(&schema(), semantics()).unwrap();
    assert!(
        built
            .pipeline()
            .iter()
            .any(|stage| matches!(stage, Stage::Limit { rows: 1 })),
        "{:?}",
        built.pipeline()
    );
}

#[test]
fn an_insert_that_reads_no_matched_thing_comes_after_what_reads_them() {
    let item = Thing::exact(entity("item"));
    let (record, _) = insert(
        entity("item"),
        vec![(
            owns(entity("item"), "item-id"),
            Value::literal(text("item-9")),
        )],
        vec![],
    );
    // A later step that reads the matched item would see only one row.
    let later = plan(&[
        item.step(),
        record,
        item.set(vec![(owns(entity("item"), "stock"), long(0))]),
    ]);
    assert_eq!(refusal(&later), "query_plan_step_write_multiplies");
}

#[test]
fn sort_and_answer_fields_use_the_same_presence_rule() {
    use type_bridge_contract::query_plan::Pattern;
    let account = Thing::exact(entity("account"));
    let sorted = |step: Step, field| {
        step.sort(vec![(
            account.field(attribute(field)),
            OrderDirection::Ascending,
        )])
    };
    for field in ["score", "id"] {
        let step = sorted(account.step(), field).reduce(
            vec![],
            vec![(Reducer::Count, Some(account.field(attribute(field))))],
        );
        let plan = build(&step);
        let sort = plan
            .pipeline()
            .iter()
            .position(|s| matches!(s, Stage::Sort { .. }))
            .unwrap();
        assert_eq!(
            plan.pipeline()
                .iter()
                .filter(|s| matches!(s, Stage::Match { .. }))
                .count(),
            2
        );
        let optional_read = |stage: &Stage| matches!(stage, Stage::Match { patterns } if patterns.iter().any(|p| matches!(p, Pattern::Read(QueryPattern::Try { patterns }) if patterns.iter().any(|p| matches!(p, QueryPattern::Has { attribute_id, .. } if attribute_id == &attribute(field))))));
        assert_eq!(
            plan.pipeline()[..sort].iter().any(optional_read),
            field == "score"
        );
        assert_eq!(
            plan.pipeline()[sort + 1..].iter().any(optional_read),
            field == "score"
        );
    }
    for (thing, optional) in [
        (account.and(account.has(attribute("score"))), false),
        (account.and(account.lacks(attribute("score"))), true),
    ] {
        let length = Value::call(
            type_bridge_contract::query_plan::Builtin::Length,
            vec![thing.field(attribute("id"))],
        );
        let score = Value::arith(ArithOp::Add, thing.field(attribute("score")), length);
        let selection = build(&select(vec![Column::Value(score)]));
        let last = selection
            .pipeline()
            .iter()
            .rev()
            .find_map(|stage| match stage {
                Stage::Match { patterns } => Some(patterns),
                _ => None,
            })
            .unwrap();
        assert!(last.iter().any(|p| matches!(p, Pattern::Read(QueryPattern::Has { attribute_id, .. }) if *attribute_id == attribute("id"))));
        let QueryOutput::Rows { columns } = selection.output() else {
            panic!("selected rows")
        };
        assert_eq!(selection.output_is_optional(columns[0]), optional);
    }

    let child_score = owns(entity("child_account"), "score");
    let mut facts = schema_facts();
    facts.push(SchemaFact::Owns(OwnsFact::new(child_score.clone())));
    facts.push(key_annotation(child_score));
    let declared = declare(facts);
    let parent = Thing::subtypes(entity("account"));
    for (thing, optional) in [
        (parent.clone(), true),
        (parent.and(parent.is(entity("child_account"), false)), false),
    ] {
        let plan = select(vec![Column::Value(thing.field(attribute("score")))])
            .record()
            .unwrap()
            .builder
            .build(&declared, semantics())
            .unwrap();
        let QueryOutput::Rows { columns } = plan.output() else {
            panic!("selected rows")
        };
        assert_eq!(plan.output_is_optional(columns[0]), optional);
    }
}

#[test]
fn a_parent_binding_cannot_read_a_subtype_only_field() {
    let mut facts = schema_facts();
    facts.push(SchemaFact::Owns(OwnsFact::new(owns(
        entity("child_account"),
        "price",
    ))));
    let parent = Thing::subtypes(entity("account"));
    let declared = declare(facts);
    let refined = parent.and(parent.is(entity("child_account"), false));
    let price = refined.field(attribute("price"));
    for step in [
        parent.step().sort(vec![(
            parent.field(attribute("price")),
            OrderDirection::Ascending,
        )]),
        refined.set(vec![(field("balance"), price.clone())]),
        select(vec![Column::Model(refined), Column::Value(price)]),
    ] {
        let err = step
            .record()
            .unwrap()
            .builder
            .build(&declared, semantics())
            .unwrap_err();
        assert_eq!(err.code().as_str(), "query_plan_undeclared_owns");
    }
}

#[test]
fn computed_sort_and_reducer_inputs_keep_nullable_fields() {
    let account = Thing::exact(entity("account"));
    let score = account.field(attribute("score"));
    let sum = |step: Step| step.reduce(vec![], vec![(Reducer::Sum, Some(score.clone()))]);
    let group = |step: Step| step.reduce(vec![score.clone()], vec![(Reducer::Count, None)]);
    let sort_expr = |step: Step, value| step.sort(vec![(value, OrderDirection::Ascending)]);
    let plus = Value::arith(ArithOp::Add, score.clone(), long(1));
    let abs = Value::call(
        type_bridge_contract::query_plan::Builtin::Abs,
        vec![score.clone()],
    );
    let present = account.and(account.has(attribute("score"))).step();
    let absent = account.and(account.lacks(attribute("score"))).step();
    for step in [
        account
            .step()
            .reduce(vec![], vec![(Reducer::Sum, Some(plus.clone()))]),
        sort_expr(select(vec![Column::Value(score.clone())]), plus.clone()),
        sort_expr(account.step(), plus.clone()),
        sort_expr(account.step(), abs),
    ] {
        build(&step);
    }
    build(&sum(account.step().limit(2)));
    build(&sum(present.limit(2)));
    let grouped = build(&group(account.step()));
    assert!(
        grouped.pipeline().iter().skip(1).any(|s| matches!(s, Stage::Match { patterns } if patterns.iter().any(|p| matches!(p, type_bridge_contract::query_plan::Pattern::Read(QueryPattern::Has { attribute_id, .. }) if attribute_id == &attribute("score")))))
    );
    build(&group(present.offset(1)));
    build(&group(absent.offset(1)));
    build(&sort_expr(present, plus));
}

#[test]
fn a_reduce_can_group_by_one_multi_valued_field() {
    use type_bridge_contract::value::Cardinality;
    let mut facts = schema_facts();
    for name in ["price", "stock"] {
        facts.push(SchemaFact::Annotation(
            AnnotationFact::new(
                AnnotationFactId::new(
                    AnnotationSubjectId::Owns(owns(entity("item"), name)),
                    AnnotationKindId::Card,
                ),
                SchemaAnnotationValue::Cardinality(Cardinality::new(0, None).unwrap()),
            )
            .unwrap(),
        ));
    }
    let declared = declare(facts);
    let item = Thing::exact(entity("item"));
    let build_groups = |names: &[&str]| {
        let groups = names
            .iter()
            .map(|name| item.field(attribute(name)))
            .collect();
        item.step()
            .reduce(groups, vec![(Reducer::Count, None)])
            .record()
            .unwrap()
            .builder
            .build(&declared, semantics())
    };
    build_groups(&["price", "item-id"]).unwrap();
    let err = build_groups(&["price", "stock"]).unwrap_err();
    assert_eq!(err.code().as_str(), "non_scalar_order_field");
    assert_eq!(
        err.message(),
        "a reduce may group by one multi-valued field"
    );
}

#[test]
fn a_delete_refuses_answer_reads_and_keeps_a_window_before_it() {
    let p = Thing::exact(entity("account"));
    let score = p.field(attribute("score"));
    for step in [
        p.delete()
            .reduce(vec![], vec![(Reducer::Sum, Some(score.clone()))]),
        p.delete()
            .reduce(vec![score.clone()], vec![(Reducer::Count, None)]),
        p.delete()
            .sort(vec![(score.clone(), OrderDirection::Ascending)])
            .limit(2),
        plan(&[p.delete(), select(vec![Column::Value(score.clone())])]),
        p.delete().reduce(
            vec![],
            vec![(
                Reducer::Sum,
                Some(Thing::exact(entity("item")).field(attribute("stock"))),
            )],
        ),
    ] {
        let error = step
            .record()
            .expect_err("refused before building the native plan");
        assert_eq!(error.code().as_str(), "query_plan_step_write_value");
        assert_eq!(
            error.message(),
            "read the value in a statement before the delete, in the same transaction"
        );
    }
    build(&p.delete().count());
    build(
        &p.step()
            .sort(vec![(score, OrderDirection::Ascending)])
            .limit(2)
            .delete(&p)
            .count(),
    );
}

#[test]
fn selecting_the_deleted_model_uses_the_implicit_snapshot() {
    let item = Thing::get(
        entity("item"),
        attribute("item-id"),
        Value::literal(text("A")),
    );
    let selected = select(vec![Column::Model(item.clone())]);
    let set = item.set(vec![(owns(entity("item"), "stock"), long(7))]);
    let snapshot = |step: &Step| {
        let mut recorded = step.record().unwrap();
        let Models::Written { thing, .. } = recorded.models else {
            panic!("expected an in-place snapshot")
        };
        let plan = recorded
            .builder
            .fetch_held(thing, vec![])
            .build(&schema(), semantics());
        (recorded.result, plan)
    };
    let (implicit_result, implicit_plan) = snapshot(&item.delete());
    let (explicit_result, explicit_plan) = snapshot(&plan(&[item.delete(), selected.clone()]));
    assert_eq!(explicit_result, implicit_result);
    assert_eq!(
        explicit_plan.unwrap().canonical_bytes().unwrap(),
        implicit_plan.unwrap().canonical_bytes().unwrap()
    );
    for step in [
        plan(&[set.clone(), item.delete()]),
        plan(&[set, item.delete(), selected]),
    ] {
        assert_eq!(
            snapshot(&step).1.unwrap_err().code().as_str(),
            "query_plan_fetch_delete_prefix"
        );
    }
}

#[test]
fn a_step_sort_ends_in_the_things_iid_even_without_a_window() {
    use type_bridge_contract::query_plan::Pattern;
    let item = Thing::exact(entity("item"));
    let by_price = (item.field(attribute("price")), OrderDirection::Descending);
    for keys in [
        vec![by_price.clone()],
        vec![by_price, (item.iid(), OrderDirection::Ascending)],
    ] {
        let plan = build(&item.step().sort(keys).count());
        let [Stage::Match { patterns }, ..] = plan.pipeline() else {
            panic!("leading match")
        };
        let terms = plan
            .pipeline()
            .iter()
            .find_map(|s| match s {
                Stage::Sort { terms } => Some(terms),
                _ => None,
            })
            .unwrap();
        assert_eq!(terms.len(), 2);
        assert_eq!(terms[0].direction(), OrderDirection::Descending);
        assert_eq!(terms[1].direction(), OrderDirection::Ascending);
        assert!(patterns.iter().any(|p| matches!(p, Pattern::Let { binding, expr: Expr::Iid { .. } } if *binding == terms[1].binding())) || plan.pipeline().iter().any(|s| matches!(s, Stage::Match { patterns } if patterns.iter().any(|p| matches!(p, Pattern::Read(QueryPattern::Try { patterns }) if patterns.iter().any(|p| matches!(p,QueryPattern::Let { binding, expr: Expr::Iid { .. } } if *binding == terms[1].binding())))))));
    }
}

#[test]
fn an_unsorted_window_orders_by_iid_before_reducing() {
    use type_bridge_contract::query_plan::Pattern;
    let account = Thing::exact(entity("account"));
    for (window, groups) in [
        (account.step().limit(2), vec![]),
        (
            account.step().offset(1),
            vec![account.field(attribute("id"))],
        ),
    ] {
        let plan = build(&window.reduce(groups, vec![(Reducer::Count, None)]));
        let stages = plan.pipeline();
        let pos = stages
            .iter()
            .position(|s| matches!(s, Stage::Limit { .. } | Stage::Offset { .. }))
            .unwrap();
        let Stage::Sort { terms } = &stages[pos - 1] else {
            panic!("sort before window")
        };
        let Stage::Match { patterns } = &stages[0] else {
            panic!("leading match")
        };
        assert!(patterns.iter().any(|p| matches!(p, Pattern::Let { binding, expr: Expr::Iid {..} } if *binding == terms[0].binding())));
        assert!(
            stages[pos + 1..]
                .iter()
                .any(|s| matches!(s, Stage::Reduce { .. }))
        );
    }
}

#[test]
fn an_offset_alone_keeps_the_default_window() {
    let item = Thing::exact(entity("item"));
    let skipped = item.step().offset(5).record().unwrap();
    assert!(skipped.default_window);
}

#[test]
fn an_optional_columns_required_refinements_stay_outside_its_try() {
    let account = Thing::exact(entity("account"));
    let funded = account.and(
        account
            .field(attribute("balance"))
            .compare(ValueComparator::Greater, &long(0)),
    );
    let bought = Thing::exact(purchase_type());
    let bought = bought.and(bought.links(buyer_role(), &funded));
    let rows = select(vec![
        Column::Model(account.clone()),
        Column::Optional(bought.clone()),
    ]);
    let recorded = rows.record().unwrap();
    let built = recorded.builder.build(&schema(), semantics()).unwrap();
    let balance = patterns(&built)
        .into_iter()
        .find(|(_, pattern)| {
            matches!(pattern, QueryPattern::Has { attribute_id, .. } if attribute_id.label().as_str() == "balance")
        })
        .expect("the balance condition");
    assert_eq!(balance.0, 0, "the account's own condition is not optional");
    assert!(matches!(
        &recorded.result,
        StepResult::Rows(columns) if columns[1] == ResultColumn::Model { type_id: purchase_type(), optional: true }
    ));
    // A thing the plan also requires is required.
    let required = select(vec![
        Column::Model(bought.clone()),
        Column::Optional(bought),
    ]);
    assert!(matches!(
        &required.record().unwrap().result,
        StepResult::Rows(columns) if columns.iter().all(|column| matches!(column, ResultColumn::Model { optional: false, .. }))
    ));
}

#[test]
fn overlapping_refinements_emit_each_condition_once() {
    let item = Thing::exact(entity("item"));
    let in_stock = item.and(
        item.field(attribute("stock"))
            .compare(ValueComparator::Greater, &long(0)),
    );
    let cheap = in_stock.and(
        item.field(attribute("price"))
            .compare(ValueComparator::Less, &long(10)),
    );
    let order = |thing: &Thing| {
        vec![(
            thing.field(attribute("price")),
            type_bridge_contract::query_plan::OrderDirection::Ascending,
        )]
    };
    assert_eq!(
        bytes(&cheap.step().sort(order(&in_stock))),
        bytes(&cheap.step().sort(order(&cheap)))
    );
}

#[test]
fn a_thing_read_only_inside_not_is_matched_there() {
    // Items nobody bought.
    let item = Thing::exact(entity("item"));
    let bought = Thing::exact(purchase_type());
    let unsold = item.and(bought.links(item_role(), &item).not());
    let built = build(&unsold.step());
    let purchase = patterns(&built)
        .into_iter()
        .find(|(_, pattern)| {
            matches!(pattern, QueryPattern::Isa { type_id, .. } if *type_id == purchase_type())
        })
        .expect("the purchase is matched");
    assert_eq!(purchase.0, 1, "inside the not");
}

#[test]
fn a_value_that_reads_no_thing_is_refused() {
    let constant = select(vec![
        Column::Model(Thing::exact(entity("account"))),
        Column::Value(long(1)),
    ]);
    assert_eq!(refusal(&constant), "query_plan_step_value_unbound");
}

fn has_attribute(plan: &QueryPlan, name: &str) -> bool {
    patterns(plan).into_iter().any(|(_, pattern)| {
        matches!(pattern, QueryPattern::Has { attribute_id, .. } if attribute_id.label().as_str() == name)
    })
}

fn links_role(plan: &QueryPlan, name: &str) -> bool {
    patterns(plan)
        .into_iter()
        .any(|(_, pattern)| match pattern {
            QueryPattern::Links { players, .. } => players
                .iter()
                .any(|player| player.role().label().as_str() == name),
            _ => false,
        })
}

#[test]
fn a_refinement_reached_only_inside_not_any_or_an_optional_keeps_its_conditions() {
    let item = Thing::exact(entity("item"));
    let bought = Thing::exact(purchase_type());
    // A refinement of the item, read only inside a `not`.
    let stocked = item.and(
        item.field(attribute("stock"))
            .compare(ValueComparator::Greater, &long(5)),
    );
    let unsold = item.and(bought.links(item_role(), &stocked).not());
    assert!(
        has_attribute(&build(&unsold.step()), "stock"),
        "stock > 5 was dropped"
    );
    // ... read only inside an `any` branch.
    let cheap = item.and(
        item.field(attribute("price"))
            .compare(ValueComparator::Less, &long(3)),
    );
    let either = item.and(Condition::any(vec![
        bought.links(item_role(), &cheap),
        item.field(attribute("stock"))
            .compare(ValueComparator::Equal, &long(0)),
    ]));
    assert!(
        has_attribute(&build(&either.step()), "price"),
        "price < 3 was dropped"
    );
    // An optional column that refines a thing the plan requires.
    let account = Thing::exact(entity("account"));
    let paid = Thing::exact(purchase_type());
    let paid = paid.and(paid.links(buyer_role(), &account));
    let with_item = paid.and(paid.links(item_role(), &item));
    let rows = plan(&[
        paid.step(),
        select(vec![
            Column::Model(account.clone()),
            Column::Optional(with_item),
        ]),
    ]);
    let recorded = rows.record().unwrap();
    assert!(
        matches!(
            &recorded.result,
            StepResult::Rows(columns) if columns[1] == ResultColumn::Model { type_id: purchase_type(), optional: false }
        ),
        "{:?}",
        recorded.result
    );
    let built = recorded.builder.build(&schema(), semantics()).unwrap();
    assert!(links_role(&built, "item"), "links item was dropped");
}

fn selected(plan: &QueryPlan) -> Vec<TypeId> {
    plan.pipeline()
        .iter()
        .find_map(|stage| match stage {
            Stage::Select { bindings } => Some(bindings.clone()),
            _ => None,
        })
        .unwrap_or_default()
        .into_iter()
        .filter_map(|binding| {
            plan.binding_types(binding)
                .and_then(|types| types.iter().next().cloned())
        })
        .collect()
}

#[test]
fn a_reduce_counts_the_rows_of_the_step_it_reduces() {
    let account = Thing::exact(entity("account"));
    let paid = Thing::exact(purchase_type());
    let paid = paid.and(paid.links(buyer_role(), &account));
    // Purchases per account keep each purchase distinct.
    let per_account = paid.step().reduce(
        vec![account.field(attribute("id"))],
        vec![(Reducer::Count, None)],
    );
    assert!(selected(&build(&per_account)).contains(&purchase_type()));
    // A count and a count reduce of one step keep the same rows.
    let buyers = plan(&[paid.step(), account.step()]);
    assert_eq!(
        selected(&build(&buyers.count())),
        selected(&build(&buyers.reduce(vec![], vec![(Reducer::Count, None)])))
    );
}

#[test]
fn a_write_runs_once_per_distinct_match_of_what_it_reads() {
    // Two comparisons of one attribute would multiply the write's rows.
    let account = Thing::exact(entity("account"));
    let scored = account
        .and(
            account
                .field(attribute("score"))
                .compare(ValueComparator::Greater, &long(0)),
        )
        .and(
            account
                .field(attribute("score"))
                .compare(ValueComparator::Less, &long(10)),
        );
    let built = build(
        &scored
            .set(vec![(owns(entity("account"), "balance"), long(0))])
            .count(),
    );
    let kinds = built
        .pipeline()
        .iter()
        .map(|stage| match stage {
            Stage::Select { .. } => "select",
            Stage::Distinct => "distinct",
            Stage::Update { .. } => "update",
            _ => "other",
        })
        .collect::<Vec<_>>();
    assert_eq!(&kinds[1..4], ["select", "distinct", "update"], "{kinds:?}");
    assert_eq!(selected(&built), vec![entity("account")]);
}

#[test]
fn select_requires_at_least_one_column() {
    let item = Thing::exact(entity("item"));
    let empty = select(vec![]);
    for step in [
        plan(&[]),
        plan(&[item.delete(), plan(&[])]),
        empty.clone(),
        plan(&[item.step(), empty.clone()]),
        plan(&[
            item.set(vec![(owns(entity("item"), "stock"), long(1))]),
            empty.clone(),
        ]),
        plan(&[item.delete(), empty]),
    ] {
        let error = step.record().expect_err("empty selection");
        assert_eq!(error.code().as_str(), "query_plan_output_limit");
    }
}

#[test]
fn a_result_before_another_step_is_refused() {
    let item = Thing::exact(entity("item"));
    let account = Thing::exact(entity("account"));
    let stock = || item.field(attribute("stock"));
    for step in [
        plan(&[item.step().count(), account.step()]),
        plan(&[item.step().exists(), account.step()]),
        plan(&[
            item.step()
                .reduce(vec![], vec![(Reducer::Sum, Some(stock()))]),
            item.step(),
        ]),
        plan(&[select(vec![Column::Model(item.clone())]), account.step()]),
        item.step()
            .count()
            .set(&item, vec![(owns(entity("item"), "stock"), long(1))]),
    ] {
        assert_eq!(refusal(&step), "query_plan_step_result_early");
    }
}

#[test]
fn an_insert_of_created_players_only_answers_its_rows() {
    let (account, new_account) = insert(
        entity("account"),
        vec![(
            owns(entity("account"), "id"),
            Value::literal(text("acct-9")),
        )],
        vec![],
    );
    let (item, new_item) = insert(
        entity("item"),
        vec![(
            owns(entity("item"), "item-id"),
            Value::literal(text("item-9")),
        )],
        vec![],
    );
    let (order, _) = insert(
        purchase_type(),
        vec![(
            owns(purchase_type(), "purchase-id"),
            Value::literal(text("p-9")),
        )],
        vec![(buyer_role(), new_account), (item_role(), new_item)],
    );
    let shape = plan(&[account, item, order]).record().unwrap().result;
    assert!(matches!(shape, StepResult::Rows(_)), "{shape:?}");
}

#[test]
fn a_window_after_a_write_keeps_only_what_the_write_reads() {
    // The account's memberships only filter: a window after the write
    // orders the account's rows without bringing them back.
    let account = Thing::get(
        entity("account"),
        attribute("id"),
        Value::literal(text("a1")),
    );
    let member = Thing::exact(relation());
    let account = account.and(member.links(role(), &account));
    let windowed = account
        .set(vec![(owns(entity("account"), "score"), long(7))])
        .limit(5)
        .count();
    let built = build(&windowed);
    let memberships: Vec<_> = built
        .bindings()
        .iter()
        .map(|binding| binding.id())
        .filter(|id| {
            built
                .binding_types(*id)
                .is_some_and(|types| types.contains(&relation()))
        })
        .collect();
    let leaked: Vec<_> = built
        .pipeline()
        .iter()
        .flat_map(|stage| match stage {
            Stage::Match { patterns } => patterns.clone(),
            _ => vec![],
        })
        .filter_map(|pattern| match pattern {
            type_bridge_contract::query_plan::Pattern::Let {
                binding,
                expr: Expr::Iid { binding: of },
            } if memberships.contains(&of) => Some(binding),
            _ => None,
        })
        .collect();
    let select = built
        .pipeline()
        .iter()
        .find_map(|stage| match stage {
            Stage::Select { bindings } => Some(bindings.clone()),
            _ => None,
        })
        .expect("the write's select");
    assert!(
        leaked.iter().all(|binding| !select.contains(binding)),
        "a membership's IID reached the write's select: {:?}",
        built.pipeline()
    );
}

/// Each account with the purchases it made.
fn account_purchases() -> (Thing, Thing) {
    let account = Thing::exact(entity("account"));
    let purchase = Thing::exact(purchase_type());
    let purchase = purchase.and(purchase.links(buyer_role(), &account));
    (account, purchase)
}

fn stage_bindings(stage: &Stage) -> Vec<type_bridge_contract::migration_assertion::BindingId> {
    match stage {
        Stage::Select { bindings } => bindings.clone(),
        _ => vec![],
    }
}

#[test]
fn a_collected_column_is_matched_after_the_window_of_its_rows() {
    let (account, purchase) = account_purchases();
    let read = select(vec![Column::Model(account), Column::Collect(purchase)]).limit(2);
    let recorded = read.record().unwrap();
    assert!(
        matches!(&recorded.result, StepResult::Rows(columns) if matches!(
            columns.as_slice(),
            [ResultColumn::Model { .. }, ResultColumn::Collect { type_id }] if type_id == &purchase_type()
        )),
        "{:?}",
        recorded.result
    );
    assert_eq!(recorded.models, Models::Columns);
    let built = recorded.builder.build(&schema(), semantics()).unwrap();
    let pipeline = built.pipeline();
    let purchases: Vec<_> = built
        .bindings()
        .iter()
        .map(|binding| binding.id())
        .filter(|id| {
            built
                .binding_types(*id)
                .is_some_and(|types| types.contains(&purchase_type()))
        })
        .collect();
    let limit = pipeline
        .iter()
        .position(|stage| matches!(stage, Stage::Limit { rows: 2 }))
        .expect("the window's limit");
    // The window selects no purchase, so its limit counts accounts.
    assert!(
        pipeline[..limit].iter().all(|stage| stage_bindings(stage)
            .iter()
            .all(|binding| !purchases.contains(binding))),
        "{pipeline:?}"
    );
    let Stage::Match { patterns } = &pipeline[0] else {
        panic!("{pipeline:?}")
    };
    assert!(
        !format!("{patterns:?}").contains("purchase"),
        "{pipeline:?}"
    );
    // The purchases are matched after the window, each row keeping its
    // account when it has none.
    let Stage::Match { patterns } = &pipeline[limit + 1] else {
        panic!("{pipeline:?}")
    };
    assert!(
        matches!(
            patterns.as_slice(),
            [type_bridge_contract::query_plan::Pattern::Read(
                QueryPattern::Try { .. }
            )]
        ),
        "{patterns:?}"
    );
    assert!(matches!(
        &pipeline[limit + 2..],
        [Stage::Select { .. }, Stage::Distinct]
    ));
    let QueryOutput::Rows { columns } = built.output() else {
        panic!()
    };
    assert_eq!(columns.len(), 2);
    assert!(purchases.contains(&columns[1]));
}

#[test]
fn a_collected_columns_conditions_travel_as_parameters() {
    let (account, purchase) = account_purchases();
    let purchase = purchase.and(
        purchase
            .field(attribute("purchase-id"))
            .compare(ValueComparator::NotEqual, &Value::literal(text("p-0"))),
    );
    let built = build(&select(vec![
        Column::Model(account),
        Column::Collect(purchase),
    ]));
    assert!(
        !format!("{:?}", built.pipeline()).contains("p-0"),
        "{:?}",
        built.pipeline()
    );
    assert!(
        built
            .inputs()
            .iter()
            .any(|input| input.public_name().as_str() == "purchase_id")
    );
}

#[test]
fn a_collected_thing_is_read_only_by_its_column() {
    let (account, purchase) = account_purchases();
    // Also a column of its own.
    let twice = select(vec![
        Column::Model(account.clone()),
        Column::Model(purchase.clone()),
        Column::Collect(purchase.clone()),
    ]);
    assert_eq!(refusal(&twice), "query_plan_step_collect_scope");
    // Joined to a thing the window drops.
    let item = Thing::exact(entity("item"));
    let bought = Thing::exact(purchase_type());
    let bought = bought.and(bought.links(item_role(), &item));
    let account = account.and(bought.links(buyer_role(), &account));
    let other = Thing::exact(purchase_type());
    let other = other.and(other.links(item_role(), &item));
    let dropped = select(vec![Column::Model(account.clone()), Column::Collect(other)]);
    assert_eq!(refusal(&dropped), "query_plan_step_collect_scope");
    // In a plan that writes.
    let written = plan(&[
        account.set(vec![(owns(entity("account"), "balance"), long(0))]),
        select(vec![Column::Model(account), Column::Collect(purchase)]),
    ]);
    assert_eq!(refusal(&written), "query_plan_step_collect_write");
}

#[test]
fn a_collected_columns_literal_is_a_parameter_the_window_keeps() {
    // The members' later match compares to a parameter: the window's
    // `select` keeps it through a `let`, as TypeDB drops inputs there.
    let (account, purchase) = account_purchases();
    let purchase = purchase.and(
        purchase
            .field(attribute("purchase-id"))
            .compare(ValueComparator::NotEqual, &Value::literal(text("p-0"))),
    );
    let built = build(&select(vec![
        Column::Model(account),
        Column::Collect(purchase),
    ]));
    let pipeline = built.pipeline();
    let later = pipeline
        .iter()
        .skip(1)
        .position(|stage| matches!(stage, Stage::Match { .. }))
        .map(|offset| offset + 1)
        .expect("the members' match");
    let Stage::Match { patterns } = &pipeline[later] else {
        unreachable!()
    };
    let text = format!("{patterns:?}");
    assert!(!text.contains("Input"), "{text}");
    let forwarded = built
        .bindings()
        .iter()
        .find(|binding| binding.variable().as_str().ends_with("_given"))
        .map(|binding| binding.id())
        .expect("the forwarded parameter");
    assert!(text.contains(&format!("{forwarded:?}")), "{text}");
    assert!(
        pipeline[..later]
            .iter()
            .any(|stage| stage_bindings(stage).contains(&forwarded)),
        "{pipeline:?}"
    );
    assert!(
        built
            .inputs()
            .iter()
            .any(|input| input.public_name().as_str() == "purchase_id")
    );
}

#[test]
fn two_collected_columns_join_the_rows_own_thing() {
    // Both members' `try` blocks read the window's account: each joins
    // the row, neither owns it.
    let (account, purchase) = account_purchases();
    let other = Thing::exact(purchase_type());
    let other = other.and(other.links(buyer_role(), &account));
    let built = build(&select(vec![
        Column::Model(account),
        Column::Collect(purchase),
        Column::Collect(other),
    ]));
    let QueryOutput::Rows { columns } = built.output() else {
        panic!()
    };
    assert_eq!(columns.len(), 3);
    // One thing collected twice is read by two columns.
    let (account, purchase) = account_purchases();
    let twice = select(vec![
        Column::Model(account),
        Column::Collect(purchase.clone()),
        Column::Collect(purchase),
    ]);
    assert_eq!(refusal(&twice), "query_plan_step_collect_scope");
}

#[test]
fn a_select_requires_a_thing_outside_its_optional_and_collected_columns() {
    let p = Thing::exact(entity("account"));
    let other = Thing::exact(entity("item"));
    let opt = Column::Optional(p.clone());
    let score = Column::Value(p.field(attribute("score")));
    let collect = Column::Collect(other.clone());
    let top = Column::Value(Value::function(
        type_bridge_contract::id::FunctionId::new("top-score").unwrap(),
        vec![],
    ));
    for columns in [
        vec![opt.clone()],
        vec![opt.clone(), collect.clone()],
        vec![opt.clone(), score.clone()],
        vec![score, opt.clone()],
        vec![opt.clone(), Column::Optional(other)],
        vec![collect, top.clone()],
        vec![opt.clone(), top.clone()],
        vec![top],
        vec![Column::Value(long(1))],
    ] {
        assert_eq!(refusal(&select(columns)), "query_plan_step_required_thing");
    }
    build(&plan(&[p.step(), select(vec![opt.clone()])]));
    let pin = Thing::get(
        entity("account"),
        attribute("id"),
        Value::literal(text("A")),
    );
    let field = Column::Value(pin.field(attribute("score")));
    build(&select(vec![field.clone()]));
    build(&select(vec![opt, field]));
}

#[test]
fn an_optional_model_orders_by_its_optional_iid_and_keeps_its_window() {
    // Selected or sorted, the purchase's field is read where the purchase
    // is matched, so the purchase stays optional and the value is absent
    // with it, or without it.
    let (account, purchase) = account_purchases();
    let id = purchase.field(attribute("purchase-id"));
    let optional_only = select(vec![Column::Optional(purchase.clone())])
        .sort(vec![(id.clone(), OrderDirection::Ascending)]);
    // The account mentioned only inside the optional purchase is matched inside its try.
    assert_eq!(refusal(&optional_only), "query_plan_step_required_thing");
    let read = select(vec![
        Column::Model(account.clone()),
        Column::Optional(purchase.clone()),
        Column::Value(id.clone()),
    ])
    .sort(vec![(
        id,
        type_bridge_contract::query_plan::OrderDirection::Ascending,
    )]);
    for window in [read.limit(1), read.first(), read.one()] {
        build(&window);
    }
    let recorded = read.record().unwrap();
    let built = recorded.builder.build(&schema(), semantics()).unwrap();
    let QueryOutput::Rows { columns } = built.output() else {
        panic!("selected rows")
    };
    assert!(!built.output_is_optional(columns[0]));
    assert!(built.output_is_optional(columns[1]));
    assert!(built.output_is_optional(columns[2]));
    let Some(Stage::Match { patterns }) = built.pipeline().first() else {
        panic!("a leading match");
    };
    let tried: Vec<_> = patterns
        .iter()
        .filter_map(|pattern| match pattern {
            type_bridge_contract::query_plan::Pattern::Read(QueryPattern::Try { patterns }) => {
                Some(patterns)
            }
            _ => None,
        })
        .collect();
    let [tried] = tried.as_slice() else {
        panic!("one try: {patterns:#?}");
    };
    assert!(tried.iter().any(|pattern| matches!(
        pattern,
        QueryPattern::Let {
            expr: Expr::Iid { .. },
            ..
        }
    )));
    let other = Thing::exact(purchase_type());
    let other = other.and(other.links(buyer_role(), &account));
    let both = select(vec![
        Column::Model(account),
        Column::Optional(purchase.clone()),
        Column::Optional(other.clone()),
        Column::Value(Value::arith(
            ArithOp::Add,
            purchase.field(attribute("price")),
            other.field(attribute("price")),
        )),
    ]);
    let mut facts = schema_facts();
    facts.push(SchemaFact::Owns(OwnsFact::new(owns(
        purchase_type(),
        "price",
    ))));
    both.record()
        .unwrap()
        .builder
        .build(&declare(facts), semantics())
        .unwrap();
}

#[test]
fn a_write_selecting_its_models_answers_them_as_rows() {
    let (item, buyer) = purchase_things();
    let mut steps = purchase_steps_of(item.clone(), buyer.clone());
    steps.push(select(vec![
        Column::Model(item.clone()),
        Column::Model(buyer.clone()),
    ]));
    let recorded = plan(&steps).record().unwrap();
    assert_eq!(recorded.models, Models::Columns);
    let built = recorded.builder.build(&schema(), semantics()).unwrap();
    assert_eq!(
        built.operation(),
        Operation::Write {
            returns: WriteReturns::Rows
        }
    );
    // One model is fetched in place, as the write's own answer is.
    let mut one = purchase_steps_of(item.clone(), buyer.clone());
    one.push(select(vec![Column::Model(item.clone())]));
    assert!(matches!(
        plan(&one).record().unwrap().models,
        Models::Written { .. }
    ));
    // Several are read back after the write: none may be one it deleted.
    let deleted = plan(&[
        item.delete(),
        buyer.set(vec![(owns(entity("account"), "balance"), long(0))]),
        select(vec![Column::Model(item), Column::Model(buyer)]),
    ]);
    assert_eq!(refusal(&deleted), "query_plan_step_write_value");
}

#[test]
fn unset_removes_fields_and_keeps_the_thing() {
    use type_bridge_contract::query_plan::DeleteItem;
    let (item, _) = purchase_things();
    let price = owns(entity("item"), "price");
    let cleared = item.unset(vec![price.clone()]);
    let recorded = cleared.record().unwrap();
    assert!(matches!(recorded.models, Models::Written { .. }));
    let built = recorded.builder.build(&schema(), semantics()).unwrap();
    let deletes: Vec<&DeleteItem> = built
        .pipeline()
        .iter()
        .filter_map(|stage| match stage {
            Stage::Delete { items } => Some(items),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        matches!(deletes.as_slice(), [DeleteItem::Has { field, .. }] if *field == price),
        "{:#?}",
        built.pipeline()
    );
    // set(stock=3, price=None) records the set and then the clear.
    let set = item.set(vec![(owns(entity("item"), "stock"), long(3))]);
    build(&set.unset(&item, vec![price.clone()]));
    build(&plan(&[set, item.unset(vec![price])]));
}

#[test]
fn a_clear_cannot_erase_a_set_on_the_same_field() {
    let get = |ty, key| Thing::get(entity(ty), attribute("id"), Value::literal(text(key)));
    let a = get("account", "A");
    let set = a.set(vec![(field("score"), long(1))]);
    let clear = |owner: &Thing| owner.unset(vec![owns(owner.type_id().clone(), "score")]);
    for conflict in [
        set.unset(&a, vec![field("score")]),
        plan(&[set.clone(), clear(&a)]),
        plan(&[set.clone(), clear(&get("child_account", "A"))]),
    ] {
        assert_eq!(refusal(&conflict), "query_plan_step_write_multiplies");
    }
    build(&plan(&[set, clear(&get("account", "B"))]));
}

#[test]
fn an_iid_equal_to_a_literal_is_the_things_iid_pattern() {
    use type_bridge_contract::query_plan::Pattern;
    let iid =
        |text: &str| Value::literal(CanonicalValue::String(CanonicalString::new(text).unwrap()));
    let account = Thing::exact(entity("account"));
    let pinned = account.and(
        account
            .iid()
            .compare(ValueComparator::Equal, &iid("0x1e00000000000000000000")),
    );
    let built = build(&select(vec![Column::Model(pinned)]));
    let Some(Stage::Match { patterns }) = built.pipeline().first() else {
        panic!("a leading match");
    };
    assert!(
        patterns
            .iter()
            .any(|pattern| matches!(pattern, Pattern::Iid { iid, .. } if iid == "0x1e00000000000000000000")),
        "{patterns:#?}"
    );
    let compares = |patterns: &[Pattern]| {
        patterns
            .iter()
            .filter(|pattern| matches!(pattern, Pattern::Read(QueryPattern::Value { .. })))
            .count()
    };
    assert_eq!(
        compares(patterns),
        0,
        "a lookup compares no iid() value: {patterns:#?}"
    );
    // Another comparison keeps comparing the iid() value.
    let other = account.and(
        account
            .iid()
            .compare(ValueComparator::NotEqual, &iid("0x1e00000000000000000000")),
    );
    let built = build(&select(vec![Column::Model(other)]));
    let Some(Stage::Match { patterns }) = built.pipeline().first() else {
        panic!("a leading match");
    };
    assert_eq!(compares(patterns), 1, "{patterns:#?}");
    // Only an IID as the provider writes it is a lookup: upper case or a
    // short IID is refused too.
    for text in ["0x1E00000000000000000000", "0x1"] {
        let other = account.and(account.iid().compare(ValueComparator::Equal, &iid(text)));
        assert_eq!(
            refusal(&select(vec![Column::Model(other)])),
            "query_plan_invalid_iid",
            "{text}"
        );
    }
    // Text that is not an IID is refused as the IID pattern refuses it.
    let bad = account.and(
        account
            .iid()
            .compare(ValueComparator::Equal, &iid("not-an-iid")),
    );
    assert_eq!(
        refusal(&select(vec![Column::Model(bad)])),
        "query_plan_invalid_iid"
    );
}

#[test]
fn a_thing_is_a_value_only_as_a_schema_functions_argument() {
    let account = Thing::exact(entity("account"));
    // Its operand is the thing's binding; the function must be declared.
    let call = Value::function(
        type_bridge_contract::id::FunctionId::new("rank").unwrap(),
        vec![Value::thing(&account)],
    );
    let set = account.set(vec![(owns(entity("account"), "balance"), long(7))]);
    for writing in [
        set.sort(vec![(call.clone(), OrderDirection::Ascending)]),
        set.reduce(vec![], vec![(Reducer::Sum, Some(call.clone()))]),
        plan(&[set, select(vec![Column::Value(call.clone())])]),
    ] {
        assert_eq!(refusal(&writing), "query_plan_step_write_multiplies");
    }
    assert_eq!(
        refusal(&select(vec![
            Column::Model(account.clone()),
            Column::Value(call)
        ])),
        "query_plan_unknown_function"
    );
    // Anywhere else it is refused.
    assert_eq!(
        refusal(&select(vec![Column::Value(Value::thing(&account))])),
        "query_plan_step_thing_value"
    );
    let compared = account.and(Value::thing(&account).compare(ValueComparator::Equal, &long(1)));
    assert_eq!(
        refusal(&select(vec![Column::Model(compared)])),
        "query_plan_step_thing_value"
    );
}

#[test]
fn rows_of_literals_are_a_statement_of_their_own() {
    use type_bridge_contract::query_steps::{insert_many, put_many};
    let row = |id: &str| vec![(owns(entity("item"), "item-id"), Value::literal(text(id)))];
    let rows = insert_many(entity("item"), vec![row("item-1"), row("item-2")]);
    let recorded = rows.record().unwrap();
    assert!(matches!(recorded.models, Models::Rows { .. }));
    assert_eq!(
        recorded.result,
        StepResult::Rows(vec![ResultColumn::Model {
            type_id: entity("item"),
            optional: false
        }])
    );
    assert!(matches!(
        put_many(entity("item"), vec![row("item-1")])
            .record()
            .unwrap()
            .models,
        Models::Rows { .. }
    ));
    // Joined with another step, narrowed or counted, it is refused.
    let (item, _) = purchase_things();
    for joined in [
        plan(&[
            rows.clone(),
            item.set(vec![(owns(entity("item"), "stock"), long(1))]),
        ]),
        rows.first(),
        rows.count(),
    ] {
        assert_eq!(refusal(&joined), "query_plan_step_rows_alone");
    }
    // A field that is not a literal is refused.
    let read = insert_many(
        entity("item"),
        vec![vec![(
            owns(entity("item"), "stock"),
            item.field(attribute("stock")),
        )]],
    );
    assert_eq!(refusal(&read), "query_plan_step_rows_literal");
}

#[test]
fn a_write_answers_only_the_things_it_writes_reads_or_creates() {
    // Another purchase of the buyer would make the insert run once per
    // purchase the buyer already has.
    let (item, buyer) = purchase_things();
    let (order, created) = insert(
        purchase_type(),
        vec![(
            owns(purchase_type(), "purchase-id"),
            Value::literal(text("purchase-8")),
        )],
        vec![(buyer_role(), buyer.clone()), (item_role(), item.clone())],
    );
    let other = Thing::exact(purchase_type());
    let other = other.and(other.links(buyer_role(), &buyer));
    for selected in [
        vec![
            Column::Model(created.clone()),
            Column::Optional(other.clone()),
        ],
        vec![Column::Model(created.clone()), Column::Model(other.clone())],
    ] {
        assert_eq!(
            refusal(&plan(&[order.clone(), select(selected)])),
            "plan_returning_models_after_write"
        );
    }
    // One model is fetched in place: the same refusal.
    let restock = item.set(vec![(owns(entity("item"), "stock"), long(1))]);
    assert_eq!(
        refusal(&plan(&[restock, select(vec![Column::Model(other)])])),
        "plan_returning_models_after_write"
    );
    // What the insert creates and reads it answers.
    let both = plan(&[
        order,
        select(vec![Column::Model(created), Column::Model(buyer)]),
    ]);
    assert_eq!(both.record().unwrap().models, Models::Columns);
}

#[test]
fn a_later_stage_cannot_read_stock_written_by_an_earlier_stage() {
    let item = Thing::exact(entity("item"));
    let stock = owns(entity("item"), "stock");
    let restock = item.set(vec![(stock.clone(), long(70))]);
    let increment = Value::arith(ArithOp::Add, item.field(attribute("stock")), long(1));
    let later = item.set(vec![(stock, increment)]);
    assert_eq!(
        refusal(&plan(&[restock, later])),
        "query_plan_step_write_value"
    );
}

#[test]
fn a_condition_first_mentioned_after_a_write_cannot_read_the_written_field() {
    let get = |ty, key| Thing::get(entity(ty), attribute("id"), Value::literal(text(key)));
    let a = get("account", "A");
    let set_score = |t: &Thing| t.set(vec![(field("score"), long(10))]);
    let set_balance = |t: &Thing| t.set(vec![(field("balance"), long(8))]);
    let test_score = |t: &Thing| {
        t.field(attribute("score"))
            .compare(ValueComparator::Greater, &long(5))
    };
    let score_condition = test_score(&a);
    let high = a.and(score_condition.clone());
    let child = get("child_account", "A");

    for statement in [
        plan(&[set_score(&a), set_balance(&high)]),
        plan(&[set_score(&a), high.step()]),
        plan(&[set_score(&a), high.step(), set_balance(&a)]),
        plan(&[
            a.unset(vec![field("score")]),
            a.and(a.lacks(attribute("score"))).step(),
        ]),
        plan(&[
            set_score(&a),
            a.and(Condition::any(vec![
                a.has(attribute("balance")),
                test_score(&a).not(),
            ]))
            .step(),
        ]),
        plan(&[set_score(&child), set_balance(&high)]),
    ] {
        assert_eq!(refusal(&statement.count()), "query_plan_step_write_value");
    }

    let b = get("account", "B");
    let solvent = a.and(a.has(attribute("balance")));
    build(&plan(&[set_score(&a), set_balance(&solvent)]).count());
    build(&plan(&[set_score(&a), set_balance(&b.and(test_score(&b)))]).count());
    // The original score condition still belongs to the first step.
    build(
        &plan(&[
            a.and(Condition::all(vec![score_condition])).step(),
            set_score(&a),
            set_balance(&high.and(a.has(attribute("balance")))),
        ])
        .count(),
    );
}

#[test]
fn a_function_condition_is_checked_where_it_first_filters_the_rows() {
    use type_bridge_contract::id::{FunctionId, Label};
    use type_bridge_contract::schema::{
        FunctionBody, FunctionFact, FunctionParameter, FunctionReturnElement, FunctionReturnMode,
        FunctionSignature, TypeReference,
    };
    use type_bridge_contract::value::ValueTypeTag;

    let rank = FunctionId::new("rank").unwrap();
    let mut facts = schema_facts();
    facts.push(SchemaFact::Function(FunctionFact::new(
        rank.clone(),
        FunctionSignature::new(
            vec![FunctionParameter::new(
                Label::new("a").unwrap(),
                TypeReference::Schema(Label::new("account").unwrap()),
            )],
            FunctionReturnMode::scalar(FunctionReturnElement::new(
                TypeReference::Value(ValueTypeTag::Long),
                false,
            )),
        )
        .unwrap(),
        FunctionBody::new("match $a has score $s; return first $s;").unwrap(),
    )));
    let schema = declare(facts);
    let a = Thing::exact(entity("account"));
    let set = a.set(vec![(field("score"), long(10))]);
    let rank = Value::function(rank, vec![Value::thing(&a)]);
    let high =
        Value::arith(ArithOp::Add, rank, long(1)).compare(ValueComparator::Greater, &long(5));
    let build = |steps: &[Step]| {
        plan(steps)
            .count()
            .record()?
            .builder
            .build(&schema, semantics())
    };
    for condition in [
        high.clone(),
        Condition::any(vec![a.has(attribute("balance")), high.clone()]),
        high.not(),
        Condition::any(vec![a.has(attribute("balance")), high.not()]),
    ] {
        let error = build(&[set.clone(), a.and(condition).step()]).unwrap_err();
        assert_eq!(error.code().as_str(), "query_plan_step_write_multiplies");
    }
    let filtered = a.and(high.clone());
    build(&[filtered.step(), set.clone(), filtered.step()]).unwrap();
    // Negating a previous comparison introduces a new condition.
    let error = build(&[filtered.step(), set, a.and(high.not()).step()]).unwrap_err();
    assert_eq!(error.code().as_str(), "query_plan_step_write_multiplies");
}

#[test]
fn write_inputs_require_present_fields_in_the_leading_match() {
    let a = Thing::exact(entity("account"));
    let score = attribute("score");
    let set_balance = |t: &Thing| t.set(vec![(field("balance"), long(1))]);
    let increment = |t: &Thing| {
        t.set(vec![(
            field("score"),
            Value::arith(ArithOp::Add, t.field(score.clone()), long(1)),
        )])
    };
    let has = a.has(score.clone());
    let key_length = Value::call(
        type_bridge_contract::query_plan::Builtin::Length,
        vec![a.field(attribute("id"))],
    );
    build(&plan(&[set_balance(&a), a.set(vec![(field("score"), key_length)])]).count());
    let window = a
        .step()
        .sort(vec![(a.field(attribute("id")), OrderDirection::Ascending)])
        .limit(1);
    for (source, guarded) in [(&a, false), (&a.and(has.clone()), true)] {
        let value = source.field(score.clone());
        let note = vec![(owns(entity("item"), "stock"), value)];
        let add = insert(entity("item"), note.clone(), vec![]).0;
        let put = type_bridge_contract::query_steps::put(entity("item"), note, vec![]).0;
        // A put must be the only write, even when its input is present.
        assert_eq!(
            refusal(&plan(&[set_balance(&a), put.clone()]).count()),
            "query_plan_step_write_multiplies"
        );
        for write in [
            increment(source),
            add.clone(),
            put.clone(),
            plan(&[set_balance(&a), add.clone()]),
            plan(&[window.clone(), increment(source)]),
            plan(&[window.clone(), add]),
            plan(&[window.clone(), put]),
        ] {
            let built = write
                .count()
                .record()
                .unwrap()
                .builder
                .build(&schema(), semantics());
            if !guarded {
                let err = built.unwrap_err();
                assert_eq!(err.code().as_str(), "query_plan_expression_optional_input");
                assert!(err.message().contains("account.score"));
                assert!(err.message().contains("has(score)"));
            } else {
                built.unwrap();
            }
        }
    }
    for condition in [
        has.clone(),
        a.field(score.clone())
            .compare(ValueComparator::Greater, &long(0)),
    ] {
        build(&plan(&[set_balance(&a.and(condition.clone())), increment(&a)]).count());
        build(&plan(&[set_balance(&a), increment(&a.and(condition))]).count());
    }
    build(
        &plan(&[
            a.set(vec![(field("balance"), a.field(score.clone()))]),
            set_balance(&a.and(has.clone())),
        ])
        .count(),
    );
    for statement in [
        plan(&[set_balance(&a), increment(&a)]),
        plan(&[increment(&a), set_balance(&a)]),
        plan(&[set_balance(&a.and(a.lacks(score.clone()))), increment(&a)]),
        plan(&[set_balance(&a.and(has.not())), increment(&a)]),
        plan(&[
            set_balance(&a.and(Condition::any(vec![has, a.has(attribute("balance"))]))),
            increment(&a),
        ]),
    ] {
        assert_eq!(
            refusal(&statement.count()),
            "query_plan_expression_optional_input"
        );
    }
}

#[test]
fn a_transfer_requires_provably_different_accounts() {
    let account = |value| Thing::get(entity("account"), attribute("id"), value);
    let transfer = |a: Thing, b: Thing| {
        let change = |t: &Thing, op| {
            t.set(vec![(
                field("balance"),
                Value::arith(op, t.field(attribute("balance")), long(1)),
            )])
        };
        plan(&[
            change(&a.and(a.has(attribute("balance"))), ArithOp::Sub),
            change(&b.and(b.has(attribute("balance"))), ArithOp::Add),
        ])
        .count()
    };
    let a = account(Value::literal(text("A")));
    let b = account(Value::literal(text("B")));
    let copy_balance = |t: &Thing| t.set(vec![(field("balance"), t.field(attribute("balance")))]);
    assert_eq!(
        refusal(&plan(&[copy_balance(&a), copy_balance(&b)])),
        "query_plan_expression_optional_input"
    );
    build(&transfer(a.clone(), b));
    assert_eq!(
        refusal(&transfer(a, account(Value::literal(text("A"))))),
        "query_plan_step_write_value"
    );

    // Two keys supplied by the match can identify the same account.
    let source = Thing::exact(entity("item")).field(attribute("item-id"));
    let destination = Thing::exact(entity("doctor")).field(attribute("name"));
    assert_eq!(
        refusal(&transfer(account(source), account(destination))),
        "query_plan_step_write_value"
    );
    let iid = |value| {
        let a = Thing::exact(entity("account"));
        a.and(
            a.iid()
                .compare(ValueComparator::Equal, &Value::literal(text(value))),
        )
    };
    let first = "0x1e00000000000000000001";
    assert_eq!(
        refusal(&transfer(iid(first), iid(first))),
        "query_plan_step_write_value"
    );
    assert_eq!(
        refusal(&transfer(iid(first), account(Value::literal(text("B"))))),
        "query_plan_step_write_value"
    );
    let a = iid(first);
    let b = iid("0x1e00000000000000000002");
    build(&plan(&[cross(&a, &b), transfer(a, b)]));
}

#[test]
fn a_later_write_or_reduction_cannot_read_a_possibly_updated_field() {
    let get = |ty, key| Thing::get(entity(ty), attribute("id"), Value::literal(text(key)));
    let all = Thing::subtypes(entity("account"));
    let a = get("account", "A");
    let b = get("account", "B");
    let child = get("child_account", "A");
    let set = |owner: &Thing| owner.set(vec![(field("balance"), long(10))]);
    let copy = |target: &Thing, reader: &Thing| {
        target.set(vec![(field("score"), reader.field(attribute("balance")))])
    };
    for statement in [
        plan(&[set(&all), copy(&a, &a)]),
        plan(&[set(&all), copy(&a, &a), copy(&b, &b)]),
        plan(&[set(&all), copy(&child, &child)]),
        plan(&[set(&all), copy(&child, &get("child_account", "A"))]),
        plan(&[set(&child), copy(&a, &a)]),
        set(&all).reduce(
            vec![],
            vec![(Reducer::Sum, Some(a.field(attribute("balance"))))],
        ),
        all.unset(vec![field("balance")]).reduce(
            vec![],
            vec![(Reducer::Sum, Some(a.field(attribute("balance"))))],
        ),
    ] {
        assert_eq!(refusal(&statement), "query_plan_step_write_value");
    }
    assert_eq!(
        refusal(&plan(&[all.unset(vec![field("balance")]), copy(&a, &a)])),
        "query_plan_step_write_multiplies"
    );
    build(&plan(&[
        set(&a.and(a.has(attribute("score")))),
        a.set(vec![(field("score"), a.field(attribute("score")))]),
    ]));
}

fn key_annotation(field: OwnsFactId) -> SchemaFact {
    SchemaFact::Annotation(
        AnnotationFact::new(
            AnnotationFactId::new(AnnotationSubjectId::Owns(field), AnnotationKindId::Key),
            SchemaAnnotationValue::Presence,
        )
        .unwrap(),
    )
}

#[test]
fn distinct_key_literals_must_share_the_key_and_value_type() {
    let mut facts = schema_facts();
    facts.push(key_annotation(field("score")));
    let schema = declare(facts);
    let get = |key, v| Thing::get(entity("account"), attribute(key), v);
    let score = get("score", long(1));
    let decimal = |n| {
        Value::literal(CanonicalValue::Decimal(
            type_bridge_contract::value::DecimalValue::new(n).unwrap(),
        ))
    };
    let copy = |b: Thing| {
        plan(&[
            score.set(vec![(field("balance"), long(1))]),
            b.and(b.has(attribute("balance")))
                .set(vec![(field("balance"), b.field(attribute("balance")))]),
        ])
        .count()
        .record()
        .and_then(|r| r.builder.build(&schema, semantics()))
    };
    for b in [
        get("score", decimal("1.0")),
        get("score", decimal("2.0")),
        get("id", Value::literal(text("B"))),
    ] {
        assert_eq!(
            copy(b).unwrap_err().code().as_str(),
            "query_plan_step_write_value"
        );
    }
    copy(get("score", long(2))).unwrap();
}

#[test]
fn the_same_key_literal_on_unrelated_owner_types_allows_a_later_read() {
    let id = owns(entity("other"), "id");
    let balance = owns(entity("other"), "balance");
    let mut facts = schema_facts();
    facts.extend([
        SchemaFact::Owns(OwnsFact::new(id.clone())),
        key_annotation(id),
        SchemaFact::Owns(OwnsFact::new(balance.clone())),
    ]);
    let get = |ty| Thing::get(entity(ty), attribute("id"), Value::literal(text("A")));
    let account = get("account");
    let other = get("other");
    let schema = declare(facts);
    let write = account.set(vec![(field("balance"), long(10))]);
    for next in [
        other
            .and(other.has(attribute("balance")))
            .set(vec![(balance.clone(), other.field(attribute("balance")))]),
        other
            .and(other.has(attribute("balance")))
            .set(vec![(balance, long(2))]),
    ] {
        plan(&[write.clone(), next])
            .count()
            .record()
            .unwrap()
            .builder
            .build(&schema, semantics())
            .unwrap();
    }
}

#[test]
fn a_write_answers_read_back_models_and_no_value() {
    // The item's model is read back after the write; its stock as a value
    // would be the one read before it.
    let (item, buyer) = purchase_things();
    let mut steps = purchase_steps_of(item.clone(), buyer.clone());
    steps.push(select(vec![
        Column::Model(item.clone()),
        Column::Value(item.field(attribute("stock"))),
    ]));
    assert_eq!(refusal(&plan(&steps)), "query_plan_step_write_value");
    let restock = item.set(vec![(owns(entity("item"), "stock"), long(1))]);
    assert_eq!(
        refusal(&plan(&[
            restock,
            select(vec![Column::Value(item.field(attribute("stock")))])
        ])),
        "query_plan_step_write_value"
    );
}

#[test]
fn a_writing_statement_sorts_groups_and_counts_only_what_it_writes_or_reads() {
    // The buyer's other purchases would make each write run once per
    // purchase.
    let buyer = Thing::exact(entity("account"));
    let item = Thing::exact(entity("item"));
    let other = Thing::exact(purchase_type());
    let other = other.and(other.links(buyer_role(), &buyer));
    let (order, created) = insert(
        purchase_type(),
        vec![],
        vec![(buyer_role(), buyer.clone()), (item_role(), item.clone())],
    );
    let other_id = other.field(attribute("purchase-id"));
    let restock = item.set(vec![(owns(entity("item"), "stock"), long(1))]);
    for statement in [
        plan(&[
            order.clone(),
            select(vec![Column::Model(created.clone())])
                .sort(vec![(other_id.clone(), OrderDirection::Ascending)]),
        ]),
        restock.sort(vec![(other_id.clone(), OrderDirection::Ascending)]),
        restock.reduce(vec![other_id.clone()], vec![(Reducer::Count, None)]),
        plan(&[restock.clone(), cross(&buyer, &item).count()]),
    ] {
        assert_eq!(refusal(&statement), "query_plan_step_write_multiplies");
    }
    // What the write reads orders it.
    build(&restock.sort(vec![(
        item.field(attribute("price")),
        OrderDirection::Ascending,
    )]));
    build(&plan(&[
        order,
        select(vec![Column::Model(created)]).sort(vec![(
            buyer.field(attribute("balance")),
            OrderDirection::Ascending,
        )]),
    ]));
}

#[test]
fn every_write_step_reads_each_matched_thing_another_reads() {
    // The restock reads only items and the insert only accounts: one
    // combined tuple per item and account would restock each item once per
    // account and give each account one purchase per item.
    let account = Thing::exact(entity("account"));
    let item = Thing::exact(entity("item"));
    let (order, _) = insert(
        purchase_type(),
        vec![],
        vec![(buyer_role(), account.clone())],
    );
    let split = plan(&[
        cross(&account, &item),
        item.set(vec![(owns(entity("item"), "stock"), long(1))]),
        order,
    ]);
    assert_eq!(refusal(&split), "query_plan_step_write_multiplies");
    // A joined set still needs a single value for each item.
    let (both, _) = insert(
        purchase_type(),
        vec![],
        vec![(buyer_role(), account.clone()), (item_role(), item.clone())],
    );
    assert_eq!(
        refusal(&plan(&[
            cross(&account, &item),
            item.set(vec![(
                owns(entity("item"), "stock"),
                Value::arith(
                    ArithOp::Sub,
                    item.field(attribute("stock")),
                    account.field(attribute("balance")),
                ),
            )]),
            both,
        ])),
        "query_plan_step_write_multiplies"
    );
    // Things pinned by key match at most one: the design's purchase reads
    // its item in one step and both in another.
    build(&plan(&purchase_steps()));
}

#[test]
fn an_optional_column_of_a_created_thing_is_refused_up_front() {
    let (item, buyer) = purchase_things();
    let (order, created) = insert(
        purchase_type(),
        vec![],
        vec![(buyer_role(), buyer), (item_role(), item.clone())],
    );
    assert_eq!(
        refusal(&plan(&[
            order,
            select(vec![Column::Model(item), Column::Optional(created)])
        ])),
        "query_plan_step_optional_created"
    );
}

#[test]
fn get_checks_the_inherited_key_and_answers_rows() {
    let child = |key, value| Thing::get(entity("child_account"), attribute(key), value).step();
    let by_id = child("id", Value::literal(text("A1")));
    build(&by_id);
    assert!(matches!(
        by_id.record().unwrap().result,
        StepResult::Rows(_)
    ));
    let owner = Thing::exact(entity("account"));
    let joined = child("id", owner.field(attribute("id")));
    build(&joined);
    assert!(matches!(
        joined.record().unwrap().result,
        StepResult::Rows(_)
    ));
    assert_eq!(
        refusal(&child("balance", long(5))),
        "query_plan_step_get_non_key"
    );
}

#[test]
fn direct_iid_pins_a_write_but_nested_and_separate_refinements_do_not() {
    let item = Thing::exact(entity("item"));
    let key = item
        .field(attribute("item-id"))
        .compare(ValueComparator::Equal, &Value::literal(text("I1")));
    let iid = item.iid().compare(
        ValueComparator::Equal,
        &Value::literal(text("0x1e00000000000000000000")),
    );
    let update = |thing: &Thing| thing.set(vec![(owns(entity("item"), "stock"), long(1))]);
    let independent = insert(
        entity("account"),
        vec![(field("id"), Value::literal(text("A")))],
        vec![],
    )
    .0;
    build(&plan(&[independent.clone(), update(&item.and(iid.clone()))]).count());
    for steps in [
        vec![independent.clone(), update(&item.and(key))],
        vec![
            independent.clone(),
            update(&item.and(Condition::all(vec![iid.clone()]))),
        ],
        vec![item.and(iid).step(), independent, update(&item)],
    ] {
        assert_eq!(
            refusal(&plan(&steps).count()),
            "query_plan_step_write_multiplies"
        );
    }
}

#[test]
fn branch_local_arithmetic_suggests_a_separate_read() {
    let p = Thing::subtypes(entity("item"));
    let stock = p.field(attribute("stock"));
    let plain = stock.compare(ValueComparator::Greater, &long(1));
    let computed =
        Value::arith(ArithOp::Add, stock, long(1)).compare(ValueComparator::Greater, &long(1));
    for branch in [
        Condition::any(vec![plain, computed.clone()]),
        computed.not(),
    ] {
        let step = p.and(branch).step();
        let error = step
            .record()
            .and_then(|r| r.builder.build(&schema(), semantics()))
            .unwrap_err();
        assert_eq!(error.code().as_str(), "query_plan_expression_binding");
        assert!(error.message().contains("separate read"), "{error}");
    }
}

#[test]
fn a_clear_of_a_thing_an_optional_column_selects_matches_it_required() {
    // The item is selected optionally, through a purchase of the buyer; a
    // step that clears its price writes it, so the plan matches it outside
    // any `try` and the clear needs no optional delete item.
    use type_bridge_contract::query_plan::{DeleteItem, Pattern};
    let buyer = Thing::get(
        entity("account"),
        attribute("id"),
        Value::literal(text("buyer-1")),
    );
    let item = Thing::get(
        entity("item"),
        attribute("item-id"),
        Value::literal(text("item-1")),
    );
    let order = Thing::exact(purchase_type());
    let order = order.and(order.links(buyer_role(), &buyer));
    let item = item.and(order.links(item_role(), &item));
    let built = build(&plan(&[
        buyer.set(vec![(field("balance"), long(1))]),
        item.unset(vec![owns(entity("item"), "price")]),
        select(vec![Column::Model(buyer), Column::Optional(item)]),
    ]));
    for stage in built.pipeline() {
        match stage {
            Stage::Match { patterns } => assert!(
                !patterns
                    .iter()
                    .any(|p| matches!(p, Pattern::Read(QueryPattern::Try { .. })))
            ),
            Stage::Delete { items } => assert!(matches!(
                items.as_slice(),
                [DeleteItem::Has {
                    optional: false,
                    ..
                }]
            )),
            _ => {}
        }
    }
}
