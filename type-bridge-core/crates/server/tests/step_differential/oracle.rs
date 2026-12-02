//! Sections 13 and 14 interpreted on the fixture's logical identities.
//! No step API, lowered plan, or provider output enters a build decision.
use super::{
    cases::{Case, End, Pin, Window},
    data::{Answer, Model, Observation, seed},
    schema::{self, Cardinality},
    spec::{self, Aggregate, Column, Condition, Field, Slice, Statement, Value, Var, Write},
};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

#[derive(Clone, serde::Serialize)]
pub enum Decision {
    Refuse {
        points: BTreeSet<&'static str>,
        code: &'static str,
    },
    // The specification gives no diagnostic precedence across independent faults.
    OverlappingRules(BTreeSet<(&'static str, &'static str)>),
    Run(Observation),
    ByIid(Observation, usize),
}

fn refusal(c: &Case, s: &Statement) -> Option<Decision> {
    let mut rules = BTreeSet::new();
    let mut refuse = |point, code| {
        rules.insert((point, code));
    };
    let split = "query_plan_step_write_multiplies";
    // 14.1: a select needs a required thing to supply its rows.
    if s.writes.is_empty() && s.sources.is_empty() && matches!(s.answer, spec::Answer::Columns(_)) {
        refuse("14.1", "query_plan_step_required_thing");
    }
    // 13.1: windows belong before all writes or after all writes.
    if c.window == Window::Between {
        refuse("13.1", split);
    }
    for v in &s.sources {
        if v.pin(c) == Pin::NonKey && schema::cardinality(v.ty(), "price") != Some(Cardinality::Key)
        {
            refuse("13.2", "query_plan_step_get_non_key");
        }
    }
    let groups = match &s.answer {
        spec::Answer::Reduce(g, _) => g.as_slice(),
        _ => &[],
    };
    let outputs = s.answer.values();
    let models = s.answer.models();
    let mut earlier = BTreeSet::<Field>::new();
    let mut created = BTreeSet::new();
    let mut deleted = BTreeSet::new();
    let mut shared = None;
    let mut once = false;
    let guards: BTreeSet<_> = s
        .conditions
        .iter()
        .filter(|(_, cond)| {
            !matches!(
                cond,
                Condition::EitherPresent(..) | Condition::NotPresent(_)
            )
        })
        .flat_map(|(_, cond)| cond.fields())
        .collect();
    let distinct = |a: Var, b: Var| {
        (!schema::is_a(a.ty(), b.ty()) && !schema::is_a(b.ty(), a.ty()))
            || a.key_literal(c)
                .zip(b.key_literal(c))
                .is_some_and(|(x, y)| x != y)
    };
    let overlaps = |a: Field, b: Field| a.1 == b.1 && !distinct(a.0, b.0);
    let multi = |f: Field| schema::cardinality(f.0.ty(), f.1) == Some(Cardinality::Many);
    for i in 0..=s.writes.len() {
        let stage = s.writes.get(i);
        let mut reads = Vec::new();
        for (_, condition) in s.conditions.iter().filter(|(pos, _)| *pos == i) {
            // A later condition cannot inspect a schema function's hidden field reads.
            if i > 0 && matches!(condition, Condition::Greater(_, v) if v.input_fields().is_none())
            {
                refuse("13.3", split);
            }
            reads.extend(condition.fields());
        }
        let mut values = Vec::new();
        if i == 0 {
            values.extend(s.before.values());
        }
        if let Some(w) = stage {
            // 13.2: every nonempty unpinned tuple is the same; once-only stages come last.
            let tuple: BTreeSet<_> = w
                .sources()
                .into_iter()
                .filter(|v| v.pin(c) == Pin::All)
                .collect();
            if tuple.is_empty() {
                once = true;
            } else if once
                || shared
                    .replace(tuple.clone())
                    .is_some_and(|old| old != tuple)
            {
                refuse("13.2", split);
            }
            if let Some(value) = w.value() {
                values.push(value);
                // 13.3: a set's input is single for its target.
                if let Write::Set(target, _) = w
                    && value
                        .owners()
                        .iter()
                        .any(|&v| v != target.0 && v.pin(c) == Pin::All)
                {
                    refuse("13.3", split);
                }
                for f in value.input_fields().into_iter().flatten() {
                    // 14.4: required on the owner or proved by a mandatory condition.
                    if !schema::required(f.0.ty(), f.1) && !guards.contains(&f) {
                        refuse("14.4", "query_plan_expression_optional_input");
                    }
                }
            }
            // 13.4: a terminal clear cannot erase a set on a possible common owner.
            if let Write::Clear(field) = w
                && s.writes[..i]
                    .iter()
                    .any(|prior| matches!(prior, Write::Set(set, _) if overlaps(*set, *field)))
            {
                refuse("13.4", split);
            }
            // 13.4: put stands alone and answers only its writes; clears/unlinks finish a write.
            if matches!(w, Write::Create { put: true, .. })
                && (s.writes.len() != 1 || models.iter().any(|v| *v != w.result()))
                || matches!(w, Write::Clear(_) | Write::Link { unlink: true, .. })
                    && i + 1 < s.writes.len()
            {
                refuse("13.4", split);
            }
        } else {
            values.extend(outputs.iter().copied());
            values.extend(s.after.values());
            // 14.5: only one grouped field may contribute several values per row.
            let multi_groups: BTreeSet<_> = groups.iter().copied().filter(|&f| multi(f)).collect();
            if multi_groups.len() > 1 {
                refuse("14.5", "non_scalar_order_field");
            }
            reads.extend(groups.iter().copied());
        }
        for v in values {
            // 13.3 and 14.5: write operands, sort terms, scalar columns and reducer arguments are single.
            // 13.3: the inputs must prove what fields are read and how often.
            let Some(fields) = v.input_fields() else {
                if stage.is_some() || i > 0 {
                    refuse("13.3", split);
                }
                continue;
            };
            for f in fields {
                if schema::cardinality(f.0.ty(), f.1).is_none() {
                    refuse("binding ownership", "query_plan_undeclared_owns");
                }
                if multi(f) {
                    if stage.is_some() {
                        refuse("13.3", split);
                    } else {
                        refuse("14.5", "non_scalar_order_field");
                    }
                }
                reads.push(f);
            }
        }
        // 13.3 and 14.3: include the fields in a condition at its first mention.
        for f in reads {
            if created.contains(&f.0) {
                refuse("13.3", "query_plan_write_binding_not_fresh");
            }
            if earlier.iter().any(|e| overlaps(*e, f)) {
                refuse("13.3", "query_plan_step_write_value");
            }
        }
        if let Some(w) = stage {
            earlier.extend(w.changed_field());
            match w {
                Write::Create { result, .. } => {
                    created.insert(*result);
                }
                Write::Delete(v) => {
                    deleted.insert(*v);
                }
                _ => {}
            }
        }
    }
    // 13.5: writing statements have no exists answer.
    if !s.writes.is_empty() && matches!(s.answer, spec::Answer::Exists) {
        refuse("13.5", split);
    }
    if !deleted.is_empty() {
        // 14.9: the answer may not inspect a surviving row after deletion.
        if !outputs.is_empty()
            || !groups.is_empty()
            || !s.after.sort.is_empty()
            || models.iter().any(|v| !deleted.contains(v))
            || matches!(s.answer, spec::Answer::Exists)
        {
            refuse("14.9", "query_plan_step_write_value");
        }
        if models.iter().any(|v| deleted.contains(v)) && s.writes.len() > 1 {
            refuse("13.4", "query_plan_fetch_delete_prefix");
        }
    }
    let &(_, code) = rules.first()?;
    if rules.iter().all(|&(_, other)| other == code) {
        Some(Decision::Refuse {
            points: rules.into_iter().map(|(p, _)| p).collect(),
            code,
        })
    } else {
        Some(Decision::OverlappingRules(rules))
    }
}

