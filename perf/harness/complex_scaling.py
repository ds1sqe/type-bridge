"""Use the live query_complex schema, data and typed builders for scaling."""

import argparse
import json
import os
import shutil
import subprocess
import uuid
from pathlib import Path

from perf.harness import released, scaling
from perf.harness.wire import Tap

FIXTURE = released.REPO_ROOT / "tests/live/query_complex"


def prepare(cache: Path, version: str, wheel: Path | None, profile=released.PROFILE):
    python, _, _ = scaling.prepare(cache, version, wheel, 3)
    root = cache / (
        f"complex-{version}"
        + ("-" + profile.replace("/", "_") if profile != released.PROFILE else "")
    )
    if not (root / "generated/python/complex_models/__init__.py").exists():
        root.mkdir(parents=True, exist_ok=True)
        for name in ("typebridge.yaml", "schema.yaml", "schema-set.yaml"):
            shutil.copy2(FIXTURE / name, root / name)
        manifest = root / "typebridge.yaml"
        manifest.write_text(
            manifest.read_text()
            .split("bindings:\n")[0]
            .replace("typedb-3.13.6/v1", profile)
            .replace("directory: migrations\n", "directory: migrations/v2\n")
            + "bindings:\n  python: { output: generated/python/complex_models }\n  typescript: { output: generated/typescript }\n"
        )
        cli = released.cli_command(python, manifest)
        subprocess.run([*cli, "schema", "generate"], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(
            [*cli, "migration", "make", "--name", "initial"], check=True, stdout=subprocess.DEVNULL
        )
    migration = next((root / "migrations").rglob("*initial*.typeql"))
    sql = "\n".join(released.workload.split_queries(migration.read_text())).replace(
        "\ndefine", "\n"
    )
    return python, root / "generated/python", sql


def prepare_node(cache: Path, version: str, package: Path | None, profile=released.PROFILE) -> Path:
    from perf.harness.released_node import npm_install_command

    prefix = cache / f"node-{version}"
    if not (prefix / "node_modules/@type-bridge/node/package.json").exists():
        subprocess.run(npm_install_command(version, prefix, package), check=True)
    suffix = "-" + profile.replace("/", "_") if profile != released.PROFILE else ""
    models = prefix / ("complex" + suffix)
    if not models.exists():
        shutil.copytree(
            cache / f"complex-{version}{suffix}/generated/typescript", models, dirs_exist_ok=True
        )
    source = (FIXTURE / "queries.ts").read_text()
    if version == "2.3.3":
        source = (
            source.replace('from "./legacy.js"', 'from "./index.js"')
            .replace(".select(", ".query(")
            .replace(".links(", ".connects(")
            .replace(".ge(", ".gte(")
            .replace(".geField(", ".gteField(")
            .replace(
                "e.field(Employment.note).isPresent()",
                'e.field(Employment.note).startsWith(Note.create(""))',
            )
        )
    staged = {models / "src/queries.ts": source}
    if version != "2.3.3":
        # The same read as step values (TYPE_BRIDGE_PERF_SURFACE=steps).
        staged[models / "src/step_queries.ts"] = (FIXTURE / "step_queries.ts").read_text()
    if any(
        not path.exists()
        or path.read_text() != text
        or not (models / "dist" / path.with_suffix(".js").name).exists()
        for path, text in staged.items()
    ):
        for path, text in staged.items():
            path.write_text(text)
        subprocess.run([str(prefix / "node_modules/.bin/tsc"), "-p", str(models)], check=True)
    return models


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache-dir", type=Path, required=True)
    parser.add_argument("--core-wheel", type=Path)
    parser.add_argument("--node-package", type=Path)
    parser.add_argument("--sdk", choices=["python", "node"], default="python")
    parser.add_argument("--mode", choices=["direct", "proxy"], default="direct")
    parser.add_argument("--server-binary", type=Path)
    parser.add_argument("--proxy-port", type=int, default=41731)
    parser.add_argument("--server", action="append", required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--sizes", default="1000,10000,100000")
    parser.add_argument("--widths", default="2,4,6,8,10")
    parser.add_argument("--limits", default="10,1000,10000")
    parser.add_argument("--selection", choices=["root", "pair"], default="root")
    parser.add_argument("--terminal", choices=["rows", "group", "count"], default="rows")
    parser.add_argument("--samples", type=int, default=30)
    parser.add_argument("--warmup", type=int, default=5)
    parser.add_argument("--budget", type=float, default=300)
    parser.add_argument("--max-load", type=float, default=0, help="wait before blocks; 0 disables")
    parser.add_argument("--tap-port", type=int, default=41726)
    parser.add_argument("--database-prefix", default="tb_perf_")
    parser.add_argument(
        "--keep-databases",
        action="store_true",
        help="retain source fixtures for ablation; caller owns cleanup",
    )
    parser.add_argument(
        "--cpu-set", default=",".join(map(str, sorted(os.sched_getaffinity(0))[-4:]))
    )
    args = parser.parse_args()
    if args.max_load < 0:
        parser.error("max-load must be nonnegative")
    if not (args.database_prefix.isascii() and args.database_prefix.replace("_", "").isalnum()):
        parser.error("database prefix must be alphanumeric/underscore")
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    args.cache_dir = args.cache_dir.expanduser().resolve()
    reports = []
    for server in args.server:
        typedb, address, http_port = server.split(",")
        profile = released.PROFILE
        # TYPE_BRIDGE_PERF_SURFACE=pair pairs head's typed read with the same
        # read as step values ("head-steps", head's packages).
        pair = os.environ.get("TYPE_BRIDGE_PERF_SURFACE") == "pair"
        selected_versions = (
            ("head",)
            if args.mode == "proxy"
            else ("head", "head-steps")
            if pair
            else ("2.3.3", "head")
        )
        built = {
            version: "head" if version == "head-steps" else version for version in selected_versions
        }
        prepared = {
            version: prepare(args.cache_dir, built[version], args.core_wheel, profile)
            for version in selected_versions
        }
        node_models = (
            {
                version: prepare_node(args.cache_dir, built[version], args.node_package, profile)
                for version in prepared
            }
            if args.sdk == "node"
            else {}
        )
        tap = Tap(args.tap_port, int(address.rsplit(":", 1)[1]))
        try:
            stopped = set()
            width_ceiling, limit_ceiling, seed_ceiling = {}, {}, {}
            for stored in map(int, args.sizes.split(",")):
                databases = {
                    version: args.database_prefix + uuid.uuid4().hex[:16] for version in prepared
                }
                try:
                    for width in map(int, args.widths.split(",")):
                        for limit in map(int, args.limits.split(",")):
                            specs, loaded = [], []
                            for version, (python, models, sql) in prepared.items():
                                if (version, width, limit) in stopped:
                                    continue
                                if (
                                    stored >= seed_ceiling.get(version, float("inf"))
                                    or width >= width_ceiling.get((version, limit), float("inf"))
                                    or limit
                                    >= limit_ceiling.get((version, stored, width), float("inf"))
                                ):
                                    continue
                                directory = (
                                    args.out
                                    / typedb
                                    / f"data-{stored}-limit-{limit}"
                                    / version
                                    / str(width)
                                )
                                if (directory / "report.json").exists():
                                    loaded.append(
                                        json.loads((directory / "report.json").read_text())
                                    )
                                    continue
                                config = dict(
                                    mode=args.mode,
                                    proxy_port=args.proxy_port,
                                    server_binary=str(args.server_binary.resolve())
                                    if args.server_binary
                                    else None,
                                    sdk=args.sdk,
                                    nodeModels=str(node_models[version])
                                    if args.sdk == "node"
                                    else None,
                                    worker=str(
                                        released.REPO_ROOT
                                        / "perf/released/python/complex_scaling.py"
                                    ),
                                    fixture=str(FIXTURE),
                                    version=version,
                                    typedb=typedb,
                                    axis="join_width",
                                    op=f"{args.selection}_{args.terminal}_data{stored}_limit{limit}",
                                    size=width,
                                    stored=stored,
                                    result_limit=limit,
                                    selection=args.selection,
                                    terminal=args.terminal,
                                    models=str(models),
                                    schema=sql,
                                    database=databases[version],
                                    keep_database=True,
                                    reuse_database=True,
                                    address=f"127.0.0.1:{tap.port}",
                                    http_port=int(http_port),
                                    samples=args.samples,
                                    warmup=args.warmup,
                                    cpu_set=args.cpu_set,
                                    intent={
                                        "call": "generated typed query.rows(limit, order_by); second Person alias with equal unique identifier for the independent tag witness"
                                        if version == "2.3.3"
                                        else "generated typed query.rows(limit, sort)",
                                        "work_and_outcome": "chain/star multi-type fixture; sorted complete selected models; independent raw oracle",
                                    },
                                )
                                specs.append((python, config, directory))
                            measured = []
                            if specs:
                                measured = scaling.measure_block(
                                    specs, tap, args.budget, address, max_load=args.max_load or None
                                )
                            for report in loaded + measured:
                                reports.append(report)
                                if report["status"] != "ok":
                                    stopped.add((report["config"]["version"], width, limit))
                                print(
                                    typedb,
                                    stored,
                                    width,
                                    limit,
                                    report["config"]["version"],
                                    report["status"],
                                    flush=True,
                                )
                                if report["status"] == "budget_exceeded":
                                    version = report["config"]["version"]
                                    if report.get("phase") not in ("seeded", "oracle", "sampling"):
                                        seed_ceiling[version] = stored
                                    width_ceiling[version, limit] = width
                                    limit_ceiling[version, stored, width] = limit
                            (args.out / "matrix.md").write_text(scaling.render(reports))
                finally:
                    if args.keep_databases:
                        print(
                            "Retained databases:", json.dumps(databases, sort_keys=True), flush=True
                        )
                    else:
                        for name in databases.values():
                            scaling.cleanup(address, name)
        finally:
            tap.close()


if __name__ == "__main__":
    main()
