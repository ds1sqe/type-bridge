// One persistent Node client. The Python scaling worker owns raw replay,
// database lifecycle and the budget; IPC stays outside the timed manager call.
import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";
import { createRequire } from "node:module";
import { pathToFileURL } from "node:url";
import { Worker, isMainThread, parentPort, workerData } from "node:worker_threads";

const config = workerData?.config ?? JSON.parse(fs.readFileSync(process.argv[2], "utf8"));
const require = createRequire(path.join(config.nodeModels, "package.json"));
const mod = require("@type-bridge/node");
// 3.0 keeps the manager surface behind the generated package's legacy entry.
const legacyEntry = path.join(config.nodeModels, "dist/legacy.js");
const m = await import(pathToFileURL(fs.existsSync(legacyEntry) ? legacyEntry : path.join(config.nodeModels, "dist/index.js")).href);
const Database = mod.Database ?? mod.RustDatabase;
const db = Database.connect(config.address, config.database, { httpPort: config.http_port });
const connection = config.mode === "proxy" ? await m.connectProxy(`http://127.0.0.1:${config.proxy_port}`) : db;
const model = config.axis === "roles" ? m.Bundle : config.axis === "nesting" ? m[`Edge${config.size}`] : m.Item;
const manager = model.manager(connection);
const { op, size, stored, width } = config;
const players = config.axis === "roles" ? m.Item.manager(connection).filter({ stock__lt: m.Stock.create(BigInt(size)) }).all() : [];
const item = (key, stock = 0, price = 5) => {
  const values = { itemId: m.ItemId.create(key), stock: m.Stock.create(BigInt(stock)), price: m.Price.create(BigInt(price)) };
  for (let n = 0; n < width - 3; n++) values[`extra${n}`] = m[`Extra${n}`].create(BigInt(n));
  if (config.axis === "values") values.tag = Array.from({ length: size }, (_, n) => m.Tag.create(BigInt(n)));
  if (config.axis === "roles") values.member = players;
  return model.create(values);
};
let call;
let rows;
let iid;
const send = (value) => process.stdout.write(`${JSON.stringify(value)}\n`);
const expect = (value, wanted) => { if (value !== wanted) throw new Error(`expected ${wanted}, got ${value}`); };
const normalize = (row, nestedModels) => {
  const value = { key: row.itemId.value, iid: String(row.iid), stock: Number(row.stock.value), price: Number(row.price.value) };
  if (config.axis === "polymorphism") {
    const kinds = Array.from({ length: size }, (_, n) => n).filter(n => row.__typebridgeModel === m[`Variant${n}`].typeKey);
    if (kinds.length !== 1) throw new Error("polymorphic read lost its concrete generated model token");
    value.kind = `variant-${kinds[0]}`;
  }
  for (let n = 0; n < width - 3; n++) value[`extra_${n}`] = Number(row[`extra${n}`].value);
  if (config.axis === "values") value.tags = row.tag.map(tag => Number(tag.value)).sort((a, b) => JSON.stringify(a) < JSON.stringify(b) ? -1 : 1);
  if (config.axis === "roles") value.members = row.member.map(player => ({ key: player.itemId.value, iid: String(player.iid), stock: Number(player.stock.value), price: Number(player.price.value) })).sort((a, b) => a.key < b.key ? -1 : 1);
  if (config.axis === "nesting") {
    const nested = (child, depth) => {
      child = nestedModels.get(String(child.iid));
      const value = { key: child.itemId.value, iid: String(child.iid), stock: Number(child.stock.value), price: Number(child.price.value) };
      if (depth) value.member = nested(child.member, depth - 1);
      return value;
    };
    value.member = nested(row.member, size - 1);
  }
  return value;
};

