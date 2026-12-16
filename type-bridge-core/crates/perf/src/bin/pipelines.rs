//! The major TypeBridge pipelines through the public Rust SDK, against a
//! live TypeDB, timed end to end and per stage.
//!
//! ```text
//! type-bridge-perf-pipelines --out FILE [--iterations N] [--warmup N]
//!     [--migration-iterations N] [--pipeline NAME]... [--work-dir DIR]
//! type-bridge-perf-pipelines --binding --out FILE [--iterations N] [--warmup N]
//! ```
//!
//! TypeDB comes from `TYPEDB_ADDRESS` (default `localhost:1729`) and
//! `TYPEDB_HTTP_PORT` (default `8000`); `TYPEDB_USERNAME` and
//! `TYPEDB_PASSWORD` are required, because the migration workspace names
//! them as `env:` credentials.
//!
//! Every pipeline gets a fresh database whose schema the in-process CLI
//! migration applies, then runs warmup plus measured iterations one at a
//! time. The pipelines fire typed step values (`type_bridge::step`) of the
//! purchase package's step layer. The report holds each measured iteration's wall time and the
//! exclusive time of every stage span inside it (see
//! `type_bridge_perf::stages`); `python -m perf.harness.pipeline` derives
//! the percentiles. Databases are deleted when their pipeline ends.
//!
//! `--binding` instead times the offline binding ops (`BINDING_OPS`) with
//! no TypeDB and writes a `type-bridge-perf-binding/v1` report, the Rust
//! baseline `python -m perf.harness.binding` subtracts from the bindings.

#[path = "../../../rust/tests/support/purchase_models.rs"]
mod purchase_models;
#[path = "../../../rust/tests/support/step_models.rs"]
mod step_models;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use purchase_models::Shop;
use serde_json::{Value as Json, json};
use step_models::{
    AccountFields, AccountInsert, Doctor, DoctorFields, DoctorInsert, ItemFields, ItemInsert,
    PurchaseInsert,
};
use type_bridge::step::{self, IntoPlan, RowStage, Rows, Selected, Write};
use type_bridge::{ConnectionOptions, Database};
use type_bridge_perf::stages::{self, StageTimes};

/// The report format `perf.harness.pipeline` reads.
const FORMAT: &str = "type-bridge-perf-pipelines/v1";
const BINDING_FORMAT: &str = "type-bridge-perf-binding/v1";
/// The offline `--binding` ops, in report order: the plan bytes of the
/// purchase and of the 1k-row insert, built from their values, and the
/// insert's plan bytes again from its statement value. None opens a
/// database: staging needs a connected one.
const BINDING_OPS: [&str; 3] = ["build_purchase", "build_rows_1k", "encode_rows_1k"];
/// Items seeded for the key, filter, update pipelines.
const SEEDED_ITEMS: i64 = 1_000;
/// Seeded items with stock at or above this match the filtered fetch.
const FILTER_STOCK: i64 = 900;
const BATCH_ROWS: usize = 1_000;
const MIXED_BATCH_ROWS: usize = 50;
const DOCTORS: usize = 10;

/// The pipelines, in run order, with the logical operations one
/// iteration performs (for throughput).
const PIPELINES: [(&str, usize); 8] = [
    ("insert_one", 1),
    ("fetch_by_key", 1),
    ("fetch_filtered", 1),
    ("update", 1),
    ("delete", 1),
    ("batch_given_rows_1k", BATCH_ROWS),
    ("staged_mixed", 1),
    ("migration_apply", 1),
];

#[derive(Debug)]
enum Failure {
    Usage(String),
    Sdk(type_bridge::Error),
    Migration(String),
    Answer(String),
    Io(std::io::Error),
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(message) => write!(formatter, "usage: {message}"),
            Self::Sdk(error) => write!(formatter, "sdk: {error}"),
            Self::Migration(message) => write!(formatter, "migration: {message}"),
            Self::Answer(message) => write!(formatter, "unexpected answer: {message}"),
            Self::Io(error) => write!(formatter, "io: {error}"),
        }
    }
}

