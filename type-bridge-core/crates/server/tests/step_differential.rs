//! A black-box differential against "How often a write runs" (§13).
//! The offline build test covers N=3. STEP_DIFF_N bounds live syntax cost
//! (default 2). STEP_DIFF_REPORT selects
//! the JSONL file. TYPEDB_ADDRESS and TYPEDB_HTTP_PORT select one server.
#![cfg(all(feature = "typedb", feature = "axum-transport"))]
#[path = "step_differential/cases.rs"]
mod cases;
#[path = "step_differential/data.rs"]
mod data;
#[path = "step_differential/fixture.rs"]
mod fixture;
#[path = "step_differential/oracle.rs"]
mod oracle;
#[path = "step_differential/schema.rs"]
mod schema;
#[path = "step_differential/spec.rs"]
mod spec;
#[path = "support/staged_live.rs"]
mod staged_live;
#[path = "step_differential/statements.rs"]
mod statements;

use cases::Case;
use data::{Answer, Model, Observation};
use fixture::Snapshot;
use oracle::Decision;
use serde::Serialize;
use serde_json::{Value as Json, json};
use staged_live::{LivePolicy, Proxy};
use std::{collections::BTreeSet, io::Write, path::PathBuf, sync::Arc, time::Instant};
use type_bridge_orm::_registry::DescriptorRegistry;
use type_bridge_orm::session::database::Database;
use type_bridge_orm::session::staged::{PendingError, Transaction};
use type_bridge_orm::step_program::{StepError, StepOutcome, StepProgram};
use type_bridge_orm::step_rows::{RowModels, step_rows};
use type_bridge_orm::{
    InstalledRuntimeProjection, ProjectedQueryOrigin, QueryExecutionResourceLimits, TxType,
};

