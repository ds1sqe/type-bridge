//! Translation of a generated syntax tree using only the public step API.
use super::cases::{Case, End, Op::*, Pin, Read, Selection, Window};
use type_bridge_contract::id::{AttributeId, RoleId, TypeId, TypeKind};
use type_bridge_contract::migration_assertion::ValueComparator::*;
use type_bridge_contract::query_plan::{ArithOp, OrderDirection, Reducer};
use type_bridge_contract::query_steps::{
    Column, Condition, Step, Thing, Value, cross, insert, optional, plan, put, put_exact, select,
};
use type_bridge_contract::schema::OwnsFactId;
use type_bridge_contract::value::{CanonicalString, CanonicalValue};

fn ty(label: &str) -> TypeId {
    TypeId::new(
        if label == "sale" {
            TypeKind::Relation
        } else {
            TypeKind::Entity
        },
        label,
    )
    .unwrap()
}
fn attr(label: &str) -> AttributeId {
    AttributeId::new(label).unwrap()
}
fn owns(label: &str, field: &str) -> OwnsFactId {
    OwnsFactId::new(ty(label), attr(field)).unwrap()
}
fn role(label: &str) -> RoleId {
    RoleId::new("sale", label).unwrap()
}
fn number(n: i64) -> Value {
    Value::literal(CanonicalValue::Long(n))
}
fn pin(label: &str, key: &str, pin: Pin, iid: &str) -> Thing {
    let t = Thing::exact(ty(label));
    match pin {
        Pin::All => t,
        Pin::Key | Pin::Missing => Thing::get(
            ty(label),
            attr(key),
            number(if pin == Pin::Missing { 999 } else { 1 }),
        ),
        Pin::NonKey => Thing::get(ty(label), attr("price"), number(4)),
        Pin::Stocked => t.and(t.field(attr("stock")).compare(Greater, &number(0))),
        Pin::Iid => t.and(t.iid().compare(
            Equal,
            &Value::literal(CanonicalValue::String(CanonicalString::new(iid).unwrap())),
        )),
    }
}
fn window(s: Step, t: &Thing, key: &str) -> Step {
    s.sort(vec![(t.field(attr(key)), OrderDirection::Ascending)])
        .offset(1)
        .limit(1)
}
pub fn statement(c: &Case, item_iid: &str, buyer_iid: &str) -> Step {
    let mut a = pin("item", "item-id", c.a, item_iid);
    let mut b = pin("buyer", "buyer-id", c.b, buyer_iid);
    if c.ops.contains(&Purchase) {
        a = a.and(a.field(attr("stock")).compare(Greater, &number(0)));
    }
    // Join the two variables whenever a statement uses both.
    let uses_a = c.ops.iter().any(|op| {
        !matches!(
            op,
            Insert(Read::Literal | Read::Other)
                | Put(Read::Literal | Read::Other)
                | PutExact(Read::Literal | Read::Other)
                | StockFromAbstractBalance
                | StockWithEitherGuard
                | StockWithNegatedGuard
                | SetBuyerBalance
                | IncrementBuyerStock { .. }
                | CopyBuyerStock
                | CopyStockToPrice
                | CopyIdToPrice
                | CopyStockToBalance
        )
    });
    let uses_b = c.ops.iter().any(|op| {
        matches!(
            op,
            Charge
                | CopyBuyerStock
                | SetBuyerBalance
                | BalanceFromReadStock
                | IncrementBuyerStock { .. }
                | CopyStockToBalance
                | Purchase
                | PutSale
                | PutSeededSale
                | Set(Read::Other)
                | Insert(Read::Both | Read::Other)
                | Put(Read::Other)
                | PutExact(Read::Other)
        )
    });
    if uses_a && uses_b {
        b = b.and(
            b.field(attr("balance"))
                .compare(GreaterOrEqual, &a.field(attr("price"))),
        );
    }
    if let Selection::GoodsOfEachSale {
        optional_writes,
        later_step,
    } = c.selection
    {
        return goods_of_each_sale(c, a, b, optional_writes, later_step);
    }
    let second = || Thing::get(ty("item"), attr("item-id"), number(2));
    let mut steps = vec![];
    if let Some(floor) = c.filter {
        let gate = Thing::exact(ty("buyer"));
        let minimum = if uses_a {
            a.field(attr("price"))
        } else if uses_b {
            b.field(attr("buyer-id"))
        } else {
            number(0)
        };
        let gate = gate.and(gate.field(attr("balance")).compare(Greater, &minimum));
        steps.push(
            gate.and(gate.field(attr("balance")).compare(Greater, &number(floor)))
                .step(),
        );
    }
    let only_item = || select(vec![Column::Model(a.clone())]);
    match c.selection {
        Selection::Rows => {}
        Selection::Distinct => steps.push(a.step().distinct()),
        Selection::Select => steps.push(only_item()),
        Selection::SelectDistinct => steps.push(only_item().distinct()),
        Selection::GoodsOfEachSale { .. } => unreachable!("built above"),
    }
    if c.window == Window::Before {
        steps.push(window(a.step(), &a, "item-id"));
    }
    if c.window == Window::LimitAfterSortBeforeWrite {
        steps.push(
            a.step()
                .sort(vec![(a.field(attr("item-id")), OrderDirection::Descending)]),
        );
    }
    if c.window == Window::Price {
        steps.push(
            a.step()
                .sort(vec![(a.field(attr("price")), OrderDirection::Descending)])
                .tie_break()
                .limit(1),
        );
    }
    let mut last = a.clone();
    let mut key = "item-id";
    // The first write's stock read, which `BalanceFromReadStock` uses again.
    let first_stock = a.field(attr("stock"));
    for (i, op) in c.ops.iter().enumerate() {
        let val = |r| match r {
            Read::Literal => number(70 + i as i64),
            Read::Own => a.field(attr("price")),
            Read::Other => b.field(attr("balance")),
            Read::Multi => a.field(attr("tag")),
            Read::Both => Value::arith(
                ArithOp::Add,
                a.field(attr("price")),
                b.field(attr("balance")),
            ),
            Read::Increment | Read::Decrement => Value::arith(
                if r == Read::Increment {
                    ArithOp::Add
                } else {
                    ArithOp::Sub
                },
                if i == 0 {
                    first_stock.clone()
                } else {
                    a.field(attr("stock"))
                },
                number(1),
            ),
        };
        let (step, thing, field) = match *op {
            Set(r) => (
                a.set(vec![(owns("item", "stock"), val(r))]),
                a.clone(),
                "item-id",
            ),
            ConditionalPrice => (
                a.and(a.field(attr("stock")).compare(Greater, &number(5)))
                    .set(vec![(owns("item", "price"), number(8))]),
                a.clone(),
                "item-id",
            ),
            IncrementBuyerStock { require_stock } => {
                let owner = if require_stock {
                    b.and(b.has(attr("stock")))
                } else {
                    b.clone()
                };
                let value = Value::arith(ArithOp::Add, b.field(attr("stock")), number(1));
                (
                    owner.set(vec![(owns("buyer", "stock"), value)]),
                    b.clone(),
                    "buyer-id",
                )
            }
            StockFromAbstractBalance => {
                let owner = Thing::subtypes(ty("account"));
                (
                    owner.set(vec![(
                        owns("account", "stock"),
                        owner.field(attr("balance")),
                    )]),
                    owner,
                    "balance",
                )
            }
            StockWithEitherGuard | StockWithNegatedGuard => {
                let has = b.has(attr("stock"));
                let cond = if *op == StockWithEitherGuard {
                    Condition::any(vec![has, b.has(attr("balance"))])
                } else {
                    has.not()
                };
                (
                    b.and(cond)
                        .set(vec![(owns("buyer", "balance"), b.field(attr("stock")))]),
                    b.clone(),
                    "buyer-id",
                )
            }
            SetBuyerBalance | CopyBuyerStock => {
                let value = if *op == CopyBuyerStock {
                    b.field(attr("stock"))
                } else {
                    number(7)
                };
                (
                    b.set(vec![(owns("buyer", "balance"), value)]),
                    b.clone(),
                    "buyer-id",
                )
            }
            CopyStockToPrice | CopyIdToPrice => {
                let field = if *op == CopyStockToPrice {
                    "stock"
                } else {
                    "item-id"
                };
                let t = second();
                (
                    t.set(vec![(owns("item", "price"), t.field(attr(field)))]),
                    t,
                    "item-id",
                )
            }
            BalanceFromReadStock => (
                b.set(vec![(owns("buyer", "balance"), first_stock.clone())]),
                b.clone(),
                "buyer-id",
            ),
            CopyStockToBalance => (
                b.set(vec![(owns("buyer", "balance"), b.field(attr("stock")))]),
                b.clone(),
                "buyer-id",
            ),
            Delete => (a.delete(), a.clone(), "item-id"),
            Clear => (a.unset(vec![owns("item", "stock")]), a.clone(), "item-id"),
            Insert(r) | Put(r) | PutExact(r) => {
                let create = match op {
                    Put(_) => put,
                    PutExact(_) => put_exact,
                    _ => insert,
                };
                let (s, t) = create(ty("note"), vec![(owns("note", "amount"), val(r))], vec![]);
                (s, t, "amount")
            }
            Link | Unlink => {
                let unlink = matches!(op, Unlink);
                let t = Thing::get(
                    ty("sale"),
                    attr("ticket"),
                    number(if unlink { 0 } else { 1 + i as i64 }),
                );
                let t = t.and(
                    t.field(attr("ticket"))
                        .compare(LessOrEqual, &a.field(attr("price"))),
                );
                (t.step().link(&t, role("goods"), &a, unlink), t, "ticket")
            }
            Charge => (
                b.set(vec![(
                    owns("buyer", "balance"),
                    Value::arith(
                        ArithOp::Sub,
                        b.field(attr("balance")),
                        a.field(attr("price")),
                    ),
                )]),
                b.clone(),
                "buyer-id",
            ),
            PutSale | PutSeededSale => {
                let ticket = if matches!(op, PutSale) {
                    Value::arith(ArithOp::Add, number(10), a.field(attr("item-id")))
                } else {
                    number(0)
                };
                let (s, t) = put(
                    ty("sale"),
                    vec![(owns("sale", "ticket"), ticket)],
                    vec![(role("buyer"), b.clone()), (role("goods"), a.clone())],
                );
                (s, t, "ticket")
            }
            DropGoods | Reorder => unreachable!("only of each sale's goods"),
            Purchase => {
                let (s, t) = insert(
                    ty("sale"),
                    vec![(owns("sale", "ticket"), number(9))],
                    vec![(role("buyer"), b.clone()), (role("goods"), a.clone())],
                );
                (s, t, "ticket")
            }
        };
        steps.push(step);
        last = thing;
        key = field;
        if c.window == Window::Between && i == 0 {
            steps.push(window(last.step(), &last, key));
        }
    }
    if matches!(c.end, End::Select | End::SelectItem) {
        steps.push(select(vec![Column::Model(if c.end == End::SelectItem {
            a.clone()
        } else {
            last.clone()
        })]));
    }
    if c.end == End::Pair {
        steps.push(select(vec![
            Column::Model(last.clone()),
            Column::Model(a.clone()),
        ]));
    }
    let mut s = plan(&steps);
    if c.window == Window::LimitAfterSortBeforeWrite {
        s = s.limit(2);
    }
    if c.window == Window::AfterInput {
        s = window(s, &a, "price");
    }
    if c.window == Window::After {
        if c.end == End::Pair {
            s = s
                .sort(vec![
                    (last.field(attr(key)), OrderDirection::Ascending),
                    (a.field(attr("item-id")), OrderDirection::Ascending),
                ])
                .offset(1)
                .limit(1);
        } else {
            s = window(s, &last, key);
        }
    }
    // These reads start from the row owner even when all answer values
    // come from a different pin. The relation is an explicit match condition.
    if matches!(
        c.end,
        End::ItemPrice
            | End::ModelPrice
            | End::PinnedColumn
            | End::PinnedSum
            | End::BonusColumn
            | End::BonusSum
            | End::BonusCondition
            | End::BonusOrder
            | End::Related
            | End::ParentStock
            | End::NarrowedParent(_)
    ) {
        let owner = if matches!(c.end, End::ParentStock | End::NarrowedParent(_)) {
            Thing::subtypes(ty("stock-owner"))
        } else {
            a.clone()
        };
        let base = if matches!(c.end, End::NarrowedParent(_)) {
            owner.and(owner.is(ty("item"), false)).step()
        } else if c.end == End::Related {
            let sale = Thing::get(ty("sale"), attr("ticket"), number(0));
            sale.and(sale.links(role("goods"), &owner)).step()
        } else {
            owner.step()
        };
        let base = if !c.ops.is_empty() {
            s
        } else if c.window == Window::Before {
            window(base, &owner, "item-id")
        } else if c.window == Window::BuyerStock {
            base.sort(vec![(
                owner.field(attr("stock")),
                OrderDirection::Ascending,
            )])
            .limit(2)
        } else {
            base
        };
        let bonus = Value::function(
            type_bridge_contract::id::FunctionId::new("bonus").unwrap(),
            vec![Value::thing(&owner)],
        );
        let missing = Thing::get(ty("item"), attr("item-id"), number(999)).field(attr("stock"));
        return match c.end {
            End::PinnedSum => base.reduce(
                vec![],
                vec![(Reducer::Count, None), (Reducer::Sum, Some(missing))],
            ),
            End::BonusCondition => {
                let filtered = owner.and(owner.field(attr("item-id")).compare(Greater, &bonus));
                plan(&[base, filtered.step()]).count()
            }
            End::BonusSum => base.reduce(vec![], vec![(Reducer::Sum, Some(bonus))]),
            End::BonusOrder => base
                .sort(vec![(bonus, OrderDirection::Ascending)])
                .tie_break()
                .limit(2)
                .reduce(
                    vec![],
                    vec![(Reducer::Sum, Some(owner.field(attr("item-id"))))],
                ),
            end => {
                let value = match end {
                    End::PinnedColumn => missing,
                    End::BonusColumn => bonus,
                    End::NarrowedParent(name) => owner.field(attr(name)),
                    End::ParentStock => owner.field(attr("stock")),
                    _ => owner.field(attr("price")),
                };
                let mut cols = vec![];
                if matches!(end, End::ModelPrice | End::PinnedColumn) {
                    cols.push(Column::Model(owner));
                }
                cols.push(Column::Value(value));
                plan(&[base, select(cols)])
            }
        };
    }
    if c.end == End::OptionalPriceOrder {
        return select(vec![Column::Model(b.clone()), Column::Optional(a.clone())])
            .sort(vec![(a.field(attr("price")), OrderDirection::Ascending)]);
    }
    if c.ops.is_empty() && !matches!(c.window, Window::Price | Window::Before) {
        last = b.clone();
        key = "stock";
        s = last.step();
        if c.window == Window::BuyerStock {
            s = s
                .sort(vec![(last.field(attr(key)), OrderDirection::Ascending)])
                .limit(2);
        }
    }
    match c.end {
        End::MaxTag => a.step().reduce(
            vec![],
            vec![
                (Reducer::Count, None),
                (Reducer::Max, Some(a.field(attr("tag")))),
            ],
        ),
        End::GroupTags(other) => {
            let mut groups = vec![a.field(attr("tag"))];
            groups.extend(other.map(|name| second().field(attr(name))));
            a.and(a.has(attr("tag")))
                .step()
                .sort(vec![(a.field(attr("item-id")), OrderDirection::Ascending)])
                .limit(1)
                .reduce(groups, vec![(Reducer::Count, None)])
        }
        End::ItemId => plan(&[s, select(vec![Column::Value(a.field(attr("item-id")))])]),
        End::TiedCount => a
            .step()
            .sort(vec![(a.field(attr("price")), OrderDirection::Descending)])
            .limit(2)
            .count(),
        End::TiedPrices => select(vec![Column::Value(a.field(attr("item-id")))])
            .sort(vec![
                (a.field(attr("price")), OrderDirection::Ascending),
                (a.field(attr("item-id")), OrderDirection::Descending),
            ])
            .limit(1),
        End::UnsortedCount => a.step().offset(1).limit(1).count(),
        End::OptionalModel => select(vec![Column::Optional(last)]),
        End::OptionalPriceOrder => unreachable!("handled above"),
        End::StockColumn => select(vec![Column::Value(last.field(attr("stock")))]),
        End::MixedStock => plan(&[
            s,
            select(vec![Column::Value(Value::arith(
                ArithOp::Add,
                b.field(attr("balance")),
                b.field(attr("stock")),
            ))]),
        ]),
        End::MinBalance => s.reduce(
            vec![],
            vec![
                (Reducer::Count, None),
                (Reducer::Min, Some(b.field(attr("balance")))),
            ],
        ),
        End::ComputedStock => s.reduce(
            vec![],
            vec![(
                Reducer::Sum,
                Some(Value::arith(
                    ArithOp::Add,
                    last.field(attr("stock")),
                    number(1),
                )),
            )],
        ),
        End::SubtypeAmounts | End::NamedAmount => {
            let note = if c.end == End::SubtypeAmounts {
                Thing::subtypes(ty("note"))
            } else {
                Thing::get(
                    ty("named-note"),
                    attr("note-key"),
                    Value::literal(CanonicalValue::String(
                        CanonicalString::new("alpha").unwrap(),
                    )),
                )
            };
            note.step().reduce(
                vec![],
                vec![(Reducer::Sum, Some(note.field(attr("amount"))))],
            )
        }
        End::ItemPrice
        | End::ModelPrice
        | End::PinnedColumn
        | End::PinnedSum
        | End::BonusColumn
        | End::BonusSum
        | End::BonusCondition
        | End::BonusOrder
        | End::Related
        | End::ParentStock
        | End::NarrowedParent(_) => unreachable!("handled above"),
        End::Models | End::Select | End::SelectItem | End::Pair => s,
        End::Count => s.count(),
        End::CountAfterBuyerStep => plan(&[s, b.step()]).count(),
        End::Shelf | End::RichGroups => {
            let per_buyer =
                cross(&a, &b).reduce(vec![Value::thing(&b)], vec![(Reducer::Count, None)]);
            if c.end == End::RichGroups {
                let rich = b.and(b.field(attr("balance")).compare(Greater, &number(150)));
                return plan(&[per_buyer, rich.step()]).count();
            }
            let n = per_buyer.outputs()[0].clone();
            per_buyer
                .set(&b, vec![(owns("buyer", "balance"), n)])
                .count()
        }
        End::LowestTag | End::LowestTagAsStock => {
            let per_item = a.step().reduce(
                vec![Value::thing(&a)],
                vec![(Reducer::Min, Some(a.field(attr("tag"))))],
            );
            if c.end == End::LowestTag {
                return per_item;
            }
            let low = per_item.outputs()[0].clone();
            optional(&per_item.set(&a, vec![(owns("item", "stock"), low)])).count()
        }
        End::ItemsAgain => plan(&[s, a.step()]).count(),
        End::StockSum { kept } => s.reduce(
            vec![],
            vec![(
                Reducer::Sum,
                Some(if kept {
                    first_stock.clone()
                } else {
                    a.field(attr("stock"))
                }),
            )],
        ),
        End::Exists => s.exists(),
        End::First => s.first(),
        End::One => s.one(),
        End::Sum => s.reduce(vec![], vec![(Reducer::Sum, Some(last.field(attr(key))))]),
        End::SumPinnedStock => s.reduce(
            vec![],
            vec![(Reducer::Sum, Some(second().field(attr("stock"))))],
        ),
        End::StockTotals | End::StockTotalsByBuyer => {
            let groups = if c.end == End::StockTotalsByBuyer {
                vec![last.field(attr("buyer-id"))]
            } else {
                vec![]
            };
            s.reduce(
                groups,
                vec![
                    (Reducer::Count, None),
                    (Reducer::Sum, Some(last.field(attr("stock")))),
                    (Reducer::Max, Some(last.field(attr("stock")))),
                ],
            )
        }
        End::GroupStock => s.reduce(
            vec![last.field(attr("stock"))],
            vec![(Reducer::Count, None)],
        ),
        End::Reduce => s.reduce(vec![], vec![(Reducer::Count, None)]),
    }
}

