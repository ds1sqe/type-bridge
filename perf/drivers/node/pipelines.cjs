#!/usr/bin/env node
/**
 * The major TypeBridge pipelines through the Node SDK, against a live TypeDB.
 *
 *   node perf/drivers/node/pipelines.cjs --out FILE --workspace DIR
 *       [--iterations N] [--warmup N] [--pipeline NAME]... [--binding]
 *
 * The same data pipelines and seeds as the Rust driver
 * (type-bridge-core/crates/perf/src/bin/pipelines.rs), written as the
 * `type-bridge-perf-pipelines/v1` report. `migration_apply` is a CLI
 * operation with no Node SDK entry, so only the Rust report has it.
 *
 * The pipelines fire step values of the workspace's generated TypeScript
 * package (compiled by `perf.drivers.build`) through its `connect`, the
 * same statements as the Rust, Python and C drivers.
 *
 * The package is the built `@type-bridge/node` at TYPE_BRIDGE_NODE_PACKAGE_ROOT;
 * its native module (TYPE_BRIDGE_NODE_NATIVE_PATH) must be built with
 * `--features perf-stages`, which adds the private `_perfStages()` recorder.
 * `--workspace` is a purchase workspace that `perf.drivers.workspace` set
 * up: this driver runs its `apply` and `drop` commands through
 * TB_PERF_SETUP, a command line that takes `apply|drop DATABASE`.
 * TypeDB comes from TYPEDB_ADDRESS, TYPEDB_HTTP_PORT, TYPEDB_USERNAME and
 * TYPEDB_PASSWORD.
 *
 * `--binding` instead times the offline ops of perf/harness/binding.py with
 * no TypeDB, on the same package's step values, and writes a
 * `type-bridge-perf-binding/v1` report.
 */

"use strict";

const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const { pathToFileURL } = require("node:url");

const FORMAT = "type-bridge-perf-pipelines/v1";
const BINDING_FORMAT = "type-bridge-perf-binding/v1";
const SEEDED_ITEMS = 1000;
const FILTER_STOCK = 900;
const BATCH_ROWS = 1000;
const MIXED_BATCH_ROWS = 50;
const DOCTORS = 10;
const PIPELINES = [
  ["insert_one", 1],
  ["fetch_by_key", 1],
  ["fetch_filtered", 1],
  ["update", 1],
  ["delete", 1],
  ["batch_given_rows_1k", BATCH_ROWS],
  ["staged_mixed", 1],
];
// The offline `--binding` ops, in report order (perf/harness/binding.py).
const BINDING_OPS = ["build_purchase", "build_rows_1k", "encode_rows_1k"];

const packageRoot = process.env.TYPE_BRIDGE_NODE_PACKAGE_ROOT;
if (!packageRoot) {
  throw new Error("set TYPE_BRIDGE_NODE_PACKAGE_ROOT to the built @type-bridge/node package");
}
const native = require(process.env.TYPE_BRIDGE_NODE_NATIVE_PATH);
if (typeof native._perfStages !== "function") {
  throw new Error("the native module has no _perfStages(); build it with --features perf-stages");
}

// -------------------------------------------------------------- statements
// Step values of the generated package `m`, which `main` loads.

function insertOne(m, number) {
  return m.Item.insert({ itemId: `new-${number}`, price: 5n, stock: BigInt(number) }).count();
}

/** Items `{prefix}{n}` with stock `n`: one statement over given rows, answering the items. */
function insertRows(m, prefix, rows) {
  return m.Item.insert(Array.from({ length: rows }, (_, number) => (
    { itemId: `${prefix}${number}`, stock: BigInt(number), price: 5n })));
}

function fetchKey(m, key) {
  const item = m.Item.where(m.Item.itemId.eq(key));
  return m.select(item.stock, item.price);
}

function fetchStocked(m) {
  const item = m.Item.where(m.Item.stock.ge(BigInt(FILTER_STOCK)));
  return m.select(item.itemId, item.stock);
}

function restockKey(m, key) {
  const item = m.Item.where(m.Item.itemId.eq(key));
  return item.set({ stock: item.stock.add(1n) }).count();
}

function deleteKey(m, key) {
  return m.Item.where(m.Item.itemId.eq(key)).delete().count();
}

