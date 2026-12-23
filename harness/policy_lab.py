"""Reproduce the CPU policy comparisons without a headset, GPU or network."""
import argparse
import csv
import math
import os
import statistics
import subprocess
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LAB = ROOT / "tools" / "governor"
# offset, cases, first seed, seeds, feedback (ms), skew (ppm), failure, spread, notice
PANELS = {
    "normal": (712001, 480, 7301, 6, 2, 0, None, 0, 0),
    "stress": (712001, 480, 7301, 6, 3, 180, "consumed", 4, 6),
    "held": (815001, 600, 9171, 5, 5, -150, "mixed", 5, 4),
    "validate": (935001, 850, 11311, 4, 4, 100, "mixed", 4, 6),
    "reverse": (971001, 850, 15111, 4, 7, -200, "consumed", 4, 6),
}
ARMS = {"fifo", "fifokind", "fifoflag", "bridgefifokind", "burst1", "burst2", "standing"}
METRICS = ("fresh_fps", "real_fps", "age_ms", "p95_ms", "hitches", "repeats")


def sample(row):
    def value(k):
        x = float(row[k])
        if not math.isfinite(x):
            raise ValueError(f"nonfinite {k}")
        return x
    scale = 1000 / value("period") / value("ticks")
    return ((value("real") + value("generated")) * scale, value("real") * scale,
            value("age"), value("p95"), value("hitches"), value("repeats"))


def compare(path, expected=None):
    groups = defaultdict(lambda: defaultdict(dict))
    with path.open(newline="") as f:
        for row in csv.DictReader(f):
            mode, arm = int(row["m"]), row["arm"]
            key = row["case"], int(row["seed"])
            points = groups[mode][arm]
            if key in points:
                raise ValueError(f"duplicate {arm} {key}")
            points[key] = sample(row)
    if not groups or expected is not None and sum(len(x["fifo"]) for x in groups.values()) != expected:
        raise ValueError(f"missing trials in {path}")
    for mode, arms in sorted(groups.items()):
        if set(arms) != (ARMS if mode == 2 else {"fifo", "fifokind"}):
            raise ValueError(f"incomplete arms for {mode}")
        base = arms["fifo"]
        for arm, records in sorted(arms.items()):
            if arm == "fifo":
                continue
            if records.keys() != base.keys() or mode == 1 and records != base:
                raise ValueError(f"unpaired rows or frozen OFF drift for {arm}")
            pairs = [(base[k], records[k]) for k in sorted(base)]
            result = dict(panel=path.stem, mode=mode, arm=arm, pairs=len(pairs),
                          smooth=sum(a[4] == 0 for a, b in pairs),
                          first_hitch=sum(a[4] == 0 < b[4] for a, b in pairs),
                          cleared=sum(b[4] == 0 < a[4] for a, b in pairs),
                          more_hitches=sum(b[4] > a[4] for a, b in pairs))
            for i, name in enumerate(METRICS):
                result["base_" + name] = round(statistics.mean(a[i] for a, b in pairs), 6)
                result["delta_" + name] = round(statistics.mean(b[i] - a[i] for a, b in pairs), 6)
            yield result


def run(args):
    root = args.out.resolve()
    root.mkdir(parents=True, exist_ok=True)
    binary = LAB / "target" / "release" / ("modes.exe" if os.name == "nt" else "modes")
    if not args.score_only:
        subprocess.run(["cargo", "build", "--release", "--bin", "modes"], cwd=LAB, check=True)
    results = []
    for name, (offset, count, first, seeds, delay, skew, fail, spread, notice) in PANELS.items():
        if args.quick:
            count, seeds = 20, 1
        path = root / f"{name}.csv"
        cmd = [binary, "--panel", "policy", "--suite", "random", "--misses", "scattered",
               "--workers", args.workers, "--slots", 2, "--poll", 8, "--service-order", "source",
               "--offset", offset, "--count", count, "--first", first, "--seeds", seeds,
               "--delay", delay, "--skew", skew]
        if fail:
            cmd.extend(["--condition", "all", "--failure", fail, "--spread", spread, "--notice", notice])
        if not args.score_only:
            with path.open("w", newline="") as f:
                subprocess.run(list(map(str, cmd)), check=True, stdout=f)
        results.extend(compare(path, count * seeds))
    with (root / "comparison.csv").open("w", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=results[0].keys())
        writer.writeheader()
        writer.writerows(results)
    print(f"Scored {sum(r['pairs'] for r in results):,} paired comparisons in {root}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--workers", type=int, default=8)
    parser.add_argument("--quick", action="store_true", help="smoke test only")
    parser.add_argument("--score-only", action="store_true")
    run(parser.parse_args())