fn pending(e: PendingError) -> String {
    match e {
        PendingError::InvalidPlan(d) | PendingError::NotAllowedInKind(d) => {
            d.code().as_str().into()
        }
        _ => e.sdk_diagnostic().unwrap().code().as_str().into(),
    }
}
fn code(e: StepError) -> String {
    match e {
        StepError::Commit(e) => e.diagnostic().code().as_str().into(),
        StepError::Answer(e) => e.code().as_str().into(),
        StepError::Pending(e) => pending(e),
    }
}
async fn fire(
    db: &Database,
    p: Option<&Proxy>,
    program: &StepProgram,
) -> (bool, Result<StepOutcome, String>) {
    let limits = QueryExecutionResourceLimits::default();
    if let Some(p) = p {
        let router = p.router.clone();
        let mut tx = Transaction::over_proxy(
            p.declared.clone(),
            &p.advertisement.encode().unwrap(),
            Arc::new(move |body| {
                let r = router.clone();
                Box::pin(async move { Ok(staged_live::call(&r, "POST", "/v3/staged", body).await) })
            }),
            Default::default(),
        )
        .unwrap();
        p.commits.lock().unwrap().clear();
        let result = async {
            let staged = program.stage(&mut tx, limits).map_err(pending)?;
            tx.commit()
                .await
                .map_err(|e| e.diagnostic().code().as_str().to_owned())?;
            staged.outcome().map_err(code)
        }
        .await;
        let committed = p.commits.lock().unwrap().iter().any(|r| r.0);
        (committed, result)
    } else {
        let result = db.write_step(program, limits).await;
        (
            matches!(result, Ok(_) | Err(StepError::Answer(_))),
            result.map_err(code),
        )
    }
}
fn decode(
    rows: Json,
    before: &Snapshot,
    after: &Snapshot,
    result: &type_bridge_contract::query_steps::StepResult,
) -> Result<Answer, String> {
    use type_bridge_contract::query_steps::{ResultColumn, StepResult};
    let scalar_rows = match result {
        StepResult::Rows(columns) | StepResult::Optional(columns) | StepResult::One(columns) => {
            columns
                .iter()
                .all(|column| matches!(column, ResultColumn::Value { .. }))
        }
        StepResult::Values { groups, reducers } => *groups > 0 || reducers.len() > 1,
        _ => false,
    };
    let bad = || format!("unexpected answer {rows}");
    match rows["kind"].as_str() {
        Some("count") => Ok(Answer::Count(
            rows["value"].as_u64().ok_or_else(bad)? as usize
        )),
        Some("exists") => Ok(Answer::Exists(rows["value"].as_bool().ok_or_else(bad)?)),
        Some("rows") if scalar_rows => {
            let mut groups = vec![];
            for row in rows["rows"].as_array().ok_or_else(bad)? {
                let cells = row.as_array().ok_or_else(bad)?.iter().map(|cell| {
                    if cell.is_null() {
                        Ok(None)
                    } else {
                        cell.as_str()
                            .and_then(|n| n.parse().ok())
                            .map(Some)
                            .ok_or_else(bad)
                    }
                });
                groups.push(cells.collect::<Result<Vec<_>, _>>()?);
            }
            groups.sort();
            Ok(Answer::AggregateRows(groups))
        }
        Some("rows") if matches!(result, StepResult::Values { .. }) => {
            let values = rows["rows"].as_array().ok_or_else(bad)?;
            if values.len() != 1 || values[0].as_array().map(Vec::len) != Some(1) {
                return Err(bad());
            }
            Ok(Answer::Reduce(
                values[0][0]
                    .as_str()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(bad)?,
            ))
        }
        Some("rows") if matches!(result, StepResult::Rows(cols) if matches!(cols.as_slice(), [ResultColumn::Model{..}, ResultColumn::Value{..}])) =>
        {
            let mut result = vec![];
            for r in rows["rows"].as_array().ok_or_else(bad)? {
                let [m, v] = r.as_array().ok_or_else(bad)?.as_slice() else {
                    return Err(bad());
                };
                let (m, deleted, _) = fixture::model(m, before, after)?;
                result.push((
                    (m, deleted),
                    if v.is_null() {
                        None
                    } else {
                        Some(v.as_str().and_then(|n| n.parse().ok()).ok_or_else(bad)?)
                    },
                ));
            }
            result.sort();
            Ok(Answer::ModelValues(result))
        }
        Some("rows") => {
            let mut models = vec![];
            for row in rows["rows"].as_array().ok_or_else(bad)? {
                let mut tuple = vec![];
                for cell in row.as_array().ok_or_else(bad)? {
                    let (model, deleted, _) = fixture::model(cell, before, after)?;
                    tuple.push((model, deleted));
                }
                models.push(tuple);
            }
            // A thing in two rows is answered twice, as TypeDB answers it.
            models.sort();
            Ok(Answer::Models(models))
        }
        _ => Err(bad()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
enum Actual {
    Build(String),
    Live(Observation),
}

struct Runner<'a> {
    db: &'a Database,
    proxy: Proxy,
    installed: InstalledRuntimeProjection,
    registry: Arc<DescriptorRegistry>,
    before: Snapshot,
}
fn build(
    c: &Case,
    registry: &Arc<DescriptorRegistry>,
    item_iid: &str,
    buyer_iid: &str,
) -> Result<StepProgram, type_bridge_contract::diagnostic::Diagnostic> {
    let recorded = statements::statement(c, item_iid, buyer_iid).record()?;
    StepProgram::new(registry.clone(), recorded)
}

#[test]
fn build_decisions_match_the_oracle() {
    let (installed, _) = fixture::projection();
    let registry = installed.manager_registry().unwrap();
    let mut refusals = BTreeSet::new();
    let mut overlapping = BTreeSet::new();
    for case in cases::cases(3) {
        let built = build(
            &case,
            &registry,
            "0x1e00000000000000000001",
            "0x1e00000000000000000002",
        );
        let actual = built.as_ref().err().map(|d| d.code().as_str());
        match oracle::evaluate(&case, |_| "") {
            Decision::Refuse { points, code } => {
                if points.len() == 1 {
                    refusals.insert((*points.first().unwrap(), code));
                } else {
                    overlapping.extend(points.iter().map(|p| (*p, code)));
                }
                assert_eq!(actual, Some(code), "{} violates {points:?}", case.name);
            }
            Decision::OverlappingRules(rules) => {
                assert!(
                    rules.iter().any(|&(_, code)| Some(code) == actual),
                    "{}: {actual:?}",
                    case.name
                );
                overlapping.extend(rules);
            }
            Decision::Run(states) | Decision::AnyRow(states) => {
                assert_eq!(actual, None, "{}", case.name);
                // Where TypeDB's row order decides the outcome, the
                // library says so.
                let lints = built.as_ref().unwrap().lints();
                assert!(
                    states.len() == 1
                        || lints.iter().any(|l| l.code().as_str() == "lint_set_values"),
                    "{} writes one of {} states without lint_set_values",
                    case.name,
                    states.len()
                );
            }
        }
    }
    assert!(
        overlapping.is_subset(&refusals),
        "each overlapping rule needs an exact witness"
    );
    assert_eq!(
        refusals
            .iter()
            .map(|(_, code)| *code)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "query_plan_fetch_delete_prefix",
            "query_plan_fetch_not_last",
            "query_plan_step_get_non_key",
            "query_plan_undeclared_owns",
        ])
    );
}

