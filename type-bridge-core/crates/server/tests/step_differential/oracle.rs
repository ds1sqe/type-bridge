//! Section 13 and the step reference’s named diagnostics. Match the seed,
//! project identities per write, then project the answer. No plan types.
use super::cases::{Case, End, Op::*, Pin, Read::*, Window};
use super::data::{Answer, Model, Observation, seed};
use std::collections::BTreeSet;

#[derive(Clone, serde::Serialize)]
pub enum Decision {
    Refuse {
        points: BTreeSet<u8>,
        codes: BTreeSet<&'static str>,
    },
    Run(Observation),
    ByIid(Observation, usize),
}

fn refusal(c: &Case, reads: &[(bool, bool)]) -> Option<Decision> {
    let mut points = BTreeSet::new();
    let mut codes = BTreeSet::new();
    let mut refuse = |point, code| {
        points.insert(point);
        codes.insert(code);
    };
    let split = "query_plan_step_write_multiplies";
    if c.window == Window::Between {
        refuse(1, split);
    }
    if c.a == Pin::NonKey {
        refuse(2, "query_plan_step_get_non_key");
    }
    let mut shared = None;
    let mut once = false;
    for &(a, b) in reads {
        let keys = (a && c.a == Pin::All, b && c.b == Pin::All);
        if keys == (false, false) {
            once = true;
        } else if once || shared.replace(keys).is_some_and(|k| k != keys) {
            refuse(2, split);
        }
    }
    if c.ops.contains(&Set(Other)) && c.b == Pin::All
        || c.ops
            .iter()
            .any(|op| matches!(op, Set(Multi) | Insert(Multi) | Put(Multi)))
    {
        refuse(3, split);
    }
    if c.ops.len() > 1 {
        let uses_item = reads.iter().any(|r| r.0);
        let uses_buyer = reads.iter().any(|r| r.1);
        let joined = uses_item && uses_buyer;
        let price = joined
            || c.filter.is_some() && uses_item
            || c.ops.iter().any(|op| matches!(op, Link | Unlink));
        let stock = c.ops.contains(&Purchase) || c.ops.contains(&ConditionalPrice);
        let buyer_stock = c.ops.contains(&IncrementBuyerStock {
            require_stock: true,
        });
        if c.ops.iter().any(|op| match op {
            Set(Own) => !price,
            Set(Other | Both) | Charge => !joined,
            Set(Increment | Decrement) => !stock,
            CopyStockToPrice => true,
            CopyStockToBalance | CopyBuyerStock | IncrementBuyerStock { .. } => !buyer_stock,
            _ => false,
        }) {
            refuse(4, split);
        }
    }
    if matches!(c.ops.last(), Some(Insert(_) | Put(_) | Purchase | PutSale))
        && (c.end == End::Sum || c.window == Window::After)
    {
        refuse(3, "query_plan_write_binding_not_fresh");
    }
    let mut stock_written = false;
    let mut balance_written = false;
    for op in &c.ops {
        let reads_written = match op {
            Set(r) | Insert(r) | Put(r) => match r {
                Increment | Decrement => stock_written,
                Other | Both => balance_written,
                _ => false,
            },
            Charge => balance_written,
            ConditionalPrice => stock_written,
            CopyStockToPrice => stock_written && c.a != Pin::Key,
            _ => false,
        };
        if reads_written {
            refuse(3, "query_plan_step_write_value");
        }
        stock_written |= matches!(op, Set(_) | Clear);
        balance_written |= matches!(op, Charge);
    }
    if c.end == End::SumPinnedStock && stock_written && c.a != Pin::Key {
        refuse(3, "query_plan_step_write_value");
    }
    // Section 14.9: a deleting statement counts rows or answers its deleted
    // models. A sort after deletion reads a key to shape that answer.
    let count = matches!(c.end, End::Count | End::Reduce);
    let deleted_models = c.ops.last() == Some(&Delete)
        && matches!(c.end, End::Models | End::Select | End::First | End::One);
    if c.ops.contains(&Delete)
        && (!count && !deleted_models || matches!(c.window, Window::After | Window::AfterInput))
    {
        refuse(9, "query_plan_step_write_value");
    }
    if c.end == End::MaxTag {
        refuse(5, "non_scalar_order_field");
    }
    if c.ops.iter().enumerate().any(|(i, op)| match op {
        Put(_) | PutSale => c.ops.len() != 1,
        Clear | Unlink => i + 1 != c.ops.len(),
        _ => false,
    }) || matches!(c.ops.last(), Some(Put(_) | PutSale))
        && matches!(c.end, End::Pair | End::SelectItem)
    {
        refuse(4, split);
    }
    if c.ops.len() > 1
        && c.ops.last() == Some(&Delete)
        && matches!(c.end, End::Models | End::First | End::One)
    {
        refuse(4, "query_plan_fetch_delete_prefix");
    }
    if c.end == End::Exists {
        refuse(5, split);
    }
    if c.end == End::Select && c.ops.last() == Some(&Delete) {
        refuse(5, "query_plan_fetch_not_last");
    }
    (!codes.is_empty()).then_some(Decision::Refuse { points, codes })
}

