//! A statement written as steps records the same plan as the builder calls
//! it stands for, whatever order its values were made in.

#[path = "support/plan.rs"]
#[allow(dead_code)]
mod support;

use support::*;
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::migration_assertion::ValueComparator;
use type_bridge_contract::query_plan::{
    ArithOp, Builtin, Expr, Operation, OrderDirection, PlanBuilder, QueryOperand, QueryOutput,
    QueryPattern, QueryPlan, Reducer, Site, Stage, WriteReturns,
};
use type_bridge_contract::query_steps::{
    Column, Condition, Models, ResultColumn, Step, StepResult, Thing, Value, cross, insert, plan,
    put, select,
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

/// The same purchase recorded through the builder, each thing and value
/// bound where a step first mentions it: the item and its stock in the
/// leading match, the buyer, first mentioned by the payment, in a match
/// after the stock write, and the insert's literal written as it is. Each
/// comparison reads its own field binding, as typed reads record a
/// predicate, and each write runs once per row.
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
    let stock = p.field_value(item, attribute("stock"));
    let one = p.bind_value(Site::new(item, "stock"), CanonicalValue::Long(1));
    let taken = p.let_value(Site::new(item, "stock"), sub(binding(stock), one));
    p.update(item, owns(entity("item"), "stock"), binding(taken));
    p.rematch();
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
    let balance = p.field_value(buyer, attribute("balance"));
    let price = p.field_value(item, attribute("price"));
    let charged = p.let_value(
        Site::new(buyer, "balance"),
        sub(binding(balance), binding(price)),
    );
    p.update(buyer, owns(entity("account"), "balance"), binding(charged));
    let order = p.insert(purchase_type());
    p.thing_field(
        order,
        owns(purchase_type(), "purchase-id"),
        QueryOperand::Literal {
            value: text("purchase-1"),
        },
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
    // Two roots are two variables; nothing connects them, so every pair is
    // a row. A cross says so and is not part of the plan.
    let other = Thing::exact(entity("item"));
    assert!(!other.same(&item));
    let apart = build(&select(vec![
        Column::Model(item.clone()),
        Column::Model(other.clone()),
    ]));
    assert_eq!(things(&apart), 2);
    let crossed = build(&cross(&item, &other));
    assert_eq!(apart.fingerprint().unwrap(), crossed.fingerprint().unwrap());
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
    // The match's rows in TypeDB's order: the lowering adds no stage.
    assert!(matches!(
        built.pipeline(),
        [Stage::Match { .. }, Stage::Limit { .. }]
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
    // Its exists is whether it ran on any row: the plan is the count's,
    // and the answer that count above zero, as TypeDB 3.16 answers
    // `update ...; reduce $n = count;` (3 for three priced items, 0 and
    // nothing written for none).
    let ran = restock.exists().record().unwrap();
    assert_eq!(ran.result, StepResult::Exists);
    assert_eq!(bytes(&restock.exists()), bytes(&restock.count()));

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

/// The reference's handle table ("Stages run in order"), row by row, as
/// lowerings: one handle is one variable, bound in the innermost block
/// that holds every read of it while it is live, whatever order the
/// conditions are written in. Each row lists where the item's tag `has`
/// patterns sit (0 the top level of a match, 1 inside one block); the live
/// story `one_handle_is_one_variable` states what TypeDB answers.
#[test]
fn one_handle_is_one_variable() {
    let item = Thing::exact(entity("item"));
    let t = item.field(attribute("tag"));
    let u = item.field(attribute("tag"));
    let price = item.field(attribute("price"));
    let tag = |s: &str| Value::literal(text(s));
    let is = |v: &Value, s: &str| v.compare(ValueComparator::Equal, &tag(s));
    let any = |a, b| Condition::any(vec![is(&t, a), is(&t, b)]);
    let not_blue = item.and(is(&t, "blue").not());
    let other = Thing::exact(entity("item"));
    let other = other.and(
        other
            .field(attribute("tag"))
            .compare(ValueComparator::Equal, &t),
    );
    let zero = || vec![(owns(entity("item"), "stock"), long(0))];
    let tag_depths = |step: &Step| {
        patterns(&build(step))
            .into_iter()
            .filter(|(_, pattern)| {
                matches!(pattern, QueryPattern::Has { attribute_id, .. }
                    if attribute_id.label().as_str() == "tag")
            })
            .map(|(depth, _)| depth)
            .collect::<Vec<_>>()
    };
    for (step, depths) in [
        // Read only inside one `not`: bound there.
        (not_blue.step().count(), vec![1]),
        // Read at the top level and in blocks, in any order.
        (item.and(is(&t, "red")).and(is(&t, "blue")).step(), vec![0]),
        (
            item.and(is(&t, "red")).and(is(&t, "blue").not()).step(),
            vec![0],
        ),
        (
            item.and(is(&t, "red").not()).and(is(&t, "blue")).step(),
            vec![0],
        ),
        (
            item.and(any("red", "green")).and(is(&t, "blue")).step(),
            vec![0],
        ),
        (
            item.and(any("red", "x")).and(any("blue", "y")).step(),
            vec![0],
        ),
        (
            item.and(is(&t, "red").not())
                .and(is(&t, "blue").not())
                .step(),
            vec![0],
        ),
        // Two handles are two variables, as conditions, group keys and
        // write values alike.
        (
            item.and(is(&t, "red")).and(is(&u, "blue").not()).step(),
            vec![0, 1],
        ),
        (
            item.step()
                .reduce(vec![t.clone(), u.clone()], vec![(Reducer::Count, None)]),
            vec![0, 0],
        ),
        (
            item.set(vec![(
                owns(entity("item"), "stock"),
                Value::arith(
                    ArithOp::Add,
                    Value::call(Builtin::Length, vec![t.clone()]),
                    Value::call(Builtin::Length, vec![u.clone()]),
                ),
            )]),
            vec![0, 0],
        ),
        // Read in a block and by a later stage or match.
        (
            plan(&[
                not_blue.step(),
                select(vec![Column::Model(item.clone()), Column::Value(t.clone())]),
            ]),
            vec![0],
        ),
        (
            not_blue
                .step()
                .reduce(vec![t.clone()], vec![(Reducer::Count, None)]),
            vec![0],
        ),
        (
            not_blue
                .step()
                .sort(vec![(t.clone(), OrderDirection::Ascending)]),
            vec![0],
        ),
        (
            plan(&[not_blue.set(zero()), item.and(is(&t, "red")).step()]).count(),
            vec![0],
        ),
        // Read in an optional column's `try` and by a sort key: the item's
        // tag at the top level, the other item's inside its `try`.
        (
            select(vec![Column::Model(item.clone()), Column::Optional(other)])
                .sort(vec![(t.clone(), OrderDirection::Ascending)]),
            vec![0, 1],
        ),
    ] {
        assert_eq!(tag_depths(&step), depths, "{step:?}");
    }

    // A dropped thing named again is matched afresh, its condition reading
    // the price on the new item; a live handle names no thing again.
    let dear = item.and(price.compare(ValueComparator::Greater, &long(3)));
    let reads_its_own_price = |plan: &QueryPlan, after: usize| {
        let Stage::Match { patterns } = &plan.pipeline()[after] else {
            panic!("a match after the drop: {:?}", stage_kinds(plan))
        };
        let reads: Vec<&QueryPattern> = patterns
            .iter()
            .filter_map(|pattern| match pattern {
                type_bridge_contract::query_plan::Pattern::Read(read) => Some(read),
                _ => None,
            })
            .collect();
        let matched = reads.iter().find_map(|read| match read {
            QueryPattern::Isa { binding, .. } => Some(*binding),
            _ => None,
        });
        let bound = reads.iter().find_map(|read| match read {
            QueryPattern::Has {
                attribute, owner, ..
            } if Some(*owner) == matched => Some(*attribute),
            _ => None,
        });
        reads.iter().any(|read| {
            matches!(read, QueryPattern::Value { left: QueryOperand::Binding { binding }, .. }
                if Some(*binding) == bound)
        })
    };
    let deleted = build(&plan(&[dear.delete(), dear.step()]).count());
    assert_eq!(stage_kinds(&deleted), ["match", "delete", "match"]);
    assert!(reads_its_own_price(&deleted, 2));
    let kept =
        build(&plan(&[select(vec![Column::Value(price.clone())]), dear.set(zero())]).count());
    assert_eq!(stage_kinds(&kept), ["match", "select", "match", "update"]);
    assert!(reads_its_own_price(&kept, 2));
    // The kept tag is read once; the alike item, dropped and named again,
    // reads its own tag again: three tag reads.
    let alike = Thing::exact(entity("item"));
    let alike = alike.and(
        alike
            .field(attribute("tag"))
            .compare(ValueComparator::Equal, &t),
    );
    let kept_thing = plan(&[
        select(vec![
            Column::Model(item.clone()),
            Column::Value(t.clone()),
            Column::Model(alike.clone()),
        ]),
        select(vec![Column::Model(item.clone()), Column::Value(t.clone())]),
        select(vec![Column::Value(t.clone()), Column::Model(alike.clone())]),
    ])
    .count();
    assert_eq!(tag_depths(&kept_thing), [0, 0, 0]);
    // The red tag kept alone: the alike item named again matches no item
    // for the tag's dropped thing.
    let dropped_thing = build(
        &plan(&[
            item.and(is(&t, "red")).step(),
            alike.step(),
            select(vec![Column::Value(t.clone())]),
            alike.step(),
        ])
        .count(),
    );
    let Stage::Match { patterns } = &dropped_thing.pipeline()[2] else {
        panic!(
            "the match after the select: {:?}",
            stage_kinds(&dropped_thing)
        )
    };
    let matched = patterns
        .iter()
        .filter(|pattern| {
            matches!(
                pattern,
                type_bridge_contract::query_plan::Pattern::Read(QueryPattern::Isa { .. })
            )
        })
        .count();
    assert_eq!(matched, 1);
    // A delete does not end a handle: the price column after it reads the
    // deleted prices, and the group key after the items are named again is
    // still the price the sort read. Each reads the one price `has`.
    let price_reads = |plan: &QueryPlan| {
        crate::patterns(plan)
            .into_iter()
            .filter(|(_, pattern)| {
                matches!(pattern, QueryPattern::Has { attribute_id, .. }
                    if attribute_id.label().as_str() == "price")
            })
            .count()
    };
    let column = build(&plan(&[
        dear.delete(),
        select(vec![Column::Value(price.clone())]),
    ]));
    assert_eq!(stage_kinds(&column), ["match", "delete"]);
    assert_eq!(price_reads(&column), 1);
    let regrouped = build(
        &plan(&[
            item.step()
                .sort(vec![(price.clone(), OrderDirection::Ascending)])
                .limit(1),
            item.delete(),
            item.step(),
        ])
        .reduce(vec![price.clone()], vec![(Reducer::Count, None)]),
    );
    assert_eq!(
        stage_kinds(&regrouped),
        ["match", "sort", "limit", "delete", "match", "reduce"]
    );
    assert_eq!(price_reads(&regrouped), 1);
    // An optional column of the matched item is that variable, its
    // condition joining the match: two columns of one binding.
    let twice = build(&select(vec![
        Column::Model(item.clone()),
        Column::Optional(dear.clone()),
    ]));
    let QueryOutput::Rows { columns } = twice.output() else {
        panic!("rows")
    };
    assert_eq!(columns[0], columns[1]);
    assert_eq!(price_reads(&twice), 1);
    // An optional field is bound in its own `try`, read there by a sort
    // key and a reducer.
    let maybe = item.optional_field(attribute("tag"));
    for step in [
        select(vec![
            Column::Model(item.clone()),
            Column::Value(maybe.clone()),
        ])
        .sort(vec![(maybe.clone(), OrderDirection::Ascending)]),
        item.step()
            .reduce(vec![], vec![(Reducer::Count, Some(maybe.clone()))]),
    ] {
        assert_eq!(tag_depths(&step), [1], "{step:?}");
    }
}

#[test]
fn an_insert_that_reads_no_matched_thing_runs_once_per_row() {
    let (record, _) = insert(
        entity("item"),
        vec![(
            owns(entity("item"), "item-id"),
            Value::literal(text("item-9")),
        )],
        vec![],
    );
    // Behind a match of every item it runs once per item row, as TypeDB
    // runs an insert stage: no `limit` is added, and it answers a list.
    let item = Thing::exact(entity("item"));
    let every = plan(&[item.step(), record.clone()]).record().unwrap();
    assert!(matches!(every.result, StepResult::Rows(_)));
    let built = every.builder.build(&schema(), semantics()).unwrap();
    assert!(
        matches!(
            built.pipeline(),
            [Stage::Match { .. }, Stage::Insert { .. }]
        ),
        "{:?}",
        built.pipeline()
    );
    // A later step that reads the item sees every row the insert passed on.
    let later = plan(&[
        item.step(),
        record,
        item.set(vec![(owns(entity("item"), "stock"), long(0))]),
    ]);
    assert!(
        matches!(
            build(&later).pipeline(),
            [
                Stage::Match { .. },
                Stage::Insert { .. },
                Stage::Update { .. }
            ]
        ),
        "{:?}",
        build(&later).pipeline()
    );
}

#[test]
fn a_sort_binds_its_key_and_an_answer_reads_it_optionally() {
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
        // The sort binds its key with `has`, as a condition does: an
        // account without a score is not a row after it.
        let bound = |stage: &Stage| matches!(stage, Stage::Match { patterns } if patterns.iter().any(|p| matches!(p, Pattern::Read(QueryPattern::Has { attribute_id, .. }) if attribute_id == &attribute(field))));
        assert!(!plan.pipeline()[..sort].iter().any(optional_read));
        assert!(plan.pipeline()[..sort].iter().any(bound));
        // The reducer reads it again after the sort, optionally unless the
        // schema guarantees it.
        assert_eq!(
            plan.pipeline()[sort + 1..].iter().any(optional_read),
            field == "score"
        );
    }
    // Read with `optional_field`, the key is bound in a `try`, as `match $a
    // isa account; try { $a has score $s; }; sort $s;` does: an account
    // without a score keeps its row, first ascending. The reducer reads
    // the same handle, so nothing is matched again.
    let score = account.optional_field(attribute("score"));
    let plan = build(
        &account
            .step()
            .sort(vec![(score.clone(), OrderDirection::Ascending)])
            .reduce(vec![], vec![(Reducer::Count, Some(score))]),
    );
    assert_eq!(stage_kinds(&plan), ["match", "sort", "reduce"]);
    let score_reads: Vec<usize> = patterns(&plan)
        .into_iter()
        .filter(|(_, p)| matches!(p, QueryPattern::Has { attribute_id, .. } if *attribute_id == attribute("score")))
        .map(|(depth, _)| depth)
        .collect();
    assert_eq!(score_reads, [1]);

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

/// TypeDB types a thing through every type it can be: `match $a isa
/// account; $a has price $p;` answers the prices of the child accounts
/// that own one, with or without `$a isa child_account;`, and only a field
/// no such type owns is refused (`INF11`). Fails if the library refuses a
/// parent or a narrowed handle reading its subtype's field, or lets a
/// handle read a field none of its types owns.
#[test]
fn a_handle_reads_the_fields_its_subtypes_own_and_no_other() {
    let mut facts = schema_facts();
    facts.push(SchemaFact::Owns(OwnsFact::new(owns(
        entity("child_account"),
        "price",
    ))));
    let declared = declare(facts);
    let build = |step: Step| step.record().unwrap().builder.build(&declared, semantics());
    let parent = Thing::subtypes(entity("account"));
    let narrowed = parent.and(parent.is(entity("child_account"), false));
    let price = narrowed.field(attribute("price"));
    for step in [
        parent.step().sort(vec![(
            parent.field(attribute("price")),
            OrderDirection::Ascending,
        )]),
        narrowed.set(vec![(field("score"), price.clone())]),
        select(vec![Column::Model(narrowed), Column::Value(price)]),
    ] {
        let plan = build(step).unwrap();
        assert!(has_attribute(&plan, "price"));
    }
    // Neither an account itself nor an item owns these.
    let account = Thing::exact(entity("account"));
    let item = Thing::subtypes(entity("item"));
    for value in [
        account.field(attribute("price")),
        item.field(attribute("score")),
    ] {
        let err = build(select(vec![Column::Value(value)])).unwrap_err();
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
fn a_reduce_can_group_by_multi_valued_fields() {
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
    // Two multi-valued keys group every pair of values, as TypeDB 3.16
    // answers `reduce $n = count groupby $t, $u;` over two tags: each key
    // is bound with a required `has` of its own, and the reduce groups by
    // both.
    for names in [["price", "item-id"], ["price", "stock"]] {
        let plan = build_groups(&names).unwrap();
        let keys: Vec<_> = patterns(&plan)
            .into_iter()
            .filter_map(|(depth, pattern)| match pattern {
                QueryPattern::Has {
                    attribute,
                    attribute_id,
                    ..
                } if names.contains(&attribute_id.label().as_str()) => {
                    assert_eq!(depth, 0, "{attribute_id:?} is required");
                    Some(attribute)
                }
                _ => None,
            })
            .collect();
        assert_eq!(keys.len(), 2);
        let groups = plan.pipeline().iter().find_map(|stage| match stage {
            Stage::Reduce { groups, .. } => Some(groups.clone()),
            _ => None,
        });
        let mut keys = keys;
        keys.sort();
        assert_eq!(groups, Some(keys));
    }

    // An item with three prices contributes three prices to both the sum
    // and the count. Two independent `has` patterns would give nine pairs.
    let prices = item.step().reduce(
        vec![item.field(attribute("item-id"))],
        vec![
            (Reducer::Sum, Some(item.field(attribute("price")))),
            (Reducer::Count, Some(item.field(attribute("price")))),
        ],
    );
    for step in [prices.clone(), prices.limit(1)] {
        let plan = step
            .record()
            .unwrap()
            .builder
            .build(&declared, semantics())
            .unwrap();
        let inputs: Vec<_> = patterns(&plan)
            .into_iter()
            .filter_map(|(depth, pattern)| match pattern {
                QueryPattern::Has {
                    attribute_id,
                    attribute: binding,
                    ..
                } if attribute_id == attribute("price") => Some((depth, binding)),
                _ => None,
            })
            .collect();
        assert_eq!(inputs.len(), 1, "sum and count read the same price");
        let (depth, price) = inputs[0];
        assert_eq!(depth, 1);
        let assignments = plan
            .pipeline()
            .iter()
            .find_map(|stage| match stage {
                Stage::Reduce { assignments, .. } => Some(assignments),
                _ => None,
            })
            .unwrap();
        assert_eq!(assignments.len(), 2);
        assert!(assignments.iter().all(|term| term.input() == Some(price)));
    }
}

#[test]
fn a_read_after_a_delete_matches_its_thing_afresh() {
    // A delete drops its thing from the rows; a later read of it binds
    // the name again in a new match, as TypeQL does, and reads the
    // accounts that are left.
    let p = Thing::exact(entity("account"));
    let score = p.field(attribute("score"));
    for (step, stages) in [
        (
            p.delete()
                .reduce(vec![], vec![(Reducer::Sum, Some(score.clone()))]),
            vec!["match", "delete", "match", "match", "reduce"],
        ),
        (
            p.delete()
                .sort(vec![(score.clone(), OrderDirection::Ascending)])
                .limit(2),
            vec!["match", "delete", "match", "sort", "limit"],
        ),
    ] {
        assert_eq!(stage_kinds(&build(&step)), stages);
    }
    // A count counts the deleted rows; a window before the delete keeps
    // its place.
    assert_eq!(
        stage_kinds(&build(&p.delete().count())),
        ["match", "delete"]
    );
    build(
        &p.step()
            .sort(vec![(score, OrderDirection::Ascending)])
            .limit(2)
            .delete(&p)
            .count(),
    );
}

#[test]
fn naming_the_deleted_model_again_matches_it_afresh() {
    // The item with id A. Deleted on its own, the statement answers the
    // item's snapshot, fetched before the delete. A later step naming the
    // item again matches it afresh after the delete, as TypeQL does: on
    // TypeDB 3.16, `match $p isa person; delete $p; match $p isa person;`
    // answers no rows, and with only B deleted it answers A and C.
    let item = Thing::get(
        entity("item"),
        attribute("item-id"),
        Value::literal(text("A")),
    );
    let set = item.set(vec![(owns(entity("item"), "stock"), long(7))]);
    let fetched = |step: &Step| {
        let mut recorded = step.record().unwrap();
        let Models::Written { thing, .. } = recorded.models else {
            panic!("expected the written model fetched in place")
        };
        recorded
            .builder
            .fetch_held(thing, vec![])
            .build(&schema(), semantics())
    };
    assert_eq!(
        stage_kinds(&fetched(&item.delete()).unwrap()),
        ["match", "fetch", "delete"]
    );
    for again in [item.step(), select(vec![Column::Model(item.clone())])] {
        assert_eq!(
            stage_kinds(&fetched(&plan(&[item.delete(), again])).unwrap()),
            ["match", "delete", "match", "fetch"]
        );
    }
    // Only the snapshot needs a read-only prefix: after a set, ending on
    // the delete is refused, and naming the item again reads it afresh.
    assert_eq!(
        fetched(&plan(&[set.clone(), item.delete()]))
            .unwrap_err()
            .code()
            .as_str(),
        "query_plan_fetch_delete_prefix"
    );
    assert_eq!(
        stage_kinds(&fetched(&plan(&[set, item.delete(), item.step()])).unwrap()),
        ["match", "update", "delete", "match", "fetch"]
    );
    // A count or reduce is over the rows that reach it: the item named
    // again after its delete is matched afresh for a count too, in a match
    // after the delete, while the delete's own count counts the rows it
    // ran on and matches nothing again.
    assert_eq!(
        stage_kinds(&build(&plan(&[item.delete(), item.step()]).count())),
        ["match", "delete", "match"]
    );
    assert_eq!(
        stage_kinds(&build(&item.delete().count())),
        ["match", "delete"]
    );
}

#[test]
fn a_step_sort_keeps_its_keys_and_a_tie_break_adds_the_iid() {
    use type_bridge_contract::query_plan::Pattern;
    let item = Thing::exact(entity("item"));
    let by_price = vec![(item.field(attribute("price")), OrderDirection::Descending)];
    let sort_terms = |plan: &QueryPlan| {
        plan.pipeline()
            .iter()
            .find_map(|stage| match stage {
                Stage::Sort { terms } => Some(terms.clone()),
                _ => None,
            })
            .unwrap()
    };
    // The dearest items first; items of one price keep TypeDB's order.
    let sorted = build(&item.step().sort(by_price.clone()).count());
    assert_eq!(stage_kinds(&sorted), ["match", "sort"]);
    assert_eq!(sort_terms(&sorted).len(), 1);
    // With the tie-break, items of one price follow their IIDs, bound by a
    // match right before the sort.
    let broken = build(&item.step().sort(by_price).tie_break().count());
    assert_eq!(stage_kinds(&broken), ["match", "match", "sort"]);
    let terms = sort_terms(&broken);
    assert_eq!(terms.len(), 2);
    assert_eq!(terms[1].direction(), OrderDirection::Ascending);
    let Stage::Match { patterns } = &broken.pipeline()[1] else {
        panic!("the tie-break's match")
    };
    assert!(matches!(
        patterns.as_slice(),
        [Pattern::Let { binding, expr: Expr::Iid { .. } }] if *binding == terms[1].binding()
    ));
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

/// A constant read as a value is bound with `let`, as TypeQL's `match $i
/// isa item; let $v = 1; select $i, $v;` does (TypeDB 3.16 answers every
/// item beside 1): a selected column, a sort key, a group key and a
/// reducer input alike, computed from constants or not. The same handle
/// read twice is one `let`.
#[test]
fn a_constant_value_is_bound_with_let() {
    use type_bridge_contract::query_plan::Pattern;
    let account = Thing::exact(entity("account"));
    let lets = |plan: &QueryPlan| {
        plan.pipeline()
            .iter()
            .filter_map(|stage| match stage {
                Stage::Match { patterns } => Some(patterns),
                _ => None,
            })
            .flatten()
            .filter(|pattern| {
                matches!(pattern, Pattern::Let { expr, .. } if !matches!(expr, Expr::Iid { .. }))
            })
            .count()
    };
    let one = long(1);
    let three = Value::arith(ArithOp::Add, long(1), long(2));
    let steps = [
        select(vec![
            Column::Model(account.clone()),
            Column::Value(one.clone()),
        ]),
        select(vec![
            Column::Model(account.clone()),
            Column::Value(three.clone()),
        ]),
        account
            .step()
            .sort(vec![(one.clone(), OrderDirection::Ascending)]),
        account
            .step()
            .reduce(vec![one.clone()], vec![(Reducer::Count, None)]),
        account
            .step()
            .reduce(vec![], vec![(Reducer::Sum, Some(three))]),
    ];
    for step in &steps {
        assert_eq!(lets(&build(step)), 1, "{step:?}");
    }
    let twice = select(vec![
        Column::Model(account.clone()),
        Column::Value(one.clone()),
    ])
    .sort(vec![(one, OrderDirection::Ascending)]);
    assert_eq!(lets(&build(&twice)), 1);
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

#[test]
fn a_reduce_counts_the_rows_of_the_step_it_reduces() {
    let account = Thing::exact(entity("account"));
    let paid = Thing::exact(purchase_type());
    let paid = paid.and(paid.links(buyer_role(), &account));
    // A count and a count reduce of one step count every purchase row:
    // the lowering adds no `select` or `distinct` before either.
    let buyers = plan(&[paid.step(), account.step()]);
    for built in [
        build(&buyers.count()),
        build(&buyers.reduce(vec![], vec![(Reducer::Count, None)])),
    ] {
        assert!(
            !built
                .pipeline()
                .iter()
                .any(|stage| matches!(stage, Stage::Select { .. } | Stage::Distinct)),
            "{:?}",
            built.pipeline()
        );
    }
    // Per account, counted once per purchase: `select` the purchase and
    // its buyer, `distinct`, then group by the buyer's id, which a match
    // after the `select` reads.
    let per_purchase = plan(&[
        paid.step(),
        select(vec![
            Column::Model(paid.clone()),
            Column::Model(account.clone()),
        ])
        .distinct(),
    ])
    .reduce(
        vec![account.field(attribute("id"))],
        vec![(Reducer::Count, None)],
    );
    assert_eq!(
        stage_kinds(&build(&per_purchase)),
        ["match", "select", "distinct", "match", "reduce"]
    );
}

/// TypeDB 3.16 refuses a reducer of a value type it does not take
/// with QUA15; the plan refuses the same reducers before it is sent.
#[test]
fn a_reducer_takes_the_value_types_typedb_takes_qua15() {
    let item = Thing::exact(entity("item"));
    let code = || item.field(attribute("item-id"));
    let doctor = Thing::exact(entity("doctor"));
    let on_call = doctor.field(attribute("on-call"));
    let reduce = |step: Step, reducer, input: &Value| {
        step.reduce(vec![], vec![(reducer, Some(input.clone()))])
    };
    // The min or max of the item codes is the first or last code, and a
    // count of them counts the items: each records its reducer.
    for reducer in [Reducer::Min, Reducer::Max, Reducer::Count] {
        let built = build(&reduce(item.step(), reducer, &code()));
        let reducers: Vec<_> = built
            .pipeline()
            .iter()
            .filter_map(|stage| match stage {
                Stage::Reduce { assignments, .. } => {
                    Some(assignments.iter().map(|a| a.reducer()).collect::<Vec<_>>())
                }
                _ => None,
            })
            .collect();
        assert_eq!(reducers, [vec![reducer]]);
    }
    // A sum, mean, median or std of the codes, and any reducer but count
    // of whether a doctor is on call, are refused as TypeDB refuses them.
    for reducer in [Reducer::Sum, Reducer::Mean, Reducer::Median, Reducer::Std] {
        assert_eq!(
            refusal(&reduce(item.step(), reducer, &code())),
            "query_plan_reduce_input_type"
        );
    }
    for reducer in [Reducer::Min, Reducer::Max, Reducer::Sum] {
        assert_eq!(
            refusal(&reduce(doctor.step(), reducer, &on_call)),
            "query_plan_reduce_input_type"
        );
    }
    // A duration has no order, so not even min or max takes it.
    let account = Thing::exact(entity("account"));
    let shift = account.field(attribute("shift"));
    let longest = reduce(account.step(), Reducer::Max, &shift);
    let error = longest
        .record()
        .unwrap()
        .builder
        .build(&schema_with_duration(), semantics())
        .unwrap_err();
    assert_eq!(error.code().as_str(), "query_plan_reduce_input_type");
}

#[test]
fn a_write_runs_once_per_row_of_its_match() {
    // Each comparison reads its own score value; the update runs on every
    // row the match answers, with no `select` or `distinct` before it.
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
    let kinds = stage_kinds(&built);
    assert_eq!(kinds, ["match", "update"]);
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

/// Only an `exists` must end the statement. A count or a reduce before
/// another step is TypeQL's `reduce` stage, and the step after it reads
/// its rows: its groups and outputs.
#[test]
fn only_an_exists_before_another_step_is_refused() {
    let item = Thing::exact(entity("item"));
    let account = Thing::exact(entity("account"));
    assert_eq!(
        refusal(&plan(&[item.step().exists(), account.step()])),
        "query_plan_step_result_early"
    );
    // `match $item isa! item; reduce $n = count; match $account isa!
    // account;`: one row per account.
    let counted = build(&plan(&[item.step().count(), account.step()]).count());
    assert_eq!(stage_kinds(&counted), ["match", "reduce", "match"]);
    // The count is the stock written on every item, matched afresh.
    let items = item.step().count();
    let n = items.outputs()[0].clone();
    let restocked = build(&items.set(&item, vec![(owns(entity("item"), "stock"), n)]));
    assert_eq!(
        stage_kinds(&restocked),
        ["match", "reduce", "match", "update"]
    );
    let Some(Stage::Reduce { assignments, .. }) = restocked
        .pipeline()
        .iter()
        .find(|stage| matches!(stage, Stage::Reduce { .. }))
    else {
        panic!("a reduce stage")
    };
    let Some(Stage::Update { sets }) = restocked.pipeline().last() else {
        panic!("an update")
    };
    assert!(
        format!("{sets:?}").contains(&format!(
            "operand: Binding {{ binding: {:?} }}",
            assignments[0].assigned()
        )),
        "{sets:?}"
    );
}

/// Each buyer's least stock: a `min` is absent for a buyer whose items
/// have no stock, so its output is optional (TypeDB types it so). Written
/// as it is, TypeDB refuses the statement (`REP252`) and so does the plan. Two spellings write it: `optional(..)`,
/// whose update runs only in the rows where the output is set (`update if
/// { isset $least; } then { $account has balance == $least; };`), and `least.required()`, a `let`
/// in a match after the reduce that keeps only those rows (`match let
/// $least_required = $least; update ...;`).
#[test]
fn an_absent_output_is_written_only_by_an_optional_write_or_as_required_rep252() {
    use type_bridge_contract::query_plan::{AttachItem, Pattern, Set};
    use type_bridge_contract::query_steps::optional;
    let account = Thing::exact(entity("account"));
    let item = Thing::exact(entity("item"));
    let purchase = Thing::exact(purchase_type());
    let purchase = purchase
        .and(purchase.links(buyer_role(), &account))
        .and(purchase.links(item_role(), &item));
    let per_buyer = purchase.step().reduce(
        vec![Value::thing(&account)],
        vec![(Reducer::Min, Some(item.field(attribute("stock"))))],
    );
    let least = per_buyer.outputs()[0].clone();
    let balance = owns(entity("account"), "balance");
    let write = |value: &Value| per_buyer.set(&account, vec![(balance.clone(), value.clone())]);
    assert_eq!(refusal(&write(&least)), "query_plan_write_optional_operand");

    let guarded = build(&optional(&write(&least)));
    assert_eq!(stage_kinds(&guarded), ["match", "reduce", "update"]);
    let Some(Stage::Update { sets }) = guarded.pipeline().last() else {
        panic!("an update")
    };
    assert!(matches!(
        sets.as_slice(),
        [Set::Field { optional: true, .. }]
    ));

    let required = build(&write(&least.required()));
    assert_eq!(
        stage_kinds(&required),
        ["match", "reduce", "match", "update"]
    );
    let Stage::Match { patterns } = &required.pipeline()[2] else {
        panic!("a match after the reduce")
    };
    let Some(Stage::Reduce { assignments, .. }) = required.pipeline().get(1) else {
        panic!("a reduce")
    };
    let Pattern::Let { binding, expr } = &patterns[0] else {
        panic!("a let")
    };
    assert_eq!(
        expr,
        &Expr::Operand(QueryOperand::Binding {
            binding: assignments[0].assigned()
        })
    );
    let Some(Stage::Update { sets }) = required.pipeline().last() else {
        panic!("an update")
    };
    assert!(matches!(sets.as_slice(),
        [Set::Field { optional: false, operand: QueryOperand::Binding { binding: written }, .. }]
        if written == binding));

    // Arithmetic over the absent output builds: its `let` drops the rows
    // where it is absent, as TypeDB does (`match let $v = $least + 1;`).
    assert_eq!(
        stage_kinds(&build(&write(&Value::arith(
            ArithOp::Add,
            least.clone(),
            long(1)
        )))),
        ["match", "reduce", "match", "update"]
    );

    // Every write item of the step is optional: an insert's fields are
    // attached after it, an unset and an unlink are optional deletions.
    let (memo, _) = insert(
        entity("account"),
        vec![
            (owns(entity("account"), "id"), Value::literal(text("memo"))),
            (balance.clone(), least.clone()),
        ],
        vec![],
    );
    let noted = build(&optional(&plan(&[per_buyer.clone(), memo])));
    assert_eq!(stage_kinds(&noted), ["match", "reduce", "insert", "attach"]);
    let Some(Stage::Attach { items }) = noted.pipeline().last() else {
        panic!("an attach")
    };
    assert!(matches!(
        items.as_slice(),
        [
            AttachItem::Has { optional: true, .. },
            AttachItem::Has { optional: true, .. }
        ]
    ));
    let last_items = |step: &Step| match build(step).pipeline().last() {
        Some(Stage::Delete { items }) => format!("{items:?}"),
        Some(Stage::Attach { items }) => format!("{items:?}"),
        other => panic!("a delete or an attach, not {other:?}"),
    };
    let link = |unlink| optional(&purchase.step().link(&purchase, item_role(), &item, unlink));
    let cleared = last_items(&optional(&account.unset(vec![balance.clone()])));
    assert!(cleared.starts_with("[Has { optional: true"), "{cleared}");
    let unlinked = last_items(&link(true));
    assert!(
        unlinked.starts_with("[Links { optional: true"),
        "{unlinked}"
    );
    let linked = last_items(&link(false));
    assert!(linked.starts_with("[Links { optional: true"), "{linked}");
    // A put has no optional item: its fields stay in the put, so an absent
    // value there is refused, as TypeDB refuses `put $a isa account, has
    // balance == $least;` (`REP252`).
    let (put_memo, _) = put(
        entity("account"),
        vec![
            (owns(entity("account"), "id"), Value::literal(text("memo"))),
            (balance.clone(), least.clone()),
        ],
        vec![],
    );
    assert_eq!(
        refusal(&optional(&plan(&[per_buyer.clone(), put_memo]))),
        "query_plan_write_optional_operand"
    );

    // A required column filters the answer's rows before its window, so
    // `first` and `count` are over the rows the select answers: `reduce
    // ...; match let $least_required = $least; limit 1;` and `... match
    // let ...;` counted.
    let required_rows = plan(&[
        per_buyer.clone(),
        select(vec![
            Column::Model(account.clone()),
            Column::Value(least.required()),
        ]),
    ]);
    for (step, stages) in [
        (
            required_rows.first(),
            vec!["match", "reduce", "match", "limit"],
        ),
        (required_rows.count(), vec!["match", "reduce", "match"]),
    ] {
        let built = build(&step);
        assert_eq!(stage_kinds(&built), stages);
        let (Stage::Reduce { assignments, .. }, Stage::Match { patterns }) =
            (&built.pipeline()[1], &built.pipeline()[2])
        else {
            panic!("a reduce, then a match")
        };
        assert!(
            matches!(&patterns[0], Pattern::Let { expr: Expr::Operand(QueryOperand::Binding { binding }), .. }
                if *binding == assignments[0].assigned()),
            "{patterns:?}"
        );
    }

    // Read in the match that binds it in a `try`, a required value is
    // refused, as TypeDB refuses `try { $a has balance $b; }; let $r =
    // $b;` (`REP44`).
    assert_eq!(
        refusal(&select(vec![Column::Value(
            account.optional_field(attribute("balance")).required()
        )])),
        "query_plan_expression_binding"
    );
}

/// A write of an optional column's thing in its plain form and under
/// `optional(..)`: plain it is refused and nothing is built; optional, its
/// stages are `stages` and its last stage's items are each optional, a
/// flag the wire keeps.
fn writes_only_optionally(write: &Step, stages: &[&str]) {
    use type_bridge_contract::query_plan::decode_query_plan;
    use type_bridge_contract::query_steps::optional;
    assert_eq!(refusal(write), "query_plan_write_unbound_target");
    let written = build(&optional(write));
    assert_eq!(stage_kinds(&written), stages);
    let items = format!("{:?}", written.pipeline().last().unwrap());
    assert_eq!(
        items.matches("optional: true").count(),
        items.matches("optional: ").count(),
        "{items}"
    );
    let bytes = written.canonical_bytes().unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains(r#""optional":true"#));
    let decoded = decode_query_plan(&bytes, &schema()).unwrap();
    assert_eq!(decoded.canonical_bytes().unwrap(), bytes);
}

/// A write that filters, or reads a field of, the optional column's thing
/// it writes: refused plainly and under `optional(..)`, before anything is
/// recorded, with a message naming the two spellings TypeDB runs.
fn rereads_the_optional_thing(write: &Step) {
    use type_bridge_contract::query_steps::optional;
    for write in [write.clone(), optional(write)] {
        let error = write.record().expect_err("refused while recording");
        assert_eq!(error.code().as_str(), "query_plan_write_unbound_target");
        assert!(error.message().contains("optional column"), "{error:?}");
        assert!(error.message().contains("value column"), "{error:?}");
    }
}

/// Every account with its order, matched in a `try`, so an account
/// without one is still a row. Closing the order, adding the pen to it and
/// taking the buyer off it each write the column's own binding: plain,
/// each is refused, as TypeDB refuses `delete $o;`, `insert $o links
/// (item: $pen);` and `delete links (buyer: $a) of $o;` of an optional
/// `$o` (`REP252`). Under `optional(..)` each runs
/// only in the rows where the order is present, as TypeQL's `delete if
/// { isset $o; } then { $o; };` does; the pen is matched after the `select`, required.
/// Closing only the order `p1` would match it again after its `try`, so it
/// is refused either way; with `p1` in the optional column, the order is
/// closed where it is present.
#[test]
fn an_order_that_may_be_absent_is_closed_and_relinked_only_optionally() {
    let account = Thing::exact(entity("account"));
    let order = Thing::exact(purchase_type());
    let order = order.and(order.links(buyer_role(), &account));
    let pen = Thing::get(
        entity("item"),
        attribute("item-id"),
        Value::literal(text("pen")),
    );
    let orders = select(vec![
        Column::Model(account.clone()),
        Column::Optional(order.clone()),
    ]);
    writes_only_optionally(
        &orders.delete(&order).count(),
        &["match", "select", "delete"],
    );
    writes_only_optionally(
        &orders.link(&order, item_role(), &pen, false).count(),
        &["match", "select", "match", "attach"],
    );
    writes_only_optionally(
        &orders.link(&order, buyer_role(), &account, true).count(),
        &["match", "select", "delete"],
    );
    let p1 = order.and(
        order
            .field(attribute("purchase-id"))
            .compare(ValueComparator::Equal, &Value::literal(text("p1"))),
    );
    rereads_the_optional_thing(&orders.delete(&p1).count());
    let only_p1 = select(vec![Column::Model(account), Column::Optional(p1.clone())]);
    writes_only_optionally(&only_p1.delete(&p1).count(), &["match", "select", "delete"]);
}

/// Every account beside an item low on stock, which there may be none
/// of. Restocking it, clearing its price and buying it each write the
/// column's own binding: plain, each is refused, as TypeDB refuses
/// `update $i has stock 10;`, `delete has $p of $i;` and `insert $b isa
/// purchase, links (item: $i);` of an optional `$i`. Under `optional(..)`
/// the purchase is inserted with its buyer, and the item that may be
/// absent is attached after it, as TypeQL's `insert $b isa purchase,
/// links (buyer: $a); try { $b links (item: $i); };` does. A put of the
/// purchase is refused either way. Restocking only a cheap item, or adding
/// one to its stock, would match the item again after its `try`: each is
/// refused either way. TypeQL reads the filter, or the stock, in the
/// item's `try`, and so do the two spellings that run: the cheap item as
/// the optional column, and the stock as a value column.
#[test]
fn a_low_item_that_may_be_absent_is_restocked_cleared_and_bought_only_optionally() {
    let account = Thing::exact(entity("account"));
    let item = Thing::exact(entity("item"));
    let low = item.and(
        item.field(attribute("stock"))
            .compare(ValueComparator::Less, &long(3)),
    );
    let rows = select(vec![
        Column::Model(account.clone()),
        Column::Optional(low.clone()),
    ]);
    let stock = owns(entity("item"), "stock");
    writes_only_optionally(
        &rows.set(&low, vec![(stock.clone(), long(10))]).count(),
        &["match", "select", "update"],
    );
    writes_only_optionally(
        &rows
            .unset(&low, vec![owns(entity("item"), "price")])
            .count(),
        &["match", "select", "delete"],
    );
    let cheap = low.and(
        item.field(attribute("price"))
            .compare(ValueComparator::Less, &long(5)),
    );
    let in_stock = item.field(attribute("stock"));
    let more = Value::arith(ArithOp::Add, in_stock.clone(), long(1));
    rereads_the_optional_thing(&rows.set(&cheap, vec![(stock.clone(), long(10))]).count());
    rereads_the_optional_thing(&rows.set(&low, vec![(stock.clone(), more.clone())]).count());
    let cheap_rows = select(vec![
        Column::Model(account.clone()),
        Column::Optional(cheap.clone()),
    ]);
    writes_only_optionally(
        &cheap_rows
            .set(&cheap, vec![(stock.clone(), long(10))])
            .count(),
        &["match", "select", "update"],
    );
    let stocked = select(vec![
        Column::Model(account.clone()),
        Column::Optional(low.clone()),
        Column::Value(in_stock),
    ]);
    writes_only_optionally(
        &stocked.set(&low, vec![(stock, more)]).count(),
        &["match", "select", "match", "update"],
    );
    let purchase_id = || {
        vec![(
            owns(purchase_type(), "purchase-id"),
            Value::literal(text("restock")),
        )]
    };
    let players = vec![(buyer_role(), account), (item_role(), low)];
    // A put has no optional form: with the item as a player it is refused
    // plainly and under `optional(..)` alike, as TypeDB refuses `put $b isa
    // purchase, links (item: $i);` of an optional `$i` (`REP252`).
    let (put_buy, _) = put(purchase_type(), purchase_id(), players.clone());
    let put_bought = plan(&[rows.clone(), put_buy]).count();
    assert_eq!(refusal(&put_bought), "query_plan_write_unbound_target");
    assert_eq!(
        refusal(&type_bridge_contract::query_steps::optional(&put_bought)),
        "query_plan_write_unbound_target"
    );
    let (buy, _) = insert(purchase_type(), purchase_id(), players);
    let bought = plan(&[rows, buy]);
    writes_only_optionally(&bought.count(), &["match", "select", "insert", "attach"]);
    // Only the item is attached: the buyer stays in the insert.
    let Some(Stage::Insert { things }) = build(&type_bridge_contract::query_steps::optional(
        &bought.count(),
    ))
    .pipeline()
    .get(2)
    .cloned() else {
        panic!("an insert")
    };
    let roles: Vec<_> = things[0].players.iter().map(|(role, _)| role).collect();
    assert_eq!(roles, [&buyer_role()]);
}

/// The same writes as later steps of their own: `item.set(..)` after the
/// rows names the item it writes, as `rows.set(&item, ..)` does. Each is
/// refused plainly, as TypeDB refuses the raw write of the optional `$i`
/// (`REP252`, also after a later `match $i isa! item;`), and under
/// `optional(..)` records the plan of the one-step spelling, which keeps
/// every account's row. Restocking only a cheap item filters the item
/// again, refused either way. Fails if a later step matches the item again
/// (`match isset $i;`), which drops the rows of accounts without one.
#[test]
fn a_later_step_writing_an_item_that_may_be_absent_writes_it_as_bound() {
    use type_bridge_contract::query_steps::optional;
    let account = Thing::exact(entity("account"));
    let item = Thing::exact(entity("item"));
    let order = Thing::exact(purchase_type());
    let order = order.and(order.links(buyer_role(), &account));
    let pen = Thing::get(
        entity("item"),
        attribute("item-id"),
        Value::literal(text("pen")),
    );
    let rows = select(vec![
        Column::Model(account.clone()),
        Column::Optional(item.clone()),
    ]);
    let orders = select(vec![
        Column::Model(account.clone()),
        Column::Optional(order.clone()),
    ]);
    let stock = owns(entity("item"), "stock");
    let (buy, _) = insert(
        purchase_type(),
        vec![],
        vec![(buyer_role(), account.clone()), (item_role(), item.clone())],
    );
    for (later, one_step) in [
        (
            plan(&[rows.clone(), item.set(vec![(stock.clone(), long(10))])]),
            rows.set(&item, vec![(stock.clone(), long(10))]),
        ),
        (
            plan(&[rows.clone(), item.unset(vec![stock.clone()])]),
            rows.unset(&item, vec![stock.clone()]),
        ),
        (plan(&[rows.clone(), item.delete()]), rows.delete(&item)),
        (
            plan(&[
                orders.clone(),
                order.step().link(&order, item_role(), &pen, false),
            ]),
            orders.link(&order, item_role(), &pen, false),
        ),
        (
            plan(&[
                orders.clone(),
                order.step().link(&order, buyer_role(), &account, true),
            ]),
            orders.link(&order, buyer_role(), &account, true),
        ),
        (
            plan(&[rows.clone(), item.step(), buy.clone()]),
            plan(&[rows.clone(), buy.clone()]),
        ),
    ] {
        let (later, one_step) = (later.count(), one_step.count());
        assert_eq!(refusal(&later), "query_plan_write_unbound_target");
        assert_eq!(bytes(&optional(&later)), bytes(&optional(&one_step)));
    }
    let cheap = item.and(
        item.field(attribute("price"))
            .compare(ValueComparator::Less, &long(5)),
    );
    rereads_the_optional_thing(&plan(&[rows, cheap.set(vec![(stock, long(10))])]).count());
}

/// A purchase whose only player is an item that may be absent: under
/// `optional(..)` it is inserted and the item attached where present, as
/// TypeDB runs `insert $b isa purchase; if { isset $i; } then { $b links
/// (item: $i); };`. On 3.16 a row without the item inserts a purchase with
/// no player, which TypeDB drops at commit. Fails if the library refuses
/// it.
#[test]
fn a_purchase_of_only_an_item_that_may_be_absent_is_inserted_optionally() {
    let account = Thing::exact(entity("account"));
    let item = Thing::exact(entity("item"));
    let low = item.and(
        item.field(attribute("stock"))
            .compare(ValueComparator::Less, &long(3)),
    );
    let rows = select(vec![Column::Model(account), Column::Optional(low.clone())]);
    let purchase_id = vec![(
        owns(purchase_type(), "purchase-id"),
        Value::literal(text("restock")),
    )];
    let (buy, _) = insert(purchase_type(), purchase_id, vec![(item_role(), low)]);
    writes_only_optionally(
        &plan(&[rows, buy]).count(),
        &["match", "select", "insert", "attach"],
    );
}

/// A gift purchase with no player at all, alone and once per account: as
/// TypeDB runs `insert $p isa purchase, has purchase-id "gift";`, each
/// answers its rows, and TypeDB drops the purchase at commit as it drops
/// any relation left without players (measured on 3.16). Fails if the
/// library refuses the insert.
#[test]
fn a_purchase_with_no_player_is_inserted_as_typedb_runs_it() {
    let gift = vec![(
        owns(purchase_type(), "purchase-id"),
        Value::literal(text("gift")),
    )];
    let (alone, _) = insert(purchase_type(), gift, vec![]);
    let per_account = plan(&[Thing::exact(entity("account")).step(), alone.clone()]);
    assert_eq!(stage_kinds(&build(&alone)), ["insert"]);
    assert_eq!(stage_kinds(&build(&per_account)), ["match", "insert"]);
}

/// Each buyer's purchases, a reduce grouped by the buyer: as TypeQL's
/// `reduce $n = count, $most = max($stock) groupby $account;` it keeps the
/// buyer and the two outputs, and every other handle ends there.
#[test]
fn a_reduce_stage_keeps_its_groups_and_outputs() {
    let account = Thing::exact(entity("account"));
    let item = Thing::exact(entity("item"));
    let purchase = Thing::exact(purchase_type());
    let purchase = purchase
        .and(purchase.links(buyer_role(), &account))
        .and(purchase.links(item_role(), &item));
    let stock = item.field(attribute("stock"));
    let per_buyer = purchase.step().reduce(
        vec![Value::thing(&account)],
        vec![(Reducer::Count, None), (Reducer::Max, Some(stock.clone()))],
    );
    let [bought, most] = <[Value; 2]>::try_from(per_buyer.outputs()).unwrap();
    let balance = owns(entity("account"), "balance");
    // The buyer who bought the most stocked item gets its purchase count
    // as its balance: an output is the sort key, the other the value
    // written on the group.
    let busiest = build(
        &per_buyer
            .sort(vec![(most.clone(), OrderDirection::Descending)])
            .limit(1)
            .set(&account, vec![(balance.clone(), bought.clone())]),
    );
    assert_eq!(
        stage_kinds(&busiest),
        ["match", "reduce", "sort", "limit", "update"]
    );
    let Some(Stage::Reduce {
        assignments,
        groups,
    }) = busiest
        .pipeline()
        .iter()
        .find(|stage| matches!(stage, Stage::Reduce { .. }))
    else {
        panic!("a reduce stage")
    };
    let Some(Stage::Update { sets }) = busiest.pipeline().last() else {
        panic!("an update")
    };
    assert_eq!(
        format!("{sets:?}"),
        format!(
            "{:?}",
            [type_bridge_contract::query_plan::Set::Field {
                optional: false,
                owner: groups[0],
                field: balance.clone(),
                operand: QueryOperand::Binding {
                    binding: assignments[0].assigned()
                },
            }]
        )
    );
    // The item is no group: named again it is matched afresh, as TypeDB
    // matches `match $item isa! item;` after the reduce.
    let afresh = build(&plan(&[per_buyer.clone(), item.step()]).count());
    assert_eq!(stage_kinds(&afresh), ["match", "reduce", "match"]);
    // The stock the reducer read ends at the reduce: read again it is
    // read afresh, on the item matched afresh.
    let restock = build(&plan(&[
        per_buyer.clone(),
        item.set(vec![(owns(entity("item"), "stock"), stock.clone())]),
    ]));
    assert_eq!(
        stage_kinds(&restock),
        ["match", "reduce", "match", "update"]
    );
    // An output is a variable of its reduce alone.
    assert_eq!(
        refusal(&account.set(vec![(balance, bought)])),
        "query_plan_reduce_dropped_binding"
    );
    // A read after a reduce is capped as any read, in TypeDB's order
    // (`reduce $c = count groupby $item; limit 100001;`). The answer's
    // `select` is its returned columns.
    let items = item.step().count();
    let n = items.outputs()[0].clone();
    let per_item = purchase
        .step()
        .reduce(vec![Value::thing(&item)], vec![(Reducer::Count, None)]);
    let c = per_item.outputs()[0].clone();
    for (step, stages) in [
        (
            plan(&[items.clone(), select(vec![Column::Value(n)])]),
            vec!["match", "reduce", "limit"],
        ),
        (
            plan(&[per_item.clone(), select(vec![Column::Model(item.clone())])]),
            vec!["match", "reduce", "limit"],
        ),
        (
            plan(&[
                per_item.clone(),
                select(vec![Column::Model(item.clone()), Column::Value(c.clone())]),
            ]),
            vec!["match", "reduce", "limit"],
        ),
        (
            per_item.distinct(),
            vec!["match", "reduce", "distinct", "limit"],
        ),
        // The item named again after the count is matched afresh.
        (
            plan(&[items, select(vec![Column::Model(item.clone())])]),
            vec!["match", "reduce", "match", "limit"],
        ),
        // A grouped reduce that ends the statement answers its groups as
        // rows, a group thing as its model, capped as above.
        (per_item.clone(), vec!["match", "reduce", "limit"]),
    ] {
        assert_eq!(stage_kinds(&build(&step)), stages, "{step:?}");
    }
    // `first` and `one` narrow a grouped reduce with a `limit` after it,
    // in TypeDB's order of the groups (`reduce $n = count groupby $item;
    // limit 1;`).
    for step in [per_item.first(), per_item.one()] {
        assert_eq!(stage_kinds(&build(&step)), ["match", "reduce", "limit"]);
    }
    assert_eq!(
        stage_kinds(&build(
            &per_item
                .sort(vec![(c.clone(), OrderDirection::Descending)])
                .first()
        )),
        ["match", "reduce", "sort", "limit"]
    );
    let per_tag = purchase.step().reduce(
        vec![item.field(attribute("tag"))],
        vec![(Reducer::Count, None)],
    );
    assert_eq!(
        stage_kinds(&build(&per_tag.first())),
        ["match", "match", "reduce", "limit"]
    );
    // A group thing of an optional column stays optional: its `try` is
    // kept in the terminal reduce and before a reduce stage, and TypeDB's
    // absent group answers (`try { $item_2 isa! item; ... }; reduce $n =
    // count groupby $item_2;`). Each `isa` of an item, by depth.
    let alike = Thing::exact(entity("item"));
    let alike = alike.and(
        alike
            .field(attribute("tag"))
            .compare(ValueComparator::Equal, &item.field(attribute("tag"))),
    );
    let per_alike = select(vec![
        Column::Model(item.clone()),
        Column::Optional(alike.clone()),
    ])
    .reduce(vec![Value::thing(&alike)], vec![(Reducer::Count, None)]);
    let isa_depths = |step: &Step| {
        patterns(&build(step))
            .into_iter()
            .filter(|(_, pattern)| matches!(pattern, QueryPattern::Isa { .. }))
            .map(|(depth, _)| depth)
            .collect::<Vec<_>>()
    };
    assert_eq!(isa_depths(&per_alike), [0, 1]);
    assert_eq!(
        isa_depths(&plan(&[per_alike, item.step()]).count()),
        [0, 1, 0]
    );
}

/// A later step that names a reduce's group thing again keeps its match
/// and conditions whatever ends the statement; only the thing's binding is
/// the kept variable. The shop cast: Pen 2 (red, blue), Mug 5 (red), Coke
/// 19. Grouped by the item (its tag count), then `item.and(price > 3)`:
/// TypeDB's `...groupby $item; match $item has price $p; $p > 3;` counts
/// 2, exists with `$p > 100` answers no row, sums the tag counts to 1, and
/// answers Mug and Coke as rows. Grouped by the optional alike item (Pen,
/// Mug and the absent group), then `alike.and(price > 3)`: counts 1, no row
/// above 100, sums 2, answers Mug. A bare `alike.step()` makes the alike
/// item required, as `match $item_2 isa! item;` after the reduce does:
/// counts 2. Each row lists the patterns of the match after the reduce.
#[test]
fn a_later_step_keeps_the_conditions_on_a_group_thing() {
    let item = Thing::exact(entity("item"));
    let price = |thing: &Thing, floor: i64| {
        thing.and(
            thing
                .field(attribute("price"))
                .compare(ValueComparator::Greater, &long(floor)),
        )
    };
    let per_item = item.step().reduce(
        vec![Value::thing(&item)],
        vec![(Reducer::Count, Some(item.field(attribute("tag"))))],
    );
    let tags = per_item.outputs()[0].clone();
    let alike = Thing::exact(entity("item"));
    let alike = alike.and(
        alike
            .field(attribute("tag"))
            .compare(ValueComparator::Equal, &item.field(attribute("tag"))),
    );
    let per_alike = select(vec![
        Column::Model(item.clone()),
        Column::Optional(alike.clone()),
    ])
    .reduce(vec![Value::thing(&alike)], vec![(Reducer::Count, None)]);
    let alikes = per_alike.outputs()[0].clone();
    let later = |step: &Step| {
        let plan = build(step);
        let reduce = plan
            .pipeline()
            .iter()
            .position(|stage| matches!(stage, Stage::Reduce { .. }))
            .expect("a reduce stage");
        plan.pipeline()[reduce..]
            .iter()
            .filter_map(|stage| match stage {
                Stage::Match { patterns } => Some(patterns),
                _ => None,
            })
            .flatten()
            .map(|pattern| match pattern {
                type_bridge_contract::query_plan::Pattern::Read(QueryPattern::Isa { .. }) => "isa",
                type_bridge_contract::query_plan::Pattern::Read(QueryPattern::Has { .. }) => "has",
                type_bridge_contract::query_plan::Pattern::Read(QueryPattern::Value { .. }) => {
                    "compare"
                }
                // A read's IID tie-break.
                type_bridge_contract::query_plan::Pattern::Let { .. } => "iid",
                other => panic!("unexpected pattern {other:?}"),
            })
            .collect::<Vec<_>>()
    };
    let required = |floor| plan(&[per_item.clone(), price(&item, floor).step()]);
    let optional = |floor| plan(&[per_alike.clone(), price(&alike, floor).step()]);
    let sum = |step: Step, output: &Value| {
        step.reduce(vec![], vec![(Reducer::Sum, Some(output.clone()))])
    };
    for (step, patterns) in [
        (required(3).count(), vec!["has", "compare"]),
        (required(100).exists(), vec!["has", "compare"]),
        (sum(required(3), &tags), vec!["has", "compare"]),
        (required(3), vec!["has", "compare"]),
        (optional(3).count(), vec!["isa", "has", "compare"]),
        (optional(100).exists(), vec!["isa", "has", "compare"]),
        (sum(optional(3), &alikes), vec!["isa", "has", "compare"]),
        (optional(3), vec!["isa", "has", "compare"]),
        (
            plan(&[per_alike.clone(), alike.step()]).count(),
            vec!["isa"],
        ),
        (plan(&[per_alike.clone(), alike.step()]), vec!["isa"]),
    ] {
        assert_eq!(later(&step), patterns, "{step:?}");
    }
}

/// The shop cast: Pen 2, Mug 5, Coke 19. Items dearer than some cheap item
/// (under 10) are the rows (Mug, Pen), (Coke, Pen), (Coke, Mug).
fn dearer_than_cheap() -> (Thing, Thing) {
    let cheap = Thing::exact(entity("item"));
    let cheap = cheap.and(
        cheap
            .field(attribute("price"))
            .compare(ValueComparator::Less, &long(10)),
    );
    let dearer = Thing::exact(entity("item"));
    let dearer = dearer.and(
        dearer
            .field(attribute("price"))
            .compare(ValueComparator::Greater, &cheap.field(attribute("price"))),
    );
    (cheap, dearer)
}

fn stage_kinds(plan: &QueryPlan) -> Vec<&'static str> {
    plan.pipeline()
        .iter()
        .map(|stage| match stage {
            Stage::Match { .. } => "match",
            Stage::Select { .. } => "select",
            Stage::Distinct => "distinct",
            Stage::Insert { .. } => "insert",
            Stage::Attach { .. } => "attach",
            Stage::Update { .. } => "update",
            Stage::Delete { .. } => "delete",
            Stage::Sort { .. } => "sort",
            Stage::Limit { .. } => "limit",
            Stage::Reduce { .. } => "reduce",
            Stage::Fetch(_) => "fetch",
            _ => "other",
        })
        .collect()
}

/// `select` keeps every row and only the handles it names; `distinct` then
/// removes rows equal on them. Each is recorded where the caller wrote it,
/// and nowhere else.
#[test]
fn select_and_distinct_are_recorded_where_they_are_written() {
    let (cheap, dearer) = dearer_than_cheap();
    let per_item = || select(vec![Column::Model(dearer.clone())]);
    let (purchase, _) = insert(purchase_type(), vec![], vec![(item_role(), dearer.clone())]);
    let selected = |plan: &QueryPlan| {
        plan.pipeline()
            .iter()
            .filter_map(|stage| match stage {
                Stage::Select { bindings } => Some(bindings.len()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    // A read answers a model per row; `distinct` after it compares whole
    // rows, cheap item included.
    assert_eq!(stage_kinds(&build(&dearer.step())), ["match", "limit"]);
    assert_eq!(
        stage_kinds(&build(&dearer.step().distinct())),
        ["match", "distinct", "limit"]
    );
    // After a `select` of the dearer item, a row per item.
    let items = build(&plan(&[dearer.step(), per_item().distinct()]));
    assert_eq!(
        stage_kinds(&items),
        ["match", "select", "distinct", "limit"]
    );
    // It keeps the dearer item alone.
    assert_eq!(selected(&items), [1]);
    assert_eq!(
        stage_kinds(&build(
            &plan(&[dearer.step(), per_item().distinct()]).count()
        )),
        ["match", "select", "distinct"]
    );
    // A `select` before a write keeps every row: a purchase per row.
    let per_row = build(&plan(&[dearer.step(), per_item(), purchase.clone()]));
    assert_eq!(stage_kinds(&per_row), ["match", "select", "insert"]);
    assert_eq!(selected(&per_row), [1]);
    // With `distinct`, a purchase per item.
    assert_eq!(
        stage_kinds(&build(&plan(&[
            dearer.step(),
            per_item().distinct(),
            purchase.clone()
        ]))),
        ["match", "select", "distinct", "insert"]
    );
    // After a write: the inserted rows, each one distinct.
    assert_eq!(
        stage_kinds(&build(&plan(&[dearer.step(), purchase.distinct()]))),
        ["match", "insert", "distinct"]
    );
    // A selected value is bound in the match and kept beside its item.
    let priced = build(&plan(&[
        dearer.step(),
        select(vec![
            Column::Model(dearer.clone()),
            Column::Value(dearer.field(attribute("price"))),
        ])
        .distinct()
        .count(),
    ]));
    assert_eq!(stage_kinds(&priced), ["match", "select", "distinct"]);
    assert_eq!(selected(&priced), [2]);
    // As the answer, `select` is the answer's columns: no stage of its own.
    assert_eq!(
        stage_kinds(&build(&plan(&[dearer.step(), per_item()]))),
        ["match", "limit"]
    );
    // A later step that reads a handle the `select` dropped matches it
    // afresh, as TypeQL binds a dropped name again in a later match: the
    // cheap items are every cheap item again, beside each dearer one.
    assert_eq!(
        stage_kinds(&build(&plan(&[dearer.step(), per_item(), cheap.step()]))),
        ["match", "select", "match", "limit"]
    );
    let (cheap_purchase, _) = insert(purchase_type(), vec![], vec![(item_role(), cheap)]);
    assert_eq!(
        stage_kinds(&build(&plan(&[dearer.step(), per_item(), cheap_purchase]))),
        ["match", "select", "match", "insert"]
    );
}

/// A value bound in scope is that binding wherever it is read again: an
/// answer column, a reduce input or a sort key after a `select` or a write
/// reads it as first read, also when a condition first read it, and
/// matches no thing again.
#[test]
fn a_value_in_scope_is_read_as_it_was_bound() {
    let account = Thing::exact(entity("account"));
    let score = account.field(attribute("score"));
    let scores = select(vec![Column::Value(score.clone())]).distinct();
    assert_eq!(
        stage_kinds(&build(&scores)),
        ["match", "select", "distinct", "limit"]
    );
    assert_eq!(
        stage_kinds(&build(&scores.count())),
        ["match", "select", "distinct"]
    );
    assert_eq!(
        stage_kinds(&build(
            &scores.sort(vec![(score.clone(), OrderDirection::Ascending)])
        )),
        ["match", "select", "distinct", "sort", "limit"]
    );
    // The sum after a raise adds the scores the raise read.
    let scored = account.and(account.has(attribute("score")));
    let raise = scored.set(vec![(
        field("score"),
        Value::arith(ArithOp::Add, score.clone(), long(1)),
    )]);
    let summed = build(&raise.reduce(vec![], vec![(Reducer::Sum, Some(score.clone()))]));
    assert_eq!(stage_kinds(&summed), ["match", "update", "reduce"]);
    let grouped = build(&raise.reduce(vec![score.clone()], vec![(Reducer::Count, None)]));
    assert_eq!(stage_kinds(&grouped), ["match", "update", "reduce"]);
    // The sum after a reset adds the scores the condition compared.
    let positive = account.and(score.compare(ValueComparator::Greater, &long(0)));
    let reset = positive.set(vec![(field("score"), long(0))]);
    let summed = build(&reset.reduce(vec![], vec![(Reducer::Sum, Some(score))]));
    assert_eq!(stage_kinds(&summed), ["match", "update", "reduce"]);
}

/// An optional column in a `select` that another step follows stays in its
/// `try`, and a collected column is not matched there: a `distinct` after
/// it, and a count of that, see the rows of the other columns.
#[test]
fn optional_and_collected_columns_before_another_step_keep_the_rows() {
    let (account, purchase) = account_purchases();
    let optional = select(vec![
        Column::Model(account.clone()),
        Column::Optional(purchase.clone()),
    ]);
    let counted = build(&optional.distinct().count());
    assert_eq!(stage_kinds(&counted), ["match", "select", "distinct"]);
    let tries = |plan: &QueryPlan| {
        patterns(plan)
            .iter()
            .filter(|(_, pattern)| matches!(pattern, QueryPattern::Try { .. }))
            .count()
    };
    assert_eq!(tries(&counted), 1);
    let distinct = optional.distinct().record().unwrap();
    assert!(
        matches!(&distinct.result, StepResult::Rows(columns) if matches!(
            columns.as_slice(),
            [_, ResultColumn::Model { optional: true, .. }]
        )),
        "{:?}",
        distinct.result
    );
    // A sort after the `select` stage reads the purchase's id in a `try`
    // of its own, as `select $a, $p; distinct; match try { $p has
    // purchase-id $id; }; sort $id;` does: no account without a purchase
    // drops out.
    let id = purchase.field(attribute("purchase-id"));
    let sorted = build(
        &optional
            .distinct()
            .sort(vec![(id, OrderDirection::Ascending)]),
    );
    assert_eq!(
        stage_kinds(&sorted),
        ["match", "select", "distinct", "match", "sort", "limit"]
    );
    let Stage::Match { patterns: later } = &sorted.pipeline()[3] else {
        panic!("a later match")
    };
    assert!(matches!(
        later.as_slice(),
        [type_bridge_contract::query_plan::Pattern::Read(
            QueryPattern::Try { .. }
        )]
    ));
    let collected = select(vec![Column::Model(account), Column::Collect(purchase)]);
    let counted = build(&collected.distinct().count());
    assert_eq!(stage_kinds(&counted), ["match", "select", "distinct"]);
    assert_eq!(stage_bindings(&counted.pipeline()[1]).len(), 1);
    assert!(!links_role(&counted, "buyer"));
    // With nothing else, the `try` alone makes one row, as `match try {
    // $p isa purchase; }; select $p;` does: counted after a `distinct`
    // stage, a statement of one stage.
    let only = select(vec![Column::Optional(Thing::exact(purchase_type()))]);
    assert_eq!(
        stage_kinds(&build(&only.distinct().count())),
        ["match", "select", "distinct"]
    );
}

/// Two sorts on an optional column's thing read both keys in its `try`,
/// as two keys of one sort do: no later match drops a row.
#[test]
fn two_sorts_on_an_optional_thing_read_their_keys_in_its_try() {
    let (account, purchase) = account_purchases();
    let id = || purchase.field(attribute("purchase-id"));
    let rows = select(vec![
        Column::Model(account),
        Column::Optional(purchase.clone()),
    ]);
    let two = build(
        &rows
            .sort(vec![(id(), OrderDirection::Ascending)])
            .sort(vec![(id(), OrderDirection::Descending)]),
    );
    assert_eq!(stage_kinds(&two), ["match", "sort", "sort", "limit"]);
}

/// Every account with its purchase and the purchase's id, a `select` that a
/// later `distinct` reads, counted. The id is read in the purchase's `try`,
/// as the answer reads it, so the purchase stays optional: an account
/// without one is still a row, as in TypeQL's `match $a isa account; try {
/// $p isa purchase, links (buyer: $a); try { $p has purchase-id $id; }; };
/// select $a, $p, $id;`. In whichever order the columns are written, the
/// patterns are the same.
#[test]
fn a_purchase_id_beside_a_purchase_that_may_be_absent_is_read_in_its_try() {
    let (account, purchase) = account_purchases();
    let id = purchase.field(attribute("purchase-id"));
    let counted = |columns| build(&select(columns).distinct().count());
    let rows = counted(vec![
        Column::Model(account.clone()),
        Column::Optional(purchase.clone()),
        Column::Value(id.clone()),
    ]);
    assert_eq!(stage_kinds(&rows), ["match", "select", "distinct"]);
    let depths: Vec<usize> = patterns(&rows)
        .into_iter()
        .filter(|(_, pattern)| match pattern {
            QueryPattern::Has { attribute_id, .. } => attribute_id == &attribute("purchase-id"),
            QueryPattern::Isa { type_id, .. } => type_id == &purchase_type(),
            _ => false,
        })
        .map(|(depth, _)| depth)
        .collect();
    assert_eq!(depths, [1, 2]);
    let id_first = counted(vec![
        Column::Value(id),
        Column::Model(account),
        Column::Optional(purchase),
    ]);
    assert_eq!(patterns(&id_first), patterns(&rows));
}

/// A count, an exists or a reduce of a read counts the rows the read
/// answers: a `select` followed only by sorts stays the read's answer, so
/// the sort key on the optional purchase is read in its `try`, as for the
/// rows, and none adds a `select` or a `distinct`. As a stage, the
/// `select` would close the `try`, and a later match of the key would drop
/// every account without a purchase.
#[test]
fn a_count_of_a_read_has_the_reads_match_and_sorts() {
    let (account, purchase) = account_purchases();
    let id = purchase.field(attribute("purchase-id"));
    let sorted = select(vec![Column::Model(account), Column::Optional(purchase)])
        .sort(vec![(id, OrderDirection::Ascending)]);
    let rows = build(&sorted);
    assert_eq!(stage_kinds(&rows), ["match", "sort", "limit"]);
    let key_in_try = patterns(&rows).iter().any(|(depth, pattern)| {
        *depth > 0
            && matches!(pattern, QueryPattern::Has { attribute_id, .. }
                if attribute_id == &attribute("purchase-id"))
    });
    assert!(key_in_try);
    for (step, kinds) in [
        (sorted.count(), vec!["match", "sort"]),
        (sorted.exists(), vec!["match", "sort"]),
        (
            sorted.reduce(vec![], vec![(Reducer::Count, None)]),
            vec!["match", "sort", "reduce"],
        ),
    ] {
        let counted = build(&step);
        assert_eq!(stage_kinds(&counted), kinds);
        assert_eq!(patterns(&counted), patterns(&rows));
    }
}

/// A count or an exists of a selection answers the tuples its rows answer:
/// a scalar column is read as for the rows, so a multi-valued field makes
/// a row per value in both, also after `distinct`. A collected column adds
/// no row: the rows collect it per outer row.
#[test]
fn a_count_of_a_selection_reads_its_scalar_columns() {
    let item = Thing::exact(entity("item"));
    let tagged = select(vec![
        Column::Model(item.clone()),
        Column::Value(item.field(attribute("tag"))),
    ]);
    for selection in [tagged.clone(), tagged.distinct()] {
        let rows = build(&selection);
        for step in [selection.count(), selection.exists()] {
            let counted = build(&step);
            assert_eq!(
                patterns(&counted),
                patterns(&rows),
                "{:?}",
                counted.pipeline()
            );
        }
    }
    let (account, purchase) = account_purchases();
    let collected = select(vec![Column::Model(account), Column::Collect(purchase)]);
    let counted = build(&collected.count());
    assert_eq!(stage_kinds(&counted), ["match"]);
    assert_eq!(patterns(&counted).len(), 1, "{:?}", counted.pipeline());
}

/// A window bounds the rows a selection answers, and its count and exists
/// count the same rows: a multi-valued column is read before the window,
/// collected members after it, and `distinct` keeps a row without the
/// value. An intermediate select keeps its meaning.
#[test]
fn a_window_and_distinct_bound_the_rows_a_selection_counts() {
    use type_bridge_contract::value::Cardinality;
    let mut facts = schema_facts();
    facts.push(SchemaFact::Annotation(
        AnnotationFact::new(
            AnnotationFactId::new(
                AnnotationSubjectId::Owns(owns(entity("account"), "balance")),
                AnnotationKindId::Card,
            ),
            SchemaAnnotationValue::Cardinality(Cardinality::new(0, None).unwrap()),
        )
        .unwrap(),
    ));
    let declared = declare(facts);
    let built = |step: &Step| {
        step.record()
            .unwrap()
            .builder
            .build(&declared, semantics())
            .unwrap()
    };
    // The stage index of the first pattern for which `found` holds.
    let stage_of = |plan: &QueryPlan, found: &dyn Fn(&QueryPattern) -> bool| {
        plan.pipeline().iter().position(|stage| {
            matches!(stage, Stage::Match { patterns } if patterns.iter().any(|pattern| matches!(
                pattern,
                type_bridge_contract::query_plan::Pattern::Read(read)
                    if found(read) || matches!(read, QueryPattern::Try { patterns } if patterns.iter().any(found))
            )))
        })
    };
    let balance = |pattern: &QueryPattern| matches!(pattern, QueryPattern::Has { attribute_id, .. } if attribute_id == &attribute("balance"));
    let member = |pattern: &QueryPattern| matches!(pattern, QueryPattern::Isa { type_id, .. } if type_id == &purchase_type());
    let window = |plan: &QueryPlan| {
        plan.pipeline()
            .iter()
            .position(|stage| matches!(stage, Stage::Offset { .. } | Stage::Limit { .. }))
            .unwrap()
    };
    let (account, purchase) = account_purchases();
    let id = account.field(attribute("id"));
    let held = account.field(attribute("balance"));
    let sorted = vec![(id.clone(), OrderDirection::Ascending)];
    let multi = select(vec![
        Column::Model(account.clone()),
        Column::Value(held.clone()),
    ]);
    let mixed = select(vec![
        Column::Value(id),
        Column::Value(held),
        Column::Collect(purchase),
    ]);
    for selection in [
        multi.limit(1),
        multi.offset(1),
        multi.sort(sorted.clone()).limit(2),
    ] {
        for step in [selection.clone(), selection.count(), selection.exists()] {
            let plan = built(&step);
            assert!(
                stage_of(&plan, &balance).unwrap() < window(&plan),
                "{:?}",
                plan.pipeline()
            );
        }
    }
    for selection in [mixed.limit(1), mixed.sort(sorted).limit(2)] {
        let rows = built(&selection);
        assert!(
            stage_of(&rows, &balance).unwrap() < window(&rows),
            "{:?}",
            rows.pipeline()
        );
        assert!(
            stage_of(&rows, &member).unwrap() > window(&rows),
            "{:?}",
            rows.pipeline()
        );
        let counted = built(&selection.count());
        assert!(stage_of(&counted, &balance).unwrap() < window(&counted));
        assert_eq!(stage_of(&counted, &member), None);
    }
    // `distinct` merges rows equal on their columns: the account the
    // purchases join must be a column, and its select keeps only the
    // columns. A count or exists, which reads no members, is refused too.
    let merged = mixed.distinct();
    for step in [merged.clone(), merged.count(), merged.exists()] {
        assert_eq!(refusal(&step), "query_plan_step_collect_scope");
    }
    let (_, bought) = account_purchases();
    let shown = select(vec![
        Column::Model(account.clone()),
        Column::Value(account.field(attribute("balance"))),
        Column::Collect(bought),
    ])
    .distinct();
    built(&shown.count());
    built(&shown.exists());
    let shown = built(&shown);
    assert!(
        shown
            .pipeline()
            .iter()
            .any(|stage| matches!(stage, Stage::Select { bindings } if bindings.len() == 2)),
        "{:?}",
        shown.pipeline()
    );
    // A sort key that is a column sorts by its cell: read in a `try`,
    // before the sort, and only once, so no row is added or dropped.
    let balance_reads = |plan: &QueryPlan| {
        patterns(plan)
            .iter()
            .filter(|(_, pattern)| balance(pattern))
            .map(|(depth, _)| *depth)
            .collect::<Vec<_>>()
    };
    for direction in [OrderDirection::Ascending, OrderDirection::Descending] {
        let key = vec![(account.field(attribute("balance")), direction)];
        for sorted in [
            multi.sort(key.clone()),
            multi.distinct().sort(key.clone()),
            multi.sort(key.clone()).distinct(),
        ] {
            for step in [sorted.clone(), sorted.count(), sorted.exists()] {
                let plan = built(&step);
                assert_eq!(balance_reads(&plan), [1], "{:?}", plan.pipeline());
                let sort = plan
                    .pipeline()
                    .iter()
                    .position(|stage| matches!(stage, Stage::Sort { .. }))
                    .unwrap();
                assert!(stage_of(&plan, &balance).unwrap() < sort);
            }
        }
    }
    // A key that is not a column binds where the sort is written. Under
    // `distinct` it reads a thing a column shows, and rows equal on the
    // columns are merged after it.
    let by_balance = vec![(
        account.field(attribute("balance")),
        OrderDirection::Ascending,
    )];
    let unshown = select(vec![Column::Value(account.field(attribute("id")))]);
    for step in [
        unshown.sort(by_balance.clone()).distinct(),
        unshown.distinct().sort(by_balance.clone()),
    ] {
        for step in [step.clone(), step.count(), step.exists()] {
            assert_eq!(refusal(&step), "query_plan_step_collect_scope");
        }
    }
    // Without `distinct`, the key keeps the general sort rule.
    built(&unshown.sort(by_balance.clone()));
    let accounts = select(vec![Column::Model(account.clone())]);
    let merged = built(&accounts.sort(by_balance.clone()).distinct());
    let kinds = stage_kinds(&merged);
    let sort = kinds.iter().position(|kind| *kind == "sort").unwrap();
    assert_eq!(
        kinds[sort + 1..sort + 3],
        ["select", "distinct"],
        "{kinds:?}"
    );
    assert_eq!(
        balance_reads(&built(&accounts.distinct().sort(by_balance))),
        [0]
    );
    // After an intermediate `select`, the window still follows the
    // multi-valued read and precedes the members.
    for intermediate in [
        select(vec![Column::Model(account.clone())]),
        select(vec![Column::Model(account.clone())]).distinct(),
    ] {
        let rows = built(&plan(&[intermediate, mixed.limit(1)]));
        assert!(
            stage_of(&rows, &balance).unwrap() < window(&rows),
            "{:?}",
            rows.pipeline()
        );
        assert!(
            stage_of(&rows, &member).unwrap() > window(&rows),
            "{:?}",
            rows.pipeline()
        );
    }
    // An intermediate select keeps its meaning before any other step: the
    // value it keeps is bound with a required `has`.
    for later in [account.step(), select(vec![Column::Model(account.clone())])] {
        let kept = built(&plan(&[multi.clone(), later]));
        assert!(
            patterns(&kept)
                .iter()
                .any(|(depth, pattern)| *depth == 0 && balance(pattern)),
            "{:?}",
            kept.pipeline()
        );
    }
    // A collected column alone has no row to hold its members.
    let (_, alone) = account_purchases();
    assert_eq!(
        refusal(&select(vec![Column::Collect(alone)])),
        "query_plan_step_collect_scope"
    );
    let unique = multi.distinct();
    for step in [unique.clone(), unique.count(), unique.limit(1)] {
        let plan = built(&step);
        assert!(
            patterns(&plan)
                .iter()
                .any(|(depth, pattern)| *depth == 1 && balance(pattern)),
            "{:?}",
            plan.pipeline()
        );
    }
}

/// A value handle live at the `collect` is the row's value: a member
/// condition that reads it (here the same handle as a column) compares with
/// the row's cell, while a fresh read of the field reads it from its thing.
/// With `distinct`, what the members read from the row must be shown: the
/// shared column's value is, so it is allowed; a fresh read reads the thing
/// no column shows, and a live value no column holds is not shown, so both
/// are refused, for rows, count and exists alike. Single-valued (`score`)
/// and multi-valued (`balance`).
#[test]
fn a_member_compares_with_a_row_value_a_column_shares() {
    use type_bridge_contract::value::Cardinality;
    let mut facts = schema_facts();
    facts.push(SchemaFact::Annotation(
        AnnotationFact::new(
            AnnotationFactId::new(
                AnnotationSubjectId::Owns(owns(entity("account"), "balance")),
                AnnotationKindId::Card,
            ),
            SchemaAnnotationValue::Cardinality(Cardinality::new(0, None).unwrap()),
        )
        .unwrap(),
    ));
    let declared = declare(facts);
    // The plan, or the refusal's code and message.
    let outcome = |step: &Step| {
        step.record()
            .and_then(|recorded| recorded.builder.build(&declared, semantics()))
            .map_err(|error| (error.code().as_str().to_owned(), error.to_string()))
    };
    let account = Thing::exact(entity("account"));
    let other = Thing::exact(entity("account"));
    for name in ["score", "balance"] {
        let member = |value: &Value| {
            Column::Collect(
                other.and(
                    other
                        .field(attribute(name))
                        .compare(ValueComparator::Equal, value),
                ),
            )
        };
        let value = account.field(attribute(name));
        let shared = select(vec![Column::Value(value.clone()), member(&value)]);
        let fresh = select(vec![
            Column::Value(account.field(attribute(name))),
            member(&account.field(attribute(name))),
        ]);
        // Read by the account's own condition, live at the `collect`, but
        // no column.
        let kept = account.and(value.compare(ValueComparator::Greater, &long(0)));
        let hidden = select(vec![Column::Model(kept), member(&value)]);
        // The members compare with the column's binding, read in no `try`
        // of theirs.
        let plan = outcome(&shared).unwrap();
        let (cell, compared) =
            patterns(&plan)
                .iter()
                .fold(
                    (None, None),
                    |(cell, compared), (depth, pattern)| match pattern {
                        QueryPattern::Has { attribute, .. } if *depth == 1 && cell.is_none() => {
                            (Some(*attribute), compared)
                        }
                        QueryPattern::Value {
                            right: QueryOperand::Binding { binding },
                            ..
                        } => (cell, Some(*binding)),
                        _ => (cell, compared),
                    },
                );
        assert_eq!(cell, compared, "{name}: {:?}", plan.pipeline());
        for step in [shared.clone(), fresh.clone(), hidden.clone()] {
            for step in [step.clone(), step.count(), step.exists()] {
                assert!(outcome(&step).is_ok(), "{name}");
            }
        }
        let unique = shared.distinct();
        for step in [unique.clone(), unique.count(), unique.exists()] {
            assert!(outcome(&step).is_ok(), "{name}");
        }
        for (step, names) in [
            (fresh.distinct(), "account `$account`"),
            (hidden.distinct(), "value column"),
        ] {
            for step in [step.clone(), step.count(), step.exists()] {
                let (code, message) = outcome(&step).unwrap_err();
                assert_eq!(code, "query_plan_step_collect_scope", "{name}");
                assert!(message.contains(names), "{name}: {message}");
            }
        }
    }
}

/// A sort written after `distinct` binds its key, and every value the key
/// reads, in the row the members read: shared with a member condition and
/// no column, rows equal on the columns could carry different lists, so it
/// is refused for rows, count and exists, and in a write selection. As a
/// value column too, the value is shown, and it builds.
#[test]
fn a_sort_after_distinct_binds_a_row_value_the_members_read() {
    let account = Thing::exact(entity("account"));
    let other = Thing::exact(entity("account"));
    let outcome = |step: &Step| {
        step.record()
            .and_then(|recorded| recorded.builder.build(&schema(), semantics()))
            .map_err(|error| error.code().as_str().to_owned())
    };
    let value = account.field(attribute("balance"));
    let member = Column::Collect(
        other.and(
            other
                .field(attribute("balance"))
                .compare(ValueComparator::Less, &value),
        ),
    );
    // The key itself, and expressions that read it.
    for key in [
        value.clone(),
        Value::arith(ArithOp::Add, value.clone(), long(1)),
        value.required(),
    ] {
        let sorted = |columns: Vec<Column>| {
            select(columns)
                .distinct()
                .sort(vec![(key.clone(), OrderDirection::Ascending)])
        };
        let hidden = sorted(vec![Column::Model(account.clone()), member.clone()]);
        let shown = sorted(vec![
            Column::Model(account.clone()),
            Column::Value(value.clone()),
            member.clone(),
        ]);
        let written = plan(&[
            account.set(vec![(owns(entity("account"), "score"), long(1))]),
            hidden.clone(),
        ]);
        for step in [hidden.clone(), hidden.count(), hidden.exists(), written] {
            assert_eq!(
                outcome(&step).unwrap_err(),
                "query_plan_step_collect_scope",
                "{key:?}"
            );
        }
        for step in [shown.clone(), shown.count(), shown.exists()] {
            assert!(outcome(&step).is_ok(), "{key:?}");
        }
    }
}

/// A value first read inside an earlier `not` or `or`, once or twice, and
/// read again by a member is one variable, bound at the top level of the
/// match that first reads it. A count or exists reads no members, yet binds
/// the handle there too, so it counts the rows the selection answers.
#[test]
fn a_count_binds_a_handle_where_the_rows_do() {
    let account = Thing::exact(entity("account"));
    let (first, second) = (
        Thing::exact(entity("account")),
        Thing::exact(entity("account")),
    );
    let value = account.field(attribute("score"));
    let member = |thing: &Thing| {
        Column::Collect(
            thing.and(
                thing
                    .field(attribute("score"))
                    .compare(ValueComparator::Equal, &value),
            ),
        )
    };
    let is = |number| value.compare(ValueComparator::Equal, &long(number));
    let balance = || {
        account
            .field(attribute("balance"))
            .compare(ValueComparator::Equal, &long(5))
    };
    let earlier = [
        is(5).not(),
        Condition::any(vec![is(5), balance()]),
        // Read twice in one block, the count's own reads would bind the
        // handle inside it.
        Condition::any(vec![is(5), is(6)]).not(),
        Condition::any(vec![
            Condition::all(vec![is(5).not(), is(6).not()]),
            balance(),
        ]),
    ];
    for condition in earlier {
        for columns in [
            vec![Column::Model(account.clone()), member(&first)],
            vec![
                Column::Model(account.clone()),
                member(&first),
                member(&second),
            ],
        ] {
            let rows = plan(&[account.and(condition.clone()).step(), select(columns)]);
            let leading = build(&rows).pipeline()[0].clone();
            for step in [rows.count(), rows.exists()] {
                assert_eq!(build(&step).pipeline()[0], leading, "{step:?}");
            }
        }
    }
}

/// A value no column holds, read by two collected columns' members, is
/// read in each member's `try`, as fresh reads are: one read lifted out of
/// both would be required, and drop the rows without the value.
#[test]
fn two_collected_columns_read_a_shared_value_each_in_its_try() {
    let account = Thing::exact(entity("account"));
    let (first, second) = (
        Thing::exact(entity("account")),
        Thing::exact(entity("account")),
    );
    let member = |thing: &Thing, value: &Value| {
        Column::Collect(
            thing.and(
                thing
                    .field(attribute("score"))
                    .compare(ValueComparator::Equal, value),
            ),
        )
    };
    let rows = |a: &Value, b: &Value| {
        select(vec![
            Column::Model(account.clone()),
            member(&first, a),
            member(&second, b),
        ])
    };
    let value = account.field(attribute("score"));
    let shared = build(&rows(&value, &value));
    let fresh = build(&rows(
        &account.field(attribute("score")),
        &account.field(attribute("score")),
    ));
    assert_eq!(
        shared.canonical_bytes().unwrap(),
        fresh.canonical_bytes().unwrap()
    );
    assert!(
        patterns(&shared)
            .iter()
            .all(|(depth, pattern)| *depth == 1 || !matches!(pattern, QueryPattern::Has { .. })),
        "{:?}",
        shared.pipeline()
    );
}

/// A refusal names the thing it needs by its variable, so with two things
/// of one type it asks for the one no column shows, not the one selected.
#[test]
fn a_refusal_names_which_of_two_things_of_one_type_it_needs() {
    let shown = Thing::exact(entity("account"));
    let missing = Thing::exact(entity("account"));
    let purchase = Thing::exact(purchase_type());
    let purchase = purchase.and(purchase.links(buyer_role(), &missing));
    let message = |step: &Step| {
        let error = match step.record() {
            Ok(recorded) => recorded.builder.build(&schema(), semantics()).unwrap_err(),
            Err(error) => error,
        };
        assert_eq!(error.code().as_str(), "query_plan_step_collect_scope");
        error.to_string()
    };
    let collected = plan(&[
        cross(&shown, &missing),
        select(vec![
            Column::Model(shown.clone()),
            Column::Collect(purchase),
        ])
        .distinct(),
    ]);
    let sorted = plan(&[
        cross(&shown, &missing),
        select(vec![Column::Model(shown.clone())])
            .sort(vec![(
                missing.field(attribute("score")),
                OrderDirection::Ascending,
            )])
            .distinct(),
    ]);
    for step in [collected, sorted] {
        let message = message(&step);
        assert!(message.contains("account `$account_2`"), "{message}");
        assert!(!message.contains("`$account`"), "{message}");
    }
    // Dropped by an earlier select, the thing has no variable the plan
    // still uses: the message names that select instead.
    let dropped = plan(&[
        cross(&shown, &missing),
        select(vec![Column::Model(shown.clone())]),
        select(vec![Column::Model(shown.clone())])
            .sort(vec![(
                missing.field(attribute("score")),
                OrderDirection::Ascending,
            )])
            .distinct(),
    ]);
    let message = message(&dropped);
    assert!(
        message.contains("account (dropped by an earlier select)"),
        "{message}"
    );
    assert!(!message.contains('$'), "{message}");
}

/// After a `select`, a kept thing's rows still satisfy its conditions: a
/// new refinement named later adds only its own, and a multi-valued field
/// its first refinement bound does not multiply the rows again.
#[test]
fn a_kept_things_conditions_are_not_emitted_again() {
    let account = Thing::exact(entity("account"));
    let scored = account.and(account.has(attribute("score")));
    let keyed = scored.and(account.has(attribute("id")));
    let statement = build(
        &plan(&[
            scored.step(),
            select(vec![Column::Model(account.clone())]),
            keyed.step(),
        ])
        .count(),
    );
    assert_eq!(stage_kinds(&statement), ["match", "select", "match"]);
    let Stage::Match { patterns } = &statement.pipeline()[2] else {
        panic!("a later match")
    };
    assert_eq!(patterns.len(), 1, "{patterns:?}");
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
}

fn account_update_with_purchases() -> QueryPlan {
    let (account, purchase) = account_purchases();
    build(&plan(&[
        account.set(vec![(owns(entity("account"), "balance"), long(0))]),
        select(vec![Column::Model(account), Column::Collect(purchase)]),
    ]))
}

#[test]
fn a_write_collects_the_members_of_each_row_in_place() {
    use type_bridge_contract::query_plan::{PlanSpec, decode_query_plan};

    let written = account_update_with_purchases();
    let bytes = written.canonical_bytes().unwrap();
    let decoded = decode_query_plan(&bytes, &schema()).unwrap();
    assert_eq!(decoded.canonical_bytes().unwrap(), bytes);
    assert!(
        decoded
            .required_capabilities()
            .iter()
            .any(|id| id.as_str() == "query.fetch.collections")
    );
    let QueryOutput::Rows { columns } = decoded.output() else {
        panic!()
    };
    assert_eq!(decoded.collected_bindings(), &[columns[1]]);
    assert!(matches!(
        decoded.pipeline(),
        [.., Stage::Match { .. }, Stage::Collect { .. }]
    ));
    let mut spec = PlanSpec {
        bindings: decoded.bindings().to_vec(),
        inputs: decoded.inputs().to_vec(),
        given_rows: decoded.given_rows().map(<[_]>::to_vec),
        operation: decoded.operation(),
        pipeline: decoded.pipeline().to_vec(),
        output: decoded.output().clone(),
        managed_semantics: semantics(),
        functions: vec![],
    };
    let refused = |spec| {
        let error = QueryPlan::new(spec, &schema()).unwrap_err();
        assert_eq!(error.code().as_str(), "query_plan_step_collect_scope");
    };
    spec.pipeline.push(Stage::Distinct);
    refused(spec.clone());
    spec.pipeline.pop();
    for bindings in [vec![], vec![columns[0]], vec![columns[1]; 2]] {
        *spec.pipeline.last_mut().unwrap() = Stage::Collect { bindings };
        refused(spec.clone());
    }
}

#[test]
fn collected_write_rows_require_typed_bounded_member_evidence() {
    use type_bridge_contract::query_remote::{CollectedThing, RemoteValue, StagedAnswer};

    let plan = account_update_with_purchases();
    let account = RemoteValue::Thing {
        iid: "0x11".to_owned(),
        type_id: entity("account"),
    };
    let good = CollectedThing {
        iid: "0x31".to_owned(),
        type_id: purchase_type(),
    };
    let answer = |cell| StagedAnswer::Rows {
        rows: vec![vec![account.clone(), cell]],
    };
    let list = |members| RemoteValue::Collection { members };
    answer(list(vec![])).validate_for(&plan).unwrap();
    let two = answer(list(vec![
        good.clone(),
        CollectedThing {
            iid: "0x32".to_owned(),
            ..good.clone()
        },
    ]));
    two.validate_for(&plan).unwrap();
    assert_eq!(two.resource_counts(), [3, 0, 4, 0]);
    assert_eq!(two.item_count(), 3);
    let mut items = 0;
    assert_eq!(
        two.charge_items(&mut items, 2).unwrap_err().code().as_str(),
        "processed_item_limit"
    );
    for invalid in [
        answer(account.clone()),
        answer(RemoteValue::Absent),
        answer(list(vec![CollectedThing {
            iid: "unknown".to_owned(),
            ..good.clone()
        }])),
        answer(list(vec![CollectedThing {
            type_id: entity("account"),
            ..good.clone()
        }])),
        StagedAnswer::Rows {
            rows: vec![vec![list(vec![]), list(vec![good])]],
        },
    ] {
        assert_eq!(
            invalid.validate_for(&plan).unwrap_err().code().as_str(),
            "query_remote_answer_kind"
        );
    }
}

#[test]
fn a_collected_columns_literal_is_a_parameter() {
    // The members' later match, after the window, compares to the plan's
    // input itself: no `select` drops it before that match.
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
    assert!(text.contains("Input"), "{text}");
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

/// A select of only optional, collected or thingless columns answers one
/// row, as TypeDB 3.16 does for `match try { $i isa item, has code "nope";
/// }; select $i;` (one row, `$i` absent) and `match let $v = 1; select
/// $v;` (one row, 1): the library adds no thing to make rows, so the
/// leading match holds only `try` blocks and `let`s. Constants alone are
/// counted, tested, narrowed, made distinct and windowed as TypeDB runs
/// `match let $value = 1; select $value;` with `reduce $n = count;` (1),
/// `limit 1;` or `distinct;` after it: one `let`, then the window.
#[test]
fn a_select_without_a_required_thing_answers_the_rows_its_try_makes() {
    use type_bridge_contract::query_plan::Pattern;
    let p = Thing::exact(entity("account"));
    let other = Thing::exact(entity("item"));
    let opt = Column::Optional(p.clone());
    let score = Column::Value(p.field(attribute("score")));
    let collect = Column::Collect(other.clone());
    let one = || select(vec![Column::Value(long(1))]);
    let leading = |plan: &QueryPlan| match &plan.pipeline()[0] {
        Stage::Match { patterns } => patterns
            .iter()
            .map(|pattern| match pattern {
                Pattern::Read(QueryPattern::Try { .. }) => "try",
                Pattern::Let { .. } => "let",
                _ => "required",
            })
            .collect::<Vec<_>>(),
        _ => panic!("a leading match"),
    };
    for columns in [
        vec![opt.clone()],
        vec![opt.clone(), collect.clone()],
        vec![opt.clone(), score.clone()],
        vec![score, opt.clone()],
        vec![opt.clone(), Column::Optional(other)],
        vec![collect, Column::Value(long(1))],
    ] {
        let plan = build(&select(columns));
        assert!(
            leading(&plan)
                .iter()
                .all(|pattern| *pattern == "try" || *pattern == "let"),
            "{:?}",
            leading(&plan)
        );
    }
    assert_eq!(leading(&build(&select(vec![opt]))), ["try"]);
    assert_eq!(leading(&build(&one())), ["let"]);
    assert_eq!(stage_kinds(&build(&one())), ["match"]);
    for (step, operation) in [
        (one().count(), Operation::Count),
        (one().exists(), Operation::Exists),
    ] {
        let plan = build(&step);
        assert_eq!(leading(&plan), ["let"]);
        assert_eq!(stage_kinds(&plan), ["match"]);
        assert_eq!(plan.operation(), operation);
    }
    for (step, kinds) in [
        (one().first(), vec!["match", "limit"]),
        (one().one(), vec!["match", "limit"]),
        (one().limit(1), vec!["match", "limit"]),
        (one().distinct(), vec!["match", "select", "distinct"]),
    ] {
        let plan = build(&step);
        assert_eq!(leading(&plan), ["let"]);
        assert_eq!(stage_kinds(&plan), kinds);
    }
}

#[test]
fn an_optional_model_breaks_ties_by_its_iid_in_a_try_and_keeps_its_window() {
    // Selected or sorted, the purchase's field is read where the purchase
    // is matched, so the purchase stays optional and the value is absent
    // with it, or without it.
    let (account, purchase) = account_purchases();
    let id = purchase.field(attribute("purchase-id"));
    let optional_only = select(vec![Column::Optional(purchase.clone())])
        .sort(vec![(id.clone(), OrderDirection::Ascending)]);
    // The account mentioned only inside the optional purchase is matched
    // inside its try, with the sort key.
    let only = build(&optional_only);
    assert_eq!(stage_kinds(&only), ["match", "sort", "limit"]);
    assert!(
        patterns(&only)
            .iter()
            .all(|(depth, pattern)| *depth > 0 || matches!(pattern, QueryPattern::Try { .. }))
    );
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
    // Sorted by the account's score, ties broken: the tie-break's match
    // binds the account's IID, and the purchase's in a `try`, so an
    // account without a purchase keeps its row, its IID absent (it sorts
    // first, as TypeDB sorts an absent value).
    use type_bridge_contract::query_plan::Pattern;
    let tied = select(vec![
        Column::Model(account.clone()),
        Column::Optional(purchase.clone()),
    ])
    .sort(vec![(
        account.field(attribute("score")),
        OrderDirection::Ascending,
    )])
    .tie_break();
    let built = build(&tied);
    let QueryOutput::Rows { columns } = built.output() else {
        panic!("selected rows")
    };
    let tie_break = built
        .pipeline()
        .iter()
        .position(|stage| matches!(stage, Stage::Sort { .. }))
        .and_then(|sort| built.pipeline().get(sort - 1));
    let Some(Stage::Match { patterns }) = tie_break else {
        panic!("the tie-break's match: {:#?}", built.pipeline());
    };
    assert!(
        matches!(patterns.as_slice(), [
            Pattern::Let { expr: Expr::Iid { binding: account }, .. },
            Pattern::Read(QueryPattern::Try { patterns: tried }),
        ] if *account == columns[0] && matches!(tried.as_slice(), [
            QueryPattern::Let { expr: Expr::Iid { binding: purchase }, .. },
        ] if *purchase == columns[1])),
        "{:#?}",
        built.pipeline()
    );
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
    // A thing named again after its delete is matched afresh, as TypeQL
    // binds the name again in a later match: the buyer's condition reads
    // the item, so the items that are left join the buyer's match.
    let deleted = plan(&[
        item.delete(),
        buyer.set(vec![(owns(entity("account"), "balance"), long(0))]),
        select(vec![Column::Model(item), Column::Model(buyer)]),
    ]);
    assert_eq!(
        stage_kinds(&build(&deleted)),
        ["match", "delete", "match", "update"]
    );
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
    let row = |id: &str| vec![(owns(entity("item"), "item-id"), Value::literal(text(id)))].into();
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
    // Its count and exists answer the rows written, read nothing back and
    // keep the rows as given.
    for (counted, result) in [
        (rows.count(), StepResult::Count),
        (rows.exists(), StepResult::Exists),
    ] {
        let recorded = counted.record().unwrap();
        assert_eq!((recorded.result, recorded.models), (result, Models::None));
    }
    // Joined with another step, narrowed, or read by a later step after its
    // count, it is refused.
    let (item, _) = purchase_things();
    for joined in [
        plan(&[
            rows.clone(),
            item.set(vec![(owns(entity("item"), "stock"), long(1))]),
        ]),
        rows.first(),
        rows.count().count(),
        plan(&[rows.count(), item.step()]),
    ] {
        assert_eq!(refusal(&joined), "query_plan_step_rows_alone");
    }
    // A field that is not a literal is refused.
    let read = insert_many(
        entity("item"),
        vec![
            vec![(
                owns(entity("item"), "stock"),
                item.field(attribute("stock")),
            )]
            .into(),
        ],
    );
    assert_eq!(refusal(&read), "query_plan_step_rows_literal");
}

/// Purchases written as rows run in the caller's order, as the rows would
/// run one by one in raw TypeQL: consecutive rows whose statements differ
/// only in their literals are one statement of `given` rows, and any other
/// row starts a statement, so a row sees what the rows before it wrote.
#[test]
fn relation_rows_are_statements_in_row_order() {
    use type_bridge_contract::query_steps::{Row, insert_many, put_many};
    use type_bridge_contract::split::SplitLimits;
    let account = |id| Thing::get(entity("account"), attribute("id"), Value::literal(text(id)));
    let item = |id| {
        Thing::get(
            entity("item"),
            attribute("item-id"),
            Value::literal(text(id)),
        )
    };
    let pinned = |iid| {
        let account = Thing::exact(entity("account"));
        account.and(
            account
                .iid()
                .compare(ValueComparator::Equal, &Value::literal(text(iid))),
        )
    };
    let purchase = |id: &str, buyer: Option<Thing>, bought: Thing| Row {
        fields: vec![(
            owns(purchase_type(), "purchase-id"),
            Value::literal(text(id)),
        )],
        players: buyer
            .map(|buyer| (buyer_role(), buyer))
            .into_iter()
            .chain([(item_role(), bought)])
            .collect(),
    };
    // The purchase ids each statement sends, statement by statement.
    let sent = |step: Step| -> Vec<Vec<String>> {
        let built = step
            .record()
            .unwrap()
            .builder
            .build_plans(&schema(), semantics(), false, SplitLimits::CANONICAL)
            .unwrap();
        built
            .plans()
            .iter()
            .map(|plan| {
                let column = plan
                    .inputs()
                    .iter()
                    .position(|input| input.public_name().as_str().contains("purchase"))
                    .unwrap();
                plan.given_rows()
                    .unwrap()
                    .iter()
                    .map(|row| match &row.values()[column] {
                        Some(CanonicalValue::String(id)) => id.as_str().to_owned(),
                        other => panic!("a purchase id, not {other:?}"),
                    })
                    .collect()
            })
            .collect()
    };
    // Jack's Coke and Danial's Pen are one statement. The walk-in Mug has
    // no buyer, a statement of its own, and Mina's Pen, though it reads
    // like the first two, comes after the Mug and so runs after it.
    let shop = vec![
        purchase("jack-coke", Some(account("jack")), item("Coke")),
        purchase("danial-pen", Some(account("danial")), item("Pen")),
        purchase("walk-in-mug", None, item("Mug")),
        purchase("mina-pen", Some(account("mina")), item("Pen")),
    ];
    let in_order = [
        vec!["jack-coke", "danial-pen"],
        vec!["walk-in-mug"],
        vec!["mina-pen"],
    ];
    assert_eq!(sent(insert_many(purchase_type(), shop.clone())), in_order);
    assert_eq!(sent(put_many(purchase_type(), shop)), in_order);
    // TypeQL takes no IID as a given value, so a buyer named by IID stays
    // in the statement: Jack's two purchases by his IID are one statement,
    // Danial's by his another.
    let jack = "0x1e00000000000000000001";
    let danial = "0x1e00000000000000000002";
    let by_iid = vec![
        purchase("jack-pen", Some(pinned(jack)), item("Pen")),
        purchase("jack-mug", Some(pinned(jack)), item("Mug")),
        purchase("danial-ink", Some(pinned(danial)), item("Ink")),
    ];
    assert_eq!(
        sent(insert_many(purchase_type(), by_iid)),
        [vec!["jack-pen", "jack-mug"], vec!["danial-ink"]]
    );
    // No purchases send nothing.
    assert!(sent(insert_many(purchase_type(), vec![])).is_empty());
}

/// Jack buys a Coke. The answer names Jack's purchases, which the insert
/// did not write: they are matched in a match after the insert, the new
/// one among them, as TypeDB matches a thing first named after a write. The
/// created purchase is the insert's own binding and is not matched again;
/// as an optional column, Jack's purchases sit in a `try` of that match.
#[test]
fn a_write_answers_the_things_its_rows_bind() {
    let coke = Thing::get(
        entity("item"),
        attribute("item-id"),
        Value::literal(text("Coke")),
    );
    let jack = Thing::get(
        entity("account"),
        attribute("id"),
        Value::literal(text("jack")),
    );
    let (order, created) = insert(
        purchase_type(),
        vec![(
            owns(purchase_type(), "purchase-id"),
            Value::literal(text("jack-coke")),
        )],
        vec![(buyer_role(), jack.clone()), (item_role(), coke)],
    );
    let his = Thing::exact(purchase_type());
    let his = his.and(his.links(buyer_role(), &jack));
    let later = |plan: &QueryPlan| match &plan.pipeline()[2] {
        Stage::Match { patterns } => patterns
            .iter()
            .filter_map(|pattern| match pattern {
                type_bridge_contract::query_plan::Pattern::Read(read) => Some(read.clone()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        _ => panic!("a match after the insert: {:?}", stage_kinds(plan)),
    };
    let required = build(&plan(&[
        order.clone(),
        select(vec![
            Column::Model(created.clone()),
            Column::Model(his.clone()),
        ]),
    ]));
    assert_eq!(stage_kinds(&required), ["match", "insert", "match"]);
    let reads = later(&required);
    assert_eq!(
        reads
            .iter()
            .filter(|read| matches!(read, QueryPattern::Isa { .. }))
            .count(),
        1,
        "only Jack's purchases are matched: {reads:?}"
    );
    assert!(
        reads
            .iter()
            .any(|read| matches!(read, QueryPattern::Links { .. }))
    );
    let optional = build(&plan(&[
        order,
        select(vec![Column::Model(created), Column::Optional(his)]),
    ]));
    assert!(matches!(
        later(&optional).as_slice(),
        [QueryPattern::Try { .. }]
    ));
}

#[test]
fn a_function_condition_beside_a_write_builds() {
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
    // TypeDB accepts a schema function in a condition beside a write:
    // `let $v = bonus($p); $v > 2; update $p has score 10;` updates the one
    // person it holds for.
    build(&[set.clone(), a.and(high.clone()).step()]).unwrap();
    let filtered = a.and(high.clone());
    build(&[filtered.step(), set, filtered.step()]).unwrap();
}

/// A select of only a schema function's value holds no thing to order its
/// rows by: its row cap is TypeDB's order. The call is a top-level `let`,
/// as TypeQL writes it (`match let $top_score = top_score(); limit 100001;
/// select $top_score;`), and its column is optional: TypeDB answers a
/// `max`-style function that finds nothing as one row with the cell
/// absent, and a `first`-style one as no row.
#[test]
fn a_select_of_only_a_function_is_capped_in_typedbs_order() {
    use type_bridge_contract::id::FunctionId;
    use type_bridge_contract::schema::{
        FunctionBody, FunctionFact, FunctionReturnElement, FunctionReturnMode, FunctionSignature,
        TypeReference,
    };
    use type_bridge_contract::value::ValueTypeTag;

    let top = FunctionId::new("top_score").unwrap();
    let mut facts = schema_facts();
    facts.push(SchemaFact::Function(FunctionFact::new(
        top.clone(),
        FunctionSignature::new(
            vec![],
            FunctionReturnMode::scalar(FunctionReturnElement::new(
                TypeReference::Value(ValueTypeTag::Long),
                false,
            )),
        )
        .unwrap(),
        FunctionBody::new("match $a isa account, has score $s; return max($s);").unwrap(),
    )));
    let schema = declare(facts);
    let plan = select(vec![Column::Value(Value::function(top, vec![]))])
        .record()
        .unwrap()
        .builder
        .build(&schema, semantics())
        .unwrap();
    assert_eq!(stage_kinds(&plan), ["match", "limit"]);
    assert!(matches!(
        patterns(&plan).as_slice(),
        [(0, QueryPattern::FunctionCall { .. })]
    ));
    let QueryOutput::Rows { columns } = plan.output() else {
        panic!("rows")
    };
    assert!(plan.output_is_optional(columns[0]));
}

/// Writes that TypeDB accepts build, each running once per row of the
/// stages before it: none adds a `select`, `distinct` or `limit` of its
/// own.
#[test]
fn writes_typedb_accepts_build_without_added_stages() {
    let get = |ty, key| Thing::get(entity(ty), attribute("id"), Value::literal(text(key)));
    let alice = get("account", "alice");
    let all = Thing::subtypes(entity("account"));
    let item = Thing::exact(entity("item"));
    let set_score = |t: &Thing| t.set(vec![(field("score"), long(10))]);
    let copy = |target: &Thing, reader: &Thing| {
        target.set(vec![(field("score"), reader.field(attribute("balance")))])
    };
    let restock = item.set(vec![(owns(entity("item"), "stock"), long(1))]);
    let (order, _) = insert(purchase_type(), vec![], vec![(buyer_role(), all.clone())]);
    let independent = insert(
        entity("account"),
        vec![(field("id"), Value::literal(text("danial")))],
        vec![],
    )
    .0;
    let other = Thing::exact(purchase_type());
    let other = other.and(other.links(buyer_role(), &all));
    for (case, statement) in [
        // A set and a clear of one field, in either order: TypeDB runs the
        // stages in order, so a set then a clear leaves no score and a
        // clear then a set leaves the set value.
        plan(&[set_score(&alice), alice.unset(vec![field("score")])]),
        plan(&[alice.unset(vec![field("score")]), set_score(&alice)]),
        // A set whose value reads another thing's field, or a field an
        // earlier stage wrote: the value is bound in a match before its
        // write, after the earlier one, and reads what it wrote.
        plan(&[set_score(&all), copy(&alice, &alice)]),
        plan(&[
            cross(&all, &item),
            item.set(vec![(
                owns(entity("item"), "stock"),
                all.field(attribute("balance")),
            )]),
        ]),
        // Writes over different things of the rows: `match $p isa person;
        // $k isa company; update $p ..; update $k ..;` runs both on each of
        // the three rows.
        plan(&[cross(&all, &item), restock.clone(), order.clone()]),
        // A write that reads no matched thing: before the match it runs
        // once, and the match follows it; after it, once per row.
        plan(&[independent.clone(), restock.clone()]),
        plan(&[restock.clone(), independent]),
        // A sort or a group by a thing no write reads.
        plan(&[
            cross(&item, &other),
            restock.sort(vec![(
                other.field(attribute("purchase-id")),
                OrderDirection::Ascending,
            )]),
        ]),
        // A put beside other writes, a window between writes, a write after a
        // clear: TypeDB runs each per row (a put per person, three rows;
        // `limit 1` leaves the second update one row; a write after
        // clearing two tags runs on both old tags' rows).
        plan(&[
            cross(&item, &all),
            restock.clone(),
            type_bridge_contract::query_steps::put(
                purchase_type(),
                vec![],
                vec![(buyer_role(), all.clone())],
            )
            .0,
        ]),
        plan(&[
            cross(&all, &item),
            set_score(&all),
            item.step().limit(1),
            restock.clone(),
        ]),
        plan(&[
            cross(&all, &item),
            all.unset(vec![field("score")]),
            restock.clone(),
        ]),
    ]
    .into_iter()
    .enumerate()
    {
        let built = statement
            .record()
            .and_then(|recorded| recorded.builder.build(&schema(), semantics()))
            .unwrap_or_else(|error| panic!("case {case}: {error:?}"));
        assert!(
            !built
                .pipeline()
                .iter()
                .any(|stage| matches!(stage, Stage::Select { .. } | Stage::Distinct)),
            "{:?}",
            built.pipeline()
        );
    }
}

/// An account's score is optional. A write that reads it binds it in the
/// match, as TypeQL's `has` does, so an account without a score is not a
/// row: the statement builds, and that account is not written (the live
/// test `a_write_input_skips_a_thing_without_the_field` measures it).
#[test]
fn a_write_reading_an_optional_field_builds() {
    let a = Thing::exact(entity("account"));
    let score = attribute("score");
    let set_balance = |t: &Thing| t.set(vec![(field("balance"), long(1))]);
    let increment = |t: &Thing| {
        t.set(vec![(
            field("score"),
            Value::arith(ArithOp::Add, t.field(score.clone()), long(1)),
        )])
    };
    let window = a
        .step()
        .sort(vec![(a.field(attribute("id")), OrderDirection::Ascending)])
        .limit(1);
    let note = vec![(owns(entity("item"), "stock"), a.field(score.clone()))];
    let add = insert(entity("item"), note.clone(), vec![]).0;
    let put = type_bridge_contract::query_steps::put(entity("item"), note, vec![]).0;
    for write in [
        increment(&a),
        add.clone(),
        put.clone(),
        plan(&[set_balance(&a), add.clone()]),
        plan(&[window.clone(), increment(&a)]),
        plan(&[window.clone(), add]),
        plan(&[window, put]),
        plan(&[increment(&a), set_balance(&a)]),
    ] {
        build(&write.count());
    }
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

/// A lookup answers every thing it matches, as TypeQL's `has` does: by
/// the inherited key at most one, by any other field each match (`match
/// $item isa item, has price == 4;` answers both items of price 4).
/// Fails if a lookup by a field that is no key is refused.
#[test]
fn a_lookup_by_any_field_answers_rows() {
    let child = |field, value| Thing::get(entity("child_account"), attribute(field), value).step();
    let owner = Thing::exact(entity("account"));
    for lookup in [
        child("id", Value::literal(text("A1"))),
        child("id", owner.field(attribute("id"))),
        child("score", long(5)),
    ] {
        build(&lookup);
        assert!(matches!(
            lookup.record().unwrap().result,
            StepResult::Rows(_)
        ));
    }
}

#[test]
fn the_order_of_alternatives_survives_recording_and_decode() {
    use type_bridge_contract::query_plan::decode_query_plan;
    // Reordering these arms can change multiplicity (3.16.0-rc1).
    let plan = |a, b| {
        let item = Thing::subtypes(entity("item"));
        let above = |name| {
            item.field(attribute(name))
                .compare(ValueComparator::Greater, &long(0))
        };
        let step = item.and(Condition::any(vec![above(a), above(b)])).step();
        let bytes = bytes(&step);
        let decoded = decode_query_plan(&bytes, &schema()).unwrap();
        let fields: Vec<_> = patterns(&decoded)
            .into_iter()
            .filter_map(|(_, pattern)| match pattern {
                QueryPattern::Has { attribute_id, .. } => Some(attribute_id),
                _ => None,
            })
            .collect();
        assert_eq!(fields, [attribute(a), attribute(b)]);
        bytes
    };
    assert_ne!(plan("price", "stock"), plan("stock", "price"));
}

#[test]
fn a_computed_comparison_keeps_its_inputs_and_assignment_in_the_same_branch() {
    use type_bridge_contract::query_plan::decode_query_plan;
    let p = Thing::subtypes(entity("item"));
    let price = p
        .field(attribute("price"))
        .compare(ValueComparator::Greater, &long(1));
    let next = Value::arith(ArithOp::Add, p.field(attribute("stock")), long(1));
    let computed = next.compare(ValueComparator::Greater, &long(1));
    let repeated = Condition::all(vec![
        computed.clone(),
        next.compare(ValueComparator::Less, &long(10)),
    ]);
    for branch in [
        Condition::any(vec![price.clone(), computed.clone()]),
        Condition::any(vec![Condition::any(vec![]), computed.clone()]),
        computed.clone().not(),
        Condition::any(vec![price, repeated]).not(),
    ] {
        let plan = build(&p.and(branch).step());
        let bytes = plan.canonical_bytes().unwrap();
        let decoded = decode_query_plan(&bytes, &schema()).unwrap();
        assert_eq!(decoded.fingerprint().unwrap(), plan.fingerprint().unwrap());
        assert!(
            plan.required_capabilities()
                .iter()
                .any(|cap| cap.as_str() == "query.pattern.branch-let")
        );
        let tree: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(tree.to_string().matches(r#""kind":"let""#).count(), 1);
        assert!(
            tree["pipeline"][0]["patterns"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["kind"] != "let")
        );
    }
    // Reusing that exact expression outside the arm binds it once, outside.
    let shared = Condition::all(vec![computed.clone().not(), computed]);
    let plan = build(&p.and(shared).step());
    assert!(
        !plan
            .required_capabilities()
            .iter()
            .any(|cap| cap.as_str() == "query.pattern.branch-let")
    );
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

/// A sort neither filters nor repeats rows: an answer written after a
/// sorted step joins its optional column before the sort, which then
/// orders the answer's rows and the default window after it.
#[test]
fn an_answer_after_a_sorted_step_is_ordered_by_that_sort() {
    let (account, purchase) = account_purchases();
    let sorted = account.step().sort(vec![(
        account.field(attribute("id")),
        OrderDirection::Ascending,
    )]);
    let answer = plan(&[
        sorted,
        select(vec![
            Column::Model(account.clone()),
            Column::Optional(purchase),
        ]),
    ]);
    assert_eq!(stage_kinds(&build(&answer)), ["match", "sort", "limit"]);
}

/// The accounts whose IIDs are in `iids`, as `where_iids` spells it.
fn accounts_in(iids: &[&str]) -> Thing {
    let account = Thing::exact(entity("account"));
    let pins = iids
        .iter()
        .map(|iid| {
            account
                .iid()
                .compare(ValueComparator::Equal, &Value::literal(text(iid)))
        })
        .collect();
    account.and(Condition::any(pins))
}

#[test]
fn a_set_of_iids_is_an_or_of_iid_lookups() {
    use type_bridge_contract::query_plan::Pattern;
    // match $a isa account; { $a iid 0x..01; } or { $a iid 0x..02; };
    let chosen = accounts_in(&["0x1e00000000000000000001", "0x1e00000000000000000002"]);
    let built = build(&select(vec![Column::Model(chosen)]));
    let Some(Stage::Match { patterns }) = built.pipeline().first() else {
        panic!("a leading match");
    };
    let branches = patterns
        .iter()
        .find_map(|pattern| match pattern {
            Pattern::Read(QueryPattern::Or { branches }) => Some(branches),
            _ => None,
        })
        .unwrap_or_else(|| panic!("an or of lookups: {patterns:#?}"));
    let looked_up: Vec<&CanonicalValue> = branches
        .iter()
        .map(|branch| match branch.as_slice() {
            [
                QueryPattern::Iid {
                    iid: QueryOperand::Literal { value },
                    ..
                },
            ] => value,
            other => panic!("one lookup per branch: {other:#?}"),
        })
        .collect();
    assert_eq!(
        looked_up,
        [
            &text("0x1e00000000000000000001"),
            &text("0x1e00000000000000000002")
        ]
    );
}

#[test]
fn a_set_of_one_iid_is_that_iid_lookup() {
    // `{ $a iid A; };` is `$a iid A;`: one plan, the delete's IID
    // snapshot included.
    let iid = "0x1e00000000000000000001";
    let account = Thing::exact(entity("account"));
    let looked_up = account.and(
        account
            .iid()
            .compare(ValueComparator::Equal, &Value::literal(text(iid))),
    );
    let chosen = accounts_in(&[iid]);
    for (set, plain) in [
        (
            select(vec![Column::Model(chosen.clone())]),
            select(vec![Column::Model(looked_up.clone())]),
        ),
        (chosen.delete(), looked_up.delete()),
    ] {
        assert_eq!(bytes(&set), bytes(&plain));
    }
}

#[test]
fn an_empty_set_of_iids_matches_nothing_and_is_not_sent() {
    // TypeQL has no empty `or`: in the leading match the statement
    // answers no rows without TypeDB, whatever it then does.
    let nobody = accounts_in(&[]);
    for step in [
        select(vec![Column::Model(nobody.clone())]),
        nobody.step().count(),
        nobody.delete(),
    ] {
        assert!(step.record().unwrap().matches_nothing);
    }
    // A branch that matches nothing leaves the others; a `not` of it holds.
    let one = accounts_in(&["0x1e00000000000000000001"]);
    let either = one.and(Condition::any(vec![
        Condition::any(vec![]),
        one.has(attribute("score")),
    ]));
    let recorded = select(vec![Column::Model(either)]).record().unwrap();
    assert!(!recorded.matches_nothing);
    let anyone = Thing::exact(entity("account"));
    let unexcluded = anyone.and(Condition::any(vec![]).not());
    assert_eq!(
        bytes(&select(vec![Column::Model(unexcluded)])),
        bytes(&select(vec![Column::Model(anyone.clone())]))
    );
    // Where TypeDB would still run the statement on other rows, the
    // library cannot answer for it: in a `try`, and a reduce without
    // groups, which answers one row over none.
    let order = Thing::exact(purchase_type());
    let order = order.and(order.links(buyer_role(), &nobody));
    let maybe = select(vec![Column::Model(anyone), Column::Optional(order)]);
    assert_eq!(refusal(&maybe), "query_plan_step_empty_set");
    let total = nobody.step().reduce(
        vec![],
        vec![(Reducer::Sum, Some(nobody.field(attribute("score"))))],
    );
    assert_eq!(refusal(&total), "query_plan_step_empty_set");
}

#[test]
fn each_literal_written_to_a_field_is_listed_with_its_things_type() {
    use type_bridge_contract::query_steps::{insert_many, optional};
    let written = |step: &Step| {
        step.written_literals()
            .into_iter()
            .map(|(thing, field, value)| (thing.clone(), field.clone(), value.clone()))
            .collect::<Vec<_>>()
    };
    let stock = owns(entity("item"), "stock");
    let item_id = owns(entity("item"), "item-id");
    let (item, buyer) = purchase_things();
    let restock = item.set(vec![(stock.clone(), long(3))]);
    let set = vec![(entity("item"), stock.clone(), CanonicalValue::Long(3))];
    assert_eq!(written(&restock), set);
    // An optional write's literals are written too.
    assert_eq!(written(&optional(&restock)), set);
    // A computed value is no literal: the plan types it.
    let charge = buyer.set(vec![(
        owns(entity("account"), "balance"),
        Value::arith(ArithOp::Sub, buyer.field(attribute("balance")), long(1)),
    )]);
    assert_eq!(written(&charge), []);
    // A created thing's fields, after the steps before it.
    let (created, _) = insert(
        entity("item"),
        vec![(item_id.clone(), Value::literal(text("item-2")))],
        vec![],
    );
    let both = plan(&[charge, created]);
    assert_eq!(
        written(&both),
        [(entity("item"), item_id.clone(), text("item-2"))]
    );
    // Each row's fields, in row order.
    let row = |stock: i64| vec![(owns(entity("item"), "stock"), long(stock))].into();
    assert_eq!(
        written(&insert_many(entity("item"), vec![row(4), row(5)])),
        [
            (entity("item"), stock.clone(), CanonicalValue::Long(4)),
            (entity("item"), stock, CanonicalValue::Long(5)),
        ]
    );
}
