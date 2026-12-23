#!/usr/bin/env python3
"""Split ×2 poll summaries from video receipts. Raw runs never require a GPU."""
import argparse
import csv
import math
import os
import subprocess
from collections import defaultdict
from pathlib import Path
from statistics import fmean

import governor_loop as loop
import governor_score as score

PULSES = (0, 2, 26, 60, 90, 98, 100, 125, 500)
BOTH = (26, 60, 125, 500)
STATES = ("miss", "same", "ready", "wire", "empty")
COUNTS = ("sampled_outputs", "drop_g", "drop_r", "resends", "skips")
TIMES = ("deadline_age", "over100_pct")
FAST = "p2"


def timing(row):
    x = {k: int(row[k]) for k in COUNTS}
    x.update({k: float(row[k]) for k in TIMES})
    if not all(math.isfinite(x[k]) for k in TIMES) or not 0 <= x["over100_pct"] <= 100:
        raise ValueError("invalid pulse timing")
    seconds = float(row["period"]) * int(row["ticks"]) / 1000
    if not math.isfinite(seconds) or seconds <= 0:
        raise ValueError("invalid exposure")
    for prefix, total in (("rep_", "repeats"), ("hitch_", "hitches")):
        counts = [int(row[prefix + s]) for s in STATES]
        if min(counts) < 0 or sum(counts) != int(row[total]):
            raise ValueError("repeat partition mismatch")
        for s, count in zip(STATES, counts):
            x[prefix + s + "_min"] = count * 60 / seconds
    if any(x[k] < 0 for k in COUNTS):
        raise ValueError("negative counter")
    return x


def evaluate(path):
    extra = defaultdict(list)
    with path.open(newline="") as f:
        for row in csv.DictReader(f):
            if int(row["m"]) != 2:
                raise ValueError("expected generation ×2")
            extra[row["case"], float(row["period"]), row["arm"]].append(timing(row))
    for r in loop.cases(path):
        r.update(score.mean_rows(extra[r["case"], r["period"], r["arm"]]))
        yield r


def compare(samples, reference, period):
    diff = score.paired(samples, reference)
    outcome = score.judge(diff, 2, period, None)[0]
    supported = score.judge(diff, 2, period, None, 2.)[0]
    fail = max(r["longest_ms"] for r in samples.values()) >= 1000
    return dict(wins=int(not fail and outcome == "gain"),
                fails=int(fail or outcome == "tradeoff"),
                clear=int(not fail and supported == "gain"),
                **{k: v * (-1 if k in ("fps", "real_fps") else 1)
                   for k, (v, _) in diff.items()})


def contrast(data, ref, suite, reference, other=None):
    if data.keys() != ref.keys():
        raise ValueError("unmatched cases")
    groups = defaultdict(list)
    for key, arms in sorted(data.items()):
        for arm, values in arms.items():
            baseline = other or arm
            if reference == "ordinary poll close":
                if not arm.endswith("_close"):
                    continue
                baseline = arm.removesuffix("_close")
            r = compare(values, ref[key][baseline], key[2])
            groups[arm].append(r)
    for arm, pairs in sorted(groups.items()):
        yield dict(suite=suite, arm=arm, reference=reference, cases=len(pairs),
                   **{k: sum(r[k] for r in pairs) for k in ("wins", "fails", "clear")},
                   **{"delta_" + k: fmean(r[k] for r in pairs) for k in score.DELTAS},
                   worst_age=max(r["age"] for r in pairs),
                   worst_fps=min(r["fps"] for r in pairs))