type Row = BTreeMap<Var, usize>;
type Db = Vec<Option<Model>>;
fn ty(m: &Model) -> &'static str {
    match m {
        Model::Item { .. } => "item",
        Model::Buyer { .. } => "buyer",
        Model::Note(_) => "note",
        Model::NamedNote(..) => "named-note",
        Model::Sale { .. } => "sale",
    }
}
fn numbers(m: &Model, k: &str) -> Vec<i64> {
    match (m, k) {
        (Model::Item { id, .. }, "item-id") | (Model::Buyer { id, .. }, "buyer-id") => vec![*id],
        (Model::Item { price, .. }, "price") => price.iter().copied().collect(),
        (Model::Item { stock, .. } | Model::Buyer { stock, .. }, "stock") => {
            stock.iter().copied().collect()
        }
        (Model::Item { tags, .. }, "tag") => tags.clone(),
        (Model::Buyer { balance, .. }, "balance") => vec![*balance],
        (Model::Note(v) | Model::NamedNote(_, v), "amount") => vec![*v],
        (Model::Sale { ticket, .. }, "ticket") => vec![*ticket],
        _ => panic!("unknown fixture field {}.{k}", ty(m)),
    }
}
fn candidates<'a>(db: &'a Db, c: &'a Case, v: Var) -> impl Iterator<Item = usize> + 'a {
    db.iter().enumerate().filter_map(move |(idx, m)| {
        let m = m.as_ref()?;
        if !schema::is_a(ty(m), v.ty()) {
            return None;
        }
        if v == Var::Named {
            return matches!(m,Model::NamedNote(k,_) if k=="alpha").then_some(idx);
        }
        let k = v.key_literal(c).or((v.pin(c) == Pin::Iid).then_some(1));
        k.is_none_or(|k| numbers(m, v.key().1).contains(&k))
            .then_some(idx)
    })
}
fn values(db: &Db, c: &Case, row: &Row, f: Field) -> Vec<i64> {
    let idx = row
        .get(&f.0)
        .copied()
        .or_else(|| candidates(db, c, f.0).next());
    idx.and_then(|i| db[i].as_ref())
        .map(|m| numbers(m, f.1))
        .unwrap_or_default()
}
fn scalar(db: &Db, c: &Case, row: &Row, v: Value) -> Option<i64> {
    let get = |f| values(db, c, row, f).first().copied();
    Some(match v {
        Value::Literal(n) => n,
        Value::Field(f) => get(f)?,
        Value::Add(f, n) => get(f)? + n,
        Value::Sum(a, b) => get(a)? + get(b)?,
        Value::Sub(a, b) => get(a)? - get(b)?,
        Value::Bonus(owner) => get(owner.field("stock"))? + 1,
    })
}
fn matches(c: &Case, s: &Statement, db: &Db) -> Vec<Row> {
    let mut rows = vec![Row::new()];
    // 14.1: bind only step row sources. Answer-only pins are looked up when projecting.
    for &v in &s.sources {
        rows = rows
            .into_iter()
            .flat_map(|r| {
                candidates(db, c, v).map(move |i| {
                    let mut r = r.clone();
                    r.insert(v, i);
                    r
                })
            })
            .collect();
    }
    rows.retain(|r| {
        s.conditions.iter().all(|(_, cond)| {
            let val = |v| scalar(db, c, r, v);
            match *cond {
                Condition::Is(owner, kind) => {
                    schema::is_a(ty(db[r[&owner]].as_ref().unwrap()), kind)
                }
                Condition::NotPresent(f) => values(db, c, r, f).is_empty(),
                Condition::EitherPresent(a, b) => {
                    [a, b].into_iter().any(|f| !values(db, c, r, f).is_empty())
                }
                Condition::Present(f) => !values(db, c, r, f).is_empty(),
                Condition::AtLeast(a, b) => val(Value::Field(a))
                    .zip(val(Value::Field(b)))
                    .is_some_and(|(a, b)| a >= b),
                Condition::Greater(a, b) => {
                    val(Value::Field(a)).zip(val(b)).is_some_and(|(a, b)| a > b)
                }
                Condition::Links(rel, role, player) => {
                    let Some(Model::Sale { goods, .. }) = &db[r[&rel]] else {
                        unreachable!()
                    };
                    role == "goods"
                        && values(db, c, r, player.key())
                            .iter()
                            .any(|k| goods.contains(k))
                }
            }
        })
    });
    // A condition witness is existential once the writing statement projects its input tuple.
    if !s.writes.is_empty() {
        for r in &mut rows {
            r.remove(&Var::Gate);
        }
        let mut seen = BTreeSet::new();
        rows.retain(|r| seen.insert(r.clone()));
    }
    rows
}
fn window<'a>(rows: &mut Vec<Row>, s: &Slice, db: &Db, c: &Case, iid: &impl Fn(&Model) -> &'a str) {
    if !s.sort.is_empty() {
        rows.sort_by(|a, b| {
            for &(v, desc) in &s.sort {
                let ord = scalar(db, c, a, v).cmp(&scalar(db, c, b, v));
                if ord != Ordering::Equal {
                    return if desc { ord.reverse() } else { ord };
                }
            }
            // 14.6: numeric keys may tie; TypeDB's last key is row identity.
            let ids = |r: &Row| {
                r.values()
                    .filter_map(|i| db[*i].as_ref().map(iid))
                    .collect::<Vec<_>>()
            };
            ids(a).cmp(&ids(b))
        });
    }
    rows.drain(..s.offset.min(rows.len()));
    if let Some(n) = s.limit {
        rows.truncate(n);
    }
}