#[test]
fn a_tie_broken_window_follows_iid_order_even_when_item_keys_run_backwards() {
    let case = cases::cases(0)
        .into_iter()
        .find(|c| c.end == cases::End::ItemId)
        .unwrap();
    for (iids, first) in [(["b", "a"], 2), (["a", "b"], 1)] {
        let Decision::Run(want) = oracle::evaluate(&case, |m| match m {
            Model::Item { id: 1, .. } => iids[0],
            Model::Item { id: 2, .. } => iids[1],
            _ => "z",
        }) else {
            panic!("the tied value selection builds");
        };
        assert_eq!(
            want[0].answer,
            Ok(Answer::AggregateRows(vec![vec![Some(first)]]))
        );
    }
}

/// TypeDB cuts rows that tie on every sort term in an order of its own,
/// and the oracle takes their IIDs'. A case whose answer changes when the
/// IIDs run the other way means one order, so it writes the tie-break
/// step, which orders the tied rows by IID too.
#[test]
fn only_a_tie_broken_window_answers_by_iid() {
    let seed = data::seed();
    let iids = |backwards: bool| -> Vec<String> {
        (0..seed.len())
            .map(|i| format!("{:02}", if backwards { 99 - i } else { i }))
            .collect()
    };
    let (forwards, backwards) = (iids(false), iids(true));
    let answer = |case: &Case, iids: &[String]| {
        let decision = oracle::evaluate(case, |m| {
            seed.iter()
                .position(|s| s == m)
                .map_or("", |i| iids[i].as_str())
        });
        serde_json::to_string(&decision).unwrap()
    };
    let mut by_iid = vec![];
    for case in cases::cases(3) {
        if answer(&case, &forwards) != answer(&case, &backwards) {
            let s = case.describe();
            assert!(
                s.before.tie_break || s.after.tie_break,
                "{} answers by TypeDB's order of tied rows",
                case.name
            );
            by_iid.push(case.name);
        }
    }
    // The most expensive item, of two at one price, and the items cheapest
    // by a function after a write gave all three one value.
    assert_eq!(
        by_iid,
        [
            "tie-model",
            "tie-value",
            "tie-reduce",
            "tie-write",
            "writing-function/[Set(Literal)]/All/None/None/BonusOrder"
        ]
    );
}

impl Actual {
    fn agrees_with(&self, expected: &Decision) -> bool {
        match (self, expected) {
            (Self::Build(actual), Decision::Refuse { code, .. }) => actual == code,
            (Self::Live(observed), Decision::Run(states) | Decision::AnyRow(states)) => {
                states.contains(observed)
            }
            _ => false,
        }
    }
}

impl Runner<'_> {
    fn expected(&self, c: &Case) -> Decision {
        oracle::evaluate(c, |m| {
            self.before
                .0
                .iter()
                .find(|(_, x)| *x == m)
                .map_or("", |(id, _)| id.as_str())
        })
    }

    async fn run(&mut self, c: &Case, proxy: bool, expected: &mut Decision) -> Actual {
        let a = self.before.iid(|m| matches!(m, Model::Item { id: 1, .. }));
        let b = self.before.iid(|m| matches!(m, Model::Buyer { id: 1, .. }));
        let program = match build(c, &self.registry, a, b) {
            Ok(p) => p,
            Err(d) => return Actual::Build(d.code().as_str().into()),
        };
        let (committed, result) = fire(self.db, proxy.then_some(&self.proxy), &program).await;
        let after = fixture::snapshot(self.db).await;
        let answer = result.and_then(|outcome| {
            let rows = step_rows(
                &program,
                &outcome,
                Some(RowModels {
                    installed: &self.installed,
                    registry: &self.registry,
                    origin: if proxy {
                        ProjectedQueryOrigin::remote_unbound()
                    } else {
                        ProjectedQueryOrigin::for_database(self.db)
                    },
                }),
            )
            .map_err(|e| e.code().as_str().to_owned())?;
            if let Decision::AnyRow(states) = expected {
                let deleting = c.ops.last() == Some(&cases::Op::Delete);
                let inserting = matches!(c.ops.last(), Some(cases::Op::Insert(_)));
                let eligible = if deleting { &self.before } else { &after };
                // Each route gets fresh provider IIDs: the reply's IID names
                // the row TypeDB chose, which must be one of the oracle's.
                let model = rows["rows"][0][0][1]
                    .as_str()
                    .filter(|iid| !(inserting && self.before.0.contains_key(*iid)))
                    .and_then(|iid| eligible.0.get(iid));
                states.retain_mut(|want| {
                    let Ok(Answer::Models(candidates)) = &mut want.answer else { unreachable!() };
                    let chosen = model.and_then(|model| {
                        candidates.iter().find(|row| {
                            let (answer, _) = &row[0];
                            if deleting {
                                matches!((answer, model), (Model::Item {id:a,..}, Model::Item {id:b,..}) if a==b)
                            } else { answer == model }
                        })
                    });
                    let Some(chosen) = chosen.cloned() else { return false };
                    *candidates = vec![chosen];
                    true
                });
                if states.is_empty() {
                    return Err("first() answered a row the oracle does not".to_owned());
                }
            }
            decode(rows, &self.before, &after, program.result())
        });
        let state = after.state();
        let mut removed_from_seed: Vec<_> = self
            .before
            .0
            .iter()
            .filter(|(iid, _)| !after.0.contains_key(*iid))
            .map(|(_, model)| model.clone())
            .collect();
        removed_from_seed.sort();
        // Verify the seed by an independent read whenever it is restored.
        if after.0 != self.before.0 {
            fixture::reset(self.db).await;
            self.before = fixture::snapshot(self.db).await;
            assert_eq!(self.before.state(), data::seed());
        }
        Actual::Live(Observation {
            state,
            removed_from_seed,
            answer,
            committed,
        })
    }
}