def rescore(raw, out):
    paths = sorted(raw.glob("*.csv"))
    if not paths:
        raise ValueError("no runs")
    fast = score.load(raw / "p2.csv") if (raw / "p2.csv").exists() else None
    cases, focus, contrasts = [], [], []
    for path in paths:
        rows = list(evaluate(path))
        cases.extend(rows)
        for r in loop.summarize(rows):
            subset = [x for x in rows if x["arm"] == r["arm"]]
            for k in (*TIMES, *COUNTS, *(p + s + "_min" for p in ("rep_", "hitch_") for s in STATES)):
                r[k] = fmean(x[k] for x in subset)
            focus.append(r)
        groups = score.load(path)
        name = path.stem
        references = ("reserve_close", "fixed_close") if name.startswith("guard") else ("forecast", "fixed")
        for other in references:
            contrasts.extend(contrast(groups, groups, name, other, other))
        if name.startswith("close"):
            contrasts.extend(contrast(groups, groups, name, "ordinary poll close"))
        if fast is not None and (name in [f"p{x}" for x in PULSES] or name.startswith("both")
                                 or name == "r125"):
            contrasts.extend(contrast(groups, fast, name, "same arm at 2 ms"))
    out.mkdir()
    score.write(out / "cases.csv", cases)
    score.write(out / "focus.csv", focus)
    score.write(out / "comparisons.csv", contrasts)
    print(sum(r["runs"] for r in focus), "simulations across", len(paths), "conditions")


def run_matrix(args):
    raw = args.out / "runs"
    raw.mkdir()
    target = args.out / "target"
    subprocess.run(["cargo", "build", "--release", "--offline", "--bin", "modes",
                    "--target-dir", target], cwd=loop.LAB, check=True)
    binary = target / "release" / ("modes.exe" if os.name == "nt" else "modes")

    def run(name, suite, first, seeds, *opts):
        panel = "guarded" if name.startswith("guard") else "close" if name.startswith("close") else "host"
        cmd = [binary, "--panel", panel, "--slots", "2", "--skew", "150",
               "--misses", "scattered", "--workers", str(args.workers), "--suite", suite,
               "--first", str(first), "--seeds", str(seeds), *map(str, opts)]
        if suite != "trace":
            cmd.extend(["--service-order", "source"])
        with (raw / (name + ".csv")).open("w") as f:
            subprocess.run(cmd, stdout=f, check=True)

    def hold(name, *opts):
        run(name, "random", 901, 6, "--offset", 125001, "--count", 160, *opts)

    run("built", "built", 101, 18 if args.full else 3, "--delay", 2)
    if args.full:
        run("revisit", "random", 701, 6, "--offset", 103001, "--count", 140, "--delay", 26)
        for ms in PULSES:
            hold(f"p{ms}", "--delay", 2, "--pulse-ms", ms)
        for ms in BOTH:
            hold(f"both{ms}", "--delay", ms)
        hold("r125", "--delay", 125, "--pulse-ms", 2)
        for key, faults in (("wifi", "compositor"), ("faults", "all"), ("loss", "feedback")):
            hold(key, "--delay", 1, "--spread", 4, "--notice", 6, "--condition", faults)
        for key, opts in (("close2", ["--delay", 2]), ("close125", ["--delay", 125]),
                          ("closewifi", ["--delay", 1, "--spread", 4, "--notice", 6, "--condition", "compositor"]),
                          ("closefaults", ["--delay", 1, "--spread", 4, "--notice", 6, "--condition", "all"])):
            run(key, "random", 1001, 6, "--offset", 137001, "--count", 160, *opts)
        for key, opts in (("guard2", ["--delay", 2]), ("guard26", ["--delay", 26]),
                          ("guard98", ["--delay", 2, "--pulse-ms", 98]),
                          ("guard125", ["--delay", 125]),
                          ("guardfaults", ["--delay", 1, "--spread", 4, "--notice", 6, "--condition", "all"])):
            run(key, "random", 1101, 4, "--offset", 159001, "--count", 120, *opts)
        if args.profiles:
            run("closeprofiles", "profiles", 91, 6, "--delay", 2, "--dir", args.profiles)
            run("profiles", "profiles", 91, 6, "--delay", 2, "--dir", args.profiles)
        if args.trace:
            run("closefield", "trace", 41, 20, "--delay", 2, "--dir", args.trace)
            for key, delay in (("field", 2), ("field125", 125)):
                run(key, "trace", 41, 20, "--delay", delay, "--dir", args.trace)
    return raw


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--rescore", type=Path)
    p.add_argument("--full", action="store_true")
    p.add_argument("--trace", type=Path, help="corrected ×2 trace directory from recovery study")
    p.add_argument("--profiles", type=Path)
    p.add_argument("--workers", type=int, default=6)
    args = p.parse_args()
    args.out = args.out.resolve()
    args.out.mkdir()
    rescore(args.rescore or run_matrix(args), args.out / "tables")


if __name__ == "__main__":
    main()