#[derive(Clone, Copy)]
struct Row {
    item: usize,
    buyer: usize,
    a: i64,
    b: i64,
}

fn matches(c: &Case, initial: &[Model], uses_a: bool, uses_b: bool) -> Vec<Row> {
    let mut rows = vec![];
    for (item, m) in initial.iter().enumerate() {
        let Model::Item {
            id: a,
            price,
            stock,
            ..
        } = *m
        else {
            continue;
        };
        if a != 1 && (!uses_a || c.a != Pin::All) {
            continue;
        }
        for (buyer, m) in initial.iter().enumerate() {
            let Model::Buyer {
                id: b,
                balance,
                stock: buyer_stock,
            } = *m
            else {
                continue;
            };
            if c.ops.contains(&IncrementBuyerStock {
                require_stock: true,
            }) && buyer_stock.is_none()
            {
                continue;
            }
            if b != 1 && (!uses_b || c.b != Pin::All) {
                continue;
            }
            if uses_a && uses_b && balance < price
                || c.ops.contains(&Purchase) && stock.is_none_or(|n| n <= 0)
            {
                continue;
            }
            if let Some(floor) = c.filter {
                let minimum = if uses_a {
                    price
                } else if uses_b {
                    b
                } else {
                    0
                };
                if !initial.iter().any(
                    |m| matches!(m,Model::Buyer{balance,..} if *balance>floor && *balance>minimum),
                ) {
                    continue;
                }
            }
            rows.push(Row { a, b, item, buyer });
        }
    }
    if c.window == Window::Before {
        rows = rows.into_iter().skip(1).take(1).collect();
    }
    rows
}