pub fn evaluate<'a>(c: &Case, iid: impl Fn(&Model) -> &'a str) -> Decision {
    let s = c.describe();
    if let Some(d) = refusal(c, &s) {
        return d;
    }
    let initial = seed();
    let mut db: Db = initial.iter().cloned().map(Some).collect();
    let mut rows = matches(c, &s, &db);
    window(&mut rows, &s.before, &db, c, &iid);
    let mut deleted = BTreeMap::new();
    for w in &s.writes {
        let mut seen = BTreeSet::new();
        rows.retain_mut(|r| {
            let val = w
                .value()
                .map(|v| scalar(&db, c, r, v).expect("guaranteed write input"));
            let sources = w.sources();
            let tuple = match w {
                Write::Create {
                    put: true, players, ..
                } => players.iter().map(|(_, p)| r[p]).collect(),
                _ => sources.iter().map(|p| r[p]).collect::<Vec<_>>(),
            };
            let put = matches!(w, Write::Create { put: true, .. });
            if !seen.insert((tuple, if put { val } else { None })) {
                return false;
            }
            match w {
                Write::Set(f, _) | Write::Clear(f) => match (db[r[&f.0]].as_mut().unwrap(), f.1) {
                    (Model::Item { stock, .. } | Model::Buyer { stock, .. }, "stock") => {
                        *stock = val
                    }
                    (Model::Item { price, .. }, "price") => *price = val,
                    (Model::Buyer { balance, .. }, "balance") => *balance = val.unwrap(),
                    _ => unreachable!(),
                },
                Write::Create {
                    result,
                    field,
                    players,
                    ..
                } => {
                    let n = val.unwrap();
                    let m = match field.1 {
                        "amount" => Model::Note(n),
                        "ticket" => {
                            let key = |role| {
                                let v = players.iter().find(|(k, _)| *k == role).unwrap().1;
                                values(&db, c, r, v.key())[0]
                            };
                            Model::Sale {
                                ticket: n,
                                buyer: key("buyer"),
                                goods: vec![key("goods")],
                            }
                        }
                        _ => unreachable!(),
                    };
                    let idx = db
                        .iter()
                        .position(|v| put && v.as_ref() == Some(&m))
                        .unwrap_or_else(|| {
                            db.push(Some(m));
                            db.len() - 1
                        });
                    r.insert(*result, idx);
                }
                Write::Delete(v) => {
                    let idx = r[v];
                    let m = db[idx].take().unwrap();
                    let id = numbers(&m, v.key().1)[0];
                    deleted.insert(idx, m);
                    for m in db.iter_mut().flatten() {
                        if let Model::Sale { goods, .. } = m {
                            goods.retain(|i| *i != id);
                        }
                    }
                }
                Write::Link {
                    relation,
                    player,
                    unlink,
                } => {
                    let k = values(&db, c, r, player.key())[0];
                    let Some(Model::Sale { goods, .. }) = &mut db[r[relation]] else {
                        unreachable!()
                    };
                    if *unlink {
                        goods.retain(|n| *n != k);
                    } else {
                        goods.push(k);
                        goods.sort();
                    }
                }
            }
            true
        });
    }
    if let Some(last) = s.writes.last() {
        let mut cols = s.answer.models();
        if cols.is_empty() {
            cols.push(last.result());
        }
        let mut seen = BTreeSet::new();
        rows.retain(|r| seen.insert(cols.iter().map(|v| r[v]).collect::<Vec<_>>()));
    }
    window(&mut rows, &s.after, &db, c, &iid);
    if c.end == End::One && rows.len() != 1 {
        return Decision::Run(Observation {
            state: initial,
            removed_from_seed: vec![],
            answer: Err("query_model_exactly_one".into()),
            committed: false,
        });
    }
    let mut by_iid = None;
    if c.end == End::First && rows.len() > 1 {
        by_iid = Some(0);
    }
    // 14.2, 14.7 and 14.8: cells preserve the fixed rows. Only group keys select groups.
    let answer = match &s.answer {
        spec::Answer::Count => Answer::Count(rows.len()),
        spec::Answer::Exists => Answer::Exists(!rows.is_empty()),
        spec::Answer::Columns(cols) => {
            let model = |r: &Row, v| {
                let i = r[&v];
                (
                    deleted.get(&i).or(db[i].as_ref()).unwrap().clone(),
                    deleted.contains_key(&i),
                )
            };
            if cols.iter().all(|c| matches!(c, Column::Model(_))) {
                let mut result: Vec<_> = rows
                    .iter()
                    .map(|r| s.answer.models().iter().map(|&v| model(r, v)).collect())
                    .collect();
                result.sort();
                Answer::Models(result)
            } else if cols.iter().all(|c| matches!(c, Column::Value(_))) {
                let mut result: Vec<_> = rows
                    .iter()
                    .map(|r| {
                        s.answer
                            .values()
                            .iter()
                            .map(|&v| scalar(&db, c, r, v))
                            .collect()
                    })
                    .collect();
                result.sort();
                Answer::AggregateRows(result)
            } else {
                let mut result: Vec<_> = rows
                    .iter()
                    .map(|r| {
                        (
                            model(r, s.answer.models()[0]),
                            scalar(&db, c, r, s.answer.values()[0]),
                        )
                    })
                    .collect();
                result.sort();
                Answer::ModelValues(result)
            }
        }
        spec::Answer::Reduce(groups, aggs) => {
            let mut buckets = BTreeMap::<Vec<Option<i64>>, Vec<&Row>>::new();
            if groups.is_empty() {
                buckets.insert(vec![], vec![]);
            }
            for r in &rows {
                let mut keys = vec![vec![]];
                for &f in groups {
                    let vs = values(&db, c, r, f);
                    keys = keys
                        .into_iter()
                        .flat_map(|k| {
                            vs.iter().map(move |v| {
                                let mut k = k.clone();
                                k.push(Some(*v));
                                k
                            })
                        })
                        .collect();
                }
                for k in keys {
                    buckets.entry(k).or_default().push(r);
                }
            }
            let result: Vec<_> = buckets
                .into_iter()
                .map(|(mut key, rs)| {
                    key.extend(aggs.iter().map(|a| match *a {
                        Aggregate::Count => Some(rs.len() as i64),
                        Aggregate::Sum(v) => {
                            Some(rs.iter().filter_map(|r| scalar(&db, c, r, v)).sum())
                        }
                        Aggregate::Min(v) => rs.iter().filter_map(|r| scalar(&db, c, r, v)).min(),
                        Aggregate::Max(v) => rs.iter().filter_map(|r| scalar(&db, c, r, v)).max(),
                    }));
                    key
                })
                .collect();
            if groups.is_empty() && aggs.len() == 1 {
                Answer::Reduce(result[0][0].unwrap())
            } else {
                Answer::AggregateRows(result)
            }
        }
    };
    let mut state: Vec<_> = db.into_iter().flatten().collect();
    state.sort();
    let mut removed_from_seed: Vec<_> = deleted
        .keys()
        .filter_map(|i| initial.get(*i).cloned())
        .collect();
    removed_from_seed.sort();
    let o = Observation {
        state,
        removed_from_seed,
        answer: Ok(answer),
        committed: true,
    };
    if let Some(i) = by_iid {
        Decision::ByIid(o, i)
    } else {
        Decision::Run(o)
    }
}
