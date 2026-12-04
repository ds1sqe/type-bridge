//! The plan builder gives the same canonical bytes as the plan built by
//! hand under its identity and naming rules.

#[path = "support/plan.rs"]
#[allow(dead_code)]
mod support;

use support::*;
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::migration_assertion::{AssertionBinding, QueryVariable, ValueComparator};
use type_bridge_contract::query_plan::{
    ArithOp, DeleteItem, Expr, InsertThing, Operation, Pattern, PlanBuilder, PlanSpec, QueryPlan,
    Set, Site, Stage, WriteReturns,
};
use type_bridge_contract::query_plan::{
    InputColumn, InputColumnId, InputRow, QueryOperand, QueryOutput, QueryPattern,
};
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::value::{CanonicalValue, ValueTypeTag};

fn purchase_type() -> TypeId {
    TypeId::new(TypeKind::Relation, "purchase").unwrap()
}
fn owns(owner: TypeId, attribute: &str) -> OwnsFactId {
    OwnsFactId::new(owner, AttributeId::new(attribute).unwrap()).unwrap()
}
fn attribute(name: &str) -> AttributeId {
    AttributeId::new(name).unwrap()
}
fn binding_operand(n: u16) -> QueryOperand {
    QueryOperand::Binding { binding: id(n) }
}
fn input_operand(n: u16) -> QueryOperand {
    QueryOperand::Input {
        column: InputColumnId::new(n),
    }
}
fn text(value: &str) -> Option<CanonicalValue> {
    match string(value) {
        QueryOperand::Literal { value } => Some(value),
        _ => unreachable!(),
    }
}
fn has(owner: u16, value: u16, name: &str) -> Pattern {
    QueryPattern::Has {
        owner: id(owner),
        attribute: id(value),
        attribute_id: attribute(name),
    }
    .into()
}
fn compare(comparator: ValueComparator, left: QueryOperand, right: QueryOperand) -> Pattern {
    QueryPattern::Value {
        comparator,
        left,
        right,
    }
    .into()
}
fn sub(left: QueryOperand, right: QueryOperand) -> Expr {
    Expr::Arith {
        op: ArithOp::Sub,
        lhs: Box::new(Expr::Operand(left)),
        rhs: Box::new(Expr::Operand(right)),
    }
}
fn bindings(names: &[&str]) -> Vec<AssertionBinding> {
    names
        .iter()
        .enumerate()
        .map(|(n, name)| binding(u16::try_from(n).unwrap(), name))
        .collect()
}
fn column(n: u16, name: &str) -> InputColumn {
    InputColumn::new(
        InputColumnId::new(n),
        QueryVariable::new(name).unwrap(),
        ValueTypeTag::String,
        false,
    )
}

/// The one-query purchase, written with the builder.
fn built_purchase() -> QueryPlan {
    let mut plan = PlanBuilder::new();
    let item = plan.exact(entity("item"));
    let buyer = plan.exact(entity("account"));
    let purchase_id = plan.input("purchase_id", ValueTypeTag::String, false);
    let item_id = plan.input("item_id", ValueTypeTag::String, false);
    let buyer_id = plan.input("buyer_id", ValueTypeTag::String, false);
    let item_key = plan.field(item, attribute("item-id"));
    let buyer_key = plan.field(buyer, attribute("id"));
    let stock = plan.field(item, attribute("stock"));
    let price = plan.field(item, attribute("price"));
    let balance = plan.field(buyer, attribute("balance"));
    let binding = |binding| QueryOperand::Binding { binding };
    let input = |column| QueryOperand::Input { column };
    plan.compare(binding(item_key), ValueComparator::Equal, input(item_id))
        .compare(binding(buyer_key), ValueComparator::Equal, input(buyer_id))
        .compare(binding(stock), ValueComparator::Greater, literal(0))
        .compare(
            binding(balance),
            ValueComparator::GreaterOrEqual,
            binding(price),
        );
    let next_stock = plan.let_(
        "next_stock",
        Expr::Arith {
            op: ArithOp::Sub,
            lhs: Box::new(Expr::Operand(binding(stock))),
            rhs: Box::new(Expr::Operand(literal(1))),
        },
    );
    let next_balance = plan.let_(
        "next_balance",
        Expr::Arith {
            op: ArithOp::Sub,
            lhs: Box::new(Expr::Operand(binding(balance))),
            rhs: Box::new(Expr::Operand(binding(price))),
        },
    );
    plan.update(item, owns(entity("item"), "stock"), binding(next_stock))
        .update(
            buyer,
            owns(entity("account"), "balance"),
            binding(next_balance),
        );
    let purchase = plan.insert(purchase_type());
    plan.thing_field(
        purchase,
        owns(purchase_type(), "purchase-id"),
        input(purchase_id),
    )
    .thing_player(purchase, RoleId::new("purchase", "buyer").unwrap(), buyer)
    .thing_player(purchase, RoleId::new("purchase", "item").unwrap(), item)
    .row(vec![text("purchase-1"), text("item-1"), text("buyer-1")]);
    plan.build(&schema(), semantics()).unwrap()
}

/// The same purchase built by hand in the canonical form: created things
/// keep their ids, the match is sorted, derived bindings take the rest in
/// first-occurrence order, the two updates share one stage, and the
/// literals become parameters after the explicit columns.
fn hand_built_purchase() -> QueryPlan {
    let long = |n: u16, name: &str| {
        InputColumn::new(
            InputColumnId::new(n),
            QueryVariable::new(name).unwrap(),
            ValueTypeTag::Long,
            false,
        )
    };
    let spec = PlanSpec {
        bindings: bindings(&[
            "item",
            "account",
            "item_item_id",
            "item_price",
            "item_stock",
            "account_balance",
            "account_id",
            "next_balance",
            "next_stock",
            "purchase",
        ]),
        inputs: vec![
            column(0, "purchase_id"),
            column(1, "item_id"),
            column(2, "buyer_id"),
            long(3, "stock"),
            long(4, "stock_2"),
        ],
        given_rows: Some(vec![InputRow::new(vec![
            text("purchase-1"),
            text("item-1"),
            text("buyer-1"),
            Some(CanonicalValue::Long(1)),
            Some(CanonicalValue::Long(0)),
        ])]),
        operation: Operation::Write {
            returns: WriteReturns::Matched,
        },
        pipeline: vec![
            Stage::Match {
                patterns: vec![
                    pat(0, entity("item")),
                    pat(1, entity("account")),
                    has(0, 2, "item-id"),
                    has(0, 3, "price"),
                    has(0, 4, "stock"),
                    has(1, 5, "balance"),
                    has(1, 6, "id"),
                    Pattern::Let {
                        binding: id(7),
                        expr: sub(binding_operand(5), binding_operand(3)),
                    },
                    Pattern::Let {
                        binding: id(8),
                        expr: sub(binding_operand(4), input_operand(3)),
                    },
                    compare(ValueComparator::Equal, binding_operand(2), input_operand(1)),
                    compare(ValueComparator::Equal, binding_operand(6), input_operand(2)),
                    compare(
                        ValueComparator::Greater,
                        binding_operand(4),
                        input_operand(4),
                    ),
                    compare(
                        ValueComparator::GreaterOrEqual,
                        binding_operand(5),
                        binding_operand(3),
                    ),
                ],
            },
            Stage::Update {
                sets: vec![
                    Set::Field {
                        optional: false,
                        owner: id(0),
                        field: owns(entity("item"), "stock"),
                        operand: binding_operand(8),
                    },
                    Set::Field {
                        optional: false,
                        owner: id(1),
                        field: owns(entity("account"), "balance"),
                        operand: binding_operand(7),
                    },
                ],
            },
            Stage::Insert {
                things: vec![InsertThing {
                    binding: id(9),
                    type_id: purchase_type(),
                    fields: vec![(owns(purchase_type(), "purchase-id"), input_operand(0))],
                    players: vec![
                        (RoleId::new("purchase", "buyer").unwrap(), id(1)),
                        (RoleId::new("purchase", "item").unwrap(), id(0)),
                    ],
                }],
            },
        ],
        output: QueryOutput::Rows { columns: vec![] },
        managed_semantics: semantics(),
        functions: vec![],
    };
    QueryPlan::new(spec, &schema()).unwrap()
}

#[test]
fn builder_purchase_bytes_equal_the_hand_built_plan() {
    let built = built_purchase();
    let hand = hand_built_purchase();
    assert_eq!(
        built.canonical_bytes().unwrap(),
        hand.canonical_bytes().unwrap()
    );
    assert_eq!(built.fingerprint().unwrap(), hand.fingerprint().unwrap());
}

