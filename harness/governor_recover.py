#!/usr/bin/env python3
"""Compare ×2 headset recovery with its own host policy and the ten rules."""
import argparse
import csv
import math
import os
import subprocess
import sys
from collections import defaultdict
from pathlib import Path
from statistics import fmean

import governor_loop as loop
import governor_score as score

CURVES = tuple(f"{k}{i}" for k in "fra" for i in range(1, 9))
EXTRA = ("windows", "burst_windows", "fresh8", "real8", "age8", "age32", "recovery_tick",
         "unsettled", "tail8", "extra_holds", "local_picks", "local_acks", "dropped_real",
         "dropped_synth", "displaced", "chosen_lost", "overdue_ready", *CURVES)
COMPARE = (*score.DELTAS, "repeat_pct", "fresh8", "real8", "age8", "age32", "extra_holds",
           "recovery_tick", "unsettled", "tail8")
PAIRS = {"holdout": "clean", "consumed": "clean", "disrupted": "feedback",
         "isolated": "nomiss", "trace_retained": "trace_placebo", "trace_consumed": "trace_placebo"}


def audit(r):
    x = {k: float(r[k]) for k in EXTRA}
    if int(r["m"]) != 2 or any(not math.isfinite(v) or v < 0 for v in x.values()):
        raise ValueError("invalid recovery diagnostics")
    if not (x["windows"] > 0 and x["burst_windows"] <= x["windows"] and
            3 <= x["recovery_tick"] <= 9 and x["unsettled"] <= 1 and
            x["local_acks"] <= x["local_picks"] and x["chosen_lost"] <= int(r["missed"]) and
            x["displaced"] <= x["dropped_synth"] and
            max(x["tail8"], x["extra_holds"]) <= 8 - x["fresh8"] + 1e-9):
        raise ValueError("inconsistent recovery counts")
    for i in range(1, 9):
        if not x[f"r{i}"] <= x[f"f{i}"] <= 1:
            raise ValueError("invalid displayed fraction")
    for k, total, scale in (("f", "fresh8", 1), ("r", "real8", 1), ("a", "age8", 8)):
        if abs(sum(x[k+str(i)] for i in range(1, 9)) - scale * x[total]) > 1e-6:
            raise ValueError("inconsistent trajectory")
    return x


def check_pair(r, parent):
    for key in ("windows", "burst_windows", "missed", "ticks"):
        if r[key] != parent[key]:
            raise ValueError("unequal exposure")
    if int(r["missed"]) == 0 and {**r, "arm": parent["arm"]} != parent:
        raise ValueError("recovery altered an unperturbed run")


def cases(path, panel=score.RECOVER):
    raw = defaultdict(dict)
    with path.open(newline="") as f:
        for r in csv.DictReader(f):
            raw[r["case"], float(r["period"]), int(r["seed"])][r["arm"]] = r
    by = defaultdict(dict)
    for (name, period, seed), group in raw.items():
        if set(group) != panel | {"floor"}:
            raise ValueError("missing recovery candidate")
        for arm, r in group.items():
            check_pair(r, group["floor"] if arm == "floor" else group[arm.split("_")[0]])
            if any(r[k] != group["floor"][k] for k in ("missed", "windows", "burst_windows")):
                raise ValueError("unmatched scheduled misses")
            by[name, period, arm][seed] = {**score.metrics(r), **audit(r)}
    for r in loop.cases(path):
        name, p, arm = r["case"], r["period"], r["arm"]
        parent = arm.split("_")[0]
        current = by[name, p, arm]
        reference = by[name, p, parent]
        d = score.paired(current, reference)
        v, reason = score.judge(d, 2, p, None)
        if r["worst_freeze_ms"] >= 1000:
            v, reason = "tradeoff", "starvation"
        r.update({k: fmean(x[k] for x in current.values()) for k in EXTRA})
        r.update(parent=parent, parent_verdict=v if parent != arm else "baseline",
                 parent_reasons=reason if parent != arm else "",
                 parent_strict=int(v == "gain" and max(d[k][0] for k in ("fps", "real_fps")) <= 1e-9))
        for k in COMPARE:
            r["vs_parent_" + k] = fmean(current[i][k] - reference[i][k] for i in current)
        yield r


def summarize(rows):
    groups = defaultdict(list)
    for r in rows:
        groups[r["suite"], r["arm"]].append(r)
    for r in loop.summarize(rows):
        g = groups[r["suite"], r["arm"]]
        r.update(parent=g[0]["parent"],
                 parent_gains=sum(x["parent_verdict"] == "gain" for x in g),
                 parent_strict=sum(x["parent_strict"] for x in g),
                 parent_failures=sum(x["parent_verdict"] == "tradeoff" for x in g),
                 total_windows=round(sum(x["windows"] * x["seeds"] for x in g)),
                 double_windows=round(sum(x["burst_windows"] * x["seeds"] for x in g)))
        for k in (*EXTRA, *("vs_parent_" + x for x in COMPARE)):
            r[k] = fmean(x[k] for x in g)
        yield r


