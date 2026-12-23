#!/usr/bin/env python3
"""Measure local versus host-authorized recovery on matched ×2 workloads."""
import argparse
import csv
import math
import os
import subprocess
from collections import defaultdict
from pathlib import Path

import governor_loop as loop
import governor_recover as recovery
import governor_score as score

# Reverse feedback, hypothetical host reply (includes dispatch), local detection,
# and upper bound for independent cubic jitter in either direction, all in ms.
CONFIG = {
    "fast": (1, 1, 0, 0), "previous": (26, 1, 0, 0), "two": (2, 2, 0, 0),
    "four": (4, 4, 0, 0), "eight": (8, 8, 0, 0), "asymmetric": (1, 4, 0, 0),
    "jitter": (1, 1, 0, 4), "notice": (1, 1, 6, 0), "mixed": (1, 1, 6, 4),
    "faults": (1, 1, 0, 4), "none": (1, 1, 0, 4), "instant": (0, 0, 0, 0),
}


def matrix(out, workers, full):
    target = out / "target"
    raw = out / "runs"
    raw.mkdir()
    subprocess.run(["cargo", "build", "--offline", "--release", "--bin", "modes",
                    "--target-dir", target], cwd=loop.LAB, check=True)
    binary = target / "release" / ("modes.exe" if os.name == "nt" else "modes")
    for name, (up, down, notice, spread) in CONFIG.items():
        if not full and name not in ("fast", "instant"):
            continue
        cmd = [binary, "--panel", "lanes", "--suite", "random", "--count", "140", "--offset",
               "103001", "--first", "701", "--seeds", "6", "--service-order", "source",
               "--skew", "150", "--slots", "2", "--misses", "scattered", "--delay", str(up),
               "--reply", str(down), "--notice", str(notice), "--spread", str(spread),
               "--workers", str(workers), "--condition", "all" if name == "faults" else "compositor",
               "--failure", "placebo" if name == "none" else "retained"]
        with (raw / (name + ".csv")).open("w") as f:
            subprocess.run(cmd, stdout=f, check=True)
    return raw


def signals(r):
    count, timely, missed = (int(r[k]) for k in ("signals", "timely", "missed"))
    total = float(r["signal_sum_ms"])
    if (not 0 <= timely <= count <= missed or total < -1e-6 or not math.isfinite(total)
            or (count == 0 and abs(total) > 1e-6)):
        raise ValueError("inconsistent signal measurements")
    if r["arm"].endswith("_select") and count != missed:
        raise ValueError("a retained miss was not reported locally")
    if "_" not in r["arm"] and count:
        raise ValueError("unexpected recovery signal")
    return count, timely, total, missed


def pulse_stats(g):
    count, timely, latency, missed = map(sum, zip(*g))
    return dict(delivered=count, timely=timely, opportunities=missed,
                mean_signal_ms=latency/count if count else "",
                before_poll_pct=100*timely/missed if missed else "")


def inspect(path, shared):
    events = defaultdict(list)
    controls = {}
    with path.open(newline="") as f:
        for r in csv.DictReader(f):
            arm = r["arm"]
            key = (r["case"], r["period"], int(r["seed"]))
            events[arm].append(signals(r))
            if path.stem == "instant":
                controls[key, arm] = {**r, "arm": ""}
            if path.stem in ("fast", "asymmetric") and not arm.endswith("_remote"):
                if shared.setdefault((key, arm), r) != r:
                    raise ValueError("reply timing affected local path")
            if (path.stem == "none") != (int(r["missed"]) == 0):
                raise ValueError("fault assignment differs")
    if controls:
        for (key, arm), r in controls.items():
            if arm.endswith("_remote") and r != controls[key, arm.replace("_remote", "_select")]:
                raise ValueError("instantaneous permission should reproduce local action")
    return {arm: pulse_stats(g) for arm, g in events.items()}


def rescore(raw, out):
    paths = sorted(raw.glob("*.csv"))
    if not paths or not {p.stem for p in paths} <= CONFIG.keys():
        raise ValueError("expected named feedback trials")
    shared = {}
    rows, focus = [], []
    reference = sorted(recovery.exposures(paths[0]))
    for path in paths:
        if sorted(recovery.exposures(path)) != reference:
            raise ValueError("window mismatch across timing scenarios")
        extra = inspect(path, shared)
        cases = list(recovery.cases(path, score.LANES))
        rows.extend(cases)
        up, down, notice, spread = CONFIG[path.stem]
        for row in recovery.summarize(cases):
            arm = row["arm"]
            row.update(up_ms=up, reply_ms=down, detection_ms=notice, spread_ms=spread,
                       **extra[arm])
            if "_" not in arm:
                row["before_poll_pct"] = ""
            focus.append(row)
    out.mkdir()
    score.write(out / "cases.csv", rows)
    score.write(out / "focus.csv", focus)
    print(sum(r["runs"] for r in focus), "runs across", len(paths), "feedback conditions")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--rescore", type=Path)
    parser.add_argument("--workers", type=int, default=6)
    parser.add_argument("--full", action="store_true")
    args = parser.parse_args()
    if args.workers < 1:
        parser.error("workers must be positive")
    out = args.out.resolve()
    out.mkdir(parents=True)
    rescore(args.rescore or matrix(out, args.workers, args.full), out / "tables")