#[test]
fn implicit_values_are_parameters_and_explicit_columns_keep_their_names() {
    fn purchase(implicit: bool) -> QueryPlan {
        let mut plan = PlanBuilder::new();
        let item = plan.exact(entity("item"));
        let buyer = plan.exact(entity("account"));
        let item_key = plan.field(item, attribute("item-id"));
        let buyer_key = plan.field(buyer, attribute("id"));
        let stock = plan.field(item, attribute("stock"));
        let price = plan.field(item, attribute("price"));
        let balance = plan.field(buyer, attribute("balance"));
        let item_id = if implicit {
            plan.bind_value(Site::new(item, "item-id"), text("item-1").unwrap())
        } else {
            QueryOperand::Input {
                column: plan.input("item_item_id_2", ValueTypeTag::String, false),
            }
        };
        let buyer_id = if implicit {
            plan.bind_value(Site::new(buyer, "id"), text("buyer-1").unwrap())
        } else {
            QueryOperand::Input {
                column: plan.input("account_id_2", ValueTypeTag::String, false),
            }
        };
        plan.compare(
            QueryOperand::Binding { binding: item_key },
            ValueComparator::Equal,
            item_id,
        )
        .compare(
            QueryOperand::Binding { binding: buyer_key },
            ValueComparator::Equal,
            buyer_id,
        )
        .compare(
            QueryOperand::Binding { binding: stock },
            ValueComparator::Greater,
            literal(0),
        )
        .compare(
            QueryOperand::Binding { binding: balance },
            ValueComparator::GreaterOrEqual,
            QueryOperand::Binding { binding: price },
        );
        let next_stock = plan.let_(
            "next_stock",
            sub(QueryOperand::Binding { binding: stock }, literal(1)),
        );
        let next_balance = plan.let_(
            "next_balance",
            sub(
                QueryOperand::Binding { binding: balance },
                QueryOperand::Binding { binding: price },
            ),
        );
        plan.update(
            item,
            owns(entity("item"), "stock"),
            QueryOperand::Binding {
                binding: next_stock,
            },
        )
        .update(
            buyer,
            owns(entity("account"), "balance"),
            QueryOperand::Binding {
                binding: next_balance,
            },
        );
        let purchase = plan.insert(purchase_type());
        let purchase_id = if implicit {
            plan.bind_value(
                Site::new(purchase, "purchase-id"),
                text("purchase-1").unwrap(),
            )
        } else {
            QueryOperand::Input {
                column: plan.input("purchase_purchase_id", ValueTypeTag::String, false),
            }
        };
        plan.thing_field(purchase, owns(purchase_type(), "purchase-id"), purchase_id)
            .thing_player(purchase, RoleId::new("purchase", "buyer").unwrap(), buyer)
            .thing_player(purchase, RoleId::new("purchase", "item").unwrap(), item);
        if !implicit {
            plan.row(vec![text("item-1"), text("buyer-1"), text("purchase-1")]);
        }
        plan.build(&schema(), semantics()).unwrap()
    }
    let names = |plan: &QueryPlan| {
        plan.inputs()
            .iter()
            .map(|input| input.public_name().as_str().to_owned())
            .collect::<Vec<_>>()
    };
    // A `bind_value` cell is a literal, so it becomes a parameter named
    // after what it compares or writes, like every literal.
    let implicit = purchase(true);
    assert_eq!(
        names(&implicit),
        ["stock", "item_id", "id", "stock_2", "purchase_id"]
    );
    // Explicit columns keep the caller's names and ids; the literals follow.
    let explicit = purchase(false);
    assert_eq!(
        names(&explicit),
        [
            "item_item_id_2",
            "account_id_2",
            "purchase_purchase_id",
            "stock",
            "stock_2"
        ]
    );
    // The two forms are separate and give different bytes.
    assert_ne!(
        implicit.canonical_bytes().unwrap(),
        explicit.canonical_bytes().unwrap()
    );
}

#[test]
fn implicit_names_share_the_binding_namespace_and_use_collision_suffixes() {
    // A write names its values after the attribute it writes.
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    plan.field(account, attribute("score"));
    let first = plan.bind_value(Site::new(account, "score"), CanonicalValue::Long(1));
    let second = plan.bind_value(Site::new(account, "balance"), CanonicalValue::Long(2));
    plan.update(account, field("score"), first)
        .update(account, field("balance"), second);
    let built = plan.build(&schema(), semantics()).unwrap();
    assert_eq!(built.inputs()[0].public_name().as_str(), "score");
    assert_eq!(built.inputs()[1].public_name().as_str(), "balance");
    assert_eq!(
        built.given_rows().unwrap()[0].values(),
        &[Some(CanonicalValue::Long(1)), Some(CanonicalValue::Long(2))]
    );
    // A read names its parameters after the compared attribute, whether the
    // value came through `bind_value` or as a literal.
    let read = |literal_first: bool| {
        let mut plan = PlanBuilder::new();
        let account = plan.exact(entity("account"));
        let score = plan.field_value(account, attribute("score"));
        let bound = plan.bind_value(Site::new(account, "score"), CanonicalValue::Long(1));
        let score = QueryOperand::Binding { binding: score };
        if literal_first {
            plan.compare(score.clone(), ValueComparator::Less, literal(9))
                .compare(score, ValueComparator::Greater, bound);
        } else {
            plan.compare(score.clone(), ValueComparator::Greater, bound)
                .compare(score, ValueComparator::Less, literal(9));
        }
        plan.count();
        plan.build(&schema(), semantics()).unwrap()
    };
    let built = read(true);
    let names: Vec<_> = built
        .inputs()
        .iter()
        .map(|input| input.public_name().as_str())
        .collect();
    assert_eq!(names, ["score", "score_2"]);
    assert_eq!(
        built.canonical_bytes().unwrap(),
        read(false).canonical_bytes().unwrap()
    );
}

#[test]
fn explicit_and_implicit_inputs_are_refused_in_both_orders() {
    for explicit_first in [false, true] {
        for explicit_row in [false, true] {
            let mut plan = PlanBuilder::new();
            let account = plan.exact(entity("account"));
            let explicit = |plan: &mut PlanBuilder| {
                if explicit_row {
                    plan.row(vec![]);
                } else {
                    plan.input("id", ValueTypeTag::String, false);
                }
            };
            if explicit_first {
                explicit(&mut plan);
            }
            plan.bind_value(Site::new(account, "id"), text("account-1").unwrap());
            if !explicit_first {
                explicit(&mut plan);
            }
            assert_eq!(
                plan.build(&schema(), semantics())
                    .unwrap_err()
                    .code()
                    .as_str(),
                "plan_builder_mixed_inputs"
            );
        }
    }
}

#[test]
fn builder_reads_choose_rows_count_or_exists() {
    let read = |terminal: fn(&mut PlanBuilder)| {
        let mut plan = PlanBuilder::new();
        let account = plan.exact(entity("account"));
        plan.returning(vec![account]);
        terminal(&mut plan);
        plan.build(&schema(), semantics()).unwrap()
    };
    assert_eq!(read(|_| {}).operation(), Operation::Rows);
    assert_eq!(
        read(|plan| {
            plan.count();
        })
        .operation(),
        Operation::Count
    );
    let exists = read(|plan| {
        plan.exists();
    });
    assert_eq!(exists.operation(), Operation::Exists);
    assert_eq!(exists.output(), &QueryOutput::Rows { columns: vec![] });
}

#[test]
fn builder_read_stages_and_nested_patterns_equal_the_hand_built_plan() {
    use type_bridge_contract::query_plan::{OrderDirection, OrderTerm, ReduceAssignment, Reducer};
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    let score = plan.field(account, attribute("score"));
    plan.not();
    let key = plan.field(account, attribute("id"));
    plan.compare(
        binding_operand(key.get()),
        ValueComparator::Equal,
        string("gone"),
    )
    .end()
    .or()
    .compare(
        binding_operand(score.get()),
        ValueComparator::Greater,
        literal(1),
    )
    .or_branch()
    .compare(
        binding_operand(score.get()),
        ValueComparator::Less,
        literal(-1),
    )
    .end()
    .optional();
    let balance = plan.field_value(account, attribute("balance"));
    plan.end()
        .select(vec![score, account, account])
        .distinct()
        .sort(vec![OrderTerm::new(score, OrderDirection::Ascending)])
        .offset(1)
        .limit(2)
        .returning(vec![account]);
    let match_stage = |tail: Vec<Pattern>| {
        let mut patterns = vec![isa(0, entity("account")).into(), has(0, 1, "score")];
        patterns.extend(tail);
        Stage::Match { patterns }
    };
    let value = |pattern: Pattern| match pattern {
        Pattern::Read(pattern) => pattern,
        _ => unreachable!(),
    };
    // The canonical order puts `or` before `not`; literals become
    // parameters named after the compared attribute, in that order.
    let nested = vec![
        QueryPattern::Or {
            branches: vec![
                vec![value(compare(
                    ValueComparator::Greater,
                    binding_operand(1),
                    input_operand(0),
                ))],
                vec![value(compare(
                    ValueComparator::Less,
                    binding_operand(1),
                    input_operand(1),
                ))],
            ],
        }
        .into(),
        QueryPattern::Not {
            patterns: vec![
                value(has(0, 2, "id")),
                value(compare(
                    ValueComparator::Equal,
                    binding_operand(2),
                    input_operand(2),
                )),
            ],
        }
        .into(),
        QueryPattern::Try {
            patterns: vec![value(has(0, 3, "balance"))],
        }
        .into(),
    ];
    let long = |n: u16, name: &str| {
        InputColumn::new(
            InputColumnId::new(n),
            QueryVariable::new(name).unwrap(),
            ValueTypeTag::Long,
            false,
        )
    };
    let spec = |pipeline, output| PlanSpec {
        bindings: bindings(&["account", "account_score", "account_id", "account_balance"]),
        inputs: vec![long(0, "score"), long(1, "score_2"), column(2, "id")],
        given_rows: Some(vec![InputRow::new(vec![
            Some(CanonicalValue::Long(1)),
            Some(CanonicalValue::Long(-1)),
            text("gone"),
        ])]),
        operation: Operation::Rows,
        pipeline,
        output: QueryOutput::Rows { columns: output },
        managed_semantics: semantics(),
        functions: vec![],
    };
    let expected = QueryPlan::new(
        spec(
            vec![
                match_stage(nested.clone()),
                Stage::Select {
                    bindings: vec![id(0), id(1)],
                },
                Stage::Distinct,
                Stage::Sort {
                    terms: vec![OrderTerm::new(id(1), OrderDirection::Ascending)],
                },
                Stage::Offset { rows: 1 },
                Stage::Limit { rows: 2 },
            ],
            vec![id(0)],
        ),
        &schema(),
    )
    .unwrap();
    assert_eq!(balance, id(3));
    let text_of = |plan: &QueryPlan| String::from_utf8(plan.canonical_bytes().unwrap()).unwrap();
    assert_eq!(
        text_of(&plan.build(&schema(), semantics()).unwrap()),
        text_of(&expected)
    );

    // A field first read inside a nested pattern stays local to it.
    let mut grouped = PlanBuilder::new();
    let account = grouped.exact(entity("account"));
    grouped.optional();
    grouped.field_value(account, attribute("balance"));
    grouped.end();
    let score = grouped.field_value(account, attribute("score"));
    assert_eq!(grouped.field_value(account, attribute("balance")), id(3));
    let reduced = grouped.reduce(
        vec![account],
        &[(Reducer::Count, None), (Reducer::Sum, Some(score))],
    );
    assert_eq!(reduced, vec![id(4), id(5)]);
    grouped.returning(vec![account, reduced[0], reduced[1]]);
    let built = grouped.build(&schema(), semantics()).unwrap();
    assert_eq!(
        built
            .bindings()
            .iter()
            .map(|binding| binding.variable().as_str())
            .collect::<Vec<_>>(),
        [
            "account",
            "account_balance",
            "account_score",
            "account_balance_2",
            "count",
            "sum_account_score"
        ]
    );
    assert_eq!(
        built.pipeline()[1],
        Stage::Reduce {
            assignments: vec![
                ReduceAssignment::new(id(4), Reducer::Count, None),
                ReduceAssignment::new(id(5), Reducer::Sum, Some(id(2))),
            ],
            groups: vec![id(0)],
        }
    );
}

