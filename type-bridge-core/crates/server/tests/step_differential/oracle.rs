//! Sections 13 and 14 interpreted on the fixture's logical identities.
//! No step API, lowered plan, or provider output enters a build decision.
use super::{
    cases::{Case, End, Pin, Selection, Window},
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
    /// The statement is refused: `label` is TypeDB's reason for refusing
    /// its raw TypeQL (TypeDB's error code); `code` is the library's. One
    /// rule, one label, one code.
    Refuse {
        label: &'static str,
        code: &'static str,
    },
    /// TypeDB's outcome. Several where a `set` meets one thing in rows of
    /// different values: TypeDB keeps the last row's, and their order is
    /// not fixed, so each is possible and the library reports
    /// `lint_set_values`.
    Run(Vec<Observation>),
    /// As `Run`, answering one of the rows, which TypeDB picks: `first()`
    /// over several unsorted rows.
    AnyRow(Vec<Observation>),
}

/// Which row a `set` writes last, for each thing it meets in rows of
/// different values. Each run of the statement takes the next
/// combination, until every one is taken.
#[derive(Default)]
struct Lasts {
    taken: Vec<(usize, usize)>,
    next: usize,
}
impl Lasts {
    /// Which of `n` values is written last in this run.
    fn pick(&mut self, n: usize) -> usize {
        if self.next == self.taken.len() {
            self.taken.push((0, n));
        }
        self.next += 1;
        self.taken[self.next - 1].0
    }
    /// Move to the next combination; false when none is left.
    fn advance(&mut self) -> bool {
        self.next = 0;
        while let Some((k, n)) = self.taken.pop() {
            if k + 1 < n {
                self.taken.push((k + 1, n));
                return true;
            }
        }
        false
    }
}

fn refusal(c: &Case, s: &Statement) -> Option<Decision> {
    let mut rules = Vec::new();
    let mut refuse = |label, code| rules.push((label, code));
    let models = s.answer.models();
    // TypeDB refuses to answer a thing its pipeline deleted (`match $item
    // isa item; delete $item; fetch { "item": { $item.* } };` is `FER5` on
    // 3.16, with any stage between). The library answers it from a fetch
    // taken right before the delete, after a read-only prefix, with only a
    // window after the delete; it refuses where that fetch cannot be
    // taken, so TypeDB's `FER5` stands. A sort after the delete reads in a
    // match of its own, where the thing is gone; a write before it would
    // run twice. A `select` naming the deleted thing matches it afresh
    // instead.
    let snapshot = matches!(c.end, End::Models | End::First | End::One);
    let delete = s
        .writes
        .iter()
        .position(|w| matches!(w, Write::Delete(v) if snapshot && models.contains(v)));
    if let Some(at) = delete {
        if !s.after.sort.is_empty() {
            refuse("FER5:sort-after-delete", "query_plan_fetch_not_last");
        } else if at > 0 {
            refuse("FER5:write-before-delete", "query_plan_fetch_delete_prefix");
        }
    }
    // TypeDB refuses a plain write of a thing bound in a `try` (`REP252`
    // on 3.16, every write kind). Under `optional(..)` a write that reads
    // its optional thing again would read it inside the write's `if`,
    // which admits only `isset` (`TQL0`); the library refuses it and
    // names the spelling that reads it in the optional column.
    if let Selection::GoodsOfEachSale {
        optional_writes, ..
    } = c.selection
    {
        for (i, w) in s.writes.iter().enumerate() {
            if !writes_thing(w).contains(&Var::Item) && !creates_with(w, Var::Item) {
                continue;
            }
            let reads_again = w.value().is_some_and(|v| v.owners().contains(&Var::Item))
                || s.conditions
                    .iter()
                    .any(|(at, cond)| *at == i + 1 && cond.owners().contains(&Var::Item));
            if !optional_writes {
                refuse(
                    "REP252:plain-write-of-an-optional-thing",
                    "query_plan_write_unbound_target",
                );
            } else if reads_again {
                refuse(
                    "TQL0:read-in-an-optional-write",
                    "query_plan_write_unbound_target",
                );
            }
            break;
        }
    }
    // No case breaks two rules; one that did would need TypeDB's order
    // of reasons, which the oracle does not model.
    assert!(rules.len() <= 1, "{} breaks {rules:?}", c.name);
    let (label, code) = rules.pop()?;
    Some(Decision::Refuse { label, code })
}

