#!/usr/bin/env python3
"""Run or rescore the paired end-to-end experiment in a new private directory."""
import argparse
import csv
import math
import os
import shutil
import subprocess
import sys
from collections import defaultdict
from pathlib import Path
from statistics import fmean

import governor_score as score

ROOT = Path(__file__).resolve().parents[1]
LAB = ROOT / "tools/governor"
STAGES = ("interp", "render", "host", "encoder", "transit", "queue", "display", "held")
JUDDER = ("onset_judder_min", "pose_judder_min")
COUNTERS = ("trimmed", "forced", "catchups", "missed", "lost", "reordered", "expired",
            "obsolete", "pending_peak", "fallbacks", "forced_acks", "overflow", "overruns")


def diagnostics(row):
    x = {k: float(row[k]) for k in STAGES + JUDDER}
    x.update({k: int(row[k]) for k in COUNTERS})
    if any(v < -1e-8 or not math.isfinite(v) for v in x.values()):
        raise ValueError("invalid timing or event counter")
    if not all(math.isfinite(float(row[k])) for k in ("age", "judder_min")):
        raise ValueError("invalid measurement total")
    if abs(sum(x[k] for k in STAGES) - float(row["age"])) > 1e-6:
        raise ValueError("age does not equal stage sum")
    if abs(sum(x[k] for k in JUDDER) - float(row["judder_min"])) > 1e-6:
        raise ValueError("judder does not equal component sum")
    if x["pending_peak"] > 512 or x["forced_acks"] > x["forced"]:
        raise ValueError("invalid receipt accounting")
    return x


def cases(path):
    by = defaultdict(list)
    with path.open(newline="") as f:
        for r in csv.DictReader(f):
            key = (r["case"], int(r["m"]), float(r["period"]), r["arm"])
            by[key].append(diagnostics(r))
    for r in score.evaluate(path):
        mode = 1 if r["mode"] == "off" else int(r["mode"][1:])
        samples = by[r["case"], mode, r["period"], r["arm"]]
        if len(samples) != r["seeds"]:
            raise ValueError("missing diagnostic rows")
        r["strict"] = int(r["verdict"] == "gain" and
                          min(r["delta_fps"], r["delta_real_fps"]) >= -1e-9)
        r.update(score.mean_rows(samples))
        yield r


def summarize(rows):
    groups = defaultdict(list)
    for r in rows:
        groups[r["suite"], r["mode"], r["budget_T"], r["arm"]].append(r)
    for r in score.aggregate(rows):
        group = groups[r["suite"], r["mode"], r["budget_T"], r["arm"]]
        r["runs"] = sum(x["seeds"] for x in group)
        r["strict"] = sum(x["strict"] for x in group)
        for k in STAGES + JUDDER + COUNTERS:
            r[k] = fmean(x[k] for x in group)
        yield r


def rescore(paths, out, observed=None):
    if not paths or len({p.stem for p in paths}) != len(paths):
        raise ValueError("need distinct experiment names")
    rows = [r for path in sorted(paths) for r in cases(path)]
    overview = list(summarize(rows))
    out.mkdir()
    score.write(out / "cases.csv", rows)
    score.write(out / "comparison.csv", overview)
    # Three budgets reuse the same OFF runs. Count only the working budget.
    focus = [r for r in overview if r["budget_T"] in ("", 0.5)]
    score.write(out / "focus.csv", focus)
    if observed is not None:
        reference = [r for r in rows if r["suite"] in {"control", "zero", "eight", "raw"}]
        comparisons = list(score.calibrate(reference, observed))
        if comparisons:
            score.write(out / "calibration.csv", comparisons)
    print(sum(r["runs"] for r in focus), "runs in", len(paths), "suites")


def run_matrix(args):
    raw = args.out / "runs"
    raw.mkdir()
    target = args.out / "target"
    subprocess.run(["cargo", "build", "--release", "--offline", "--bin", "modes",
                    "--target-dir", target], cwd=LAB, check=True)
    binary = target / "release" / ("modes.exe" if os.name == "nt" else "modes")

    def run(name, suite, size, seeds, *opts, first=1):
        path = raw / (name + ".csv")
        cmd = [binary, "--panel", "loop", "--suite", suite, "--workers", str(args.workers),
               "--first", str(first), "--seeds", str(seeds), *opts]
        with path.open("w") as f:
            subprocess.run(cmd, stdout=f, check=True)
        with path.open(newline="") as f:
            count = sum(1 for _ in csv.DictReader(f))
        if count != 8 * size * seeds:
            raise ValueError(f"unexpected experiment size for {name}")

    def extract(kind, folder):
        dest = args.out / kind
        subprocess.run([sys.executable, ROOT / "harness/governor_traces.py", dest,
                        "--" + kind, folder], check=True)
        return dest

    run("built", "built", 10, 12)
    if args.full:
        run("stress", "stress", 24, 12)
        run("holdout", "random", 120, 8, "--count", "120", "--offset", "51001",
            "--delay", "26", "--skew", "150", first=101)
    if args.owner:
        owner = extract("owner", args.owner)
        run("probe", "probe", len(list(owner.glob("*.service"))), 12, "--dir", owner)
    if args.field:
        field = extract("field", args.field)
        n = len(list(field.glob("*.profile")))
        run("trace", "trace", n, 16, "--dir", field)
        run("matched", "matched", 3*n, 12, "--dir", field)
        for name, config in {
            "control": [],
            "slots2": ["--slots", "2"],
            "feedback": ["--slots", "2", "--condition", "feedback"],
            "offset": ["--slots", "2", "--condition", "offset"],
            "compositor": ["--slots", "2", "--condition", "compositor"],
            "fault": ["--slots", "2", "--condition", "all"],
            "raw": ["--scale", "1"], "zero": ["--poll", "0"], "eight": ["--poll", "8"]
        }.items():
            run(name, "trace", n, 12, "--dir", field, *config, first=41)
    if args.profiles:
        n = len(list(args.profiles.glob("*.profile")))
        run("link", "profiles", n*8, 4, "--dir", args.profiles, first=61)
        special = args.profiles / "field_023.profile"
        if special.is_file():
            fixture = args.out / "fixture"
            fixture.mkdir()
            shutil.copyfile(special, fixture / special.name)
            run("regression_clean", "profiles", 8, 6, "--dir", fixture, "--slots", "2")
            run("regression", "profiles", 8, 6, "--dir", fixture, "--slots", "2",
                "--condition", "all")
    return sorted(raw.glob("*.csv"))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("out", type=Path)
    p.add_argument("--full", action="store_true", help="include stress and holdout workloads")
    p.add_argument("--workers", type=int, default=6)
    p.add_argument("--profiles", type=Path)
    p.add_argument("--field", type=Path)
    p.add_argument("--owner", type=Path)
    p.add_argument("--rescore", type=Path, help="reuse a directory of complete loop CSVs")
    p.add_argument("--observed", type=Path, help="optional .observed directory for calibration")
    args = p.parse_args()
    if args.workers < 1:
        p.error("workers must be positive")
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=False)
    paths = list(args.rescore.glob("*.csv")) if args.rescore else run_matrix(args)
    observed = args.observed or (args.out / "field" if args.field else None)
    rescore(paths, args.out / "tables", observed)


if __name__ == "__main__":
    main()