def exposures(path):
    with path.open(newline="") as f:
        for x in csv.DictReader(f):
            if x["arm"] == "floor":
                yield tuple(x[k] for k in ("case", "period", "seed", "ticks", "windows", "burst_windows"))


def rescore(raw, out):
    paths = sorted(raw.glob("*.csv"))
    if not paths:
        raise ValueError("empty directory")
    mixed = [p for p in paths if p.stem.startswith("mix_")]
    if mixed:
        def controls(p):
            with p.open(newline="") as f:
                return sorted(tuple(x.values()) for x in csv.DictReader(f)
                              if x["arm"] in ("floor", "reserve", "forecast"))
        reference = controls(mixed[0])
        if any(controls(p) != reference for p in mixed[1:]):
            raise ValueError("unmatched mixed control")
    rows = [r for p in paths for r in cases(p)]
    focus = list(summarize(rows))
    lookup = {(r["suite"], r["arm"]): r for r in focus}
    effects = []
    for suite, control in PAIRS.items():
        if (suite, "floor") not in lookup or (control, "floor") not in lookup:
            continue
        if sorted(exposures(raw / (suite + ".csv"))) != sorted(exposures(raw / (control + ".csv"))):
            raise ValueError("unmatched placebo exposures")
        for arm in sorted(score.RECOVER | {"floor"}):
            a, b = lookup[suite, arm], lookup[control, arm]
            if a["missed"] <= 0 or b["missed"] != 0:
                raise ValueError("invalid placebo assignment")
            effects.append(dict(suite=suite, placebo=control, arm=arm, cases=a["cases"],
                                **{k: a[k] - b[k] for k in (*COMPARE, *CURVES)}))
    out.mkdir()
    score.write(out / "cases.csv", rows)
    score.write(out / "focus.csv", focus)
    if effects:
        score.write(out / "effects.csv", effects)
    print(sum(r["runs"] for r in focus), "runs in", len(paths), "suites")



def matrix(args):
    raw = args.out / "runs"
    raw.mkdir()
    target = args.out / "target"
    subprocess.run(["cargo", "build", "--release", "--offline", "--bin", "modes",
                    "--target-dir", target], cwd=loop.LAB, check=True)
    binary = target / "release" / ("modes.exe" if os.name == "nt" else "modes")

    def run(name, suite, seeds, *opts, first=1, slots=2, condition="compositor",
            failure="retained", schedule="scattered"):
        cmd = [binary, "--panel", "recover", "--workers", str(args.workers),
               "--suite", suite, "--first", str(first), "--seeds", str(seeds),
               "--slots", str(slots), "--condition", condition, "--misses", schedule,
               "--failure", failure, *opts]
        if suite != "trace":
            cmd.extend(["--service-order", "source"])
        with (raw / (name + ".csv")).open("w") as f:
            subprocess.run(cmd, stdout=f, check=True)

    run("built", "built", 8)
    if args.full:
        run("stress", "stress", 8)
        for name, flags in {
                "holdout": {}, "clean": dict(failure="placebo"),
                "consumed": dict(failure="consumed"), "disrupted": dict(condition="all"),
                "feedback": dict(condition="all", failure="placebo"), "wide": dict(slots=4),
                "isolated": dict(schedule="once"), "nomiss": dict(schedule="once", failure="placebo"),
                "legacy": dict(schedule="legacy")}.items():
            n = 60 if name == "legacy" else 70 if name in ("wide", "isolated", "nomiss") else 140
            run(name, "random", 6 if n == 140 else 4, "--offset", "87001" if n == 60 else "103001",
                "--count", str(n), "--skew", "150", "--delay", "26", first=501 if n == 60 else 701,
                **flags)
        for reaction in ("every", "retained", "delayed"):
            run("mix_" + reaction, "random", 4, "--count", "90", "--offset", "113001",
                "--skew", "150", "--delay", "26", "--reaction", reaction, first=801, failure="mixed")
    if args.field:
        dest = args.out / "grid"
        subprocess.run([sys.executable, loop.ROOT / "harness/governor_traces.py", dest,
                        "--field", args.field, "--nominal-grid"], check=True)
        for name in ("retained", "consumed", "placebo"):
            run("trace_" + name, "trace", 16, "--dir", dest, first=41, failure=name)
        run("matched", "matched", 12, "--dir", dest, first=41)
        for name, opts in {"zero": ("--poll", "0"), "eight": ("--poll", "8"),
                           "raw": ("--scale", "1")}.items():
            run("trace_" + name, "trace", 16, "--dir", dest, *opts, first=41)
    if args.profiles:
        run("link", "profiles", 3, "--dir", args.profiles, first=91)
    return raw


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--full", action="store_true")
    parser.add_argument("--workers", type=int, default=6)
    for flag in ("field", "profiles", "rescore"):
        parser.add_argument("--" + flag, type=Path)
    args = parser.parse_args()
    if args.workers < 1:
        parser.error("workers must be positive")
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=False)
    rescore(args.rescore or matrix(args), args.out / "tables")