/// Every sale with the item where it is one of the sale's goods, an
/// optional column, and one write of that item on those rows, counted:
/// written on the rows (`rows.set(&item, ..)`), or as a later step that
/// names the item (`plan(&[rows, item.set(..)])`).
fn goods_of_each_sale(
    c: &Case,
    item: Thing,
    buyer: Thing,
    optional_writes: bool,
    later_step: bool,
) -> Step {
    let sale = Thing::exact(ty("sale"));
    let item = item.and(sale.links(role("goods"), &item));
    let rows = select(vec![
        Column::Model(sale.clone()),
        Column::Optional(item.clone()),
    ]);
    // The step a write of `thing` is made on: the rows, or `thing` named
    // as a later step.
    let on = |thing: &Thing| {
        if later_step {
            thing.step()
        } else {
            rows.clone()
        }
    };
    let stock = || owns("item", "stock");
    let write = match c.ops[..] {
        [Set(Read::Literal)] => on(&item).set(&item, vec![(stock(), number(70))]),
        [Set(Read::Increment)] => on(&item).set(
            &item,
            vec![(
                stock(),
                Value::arith(ArithOp::Add, item.field(attr("stock")), number(1)),
            )],
        ),
        [ConditionalPrice] => {
            let stocked = item.and(item.field(attr("stock")).compare(Greater, &number(5)));
            on(&stocked).set(&stocked, vec![(owns("item", "price"), number(8))])
        }
        [Clear] => on(&item).unset(&item, vec![stock()]),
        [Delete] => on(&item).delete(&item),
        [DropGoods] => on(&item).link(&sale, role("goods"), &item, true),
        [Reorder] => {
            let ticket = Value::arith(ArithOp::Add, sale.field(attr("ticket")), number(10));
            let (reorder, _) = insert(
                ty("sale"),
                vec![(owns("sale", "ticket"), ticket)],
                vec![(role("buyer"), buyer), (role("goods"), item.clone())],
            );
            plan(&[on(&item), reorder])
        }
        _ => unreachable!("{:?} is no write of each sale's goods", c.ops),
    };
    let write = if later_step {
        plan(&[rows, write])
    } else {
        write
    };
    if optional_writes {
        optional(&write).count()
    } else {
        write.count()
    }
}
