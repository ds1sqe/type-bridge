# perf

- `harness/` and `schema/`: the perf result format, its validator, the
  converters and the history store used by `.github/workflows/perf.yml`.
- `*.md` and `raw/*.toml`: hand-run Python-vs-Rust reports from the 1.4.0
  development line, kept as history. Nothing reads or updates them.

Current numbers live at [/perf/](https://ds1sqe.github.io/type-bridge/perf/)
on the docs site. To run the benchmarks locally or add a metric, see
[Performance tracking](../docs/development/performance.md).

## Released-version scaling

`perf.harness.scaling` compares **intent and outcome**, with the generated
manager API appropriate to each release. It measures batch size, stored row
count, returned row count, scalar row width, predicate count and mixed-client
concurrency. `perf.harness.complex_scaling` reuses the live `query_complex`
schema, data generator, typed builders and independent raw oracle.

Use disk-backed storage, a plain release wheel and a release Node tarball:

```bash
TMPDIR="$HOME/.cache/perf-scaling/tmp" python -m perf.harness.scaling \
  --cache-dir "$HOME/.cache/perf-scaling" \
  --core-wheel /path/to/type_bridge_core.whl \
  --server 3.14.0,127.0.0.1:1729,8000 --out tmp/scaling-python
```

Run Node with `--sdk node --node-package /path/to/type-bridge-node.tgz`.
`--axis`, `--op`, `--sizes`, `--samples` and `--warmup` select a reduced CI
case. Use a fresh output directory for a changed harness or artifact: existing
point reports are resumed. Keep the cache tied to the measured source revision;
the isolated installed environments and generated packages are reused.
`--mode proxy --server-binary /path/to/release/type-bridge-server` starts only
an owned local proxy per point; released 2.3.3 managers have no proxy equivalent.
Choose an available `--tap-port` and `--proxy-port`, and an owned
`--database-prefix` when sharing a server.

The recorder alternates versions for every sample, pins clients to a fixed CPU
set (`--cpu-set`), records load averages and CPU count, and discards/retries
interleaved rounds whose 1-minute load changed by more than 50%, when either
endpoint or a sampled load reaches 25% of the host CPU count. Lower loads use
the absolute limits alone. Any bad round rejects the whole point; reports retain
the whole-point range and drift as context. The default is five warmup
calls and 30 measured calls (five if a call exceeds 30 seconds), bounded by
`--budget 300` active seconds per version and point. No own measurements run
concurrently. Every size gets a new database; cleanup probes a fresh read
transaction before deleting that exact name, with bounded retries for TypeDB's
transient database-in-use refusal.
`--max-load 72` can gate blocks on a shared 144-core host; samples collected
above the host's CPU count are discarded. Budget expiry stops the worker
immediately, before the next version runs, including its owned proxy/Node children.

Each point records its intent, call, independent raw equivalence proof, raw
samples, median/p95, exact emitted statement count and captured TypeQL/given
rows. The same statements and inputs are replayed before the SDK operation;
the next wire capture must agree, including destructive writes. Raw writes are
rolled back so both paths start with identical rows and IIDs. Input binding is
outside the raw timer. For serial operations the raw timer includes query and
answer draining in a pre-opened transaction; the residual includes transaction
lifecycle and commit, and is **not pure client CPU**. Concurrency instead records
a parallel raw-driver transaction baseline, throughput and individual-operation
p95; its raw writes roll back instead of committing. Neither baseline is pure
server CPU. All local figures are shared-host diagnostics; acceptance belongs
on the Perf runners.

The matrix reports adjacent-pair median and p05–p95 ratios and a least-squares
ns/unit slope only after at least three completed points. A budget refusal,
failed equivalence check or missing equivalent is explicit and has no accepted
ratio. Statement payloads contain synthetic benchmark data only; credentials
and server answer traffic are not retained by the TCP tap.

The scalar/role/value, subtype and explicit nested-selection axes use complete
stored fields verified against independent raw reads. Nested keyed relation
references are resolved from the explicitly selected complete models, rather
than counted as hydrated children. Single-row insert/update and both missing-key
and existing-key upserts are separate intents. Table-size points reuse each
version's fresh baseline database across operations that restore it; complex
read shapes reuse a fresh dataset per size, then delete it before advancing.
A 2.3.3 complex-query adapter gives the second multi-valued tag predicate its
own Person alias, equated through the unique identifier. This preserves the
result and generated-model hydration while avoiding that release's reuse of
one attribute variable for two independent witnesses. The call is recorded in
the point intent; raw replay still uses that version's exact emitted queries.
The legacy string-presence adapter uses an empty prefix test, which matches
every present string and keeps the note bound outside nested negations.
A paired axis stops when either version exhausts the point budget. The keyed
proxy update control removes only diagnostic/gate reads, retains all DML and
hydration, and requires identical hydrated raw answers before reporting a cost.
The tap and proxy try another port in their default lane pools if an ephemeral
outbound socket occupies the requested port; explicit ports outside those pools
are used exactly as supplied.

Controlled point configurations can select a shared sampling policy from the
slower version's calibration and set an SDK sample ceiling. The local large
complex-query sweep records its explicit budget exception: 10 pairs with two
warmups, or five with one warmup above 10 seconds, a 600-second active point
budget and a 120-second SDK ceiling. These reduced local rows are not CI
acceptance. A timed-out worker stops before the next version runs.

`perf.harness.ablation` replays captured complex-read statements against the
same retained, read-only dataset. Its source point reports must still name an
existing database; the caller owns that dataset's final cleanup. It verifies
limited root IIDs and complete hydrated attributes before timing each removal.
For example, with the source workers configured to retain their shared fixture:

```bash
python -m perf.harness.ablation --input-root tmp/complex-scaling \
  --out tmp/raw-ablations --server 3.12.3,127.0.0.1:1729,8000 \
  --widths 2,6,10 --large-widths 2,10 --cpu-set 0,1,2,3
```

The default removes constructs a–g independently and together. `--variants h,j`
measures the selection prefix alone and a select-once, IID-fed rematch/fetch
control; full's individual statement timings provide component i. The latter
retains helper IIDs through pagination and verifies the same root page on this
fixture; it is not a general pagination implementation. Selection-only h is
explicitly a component, not a complete-read performance comparison. Every raw
replay recreates the driver's consumed given rows outside the timer. Individual
removal shares can overlap and are not additive.

`--hand-control` adds an independent raw control for Item writes, manager reads,
values, roles, nested reads and polymorphic reads. Each control proves the full
returned fields and stored state before measured calls. It retains actual input
IIDs for identity-selected work; receipt deletes check state only. Reports split
raw emission cost (`raw - hand`) from the SDK residual (`SDK - raw`) and retain
both statement programs. The third raw replay consumes the same point budget.
Concurrency keeps its existing concurrent raw driver comparison. Use a fresh
output directory when enabling controls; saved reports are resumed unchanged.