if (!isMainThread) {
  parentPort.on("message", ({ prefix, client }) => {
    if (prefix === null) {
      db.close();
      parentPort.close();
      return;
    }
    const normalized = [], cleanupIids = [], latencies = [];
    for (let step = 0; step < 8; step++) {
      const started = process.hrtime.bigint();
      if (op === "writers" || step % 4 === 0) {
        const result = manager.insert(item(`${prefix}${client}-${step}`));
        const row = result.items ? result.items[0] : result;
        normalized.push(normalize(row));
        cleanupIids.push(String(row.iid));
      } else {
        const row = manager.filter({ itemId: m.ItemId.create("seed-0") }).first();
        if (!row || Number(row.stock.value) !== 0) throw new Error("mixed read differs");
      }
      latencies.push(Number(process.hrtime.bigint() - started));
    }
    parentPort.postMessage({ normalized, cleanupIids, latencies });
  });
  parentPort.postMessage("ready");
} else {
const clients = ["mixed", "writers"].includes(op) ? Array.from({ length: size }, () => new Worker(new URL(import.meta.url), { workerData: { config } })) : [];
await Promise.all(clients.map(client => new Promise((resolve, reject) => {
  client.once("message", resolve);
  client.once("error", reject);
})));
const runClient = (client, message) => new Promise((resolve, reject) => {
  const failure = error => { client.off("message", success); reject(error); };
  const success = result => { client.off("error", failure); resolve(result); };
  client.once("message", success);
  client.once("error", failure);
  client.postMessage(message);
});

try {
  for await (const line of readline.createInterface({ input: process.stdin })) {
    const command = JSON.parse(line);
    if (command.kind === "close") break;
    if (command.kind === "ready") { send({ ready: true }); continue; }
    try {
    if (command.kind === "prepare") {
      const prefix = `point-${String(command.index).padStart(5, "0")}-`;
      const substitutions = { prefix };
      players.forEach((player, n) => { substitutions[`player-${n}`] = String(player.iid); });
      if (["mixed", "writers"].includes(op)) {
        call = () => Promise.all(clients.map((client, index) => runClient(client, { prefix, client: index })));
      } else if (op === "put_existing") {
        rows = Array.from({length:size}, (_,n) => item(`seed-${n}`,n,7));
        call = () => manager.putMany(rows);
      } else if (["insert_one", "insert_many", "put_many"].includes(op)) {
        rows = Array.from({ length: op === "insert_one" ? 1 : size }, (_, n) => item(`${prefix}${n}`));
        call = () => manager[op === "insert_one" ? "insert" : op === "put_many" ? "putMany" : "insertMany"](op === "insert_one" ? rows[0] : rows);
      } else if (["delete", "delete_many"].includes(op)) {
        // Raw target seeding belongs to the Python fixture owner.
        const targetCount = op === "delete" ? 1 : size;
        const loaded = op === "delete"
          ? manager.filter({ itemId: m.ItemId.create(`${prefix}0`) }).all()
          : manager.filter({ itemId__startswith: m.ItemId.create(prefix) }).all();
        expect(loaded.length, targetCount);
        const byKey = new Map(loaded.map(row => [row.itemId.value, row]));
        rows = Array.from({ length: targetCount }, (_, n) => byKey.get(`${prefix}${n}`));
        rows.forEach((row, n) => { substitutions[`iid-${n}`] = String(row.iid); });
        if (op === "delete_many" && config.version === "2.3.3") {
          call = () => {
            const tx = db.transaction("write");
            try {
              const selected = m.Item.manager(tx);
              rows.forEach(row => selected.delete(row));
              tx.commit();
            } finally { tx.close(); }
          };
        } else call = () => op === "delete" ? manager.delete(rows[0]) : manager.deleteMany(rows.map(row => row.iid));
      } else if (["update_one", "update_many"].includes(op)) {
        if (!rows) {
          const count = op === "update_one" ? 1 : size;
          rows = manager.filter({ stock__lt: m.Stock.create(BigInt(count)) }).all();
          expect(rows.length, count);
        }
        const replacements = rows.map((row) => item(row.itemId.value, Number(row.stock.value), 7));
        rows.forEach((row, n) => { substitutions[`iid-${n}`] = String(row.iid); });
        if (op === "update_one") call = () => manager.update(rows[0].iid, replacements[0]);
        else if (config.version === "2.3.3") {
          call = () => {
            const tx = db.transaction("write");
            try {
              const selected = m.Item.manager(tx);
              const updated = rows.map((row, n) => selected.update(row.iid, replacements[n]));
              tx.commit();
              return updated;
            } finally { tx.close(); }
          };
        } else call = () => manager.updateMany(rows.map((row, n) => [row.iid, replacements[n]]));
      } else if (op === "get_by_iid") {
        iid ??= manager.filter({ itemId: m.ItemId.create("seed-0") }).first().iid;
        substitutions["iid-0"] = String(iid);
        call = () => { const found = manager.getByIid(iid); if (found === null) throw new Error("missing IID"); return found; };
      } else if (op === "fetch_by_key") {
        call = () => { const found = manager.filter({ itemId: m.ItemId.create("seed-0") }).first(); if (found === null) throw new Error("missing key"); return found; };
      } else if (["polymorphic", "nested"].includes(op)) {
        const session = new m.QuerySession(connection);
        let query, sort;
        const select = (...roots) => session[config.version === "2.3.3" ? "query" : "select"](...roots);
        if (op === "polymorphic") {
          const root = session.subtypes(m.Item);
          query = select(root); sort = [root.field(m.Item.itemId).asc()];
        } else {
          const models = Array.from({length:size}, (_, n) => m[`Edge${size-n}`]).concat([m.Item]);
          const roots = models.map(model => session.exact(model));
          const links = roots.slice(0,-1).map((root,n) => root.role(models[n].member)[config.version === "2.3.3" ? "connects" : "links"](roots[n+1]));
          query = select(...roots).where(...links, roots[0].field(models[0].stock)[config.version === "2.3.3" ? "gte" : "ge"](m.Stock.create(BigInt(stored-10))));
          sort = [roots[0].field(models[0].itemId).asc()];
        }
        call = () => query.rows({ limit: BigInt(stored + 1), [config.version === "2.3.3" ? "orderBy" : "sort"]: sort });
      } else {
        let filters = { stock__gte: m.Stock.create(BigInt(config.axis === "result" ? stored - size : stored - 10)) };
        if (config.axis === "predicates") {
          filters = Object.fromEntries(Object.entries({ stock__gte: m.Stock.create(0n), price__gte: m.Price.create(0n),
            stock__lt: m.Stock.create(BigInt(stored)), price__lt: m.Price.create(10n),
            itemId__gte: m.ItemId.create("seed-"), itemId__lt: m.ItemId.create("seed-z") }).slice(0, size));
        }
        const selected = manager.filter(filters);
        call = () => {
          const result = op === "all" ? manager.all() : selected[["filter", "nested"].includes(op) ? "all" : op]();
          if (op === "all" || (op === "filter" && config.axis === "result")) expect(result.length, op === "all" ? stored : size);
          return result;
        };
      }
      send(substitutions);
    } else if (command.kind === "call") {
      const started = process.hrtime.bigint();
      const result = ["mixed", "writers", "polymorphic", "nested"].includes(op) ? await call() : call();
      const finished = process.hrtime.bigint();
      const inserted = ["insert_one", "insert_many", "put_many"].includes(op)
        ? (Array.isArray(result) ? result : result.items ?? [result]) : [];
      let normalized;
      if (command.verify) {
        if (["mixed", "writers"].includes(op)) normalized = result.flatMap(value => value.normalized);
        else if (op === "count") normalized = Number(result);
        else if (op === "exists") normalized = Boolean(result);
        else if (op === "nested") {
          const models = new Map(result.flatMap(row => row.map(model => [String(model.iid),model])));
          normalized = result.map(row => normalize(row[0], models));
        } else if (!["delete", "delete_many"].includes(op)) {
          const values = Array.isArray(result) ? result : result.items ?? [result];
          normalized = values.map(row => normalize(row));
        }
      }
      send({ capture: [Number(started), Number(finished)], elapsed_ns: Number(finished - started),
        cleanupIids: ["mixed", "writers"].includes(op) ? result.flatMap(value => value.cleanupIids) : inserted.map(row => String(row.iid)),
        inputKeys: rows?.map(row => row.itemId.value) ?? [],
        latencies: ["mixed", "writers"].includes(op) ? result.flatMap(value => value.latencies) : [], normalized });
    } else throw new Error(`unknown command ${command.kind}`);
    } catch (error) {
      const failure = { error: { name: error.name, message: error.message, code: error.code, path: error.path, details: error.details } };
      process.stdout.write(`${JSON.stringify(failure, (_, value) => typeof value === "bigint" ? value.toString() : value)}\n`);
    }
  }
} finally {
  await Promise.all(clients.map(client => client.terminate()));
  db.close();
  process.stdin.destroy();
}
}