impl From<type_bridge::Error> for Failure {
    fn from(error: type_bridge::Error) -> Self {
        Self::Sdk(error)
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

type Result<T, E = Failure> = std::result::Result<T, E>;

struct Config {
    out: PathBuf,
    work_dir: PathBuf,
    iterations: usize,
    warmup: usize,
    migration_iterations: usize,
    only: Vec<String>,
    binding: bool,
    address: String,
    http_port: u16,
    username: String,
    password: String,
}

impl Config {
    fn parse(mut arguments: impl Iterator<Item = String>) -> Result<Self> {
        let env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        let mut config = Self {
            out: PathBuf::new(),
            work_dir: std::env::temp_dir().join(format!("type-bridge-perf-{}", std::process::id())),
            iterations: 30,
            warmup: 5,
            migration_iterations: 5,
            only: Vec::new(),
            binding: false,
            address: env("TYPEDB_ADDRESS").unwrap_or_else(|| "localhost:1729".into()),
            http_port: env("TYPEDB_HTTP_PORT")
                .unwrap_or_else(|| "8000".into())
                .parse()
                .map_err(|_| Failure::Usage("TYPEDB_HTTP_PORT must be a port".into()))?,
            username: env("TYPEDB_USERNAME").unwrap_or_default(),
            password: env("TYPEDB_PASSWORD").unwrap_or_default(),
        };
        let count = |value: Option<String>, flag: &str| {
            value
                .and_then(|value| value.parse::<usize>().ok())
                .filter(|count| *count > 0)
                .ok_or_else(|| Failure::Usage(format!("{flag} takes a positive count")))
        };
        while let Some(flag) = arguments.next() {
            match flag.as_str() {
                "--out" => config.out = arguments.next().map(PathBuf::from).unwrap_or_default(),
                "--work-dir" => {
                    config.work_dir = arguments.next().map(PathBuf::from).unwrap_or_default();
                }
                "--iterations" => config.iterations = count(arguments.next(), &flag)?,
                "--warmup" => config.warmup = count(arguments.next(), &flag)?,
                "--binding" => config.binding = true,
                "--migration-iterations" => {
                    config.migration_iterations = count(arguments.next(), &flag)?;
                }
                "--pipeline" => {
                    let name = arguments.next().unwrap_or_default();
                    if !PIPELINES.iter().any(|(known, _)| *known == name) {
                        return Err(Failure::Usage(format!("unknown pipeline {name:?}")));
                    }
                    config.only.push(name);
                }
                other => return Err(Failure::Usage(format!("unknown argument {other:?}"))),
            }
        }
        if config.out.as_os_str().is_empty() {
            return Err(Failure::Usage("--out FILE is required".into()));
        }
        if !config.binding && (config.username.is_empty() || config.password.is_empty()) {
            return Err(Failure::Usage(
                "set TYPEDB_USERNAME and TYPEDB_PASSWORD for the TypeDB login".into(),
            ));
        }
        Ok(config)
    }

    fn selected(&self, name: &str) -> bool {
        self.only.is_empty() || self.only.iter().any(|only| only == name)
    }
}

/// One measured iteration: wall time and exclusive stage times.
struct Sample {
    total_ns: u64,
    stages: BTreeMap<&'static str, u64>,
}

fn nanos(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

/// A split-YAML workspace of the purchase schema with one migration, whose
/// environment is pointed at a new database for every apply.
struct Workspace {
    root: PathBuf,
}

impl Workspace {
    fn create(config: &Config) -> Result<Self> {
        let root = config.work_dir.join("workspace");
        if root.exists() {
            return Err(Failure::Usage(format!(
                "work directory {} already holds a workspace",
                root.display()
            )));
        }
        std::fs::create_dir_all(root.join("schema/fragments"))?;
        std::fs::write(
            root.join("schema/schema.yaml"),
            "format: typebridge.schema-set/v1\nsources: [fragments/*.yaml]\n",
        )?;
        std::fs::write(
            root.join("schema/fragments/purchase.yaml"),
            purchase_models::keyed_source(),
        )?;
        let workspace = Self { root };
        workspace.point_at(config, "unused")?;
        workspace.cli(&["migration", "make", "--name", "initial"])?;
        Ok(workspace)
    }

    fn manifest(&self) -> PathBuf {
        self.root.join("typebridge.yaml")
    }

    /// Write the manifest with its one environment naming `database`.
    fn point_at(&self, config: &Config, database: &str) -> Result<()> {
        let manifest = format!(
            "format: typebridge.workspace/v1
schema:
  root: schema/schema.yaml
  ownership: exclusive
  managed-scope: {scope}
compatibility:
  semantic-profile: {profile}
migrations:
  directory: migrations/v2
  app-label: perf
environments:
  perf:
    database: {database}
    uri: {address}
    http-port: '{port}'
    tls: 'false'
    migrate: 'true'
    credential:
      username: env:TYPEDB_USERNAME
      password: env:TYPEDB_PASSWORD
",
            scope = purchase_models::SCOPE,
            profile = purchase_models::PROFILE,
            address = config.address,
            port = config.http_port,
        );
        std::fs::write(self.manifest(), manifest)?;
        Ok(())
    }

    /// Run one CLI command in this process, so its spans are recorded.
    fn cli(&self, command: &[&str]) -> Result<()> {
        let manifest = self.manifest();
        let mut arguments = vec!["type-bridge", "--manifest"];
        arguments.push(
            manifest.to_str().ok_or_else(|| {
                Failure::Usage("the work directory path must be valid UTF-8".into())
            })?,
        );
        arguments.extend_from_slice(command);
        match type_bridge_cli::run_cli(arguments) {
            0 => Ok(()),
            code => Err(Failure::Migration(format!(
                "`type-bridge {}` exited with {code}",
                command.join(" ")
            ))),
        }
    }

    /// Create `database` with the purchase schema by applying the chain.
    fn apply(&self, config: &Config, database: &str) -> Result<()> {
        self.point_at(config, database)?;
        self.cli(&["migration", "apply", "--environment", "perf"])
    }
}

fn connect_options(config: &Config, database: &str) -> ConnectionOptions {
    ConnectionOptions::new(config.address.clone(), database.to_owned())
        .credentials(config.username.clone(), config.password.clone())
        .http_port(config.http_port)
}

/// Delete a managed database and its migration journal, if they exist:
/// only a connection bound to the package deletes the pair.
async fn drop_databases(config: &Config, database: &str) -> Result<()> {
    Database::connect(connect_options(config, database))
        .await?
        .with_schema(purchase_models::package())?
        .delete_database()
        .await?;
    Ok(())
}

/// One new item, counted.
fn insert_one(number: i64) -> step::Plan<u64, Write, Shop> {
    step_models::Item::insert()
        .item_id(format!("new-{number}"))
        .price(5_i64)
        .stock(number)
        .count()
}

/// Items `{prefix}{n}` with stock `n`: one statement over given rows,
/// answering the inserted items.
fn insert_rows(
    prefix: &str,
    numbers: impl Iterator<Item = i64>,
) -> step::Plan<Vec<step_models::Item>, Write, Shop> {
    step_models::Item::insert_many(numbers.map(|number| {
        step_models::Item::insert()
            .item_id(format!("{prefix}{number}"))
            .price(5_i64)
            .stock(number)
    }))
}

type Pair<A, B> = Selected<(A, B), step::Read, Shop>;

fn fetch_key(key: String) -> Pair<Option<i64>, Option<i64>> {
    let item = step_models::Item::where_(step_models::Item::ITEM_ID.eq(key));
    step::select((item.stock(), item.price()))
}

fn fetch_stocked() -> Pair<String, Option<i64>> {
    let item = step_models::Item::where_(step_models::Item::STOCK.ge(FILTER_STOCK));
    step::select((item.item_id(), item.stock()))
}

fn restock_key(key: String) -> step::Plan<u64, Write, Shop> {
    let item = step_models::Item::where_(step_models::Item::ITEM_ID.eq(key));
    item.set(step_models::Item::STOCK, item.stock() + 1).count()
}

fn delete_key(key: String) -> step::Plan<u64, Write, Shop> {
    step_models::Item::where_(step_models::Item::ITEM_ID.eq(key))
        .delete()
        .count()
}

/// The one-statement purchase of `I1` by `A1`, the binding ops' purchase.
fn buy(order: &str) -> Rows<step_models::Purchase, Write, Shop> {
    let item = step_models::Item::get("I1").where_(step_models::Item::STOCK.gt(0_i64));
    let buyer =
        step_models::Account::get("A1").where_(step_models::Account::BALANCE.ge(item.price()));
    step::plan((
        buyer.clone(),
        item.set(step_models::Item::STOCK, item.stock() - 1_i64),
        buyer.set(
            step_models::Account::BALANCE,
            buyer.balance() - item.price(),
        ),
        step_models::Purchase::insert()
            .order_id(order)
            .buyer(&buyer)
            .item(&item),
    ))
}

fn counted(count: u64) -> usize {
    usize::try_from(count).unwrap_or(usize::MAX)
}

fn expect(actual: usize, rows: usize) -> Result<()> {
    if actual == rows {
        Ok(())
    } else {
        Err(Failure::Answer(format!("{actual} rows, expected {rows}")))
    }
}

/// Rewrite every doctor's on-call value with itself, taking its lock.
fn touch() -> step::Plan<u64, Write, Shop> {
    let doctor = Doctor::all();
    doctor.set(Doctor::ON_CALL, doctor.on_call()).count()
}

/// Orders `{prefix}{n}` of `I1` by `A1`: one statement over given rows
/// with their players.
fn orders(prefix: &str, rows: usize) -> step::Plan<u64, Write, Shop> {
    step_models::Purchase::insert_many((0..rows).map(|number| {
        step_models::Purchase::insert()
            .order_id(format!("{prefix}{number}"))
            .buyer(&step_models::Account::get("A1"))
            .item(&step_models::Item::get("I1"))
    }))
    .count()
}

/// Seed what the pipeline's iterations read, change or delete.
async fn seed(name: &str, db: &Database<Shop>, iterations: usize) -> Result<()> {
    match name {
        "fetch_by_key" | "fetch_filtered" | "update" => {
            db.write(insert_rows("item-", 0..SEEDED_ITEMS)).await?;
        }
        "delete" => {
            let count = i64::try_from(iterations).unwrap_or(i64::MAX);
            db.write(insert_rows("doomed-", 0..count)).await?;
        }
        "staged_mixed" => {
            // One stocked item and one funded account, enough for every
            // purchase, and the on-call doctors the touch rewrites.
            let item = step_models::Item::insert()
                .item_id("I1")
                .price(1_i64)
                .stock(1_000_000_i64);
            db.write(item).await?;
            let account = step_models::Account::insert()
                .account_id("A1")
                .balance(1_000_000_000_i64);
            db.write(account).await?;
            let doctors = (0..DOCTORS)
                .map(|number| Doctor::insert().name(format!("D{number}")).on_call(true));
            db.write(Doctor::insert_many(doctors)).await?;
        }
        _ => {}
    }
    Ok(())
}

/// One iteration of a data pipeline: build its statements, fire them and
/// check the answers. Iteration numbers are unique within a pipeline.
async fn iteration(name: &str, db: &Database<Shop>, number: usize) -> Result<()> {
    let key = |prefix: &str| {
        let seeded = usize::try_from(SEEDED_ITEMS).unwrap_or(usize::MAX);
        format!("{prefix}{}", number % seeded)
    };
    let at = i64::try_from(number).unwrap_or(i64::MAX);
    match name {
        "insert_one" => expect(counted(db.write(insert_one(at)).await?), 1),
        "fetch_by_key" => expect(db.read(fetch_key(key("item-"))).await?.len(), 1),
        "fetch_filtered" => {
            let rows = usize::try_from(SEEDED_ITEMS - FILTER_STOCK).unwrap_or(0);
            expect(db.read(fetch_stocked()).await?.len(), rows)
        }
        "update" => expect(counted(db.write(restock_key(key("item-"))).await?), 1),
        "delete" => expect(
            counted(db.write(delete_key(format!("doomed-{number}"))).await?),
            1,
        ),
        "batch_given_rows_1k" => {
            let rows = i64::try_from(BATCH_ROWS).unwrap_or(i64::MAX);
            let written = db
                .write(insert_rows(&format!("batch-{number}-"), 0..rows).count())
                .await?;
            expect(counted(written), BATCH_ROWS)
        }
        "staged_mixed" => {
            let mut tx = db.write_transaction().await?;
            let bought = tx.stage(buy(&format!("O{number}")).count())?;
            let touched = tx.stage(touch())?;
            let batch = tx.stage(orders(&format!("B{number}-"), MIXED_BATCH_ROWS))?;
            tx.commit().await?;
            expect(counted(bought.result()?), 1)?;
            expect(counted(touched.result()?), DOCTORS)?;
            expect(counted(batch.result()?), MIXED_BATCH_ROWS)
        }
        other => Err(Failure::Usage(format!("{other} is not a data pipeline"))),
    }
}

fn database_name(pipeline: &str) -> String {
    format!("tb_perf_{}_{pipeline}", std::process::id())
}

/// Warmup plus measured iterations, one at a time.
struct Iterations<'a> {
    times: &'a StageTimes,
    warmup: usize,
    samples: Vec<Sample>,
}

impl<'a> Iterations<'a> {
    fn new(times: &'a StageTimes, warmup: usize) -> Self {
        Self {
            times,
            warmup,
            samples: Vec::new(),
        }
    }

    /// Start an iteration: drop stage time recorded by setup.
    fn begin(&self) -> Instant {
        self.times.take();
        Instant::now()
    }

    /// End iteration `number`; warmup iterations are not kept.
    fn end(&mut self, number: usize, started: Instant) {
        let total_ns = nanos(started);
        let stages = self.times.take();
        if number >= self.warmup {
            self.samples.push(Sample { total_ns, stages });
        }
    }
}

fn data_pipeline(
    name: &str,
    config: &Config,
    workspace: &Workspace,
    times: &StageTimes,
    runtime: &tokio::runtime::Runtime,
) -> Result<Vec<Sample>> {
    let database = database_name(name);
    let measured = async {
        let db = Database::connect(connect_options(config, &database))
            .await?
            .with_schema(purchase_models::package())?;
        seed(name, &db, config.warmup + config.iterations).await?;
        let mut iterations = Iterations::new(times, config.warmup);
        for number in 0..config.warmup + config.iterations {
            let started = iterations.begin();
            iteration(name, &db, number).await?;
            iterations.end(number, started);
        }
        Ok::<_, Failure>(iterations.samples)
    };
    // The CLI apply starts its own runtime, so it runs outside `block_on`;
    // the databases are dropped whatever failed.
    let result = workspace
        .apply(config, &database)
        .and_then(|()| runtime.block_on(measured));
    let dropped = runtime.block_on(drop_databases(config, &database));
    let samples = result?;
    dropped?;
    Ok(samples)
}

/// Apply the one-migration chain to a fresh database per iteration, after
/// one warmup apply.
fn migration_pipeline(
    config: &Config,
    workspace: &Workspace,
    times: &StageTimes,
    runtime: &tokio::runtime::Runtime,
) -> Result<Vec<Sample>> {
    let base = database_name("migration_apply");
    let mut created = Vec::new();
    let mut iterations = Iterations::new(times, 1);
    let mut applied = Ok(());
    for number in 0..1 + config.migration_iterations {
        let database = format!("{base}_{number}");
        if let Err(error) = workspace.point_at(config, &database) {
            applied = Err(error);
            break;
        }
        created.push(database);
        let started = iterations.begin();
        if let Err(error) = workspace.cli(&["migration", "apply", "--environment", "perf"]) {
            applied = Err(error);
            break;
        }
        iterations.end(number, started);
    }
    let mut dropped = Ok(());
    for database in &created {
        if let Err(error) = runtime.block_on(drop_databases(config, database)) {
            dropped = Err(error);
        }
    }
    applied?;
    dropped?;
    Ok(iterations.samples)
}

fn report(config: &Config, results: Vec<(&str, usize, Vec<Sample>)>) -> Json {
    let pipelines = results
        .into_iter()
        .map(|(name, operations, samples)| {
            let samples = samples
                .into_iter()
                .map(|sample| json!({"total_ns": sample.total_ns, "stages": sample.stages}))
                .collect::<Vec<_>>();
            json!({"name": name, "operations": operations, "samples": samples})
        })
        .collect::<Vec<_>>();
    json!({
        "format": FORMAT,
        "binding": "rust",
        "warmup": config.warmup,
        "pipelines": pipelines,
    })
}

fn run(config: &Config) -> Result<()> {
    let times = stages::install()
        .map_err(|error| Failure::Usage(format!("cannot install the stage layer: {error}")))?;
    let workspace = Workspace::create(config)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let mut results = Vec::new();
    for (name, operations) in PIPELINES {
        if !config.selected(name) {
            continue;
        }
        eprintln!("pipeline {name}");
        let samples = if name == "migration_apply" {
            migration_pipeline(config, &workspace, &times, &runtime)?
        } else {
            data_pipeline(name, config, &workspace, &times, &runtime)?
        };
        results.push((name, operations, samples));
    }
    write_report(&config.out, &report(config, results))
}

/// One offline op; `rows` is the prebuilt 1k-row statement `encode_rows_1k`
/// takes the plan bytes of.
fn binding_op(name: &str, rows: &step::Plan<Vec<step_models::Item>, Write, Shop>) -> Result<()> {
    let bytes = match name {
        "build_purchase" => buy("O0").plan_bytes()?,
        "build_rows_1k" => insert_rows("batch-", 0..BATCH_ROWS as i64).plan_bytes()?,
        _ => rows.plan_bytes()?,
    };
    drop(std::hint::black_box(bytes));
    Ok(())
}

/// Time the offline ops with the stage layer installed, as in the bindings'
/// `perf-stages` builds, so every SDK carries the same tracing cost.
fn binding(config: &Config) -> Result<()> {
    let _times = stages::install()
        .map_err(|error| Failure::Usage(format!("cannot install the stage layer: {error}")))?;
    let rows = insert_rows("batch-", 0..BATCH_ROWS as i64);
    let mut ops = Vec::new();
    for name in BINDING_OPS {
        let mut samples = Vec::with_capacity(config.iterations);
        for number in 0..config.warmup + config.iterations {
            let started = Instant::now();
            binding_op(name, &rows)?;
            let elapsed = nanos(started);
            if number >= config.warmup {
                samples.push(elapsed);
            }
        }
        ops.push(json!({"name": name, "samples_ns": samples}));
    }
    let report = json!({
        "format": BINDING_FORMAT,
        "binding": "rust",
        "warmup": config.warmup,
        "ops": ops,
    });
    write_report(&config.out, &report)
}

fn write_report(out: &Path, report: &Json) -> Result<()> {
    if let Some(parent) = out.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let mut text = serde_json::to_string_pretty(report)
        .map_err(|error| Failure::Answer(format!("cannot encode the report: {error}")))?;
    text.push('\n');
    std::fs::write(out, text)?;
    Ok(())
}

fn main() -> ExitCode {
    let outcome = Config::parse(std::env::args().skip(1)).and_then(|config| {
        if config.binding {
            binding(&config)
        } else {
            run(&config)
        }
    });
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