/** The one-statement purchase of I1 by A1, the binding ops' purchase. */
function buy(m, order) {
  const item = m.Item.get("I1").where(m.Item.stock.gt(0n));
  const buyer = m.Account.get("A1").where(m.Account.balance.ge(item.price));
  return m.plan(
    buyer,
    item.set({ stock: item.stock.sub(1n) }),
    buyer.set({ balance: buyer.balance.sub(item.price) }),
    m.Purchase.insert({ orderId: order, buyer, item }),
  );
}

/** Rewrite every doctor's on-call value with itself, taking its lock. */
function touch(m) {
  const doctor = m.Doctor.all();
  return doctor.set({ onCall: doctor.onCall }).count();
}

/** Orders `{prefix}{n}` of I1 by A1: one statement over given rows with their players. */
function orders(m, prefix, rows) {
  return m.Purchase.insert(Array.from({ length: rows }, (_, number) => (
    { orderId: `${prefix}${number}`, buyer: m.Account.get("A1"), item: m.Item.get("I1") }))).count();
}

// ------------------------------------------------------------ iterations

function expect(answer, rows) {
  let actual;
  if (typeof answer === "bigint") actual = Number(answer);
  else if (Array.isArray(answer)) actual = answer.length;
  else throw new Error(`unexpected answer ${JSON.stringify(answer)}`);
  if (actual !== rows) throw new Error(`${actual} rows, expected ${rows}`);
}

async function seed(name, db, m, iterations) {
  if (["fetch_by_key", "fetch_filtered", "update"].includes(name)) {
    await db.write(insertRows(m, "item-", SEEDED_ITEMS));
  } else if (name === "delete") {
    await db.write(insertRows(m, "doomed-", iterations));
  } else if (name === "staged_mixed") {
    // One stocked item and one funded account, enough for every purchase,
    // and the on-call doctors the touch rewrites.
    await db.write(m.Item.insert({ itemId: "I1", price: 1n, stock: 1000000n }));
    await db.write(m.Account.insert({ accountId: "A1", balance: 1000000000n }));
    await db.write(m.Doctor.insert(Array.from({ length: DOCTORS }, (_, number) => (
      { name_: `D${number}`, onCall: true }))));
  }
}

async function iteration(name, db, m, number) {
  const key = `item-${number % SEEDED_ITEMS}`;
  switch (name) {
    case "insert_one":
      return expect(await db.write(insertOne(m, number)), 1);
    case "fetch_by_key":
      return expect(await db.read(fetchKey(m, key)), 1);
    case "fetch_filtered":
      return expect(await db.read(fetchStocked(m)), SEEDED_ITEMS - FILTER_STOCK);
    case "update":
      return expect(await db.write(restockKey(m, key)), 1);
    case "delete":
      return expect(await db.write(deleteKey(m, `doomed-${number}`)), 1);
    case "batch_given_rows_1k":
      return expect(await db.write(insertRows(m, `batch-${number}-`, BATCH_ROWS).count()), BATCH_ROWS);
    case "staged_mixed": {
      const [bought, touched, batch] = await db.write((tx) => [
        tx.stage(buy(m, `O${number}`).count()),
        tx.stage(touch(m)),
        tx.stage(orders(m, `B${number}-`, MIXED_BATCH_ROWS)),
      ]);
      expect(bought, 1);
      expect(touched, DOCTORS);
      return expect(batch, MIXED_BATCH_ROWS);
    }
    default:
      throw new Error(`${name} is not a step data pipeline`);
  }
}

// ---------------------------------------------------------------- driver

function parse(argv) {
  const config = { iterations: 30, warmup: 5, only: [], binding: false };
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    if (flag === "--binding") {
      config.binding = true;
      continue;
    }
    const value = argv[++index];
    if (flag === "--out") config.out = value;
    else if (flag === "--workspace") config.workspace = value;
    else if (flag === "--iterations") config.iterations = Number(value);
    else if (flag === "--warmup") config.warmup = Number(value);
    else if (flag === "--pipeline") {
      if (!PIPELINES.some(([known]) => known === value)) throw new Error(`unknown pipeline ${value}`);
      config.only.push(value);
    } else throw new Error(`unknown argument ${flag}`);
  }
  if (!config.out || !config.workspace) throw new Error("--out FILE and --workspace DIR are required");
  for (const count of [config.iterations, config.warmup]) {
    if (!Number.isInteger(count) || count < 1) throw new Error("counts must be positive integers");
  }
  for (const name of ["TYPEDB_USERNAME", "TYPEDB_PASSWORD", "TB_PERF_SETUP"]) {
    if (!config.binding && !process.env[name]) throw new Error(`set ${name}`);
  }
  return config;
}

