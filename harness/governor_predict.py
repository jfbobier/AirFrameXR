#!/usr/bin/env python3
"""Test render synchronization and pair admission in a new offline directory."""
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

import governor_loop as loop
import governor_score as score

COUNTS = ("waits", "projected", "forecasts", "conflicts", "full_queue", "in_flight",
          "omits", "suppressed", "flag_sent", "flag_shown", "flag_ontime", "g_shown",
          "g_exact", "g_abs_error", "g_dropped", "r_shown", "r_exact", "r_abs_error",
          "flag_adjacent")
TIMES = ("waited_ms", "render_lag", "stamp_gap", "render_judder")
EXTRA = COUNTS + TIMES


def audit(r):
    x = {k: int(r[k]) for k in COUNTS}
    x.update({k: float(r[k]) for k in TIMES})
    if any(not math.isfinite(v) or (v < 0 and k not in ("render_lag", "stamp_gap"))
           for k, v in x.items()):
        raise ValueError("invalid diagnostic")
    if not (x["g_exact"] <= x["g_shown"] and x["r_exact"] <= x["r_shown"] <= x["forecasts"]
            and x["flag_adjacent"] <= x["flag_shown"] <= x["g_shown"]
            and x["flag_ontime"] <= x["flag_shown"] <= x["flag_sent"] <= x["omits"]
            and x["g_shown"] + x["g_dropped"] + x["suppressed"] <= x["forecasts"]
            and max(x["omits"], x["conflicts"], x["full_queue"]) <= x["forecasts"]):
        raise ValueError("inconsistent forecast counts")
    if r["arm"] != "shadow" and (x["flag_sent"] or x["omits"] != x["suppressed"]):
        raise ValueError("incorrect admission")
    if r["m"] == "1" and (x["forecasts"] or (r["arm"] != "cap" and x["stamp_gap"])):
        raise ValueError("unexpected FG or pose substitution in native OFF arm")
    if r["m"] == "2" and (x["waits"] or x["projected"]):
        raise ValueError("unexpected phase adjustment")
    return x


def panel(path):
    by = defaultdict(list)
    shadow = defaultdict(dict)
    with path.open(newline="") as f:
        for r in csv.DictReader(f):
            m = int(r["m"])
            if m not in (1, 2):
                raise ValueError("expected off or x2")
            by[r["case"], m, float(r["period"]), r["arm"]].append(audit(r))
            if m == 2 and r["arm"] in ("shadow", "elastic"):
                # Forecasting without acting must preserve every common measurement.
                shadow[r["case"], r["seed"]][r["arm"]] = {
                    k: v for k, v in r.items() if k not in COUNTS and k != "arm"}
    if any(x.get("shadow") != x.get("elastic") for x in shadow.values()):
        raise ValueError("shadow changed playback")
    for row in loop.cases(path):
        group = by[row["case"], 1 if row["mode"] == "off" else 2, row["period"], row["arm"]]
        if len(group) != row["seeds"]:
            raise ValueError("missing predictions")
        row.update(score.mean_rows(group))
        yield row


def summaries(rows):
    by = defaultdict(list)
    def key(r):
        return r["suite"], r["mode"], r["budget_T"], r["arm"]
    for r in rows:
        by[key(r)].append(r)
    for r in loop.summarize(rows):
        group = by[key(r)]
        r.update({k: fmean(x[k] for x in group) for k in EXTRA})
        yield r


def rescore(raw, out, observed=None):
    files = sorted(raw.glob("*.csv"))
    if not files:
        raise ValueError("no runs")
    rows = [r for path in files for r in panel(path)]
    overview = list(summaries(rows))
    out.mkdir()
    focus = [r for r in overview if r["budget_T"] in ("", 0.5)]
    for name, table in (("comparison", overview), ("cases", rows), ("focus", focus)):
        score.write(out / (name + ".csv"), table)
    if observed:
        reference = [r for r in rows if r["suite"] in {"control", "legacy_grid", "zero", "eight", "raw"}]
        comparisons = list(score.calibrate(reference, observed))
        if comparisons:
            score.write(out / "calibration.csv", comparisons)
    print(sum(r["runs"] for r in focus), "runs in", len(files), "suites")


def matrix(args):
    raw = args.out / "runs"
    raw.mkdir()
    target = args.out / "target"
    subprocess.run(["cargo", "build", "--release", "--offline", "--bin", "modes",
                    "--target-dir", target], cwd=loop.LAB, check=True)
    binary = target / "release" / ("modes.exe" if os.name == "nt" else "modes")

    def run(name, suite, seeds, *opts, first=1, source=False):
        cmd = [binary, "--panel", "predict", "--suite", suite, "--workers", str(args.workers),
               "--first", str(first), "--seeds", str(seeds), *opts]
        if source:
            cmd.extend(["--service-order", "source"])
        with (raw / (name + ".csv")).open("w") as f:
            subprocess.run(cmd, stdout=f, check=True)

    def extract(kind, folder, *flags):
        dest = args.out / ("grid" if flags else kind)
        subprocess.run([sys.executable, loop.ROOT / "harness/governor_traces.py", dest,
                        "--" + kind, folder, *flags], check=True)
        return dest

    run("built", "built", 12, source=True)
    if args.full:
        run("stress", "stress", 12, source=True)
        for name, size, seeds, options in [
                ("holdout", 180, 8, []), ("stream", 60, 4, []),
                ("limited", 60, 4, ["--slots", "2"]),
                ("feedback", 60, 4, ["--slots", "2", "--condition", "feedback"]),
                ("offset", 60, 4, ["--slots", "2", "--condition", "offset"]),
                ("compositor", 60, 4, ["--slots", "2", "--condition", "compositor"]),
                ("disrupted", 60, 4, ["--slots", "2", "--condition", "all"])]:
            run(name, "random", seeds, "--count", str(size), "--offset", "87001",
                "--delay", "26", "--skew", "150", *options, first=501, source=name != "stream")
    if args.field:
        previous = extract("field", args.field)
        grid = extract("field", args.field, "--nominal-grid")
        run("trace", "trace", 16, "--dir", grid)
        run("matched", "matched", 12, "--dir", grid, source=True)
        for name, options in {
                "control": [], "slots2": ["--slots", "2"],
                "fault": ["--slots", "2", "--condition", "all"], "raw": ["--scale", "1"],
                "legacy_grid": [], "zero": ["--poll", "0"], "eight": ["--poll", "8"],
                "late": ["--delay", "125"]}.items():
            folder = previous if name == "legacy_grid" else grid
            run(name, "trace", 10, "--dir", folder, *options, first=41)
    if args.owner:
        run("probe", "probe", 10, "--dir", extract("owner", args.owner))
    if args.profiles:
        run("link", "profiles", 4, "--dir", args.profiles, first=91, source=True)
        fixture = args.out / "fixture"
        fixture.mkdir()
        special = args.profiles / "field_023.profile"
        shutil.copyfile(special, fixture / special.name)
        run("regression", "profiles", 6, "--dir", fixture, "--slots", "2",
            "--condition", "all", source=True)
    return raw


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("out", type=Path)
    p.add_argument("--full", action="store_true")
    p.add_argument("--workers", type=int, default=6)
    for flag in ("field", "owner", "profiles", "rescore", "observed"):
        p.add_argument("--" + flag, type=Path)
    args = p.parse_args()
    if args.workers < 1:
        p.error("workers must be positive")
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=False)
    raw = args.rescore or matrix(args)
    observed = args.observed or (args.out / "grid" if args.field else None)
    rescore(raw, args.out / "tables", observed)