/// The things a write changes, which an optional write needs present.
fn writes_thing(w: &Write) -> Vec<Var> {
    match *w {
        Write::Set(f, _) | Write::Clear(f) => vec![f.0],
        Write::Delete(v) => vec![v],
        Write::Link {
            relation, player, ..
        } => vec![relation, player],
        Write::Create { .. } => vec![],
    }
}
/// An insert or put with `v` as a player.
fn creates_with(w: &Write, v: Var) -> bool {
    matches!(w, Write::Create { players, .. } if players.iter().any(|p| p.1 == v))
}

/// The row slot of an optional column's thing that matched nothing.
const ABSENT: usize = usize::MAX;

/// A row's thing for each variable, and a value for each multi-valued
/// field it binds, one row per value, as TypeQL's `has` binds it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Slot {
    Thing(Var),
    Value(Field),
}
type Row = BTreeMap<Slot, usize>;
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
/// TypeDB's put matches a thing of its type (or a subtype, with
/// `subtypes`) that has its field value and its players, whatever other
/// players or values the thing has.
fn put_matches(old: &Model, new: &Model, subtypes: bool) -> bool {
    let typed = if subtypes {
        schema::is_a(ty(old), ty(new))
    } else {
        ty(old) == ty(new)
    };
    typed
        && match (old, new) {
            (Model::Note(a) | Model::NamedNote(_, a), Model::Note(b)) => a == b,
            (
                Model::Sale {
                    ticket,
                    buyer,
                    goods,
                },
                Model::Sale {
                    ticket: t,
                    buyer: b,
                    goods: g,
                },
            ) => ticket == t && buyer == b && g.iter().all(|k| goods.contains(k)),
            _ => false,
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
        // A lookup on price, which is no key, matches every item of 4.
        let pinned = if v.pin(c) == Pin::NonKey {
            Some(("price", 4))
        } else {
            let k = v.key_literal(c).or((v.pin(c) == Pin::Iid).then_some(1));
            k.map(|k| (v.key().1, k))
        };
        pinned
            .is_none_or(|(field, k)| numbers(m, field).contains(&k))
            .then_some(idx)
    })
}
fn values(db: &Db, c: &Case, row: &Row, f: Field) -> Vec<i64> {
    let idx = row
        .get(&Slot::Thing(f.0))
        .copied()
        .or_else(|| candidates(db, c, f.0).next());
    idx.and_then(|i| db.get(i)?.as_ref())
        .map(|m| numbers(m, f.1))
        .unwrap_or_default()
}
fn multi(f: Field) -> bool {
    schema::cardinality(f.0.ty(), f.1) == Some(Cardinality::Many)
}
/// The multi-valued fields `v` reads.
fn multi_reads(v: Value) -> Vec<Field> {
    v.input_fields()
        .unwrap_or_default()
        .into_iter()
        .filter(|&f| multi(f))
        .collect()
}
/// One row per value of each multi-valued field in `reads`, as TypeQL's
/// `has` binds it. A row without a value drops out, or keeps its place with
/// the value absent when the read is `optional` (a `try`).
fn bind_values(db: &Db, c: &Case, rows: Vec<Row>, reads: &[Field], optional: bool) -> Vec<Row> {
    let mut rows = rows;
    for &f in reads {
        rows = rows
            .into_iter()
            .flat_map(|r| {
                let found = values(db, c, &r, f);
                if found.is_empty() {
                    return if optional { vec![r] } else { vec![] };
                }
                found
                    .into_iter()
                    .map(|v| {
                        let mut r = r.clone();
                        r.insert(Slot::Value(f), usize::try_from(v).expect("a small tag"));
                        r
                    })
                    .collect()
            })
            .collect();
    }
    rows
}
fn scalar(db: &Db, c: &Case, row: &Row, v: Value) -> Option<i64> {
    let get = |f: Field| {
        if multi(f) {
            return row.get(&Slot::Value(f)).map(|v| *v as i64);
        }
        values(db, c, row, f).first().copied()
    };
    Some(match v {
        Value::Literal(n) => n,
        Value::Field(f) | Value::Kept(f, _) => get(f)?,
        Value::Add(f, n) => get(f)? + n,
        Value::Sum(a, b) => get(a)? + get(b)?,
        Value::Sub(a, b) => get(a)? - get(b)?,
        Value::Bonus(owner) => get(owner.field("stock"))? + 1,
    })
}
/// Write `val` as `f` of the thing at `thing`; `None` clears it.
fn store(db: &mut Db, thing: usize, f: Field, val: Option<i64>) {
    match (db[thing].as_mut().unwrap(), f.1) {
        (Model::Item { stock, .. } | Model::Buyer { stock, .. }, "stock") => *stock = val,
        (Model::Item { price, .. }, "price") => *price = val,
        (Model::Buyer { balance, .. }, "balance") => *balance = val.unwrap(),
        _ => unreachable!(),
    }
}
/// A reducer's output over `rows`; a value reducer over no value has none.
fn aggregate(db: &Db, c: &Case, rows: &[&Row], a: Aggregate) -> Option<i64> {
    let vals = |v| rows.iter().filter_map(move |r| scalar(db, c, r, v));
    match a {
        Aggregate::Count => Some(rows.len() as i64),
        Aggregate::Sum(v) => Some(vals(v).sum()),
        Aggregate::Min(v) => vals(v).min(),
        Aggregate::Max(v) => vals(v).max(),
    }
}
/// The fields the statement reads from `v`: a match binds each as a
/// value, which stays in the row after `v` is deleted.
fn read_fields(s: &Statement, v: Var) -> BTreeSet<&'static str> {
    let conditions = s.conditions.iter().flat_map(|(_, cond)| cond.fields());
    let values = s
        .writes
        .iter()
        .filter_map(Write::value)
        .chain(s.before.values())
        .flat_map(|v| v.input_fields().unwrap_or_default());
    conditions
        .chain(values)
        .filter(|f| f.0 == v)
        .map(|f| f.1)
        .collect()
}
/// Join the sources mentioned at `slot` that are not in scope, then keep
/// the rows the slot's conditions hold for, on the database as it is.
/// `reads` says the slot's match also binds a value read afresh there.
#[allow(clippy::too_many_arguments)]
fn join(
    c: &Case,
    s: &Statement,
    db: &Db,
    deleted: &BTreeMap<usize, Model>,
    slot: usize,
    reads: bool,
    scope: &mut BTreeSet<Var>,
    rows: &mut Vec<Row>,
) {
    let fresh: Vec<Var> = s
        .mentions
        .iter()
        .filter(|m| m.0 == slot && !matches!(m.1, Var::Created(..)) && !scope.contains(&m.1))
        .map(|m| m.1)
        .collect();
    let conditions = s.conditions.iter().any(|(at, _)| *at == slot);
    // TypeDB's rule: a `match` stage sees each distinct incoming row once
    // (measured on 3.16: three persons by two items, `delete $i;` and a
    // count is 6, with `match $q isa company;` after the delete 3; after
    // `select $p` the same). Rows are distinct on their things until a
    // delete drops one; what the statement read from the deleted thing
    // stays in the row as values.
    if slot > 0 && (!fresh.is_empty() || conditions || reads) {
        let mut seen = BTreeSet::new();
        rows.retain(|r| {
            let key: Vec<_> = r
                .iter()
                .map(|(&slot, &i)| match slot {
                    Slot::Thing(k) if !scope.contains(&k) => {
                        let m = deleted.get(&i).expect("a dropped thing is deleted");
                        let read = read_fields(s, k).into_iter().map(|f| numbers(m, f));
                        (slot, Err(read.collect::<Vec<_>>()))
                    }
                    _ => (slot, Ok(i)),
                })
                .collect();
            seen.insert(key)
        });
    }
    for v in fresh {
        scope.insert(v);
        *rows = std::mem::take(rows)
            .into_iter()
            .flat_map(|r| {
                candidates(db, c, v).map(move |i| {
                    let mut r = r.clone();
                    r.insert(Slot::Thing(v), i);
                    r
                })
            })
            .collect();
    }
    rows.retain(|r| {
        s.conditions
            .iter()
            .filter(|(at, _)| *at == slot)
            .all(|(_, cond)| {
                let val = |v| scalar(db, c, r, v);
                match *cond {
                    Condition::Is(owner, kind) => {
                        schema::is_a(ty(db[r[&Slot::Thing(owner)]].as_ref().unwrap()), kind)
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
                        let Some(Model::Sale { goods, .. }) = &db[r[&Slot::Thing(rel)]] else {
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
}
fn window<'a>(
    rows: &mut Vec<Row>,
    s: &Slice,
    optional: &BTreeSet<Var>,
    db: &Db,
    c: &Case,
    iid: &impl Fn(usize) -> &'a str,
) {
    if !s.sort.is_empty() {
        // A sort binds its keys with `has`: a row without one drops out.
        // A key on an optional column's thing is read in that column's
        // `try`: the row stays, and an absent key sorts first ascending.
        rows.retain(|r| {
            s.sort.iter().all(|&(v, _)| {
                v.owners().iter().any(|o| optional.contains(o)) || scalar(db, c, r, v).is_some()
            })
        });
        rows.sort_by(|a, b| {
            for &(v, desc) in &s.sort {
                let ord = scalar(db, c, a, v).cmp(&scalar(db, c, b, v));
                if ord != Ordering::Equal {
                    return if desc { ord.reverse() } else { ord };
                }
            }
            // Rows that tie on every term come in an order TypeDB picks.
            // The oracle takes their things' IIDs, the order the tie-break
            // step writes; a case whose answer depends on it writes that
            // step (`only_a_tie_broken_window_answers_by_iid`).
            let ids = |r: &Row| {
                r.iter()
                    .filter(|(k, _)| matches!(k, Slot::Thing(_)))
                    .filter(|(_, i)| db[**i].is_some())
                    .map(|(_, i)| iid(*i))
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
    let (mut states, mut any_row, mut lasts) = (vec![], false, Lasts::default());
    loop {
        let (o, any) = run(c, &s, &iid, &mut lasts);
        any_row |= any;
        if !states.contains(&o) {
            states.push(o);
        }
        if !lasts.advance() {
            break;
        }
    }
    if any_row {
        Decision::AnyRow(states)
    } else {
        Decision::Run(states)
    }
}

/// One run of the statement, with the rows each `set` writes last taken
/// from `lasts`; true where `first()` picks one of several rows.
fn run<'a>(
    c: &Case,
    s: &Statement,
    iid: &impl Fn(&Model) -> &'a str,
    lasts: &mut Lasts,
) -> (Observation, bool) {
    let initial = seed();
    // A thing keeps its IID when a write changes it; a created one has none
    // the caller knows.
    let iid = |i: usize| initial.get(i).map_or("", iid);
    let mut db: Db = initial.iter().cloned().map(Some).collect();
    let mut rows = vec![Row::new()];
    let mut scope = BTreeSet::new();
    let mut deleted = BTreeMap::new();
    join(c, s, &db, &deleted, 0, false, &mut scope, &mut rows);
    // A `select` keeps only the item: what it drops a later step matches
    // afresh. It removes no row; a `distinct` does, and so does a later
    // match (`join`). On 3.16 four gate rows of two items, `select $i;`
    // and an insert of a literal insert four notes; with `distinct;`
    // after the select, or with a match reading the price before the
    // insert, two.
    if matches!(c.selection, Selection::Select | Selection::SelectDistinct) {
        scope.retain(|v| *v == Var::Item);
        for r in &mut rows {
            r.retain(|slot, _| *slot == Slot::Thing(Var::Item));
        }
    }
    if matches!(c.selection, Selection::Distinct | Selection::SelectDistinct) {
        let mut seen = BTreeSet::new();
        rows.retain(|r| seen.insert(r.clone()));
    }
    // The sales' optional column: each sale with every item where it is
    // one of the sale's goods, or with none, as its `try` binds them.
    if matches!(c.selection, Selection::GoodsOfEachSale { .. }) {
        scope.insert(Var::Item);
        rows = rows
            .into_iter()
            .flat_map(|r| {
                let Some(Model::Sale { goods, .. }) = &db[r[&Slot::Thing(Var::Sales)]] else {
                    unreachable!()
                };
                let mut found: Vec<usize> = candidates(&db, c, Var::Item)
                    .filter(|&i| {
                        numbers(db[i].as_ref().unwrap(), "item-id")
                            .iter()
                            .any(|k| goods.contains(k))
                    })
                    .collect();
                if found.is_empty() {
                    found.push(ABSENT);
                }
                found.into_iter().map(move |i| {
                    let mut r = r.clone();
                    r.insert(Slot::Thing(Var::Item), i);
                    r
                })
            })
            .collect();
    }
    // A window between writes is the statement's `before` slice, placed
    // after its first write.
    let between = c.window == Window::Between;
    if !between {
        window(&mut rows, &s.before, &s.optional, &db, c, &iid);
    }
    // The database as each write's match read it.
    let mut matched: Vec<Db> = Vec::new();
    for (i, w) in s.writes.iter().enumerate() {
        // A value read afresh opens a match before the write; a literal
        // or a value bound earlier does not.
        let reads = w.value().is_some_and(|v| match v {
            Value::Kept(..) => false,
            v => v.input_fields().is_none_or(|f| !f.is_empty()),
        });
        join(c, s, &db, &deleted, i + 1, reads, &mut scope, &mut rows);
        matched.push(db.clone());
        // An optional write skips the rows where its thing is absent and
        // keeps them.
        let (skipped, written): (Vec<Row>, Vec<Row>) =
            std::mem::take(&mut rows).into_iter().partition(|r| {
                writes_thing(w)
                    .iter()
                    .any(|v| r.get(&Slot::Thing(*v)) == Some(&ABSENT))
            });
        rows = written;
        if let Some(v) = w.value() {
            rows = bind_values(&db, c, rows, &multi_reads(v), false);
        }
        // A write value read afresh is bound in the match before the
        // write, as TypeQL's `has`: it reads the database as the earlier
        // writes left it, and a row whose thing lacks the field is not a
        // row. The same `Value` used again is the binding it was first read
        // as, before the writes after it.
        let read = match w.value() {
            Some(Value::Kept(_, at)) => &matched[at],
            _ => &matched[i],
        };
        rows.retain(|r| w.value().is_none_or(|v| scalar(read, c, r, v).is_some()));
        // TypeDB writes a `set` once per row and keeps the last row's
        // value. The rows of one thing come in no fixed order, so where
        // they differ each value is possible.
        let mut last = BTreeMap::new();
        if let Write::Set(f, v) = w {
            let mut written = BTreeMap::<usize, BTreeSet<i64>>::new();
            for r in &rows {
                let val = scalar(read, c, r, *v).expect("bound write input");
                written.entry(r[&Slot::Thing(f.0)]).or_default().insert(val);
            }
            for (thing, vals) in written {
                let vals: Vec<_> = vals.into_iter().collect();
                let k = if vals.len() > 1 {
                    lasts.pick(vals.len())
                } else {
                    0
                };
                last.insert(thing, vals[k]);
            }
        }
        // A put finds what was there before its stage, not what the same
        // stage put for an earlier row (measured on 3.16: two rows putting
        // one note insert two).
        let staged = db.clone();
        for r in std::mem::take(&mut rows) {
            let val = w
                .value()
                .map(|v| scalar(read, c, &r, v).expect("bound write input"));
            match w {
                Write::Set(f, _) | Write::Clear(f) => {
                    let thing = r[&Slot::Thing(f.0)];
                    let val = last.get(&thing).copied().or(val);
                    store(&mut db, thing, *f, val);
                }
                Write::Create {
                    result,
                    field,
                    players,
                    put,
                    ..
                } => {
                    let n = val.unwrap();
                    let m = match field.1 {
                        "amount" => Model::Note(n),
                        "ticket" => {
                            // An optional player absent in the row is not
                            // attached.
                            let keys = |role| {
                                let v = players.iter().find(|(k, _)| *k == role).unwrap().1;
                                values(&db, c, &r, v.key())
                            };
                            Model::Sale {
                                ticket: n,
                                buyer: keys("buyer")[0],
                                goods: keys("goods"),
                            }
                        }
                        _ => unreachable!(),
                    };
                    // A put binds every thing it matches, one row each, and
                    // inserts only where it matches none.
                    let mut found: Vec<usize> = staged
                        .iter()
                        .enumerate()
                        .filter(|(_, old)| {
                            old.as_ref()
                                .is_some_and(|old| put.is_some_and(|sub| put_matches(old, &m, sub)))
                        })
                        .map(|(i, _)| i)
                        .collect();
                    if found.is_empty() {
                        db.push(Some(m));
                        found.push(db.len() - 1);
                    }
                    for idx in found {
                        let mut r = r.clone();
                        r.insert(Slot::Thing(*result), idx);
                        rows.push(r);
                    }
                    continue;
                }
                Write::Delete(v) => {
                    let idx = r[&Slot::Thing(*v)];
                    // A thing in two rows is deleted once.
                    if let Some(m) = db[idx].take() {
                        let id = numbers(&m, v.key().1)[0];
                        deleted.insert(idx, m);
                        for m in db.iter_mut().flatten() {
                            if let Model::Sale { goods, .. } = m {
                                goods.retain(|i| *i != id);
                            }
                        }
                    }
                }
                Write::Link {
                    relation,
                    player,
                    unlink,
                } => {
                    let k = values(&db, c, &r, player.key())[0];
                    let Some(Model::Sale { goods, .. }) = &mut db[r[&Slot::Thing(*relation)]]
                    else {
                        unreachable!()
                    };
                    if *unlink {
                        goods.retain(|n| *n != k);
                    } else if !goods.contains(&k) {
                        // Linking a player the relation already has adds nothing.
                        goods.push(k);
                        goods.sort();
                    }
                }
            }
            rows.push(r);
        }
        // A delete drops its thing: a later mention matches it afresh.
        match w {
            Write::Delete(v) => {
                scope.remove(v);
            }
            Write::Create { result, .. } => {
                scope.insert(*result);
            }
            _ => {}
        }
        rows.extend(skipped);
        if between && i == 0 {
            window(&mut rows, &s.before, &s.optional, &db, c, &iid);
        }
    }
    // A reduce stage grouped by a thing: one row per thing after it, and
    // only that thing in scope. Its output is written on the thing where
    // present; a write over an absent output is an optional write, which
    // skips the row's write and keeps the row.
    if let Some(g) = s.regroup {
        let reads: Vec<Field> = g.output.input().into_iter().flat_map(multi_reads).collect();
        rows = bind_values(&db, c, rows, &reads, true);
        let mut groups = BTreeMap::<usize, Vec<&Row>>::new();
        for r in &rows {
            groups.entry(r[&Slot::Thing(g.by)]).or_default().push(r);
        }
        let outputs: Vec<_> = groups
            .iter()
            .map(|(&i, rs)| (i, aggregate(&db, c, rs, g.output)))
            .collect();
        for &(i, n) in &outputs {
            if let (Some(f), Some(n)) = (g.write, n) {
                store(&mut db, i, f, Some(n));
            }
        }
        rows = outputs
            .iter()
            .map(|&(i, _)| Row::from([(Slot::Thing(g.by), i)]))
            .collect();
        scope.retain(|v| *v == g.by);
    }
    // Two sales with one ticket break its key: TypeDB fails the put.
    let mut tickets = BTreeSet::new();
    if db
        .iter()
        .flatten()
        .any(|m| matches!(m, Model::Sale { ticket, .. } if !tickets.insert(*ticket)))
    {
        let failed = Observation {
            state: initial,
            removed_from_seed: vec![],
            answer: Err("provider_operation_failed".into()),
            committed: false,
        };
        return (failed, false);
    }
    // The answer's match reads its values and sort keys afresh.
    let reads = s
        .answer
        .values()
        .into_iter()
        .chain(s.after.values())
        .any(|v| !matches!(v, Value::Kept(..)) && v.input_fields().is_none_or(|f| !f.is_empty()))
        || matches!(&s.answer, spec::Answer::Reduce(groups, _) if !groups.is_empty());
    let w = s.writes.len();
    join(c, s, &db, &deleted, w + 1, reads, &mut scope, &mut rows);
    for &v in &s.optional {
        rows = rows
            .into_iter()
            .flat_map(|r| {
                let found: Vec<_> = candidates(&db, c, v).collect();
                if found.is_empty() {
                    return vec![r];
                }
                found
                    .into_iter()
                    .map(|i| {
                        let mut r = r.clone();
                        r.insert(Slot::Thing(v), i);
                        r
                    })
                    .collect()
            })
            .collect();
    }
    window(&mut rows, &s.after, &s.optional, &db, c, &iid);
    join(c, s, &db, &deleted, w + 2, false, &mut scope, &mut rows);
    // The answer reads its values after the window, each in a `try`.
    let answer_reads: Vec<Field> = s
        .answer
        .values()
        .into_iter()
        .flat_map(multi_reads)
        .collect();
    rows = bind_values(&db, c, rows, &answer_reads, true);
    if c.end == End::One && rows.len() != 1 {
        let failed = Observation {
            state: initial,
            removed_from_seed: vec![],
            answer: Err("query_model_exactly_one".into()),
            committed: false,
        };
        return (failed, false);
    }
    let any_row = c.end == End::First && rows.len() > 1;
    // 14.2, 14.7 and 14.8: cells preserve the fixed rows. Only group keys select groups.
    // A value column read first by the answer reads what the writes stored.
    let answer = match &s.answer {
        spec::Answer::Count => Answer::Count(rows.len()),
        spec::Answer::Exists => Answer::Exists(!rows.is_empty()),
        spec::Answer::Columns(cols) => {
            let model = |r: &Row, v| {
                let i = *r
                    .get(&Slot::Thing(v))
                    .expect("an absent optional model has no oracle cell");
                (
                    deleted.get(&i).or(db[i].as_ref()).unwrap().clone(),
                    deleted.contains_key(&i),
                )
            };
            if cols
                .iter()
                .all(|c| matches!(c, Column::Model(_) | Column::Optional(_)))
            {
                let vars: Vec<Var> = cols
                    .iter()
                    .filter_map(|c| match c {
                        Column::Model(v) | Column::Optional(v) => Some(*v),
                        Column::Value(_) => None,
                    })
                    .collect();
                let mut result: Vec<_> = rows
                    .iter()
                    .map(|r| vars.iter().map(|&v| model(r, v)).collect())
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
                    key.extend(aggs.iter().map(|&a| {
                        // The same `Value` a write read is the binding it
                        // was read as, before the writes after it.
                        let read = match a.input() {
                            Some(Value::Kept(_, at)) => &matched[at],
                            _ => &db,
                        };
                        aggregate(read, c, &rs, a)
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
        spec::Answer::Grouped(by, a) => {
            let mut groups = BTreeMap::<usize, Vec<&Row>>::new();
            for r in &rows {
                groups.entry(r[&Slot::Thing(*by)]).or_default().push(r);
            }
            let mut result: Vec<_> = groups
                .into_iter()
                .map(|(i, rs)| {
                    let m = deleted.get(&i).or(db[i].as_ref()).unwrap().clone();
                    ((m, deleted.contains_key(&i)), aggregate(&db, c, &rs, *a))
                })
                .collect();
            result.sort();
            Answer::ModelValues(result)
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
    (o, any_row)
}