async fn enumerate(db: &Database, name: &str) -> (usize, usize) {
    let began = Instant::now();
    db.execute_raw(&schema::definitions().1, TxType::Schema)
        .await
        .unwrap();
    fixture::reset(db).await;
    let before = fixture::snapshot(db).await;
    assert_eq!(before.state(), data::seed());
    let (installed, declared) = fixture::projection();
    let registry = installed.manager_registry().unwrap();
    let proxy = staged_live::proxy_with(
        name,
        LivePolicy {
            vouch: true,
            ..Default::default()
        },
        false,
        declared,
        "typebridge-projection-plan-authority",
    )
    .await;
    let mut runner = Runner {
        db,
        proxy,
        installed,
        registry,
        before,
    };
    let n = std::env::var("STEP_DIFF_N").map_or(2, |n| {
        n.parse().expect("STEP_DIFF_N is a nonnegative integer")
    });
    let path = std::env::var_os("STEP_DIFF_REPORT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("step-differential.jsonl"));
    let mut report = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
    let mut names = BTreeSet::new();
    let (mut disagreements, mut refused, mut overlaps, mut built, mut route_differences) =
        (0, 0, 0, 0, 0);
    let version = db.server_version().unwrap().to_string();
    for c in cases::cases(n) {
        assert!(names.insert(c.name.clone()));
        let mut expected_direct = runner.expected(&c);
        let direct = runner.run(&c, false, &mut expected_direct).await;
        let mut expected_proxy = runner.expected(&c);
        let proxy = runner.run(&c, true, &mut expected_proxy).await;
        let differs = match expected_direct {
            // Both routes must refuse. There is no specified diagnostic to score.
            Decision::OverlappingRules(_) => {
                assert!(
                    matches!(direct, Actual::Build(_)) && matches!(proxy, Actual::Build(_)),
                    "{}",
                    c.name
                );
                overlaps += 1;
                None
            }
            _ => Some(!direct.agrees_with(&expected_direct) || !proxy.agrees_with(&expected_proxy)),
        };
        refused += usize::from(matches!(
            expected_direct,
            Decision::Refuse { .. } | Decision::OverlappingRules(_)
        ));
        built += usize::from(matches!(direct, Actual::Live(_)));
        // Each route has its own IIDs, so a row TypeDB or the IIDs choose,
        // or the last row of a `set`, may differ between them.
        let chosen = matches!(&expected_direct, Decision::AnyRow(_))
            || matches!(&expected_direct, Decision::Run(states) if states.len() > 1)
            || c.describe().before.tie_break
            || c.describe().after.tie_break;
        disagreements += usize::from(differs == Some(true));
        route_differences += usize::from(direct != proxy && (!chosen || differs == Some(true)));
        let row = json!({
            "statement":c.name, "syntax":c, "server":version, "n":n,
            "expected":expected_direct, "expected_proxy":expected_proxy, "direct":direct, "proxy":proxy,
            "disagreement":differs
        });
        writeln!(report, "{row}").unwrap();
    }
    report.flush().unwrap();
    eprintln!(
        "server={version} N={n} statements={} oracle_refused={refused} overlapping_rules={overlaps} built_and_run={built} build_refused={} disagreements={disagreements} route_differences={route_differences} elapsed={:.3}s report={}",
        names.len(),
        names.len() - built,
        began.elapsed().as_secs_f64(),
        path.display()
    );
    (disagreements, route_differences)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a live TypeDB"]
async fn step_differential() {
    use futures::FutureExt;
    let name = staged_live::database_name("diff");
    let db = staged_live::connect(&name).await;
    db.create_database().await.unwrap();
    let result = std::panic::AssertUnwindSafe(enumerate(&db, &name))
        .catch_unwind()
        .await;
    staged_live::drop_database(db).await;
    match result {
        Ok(counts) => assert_eq!(counts, (0, 0), "oracle or route disagreements (see JSONL)"),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}
