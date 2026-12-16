"""Read-only TypeQL removals for the captured complex-query fixture."""

from __future__ import annotations

import copy
import re

STRING = r"""(?:"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*')"""


def clauses(text: str) -> list[str]:
    """Split top-level clauses, retaining every original byte."""
    result = []
    start, depth = 0, 0
    quote = None
    escaped = False
    for index, char in enumerate(text):
        if quote:
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == quote:
                quote = None
        elif char in ('"', "'"):
            quote = char
        elif char in "{[(":
            depth += 1
        elif char in "}])":
            depth -= 1
            if depth < 0:
                raise ValueError("unbalanced TypeQL")
        elif char == ";" and depth == 0:
            result.append(text[start : index + 1])
            start = index + 1
    if quote or depth:
        raise ValueError("unbalanced TypeQL")
    if start < len(text):
        result.append(text[start:])
    return result


def first_stage(text: str) -> str:
    parts = clauses(text)
    first_match = next(part.strip() for part in parts if part.lstrip().startswith("match "))
    limited = False
    for index, part in enumerate(parts):
        if part.lstrip().startswith("limit "):
            limited = True
        elif limited and part.strip() == first_match:
            return "".join(parts[:index])
    return text


def no_optional(text: str) -> str:
    parts = clauses(text)
    optional = set()
    kept = []
    for part in parts:
        if part.lstrip().startswith("try {"):
            variables = re.findall(r"\bhas\s+[\w-]+\s+(\$\w+)", part)
            if len(variables) != 1:
                raise ValueError("expected a single optional attribute witness")
            optional.update(variables)
        else:
            kept.append(part)
    result = []
    for part in kept:
        if part.lstrip().startswith("select "):
            prefix = part[: len(part) - len(part.lstrip())]
            variables = [value.strip() for value in part.strip()[7:-1].split(",")]
            part = prefix + "select " + ", ".join(v for v in variables if v not in optional) + ";"
        elif any(re.search(re.escape(variable) + r"\b", part) for variable in optional):
            raise ValueError("optional witness used outside the removed projection")
        result.append(part)
    return "".join(result)


def no_exact_constraints(text: str, attributes: set[str], relations: set[str]) -> str:
    attribute_labels = "|".join(re.escape(label) for label in sorted(attributes))
    relation_labels = "|".join(re.escape(label) for label in sorted(relations))
    text = re.sub(rf"\$\w+\s+isa!\s+(?:{attribute_labels})\s*;", "", text)
    return re.sub(rf"(\$\w+)\s+isa!\s+(?:{relation_labels})\s*,\s*links\b", r"\1 links", text)


def no_guard_wrappers(text: str) -> str:
    pattern = (
        rf"\{{\s*\$(?:input|plan_model_input)\d+\s*==\s*{STRING}\s*;\s*"
        rf"(\$\w+\s+like\s+{STRING}\s*;)\s*\}}\s*;"
    )
    return re.sub(pattern, r"\1", text)


def no_forwarding(text: str) -> str:
    mappings = {}
    kept = []
    for part in clauses(text):
        assignment = re.fullmatch(r"\s*let\s+(\$plan_model_input(\d+))\s*=\s*(\$input\2)\s*;", part)
        if assignment:
            mappings[assignment[1]] = assignment[3]
        else:
            kept.append(part)
    return re.sub(
        rf"{STRING}|\$\w+",
        lambda match: mappings.get(match[0], match[0]),
        "".join(kept),
    )


def one_sort_key(text: str) -> str:
    result = []
    for part in clauses(text):
        if part.lstrip().startswith("sort "):
            prefix = part[: len(part) - len(part.lstrip())]
            part = prefix + part.strip().split(",", 1)[0].rstrip(";") + ";"
        result.append(part)
    return "".join(result)