pub fn evaluate<'a>(c: &Case, item_iid: impl Fn(i64) -> &'a str) -> Decision {
    // Coordinates of the matched row that each stage reads. The sale in
    // a link/unlink is always keyed. Conditions only filter the input.
    let reads: Vec<_> = c
        .ops
        .iter()
        .map(|op| {
            let a = !matches!(
                op,
                Insert(Literal | Other)
                    | Put(Literal | Other)
                    | CopyStockToPrice
                    | SetBuyerBalance
                    | IncrementBuyerStock { .. }
                    | CopyBuyerStock
                    | CopyIdToPrice
                    | CopyStockToBalance
            );
            let b = matches!(
                op,
                Charge
                    | SetBuyerBalance
                    | IncrementBuyerStock { .. }
                    | CopyBuyerStock
                    | CopyStockToBalance
                    | Purchase
                    | PutSale
                    | Set(Other)
                    | Insert(Other | Both)
                    | Put(Other | Both)
            );
            (a, b)
        })
        .collect();
    if let Some(refused) = refusal(c, &reads) {
        return refused;
    }
    let initial = seed();
    let second_item = || {
        initial
            .iter()
            .position(|m| matches!(m, Model::Item { id: 2, .. }))
            .unwrap()
    };
    let mut rows = matches(
        c,
        &initial,
        c.window == Window::Price || reads.iter().any(|r| r.0),
        reads.iter().any(|r| r.1),
    );
    if c.window == Window::Price {
        rows.sort_by_key(|row| {
            let Model::Item { price, .. } = initial[row.item] else {
                unreachable!()
            };
            (std::cmp::Reverse(price), item_iid(row.a))
        });
        rows.truncate(1);
    }
    let mut db: Vec<Option<Model>> = initial.iter().cloned().map(Some).collect();
    let mut answer = vec![];
    let mut snapshots = db.clone();
    for (i, (&op, &(ra, rb))) in c.ops.iter().zip(&reads).enumerate() {
        let mut written = BTreeSet::new();
        answer.clear();
        for row in &rows {
            let (a, b, item, buyer) = (row.a, row.b, row.item, row.buyer);
            let (price, stock) = match &db[item] {
                Some(Model::Item { price, stock, .. }) => (Some(*price), *stock),
                _ => (None, None),
            };
            let (balance, buyer_stock) = match &db[buyer] {
                Some(Model::Buyer { balance, stock, .. }) => (*balance, *stock),
                _ => unreachable!("matched buyer"),
            };
            if stock.is_none()
                && matches!(
                    op,
                    Set(Increment | Decrement)
                        | Insert(Increment | Decrement)
                        | Put(Increment | Decrement)
                )
            {
                continue;
            }
            let value = |r| match r {
                Literal => 70 + i as i64,
                Own => price.expect("live item"),
                Other => balance,
                Both => price.expect("live item") + balance,
                Increment => stock.unwrap() + 1,
                Decrement => stock.unwrap() - 1,
                Multi => unreachable!(),
            };
            let k = match op {
                Put(r) => (value(r), 0, 0),
                PutSale => (10 + a, b, a),
                _ => (if ra { a } else { 0 }, if rb { b } else { 0 }, 0),
            };
            if !written.insert(k) {
                continue;
            }
            let sale = |db: &[Option<Model>], key| {
                db.iter()
                    .position(|m| matches!(m,Some(Model::Sale {ticket,..}) if *ticket == key))
                    .unwrap()
            };
            let idx = match op {
                IncrementBuyerStock { .. } => {
                    let Some(value) = buyer_stock else { continue };
                    let Some(Model::Buyer { stock, .. }) = &mut db[buyer] else {
                        unreachable!()
                    };
                    *stock = Some(value + 1);
                    buyer
                }
                SetBuyerBalance | CopyBuyerStock => {
                    let Some(Model::Buyer { balance, .. }) = &mut db[buyer] else {
                        unreachable!()
                    };
                    *balance = if op == CopyBuyerStock {
                        let Some(value) = buyer_stock else { continue };
                        value
                    } else {
                        7
                    };
                    buyer
                }
                ConditionalPrice => {
                    if stock.is_none_or(|s| s <= 5) {
                        continue;
                    }
                    let Some(Model::Item { price, .. }) = &mut db[item] else {
                        unreachable!()
                    };
                    *price = 8;
                    item
                }
                Set(_) | Clear => {
                    let Some(Model::Item { stock, .. }) = &mut db[item] else {
                        unreachable!()
                    };
                    *stock = if let Set(r) = op {
                        Some(value(r))
                    } else {
                        None
                    };
                    item
                }
                Insert(r) | Put(r) => {
                    let note = Some(Model::Note(value(r)));
                    let existing = db.iter().position(|v| *v == note);
                    if let (Put(_), Some(idx)) = (op, existing) {
                        idx
                    } else {
                        db.push(note);
                        db.len() - 1
                    }
                }
                Delete => {
                    for m in db.iter_mut().flatten() {
                        if let Model::Sale { goods, .. } = m {
                            goods.retain(|id| *id != a);
                        }
                    }
                    item
                }
                Link | Unlink => {
                    let idx = sale(&db, if op == Link { 1 + i as i64 } else { 0 });
                    let Some(Model::Sale { goods, .. }) = &mut db[idx] else {
                        unreachable!()
                    };
                    if op == Link {
                        goods.push(a);
                        goods.sort_unstable();
                    } else {
                        goods.retain(|id| *id != a);
                    }
                    idx
                }
                CopyStockToPrice | CopyIdToPrice => {
                    let idx = second_item();
                    let Some(Model::Item { id, stock, .. }) = db[idx] else {
                        unreachable!()
                    };
                    let Some(Model::Item { price, .. }) = &mut db[idx] else {
                        unreachable!()
                    };
                    *price = if op == CopyStockToPrice {
                        let Some(value) = stock else { continue };
                        value
                    } else {
                        id
                    };
                    idx
                }
                Charge | CopyStockToBalance => {
                    let Some(Model::Buyer {
                        balance: target,
                        stock,
                        ..
                    }) = &mut db[buyer]
                    else {
                        unreachable!()
                    };
                    *target = if op == Charge {
                        balance - price.expect("live item")
                    } else {
                        let Some(value) = *stock else { continue };
                        value
                    };
                    buyer
                }
                Purchase | PutSale => {
                    db.push(Some(Model::Sale {
                        ticket: if op == Purchase { 9 } else { 10 + a },
                        buyer: b,
                        goods: vec![a],
                    }));
                    db.len() - 1
                }
            };
            answer.push(match c.end {
                End::SelectItem => vec![item],
                End::Pair => vec![idx, item],
                _ => vec![idx],
            });
            if op == Delete {
                snapshots[item] = db[item].take();
            }
        }
    }
    if c.ops.is_empty() && c.window == Window::Price {
        answer = rows.iter().map(|row| vec![row.item]).collect();
    } else if c.ops.is_empty() {
        let mut buyers: Vec<_> = initial
            .iter()
            .enumerate()
            .filter_map(|(idx, m)| match m {
                Model::Buyer { stock, .. } => Some((*stock, idx)),
                _ => None,
            })
            .collect();
        if c.window == Window::BuyerStock {
            buyers.sort_unstable();
            buyers.truncate(2);
        }
        answer = buyers.into_iter().map(|(_, idx)| vec![idx]).collect();
    }
    answer.sort_unstable();
    answer.dedup();
    let deleted = c.ops.last() == Some(&Delete);
    let mut models: Vec<Vec<_>> = answer
        .iter()
        .map(|tuple| {
            tuple
                .iter()
                .map(|&idx| {
                    (
                        if deleted { &snapshots[idx] } else { &db[idx] }
                            .as_ref()
                            .unwrap()
                            .clone(),
                        deleted,
                    )
                })
                .collect()
        })
        .collect();
    let mut iid_offset = None;
    if matches!(c.window, Window::After | Window::AfterInput) {
        models.sort(); // sort by the returned model's key (amount for a note)
        if c.end == End::Models && models.len() > 1 && models[0] == models[1] {
            // Identical created models still have distinct provider IIDs.
            models.truncate(1);
            iid_offset = Some(1);
        } else {
            models = models.into_iter().skip(1).take(1).collect();
        }
    }
    if c.end == End::First && models.len() > 1 {
        iid_offset = Some(0);
    }
    if c.end == End::One && models.len() != 1 {
        return Decision::Run(Observation {
            state: initial,
            removed_from_seed: vec![],
            answer: Err("query_model_exactly_one".into()),
            committed: false,
        });
    }
    let answer = match c.end {
        End::GroupTags | End::TiedCount | End::TiedPrices | End::UnsortedCount => {
            let mut items: Vec<_> = db
                .iter()
                .flatten()
                .filter_map(|m| match m {
                    Model::Item {
                        id, price, tags, ..
                    } => Some((*id, *price, tags)),
                    _ => None,
                })
                .collect();
            if c.end == End::TiedPrices {
                items.sort_by_key(|(id, price, _)| (*price, std::cmp::Reverse(*id), item_iid(*id)));
            } else if c.end == End::TiedCount {
                items.sort_by_key(|(id, price, _)| (std::cmp::Reverse(*price), item_iid(*id)));
            }
            match c.end {
                End::TiedCount => Answer::Count(items.iter().take(2).count()),
                End::TiedPrices => Answer::AggregateRows(vec![vec![Some(items[0].0)]]),
                End::UnsortedCount => Answer::Count(items.iter().skip(1).take(1).count()),
                _ => {
                    items.sort_by_key(|(id, _, _)| *id);
                    let mut counts = std::collections::BTreeMap::new();
                    for (_, _, tags) in items.iter().filter(|(_, _, tags)| !tags.is_empty()).take(1)
                    {
                        for &v in *tags {
                            *counts.entry(v).or_insert(0) += 1;
                        }
                    }
                    Answer::AggregateRows(
                        counts
                            .into_iter()
                            .map(|(v, n)| vec![Some(v), Some(n)])
                            .collect(),
                    )
                }
            }
        }
        End::SubtypeAmounts | End::NamedAmount => Answer::Reduce(
            db.iter()
                .flatten()
                .filter_map(|m| match m {
                    Model::NamedNote(name, v)
                        if c.end == End::SubtypeAmounts || name == "alpha" =>
                    {
                        Some(v)
                    }
                    Model::Note(v) if c.end == End::SubtypeAmounts => Some(v),
                    _ => None,
                })
                .sum(),
        ),
        End::MaxTag => unreachable!("multi-valued argument refused"),
        End::ComputedStock => Answer::Reduce(
            models
                .iter()
                .filter_map(|row| match row[0].0 {
                    Model::Item { stock, .. } | Model::Buyer { stock, .. } => stock.map(|s| s + 1),
                    _ => None,
                })
                .sum(),
        ),
        End::ItemId => Answer::AggregateRows(rows.iter().map(|row| vec![Some(row.a)]).collect()),
        End::StockColumn => {
            let mut rows: Vec<_> = models
                .iter()
                .map(|row| match row[0].0 {
                    Model::Buyer { stock, .. } => vec![stock],
                    _ => unreachable!(),
                })
                .collect();
            rows.sort();
            Answer::AggregateRows(rows)
        }
        End::GroupStock => {
            let mut counts = std::collections::BTreeMap::new();
            for row in &models {
                if let Model::Buyer { stock: Some(v), .. } = row[0].0 {
                    *counts.entry(v).or_insert(0) += 1;
                }
            }
            Answer::AggregateRows(
                counts
                    .into_iter()
                    .map(|(v, n)| vec![Some(v), Some(n)])
                    .collect(),
            )
        }
        End::Count => Answer::Count(models.len()),
        End::Reduce => Answer::Reduce(models.len() as i64),
        End::SumPinnedStock => {
            let Model::Item { stock, .. } = *db[second_item()].as_ref().unwrap() else {
                unreachable!()
            };
            Answer::Reduce(models.len() as i64 * stock.unwrap_or(0))
        }
        End::StockTotals | End::StockTotalsByBuyer => {
            let mut groups = std::collections::BTreeMap::<Option<i64>, Vec<Option<i64>>>::new();
            if c.end == End::StockTotals {
                groups.insert(None, vec![]);
            }
            for row in &models {
                let Model::Buyer { id, stock, .. } = row[0].0 else {
                    unreachable!()
                };
                groups
                    .entry((c.end == End::StockTotalsByBuyer).then_some(id))
                    .or_default()
                    .push(stock);
            }
            Answer::AggregateRows(
                groups
                    .into_iter()
                    .map(|(key, stocks)| {
                        let mut row: Vec<_> = key.into_iter().map(Some).collect();
                        row.extend([
                            Some(stocks.len() as i64),
                            Some(stocks.iter().flatten().sum()),
                            stocks.into_iter().flatten().max(),
                        ]);
                        row
                    })
                    .collect(),
            )
        }
        End::Sum if c.window == Window::BuyerStock => Answer::Reduce(
            models
                .iter()
                .filter_map(|row| match row[0].0 {
                    Model::Buyer { stock, .. } => stock,
                    _ => unreachable!(),
                })
                .sum(),
        ),
        End::Sum => Answer::Reduce(
            models
                .iter()
                .map(|tuple| match tuple[0].0 {
                    Model::Item { id, .. } | Model::Buyer { id, .. } => id,
                    Model::Sale { ticket, .. } => ticket,
                    Model::Note(n) | Model::NamedNote(_, n) => n,
                })
                .sum(),
        ),
        _ => {
            models.sort();
            Answer::Models(models)
        }
    };
    let removed_from_seed = initial
        .into_iter()
        .zip(&db)
        .filter_map(|(original, live)| live.is_none().then_some(original))
        .collect();
    let mut state: Vec<_> = db.into_iter().flatten().collect();
    state.sort();
    let observed = Observation {
        state,
        removed_from_seed,
        answer: Ok(answer),
        committed: true,
    };
    if let Some(offset) = iid_offset {
        Decision::ByIid(observed, offset)
    } else {
        Decision::Run(observed)
    }
}