#[test]
fn builder_refuses_unbalanced_nested_patterns() {
    let code = |plan: &PlanBuilder| {
        plan.build(&schema(), semantics())
            .unwrap_err()
            .code()
            .as_str()
            .to_owned()
    };
    let mut open = PlanBuilder::new();
    let account = open.exact(entity("account"));
    open.not().field(account, attribute("id"));
    assert_eq!(code(&open), "query_plan_builder_scope");
    open.end().returning(vec![account]);
    open.build(&schema(), semantics()).unwrap();
    let mut closed = PlanBuilder::new();
    closed.exact(entity("account"));
    closed.end();
    assert_eq!(code(&closed), "query_plan_builder_scope");
    let mut branch = PlanBuilder::new();
    branch.exact(entity("account"));
    branch.not().or_branch().end();
    assert_eq!(code(&branch), "query_plan_builder_scope");
}

#[test]
fn builder_write_returning_rows_and_coalesced_stages() {
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    let peer = plan.exact(entity("account"));
    // Nothing relates the two; the write declares its cross join.
    plan.cross(account, peer)
        .delete_field(account, field("score"))
        .delete_field(peer, field("score"))
        .returning(vec![account, peer]);
    let built = plan.build(&schema(), semantics()).unwrap();
    assert_eq!(
        built.operation(),
        Operation::Write {
            returns: WriteReturns::Rows
        }
    );
    assert_eq!(built.bindings()[1].variable().as_str(), "account_2");
    assert_eq!(
        built.pipeline()[1],
        Stage::Delete {
            items: vec![
                DeleteItem::Has {
                    optional: false,
                    owner: id(0),
                    field: field("score"),
                },
                DeleteItem::Has {
                    optional: false,
                    owner: id(1),
                    field: field("score"),
                },
            ],
        }
    );
}

#[test]
fn builder_batch_insert_is_one_plan_over_rows() {
    let mut plan = PlanBuilder::new();
    let new_id = plan.input("new_id", ValueTypeTag::String, false);
    let new_score = plan.input("new_score", ValueTypeTag::Long, false);
    let account = plan.insert(entity("account"));
    plan.thing_field(account, field("id"), QueryOperand::Input { column: new_id })
        .thing_field(
            account,
            field("score"),
            QueryOperand::Input { column: new_score },
        );
    for n in 1..=3 {
        plan.row(vec![
            text(&format!("account-{n}")),
            Some(CanonicalValue::Long(n)),
        ]);
    }
    let built = plan.build(&schema(), semantics()).unwrap();
    assert_eq!(built.given_rows().unwrap().len(), 3);
    assert_eq!(built.pipeline().len(), 1);
}

#[test]
fn builder_reports_its_first_invalid_call_at_build() {
    let code = |plan: PlanBuilder| {
        plan.build(&schema(), semantics())
            .unwrap_err()
            .code()
            .as_str()
            .to_owned()
    };
    let mut duplicate = PlanBuilder::new();
    duplicate.exact(entity("account"));
    duplicate.input("account", ValueTypeTag::String, false);
    assert_eq!(code(duplicate), "query_plan_builder_duplicate_name");

    let mut not_created = PlanBuilder::new();
    let account = not_created.exact(entity("account"));
    not_created.thing_field(account, field("score"), literal(1));
    assert_eq!(code(not_created), "query_plan_builder_not_created");

    // A write's count is its matched count; existence is a read question.
    let mut counted_write = PlanBuilder::new();
    let account = counted_write.exact(entity("account"));
    counted_write.delete(account).count();
    assert_eq!(
        counted_write
            .build(&schema(), semantics())
            .unwrap()
            .operation(),
        Operation::Write {
            returns: WriteReturns::Matched
        }
    );
    let mut existing_write = PlanBuilder::new();
    let account = existing_write.exact(entity("account"));
    existing_write.delete(account).exists();
    assert_eq!(code(existing_write), "query_plan_builder_write_operation");

    let mut untyped = PlanBuilder::new();
    let account = untyped.exact(entity("account"));
    let score = untyped.field(account, attribute("score"));
    untyped.links(score, role(), account);
    assert_eq!(code(untyped), "query_plan_builder_untyped_relation");

    // Plan validation still runs: `item` does not own `score`.
    let mut unowned = PlanBuilder::new();
    let item = unowned.exact(entity("item"));
    unowned.update(item, owns(entity("item"), "score"), literal(1));
    assert!(unowned.build(&schema(), semantics()).is_err());
}

#[test]
fn builder_put_and_links_build() {
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    let membership = plan.exact(relation());
    plan.links(membership, role(), account);
    let other = plan.put(entity("account"));
    plan.thing_field(other, field("id"), string("account-b"));
    let built = plan.build(&schema(), semantics()).unwrap();
    assert_eq!(built.bindings()[2].variable().as_str(), "account_2");
    assert!(matches!(built.pipeline()[1], Stage::Put { .. }));
}

#[test]
fn generated_field_access_reuses_bindings_but_explicit_fields_stay_fresh() {
    let mut plan = PlanBuilder::new();
    let item = plan.exact(entity("item"));
    let stock = plan.field_value(item, attribute("stock"));
    assert_eq!(stock, plan.field_value(item, attribute("stock")));
    assert_ne!(stock, plan.field(item, attribute("stock")));
}

#[test]
fn recording_query_policy_reaches_plan_validation_without_entering_wire_bytes() {
    use type_bridge_contract::limits::QueryLimits;
    let make = |limits| {
        let mut builder = PlanBuilder::with_limits(limits);
        builder.exact(entity("account"));
        builder.count();
        builder
    };
    let original = make(QueryLimits::CANONICAL)
        .build(&schema(), semantics())
        .unwrap();
    let mut limits = QueryLimits::CANONICAL;
    limits.codec.max_bytes /= 2;
    let selected = make(limits).build(&schema(), semantics()).unwrap();
    assert_eq!(selected.limits(), limits);
    assert_eq!(
        selected.canonical_bytes().unwrap(),
        original.canonical_bytes().unwrap()
    );
    limits.codec.max_bytes = original.canonical_bytes().unwrap().len() - 1;
    limits.codec.max_string_bytes = limits.codec.max_bytes;
    assert_eq!(
        make(limits)
            .build(&schema(), semantics())
            .unwrap_err()
            .category(),
        type_bridge_contract::error_code::ErrorCategory::ResourceLimit
    );
}

#[test]
fn ordered_and_unordered_roles_allow_complete_authored_write_model_fetches() {
    use type_bridge_contract::query_plan::DocumentRole;
    for schema in [schema(), schema_with_ordered_role()] {
        let mut read = PlanBuilder::new();
        let membership = read.exact(relation());
        read.fetch_held(membership, vec![DocumentRole::new(role(), false)]);
        read.build_plans(
            &schema,
            semantics(),
            false,
            type_bridge_contract::split::SplitLimits::CANONICAL,
        )
        .unwrap()
        .validate_model_projection()
        .unwrap();
        let mut write = PlanBuilder::new();
        let membership = write.exact(relation());
        write.delete(membership);
        write
            .build_plans(
                &schema,
                semantics(),
                true,
                type_bridge_contract::split::SplitLimits::CANONICAL,
            )
            .unwrap();
        write.fetch_held(membership, vec![DocumentRole::new(role(), false)]);
        write
            .build_plans(
                &schema,
                semantics(),
                false,
                type_bridge_contract::split::SplitLimits::CANONICAL,
            )
            .unwrap()
            .validate_model_projection()
            .unwrap();
    }
}

#[test]
fn authored_write_model_fetch_checks_ordinary_roles_after_an_ordered_role() {
    use type_bridge_contract::query_plan::DocumentRole;
    let schema = schema_with_ordered_and_unordered_roles();
    for complete in [false, true] {
        let mut write = PlanBuilder::new();
        let membership = write.exact(relation());
        write.delete(membership);
        let mut roles = vec![DocumentRole::new(role(), false)];
        if complete {
            roles.push(DocumentRole::new(
                RoleId::new("membership", "z-tail").unwrap(),
                false,
            ));
        }
        write.fetch_held(membership, roles);
        let built = write
            .build_plans(
                &schema,
                semantics(),
                false,
                type_bridge_contract::split::SplitLimits::CANONICAL,
            )
            .unwrap();
        if complete {
            built.validate_model_projection().unwrap();
        } else {
            let error = built.validate_model_projection().unwrap_err();
            assert_eq!(error.code().as_str(), "plan_returning_models_after_write");
            assert!(!error.message().contains("membership"));
        }
    }
}