/** Run the harness's workspace setup command: `apply|drop DATABASE`. */
function setup(action, database) {
  const [command, ...prefix] = JSON.parse(process.env.TB_PERF_SETUP);
  execFileSync(command, [...prefix, action, database], { stdio: ["ignore", "ignore", "inherit"] });
}

function connectSteps(m, database) {
  const address = process.env.TYPEDB_ADDRESS ?? "localhost:1729";
  return m.connect(new m.DirectConnectionPolicy(address, database, login()));
}

function login() {
  return {
    username: process.env.TYPEDB_USERNAME,
    password: process.env.TYPEDB_PASSWORD,
    httpPort: Number(process.env.TYPEDB_HTTP_PORT ?? "8000"),
  };
}

function nanos(started) {
  return Number(process.hrtime.bigint() - started);
}

async function measure(config, run) {
  const samples = [];
  for (let number = 0; number < config.warmup + config.iterations; number += 1) {
    native._perfStages();
    const started = process.hrtime.bigint();
    await run(number);
    const total = nanos(started);
    const stages = native._perfStages();
    if (number >= config.warmup) {
      const sorted = Object.fromEntries(Object.entries(stages).sort(([a], [b]) => a.localeCompare(b)));
      samples.push({ total_ns: total, stages: sorted });
    }
  }
  return samples;
}

async function runPipeline(name, config, m) {
  const database = `tb_perf_node_${process.pid}_${name}`;
  try {
    setup("apply", database);
    const db = connectSteps(m, database);
    try {
      await seed(name, db, m, config.warmup + config.iterations);
      return await measure(config, (number) => iteration(name, db, m, number));
    } finally {
      db.close();
    }
  } finally {
    setup("drop", database);
  }
}

/**
 * Time the offline ops: no database opens, since staging needs a connected
 * one. Each takes a step statement's plan bytes from the workspace's
 * generated TypeScript package: the purchase and the 1k-row insert built
 * from their values, and the same insert's plan bytes again from its
 * statement value, which keeps its built program.
 */
function binding(config, m) {
  const rows = insertRows(m, "batch-", BATCH_ROWS);
  const calls = {
    build_purchase: () => buy(m, "O0").planBytes(),
    build_rows_1k: () => insertRows(m, "batch-", BATCH_ROWS).planBytes(),
    encode_rows_1k: () => rows.planBytes(),
  };
  const ops = BINDING_OPS.map((name) => {
    const samples = [];
    for (let number = 0; number < config.warmup + config.iterations; number += 1) {
      const started = process.hrtime.bigint();
      calls[name]();
      const elapsed = nanos(started);
      if (number >= config.warmup) samples.push(elapsed);
    }
    return { name, samples_ns: samples };
  });
  return { format: BINDING_FORMAT, binding: "node", warmup: config.warmup, ops };
}
function write(out, report) {
  fs.mkdirSync(path.dirname(path.resolve(out)), { recursive: true });
  fs.writeFileSync(out, `${JSON.stringify(report, null, 2)}\n`);
}
/** The workspace's generated TypeScript package, compiled by `perf.drivers.build`. */
function load(workspace) {
  const entry = path.join(workspace, "generated/typescript/dist/index.js");
  return import(pathToFileURL(entry).href);
}

async function main() {
  const config = parse(process.argv.slice(2));
  const m = await load(config.workspace);
  if (config.binding) return write(config.out, binding(config, m));
  const pipelines = [];
  for (const [name, operations] of PIPELINES) {
    if (config.only.length && !config.only.includes(name)) continue;
    process.stderr.write(`pipeline ${name}\n`);
    pipelines.push({ name, operations, samples: await runPipeline(name, config, m) });
  }
  write(config.out, { format: FORMAT, binding: "node", warmup: config.warmup, pipelines });
}

main().catch((error) => {
  process.stderr.write(`error: ${error.stack ?? error}\n`);
  process.exit(1);
});
