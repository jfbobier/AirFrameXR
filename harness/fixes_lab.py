"""Candidate changes to today's pacing rules, paired against today's rules on the five policy panels (CPU only).

Same workloads, seeds, faults and FIFO headset as harness/policy_lab.py; only the arms differ (tools/governor `--arms`, floor::Fixes).
Every arm is scored per frame generation mode against `fifo` (today's rules): fresh and real FPS, mean and p95 age, hitches,
repeats, first hitches on smooth runs, cleared runs, and the content steps (`jumps`), resyncs and trims the change costs.

    python3 harness/fixes_lab.py OUT --arms fifo,warm,hostsync,shimsync [--quick] [--score-only] [--holdout] [--base ARM]

--base scores every arm against another arm of the run instead of `fifo` (the pacing presets against Balanced, docs/POLICY_DESIGN.md).

`--holdout`: three panels of workloads and seeds no parameter was chosen on (same fault settings as normal, stress and held).
"""
import argparse
import csv
import math
import os
import statistics
import subprocess
from collections import defaultdict
from pathlib import Path

from policy_lab import LAB, PANELS

# offset, cases, first seed, seeds, feedback (ms), skew (ppm), failure, spread, notice (as policy_lab.PANELS)
HOLDOUT = {
    "h_normal": (1212001, 480, 21301, 4, 2, 0, None, 0, 0),
    "h_stress": (1312001, 480, 23301, 4, 3, 180, "consumed", 4, 6),
    "h_mixed": (1412001, 600, 25171, 4, 5, -150, "mixed", 5, 4),
}

METRICS = ("fresh_fps", "real_fps", "age_ms", "p95_ms", "hitches", "repeats", "jumps", "uneven", "judder_min", "resyncs",
           "trims", "standing")


def sample(row):
    def value(k):
        x = float(row[k])
        if not math.isfinite(x):
            raise ValueError(f"nonfinite {k}")
        return x
    scale = 1000 / value("period") / value("ticks")
    minutes = value("ticks") * value("period") / 60000
    return ((value("real") + value("generated")) * scale, value("real") * scale, value("age"), value("p95"),
            value("hitches"), value("repeats"), value("jumps") / minutes, value("uneven"), value("judder_min"),
            value("resyncs"), value("trims"), float(row["standing"]) if row["standing"] not in ("", "NaN", "nan") else 0.0)


def compare(path, arms, expected, base_arm="fifo"):
    groups = defaultdict(lambda: defaultdict(dict))
    with path.open(newline="") as f:
        for row in csv.DictReader(f):
            mode, arm = int(row["m"]), row["arm"]
            key = row["case"], int(row["seed"])
            if key in groups[mode][arm]:
                raise ValueError(f"duplicate {arm} {key}")
            groups[mode][arm][key] = sample(row)
    if sum(len(x["fifo"]) for x in groups.values()) != expected:
        raise ValueError(f"missing trials in {path}")
    for mode, by_arm in sorted(groups.items()):
        base = by_arm.get(base_arm)
        if base is None:
            continue  # the base arm is not defined for this mode
        for arm in arms:
            if arm == base_arm:
                continue
            records = by_arm.get(arm)
            if records is None:
                continue  # not defined for this mode
            if records.keys() != base.keys():
                raise ValueError(f"unpaired rows for {arm}")
            pairs = [(base[k], records[k]) for k in sorted(base)]
            result = dict(panel=path.stem, mode=mode, arm=arm, pairs=len(pairs),
                          smooth=sum(a[4] == 0 for a, b in pairs),
                          first_hitch=sum(a[4] == 0 < b[4] for a, b in pairs),
                          cleared=sum(b[4] == 0 < a[4] for a, b in pairs),
                          more_hitches=sum(b[4] > a[4] for a, b in pairs),
                          fewer_hitches=sum(b[4] < a[4] for a, b in pairs),
                          older=sum(b[2] > a[2] + 0.5 for a, b in pairs),
                          younger=sum(b[2] < a[2] - 0.5 for a, b in pairs))
            for i, name in enumerate(METRICS):
                result["base_" + name] = round(statistics.mean(a[i] for a, b in pairs), 6)
                result["delta_" + name] = round(statistics.mean(b[i] - a[i] for a, b in pairs), 6)
            yield result