#[test]
fn links_of_a_subtypes_relation_match_its_subtypes() {
    use type_bridge_contract::query_plan::decode_query_plan;
    let schema = schema_with_subtype_role();
    let child = TypeId::new(TypeKind::Relation, "child-membership").unwrap();
    for subtypes in [false, true] {
        let mut plan = PlanBuilder::new();
        let account = plan.exact(entity("account"));
        let membership = if subtypes {
            plan.subtypes(relation())
        } else {
            plan.exact(relation())
        };
        plan.links(membership, role(), account)
            .returning(vec![membership]);
        let built = plan.build(&schema, semantics()).unwrap();
        let links = built
            .pipeline()
            .iter()
            .flat_map(|stage| match stage {
                Stage::Match { patterns } => patterns.as_slice(),
                _ => &[],
            })
            .find_map(|pattern| match pattern {
                Pattern::Read(QueryPattern::Links {
                    include_subtypes, ..
                }) => Some(*include_subtypes),
                _ => None,
            });
        assert_eq!(links, Some(subtypes));
        assert_eq!(
            built.binding_types(membership).unwrap().contains(&child),
            subtypes
        );
        // An exact links keeps its bytes; the subtype mode round-trips.
        let bytes = built.canonical_bytes().unwrap();
        assert_eq!(
            String::from_utf8_lossy(&bytes).contains(r#""include_subtypes":true,"kind":"links""#),
            subtypes
        );
        let decoded = decode_query_plan(&bytes, &schema).unwrap();
        assert_eq!(decoded.canonical_bytes().unwrap(), bytes);
        assert_eq!(
            decoded.binding_types(membership),
            built.binding_types(membership)
        );
    }
}

#[test]
fn model_writes_refuse_missing_subtype_roles_before_staging() {
    use type_bridge_contract::query_plan::DocumentRole;
    let schema = schema_with_subtype_role();
    let mut plan = PlanBuilder::new();
    let membership = plan.subtypes(relation());
    plan.delete(membership);
    plan.fetch_held(membership, vec![DocumentRole::new(role(), false)]);
    let build = |plan: &PlanBuilder| {
        plan.build_plans(
            &schema,
            semantics(),
            false,
            type_bridge_contract::split::SplitLimits::CANONICAL,
        )
        .unwrap()
    };
    assert_eq!(
        build(&plan)
            .validate_model_projection()
            .unwrap_err()
            .code()
            .as_str(),
        "plan_returning_models_after_write"
    );
    let mut complete = PlanBuilder::new();
    let child = complete.exact(TypeId::new(TypeKind::Relation, "child-membership").unwrap());
    complete.delete(child);
    complete.fetch_held(
        child,
        vec![
            DocumentRole::new(role(), false),
            DocumentRole::new(RoleId::new("child-membership", "extra").unwrap(), false),
        ],
    );
    build(&complete).validate_model_projection().unwrap();
}

#[test]
fn generated_link_attaches_instead_of_replacing_existing_players() {
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    let membership = plan.exact(relation());
    plan.link(membership, role(), account);
    let built = plan.build(&schema(), semantics()).unwrap();
    assert!(matches!(
        &built.pipeline()[1],
        Stage::Attach { items } if matches!(&items[..], [type_bridge_contract::query_plan::AttachItem::Links { relation, player, .. }] if *relation == membership && *player == account)
    ));
}

#[test]
fn builder_refuses_typedb_3_14_query_rules_on_every_profile() {
    // Every SDK's plan builder wraps this builder, so the refusal reaches
    // every language from here.
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    let shift = plan.field(account, attribute("shift"));
    let other_shift = plan.field(account, attribute("shift"));
    plan.compare(
        QueryOperand::Binding { binding: shift },
        ValueComparator::Greater,
        QueryOperand::Binding {
            binding: other_shift,
        },
    );
    let error = plan
        .build(&schema_with_duration(), semantics())
        .unwrap_err();
    assert_eq!(error.code().as_str(), "query_plan_duration_range");
    assert!(
        error
            .message()
            .contains("compare a derived numeric value or use equality")
    );
}

#[test]
fn builder_fetch_matches_validated_document_plans() {
    use type_bridge_contract::query_plan::{DocumentRole, ThingDocument};
    for inserted in [false, true] {
        let mut plan = PlanBuilder::new();
        let account = if inserted {
            let account = plan.insert(entity("account"));
            plan.thing_field(account, field("id"), string("account-a"));
            account
        } else {
            plan.exact(entity("account"))
        };
        plan.fetch(account, vec![]);
        let built = plan.build(&schema(), semantics()).unwrap();
        // An inserted value is a parameter, like every literal of a write.
        let mut spec = PlanSpec {
            bindings: bindings(&["account"]),
            inputs: if inserted {
                vec![column(0, "id")]
            } else {
                vec![]
            },
            given_rows: inserted.then(|| vec![InputRow::new(vec![text("account-a")])]),
            operation: if inserted {
                Operation::Write {
                    returns: WriteReturns::Rows,
                }
            } else {
                Operation::Rows
            },
            pipeline: if inserted {
                vec![Stage::Insert {
                    things: vec![InsertThing {
                        binding: account,
                        type_id: entity("account"),
                        fields: vec![(field("id"), input_operand(0))],
                        players: vec![],
                    }],
                }]
            } else {
                vec![Stage::Match {
                    patterns: vec![pat(0, entity("account"))],
                }]
            },
            output: QueryOutput::Rows { columns: vec![] },
            managed_semantics: semantics(),
            functions: vec![],
        };
        spec.pipeline
            .push(Stage::Fetch(ThingDocument::new(account, vec![])));
        assert_eq!(
            built.canonical_bytes().unwrap(),
            QueryPlan::new(spec, &schema())
                .unwrap()
                .canonical_bytes()
                .unwrap()
        );
        assert_eq!(
            built.operation(),
            if inserted {
                Operation::Write {
                    returns: WriteReturns::Rows,
                }
            } else {
                Operation::Rows
            }
        );
    }
    let mut plan = PlanBuilder::new();
    let purchase = plan.exact(purchase_type());
    let roles = vec![
        DocumentRole::new(RoleId::new("purchase", "buyer").unwrap(), true),
        DocumentRole::new(RoleId::new("purchase", "item").unwrap(), false),
    ];
    plan.fetch(purchase, roles.clone());
    assert_eq!(
        plan.build(&schema(), semantics())
            .unwrap()
            .pipeline()
            .last(),
        Some(&Stage::Fetch(ThingDocument::new(purchase, roles)))
    );
}

#[test]
fn builder_fetch_conflicts_in_both_orders_including_empty_returning() {
    let terminals: [fn(&mut PlanBuilder); 3] = [
        |p| {
            p.returning(vec![]);
        },
        |p| {
            p.count();
        },
        |p| {
            p.exists();
        },
    ];
    for terminal in terminals {
        for fetch_first in [false, true] {
            let mut plan = PlanBuilder::new();
            let account = plan.exact(entity("account"));
            if fetch_first {
                plan.fetch(account, vec![]);
            }
            terminal(&mut plan);
            if !fetch_first {
                plan.fetch(account, vec![]);
            }
            assert_eq!(
                plan.build(&schema(), semantics())
                    .unwrap_err()
                    .code()
                    .as_str(),
                "query_plan_builder_terminal_conflict"
            );
        }
    }
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    plan.fetch(account, vec![]).fetch(account, vec![]);
    assert_eq!(
        plan.build(&schema(), semantics())
            .unwrap_err()
            .code()
            .as_str(),
        "query_plan_builder_fetch_once"
    );
}

#[test]
fn builder_fetch_then_delete_snapshots_but_delete_then_fetch_stays_invalid() {
    for fetch_first in [false, true] {
        let mut plan = PlanBuilder::new();
        let account = plan.exact(entity("account"));
        if fetch_first {
            plan.fetch(account, vec![]);
        }
        plan.delete(account);
        if !fetch_first {
            plan.fetch(account, vec![]);
        }
        let built = plan.build(&schema(), semantics());
        if fetch_first {
            let built = built.unwrap();
            assert!(matches!(built.pipeline()[1], Stage::Fetch(_)));
            assert!(matches!(built.pipeline()[2], Stage::Delete { .. }));
        } else {
            assert!(built.is_err());
        }
    }
}

#[test]
fn builder_fetch_remains_terminal_when_configured_before_a_write() {
    for prior_write in [false, true] {
        let mut plan = PlanBuilder::new();
        let account = plan.exact(entity("account"));
        if prior_write {
            let peer = plan.exact(entity("account"));
            plan.cross(account, peer)
                .update(peer, field("score"), literal(3));
        }
        plan.fetch(account, vec![])
            .update(account, field("score"), literal(7));
        let built = plan.build(&schema(), semantics()).unwrap();
        assert!(
            matches!(&built.pipeline()[1], Stage::Update { sets } if sets.len() == 1 + usize::from(prior_write))
        );
        assert!(matches!(built.pipeline()[2], Stage::Fetch(_)));
        assert_eq!(
            built.operation(),
            Operation::Write {
                returns: WriteReturns::Rows
            }
        );
    }
}

#[test]
fn bulk_inputs_equal_explicit_rows_and_preserve_row_order() {
    fn bulk(implicit: bool, rows: Vec<Vec<CanonicalValue>>) -> QueryPlan {
        let mut plan = PlanBuilder::new();
        let account = plan.insert(entity("account"));
        let operands = if implicit {
            plan.bind_rows(
                vec![
                    (Site::new(account, "id"), ValueTypeTag::String),
                    (Site::new(account, "score"), ValueTypeTag::Long),
                ],
                rows,
            )
        } else {
            let columns = vec![
                QueryOperand::Input {
                    column: plan.input("account_id", ValueTypeTag::String, false),
                },
                QueryOperand::Input {
                    column: plan.input("account_score", ValueTypeTag::Long, false),
                },
            ];
            for row in rows {
                plan.row(row.into_iter().map(Some).collect());
            }
            columns
        };
        plan.thing_field(account, field("id"), operands[0].clone())
            .thing_field(account, field("score"), operands[1].clone());
        plan.build(&schema(), semantics()).unwrap()
    }
    let rows = vec![
        vec![text("account-1").unwrap(), CanonicalValue::Long(1)],
        vec![text("account-2").unwrap(), CanonicalValue::Long(2)],
    ];
    let implicit = bulk(true, rows.clone());
    let explicit = bulk(false, rows);
    assert_eq!(
        implicit.canonical_bytes().unwrap(),
        explicit.canonical_bytes().unwrap()
    );
}

#[test]
fn bulk_inputs_refuse_ragged_rows_mixed_forms_and_bad_value_types() {
    for case in [
        "ragged",
        "second_bulk",
        "scalar_after",
        "scalar_before",
        "explicit_before",
        "explicit_after",
        "wrong_type",
        "unknown_site",
        "empty",
    ] {
        let mut plan = PlanBuilder::new();
        let account = plan.insert(entity("account"));
        if case == "scalar_before" {
            plan.bind_value(Site::new(account, "id"), text("account-1").unwrap());
        }
        if case == "explicit_before" {
            plan.input("id", ValueTypeTag::String, false);
        }
        let columns = if case == "unknown_site" {
            vec![(Site::new(id(99), "id"), ValueTypeTag::String)]
        } else {
            vec![(Site::new(account, "id"), ValueTypeTag::String)]
        };
        let rows = match case {
            "ragged" => vec![vec![]],
            "empty" => vec![],
            "wrong_type" => vec![vec![CanonicalValue::Long(1)]],
            _ => vec![vec![text("account-1").unwrap()]],
        };
        let operands = plan.bind_rows(columns.clone(), rows.clone());
        if case == "second_bulk" {
            plan.bind_rows(columns, rows);
        }
        if case == "scalar_after" {
            plan.bind_value(Site::new(account, "id"), text("account-1").unwrap());
        }
        if case == "explicit_after" {
            plan.row(vec![text("account-1")]);
        }
        if let Some(operand) = operands.first() {
            plan.thing_field(account, field("id"), operand.clone());
        }
        let error = plan.build(&schema(), semantics()).unwrap_err();
        if case == "empty" {
            assert_eq!(error.code().as_str(), "query_invocation_missing_inputs");
        } else if case == "wrong_type" {
            assert_eq!(error.code().as_str(), "query_invocation_value_type");
        } else {
            assert_eq!(
                error.code().as_str(),
                match case {
                    "ragged" => "plan_builder_row_arity",
                    "unknown_site" => "plan_builder_unknown_site",
                    _ => "plan_builder_mixed_inputs",
                }
            );
        }
    }
}

#[test]
fn held_snapshot_terminal_matches_fetch_before_delete() {
    let make = |late| {
        let mut plan = PlanBuilder::new();
        let account = plan.exact(entity("account"));
        if late {
            plan.delete(account).fetch_held(account, vec![]);
        } else {
            plan.fetch(account, vec![]).delete(account);
        }
        plan.build(&schema(), semantics()).unwrap()
    };
    assert_eq!(
        make(true).canonical_bytes().unwrap(),
        make(false).canonical_bytes().unwrap()
    );
}

#[test]
fn generated_assignment_names_and_iid_use_core_validation() {
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    let score = plan.field(account, attribute("score"));
    let value = plan.let_value(
        Site::new(account, "score"),
        sub(QueryOperand::Binding { binding: score }, literal(1)),
    );
    plan.update(
        account,
        field("score"),
        QueryOperand::Binding { binding: value },
    );
    assert_eq!(
        plan.build(&schema(), semantics()).unwrap().bindings()[2]
            .variable()
            .as_str(),
        "account_score_2"
    );
    plan.by_iid(account, "bad iid");
    assert_eq!(
        plan.build(&schema(), semantics())
            .unwrap_err()
            .code()
            .as_str(),
        "query_plan_invalid_iid"
    );
}

#[test]
fn model_bulk_groups_shapes_splits_limits_and_preserves_explicit_bytes() {
    use type_bridge_contract::split::SplitLimits;
    let row = |name: &str, score: Option<i64>| {
        let mut row = vec![(field("id"), text(name).unwrap())];
        if let Some(score) = score {
            row.push((field("score"), CanonicalValue::Long(score)));
        }
        row
    };
    let mut p = PlanBuilder::new();
    let account = p.insert(entity("account"));
    p.bind_model_rows(
        account,
        vec![
            row("a", Some(1)),
            row("b", None),
            row("c", Some(2)),
            row("d", Some(3)),
        ],
    )
    .fetch_held(account, vec![]);
    let built = p
        .build_plans(
            &schema(),
            semantics(),
            false,
            SplitLimits::new(2, usize::MAX),
        )
        .unwrap();
    assert_eq!(built.plans().len(), 3);
    assert_eq!(
        built
            .bulk_chunks()
            .unwrap()
            .map(|group| group.positions.to_vec())
            .collect::<Vec<_>>(),
        vec![vec![0, 2], vec![3], vec![1]]
    );
    let mut explicit = PlanBuilder::new();
    let account = explicit.insert(entity("account"));
    let id_value = explicit.input("account_id", ValueTypeTag::String, false);
    let score_value = explicit.input("account_score", ValueTypeTag::Long, false);
    explicit
        .thing_field(
            account,
            field("id"),
            QueryOperand::Input { column: id_value },
        )
        .thing_field(
            account,
            field("score"),
            QueryOperand::Input {
                column: score_value,
            },
        )
        .fetch(account, vec![]);
    explicit
        .row(vec![text("a"), Some(CanonicalValue::Long(1))])
        .row(vec![text("c"), Some(CanonicalValue::Long(2))]);
    assert_eq!(
        built.plans()[0].canonical_bytes().unwrap(),
        explicit
            .build(&schema(), semantics())
            .unwrap()
            .canonical_bytes()
            .unwrap()
    );
}

#[test]
fn empty_bulk_has_no_plans_and_zero_field_rows_are_single_plans() {
    use type_bridge_contract::split::SplitLimits;
    for count in [0, 3] {
        let mut p = PlanBuilder::new();
        let thing = p.insert(entity("other"));
        p.bind_model_rows(thing, vec![vec![]; count])
            .fetch_held(thing, vec![]);
        let built = p
            .build_plans(&schema(), semantics(), false, SplitLimits::CANONICAL)
            .unwrap();
        assert_eq!(built.plans().len(), count);
        assert_eq!(built.bulk_chunks().unwrap().len(), count);
        for (position, plan) in built.plans().iter().enumerate() {
            assert_eq!(plan.given_rows(), None);
            assert_eq!(
                built
                    .bulk_chunks()
                    .unwrap()
                    .nth(position)
                    .unwrap()
                    .positions,
                vec![position]
            );
        }
    }
}

#[test]
fn model_bulk_refuses_mixed_programs_and_wrong_domains() {
    use type_bridge_contract::split::SplitLimits;
    for mixed in [false, true] {
        let mut p = PlanBuilder::new();
        let account = p.insert(entity("account"));
        p.bind_model_rows(account, vec![vec![(field("id"), CanonicalValue::Long(1))]]);
        if mixed {
            p.insert(entity("other"));
        }
        let error = p
            .build_plans(&schema(), semantics(), false, SplitLimits::CANONICAL)
            .unwrap_err();
        assert_eq!(
            error.code().as_str(),
            if mixed {
                "plan_builder_mixed_inputs"
            } else {
                "query_plan_write_value_type"
            }
        );
    }
}

#[test]
fn model_bulk_split_honours_the_recordings_selected_query_limits() {
    use type_bridge_contract::limits::QueryLimits;
    use type_bridge_contract::split::SplitLimits;
    let build = |limits| {
        let mut builder = PlanBuilder::with_limits(limits);
        let account = builder.insert(entity("account"));
        builder
            .bind_model_rows(
                account,
                vec![
                    vec![(field("id"), text("a").unwrap())],
                    vec![(field("id"), text("b").unwrap())],
                ],
            )
            .fetch_held(account, vec![]);
        builder
    };
    let reference = build(QueryLimits::CANONICAL)
        .build_plans(
            &schema(),
            semantics(),
            false,
            SplitLimits::new(1, usize::MAX),
        )
        .unwrap();
    for selected in ["rows", "canonical_bytes", "input_bytes"] {
        let mut limits = QueryLimits::CANONICAL;
        match selected {
            "rows" => limits.structural.input_rows = 1,
            "canonical_bytes" => {
                limits.codec.max_bytes = reference.plans()[0].canonical_bytes().unwrap().len();
                limits.codec.max_string_bytes = limits.codec.max_bytes;
            }
            _ => {
                limits.structural.input_bytes =
                    serde_json::to_vec(reference.plans()[0].given_rows().unwrap())
                        .unwrap()
                        .len()
            }
        }
        let result =
            build(limits).build_plans(&schema(), semantics(), false, SplitLimits::CANONICAL);
        assert!(
            result.is_ok(),
            "selected {selected} must split, not refuse: {:?}",
            result.as_ref().err()
        );
        let result = result.unwrap();
        assert_eq!(result.plans().len(), 2, "selected {selected}");
        for (actual, expected) in result.plans().iter().zip(reference.plans()) {
            assert_eq!(
                actual.canonical_bytes().unwrap(),
                expected.canonical_bytes().unwrap()
            );
        }
    }
}

#[test]
fn configured_binding_policy_owns_wide_authoring_and_wire_revalidation() {
    use type_bridge_contract::limits::QueryLimits;
    use type_bridge_contract::query_plan::{decode_query_plan, decode_query_plan_with_limits};
    let mut limits = QueryLimits::PLAN;
    limits.structural.bindings = 512;
    limits.structural.boolean_terms = 512;
    let mut builder = PlanBuilder::with_limits(limits);
    let first = builder.exact(entity("account"));
    for _ in 1..300 {
        let next = builder.exact(entity("account"));
        builder.cross(first, next);
    }
    builder.count();
    let wide = builder.build(&schema(), semantics()).unwrap();
    assert_eq!(wide.bindings().len(), 300);
    let bytes = wide.canonical_bytes().unwrap();
    assert_eq!(
        decode_query_plan_with_limits(&bytes, &schema(), limits)
            .unwrap()
            .canonical_bytes()
            .unwrap(),
        bytes
    );
    assert_eq!(
        decode_query_plan(&bytes, &schema())
            .unwrap_err()
            .code()
            .as_str(),
        "query_plan_binding_limit"
    );
    let mut default = PlanBuilder::new();
    for _ in 0..257 {
        default.exact(entity("account"));
    }
    default.count();
    assert_eq!(
        default
            .build(&schema(), semantics())
            .unwrap_err()
            .code()
            .as_str(),
        "query_plan_binding_limit"
    );
}

#[test]
fn comparisons_reject_incompatible_literal_and_input_domains_at_build() {
    use type_bridge_contract::value::CanonicalString;
    let naive = CanonicalValue::DateTime("2024-01-01T00:00:00".parse().unwrap());
    let zoned = CanonicalValue::DateTimeTz("2024-01-01T00:00:00Z".parse().unwrap());
    for (left, right) in [
        (CanonicalValue::Long(1), CanonicalValue::Boolean(true)),
        (
            CanonicalValue::String(CanonicalString::new("x").unwrap()),
            CanonicalValue::Long(1),
        ),
        (naive.clone(), zoned.clone()),
        (zoned, naive),
        (
            CanonicalValue::Date("2024-01-01".parse().unwrap()),
            CanonicalValue::DateTime("2024-01-01T00:00:00".parse().unwrap()),
        ),
    ] {
        for use_input in [false, true] {
            let mut plan = PlanBuilder::new();
            let account = plan.exact(entity("account"));
            let right = if use_input {
                plan.bind_value(Site::new(account, "comparison"), right.clone())
            } else {
                QueryOperand::Literal {
                    value: right.clone(),
                }
            };
            plan.compare(
                QueryOperand::Literal {
                    value: left.clone(),
                },
                ValueComparator::Equal,
                right,
            );
            plan.count();
            assert_eq!(
                plan.build(&schema(), semantics())
                    .unwrap_err()
                    .code()
                    .as_str(),
                "query_plan_value_type_mismatch"
            );
        }
    }
    for value in [
        CanonicalValue::Boolean(true),
        CanonicalValue::String(CanonicalString::new("1").unwrap()),
    ] {
        let mut plan = PlanBuilder::new();
        let account = plan.exact(entity("account"));
        let balance = plan.field(account, attribute("balance"));
        let right = plan.bind_value(Site::new(account, "comparison"), value);
        plan.compare(
            QueryOperand::Binding { binding: balance },
            ValueComparator::Greater,
            right,
        );
        plan.count();
        assert_eq!(
            plan.build(&schema(), semantics())
                .unwrap_err()
                .code()
                .as_str(),
            "query_plan_value_type_mismatch"
        );
    }
}

#[test]
fn numeric_comparisons_preserve_cross_domain_compatibility() {
    use type_bridge_contract::value::{CanonicalDouble, DecimalValue};
    for value in [
        CanonicalValue::Long(1),
        CanonicalValue::Double(CanonicalDouble::new(1.5).unwrap()),
        CanonicalValue::Decimal(DecimalValue::new("1.5").unwrap()),
    ] {
        let mut plan = PlanBuilder::new();
        let account = plan.exact(entity("account"));
        let balance = plan.field(account, attribute("balance"));
        let right = plan.bind_value(Site::new(account, "comparison"), value);
        plan.compare(
            QueryOperand::Binding { binding: balance },
            ValueComparator::Greater,
            right,
        );
        plan.count();
        plan.build(&schema(), semantics()).unwrap();
    }
}

#[test]
fn generic_exact_abstract_read_requires_explicit_subtypes() {
    let mut exact = PlanBuilder::new();
    exact.exact(entity("abstract_account"));
    exact.count();
    let error = exact.build(&schema(), semantics()).unwrap_err();
    assert_eq!(error.code().as_str(), "query_plan_abstract_exact_read");
    assert!(error.message().contains("abstract_account"));
    assert!(error.message().contains("subtypes"));

    let mut subtypes = PlanBuilder::new();
    subtypes.subtypes(entity("abstract_account"));
    subtypes.count();
    subtypes.build(&schema(), semantics()).unwrap();
}

#[test]
fn exact_abstract_reads_are_refused_in_nested_scopes() {
    let abstract_read = QueryPattern::Isa {
        binding: id(1),
        type_id: entity("abstract_account"),
        include_subtypes: false,
    };
    for nested in [
        QueryPattern::Not {
            patterns: vec![abstract_read.clone()],
        },
        QueryPattern::Try {
            patterns: vec![abstract_read.clone()],
        },
        QueryPattern::Or {
            branches: vec![vec![abstract_read.clone()], vec![abstract_read]],
        },
    ] {
        let request = spec(
            vec![Stage::Match {
                patterns: vec![pat(0, entity("account")), nested.into()],
            }],
            vec![0],
        );
        let error = QueryPlan::new(request, &schema()).unwrap_err();
        assert_eq!(error.code().as_str(), "query_plan_abstract_exact_read");
    }
}

fn text_of(plan: &QueryPlan) -> String {
    String::from_utf8(plan.canonical_bytes().unwrap()).unwrap()
}

#[test]
fn read_plans_do_not_depend_on_condition_order() {
    let read = |reversed: bool| {
        let mut plan = PlanBuilder::new();
        let account = plan.exact(entity("account"));
        let member = plan.exact(relation());
        let conditions: [&dyn Fn(&mut PlanBuilder); 4] = [
            &|plan| {
                let score = plan.field_value(account, attribute("score"));
                plan.compare(
                    binding_operand(score.get()),
                    ValueComparator::Greater,
                    literal(1),
                );
            },
            &|plan| {
                let balance = plan.field_value(account, attribute("balance"));
                plan.compare(
                    binding_operand(balance.get()),
                    ValueComparator::Less,
                    literal(9),
                );
            },
            &|plan| {
                plan.not();
                let key = plan.field(account, attribute("id"));
                plan.compare(
                    binding_operand(key.get()),
                    ValueComparator::Equal,
                    string("gone"),
                )
                .end();
            },
            &|plan| {
                plan.links(member, role(), account);
            },
        ];
        let order: Vec<_> = if reversed {
            conditions.iter().rev().collect()
        } else {
            conditions.iter().collect()
        };
        for condition in order {
            condition(&mut plan);
        }
        plan.returning(vec![account]);
        plan.build(&schema(), semantics()).unwrap()
    };
    let (forward, backward) = (read(false), read(true));
    assert_eq!(text_of(&forward), text_of(&backward));
    // Created bindings keep their ids; names come from labels.
    let names: Vec<_> = forward
        .bindings()
        .iter()
        .map(|binding| binding.variable().as_str())
        .collect();
    assert_eq!(
        names,
        [
            "account",
            "membership",
            "account_balance",
            "account_score",
            "account_id"
        ]
    );
    let inputs: Vec<_> = forward
        .inputs()
        .iter()
        .map(|input| input.public_name().as_str())
        .collect();
    assert_eq!(inputs, ["score", "balance", "id"]);
}

#[test]
fn nested_field_values_are_reused_within_their_scope() {
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    plan.not();
    let first = plan.field_value(account, attribute("score"));
    assert_eq!(plan.field_value(account, attribute("score")), first);
    plan.end().or();
    let left = plan.field_value(account, attribute("score"));
    plan.or_branch();
    let right = plan.field_value(account, attribute("score"));
    plan.end();
    assert_ne!(left, first);
    assert_ne!(left, right);
    let root = plan.field_value(account, attribute("score"));
    assert!(![first, left, right].contains(&root));
    assert_eq!(plan.field_value(account, attribute("score")), root);
}

#[test]
fn nested_patterns_admit_iid_isa_require_links_and_reachability() {
    use type_bridge_contract::id::FunctionId;
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    let peer = plan.exact(entity("account"));
    let member = plan.exact(relation());
    let score = plan.field_value(account, attribute("score"));
    plan.links_as(member, relation(), role(), account)
        .reachable(account, peer, relation(), role(), role(), 1..=2)
        .not()
        .by_iid(peer, "0x1e00000000000000000001")
        .end()
        .not()
        .isa(peer, entity("child_account"), false)
        .end()
        .select(vec![account, score])
        .require(vec![score])
        .returning(vec![account]);
    let built = plan.build(&schema(), semantics()).unwrap();
    let Stage::Match { patterns } = &built.pipeline()[0] else {
        panic!("leading match")
    };
    assert!(patterns.iter().any(|pattern| matches!(pattern,
        Pattern::Read(QueryPattern::Links { relation, .. }) if *relation == member)));
    assert!(patterns.iter().any(|pattern| matches!(
        pattern,
        Pattern::Read(QueryPattern::Reachable {
            min_depth: 1,
            max_depth: 2,
            ..
        })
    )));
    assert!(patterns.iter().any(|pattern| matches!(pattern,
        Pattern::Read(QueryPattern::Not { patterns }) if matches!(patterns.as_slice(), [
            QueryPattern::Isa { binding, include_subtypes: false, .. },
        ] if *binding == peer))));
    assert!(patterns.iter().any(|pattern| matches!(pattern,
        Pattern::Read(QueryPattern::Not { patterns }) if matches!(patterns.as_slice(), [
            QueryPattern::Iid { binding, iid: QueryOperand::Literal { .. } },
        ] if *binding == peer))));
    assert_eq!(
        built.pipeline()[1..],
        [
            Stage::Select {
                bindings: vec![account, score]
            },
            Stage::Require {
                bindings: vec![score]
            },
        ]
    );
    // A schema function call is recorded; plan validation then needs the
    // function in the schema.
    let mut call = PlanBuilder::new();
    let account = call.exact(entity("account"));
    let result = call.function_call(
        FunctionId::new("rank").unwrap(),
        vec![binding_operand(account.get()), literal(1)],
    );
    assert_eq!(result, id(1));
    call.returning(vec![account, result]);
    assert!(call.build(&schema(), semantics()).is_err());
}

#[test]
fn read_stages_between_writes_keep_write_merging_and_fetch_placement() {
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    plan.update(account, field("score"), literal(1))
        .select(vec![account])
        .distinct()
        .update(account, field("balance"), literal(2))
        .fetch(account, vec![]);
    let built = plan.build(&schema(), semantics()).unwrap();
    let kinds: Vec<_> = built
        .pipeline()
        .iter()
        .map(|stage| serde_json::to_value(stage).unwrap()["kind"].clone())
        .collect();
    assert_eq!(
        kinds,
        ["match", "update", "select", "distinct", "update", "fetch"]
    );
    // A fetch recorded before a thing delete snapshots it, counting read
    // stages in its position.
    let mut snapshot = PlanBuilder::new();
    let account = snapshot.exact(entity("account"));
    snapshot
        .select(vec![account])
        .distinct()
        .fetch(account, vec![])
        .delete(account);
    let built = snapshot.build(&schema(), semantics()).unwrap();
    let kinds: Vec<_> = built
        .pipeline()
        .iter()
        .map(|stage| serde_json::to_value(stage).unwrap()["kind"].clone())
        .collect();
    assert_eq!(kinds, ["match", "select", "distinct", "fetch", "delete"]);
}

#[test]
fn read_terminals_project_their_selection_and_windows_are_ordered() {
    use type_bridge_contract::query_plan::{OrderDirection, OrderTerm};
    let count = |select: bool| {
        let mut plan = PlanBuilder::new();
        let account = plan.exact(entity("account"));
        let item = plan.exact(entity("item"));
        plan.cross(account, item);
        if select {
            plan.select(vec![account]);
        }
        plan.count();
        plan.build(&schema(), semantics()).unwrap()
    };
    assert_eq!(
        count(false).pipeline()[1..],
        [
            Stage::Select {
                bindings: vec![id(0), id(1)]
            },
            Stage::Distinct
        ]
    );
    assert_eq!(count(false).operation(), Operation::Count);
    assert_eq!(
        count(true).pipeline()[1..],
        [
            Stage::Select {
                bindings: vec![id(0)]
            },
            Stage::Distinct
        ]
    );
    let mut window = PlanBuilder::new();
    let account = window.exact(entity("account"));
    window
        .select(vec![account])
        .distinct()
        .limit(2)
        .returning(vec![account]);
    let built = window.build(&schema(), semantics()).unwrap();
    assert_eq!(built.bindings()[1].variable().as_str(), "account_iid");
    assert_eq!(
        built.pipeline()[1..],
        [
            Stage::Select {
                bindings: vec![id(0), id(1)]
            },
            Stage::Distinct,
            Stage::Sort {
                terms: vec![OrderTerm::new(id(1), OrderDirection::Ascending)]
            },
            Stage::Limit { rows: 2 },
        ]
    );
}

#[test]
fn partial_statistics_can_be_absent_and_still_order_rows() {
    use type_bridge_contract::query_plan::{OrderDirection, OrderTerm, Reducer, decode_query_plan};
    let reduce = |groups: bool, optional: bool, sorted: bool| {
        let mut plan = PlanBuilder::new();
        let account = plan.exact(entity("account"));
        if optional {
            plan.optional();
        }
        let score = plan.field_value(account, attribute("score"));
        if optional {
            plan.end();
        }
        let reducers = [(Reducer::Max, Some(score)), (Reducer::Std, Some(score))];
        let results = plan.reduce(if groups { vec![account] } else { vec![] }, &reducers);
        if sorted {
            plan.sort(vec![OrderTerm::new(results[0], OrderDirection::Ascending)]);
        }
        plan.returning(results);
        plan.build(&schema(), semantics())
    };
    reduce(false, false, false).unwrap();
    reduce(true, false, true).unwrap();
    reduce(true, true, false).unwrap();
    // A max that may be absent (an optional input per group, or no rows for
    // a global reduce) still orders rows: TypeDB sorts absence first
    // ascending.
    for plan in [reduce(true, true, true), reduce(false, false, true)] {
        let bytes = plan.unwrap().canonical_bytes().unwrap();
        let decoded = decode_query_plan(&bytes, &schema()).unwrap();
        assert_eq!(decoded.canonical_bytes().unwrap(), bytes);
    }
}

#[test]
fn read_plans_refuse_unconnected_bindings_unless_cross_joined() {
    let code = |plan: &PlanBuilder| {
        plan.build(&schema(), semantics())
            .err()
            .map(|error| error.code().as_str().to_owned())
    };
    let pair = |connect: &dyn Fn(
        &mut PlanBuilder,
        type_bridge_contract::migration_assertion::BindingId,
        type_bridge_contract::migration_assertion::BindingId,
    )| {
        let mut plan = PlanBuilder::new();
        let left = plan.exact(entity("account"));
        let right = plan.exact(entity("account"));
        connect(&mut plan, left, right);
        plan.returning(vec![left, right]);
        plan
    };
    let disconnected = Some("query_plan_disconnected".to_owned());
    assert_eq!(code(&pair(&|_, _, _| {})), disconnected);
    assert_eq!(
        code(&pair(&|plan, left, right| {
            plan.cross(left, right);
        })),
        None
    );
    // A value comparison of their fields connects them.
    assert_eq!(
        code(&pair(&|plan, left, right| {
            let a = plan.field(left, attribute("score"));
            let b = plan.field(right, attribute("score"));
            plan.compare(
                binding_operand(a.get()),
                ValueComparator::Less,
                binding_operand(b.get()),
            );
        })),
        None
    );
    // A relation linking both connects them; a negated one does not.
    let linked = |negated: bool| {
        pair(&move |plan, left, right| {
            if negated {
                plan.not();
            }
            let member = plan.exact(relation());
            plan.links(member, role(), left)
                .links(member, role(), right);
            if negated {
                plan.end();
            }
        })
    };
    assert_eq!(code(&linked(false)), None);
    assert_eq!(code(&linked(true)), disconnected);
    // A disjunction connects what every branch connects.
    let either = |both: bool| {
        pair(&move |plan, left, right| {
            let a = plan.field(left, attribute("score"));
            let b = plan.field(right, attribute("score"));
            plan.or()
                .compare(
                    binding_operand(a.get()),
                    ValueComparator::Less,
                    binding_operand(b.get()),
                )
                .or_branch();
            if both {
                plan.compare(
                    binding_operand(a.get()),
                    ValueComparator::Greater,
                    binding_operand(b.get()),
                );
            } else {
                plan.compare(
                    binding_operand(a.get()),
                    ValueComparator::Greater,
                    literal(0),
                );
            }
            plan.end();
        })
    };
    assert_eq!(code(&either(true)), None);
    assert_eq!(code(&either(false)), disconnected);
    // A write is checked the same way; a relation it inserts between the
    // two, a declared cross join, or a key lookup (`get`, at most one row)
    // connects them.
    let write = |relate: &dyn Fn(
        &mut PlanBuilder,
        type_bridge_contract::migration_assertion::BindingId,
        type_bridge_contract::migration_assertion::BindingId,
    )| {
        let mut write = PlanBuilder::new();
        let left = write.exact(entity("account"));
        let right = write.exact(entity("account"));
        relate(&mut write, left, right);
        write
            .update(left, field("score"), literal(1))
            .update(right, field("score"), literal(2));
        write
    };
    assert_eq!(code(&write(&|_, _, _| {})), disconnected);
    assert_eq!(
        code(&write(&|plan, left, right| {
            plan.cross(left, right);
        })),
        None
    );
    assert_eq!(
        code(&write(&|plan, left, right| {
            let member = plan.insert(relation());
            plan.thing_player(member, role(), left)
                .thing_player(member, role(), right);
        })),
        None
    );
    assert_eq!(
        code(&write(&|plan, left, _| {
            let key = plan.field(left, attribute("id"));
            plan.compare(
                binding_operand(key.get()),
                ValueComparator::Equal,
                string("a"),
            );
        })),
        None
    );
    // A non-key equality pins nothing.
    assert_eq!(
        code(&write(&|plan, left, _| {
            let score = plan.field(left, attribute("score"));
            plan.compare(
                binding_operand(score.get()),
                ValueComparator::Equal,
                literal(3),
            );
        })),
        disconnected
    );
}

#[test]
fn optional_bindings_are_read_and_selected_like_others() {
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    plan.optional();
    let membership = plan.exact(relation());
    plan.links(membership, role(), account).end();
    plan.select(vec![account, membership])
        .distinct()
        .returning(vec![account, membership]);
    let built = plan.build(&schema(), semantics()).unwrap();
    let Stage::Match { patterns } = &built.pipeline()[0] else {
        panic!("leading match")
    };
    assert!(patterns.iter().any(|pattern| matches!(pattern,
        Pattern::Read(QueryPattern::Try { patterns }) if patterns.len() == 2)));
    // An optional binding cannot be required in this vocabulary.
    let mut required = PlanBuilder::new();
    let account = required.exact(entity("account"));
    required.optional();
    let membership = required.exact(relation());
    required.links(membership, role(), account).end();
    required
        .select(vec![account, membership])
        .require(vec![membership])
        .returning(vec![account]);
    assert_eq!(
        required
            .build(&schema(), semantics())
            .unwrap_err()
            .code()
            .as_str(),
        "query_plan_require_optional_reserved"
    );
}

#[test]
fn staged_reads_run_on_their_own_literal_rows() {
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    let score = plan.field(account, attribute("score"));
    plan.compare(
        binding_operand(score.get()),
        ValueComparator::Greater,
        literal(1),
    )
    .returning(vec![account]);
    // The caller brings no rows; the literal travels in the plan's own.
    let staged = plan
        .build_staged(&schema(), semantics(), vec![], vec![])
        .unwrap();
    assert_eq!(
        staged.rows(),
        [InputRow::new(vec![Some(CanonicalValue::Long(1))])]
    );
}

#[test]
fn counts_over_several_input_rows_select_each_input_column() {
    let count = |rows: i64| {
        let mut plan = PlanBuilder::new();
        let floor = plan.input("floor", ValueTypeTag::Long, false);
        let account = plan.exact(entity("account"));
        let score = plan.field(account, attribute("score"));
        plan.compare(
            binding_operand(score.get()),
            ValueComparator::GreaterOrEqual,
            QueryOperand::Input { column: floor },
        );
        for value in 0..rows {
            plan.row(vec![Some(CanonicalValue::Long(value))]);
        }
        plan.count();
        plan.build(&schema(), semantics()).unwrap()
    };
    // One row: the distinct things.
    assert_eq!(
        count(1).pipeline()[1..],
        [
            Stage::Select {
                bindings: vec![id(0)]
            },
            Stage::Distinct
        ]
    );
    // Several rows, or a template: each row still counts its own matches.
    for rows in [0, 2] {
        let built = count(rows);
        let given = built
            .bindings()
            .iter()
            .find(|binding| binding.variable().as_str() == "floor_given")
            .expect("the input is forwarded")
            .id();
        assert_eq!(
            built.pipeline()[1..],
            [
                Stage::Select {
                    bindings: vec![id(0), given]
                },
                Stage::Distinct
            ]
        );
        let Stage::Match { patterns } = &built.pipeline()[0] else {
            panic!("leading match")
        };
        assert!(patterns.contains(&Pattern::Let {
            binding: given,
            expr: Expr::Operand(input_operand(0)),
        }));
    }
}

#[test]
fn a_disjunction_connects_what_each_branch_joins_through_its_own_things() {
    // Each branch links both accounts through a relation of its own.
    let mut plan = PlanBuilder::new();
    let left = plan.exact(entity("account"));
    let right = plan.exact(entity("account"));
    plan.or();
    let first = plan.exact(relation());
    plan.links(first, role(), left)
        .links(first, role(), right)
        .or_branch();
    let second = plan.exact(relation());
    plan.links(second, role(), left)
        .links(second, role(), right)
        .end()
        .returning(vec![left, right]);
    plan.build(&schema(), semantics()).unwrap();
    // One branch links both; the other links one and compares scores.
    let mut plan = PlanBuilder::new();
    let left = plan.exact(entity("account"));
    let right = plan.exact(entity("account"));
    let member = plan.exact(relation());
    let low = plan.field(left, attribute("score"));
    let high = plan.field(right, attribute("score"));
    plan.or()
        .links(member, role(), left)
        .links(member, role(), right)
        .or_branch()
        .links(member, role(), left)
        .compare(
            binding_operand(low.get()),
            ValueComparator::Less,
            binding_operand(high.get()),
        )
        .end()
        .returning(vec![left, right]);
    plan.build(&schema(), semantics()).unwrap();
}

#[test]
fn tied_fields_refine_to_a_fixpoint_through_comparisons_and_lets() {
    let build = |swap: bool, through_let: bool| {
        let mut plan = PlanBuilder::new();
        let account = plan.exact(entity("account"));
        let fields: Vec<_> = (0..4)
            .map(|_| plan.field(account, attribute("score")))
            .collect();
        let mut pairs = [(fields[0], fields[1]), (fields[2], fields[3])];
        if swap {
            pairs.reverse();
        }
        for (low, high) in pairs {
            if through_let {
                let gap = plan.let_value(
                    Site::new(account, "gap"),
                    sub(binding_operand(low.get()), binding_operand(high.get())),
                );
                plan.compare(
                    binding_operand(gap.get()),
                    ValueComparator::Greater,
                    literal(0),
                );
            } else {
                plan.compare(
                    binding_operand(low.get()),
                    ValueComparator::Less,
                    binding_operand(high.get()),
                );
            }
        }
        plan.returning(vec![account]);
        plan.build(&schema(), semantics())
            .unwrap()
            .canonical_bytes()
            .unwrap()
    };
    for through_let in [false, true] {
        assert_eq!(build(false, through_let), build(true, through_let));
    }
}

#[test]
fn a_count_after_a_window_selects_what_the_sort_reads() {
    use type_bridge_contract::query_plan::{OrderDirection, OrderTerm};
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    let score = plan.field(account, attribute("score"));
    plan.sort(vec![OrderTerm::new(score, OrderDirection::Ascending)])
        .limit(2)
        .count();
    let built = plan.build(&schema(), semantics()).unwrap();
    assert!(
        matches!(&built.pipeline()[1..], [
            Stage::Select { bindings },
            Stage::Distinct,
            Stage::Sort { .. },
            Stage::Limit { rows: 2 },
        ] if bindings.len() == 2 && bindings.contains(&account)),
        "{:?}",
        built.pipeline()
    );
}

#[test]
fn a_window_breaks_ties_by_its_visible_values_after_iids() {
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    let score = plan.field(account, attribute("score"));
    plan.limit(3).returning(vec![account, score]);
    let built = plan.build(&schema(), semantics()).unwrap();
    let Stage::Sort { terms } = &built.pipeline()[1] else {
        panic!("{:?}", built.pipeline())
    };
    let names: Vec<_> = terms
        .iter()
        .map(|term| {
            built.bindings()[usize::from(term.binding().get())]
                .variable()
                .as_str()
        })
        .collect();
    assert_eq!(names, ["account_iid", "account_score"]);
}

#[test]
fn write_plans_take_the_canonical_form() {
    use type_bridge_contract::query_plan::{OrderDirection, OrderTerm};
    // The order of a write's conditions cannot change its bytes.
    let build = |swap: bool| {
        let mut plan = PlanBuilder::new();
        let account = plan.exact(entity("account"));
        let score = plan.field(account, attribute("score"));
        let id = plan.field(account, attribute("id"));
        let conditions = [
            (
                binding_operand(score.get()),
                ValueComparator::Greater,
                literal(0),
            ),
            (
                binding_operand(id.get()),
                ValueComparator::Equal,
                string("a"),
            ),
        ];
        for index in if swap { [1, 0] } else { [0, 1] } {
            let (left, comparator, right) = conditions[index].clone();
            plan.compare(left, comparator, right);
        }
        plan.update(account, field("score"), literal(9));
        plan.build(&schema(), semantics())
            .unwrap()
            .canonical_bytes()
            .unwrap()
    };
    assert_eq!(build(false), build(true));
    // A window after a write is ordered by the IIDs of what it returns.
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    plan.update(account, field("score"), literal(1))
        .limit(1)
        .returning(vec![account]);
    let built = plan.build(&schema(), semantics()).unwrap();
    let iid = built
        .bindings()
        .iter()
        .find(|binding| binding.variable().as_str() == "account_iid")
        .expect("the tie-break")
        .id();
    assert!(
        matches!(&built.pipeline()[1..], [
            Stage::Update { .. },
            Stage::Sort { terms },
            Stage::Limit { rows: 1 },
        ] if *terms == vec![OrderTerm::new(iid, OrderDirection::Ascending)]),
        "{:?}",
        built.pipeline()
    );
    // So is a window before one (`where.limit.set`).
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    plan.limit(1).update(account, field("score"), literal(1));
    let built = plan.build(&schema(), semantics()).unwrap();
    assert!(
        matches!(
            &built.pipeline()[1..],
            [
                Stage::Sort { .. },
                Stage::Limit { rows: 1 },
                Stage::Update { .. },
            ]
        ),
        "{:?}",
        built.pipeline()
    );
}

#[test]
fn a_key_pinned_thing_still_connects_what_it_joins() {
    // A purchase and a membership of one account looked up by its key:
    // both join that account, so they are connected through it.
    let mut plan = PlanBuilder::new();
    let account = plan.exact(entity("account"));
    let key = plan.field(account, attribute("id"));
    plan.compare(
        binding_operand(key.get()),
        ValueComparator::Equal,
        string("a"),
    );
    let purchase = plan.exact(purchase_type());
    plan.links(purchase, RoleId::new("purchase", "buyer").unwrap(), account);
    let membership = plan.exact(relation());
    plan.links(membership, role(), account);
    plan.returning(vec![purchase, membership]);
    plan.build(&schema(), semantics()).unwrap();
}
