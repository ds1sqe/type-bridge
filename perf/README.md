# perf

`harness/` contains the result format, validation, converters and history tools
used by `.github/workflows/perf.yml`, plus the manual scaling tools below.
`schema/` defines result documents. The older Markdown reports and `raw/*.toml`
are retained history from the 1.4.0 development line.

Published results live at [/perf/](https://ds1sqe.github.io/type-bridge/perf/).
See [Performance tracking](../docs/development/performance.md) for the workflow
benchmarks and adding metrics.

## Released-version scaling

Run from the repository root on Linux with `taskset` (util-linux), `uv`, npm,
and a running supported TypeDB server. Install the repository's development
Python dependencies as described in [DEVELOPMENT.md](../DEVELOPMENT.md).
Network access is required to install 2.3.3 from PyPI/npm. Supply a plain release
core wheel for the current checkout; Node measurements also require its release
npm tarball. Worker environments and generated packages are isolated under the
cache directory. Use disk-backed cache, output and temporary directories.

These manual tools use fixed `admin` / `password` credentials with TLS disabled.
The `--server` triple selects version, address and HTTP port; it has no credential
or TLS override. Build the plain core wheel from the checkout with the pinned
Maturin tool and default features, without enabling `perf-stages`:

```bash
mkdir -p "$HOME/.cache/perf-scaling/tmp" "$HOME/.cache/perf-scaling/wheels"
(
  cd type-bridge-core
  TMPDIR="$HOME/.cache/perf-scaling/tmp" uvx --from maturin==1.14.1 maturin build \
    --release --interpreter python3.13 --out "$HOME/.cache/perf-scaling/wheels"
)
```

Pass the resulting `type_bridge_core-*.whl` file as `--core-wheel`. Record its
source revision and build flags alongside the reports.

`perf.harness.scaling` compares intent and outcome through each release's manager
API. Its axes cover batch size, stored/returned rows, scalar width, predicates,
roles, nested selection, subtypes and concurrency. `complex_scaling` reuses the
live `query_complex` schema, generator, typed builders and independent raw oracle.
These manual tools are not invoked by the Perf workflow.

```bash
mkdir -p "$HOME/.cache/perf-scaling/tmp"
TMPDIR="$HOME/.cache/perf-scaling/tmp" uv run python -m perf.harness.scaling \
  --cache-dir "$HOME/.cache/perf-scaling" \
  --core-wheel /path/to/release/type_bridge_core.whl \
  --server 3.16.0-rc1,127.0.0.1:1729,8000 --out tmp/scaling-python
```

Add `--sdk node --node-package /path/to/release/type-bridge-node.tgz` for Node.
Use `--axis`, `--op`, `--sizes`, `--samples` and `--warmup` to reduce the matrix.
Use fresh output and cache directories when changing the harness, artifacts or
source revision: saved point reports and installed environments are reused.
`--mode proxy --server-binary /path/to/release/type-bridge-server` starts an owned
local proxy per point; released 2.3.3 managers have no proxy equivalent.

Both scaling CLIs accept `--cpu-set`, `--database-prefix` (default `tb_perf_`),
`--tap-port`, `--proxy-port` and `--max-load`. CPU affinity defaults to the last
four permitted CPUs. Choose available ports and a prefix you own on a shared
server. Tap ports in 41720–41729 and proxy ports in 41730–41739 retry within
those ranges when occupied; ports outside those ranges are used exactly.
Complex scaling defaults to tap port 41726; ablation defaults to 41728.
`--max-load` defaults to 0 (no pre-block load gate); set a nonzero threshold
appropriate to the host when needed. Samples above the host CPU count are
rejected independently of that setting.

Versions alternate for each sample. The recorder captures load and discards a
point when interleaved rounds drift by over 50% while an endpoint or sample is
at least 25% of the host CPU count. It records whole-point load ranges too.
Defaults are five warmups and 30 samples, reduced to five samples when a call
exceeds 30 seconds, with `--budget 300` active seconds per version and point.
Owned worker/proxy/Node processes stop on budget expiry before the next version.
One matrix runs measurements serially; a paired axis stops when either version
exhausts its point budget.

Each point records intent, independent raw equivalence, samples, median/p95,
statement count and exact TypeQL/given rows. Raw replay uses the same statements
and inputs, then checks the next SDK wire capture, including destructive writes.
Raw writes roll back so both paths start with identical rows and IIDs. Binding
inputs is outside the raw timer. Serial raw timing includes draining answers in
a pre-opened transaction; the SDK residual includes transaction lifecycle and
commit, so it is not pure client CPU. Concurrency uses parallel raw-driver
transactions and reports throughput and operation p95; raw writes still roll
back. Neither raw baseline is pure server CPU.

The matrix reports adjacent-pair median and p05–p95 ratios. A least-squares
ns/unit slope requires at least three completed points. Failed proofs, budget
refusals and missing equivalents have no accepted ratio. Captures contain
synthetic benchmark statements and inputs; the tap retains neither credentials
nor server answer traffic. Shared-host measurements need independent controlled
runs before drawing performance conclusions.

Stored fields, nested references, roles and subtypes are checked with independent
raw reads. Single insert/update and missing/existing-key upserts are distinct
intents. Table-size operations restore a fresh baseline database per version.
Complex reads share a fresh dataset per size, then clean it up. Cleanup opens
and closes a fresh read before deleting each exact owned name, with bounded
retries for transient database-in-use refusals.

The 2.3.3 complex adapter gives the second tag witness its own Person alias,
equated through the unique identifier. This avoids that release's reused
attribute variable while preserving results and hydration. Its string-presence
adapter uses an empty prefix test and keeps the note outside nested negations.
Raw replay still uses each version's exact statements. The keyed proxy update
control removes diagnostic/gate reads while retaining DML and hydration, and
requires identical hydrated raw answers before reporting cost.

## Complex read ablation

Retain a source fixture explicitly when preparing ablation input:

```bash
TMPDIR="$HOME/.cache/perf-scaling/tmp" uv run python -m perf.harness.complex_scaling \
  --cache-dir "$HOME/.cache/perf-scaling" \
  --core-wheel /path/to/release/type_bridge_core.whl \
  --server 3.16.0-rc1,127.0.0.1:1729,8000 --out tmp/complex-scaling \
  --sizes 1000 --widths 2,6,10 --limits 10 --keep-databases
uv run python -m perf.harness.ablation --input-root tmp/complex-scaling \
  --out tmp/raw-ablations --server 3.16.0-rc1,127.0.0.1:1729,8000 \
  --widths 2,6,10 --variants a,b,c,d,e,f,g,h,j
```

`--keep-databases` prints the retained names and leaves cleanup to the caller,
including when a point fails. Use a new output directory for a retained source
run: resuming saved reports does not recreate their databases. Each source report also records `config.database`.
After ablation, use the existing cleanup helper for each exact owned name:

```bash
uv run python -c "from perf.harness.scaling import cleanup; cleanup('127.0.0.1:1729', 'tb_perf_REPLACE_WITH_OWNED_NAME')"
```

Ablation reads the retained head dataset, verifies the limited root IIDs and
complete hydrated attributes, then times changes to captured statements:

| Variant | Change or component |
| --- | --- |
| a | Remove the repeated match after root pagination. |
| b | Remove optional attribute witnesses from the selection projection. |
| c | Remove exact-type constraints on attributes and relation links. |
| d | Remove guarded regex wrappers, keeping the regex comparison. |
| e | Substitute given variables for forwarded input aliases. |
| f | Keep only the first sort key. |
| g | Apply a–f together. |
| h | Time only the selection prefix; this is not a complete read. |
| i | Record each whole statement in the full baseline separately; automatic, not a `--variants` option. |
| j | Select IIDs once and feed them to the rematch/fetch control. |

The default selects a–g; `--variants` also accepts `hand` for the independent raw
control. The IID control retains helper IIDs through pagination and proves the
same root page on this fixture; it is not a general pagination implementation.
Each replay recreates consumed given rows outside timing. Removal shares can
overlap and must not be added together. Reports retain actual sampling and budget
settings; the CLIs do not expose programmatic calibration/sample-ceiling policies.
A source report whose `config.sampling_policy` is nonempty selects ablation's
`--large-widths` filter (default `2,10`) instead of `--widths`, and a 600-second
point budget instead of 300 seconds. Large cases also take samples and warmup
from the head report's sampling policy, falling back to `--samples` and
`--warmup` when that policy is absent. Large cases set `sample_ceiling_ns` to
120,000,000,000 (120 seconds). The ablation report retains the source policy.
This switch applies even when `--widths` is supplied.

For the manager scaling tool, `--hand-control` adds independent Item write,
manager read, value, role, nested and subtype controls. It proves returned fields
and stored state before timing, retaining supplied IIDs for identity-selected
work. Receipt deletes check state only. Reports split `raw - hand` emission cost
from `SDK - raw` residual and retain both programs. The extra replay uses the
same point budget; concurrency retains its parallel raw baseline. Use a fresh
output directory when enabling controls.