def pooled(results):
    """Pair-weighted means and summed counts over the panels, per mode and arm."""
    out = []
    keys = sorted({(r["mode"], r["arm"]) for r in results})
    for mode, arm in keys:
        rows = [r for r in results if (r["mode"], r["arm"]) == (mode, arm)]
        w = sum(r["pairs"] for r in rows)
        p = dict(panel="all", mode=mode, arm=arm, pairs=w)
        for k in ("smooth", "first_hitch", "cleared", "more_hitches", "fewer_hitches", "older", "younger"):
            p[k] = sum(r[k] for r in rows)
        for name in METRICS:
            for pre in ("base_", "delta_"):
                p[pre + name] = round(sum(r[pre + name] * r["pairs"] for r in rows) / w, 6)
        out.append(p)
    return out


def run(args):
    root = args.out.resolve()
    root.mkdir(parents=True, exist_ok=True)
    arms = args.arms.split(",")
    if arms[0] != "fifo":
        raise SystemExit("--arms starts with fifo")
    if args.base not in arms:
        raise SystemExit("--base names one of --arms")
    binary = LAB / "target" / "release" / ("modes.exe" if os.name == "nt" else "modes")
    if not args.score_only:
        subprocess.run(["cargo", "build", "--release", "--bin", "modes"], cwd=LAB, check=True)
    results = []
    for name, (offset, count, first, seeds, delay, skew, fail, spread, notice) in (HOLDOUT if args.holdout else PANELS).items():
        if args.panels and name not in args.panels.split(","):
            continue
        if args.quick:
            count, seeds = 20, 1
        path = root / f"{name}.csv"
        cmd = [binary, "--panel", "policy", "--suite", "random", "--misses", "scattered",
               "--workers", args.workers, "--slots", 2, "--poll", 8, "--service-order", "source",
               "--offset", offset, "--count", count, "--first", first, "--seeds", seeds,
               "--delay", delay, "--skew", skew, "--arms", args.arms]
        if fail:
            cmd.extend(["--condition", "all", "--failure", fail, "--spread", spread, "--notice", notice])
        if not args.score_only:
            with path.open("w", newline="") as f:
                subprocess.run(list(map(str, cmd)), check=True, stdout=f, stderr=subprocess.DEVNULL)
        results.extend(compare(path, arms, count * seeds, args.base))
    results += pooled(results)
    with (root / "comparison.csv").open("w", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=results[0].keys())
        writer.writeheader()
        writer.writerows(results)
    cols = ("mode", "arm", "pairs", "smooth", "first_hitch", "cleared", "more_hitches", "fewer_hitches", "older", "younger",
            "delta_fresh_fps", "delta_real_fps", "base_age_ms", "delta_age_ms", "delta_p95_ms", "base_hitches", "delta_hitches",
            "delta_repeats", "delta_jumps", "delta_resyncs", "delta_trims", "base_standing", "delta_standing")
    print("\t".join(cols))
    for r in results:
        if r["panel"] == "all":
            print("\t".join(str(r[c]) for c in cols))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--arms", required=True)
    parser.add_argument("--panels", default="")
    parser.add_argument("--workers", type=int, default=14)
    parser.add_argument("--quick", action="store_true", help="smoke test only")
    parser.add_argument("--score-only", action="store_true")
    parser.add_argument("--holdout", action="store_true", help="the three panels no parameter was chosen on")
    parser.add_argument("--base", default="fifo", help="the arm the others are scored against (default: today's rules)")
    run(parser.parse_args())
