//! Syntax of each generated statement. The oracle reasons about these operands,
//! independent of the public step API used to build the actual statement.
use super::cases::{Case, End, Op, Pin, Read, Selection, Window};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Var {
    Item,
    Buyer,
    Second,
    Missing,
    Gate,
    Sale(i64),
    /// Every sale.
    Sales,
    Created(usize, &'static str),
    Parent,
    Account,
    Notes,
    Named,
}
use Var::*;
impl Var {
    pub fn ty(self) -> &'static str {
        match self {
            Item | Second | Missing => "item",
            Buyer | Gate => "buyer",
            Sale(_) | Sales => "sale",
            Created(_, t) => t,
            Parent => "stock-owner",
            Account => "account",
            Notes => "note",
            Named => "named-note",
        }
    }
    pub fn field(self, name: &'static str) -> Field {
        Field(self, name)
    }
    pub fn key(self) -> Field {
        self.field(match self.ty() {
            "item" => "item-id",
            "buyer" => "buyer-id",
            "sale" => "ticket",
            "note" => "amount",
            "named-note" => "note-key",
            _ => panic!("no default key"),
        })
    }
    pub fn pin(self, c: &Case) -> Pin {
        match self {
            Item => c.a,
            Buyer => c.b,
            Second | Missing | Sale(_) | Named => Pin::Key,
            _ => Pin::All,
        }
    }
    pub fn key_literal(self, c: &Case) -> Option<i64> {
        match self {
            Second => Some(2),
            Missing => Some(999),
            Sale(k) => Some(k),
            _ => match self.pin(c) {
                Pin::Key => Some(1),
                Pin::Missing => Some(999),
                _ => None,
            },
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Field(pub Var, pub &'static str);
#[derive(Clone, Copy, Debug)]
pub enum Value {
    Literal(i64),
    Field(Field),
    Add(Field, i64),
    Sum(Field, Field),
    Sub(Field, Field),
    Bonus(Var),
    /// The same `Value` an earlier write read, used again: the binding
    /// made in the match before write `.1`, not a new read.
    Kept(Field, usize),
}
impl Value {
    // None means the function body, rather than its operands, determines the reads.
    pub fn input_fields(self) -> Option<Vec<Field>> {
        Some(match self {
            Self::Bonus(_) => return None,
            Self::Literal(_) => vec![],
            Self::Field(f) | Self::Add(f, _) | Self::Kept(f, _) => vec![f],
            Self::Sum(a, b) | Self::Sub(a, b) => vec![a, b],
        })
    }
    pub fn owners(self) -> Vec<Var> {
        match self {
            Self::Bonus(v) => vec![v],
            _ => self
                .input_fields()
                .unwrap()
                .into_iter()
                .map(|f| f.0)
                .collect(),
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Condition {
    Present(Field),
    EitherPresent(Field, Field),
    NotPresent(Field),
    Is(Var, &'static str),
    Greater(Field, Value),
    AtLeast(Field, Field),
    Links(Var, &'static str, Var),
}
impl Condition {
    pub fn fields(self) -> Vec<Field> {
        match self {
            Self::Present(f) | Self::NotPresent(f) => vec![f],
            Self::Greater(f, v) => [vec![f], v.input_fields().unwrap_or_default()].concat(),
            Self::AtLeast(a, b) | Self::EitherPresent(a, b) => vec![a, b],
            Self::Links(..) | Self::Is(..) => vec![],
        }
    }
    pub fn owners(self) -> Vec<Var> {
        match self {
            Self::Links(r, _, p) => vec![r, p],
            Self::Is(v, _) => vec![v],
            _ => self.fields().into_iter().map(|f| f.0).collect(),
        }
    }
}
#[derive(Clone, Debug)]
pub enum Write {
    Set(Field, Value),
    Clear(Field),
    Delete(Var),
    Link {
        relation: Var,
        player: Var,
        unlink: bool,
    },
    Create {
        result: Var,
        field: Field,
        value: Value,
        players: Vec<(&'static str, Var)>,
        /// `Some` for a put: whether it also matches a subtype's things
        /// (the plan format's `include_subtypes`).
        put: Option<bool>,
    },
}
impl Write {
    pub fn result(&self) -> Var {
        match *self {
            Self::Set(f, _) | Self::Clear(f) => f.0,
            Self::Delete(v) => v,
            Self::Link { relation, .. } => relation,
            Self::Create { result, .. } => result,
        }
    }
    pub fn value(&self) -> Option<Value> {
        match *self {
            Self::Set(_, v) | Self::Create { value: v, .. } => Some(v),
            _ => None,
        }
    }
    pub fn sources(&self) -> BTreeSet<Var> {
        let mut s: BTreeSet<_> = self.value().into_iter().flat_map(Value::owners).collect();
        match self {
            Self::Create { players, .. } => s.extend(players.iter().map(|p| p.1)),
            Self::Link {
                relation, player, ..
            } => s.extend([*relation, *player]),
            _ => {
                s.insert(self.result());
            }
        }
        s
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Column {
    Model(Var),
    Optional(Var),
    Value(Value),
}
#[derive(Clone, Copy, Debug)]
pub enum Aggregate {
    Count,
    Sum(Value),
    Max(Value),
    Min(Value),
}
impl Aggregate {
    pub fn input(self) -> Option<Value> {
        match self {
            Self::Sum(v) | Self::Max(v) | Self::Min(v) => Some(v),
            Self::Count => None,
        }
    }
}
/// A reduce stage after the writes, grouped by a thing: one row per
/// thing after it, its output written on the thing where present.
#[derive(Clone, Copy, Debug)]
pub struct Regroup {
    pub by: Var,
    pub output: Aggregate,
    pub write: Option<Field>,
}
#[derive(Clone, Debug)]
pub enum Answer {
    Columns(Vec<Column>),
    Count,
    Exists,
    Reduce(Vec<Field>, Vec<Aggregate>),
    /// A reduce grouped by a thing: each thing's model and the output.
    Grouped(Var, Aggregate),
}
impl Answer {
    pub fn values(&self) -> Vec<Value> {
        match self {
            Self::Columns(cs) => cs
                .iter()
                .filter_map(|c| match c {
                    Column::Value(v) => Some(*v),
                    _ => None,
                })
                .collect(),
            Self::Reduce(_, aggs) => aggs.iter().filter_map(|a| a.input()).collect(),
            Self::Grouped(_, a) => a.input().into_iter().collect(),
            _ => vec![],
        }
    }
    pub fn models(&self) -> Vec<Var> {
        match self {
            Self::Columns(cs) => cs
                .iter()
                .filter_map(|c| match c {
                    Column::Model(v) => Some(*v),
                    _ => None,
                })
                .collect(),
            _ => vec![],
        }
    }
}
#[derive(Debug, Default)]
pub struct Slice {
    pub sort: Vec<(Value, bool)>,
    /// The sort ends with the tie-break step: tied rows follow their
    /// things' IIDs.
    pub tie_break: bool,
    pub offset: usize,
    pub limit: Option<usize>,
}
impl Slice {
    fn window(key: Field) -> Self {
        Self {
            sort: vec![(Value::Field(key), false)],
            tie_break: false,
            offset: 1,
            limit: Some(1),
        }
    }
    pub fn values(&self) -> impl Iterator<Item = Value> + '_ {
        self.sort.iter().map(|t| t.0)
    }
}
/// Where a thing joins the rows or a condition filters them: slot 0 is the
/// leading match, before the `before` window; slot `i + 1` the match before
/// write `i`; slot `writes + 1` the answer, before the `after` window; slot
/// `writes + 2` after it.
pub struct Statement {
    pub writes: Vec<Write>,
    pub conditions: Vec<(usize, Condition)>,
    /// Each mention of a row source, by slot: a source joins at its first
    /// mention, and again at a mention after its delete.
    pub mentions: BTreeSet<(usize, Var)>,
    pub before: Slice,
    pub after: Slice,
    pub answer: Answer,
    /// Things only an optional column reads: each row takes every match,
    /// or keeps the row without one.
    pub optional: BTreeSet<Var>,
    pub regroup: Option<Regroup>,
}
impl Case {
    pub fn describe(&self) -> Statement {
        let price = Item.field("price");
        let stock = Item.field("stock");
        let balance = Buyer.field("balance");
        let bstock = Buyer.field("stock");
        let field = Value::Field;
        // A condition filters where its refinement is first mentioned: at a
        // slot, or where a row source first joins (its base refinement).
        enum At {
            Slot(usize),
            With(Var),
        }
        let w = self.ops.len();
        let mut conditions: Vec<(At, Condition)> = vec![];
        let mut writes = vec![];
        for (i, op) in self.ops.iter().enumerate() {
            let at = At::Slot(i + 1);
            let value = |r| match r {
                Read::Literal => Value::Literal(70 + i as i64),
                Read::Own => field(price),
                Read::Other => field(balance),
                Read::Both => Value::Sum(price, balance),
                Read::Increment => Value::Add(stock, 1),
                Read::Decrement => Value::Add(stock, -1),
                Read::Multi => field(Item.field("tag")),
            };
            writes.push(match *op {
                Op::Set(r) => Write::Set(stock, value(r)),
                Op::Charge => Write::Set(balance, Value::Sub(balance, price)),
                Op::StockFromAbstractBalance => {
                    Write::Set(Account.field("stock"), field(Account.field("balance")))
                }
                Op::StockWithEitherGuard | Op::StockWithNegatedGuard => {
                    conditions.push((
                        at,
                        if *op == Op::StockWithEitherGuard {
                            Condition::EitherPresent(bstock, balance)
                        } else {
                            Condition::NotPresent(bstock)
                        },
                    ));
                    Write::Set(balance, field(bstock))
                }
                Op::SetBuyerBalance => Write::Set(balance, Value::Literal(7)),
                Op::BalanceFromReadStock => Write::Set(balance, Value::Kept(stock, 0)),
                Op::CopyBuyerStock | Op::CopyStockToBalance => Write::Set(balance, field(bstock)),
                Op::IncrementBuyerStock { require_stock } => {
                    if require_stock {
                        conditions.push((at, Condition::Present(bstock)));
                    }
                    Write::Set(bstock, Value::Add(bstock, 1))
                }
                Op::CopyStockToPrice | Op::CopyIdToPrice => Write::Set(
                    Second.field("price"),
                    field(if *op == Op::CopyStockToPrice {
                        Second.field("stock")
                    } else {
                        Second.key()
                    }),
                ),
                Op::ConditionalPrice => {
                    conditions.push((at, Condition::Greater(stock, Value::Literal(5))));
                    Write::Set(price, Value::Literal(8))
                }
                Op::Clear => Write::Clear(stock),
                Op::Delete => Write::Delete(Item),
                Op::Link | Op::Unlink => {
                    let unlink = *op == Op::Unlink;
                    let relation = Sale(if unlink { 0 } else { i as i64 + 1 });
                    conditions.push((at, Condition::AtLeast(price, relation.key())));
                    Write::Link {
                        relation,
                        player: Item,
                        unlink,
                    }
                }
                Op::Insert(r) | Op::Put(r) | Op::PutExact(r) => {
                    let result = Created(i, "note");
                    Write::Create {
                        result,
                        field: result.key(),
                        value: value(r),
                        players: vec![],
                        put: match op {
                            Op::Put(_) => Some(true),
                            Op::PutExact(_) => Some(false),
                            _ => None,
                        },
                    }
                }
                Op::DropGoods => Write::Link {
                    relation: Sales,
                    player: Item,
                    unlink: true,
                },
                Op::Reorder => {
                    let result = Created(i, "sale");
                    Write::Create {
                        result,
                        field: result.key(),
                        value: Value::Add(Sales.key(), 10),
                        players: vec![("buyer", Buyer), ("goods", Item)],
                        put: None,
                    }
                }
                Op::Purchase | Op::PutSale | Op::PutSeededSale => {
                    let result = Created(i, "sale");
                    Write::Create {
                        result,
                        field: result.key(),
                        value: match op {
                            Op::PutSale => Value::Add(Item.key(), 10),
                            Op::PutSeededSale => Value::Literal(0),
                            _ => Value::Literal(9),
                        },
                        players: vec![("buyer", Buyer), ("goods", Item)],
                        put: (*op != Op::Purchase).then_some(true),
                    }
                }
            })
        }
        let sources: BTreeSet<_> = writes.iter().flat_map(Write::sources).collect();
        let mut mentions = BTreeSet::new();
        let has_item = sources.contains(&Item);
        let has_buyer = sources.contains(&Buyer);
        // The sales' optional column matches the item in its own `try`.
        let goods_of_each_sale = matches!(self.selection, Selection::GoodsOfEachSale { .. });
        if has_item && has_buyer && !goods_of_each_sale {
            conditions.push((At::With(Buyer), Condition::AtLeast(balance, price)));
        }
        if self.ops.contains(&Op::Purchase) || self.a == Pin::Stocked {
            conditions.push((At::With(Item), Condition::Greater(stock, Value::Literal(0))));
        }
        // A `select` or `distinct` after the leading match names the item,
        // the sales' column the sales.
        if goods_of_each_sale {
            mentions.insert((0, Sales));
        } else if self.selection != Selection::Rows {
            mentions.insert((0, Item));
        }
        if let Some(floor) = self.filter {
            let gate = Gate.field("balance");
            conditions.push((At::Slot(0), Condition::Greater(gate, Value::Literal(floor))));
            conditions.push((
                At::Slot(0),
                Condition::Greater(
                    gate,
                    if has_item {
                        field(price)
                    } else if has_buyer {
                        field(Buyer.key())
                    } else {
                        Value::Literal(0)
                    },
                ),
            ));
        }
        let last = writes
            .last()
            .map(Write::result)
            .unwrap_or(if self.window == Window::Price {
                Item
            } else {
                Buyer
            });
        let key = || {
            if writes.is_empty() && last == Buyer {
                bstock
            } else {
                last.key()
            }
        };
        let mut before = Slice::default();
        let mut after = Slice::default();
        match self.window {
            Window::Before | Window::Between => before = Slice::window(Item.key()),
            Window::LimitAfterSortBeforeWrite => {
                before.sort.push((field(Item.key()), true));
                after.limit = Some(2);
            }
            Window::Price => {
                before.sort.push((field(price), true));
                before.tie_break = true;
                before.limit = Some(1);
            }
            Window::After => {
                after = Slice::window(key());
                if self.end == End::Pair {
                    after.sort.push((field(Item.key()), false));
                }
            }
            Window::AfterInput => after = Slice::window(price),
            Window::BuyerStock => {
                before.sort.push((
                    field(
                        if matches!(self.end, End::ParentStock | End::NarrowedParent(_)) {
                            Parent.field("stock")
                        } else {
                            bstock
                        },
                    ),
                    false,
                ));
                before.limit = Some(2);
            }
            Window::None => {}
        }
        use Aggregate::*;
        let cols = |v| Answer::Columns(vec![Column::Model(v)]);
        let scalar = |v| Answer::Columns(vec![Column::Value(v)]);
        let sum = |v| Answer::Reduce(vec![], vec![Sum(v)]);
        let mut regroup = None;
        let lowest_tag = Min(field(Item.field("tag")));
        let answer = match self.end {
            End::Models | End::Select | End::First | End::One => cols(last),
            End::SelectItem => cols(Item),
            End::OptionalModel => Answer::Columns(vec![Column::Optional(last)]),
            End::OptionalPriceOrder => {
                after.sort.push((field(price), false));
                Answer::Columns(vec![Column::Model(Buyer), Column::Optional(Item)])
            }
            End::Pair => Answer::Columns(vec![Column::Model(last), Column::Model(Item)]),
            End::Count => Answer::Count,
            End::BonusCondition => {
                conditions.push((
                    At::Slot(w + 2),
                    Condition::Greater(Item.key(), Value::Bonus(Item)),
                ));
                Answer::Count
            }
            End::CountAfterBuyerStep => {
                mentions.insert((w + 2, Buyer));
                Answer::Count
            }
            End::Exists => Answer::Exists,
            End::Shelf | End::RichGroups => {
                mentions.insert((0, Item));
                mentions.insert((0, Buyer));
                regroup = Some(Regroup {
                    by: Buyer,
                    output: Count,
                    write: (self.end == End::Shelf).then_some(balance),
                });
                if self.end == End::RichGroups {
                    conditions.push((
                        At::Slot(w + 2),
                        Condition::Greater(balance, Value::Literal(150)),
                    ));
                }
                Answer::Count
            }
            End::LowestTag => Answer::Grouped(Item, lowest_tag),
            End::LowestTagAsStock => {
                mentions.insert((0, Item));
                regroup = Some(Regroup {
                    by: Item,
                    output: lowest_tag,
                    write: Some(stock),
                });
                Answer::Count
            }
            End::ItemsAgain => {
                mentions.insert((w + 2, Item));
                Answer::Count
            }
            End::StockSum { kept } => sum(if kept {
                Value::Kept(stock, 0)
            } else {
                field(stock)
            }),
            End::Reduce => Answer::Reduce(vec![], vec![Count]),
            End::Sum => sum(field(key())),
            End::SumPinnedStock => sum(field(Second.field("stock"))),
            End::GroupStock => Answer::Reduce(vec![last.field("stock")], vec![Count]),
            End::StockTotals | End::StockTotalsByBuyer => {
                let stock = field(last.field("stock"));
                Answer::Reduce(
                    if self.end == End::StockTotalsByBuyer {
                        vec![Buyer.key()]
                    } else {
                        vec![]
                    },
                    vec![Count, Sum(stock), Max(stock)],
                )
            }
            End::GroupTags(other) => {
                let tag = Item.field("tag");
                conditions.push((At::Slot(0), Condition::Present(tag)));
                before = Slice::window(Item.key());
                before.offset = 0;
                let mut groups = vec![tag];
                groups.extend(other.map(|name| Second.field(name)));
                Answer::Reduce(groups, vec![Count])
            }
            End::MaxTag => Answer::Reduce(vec![], vec![Count, Max(field(Item.field("tag")))]),
            End::TiedPrices => {
                before.sort = vec![(field(price), false), (field(Item.key()), true)];
                before.limit = Some(1);
                scalar(field(Item.key()))
            }
            End::TiedCount => {
                before.sort.push((field(price), true));
                before.limit = Some(2);
                Answer::Count
            }
            End::UnsortedCount => {
                mentions.insert((0, Item));
                before.offset = 1;
                before.limit = Some(1);
                Answer::Count
            }
            End::ItemId => scalar(field(Item.key())),
            End::StockColumn => scalar(field(bstock)),
            End::MixedStock => scalar(Value::Sum(balance, bstock)),
            End::MinBalance => Answer::Reduce(vec![], vec![Count, Min(field(balance))]),
            End::NarrowedParent(name) => {
                conditions.push((At::Slot(0), Condition::Is(Parent, "item")));
                scalar(field(Parent.field(name)))
            }
            End::ComputedStock => sum(Value::Add(bstock, 1)),
            End::NamedAmount | End::SubtypeAmounts => {
                let v = if self.end == End::NamedAmount {
                    Named
                } else {
                    Notes
                };
                mentions.insert((0, v));
                sum(field(v.field("amount")))
            }
            End::ItemPrice
            | End::ModelPrice
            | End::PinnedColumn
            | End::PinnedSum
            | End::BonusColumn
            | End::BonusSum
            | End::BonusOrder
            | End::Related
            | End::ParentStock => {
                // The base step: before the window, or the written rows.
                mentions.insert((
                    if w == 0 { 0 } else { w + 1 },
                    if self.end == End::ParentStock {
                        Parent
                    } else {
                        Item
                    },
                ));
                match self.end {
                    End::ItemPrice => scalar(field(price)),
                    End::ModelPrice => {
                        Answer::Columns(vec![Column::Model(Item), Column::Value(field(price))])
                    }
                    End::PinnedColumn => Answer::Columns(vec![
                        Column::Model(Item),
                        Column::Value(field(Missing.field("stock"))),
                    ]),
                    End::PinnedSum => {
                        Answer::Reduce(vec![], vec![Count, Sum(field(Missing.field("stock")))])
                    }
                    End::BonusColumn => scalar(Value::Bonus(Item)),
                    End::BonusSum => sum(Value::Bonus(Item)),
                    End::BonusOrder => {
                        let slice = if writes.is_empty() {
                            &mut before
                        } else {
                            &mut after
                        };
                        slice.sort = vec![(Value::Bonus(Item), false)];
                        slice.tie_break = true;
                        slice.limit = Some(2);
                        sum(field(Item.key()))
                    }
                    End::Related => {
                        conditions.push((At::Slot(0), Condition::Links(Sale(0), "goods", Item)));
                        scalar(field(price))
                    }
                    End::ParentStock => scalar(field(Parent.field("stock"))),
                    _ => unreachable!(),
                }
            }
        };
        for (i, write) in writes.iter().enumerate() {
            mentions.extend(write.sources().into_iter().map(|v| (i + 1, v)));
        }
        mentions.extend(before.values().flat_map(Value::owners).map(|v| (0, v)));
        let optional = |v: &Var| match &answer {
            Answer::Columns(cols) => cols
                .iter()
                .any(|c| matches!(c, Column::Optional(owner) if owner == v)),
            _ => false,
        };
        // What an answer value or sort key reads joins as a row source,
        // unless an optional column holds it.
        let required = |v: &Var| !matches!(v, Created(..)) && !optional(v);
        let answer_at = if matches!(answer, Answer::Columns(_)) {
            w + 1
        } else {
            w + 2
        };
        // A write answers the models it wrote, read or created: in scope,
        // or, as the delete's own result, its deleted snapshot. A `select`
        // after the delete names the deleted thing again: it is matched
        // afresh, as TypeQL does.
        let select = matches!(self.end, End::Select | End::SelectItem | End::Pair);
        let deleted = |v: &Var| {
            writes
                .iter()
                .any(|write| matches!(write, Write::Delete(d) if d == v))
        };
        mentions.extend(
            answer
                .models()
                .into_iter()
                .filter(|v| writes.is_empty() || (select && deleted(v)))
                .map(|v| (w + 1, v)),
        );
        for v in answer
            .values()
            .into_iter()
            .flat_map(Value::owners)
            .chain(match &answer {
                Answer::Reduce(g, _) => g.iter().map(|f| f.0).collect(),
                _ => Vec::new(),
            })
            .filter(required)
        {
            mentions.insert((answer_at, v));
        }
        mentions.extend(
            after
                .values()
                .flat_map(Value::owners)
                .filter(required)
                .map(|v| (w + 1, v)),
        );
        if mentions.is_empty() && writes.is_empty() && !matches!(answer, Answer::Columns(_)) {
            mentions.insert((0, last));
        }
        // A base refinement filters where its thing first joins; what a
        // condition reads joins with it.
        let first = |mentions: &BTreeSet<(usize, Var)>, v: Var| {
            mentions.iter().filter(|m| m.1 == v).map(|m| m.0).min()
        };
        // A deleted thing named again joins afresh, with its base
        // refinement again (`match $i isa! item, has stock $s; $s > 0;
        // delete $i; match $i isa! item, has stock $s2; $s2 > 0;` counts no
        // stockless survivor on 3.16).
        let joins = |mentions: &BTreeSet<(usize, Var)>, v: Var| {
            let mut slots = vec![first(mentions, v).unwrap_or(0)];
            for (i, write) in writes.iter().enumerate() {
                if matches!(write, Write::Delete(d) if *d == v) {
                    let again = mentions.iter().filter(|m| m.1 == v && m.0 > i + 1);
                    slots.extend(again.map(|m| m.0).min());
                }
            }
            slots
        };
        let conditions: Vec<(usize, Condition)> = loop {
            let resolved: Vec<_> = conditions
                .iter()
                .flat_map(|(at, cond)| {
                    let slots = match at {
                        At::Slot(slot) => vec![*slot],
                        At::With(v) => joins(&mentions, *v),
                    };
                    slots.into_iter().map(|slot| (slot, *cond))
                })
                .collect();
            let before = mentions.len();
            for (slot, cond) in &resolved {
                mentions.extend(cond.owners().into_iter().map(|v| (*slot, v)));
            }
            if mentions.len() == before {
                break resolved;
            }
        };
        let sources: BTreeSet<_> = mentions.iter().map(|m| m.1).collect();
        let optional = match &answer {
            Answer::Columns(cols) => cols
                .iter()
                .filter_map(|c| match c {
                    Column::Optional(v) if !sources.contains(v) => Some(*v),
                    _ => None,
                })
                .collect(),
            _ => BTreeSet::new(),
        };
        Statement {
            writes,
            conditions,
            mentions,
            before,
            after,
            answer,
            optional,
            regroup,
        }
    }
}