def iid_prefix(statement: dict, attributes: set[str]) -> tuple[dict, list[str]]:
    """Select model IIDs once; the fixture proof checks unchanged root pagination."""
    result = copy.deepcopy(statement)
    text = first_stage(result["typeql"])
    models = list(
        dict.fromkeys(
            variable
            for variable, label in re.findall(r"(\$\w+)\s+isa!?\s+([\w-]+)", text)
            if label not in attributes
        )
    )
    parts = clauses(text)
    for index, part in enumerate(parts):
        if part.lstrip().startswith("select "):
            prefix = part[: len(part) - len(part.lstrip())]
            fields = [field.strip() for field in part.strip()[7:-1].split(",")]
            fields.extend(model for model in models if model not in fields)
            parts[index] = prefix + "select " + ", ".join(fields) + ";"
    result["typeql"] = "".join(parts)
    return result, models


def iid_rematch(statement: dict, bindings: list[dict[str, str]]) -> dict:
    """Constrain the original rematch by literal IIDs, retaining helper snapshots."""
    parts = clauses(statement["typeql"])
    given = "".join(part for part in parts if part.lstrip().startswith("given "))
    limited = False
    rematch = []
    for part in parts:
        stripped = part.lstrip()
        if stripped.startswith("limit "):
            limited = True
        elif limited and not rematch and stripped.startswith("match "):
            rematch.append(stripped[6:])
        elif rematch:
            if stripped.startswith("select "):
                break
            rematch.append(part)
    if not rematch or not bindings:
        raise ValueError("IID rematch needs the captured repeat and selected bindings")
    branches = []
    for row in bindings:
        if "$b0" not in row or any(
            not re.fullmatch(r"\$\w+", variable) or not re.fullmatch(r"0x(?:[0-9a-fA-F]{2})+", iid)
            for variable, iid in row.items()
        ):
            raise ValueError("invalid model IID binding")
        branches.append(
            "{ " + " ".join(f"{variable} iid {iid};" for variable, iid in row.items()) + " }"
        )
    body = re.sub(
        rf"{STRING}|\$plan_model_input(\d+)",
        lambda match: f"$input{match[1]}" if match[1] is not None else match[0],
        "".join(rematch),
    )
    snapshots = ", ".join(
        f'"{variable[1:]}": {{"iid": iid({variable}), "attributes": {{{variable}.*}}}}'
        for variable in bindings[0]
    )
    result = copy.deepcopy(statement)
    result["typeql"] = (
        given
        + " match "
        + " or ".join(branches)
        + "; "
        + body
        + ' $b0 isa! $AblationRootType; fetch {"_iid": iid($b0), '
        + '"_type": label($AblationRootType), "attributes": {$b0.*}, '
        + '"_bindings": {'
        + snapshots
        + "}};"
    )
    if re.search(r"(\$\w+)\s*(?:==|!=|>=|<=|>|<)\s*\1\b", result["typeql"]):
        raise ValueError("refusing a variable compared with itself")
    return result


def transform(statements: list[dict], variant: str, attributes: set[str], relations: set[str]):
    """Remove one construct; bindings/options and the hydration statement remain."""
    if variant not in ("full", "a", "b", "c", "d", "e", "f", "g"):
        raise ValueError(f"unknown raw ablation: {variant}")
    result = copy.deepcopy(statements)
    variants = "abcdef" if variant == "g" else "" if variant == "full" else variant
    for statement in result:
        text = statement["typeql"]
        for selected in variants:
            if selected == "a":
                text = first_stage(text)
            elif selected == "b":
                text = no_optional(text)
            elif selected == "c":
                text = no_exact_constraints(text, attributes, relations)
            elif selected == "d":
                text = no_guard_wrappers(text)
            elif selected == "e":
                text = no_forwarding(text)
            elif selected == "f":
                text = one_sort_key(text)
        if re.search(r"(\$\w+)\s*(?:==|!=|>=|<=|>|<)\s*\1\b", text):
            raise ValueError("refusing a variable compared with itself")
        statement["typeql"] = text
    if variant != "full" and result == statements:
        raise ValueError("the captured statements do not contain this ablation target")
    return result


