//! Section 13 and the step reference’s named diagnostics. Match the seed,
//! project identities per write, then project the answer. No plan types.
use super::cases::{Case, End, Op::*, Pin, Read::*, Window};
use super::data::{Answer, Model, Observation, seed};
use std::collections::BTreeSet;

pub enum Decision {
    Refuse(u8, &'static [&'static str]),
    Run(Observation),
    FirstByIid(Observation),
}

fn refusal(c: &Case, reads: &[(bool, bool)]) -> Option<Decision> {
    let refuse = |p| Some(Decision::Refuse(p, &["query_plan_step_write_multiplies"]));
    if c.a == Pin::NonKey {
        return Some(Decision::Refuse(2, &["query_plan_step_get_non_key"]));
    }
    if c.window == Window::Between {
        return refuse(1);
    }
    if c.ops.iter().enumerate().any(|(i, op)| match op {
        Put(_) | PutSale => c.ops.len() != 1,
        Clear | Unlink => i + 1 != c.ops.len(),
        _ => false,
    }) {
        return refuse(4);
    }
    if matches!(c.ops.last(), Some(Put(_) | PutSale))
        && matches!(c.end, End::Pair | End::SelectItem)
    {
        return refuse(4);
    }
    if c.end == End::Exists {
        return refuse(5);
    }
    let created_value = matches!(c.ops.last(), Some(Insert(_) | Put(_)));
    let fresh = || Some(Decision::Refuse(3, &["query_plan_write_binding_not_fresh"]));
    if created_value && c.end == End::Sum {
        return fresh();
    }
    if c.ops.contains(&Set(Other)) && c.b == Pin::All {
        return refuse(3);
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
            _ => false,
        };
        if reads_written {
            return Some(Decision::Refuse(3, &["query_plan_step_write_value"]));
        }
        stock_written |= matches!(op, Set(_) | Clear);
        balance_written |= matches!(op, Charge);
    }
    let mut shared = None;
    let mut once = false;
    for &(a, b) in reads {
        let keys = (a && c.a == Pin::All, b && c.b == Pin::All);
        if keys == (false, false) {
            once = true;
        } else if once || shared.replace(keys).is_some_and(|k| k != keys) {
            return refuse(2);
        }
    }
    // A final window is recorded after its writes. An invalid write
    // therefore takes precedence over a fresh field in that window.
    if created_value && c.window == Window::After {
        return fresh();
    }
    if c.end == End::Select && c.ops.last() == Some(&Delete) {
        return Some(Decision::Refuse(5, &["query_plan_fetch_not_last"]));
    }
    // Deleted selections are out of scope before schema cardinalities
    // are checked. A snapshot prefix is validated after those checks.
    if c.ops
        .iter()
        .any(|op| matches!(op, Set(Multi) | Insert(Multi) | Put(Multi)))
    {
        return refuse(3);
    }
    if c.ops.len() > 1
        && c.ops.last() == Some(&Delete)
        && matches!(c.end, End::Models | End::First | End::One)
    {
        return Some(Decision::Refuse(4, &["query_plan_fetch_delete_prefix"]));
    }
    None
}

#[derive(Clone, Copy)]
struct Row {
    item: usize,
    buyer: usize,
    a: i64,
    b: i64,
    stock: i64,
    price: i64,
    balance: i64,
}

fn matches(c: &Case, initial: &[Model], uses_a: bool, uses_b: bool) -> Vec<Row> {
    let mut rows = vec![];
    for (item, m) in initial.iter().enumerate() {
        let Model::Item {
            id: a,
            price,
            stock: Some(stock),
            ..
        } = *m
        else {
            continue;
        };
        if a != 1 && (!uses_a || c.a != Pin::All) {
            continue;
        }
        for (buyer, m) in initial.iter().enumerate() {
            let Model::Buyer { id: b, balance } = *m else {
                continue;
            };
            if b != 1 && (!uses_b || c.b != Pin::All) {
                continue;
            }
            if uses_a && uses_b && balance < price || c.ops.contains(&Purchase) && stock <= 0 {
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
            rows.push(Row {
                a,
                b,
                item,
                buyer,
                price,
                stock,
                balance,
            });
        }
    }
    if c.window == Window::Before {
        rows = rows.into_iter().skip(1).take(1).collect();
    }
    rows
}

pub fn evaluate(c: &Case) -> Decision {
    // Coordinates of the matched row that each stage reads. The sale in
    // a link/unlink is always keyed. Conditions only filter the input.
    let reads: Vec<_> = c
        .ops
        .iter()
        .map(|op| {
            let a = !matches!(op, Insert(Literal | Other) | Put(Literal | Other));
            let b = matches!(
                op,
                Charge | Purchase | PutSale | Set(Other) | Insert(Other | Both) | Put(Other | Both)
            );
            (a, b)
        })
        .collect();
    if let Some(refused) = refusal(c, &reads) {
        return refused;
    }
    let initial = seed();
    let rows = matches(
        c,
        &initial,
        reads.iter().any(|r| r.0),
        reads.iter().any(|r| r.1),
    );
    let mut db: Vec<Option<Model>> = initial.iter().cloned().map(Some).collect();
    let mut answer = vec![];
    let mut snapshots = db.clone();
    for (i, (&op, &(ra, rb))) in c.ops.iter().zip(&reads).enumerate() {
        let mut written = BTreeSet::new();
        answer.clear();
        for row in &rows {
            let (a, b, item, buyer) = (row.a, row.b, row.item, row.buyer);
            let value = |r| match r {
                Literal => 70 + i as i64,
                Own => row.price,
                Other => row.balance,
                Both => row.price + row.balance,
                Increment => row.stock + 1,
                Decrement => row.stock - 1,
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
                Charge => {
                    db[buyer] = Some(Model::Buyer {
                        id: b,
                        balance: row.balance - row.price,
                    });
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
    if matches!(c.window, Window::After | Window::AfterInput) {
        models.sort(); // sort by the returned model's key (amount for a note)
        models = models.into_iter().skip(1).take(1).collect();
    }
    let by_iid = c.end == End::First && models.len() > 1;
    if c.end == End::First && !by_iid {
        models.truncate(1);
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
        End::Count => Answer::Count(models.len()),
        End::Reduce => Answer::Reduce(models.len() as i64),
        End::Sum => Answer::Reduce(
            models
                .iter()
                .map(|tuple| match tuple[0].0 {
                    Model::Item { id, .. } | Model::Buyer { id, .. } => id,
                    Model::Sale { ticket, .. } => ticket,
                    Model::Note(n) => n,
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
    if by_iid {
        Decision::FirstByIid(observed)
    } else {
        Decision::Run(observed)
    }
}