def handwritten_roots(oracle: str, limit: int) -> dict:
    """Fetch the fixture's ordered root page directly from its independent oracle."""
    prefix, separator, _ = oracle.rpartition('\nfetch { "identifier":')
    if not separator or limit < 1:
        raise ValueError("expected the complex fixture oracle and a positive page size")
    return {
        "typeql": prefix
        + f"\nselect $p, $identifier; distinct; sort $identifier; limit {limit}; "
        + 'match $p isa! $HandRootType; fetch {"_iid": iid($p), '
        + '"_type": label($HandRootType), "attributes": {$p.*}};',
        "variables": [],
        "rows": [],
        "options": {},
    }


def main():
    import argparse
    import json
    import os
    import sys
    from pathlib import Path

    from typedb.driver import (
        Credentials,
        DriverOptions,
        DriverTlsConfig,
        TransactionOptions,
        TransactionType,
        TypeDB,
    )

    from perf.harness import scaling
    from perf.harness.wire import Tap
    from perf.released.python.ablation import collect, normalize_roots, query_answer

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input-root", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--server", action="append", required=True)
    parser.add_argument("--widths", default="2,6,10")
    parser.add_argument("--large-widths", default="2,10")
    parser.add_argument("--variants", default="a,b,c,d,e,f,g")
    parser.add_argument("--samples", type=int, default=30)
    parser.add_argument("--warmup", type=int, default=5)
    parser.add_argument("--tap-port", type=int, default=41728)
    parser.add_argument("--max-load", type=float, default=0, help="wait before blocks; 0 disables")
    parser.add_argument("--python", type=Path, default=Path(sys.executable))
    parser.add_argument(
        "--cpu-set", default=",".join(map(str, sorted(os.sched_getaffinity(0))[-4:]))
    )
    args = parser.parse_args()
    if args.max_load < 0:
        parser.error("max-load must be nonnegative")
    variants = [value for value in args.variants.split(",") if value]
    if any(
        value not in ("a", "b", "c", "d", "e", "f", "g", "h", "j", "hand") for value in variants
    ):
        parser.error(
            "variants must be a–h, j or hand; i is recorded within full's statement timings"
        )
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    servers = {value.split(",")[0]: value.split(",")[1] for value in args.server}
    groups = {}
    for path in args.input_root.rglob("report.json"):
        if "retry" in path.parts:
            continue
        report = json.loads(path.read_text())
        report["source_path"] = str(path.resolve())
        config = report["config"]
        if config.get("sdk") == "python" and config.get("mode") == "direct":
            key = config["typedb"], config["stored"], config["size"]
            groups.setdefault(key, {})[config["version"]] = report
    reports = []
    widths = {int(value) for value in args.widths.split(",") if value}
    large_widths = {int(value) for value in args.large_widths.split(",") if value}
    for (typedb, stored, width), pair in sorted(groups.items()):
        if typedb not in servers or not {"head", "2.3.3"}.issubset(pair):
            continue
        head, old = pair["head"], pair["2.3.3"]
        large = bool(head["config"].get("sampling_policy"))
        if width not in (large_widths if large else widths):
            continue
        directory = args.out / typedb / f"data-{stored}" / str(width)
        directory.mkdir(parents=True, exist_ok=True)
        if head["status"] != "ok" or old["status"] != "ok":
            (directory / "source-refused.json").write_text(json.dumps(pair, indent=2))
            print(
                typedb, stored, width, "source run incomplete; no raw-gap attribution", flush=True
            )
            continue
        scaling.wait_for_load(args.max_load)
        address = servers[typedb]
        name = head["config"]["database"]
        with TypeDB.driver(
            address, Credentials("admin", "password"), DriverOptions(DriverTlsConfig.disabled())
        ) as driver:
            if not driver.databases.contains(name):
                raise RuntimeError(f"ablation dataset is missing: {name}")
            with driver.transaction(
                name,
                TransactionType.READ,
                TransactionOptions(transaction_timeout_millis=120_000),
            ) as tx:
                root_ids, documents = collect(tx, head["statements"])
            expected = normalize_roots(documents, root_ids)
        all_text = "\n".join(query["typeql"] for query in head["statements"])
        attributes = set(re.findall(r"\bhas\s+([\w-]+)\s+\$\w+", all_text))
        relations = set(re.findall(r"\bisa!\s+([\w-]+)\s*,\s*links\b", all_text))
        component_queries = {}
        if "hand" in variants:
            from perf.released.python import load_module

            width_query = load_module(Path(head["config"]["fixture"]) / "fixture.py").width_query
            component_queries["hand"] = [
                handwritten_roots(width_query(width), head["config"]["result_limit"])
            ]
        if "h" in variants:
            prefix = copy.deepcopy(head["statements"][0])
            prefix["typeql"] = first_stage(prefix["typeql"])
            component_queries["h"] = [prefix]
        if "j" in variants:
            prefix, models = iid_prefix(head["statements"][0], attributes)
            binding_rows = []
            with TypeDB.driver(
                address, Credentials("admin", "password"), DriverOptions(DriverTlsConfig.disabled())
            ) as driver:
                with driver.transaction(name, TransactionType.READ) as tx:
                    answer = query_answer(tx, prefix)
                    for row in answer.as_concept_rows():
                        bindings = {}
                        for model in models:
                            concept = row.get(model[1:])
                            iid = concept.try_get_iid() if concept is not None else None
                            if iid is None:
                                raise RuntimeError("IID prefix did not return a selected model")
                            bindings[model] = iid
                        binding_rows.append(bindings)
            if {row["$b0"] for row in binding_rows} != set(root_ids):
                raise RuntimeError("retaining helper IIDs changed the fixture's root page")
            component_queries["j"] = [prefix, iid_rematch(head["statements"][0], binding_rows)]
        selected_policy = head.get("sampling_policy", {})
        samples = selected_policy.get("samples", args.samples) if large else args.samples
        warmup = selected_policy.get("warmup", args.warmup) if large else args.warmup
        tap = Tap(args.tap_port, int(address.rsplit(":", 1)[1]))
        try:
            specs, loaded = [], []
            for variant in ("2.3.3", "full", *variants):
                destination = directory / variant
                if (destination / "report.json").exists():
                    loaded.append(json.loads((destination / "report.json").read_text()))
                    continue
                statements = (
                    old["statements"]
                    if variant == "2.3.3"
                    else component_queries[variant]
                    if variant in component_queries
                    else transform(head["statements"], variant, attributes, relations)
                )
                config = {
                    **head["config"],
                    "worker": str(
                        Path(__file__).resolve().parents[1] / "released/python/ablation.py"
                    ),
                    "sdk": "raw_driver",
                    "axis": "raw_ablation",
                    "op": f"root_width{width}_data{stored}",
                    "version": variant,
                    "address": f"127.0.0.1:{tap.port}",
                    "statements": statements,
                    "expected_roots": expected,
                    "samples": samples,
                    "warmup": warmup,
                    "cpu_set": args.cpu_set,
                    "keep_database": True,
                    "timer": "raw driver only",
                    "proof_kind": "selection_only" if variant == "h" else "complete_roots",
                    "intent": {
                        "call": "TypeDB driver READ transaction; replay captured statement sequence",
                        "work_and_outcome": "same limited root IIDs only (selection component)"
                        if variant == "h"
                        else "same limited root IIDs and complete stored root attributes",
                    },
                    "query_source": "2.3.3" if variant == "2.3.3" else "head",
                    "source_reports": {"head": head["source_path"], "2.3.3": old["source_path"]},
                    "reference_sampling_policy": selected_policy,
                }
                config.pop("sampling_policy", None)
                if large:
                    config["sample_ceiling_ns"] = 120_000_000_000
                specs.append((args.python, config, destination))
            measured = (
                scaling.measure_block(
                    specs,
                    tap,
                    600 if large else 300,
                    address,
                    max_load=args.max_load,
                )
                if specs
                else []
            )
            reports.extend(loaded + measured)
            for report in loaded + measured:
                if report["status"] == "ok" and report.get("statement_samples"):
                    report["per_statement"] = [
                        scaling.summary(samples) for samples in report["statement_samples"]
                    ]
                    destination = directory / report["config"]["version"] / "report.json"
                    destination.write_text(json.dumps(report, indent=2) + "\n")
            (args.out / "results.json").write_text(json.dumps(reports, indent=2) + "\n")
            (args.out / "table.md").write_text(render(reports))
            for report in loaded + measured:
                print(
                    typedb, stored, width, report["config"]["version"], report["status"], flush=True
                )
        finally:
            tap.close()


def render(reports: list[dict]) -> str:
    from perf.harness.scaling import load_text

    groups = {}
    for report in reports:
        config = report["config"]
        groups.setdefault((config["typedb"], config["stored"], config["size"]), {})[
            config["version"]
        ] = report
    lines = [
        "# Raw complex-query ablations",
        "",
        "Read-only, interleaved variants on the same dataset. Each first validates the limited root IIDs; complete-read variants also compare every hydrated root attribute. Raw timers exclude transaction open/close and input binding. No SDK is invoked in this table.",
        "",
        "a = repeated second match removed; b = optional attribute blocks removed; c = redundant exact attribute/relation constraints removed; d = fixed-input like guards unwrapped; e = input forwarding removed; f = one sort key; g = all a–f; h = selection prefix only; i.0/i.1 = individual full statements; j = select model IIDs once, then IID-constrained rematch/fetch with helper snapshots; hand = independent fixture oracle with ordered root page and complete attribute fetch.",
        "",
        "| TypeDB | base size | types | variant | raw median / p95 ms | n | saved vs full ms | share of full-minus-2.3.3 gap | load1 range | status |",
        "|---|---:|---:|---|---:|---:|---:|---:|---|---|",
    ]
    for (typedb, stored, width), group in sorted(groups.items()):
        old, full = group.get("2.3.3", {}), group.get("full", {})
        gap = (
            full["raw_query"]["median_ns"] - old["raw_query"]["median_ns"]
            if old.get("status") == full.get("status") == "ok"
            else None
        )
        for variant in ("2.3.3", "full", "a", "b", "c", "d", "e", "f", "g", "h", "j", "hand"):
            report = group.get(variant)
            if report is None:
                continue
            value = report.get("raw_query", {})
            timing = (
                f"{value['median_ns'] / 1e6:.3f} / {value['p95_ns'] / 1e6:.3f}"
                if report["status"] == "ok"
                else "—"
            )
            saved = (
                full["raw_query"]["median_ns"] - value["median_ns"]
                if gap is not None and report["status"] == "ok" and variant != "h"
                else None
            )
            saved_text = f"{saved / 1e6:.3f}" if saved is not None else "—"
            share = f"{saved / gap:.1%}" if saved is not None and gap and gap > 0 else "—"
            lines.append(
                f"| {typedb} | {stored} | {width} | {variant} | {timing} | {value.get('n', '—')} | {saved_text} | {share} | {load_text(report)} | {report['status']} |"
            )
            if variant == "full" and report["status"] == "ok":
                for index, component in enumerate(report.get("per_statement", [])):
                    lines.append(
                        f"| {typedb} | {stored} | {width} | i.{index} whole statement | "
                        f"{component['median_ns'] / 1e6:.3f} / {component['p95_ns'] / 1e6:.3f} | "
                        f"{component['n']} | — | component | {load_text(report)} | ok |"
                    )
    lines += [
        "",
        "Independent removals interact; their shares are not additive. Shares describe this fixture and these exact inputs, not a general license to remove runtime checks. Reports retain the source sampling policy and actual point budgets; this is shared-host evidence, not CI acceptance.",
    ]
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    main()
